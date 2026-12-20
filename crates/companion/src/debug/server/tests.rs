use super::*;
use open_deveco_core::{DebugStackFrame, FrameOrigin};
use std::sync::atomic::AtomicUsize;

#[derive(Default)]
struct Mock {
    snapshot: Mutex<Option<DebugSessionSnapshot>>,
    stops: AtomicUsize,
    missing: bool,
}

const BACKEND: &str = "private-adapter-handle";
const FILE: &str = "entry/src/main/ets/pages/Index.ets";

impl DapService for Mock {
    fn name(&self) -> &'static str {
        "mock"
    }
    fn start_session(&self, config: DebugSessionConfig) -> CoreResult<DebugSessionHandle> {
        let source = config.workspace_root.as_ref().unwrap().join(FILE);
        assert_eq!(config.initial_breakpoints[0].file, source);
        assert!(!config.initial_breakpoints[0].verified);
        assert_eq!(config.pid, Some(83));
        assert_eq!(config.local_debug_port, None);
        assert_eq!(config.toolchain, Some(ToolchainSettings::default()));
        let frame = |path| DebugStackFrame {
            origin: FrameOrigin::ArkTs,
            instruction_pointer: None,
            module: None,
            can_restart: false,
            id: 4,
            name: "build".into(),
            file: Some(path),
            line: 3,
            column: 2,
        };
        if !self.missing {
            *self.snapshot.lock().unwrap() = Some(DebugSessionSnapshot {
                session_id: BACKEND.into(),
                revision: 9,
                capabilities: open_deveco_core::DebugCapabilities {
                    supports_step_in_targets: true,
                    supported_exception_filters: vec!["uncaught".into()],
                    ..Default::default()
                },
                exception_mode: open_deveco_core::ExceptionBreakpoints::Uncaught,
                frames: vec![frame(source), frame(PathBuf::from("../runtime"))],
                status: DebugSessionStatus::Paused {
                    thread_id: 3,
                    reason: "breakpoint".into(),
                },
                breakpoints: config.initial_breakpoints,
                ..Default::default()
            });
        }
        Ok(DebugSessionHandle {
            session_id: BACKEND.into(),
        })
    }
    fn stop_session(&self, h: &DebugSessionHandle) -> CoreResult<()> {
        assert_eq!(h.session_id, BACKEND);
        self.stops.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
    fn snapshot(&self, sid: &str) -> Option<DebugSessionSnapshot> {
        assert_eq!(sid, BACKEND);
        self.snapshot.lock().unwrap().clone()
    }
    fn set_source_breakpoints(
        &self,
        sid: &str,
        path: &Path,
        points: &[SourceBreakpoint],
    ) -> CoreResult<Vec<SourceBreakpoint>> {
        assert_eq!(sid, BACKEND);
        assert!(path.is_absolute() && path.ends_with(FILE));
        assert_eq!(points[0].file, path);
        assert_eq!(points[0].condition.as_deref(), Some("count > 3"));
        let mut accepted = points.to_vec();
        accepted[0].verified = true;
        self.snapshot.lock().unwrap().as_mut().unwrap().breakpoints = accepted.clone();
        Ok(accepted)
    }
    fn execution_control(&self, sid: &str, c: DebugExecutionControl) -> CoreResult<()> {
        assert_eq!(sid, BACKEND);
        assert!(
            matches!(c,DebugExecutionControl::RunToCursor{file,line:14,force:false} if file.is_absolute() && file.ends_with(FILE))
        );
        Ok(())
    }
    fn step_over(&self, sid: &str) -> CoreResult<()> {
        assert_eq!(sid, BACKEND);
        let mut state = self.snapshot.lock().unwrap();
        let s = state.as_mut().unwrap();
        s.revision += 1;
        s.status = DebugSessionStatus::Running;
        Ok(())
    }
}

fn point(file: PathBuf) -> SourceBreakpoint {
    SourceBreakpoint {
        file,
        line: 3,
        verified: true,
        condition: Some("count > 3".into()),
        ..Default::default()
    }
}

fn launch(root: &Path) -> Launch {
    let config = DebugSessionConfig {
        workspace_root: Some(root.to_owned()),
        device_id: "localhost:5432".into(),
        bundle_name: "com.example.demo".into(),
        pid: Some(83),
        initial_breakpoints: vec![point(root.join(FILE))],
        watches: vec!["items[1].label".into()],
        ..Default::default()
    };
    Launch::prepare(config, |p| crate::relative(root, p)).unwrap()
}

fn route(
    node: &NodeDebug,
    service: &Arc<dyn DapService>,
    root: &Path,
    request: Request,
) -> CoreResult<Value> {
    let request = serde_json::from_value(encode(request)?).unwrap();
    let resolve = |p: &str| crate::join(root, p);
    node.dispatch(root, service, request, resolve, |launch| {
        launch.config(root, ToolchainSettings::default(), &resolve)
    })
}

#[test]
fn debugger_roundtrip_maps_both_roots_and_refreshes_without_changing_the_revision() {
    let local = tempfile::tempdir().unwrap();
    let remote = tempfile::tempdir().unwrap();
    let service: Arc<dyn DapService> = Arc::new(Mock::default());
    let node = NodeDebug::default();
    let send = |request| route(&node, &service, remote.path(), request).unwrap();
    let response = send(Request::Start(launch(local.path())));
    assert!(!response.to_string().contains(BACKEND));
    let Opened { id, frame } = serde_json::from_value(response).unwrap();
    let frame = frame.local(local.path(), "tablet").unwrap();
    assert_eq!(frame.snapshot.session_id, "tablet");
    assert!(frame.snapshot.capabilities.supports_step_in_targets);
    assert!(!frame.snapshot.capabilities.supports_data_breakpoints);
    assert_eq!(
        frame.snapshot.exception_mode,
        open_deveco_core::ExceptionBreakpoints::Uncaught
    );
    assert!(
        frame
            .snapshot
            .capabilities
            .supports_exceptions(frame.snapshot.exception_mode)
    );
    assert_eq!(
        frame.snapshot.frames[0].file.as_deref(),
        Some(local.path().join(FILE).as_path())
    );
    assert_eq!(frame.snapshot.frames[1].file, None);
    assert_eq!(frame.snapshot.breakpoints[0].file, local.path().join(FILE));
    assert!(
        send(Request::Poll {
            id,
            after: frame.version
        })
        .is_null()
    );
    let control = |command| {
        send(Request::Control {
            id,
            revision: 9,
            command,
        })
    };
    let points: Vec<SourceBreakpoint> = serde_json::from_value(control(Control::Breakpoints {
        file: FILE.into(),
        points: vec![point(FILE.into())],
    }))
    .unwrap();
    assert!(points[0].verified);
    assert_eq!(points[0].file, PathBuf::from(FILE));
    let update: Frame = serde_json::from_value(send(Request::Poll {
        id,
        after: frame.version,
    }))
    .unwrap();
    assert_eq!(update.snapshot.revision, 9);
    assert!(update.snapshot.breakpoints[0].verified);
    control(Control::Execution(DebugExecutionControl::RunToCursor {
        file: FILE.into(),
        line: 14,
        force: false,
    }));
    control(Control::StepOver);
    let next: Frame = serde_json::from_value(send(Request::Poll {
        id,
        after: update.version,
    }))
    .unwrap();
    assert_eq!(next.snapshot.status, DebugSessionStatus::Running);
    assert!(
        route(
            &node,
            &service,
            remote.path(),
            Request::Control {
                id,
                revision: 9,
                command: Control::Frame(4)
            }
        )
        .is_err()
    );
    send(Request::Stop { id });
    assert!(
        route(
            &node,
            &service,
            remote.path(),
            Request::Poll { id, after: 0 }
        )
        .is_err()
    );
}

#[test]
fn node_drop_explicit_stop_and_failed_start_release_the_adapter_once() {
    let dir = tempfile::tempdir().unwrap();
    for (missing, close) in [(true, false), (false, false), (false, true)] {
        let mock = Arc::new(Mock {
            missing,
            ..Default::default()
        });
        let service: Arc<dyn DapService> = mock.clone();
        {
            let node = NodeDebug::default();
            let start = route(
                &node,
                &service,
                dir.path(),
                Request::Start(launch(dir.path())),
            );
            assert_eq!(start.is_err(), missing);
            if close {
                let opened: Opened = serde_json::from_value(start.unwrap()).unwrap();
                for _ in 0..2 {
                    route(&node, &service, dir.path(), Request::Stop { id: opened.id }).unwrap();
                }
            }
        }
        assert_eq!(mock.stops.load(Ordering::SeqCst), 1);
    }
}

#[test]
fn rejects_ports_toolchain_overrides_and_foreign_sources() {
    let dir = tempfile::tempdir().unwrap();
    let service: Arc<dyn DapService> = Arc::new(Mock::default());
    for field in ["executable", "toolchain", "localDebugPort", "coreDump"] {
        let mut request = encode(Request::Start(launch(dir.path()))).unwrap();
        request[field] = Value::String("outside".into());
        assert!(serde_json::from_value::<Request>(request).is_err());
    }
    assert!(
        Launch::prepare(
            DebugSessionConfig {
                pid: Some(3),
                local_debug_port: Some(1),
                ..Default::default()
            },
            |_| Ok(String::new())
        )
        .is_err()
    );
    for path in ["../escape", "/absolute/file", "x/../../file"] {
        let mut config = launch(dir.path());
        config.breakpoints[0].file = path.into();
        assert!(
            route(
                &NodeDebug::default(),
                &service,
                dir.path(),
                Request::Start(config)
            )
            .is_err()
        );
        assert!(local_path(dir.path(), Path::new(path)).is_err());
    }
    let mut cfg = launch(dir.path());
    cfg.dual = true;
    cfg.lldb_remote_port = Some(80);
    assert!(cfg.validate().is_err());
    cfg.lldb_remote_port = Some(1278);
    cfg.validate().unwrap();
    let target = cfg
        .config(dir.path(), ToolchainSettings::default(), &|p| {
            crate::join(dir.path(), p)
        })
        .unwrap();
    assert_eq!(target.lldb_remote_port, Some(1278));
    assert_eq!(target.local_debug_port, None);
    assert!(lookup("run()").is_err());
    assert!(lookup("a\nb").is_err());
}
