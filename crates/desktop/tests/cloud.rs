//! Local Node.js integration across the cloud runtime and the debugger.
use open_deveco_build::BuildRunner;
use open_deveco_core::{
    CoreError, DapService, DebugSessionConfig, DebugSessionStatus, SourceBreakpoint,
    cloud::{CloudRuntime, Invocation},
};
use open_deveco_dap::DapManager;
use std::{
    env, fs,
    sync::{Arc, atomic::AtomicBool},
    thread,
    time::{Duration, Instant},
};

#[test]
fn node_inspector_stops_inside_a_cloud_function_and_returns_the_response() {
    let name = if cfg!(windows) { "node.exe" } else { "node" };
    let Some(node) = env::split_paths(&env::var_os("PATH").unwrap_or_default())
        .map(|dir| dir.join(name))
        .find(|p| p.is_file())
    else {
        return;
    };
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let function = root.join("CloudProgram/cloudfunctions/hello");
    fs::create_dir_all(&function).unwrap();
    let file = function.join("index.js");
    fs::write(
        &file,
        "exports.handler = async event => {\n  return event.answer;\n};\n",
    )
    .unwrap();
    let mut request = Invocation {
        root: root.clone(),
        function: "hello".into(),
        body: r#"{"answer":42}"#.into(),
        debug: true,
        toolchain: Default::default(),
    };
    request.toolchain.node_path = Some(node.to_string_lossy().into_owned());
    let config = DebugSessionConfig {
        workspace_root: Some(root),
        initial_breakpoints: vec![SourceBreakpoint {
            file: file.clone(),
            line: 2,
            enabled: true,
            ..Default::default()
        }],
        ..Default::default()
    };
    let dap = DapManager::new();
    let mut session = None;
    let mut hit = false;
    let cancel = Arc::new(AtomicBool::new(false));
    let result = BuildRunner::new().invoke(&request, cancel, &mut |inspector| {
        let handle = dap.attach_node(&inspector, config.clone())?;
        let id = handle.session_id.clone();
        session = Some(handle);
        let deadline = Instant::now() + Duration::from_secs(15);
        let mut revision = None;
        while Instant::now() < deadline {
            if let Some(snap) = dap.snapshot(&id)
                && matches!(snap.status, DebugSessionStatus::Paused { .. })
                && Some(snap.revision) != revision
            {
                revision = Some(snap.revision);
                hit = snap
                    .frames
                    .first()
                    .is_some_and(|frame| frame.file.as_ref() == Some(&file) && frame.line == 2);
                dap.continue_execution(&id)?;
                if hit {
                    return Ok(());
                }
            }
            thread::sleep(Duration::from_millis(20));
        }
        Err(CoreError::ProcessFailed(
            "No cloud function breakpoint".into(),
        ))
    });
    if let Some(handle) = session {
        dap.stop_session(&handle).unwrap();
    }
    assert_eq!(result.unwrap(), "42");
    assert!(hit);
}
