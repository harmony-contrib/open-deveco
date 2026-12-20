use super::*;
use std::{sync::mpsc, time::Duration};

const WAIT: Duration = Duration::from_secs(3);

fn open() -> Open {
    Open {
        directory: "entry".into(),
        size: Size { cols: 80, rows: 25 },
        program: Program::Default,
        environment: Environment::new(),
    }
}

#[test]
fn only_preset_names_and_display_variables_may_cross_the_bridge() {
    let tools = ToolchainSettings {
        sdk_path: Some("/tablet/sdk".into()),
        ..Default::default()
    };
    let display = Environment::from([("LANG".into(), "en_US.UTF-8".into())]);
    let launch = TerminalLaunch {
        cwd: Path::new("/tablet/entry"),
        target: TerminalTarget::Local(Some(Path::new("/tablet/bin/fish"))),
        environment: &display,
        toolchain: &tools,
        cols: 90,
        rows: 30,
    };
    let config = Open::from_launch("entry".into(), launch).unwrap();
    let bytes = serde_json::to_string(&Request::Open(config)).unwrap();
    assert!(!bytes.contains("tablet"));
    assert!(bytes.contains("fish"));
    assert!(bytes.contains("en_US.UTF-8"));
    let Request::Open(parsed) = serde_json::from_str(&bytes).unwrap() else {
        panic!()
    };
    parsed.validate().unwrap();
    for name in ["PATH", "TOKEN", "BASH_ENV"] {
        let secret = Environment::from([(name.into(), "private".into())]);
        assert!(
            Open::from_launch(
                String::new(),
                TerminalLaunch {
                    environment: &secret,
                    ..launch
                }
            )
            .is_err()
        );
    }
    for id in ["", "-s", "bad id", "line\nbreak"] {
        assert!(
            Open::from_launch(
                String::new(),
                TerminalLaunch {
                    target: TerminalTarget::Hdc(id),
                    ..launch
                }
            )
            .is_err()
        );
    }
}

#[test]
fn input_before_open_and_binary_output_are_preserved_through_eof() {
    let (resume, wait) = mpsc::channel();
    let (closed, done) = mpsc::channel();
    let pipe = pump::start(open(), move |request| match request {
        Request::Open(_) => {
            wait.recv_timeout(WAIT).unwrap();
            Ok(Reply::Opened(2))
        }
        Request::Pump {
            id: 2,
            sequence: 1,
            input,
            resize: Some(Size {
                cols: 120,
                rows: 35,
            }),
        } => {
            assert_eq!(decode(&input).unwrap(), [0x1b, 0x00, 0xff]);
            Ok(Reply::Output(Some(
                BASE64_STANDARD.encode([0x00, 0x80, 0xff]),
            )))
        }
        Request::Pump {
            id: 2, sequence: 2, ..
        } => Ok(Reply::Output(None)),
        Request::Close { id: 2 } => {
            closed.send(()).unwrap();
            Ok(Reply::Closed)
        }
        _ => panic!("Unexpected terminal request"),
    })
    .unwrap();
    assert_eq!(pipe.drain().unwrap(), Some(vec![]));
    pipe.write(&[0x1b, 0x00]).unwrap();
    pipe.write(&[0xff]).unwrap();
    pipe.resize(Size { cols: 90, rows: 25 }).unwrap();
    pipe.resize(Size {
        cols: 120,
        rows: 35,
    })
    .unwrap();
    assert!(pipe.write(&vec![0; MAX_BYTES]).is_err());
    resume.send(()).unwrap();
    done.recv_timeout(WAIT).unwrap();
    assert_eq!(pipe.drain().unwrap(), Some(vec![0x00, 0x80, 0xff]));
    wait_until(|| pipe.drain().unwrap().is_none());
    assert!(pipe.write(b"after exit").is_err());
}

fn wait_until(mut finished: impl FnMut() -> bool) {
    let start = std::time::Instant::now();
    while !finished() {
        assert!(start.elapsed() < WAIT);
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn disconnect_during_open_still_closes_the_late_handle() {
    let terminals = Terminals::default();
    let (sent, pending) = mpsc::channel();
    let (resume, wait) = mpsc::channel();
    let pipe = pump::start(open(), move |request| match request {
        Request::Open(_) => {
            sent.send("opening").unwrap();
            wait.recv_timeout(WAIT).unwrap();
            Ok(Reply::Opened(42))
        }
        Request::Close { id: 42 } => {
            sent.send("closed").unwrap();
            Ok(Reply::Closed)
        }
        _ => panic!("Input must never be forwarded after disconnect"),
    })
    .unwrap();
    let id = terminals.attach(0, Session::Remote(pipe.clone())).unwrap();
    assert_eq!(pending.recv_timeout(WAIT).unwrap(), "opening");
    pipe.write(b"queued").unwrap();
    terminals.disconnect();
    assert!(terminals.get(id).is_err());
    resume.send(()).unwrap();
    assert_eq!(pending.recv_timeout(WAIT).unwrap(), "closed");
    assert_eq!(pipe.drain().unwrap(), None);
    assert!(terminals.attach(0, Session::Remote(pipe)).is_err());
}

#[test]
fn transport_failure_keeps_buffered_bytes_and_does_not_echo_sensitive_errors() {
    let pipe = pump::start(open(), |request| match request {
        Request::Open(_) => Ok(Reply::Opened(1)),
        Request::Pump { sequence: 1, .. } => {
            Ok(Reply::Output(Some(BASE64_STANDARD.encode(b"prompt"))))
        }
        Request::Pump { sequence: 2, .. } => Err(CoreError::Internal("secret text".into())),
        Request::Close { .. } => Ok(Reply::Closed),
        _ => panic!("A failed write must not be replayed"),
    })
    .unwrap();
    let mut buffered = Vec::new();
    wait_until(|| match pipe.drain() {
        Ok(Some(data)) => {
            buffered.extend(data);
            false
        }
        Ok(None) => panic!("Expected a transport error"),
        Err(err) => {
            assert!(!err.to_string().contains("secret"));
            true
        }
    });
    assert_eq!(buffered, b"prompt");
}

#[cfg(feature = "server")]
mod node {
    use super::*;

    #[derive(Default)]
    struct Shell {
        presets: Vec<PathBuf>,
        input: Mutex<Vec<u8>>,
        closed: Mutex<Vec<u64>>,
    }

    impl TerminalService for Shell {
        fn name(&self) -> &'static str {
            "test"
        }
        fn shells(&self) -> Vec<PathBuf> {
            self.presets.clone()
        }
        fn open_session(&self, _: &Path, _: Option<&Path>, _: u16, _: u16) -> CoreResult<u64> {
            Ok(19)
        }
        fn write_input(&self, id: u64, buffer: &[u8]) -> CoreResult<()> {
            assert_eq!(id, 19);
            self.input.lock().unwrap().extend_from_slice(buffer);
            Ok(())
        }
        fn resize_session(&self, id: u64, cols: u16, rows: u16) -> CoreResult<()> {
            assert_eq!((id, cols, rows), (19, 110, 24));
            Ok(())
        }
        fn drain_output(&self, id: u64) -> CoreResult<Option<Vec<u8>>> {
            assert_eq!(id, 19);
            Ok(Some(vec![]))
        }
        fn close_session(&self, id: u64) -> CoreResult<()> {
            self.closed.lock().unwrap().push(id);
            Ok(())
        }
    }

    #[test]
    fn shell_discovery_is_optional_and_publishes_only_distinct_basenames() {
        let discover = |presets| {
            let backend: Arc<dyn TerminalService> = Arc::new(Shell {
                presets,
                ..Default::default()
            });
            let Reply::Shells(names) = NodeTerminals::default()
                .dispatch(&backend, Request::Shells, |_| unreachable!())
                .unwrap()
            else {
                panic!()
            };
            names
        };
        assert!(discover(vec![]).is_empty());
        let presets = ["/user/dir/bash", "/bin/bash", "/bin/-x", "/bin/zsh"]
            .map(PathBuf::from)
            .to_vec();
        assert_eq!(discover(presets), ["bash", "zsh"]);
    }

    #[test]
    fn only_a_live_connection_can_use_its_handles_and_replays_are_rejected() {
        let shell = Arc::new(Shell::default());
        let backend: Arc<dyn TerminalService> = shell.clone();
        let node = NodeTerminals::default();
        let frame = |id, sequence| Request::Pump {
            id,
            sequence,
            input: BASE64_STANDARD.encode(b"once"),
            resize: Some(Size {
                cols: 110,
                rows: 24,
            }),
        };
        let Reply::Opened(id) = node
            .dispatch(&backend, Request::Open(open()), |_| Ok(19))
            .unwrap()
        else {
            panic!()
        };
        assert_ne!(id, 19);
        assert!(
            NodeTerminals::default()
                .dispatch(&backend, frame(id, 1), |_| unreachable!())
                .is_err()
        );
        assert!(
            node.dispatch(&backend, frame(id, 2), |_| unreachable!())
                .is_err()
        );
        node.dispatch(&backend, frame(id, 1), |_| unreachable!())
            .unwrap();
        assert!(
            node.dispatch(&backend, frame(id, 1), |_| unreachable!())
                .is_err()
        );
        assert_eq!(shell.input.lock().unwrap().as_slice(), b"once");
        drop(node);
        assert_eq!(*shell.closed.lock().unwrap(), [19]);
    }

    #[test]
    fn a_local_session_survives_remote_disconnect_but_not_host_shutdown() {
        let shell = Arc::new(Shell::default());
        let sessions = Terminals::default();
        let id = sessions
            .attach(0, Session::Local(shell.clone(), 19))
            .unwrap();
        sessions.disconnect();
        assert!(matches!(sessions.get(id), Ok(Session::Local(_, 19))));
        assert!(shell.closed.lock().unwrap().is_empty());
        drop(sessions);
        assert_eq!(*shell.closed.lock().unwrap(), [19]);
    }
}
