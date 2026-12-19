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
    // Node sends a percent-encoded file URI, even for a verbatim Windows root.
    let workspace = temp.path().join("Cloud workspace #1");
    fs::create_dir(&workspace).unwrap();
    let root = workspace.canonicalize().unwrap();
    let function = root.join("CloudProgram/cloudfunctions/hello");
    fs::create_dir_all(&function).unwrap();
    let file = function.join("index.js");
    let helper = function.join("helper #1.js");
    let source = function.join("mapped.ts");
    fs::write(
        &file,
        "exports.handler = async event => {\n  const helper = require('./helper #1.js');\n  return helper(event.answer);\n};\n",
    )
    .unwrap();
    fs::write(
        &helper,
        "module.exports = value => {\n  return require('./mapped.js')(value);\n};\n",
    )
    .unwrap();
    fs::write(
        function.join("mapped.js"),
        "module.exports = value => {\n  return value;\n};\n",
    )
    .unwrap();
    fs::write(
        &source,
        "// TS\nexport function pass(value: number) {\n  return value;\n}\n",
    )
    .unwrap();
    // The generated second line maps to the third TypeScript line.
    fs::write(
        function.join("sourcemap.json"),
        r#"{"version":3,"file":"mapped.js","sources":["mapped.ts"],"mappings":";AAEA"}"#,
    )
    .unwrap();
    let expected = [(file, 2), (helper, 2), (source, 3)];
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
        initial_breakpoints: expected
            .iter()
            .map(|(file, line)| SourceBreakpoint {
                file: file.clone(),
                line: *line,
                enabled: true,
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    let dap = DapManager::new();
    let mut session = None;
    let mut hits = 0;
    let cancel = Arc::new(AtomicBool::new(false));
    let result =
        BuildRunner::new().invoke(&request, cancel, &mut |inspector| {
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
                    let (file, line) = &expected[hits];
                    if snap.frames.first().is_some_and(|frame| {
                        frame.file.as_ref() == Some(file) && frame.line == *line
                    }) {
                        hits += 1;
                    }
                    dap.continue_execution(&id)?;
                    if hits == expected.len() {
                        return Ok(());
                    }
                }
                thread::sleep(Duration::from_millis(20));
            }
            Err(CoreError::ProcessFailed(format!(
                "Missed cloud breakpoint at index {hits}"
            )))
        });
    if let Some(handle) = session {
        dap.stop_session(&handle).unwrap();
    }
    assert_eq!(result.unwrap(), "42");
    assert_eq!(hits, expected.len());
}
