//! The test executable doubles as a real stdio DAP peer. No SDK or shell required.
use std::{
    env, fs,
    io::{stdin, stdout},
    net::TcpListener,
    path::Path,
    thread,
    time::{Duration, Instant},
};

use open_deveco_core::{
    CoreError, CoreResult, DapService, DebugBackendKind, DebugSessionConfig, SourceBreakpoint,
};
use open_deveco_dap::{
    DapManager,
    dap_client::{read_dap_frame, write_dap_frame},
};
use serde_json::{Value, json};

const FLAG: &str = "--mock-debug-adapter";

fn main() -> CoreResult<()> {
    let args = env::args().collect::<Vec<_>>();
    if args.get(1).map(String::as_str) == Some(FLAG) {
        assert_eq!(&args[4], "one argument with spaces");
        return adapter(&args[2], Path::new(&args[3]));
    }

    let manager = DapManager::new();
    let exe = env::current_exe().unwrap();
    let dir = env::temp_dir().join(format!("open-deveco-dap-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let record = dir.join("test result");
    let argv = |mode: &str| {
        vec![
            FLAG.to_string(),
            mode.into(),
            record.to_string_lossy().into_owned(),
            "one argument with spaces".into(),
        ]
    };
    for method in ["launch", "attach"] {
        let source = dir.join("file.example");
        let config = DebugSessionConfig {
            workspace_root: Some(dir.clone()),
            initial_breakpoints: vec![SourceBreakpoint {
                file: source.clone(),
                line: 13,
                condition: Some("counter > 0".into()),
                ..Default::default()
            }],
            ..Default::default()
        };
        let handle = manager.start_adapter(
            &exe,
            &argv(method),
            "demo",
            method,
            json!({"target":"example"}),
            config,
            || false,
        )?;
        assert_eq!(manager.evaluate(&handle.session_id, None, "answer")?, "42");
        let until = Instant::now() + Duration::from_secs(2);
        loop {
            let snapshot = manager.snapshot(&handle.session_id).unwrap();
            assert_eq!(snapshot.backend, DebugBackendKind::Plugin);
            assert_eq!(snapshot.breakpoints[0].file, source);
            assert_eq!(snapshot.breakpoints[0].line, 14);
            assert!(snapshot.breakpoints[0].verified);
            assert_eq!(
                snapshot.breakpoints[0].condition.as_deref(),
                Some("counter > 0")
            );
            if snapshot
                .console_lines
                .iter()
                .any(|line| line == "early output")
            {
                break;
            }
            assert!(Instant::now() < until, "initial output was lost");
            thread::sleep(Duration::from_millis(5));
        }
        manager.stop_session(&handle)?;
        assert!(manager.snapshot(&handle.session_id).is_none());
        let stopped = fs::read_to_string(&record).unwrap();
        assert_eq!(
            stopped,
            if method == "launch" {
                "terminate"
            } else {
                "detach"
            }
        );
        fs::remove_file(&record).unwrap();
    }
    for mode in ["cancel", "failure"] {
        let error = manager
            .start_adapter(
                &exe,
                &argv(mode),
                "demo",
                "attach",
                json!({}),
                Default::default(),
                || mode == "cancel" && record.exists(),
            )
            .unwrap_err();
        let expected = if mode == "cancel" {
            "cancelled"
        } else {
            "declined"
        };
        assert!(error.to_string().contains(expected), "{error}");
        // The child owns this listener until it exits. A successful rebind
        // proves cancellation and launch errors synchronously cleaned it up.
        let addr = fs::read_to_string(&record).unwrap();
        drop(TcpListener::bind(addr).expect("adapter should have exited"));
        fs::remove_file(&record).unwrap();
    }
    assert!(matches!(
        manager.start_adapter(
            Path::new("relative"),
            &[],
            "demo",
            "attach",
            json!({}),
            Default::default(),
            || false
        ),
        Err(CoreError::InvalidInput(_))
    ));
    assert!(matches!(
        manager.start_adapter(
            &exe,
            &[],
            "demo",
            "restart",
            json!({}),
            Default::default(),
            || false
        ),
        Err(CoreError::InvalidInput(_))
    ));
    fs::remove_dir(&dir).unwrap();
    Ok(())
}

fn reply(req: &Value, body: Value) -> Value {
    json!({"seq":100,"type":"response","request_seq":req["seq"],"command":req["command"],"success":true,"body":body})
}

fn adapter(mode: &str, record: &Path) -> CoreResult<()> {
    let (mut input, mut output) = (stdin().lock(), stdout().lock());
    let mut delayed = None;
    let mut configured = false;
    while let Some(req) = read_dap_frame(&mut input)? {
        let args = &req["arguments"];
        let body = match req["command"].as_str().unwrap() {
            "initialize" => {
                assert_eq!(args["adapterID"], "demo");
                assert_eq!(args["supportsRunInTerminalRequest"], false);
                json!({"supportsConfigurationDoneRequest": mode!="attach"})
            }
            "launch" | "attach" => {
                if matches!(mode, "launch" | "attach") {
                    assert_eq!(args, &json!({"target":"example"}));
                }
                if matches!(mode, "cancel" | "failure") {
                    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
                    let tmp = record.with_extension("tmp");
                    fs::write(&tmp, listener.local_addr().unwrap().to_string()).unwrap();
                    fs::rename(tmp, record).unwrap();
                    if mode == "failure" {
                        let mut error = reply(&req, Value::Null);
                        error["success"] = json!(false);
                        error["message"] = json!("declined");
                        write_dap_frame(&mut output, &error)?;
                    }
                    // Parent must terminate us even though we never read another frame.
                    thread::sleep(Duration::from_secs(30));
                    drop(listener);
                    return Ok(());
                }
                assert_eq!(req["command"], mode);
                write_dap_frame(
                    &mut output,
                    &json!({"type":"event","event":"output","body":{"output":"early output"}}),
                )?;
                if mode == "attach" {
                    write_dap_frame(&mut output, &reply(&req, json!({})))?;
                }
                write_dap_frame(&mut output, &json!({"type":"event","event":"initialized"}))?;
                if mode == "launch" {
                    delayed = Some(req);
                }
                continue;
            }
            "setBreakpoints" => {
                assert_eq!(
                    args["breakpoints"],
                    json!([{"line":13,"condition":"counter > 0"}])
                );
                configured = true;
                json!({"breakpoints":[{"line":14,"verified":true}]})
            }
            "configurationDone" => {
                assert!(configured);
                assert_eq!(mode, "launch");
                write_dap_frame(&mut output, &reply(&req, json!({})))?;
                write_dap_frame(&mut output, &reply(&delayed.take().unwrap(), json!({})))?;
                continue;
            }
            "evaluate" => {
                assert!(delayed.is_none() && configured);
                assert_eq!(args["expression"], "answer");
                json!({"result":"42"})
            }
            "disconnect" => {
                let action = if args["terminateDebuggee"].as_bool().unwrap() {
                    "terminate"
                } else {
                    "detach"
                };
                fs::write(record, action).unwrap();
                write_dap_frame(&mut output, &reply(&req, json!({})))?;
                return Ok(());
            }
            command => panic!("unexpected request {command}"),
        };
        write_dap_frame(&mut output, &reply(&req, body))?;
    }
    Ok(())
}
