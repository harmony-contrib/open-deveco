//! Exercise two stdio adapters and failure rollback without a connected device.
use open_deveco_core::{
    CoreResult, DapService, DebugBackendKind, DebugServer, DebugSessionConfig, DeviceInfo,
    DeviceService, SourceBreakpoint, ToolchainSettings,
};
use open_deveco_dap::{
    DapManager,
    dap_client::{read_dap_frame, write_dap_frame},
};
use serde_json::json;
use std::{
    env, fs,
    io::{stdin, stdout},
    path::Path,
    sync::{Arc, Mutex},
};

type Events = Arc<Mutex<Vec<String>>>;
#[derive(Default)]
struct Target(Events);
struct Server(Events);
impl DebugServer for Server {
    fn stop(&mut self) -> CoreResult<()> {
        self.0.lock().unwrap().push("stop".into());
        Ok(())
    }
}
impl DeviceService for Target {
    fn name(&self) -> &'static str {
        "mock"
    }
    fn list_devices(&self) -> CoreResult<Vec<DeviceInfo>> {
        unreachable!()
    }
    fn install_package(&self, _: &str, _: &Path) -> CoreResult<()> {
        unreachable!()
    }
    fn exec_shell(&self, id: &str, args: &[&str]) -> CoreResult<String> {
        assert_eq!(id, "phone");
        if let ["aa", verb, "-b", "org.example"] = args {
            self.0.lock().unwrap().push(verb.to_string());
            return Ok(format!("{verb} app debug successfully."));
        }
        assert_eq!(args, ["uname", "-m"]);
        Ok("aarch64\n".into())
    }
    fn start_app_lldb_server(
        &self,
        _: &str,
        bundle: &str,
        server: &Path,
        pid: u32,
        port: u16,
    ) -> CoreResult<Box<dyn DebugServer>> {
        assert_eq!(bundle, "org.example");
        assert!(server.ends_with("clang/18/bin/aarch64-linux-ohos/lldb-server"));
        assert_eq!((pid, port), (42, 4040));
        self.0.lock().unwrap().push("server".into());
        Ok(Box::new(Server(self.0.clone())))
    }
    fn port_forward(&self, _: &str, local: &str, remote: &str) -> CoreResult<()> {
        assert!(local.starts_with("tcp:"));
        self.0.lock().unwrap().push(format!("+{remote}"));
        Ok(())
    }
    fn remove_port_forward(&self, _: &str, _: &str, remote: &str) -> CoreResult<()> {
        self.0.lock().unwrap().push(format!("-{remote}"));
        Ok(())
    }
}

fn main() -> CoreResult<()> {
    let exe = env::current_exe().unwrap();
    match exe.file_stem().unwrap().to_str().unwrap() {
        "lldb-dap" => return peer(true),
        "arkts-dap" => return peer(false),
        _ => {}
    }
    let root = env::temp_dir().join(format!("ode-dual-{}", std::process::id()));
    let sdk = root.join("sdk");
    let llvm = sdk.join("native/llvm");
    for v in ["9", "18"] {
        let bin = llvm.join(format!("lib/clang/{v}/bin/aarch64-linux-ohos"));
        fs::create_dir_all(&bin).unwrap();
        fs::write(bin.join("lldb-server"), "").unwrap();
    }
    fs::create_dir_all(sdk.join("native/sysroot")).unwrap();
    for (dir, name) in [
        (llvm.join("bin"), "lldb-dap"),
        (sdk.join("toolchains"), "arkts-dap"),
    ] {
        fs::create_dir_all(&dir).unwrap();
        fs::copy(&exe, dir.join(format!("{name}{}", env::consts::EXE_SUFFIX))).unwrap();
    }
    for out in [
        "entry/build/default/intermediates/cmake/obj/arm64-v8a",
        "native/target/aarch64-unknown-linux-ohos/debug",
        "cj/target/release",
    ] {
        fs::create_dir_all(root.join(out)).unwrap();
        fs::write(root.join(out).join("libapp.so"), "").unwrap();
    }
    fs::write(root.join("native/Cargo.toml"), "[package]").unwrap();
    let device = Arc::new(Target::default());
    let manager = DapManager::with_device(device.clone());
    let config = DebugSessionConfig {
        device_id: "phone".into(),
        bundle_name: "org.example".into(),
        pid: Some(42),
        lldb_remote_port: Some(4040),
        workspace_root: Some(root.clone()),
        dual_mode: true,
        toolchain: Some(ToolchainSettings {
            sdk_path: Some(sdk.to_string_lossy().into_owned()),
            ..Default::default()
        }),
        initial_breakpoints: ["Index.ets", "napi_init.cpp", "lib.rs", "app.cj"]
            .map(|name| SourceBreakpoint {
                file: root.join(name),
                line: 5,
                ..Default::default()
            })
            .into(),
        ..Default::default()
    };
    let handle = manager.start_session(config.clone())?;
    let sid = &handle.session_id;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    let view = loop {
        let view = manager.snapshot(sid).unwrap();
        if view.breakpoints.iter().all(|p| p.verified) || std::time::Instant::now() >= deadline {
            break view;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    assert_eq!(view.backend, DebugBackendKind::ArktsDap);
    assert_eq!(view.breakpoints.len(), 4);
    assert!(view.breakpoints.iter().all(|p| p.verified));
    manager.select_debug_engine(sid, true)?;
    assert_eq!(
        manager.snapshot(sid).unwrap().backend,
        DebugBackendKind::LldbDap
    );
    assert_eq!(manager.list_threads(sid)?[0].name, "native");
    manager.set_breakpoints(sid, &root.join("Index.ets"), &[9])?;
    manager.select_debug_engine(sid, false)?;
    manager.set_breakpoints(sid, &root.join("lib.rs"), &[10])?;
    assert_eq!(manager.list_threads(sid)?[0].name, "ark");
    manager.stop_session(&handle)?;
    assert!(manager.snapshot(sid).is_none());
    let expected = [
        "server",
        "+tcp:4040",
        "attach",
        "+ark:42@Debugger",
        "stop",
        "-tcp:4040",
        "-ark:42@Debugger",
        "detach",
    ];
    assert_eq!(*device.0.lock().unwrap(), expected);
    device.0.lock().unwrap().clear();
    fs::write(root.join("fail-ark"), "").unwrap();
    assert!(manager.start_session(config.clone()).is_err());
    assert_eq!(*device.0.lock().unwrap(), expected);

    device.0.lock().unwrap().clear();
    fs::remove_file(root.join("fail-ark")).unwrap();
    let running = manager.start_session(config.clone())?;
    let service: &dyn DapService = &manager;
    service.shutdown_device_sessions();
    assert!(manager.snapshot(&running.session_id).is_none());
    assert!(manager.start_session(config).is_err());
    assert_eq!(*device.0.lock().unwrap(), expected);
    fs::remove_dir_all(root).unwrap();
    Ok(())
}

fn peer(native: bool) -> CoreResult<()> {
    let (mut input, mut output) = (stdin().lock(), stdout().lock());
    while let Some(req) = read_dap_frame(&mut input)? {
        let args = &req["arguments"];
        let command = req["command"].as_str().unwrap();
        let body = match command {
            "initialize" => json!({"supportsConfigurationDoneRequest":true}),
            "attach" => {
                if native {
                    assert!(args.get("pid").is_none());
                    assert!(
                        args["attachCommands"][0]
                            .as_str()
                            .unwrap()
                            .starts_with("gdb-remote 127.0.0.1:")
                    );
                    let commands = args["initCommands"].as_array().unwrap();
                    assert!(
                        commands[0]
                            .as_str()
                            .unwrap()
                            .contains("remote-ohos --sysroot")
                    );
                    assert_eq!(commands.len(), 8);
                    let mapping = commands[1].as_str().unwrap();
                    assert!(mapping.starts_with("settings append target.source-map . "));
                    assert!(mapping.ends_with("/native\""));
                } else {
                    if Path::new("fail-ark").exists() {
                        return Ok(());
                    }
                    assert_eq!(args["pid"], 42);
                }
                write_dap_frame(&mut output, &json!({"type":"event","event":"initialized"}))?;
                json!({})
            }
            "setBreakpoints" => {
                assert_ne!(
                    args["source"]["path"].as_str().unwrap().ends_with(".ets"),
                    native
                );
                let line = &args["breakpoints"][0]["line"];
                let pending = native && line == 5;
                if pending {
                    write_dap_frame(
                        &mut output,
                        &json!({
                            "type":"event", "event":"breakpoint", "body":{
                                "reason":"changed", "breakpoint":{"source":args["source"], "line":line, "verified":true}
                            }
                        }),
                    )?;
                }
                json!({"breakpoints":[{"line":line,"verified":!pending}]})
            }
            "configurationDone" => json!({}),
            "threads" => json!({"threads":[{"name":if native{"native"}else{"ark"},"id":1}]}),
            "disconnect" => {
                assert_eq!(args["terminateDebuggee"], false);
                json!({})
            }
            other => panic!("unexpected {other}"),
        };
        write_dap_frame(
            &mut output,
            &json!({"type":"response","request_seq":req["seq"],"command":command,"success":true,"body":body}),
        )?;
        if command == "disconnect" {
            break;
        }
    }
    Ok(())
}
