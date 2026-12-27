//! The test executable doubles as a real stdio DAP peer. No SDK or shell required.
use std::{
    collections::BTreeMap,
    env, fs,
    io::{BufRead, BufReader, Write, stdin, stdout},
    net::{IpAddr, Ipv4Addr, Ipv6Addr, TcpListener},
    path::{Path, PathBuf},
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use open_deveco_core::{
    CoreError, CoreResult, DapService, DebugBackendKind, DebugSessionConfig,
    PluginBuildTaskDefinition, PluginDapAiProvider, PluginDebugAdapterBinary, PluginDebugConfig,
    PluginDebugLaunchRequest, PluginDebugRequest, PluginDebugScenario, PluginDebugStartRequest,
    PluginDebugTaskDefinition, PluginStartDebuggingArguments, PluginTaskTemplate,
    PluginTcpArguments, SourceBreakpoint,
};
use open_deveco_dap::{
    DapManager,
    dap_client::{read_dap_frame, write_dap_frame},
};
use serde_json::{Value, json};

const FLAG: &str = "--mock-debug-adapter";
const TCP_FLAG: &str = "--mock-tcp-debug-adapter";
const PROBE_FLAG: &str = "--mock-probe-spawn";

struct MockDapProvider {
    exe: PathBuf,
    record: PathBuf,
    probe: PathBuf,
    tcp_host: IpAddr,
    tcp_port: u16,
    with_tcp: bool,
    schema: Option<Value>,
}

impl PluginDapAiProvider for MockDapProvider {
    fn debug_adapter_schema(
        &self,
        _plugin_id: &str,
        _adapter_name: &str,
    ) -> Result<Option<Value>, String> {
        Ok(self.schema.clone())
    }

    fn get_dap_binary(
        &self,
        _plugin_id: &str,
        _adapter_name: &str,
        definition: &PluginDebugTaskDefinition,
        _user_installed_path: Option<&str>,
        _worktree: &Path,
    ) -> Result<PluginDebugAdapterBinary, String> {
        if !self.with_tcp {
            return Ok(PluginDebugAdapterBinary {
                command: Some(self.exe.to_string_lossy().into_owned()),
                arguments: vec![PROBE_FLAG.into(), self.probe.to_string_lossy().into_owned()],
                envs: BTreeMap::new(),
                cwd: None,
                connection: None,
                request_args: PluginStartDebuggingArguments {
                    configuration: definition.config.clone(),
                    request: PluginDebugStartRequest::Launch,
                },
            });
        }
        Ok(PluginDebugAdapterBinary {
            command: Some(self.exe.to_string_lossy().into_owned()),
            arguments: vec![
                TCP_FLAG.into(),
                self.tcp_port.to_string(),
                self.record.to_string_lossy().into_owned(),
            ],
            envs: BTreeMap::from([("DAP_PLUGIN_TOKEN".into(), "ok".into())]),
            cwd: None,
            connection: Some(PluginTcpArguments {
                port: self.tcp_port,
                host: self.tcp_host,
                timeout_ms: Some(3000),
            }),
            request_args: PluginStartDebuggingArguments {
                configuration: definition.config.clone(),
                request: PluginDebugStartRequest::Launch,
            },
        })
    }

    fn dap_config_to_scenario(
        &self,
        plugin_id: &str,
        config: &PluginDebugConfig,
    ) -> Result<PluginDebugScenario, String> {
        Ok(PluginDebugScenario {
            plugin_id: plugin_id.to_owned(),
            label: config.label.clone(),
            adapter: config.adapter.clone(),
            build: None,
            config: json!({"program": "/bin/demo", "env": {"MODE": "cfg"}}).to_string(),
            tcp_connection: None,
        })
    }

    fn dap_locator_create_scenario(
        &self,
        plugin_id: &str,
        locator_name: &str,
        build_config_template: &PluginTaskTemplate,
        resolved_label: &str,
        debug_adapter_name: &str,
    ) -> Result<Option<PluginDebugScenario>, String> {
        Ok(Some(PluginDebugScenario {
            plugin_id: plugin_id.to_owned(),
            label: resolved_label.to_owned(),
            adapter: debug_adapter_name.to_owned(),
            build: Some(PluginBuildTaskDefinition::Template {
                locator_name: Some(locator_name.to_owned()),
                template: build_config_template.clone(),
            }),
            config: json!({"program": build_config_template.command}).to_string(),
            tcp_connection: None,
        }))
    }

    fn run_dap_locator(
        &self,
        _plugin_id: &str,
        _locator_name: &str,
        template: &PluginTaskTemplate,
    ) -> Result<PluginDebugRequest, String> {
        Ok(PluginDebugRequest::Launch {
            program: template.command.clone(),
            cwd: template.cwd.clone(),
            args: template.args.clone(),
            envs: template.env.clone(),
        })
    }
}

fn main() -> CoreResult<()> {
    let args = env::args().collect::<Vec<_>>();
    if args.get(1).map(String::as_str) == Some(FLAG) {
        assert_eq!(&args[4], "one argument with spaces");
        return adapter(&args[2], Path::new(&args[3]));
    }
    if args.get(1).map(String::as_str) == Some(TCP_FLAG) {
        let port: u16 = args[2].parse().unwrap();
        return tcp_adapter(port, Path::new(&args[3]));
    }
    if args.get(1).map(String::as_str) == Some(PROBE_FLAG) {
        fs::write(&args[2], "spawned").unwrap();
        return Ok(());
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
    // Exercise plugin TCP loopback spawning (with bounded retry), schema pre-validation,
    // non-loopback rejection, and DAP locator scenario creation through DapService.
    run_plugin_tcp_and_security_suite(&exe, &dir)?;

    fs::remove_dir(&dir).unwrap();
    Ok(())
}

fn run_plugin_tcp_and_security_suite(exe: &Path, dir: &Path) -> CoreResult<()> {
    let probe = dir.join("should-not-spawn");
    let tcp_record = dir.join("tcp-disconnect");

    // Reserve an ephemeral free loopback port, then drop the listener so child can bind it
    // after a short startup delay (exercising bounded retry in connect_tcp_loopback).
    let ephemeral = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = ephemeral.local_addr().unwrap().port();
    drop(ephemeral);

    let schema = json!({
        "type": "object",
        "required": ["program"],
        "additionalProperties": false,
        "properties": {
            "program": { "type": "string", "minLength": 1 },
            "stopOnEntry": { "type": "boolean" }
        }
    });
    let mgr_ok = DapManager::new();
    mgr_ok.set_plugin_provider(Arc::new(MockDapProvider {
        exe: exe.to_path_buf(),
        record: tcp_record.clone(),
        probe: probe.clone(),
        tcp_host: IpAddr::V4(Ipv4Addr::LOCALHOST),
        tcp_port: port,
        with_tcp: true,
        schema: Some(schema.clone()),
    }));

    // 1. Invalid config against schema_path is rejected BEFORE spawning child binary.
    let bad_req = PluginDebugLaunchRequest {
        plugin_id: "zed.mock".into(),
        adapter_name: "demo-tcp".into(),
        label: "tcp-bad".into(),
        config: json!({"stopOnEntry": true}).to_string(),
        tcp_connection: None,
        user_installed_path: None,
    };
    let bad_mgr = DapManager::new();
    bad_mgr.set_plugin_provider(Arc::new(MockDapProvider {
        exe: exe.to_path_buf(),
        record: tcp_record.clone(),
        probe: probe.clone(),
        tcp_host: IpAddr::V4(Ipv4Addr::LOCALHOST),
        tcp_port: port,
        with_tcp: false,
        schema: Some(schema),
    }));
    let err = bad_mgr
        .start_plugin_debug_session(
            &bad_req,
            DebugSessionConfig {
                workspace_root: Some(dir.to_path_buf()),
                ..Default::default()
            },
        )
        .unwrap_err();
    assert!(matches!(err, CoreError::InvalidInput(_)), "{err}");
    assert!(
        !probe.exists(),
        "schema validation must fail before spawning child executable"
    );

    // 2. Non-loopback TCP targets and port 0 must fail closed before connecting.
    for (bad_host, bad_port) in [
        (IpAddr::V4(Ipv4Addr::UNSPECIFIED), port),
        (IpAddr::V6(Ipv6Addr::UNSPECIFIED), port),
        (IpAddr::V4(Ipv4Addr::new(192, 168, 10, 25)), port),
        (IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
    ] {
        let rej_mgr = DapManager::new();
        rej_mgr.set_plugin_provider(Arc::new(MockDapProvider {
            exe: exe.to_path_buf(),
            record: tcp_record.clone(),
            probe: probe.clone(),
            tcp_host: bad_host,
            tcp_port: bad_port,
            with_tcp: true,
            schema: None,
        }));
        let req = PluginDebugLaunchRequest {
            plugin_id: "zed.mock".into(),
            adapter_name: "demo-tcp".into(),
            label: "tcp-rej".into(),
            config: json!({"program": "/bin/app"}).to_string(),
            tcp_connection: None,
            user_installed_path: None,
        };
        let err = rej_mgr
            .start_plugin_debug_session(
                &req,
                DebugSessionConfig {
                    workspace_root: Some(dir.to_path_buf()),
                    ..Default::default()
                },
            )
            .unwrap_err();
        assert!(matches!(err, CoreError::InvalidInput(_)), "{err}");
    }

    // 3. Valid schema + loopback TCP spawns adapter, connects with retry, sets breakpoints, evaluates, and reaps.
    let valid_req = PluginDebugLaunchRequest {
        plugin_id: "zed.mock".into(),
        adapter_name: "demo-tcp".into(),
        label: "tcp-run".into(),
        config: json!({"program": "target=example", "stopOnEntry": false}).to_string(),
        tcp_connection: None,
        user_installed_path: None,
    };
    let source = dir.join("tcp.example");
    let handle = mgr_ok.start_plugin_debug_session(
        &valid_req,
        DebugSessionConfig {
            workspace_root: Some(dir.to_path_buf()),
            initial_breakpoints: vec![SourceBreakpoint {
                file: source.clone(),
                line: 13,
                condition: Some("counter > 0".into()),
                ..Default::default()
            }],
            ..Default::default()
        },
    )?;
    assert_eq!(mgr_ok.evaluate(&handle.session_id, None, "answer")?, "42");
    let until = Instant::now() + Duration::from_secs(2);
    loop {
        let snap = mgr_ok.snapshot(&handle.session_id).unwrap();
        assert_eq!(snap.backend, DebugBackendKind::Plugin);
        assert!(
            snap.console_lines
                .iter()
                .any(|l| l.contains(&format!("tcp:127.0.0.1:{port}"))),
            "{:?}",
            snap.console_lines
        );
        if snap.console_lines.iter().any(|l| l == "early output") {
            break;
        }
        assert!(Instant::now() < until);
        thread::sleep(Duration::from_millis(5));
    }
    mgr_ok.stop_session(&handle)?;
    assert_eq!(fs::read_to_string(&tcp_record).unwrap(), "terminate");
    fs::remove_file(&tcp_record).unwrap();

    // 4. Verify locator and scenario resolution methods via DapService.
    let scen = mgr_ok.plugin_dap_config_to_scenario(
        "zed.mock",
        &PluginDebugConfig {
            label: "Run Demo".into(),
            adapter: "demo-tcp".into(),
            request: PluginDebugRequest::Launch {
                program: "/bin/demo".into(),
                cwd: None,
                args: vec![],
                envs: BTreeMap::new(),
            },
            stop_on_entry: Some(true),
        },
    )?;
    assert_eq!(scen.adapter, "demo-tcp");
    let tpl = PluginTaskTemplate {
        label: "Build".into(),
        command: "cargo".into(),
        args: vec!["build".into()],
        env: BTreeMap::from([("FOO".into(), "1".into())]),
        cwd: Some(dir.to_string_lossy().into_owned()),
    };
    let loc_scen = mgr_ok
        .plugin_dap_locator_scenario("zed.mock", "cargo", &tpl, "Debug Cargo", "demo-tcp")?
        .expect("locator scenario");
    assert_eq!(loc_scen.label, "Debug Cargo");
    let resolved = mgr_ok.plugin_run_dap_locator("zed.mock", "cargo", &tpl)?;
    assert!(matches!(resolved, PluginDebugRequest::Launch { .. }));
    Ok(())
}

fn reply(req: &Value, body: Value) -> Value {
    json!({"seq":100,"type":"response","request_seq":req["seq"],"command":req["command"],"success":true,"body":body})
}

fn tcp_adapter(port: u16, record: &Path) -> CoreResult<()> {
    assert_eq!(env::var("DAP_PLUGIN_TOKEN").as_deref(), Ok("ok"));
    thread::sleep(Duration::from_millis(60));
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).unwrap();
    let (stream, _) = listener.accept().unwrap();
    drop(listener);
    let reader_stream = stream.try_clone().unwrap();
    let mut input = BufReader::new(reader_stream);
    let mut output = stream;
    run_dap_loop(&mut input, &mut output, "tcp-launch", record)
}

fn adapter(mode: &str, record: &Path) -> CoreResult<()> {
    let (mut input, mut output) = (stdin().lock(), stdout().lock());
    run_dap_loop(&mut input, &mut output, mode, record)
}

fn run_dap_loop<R: BufRead, W: Write>(
    input: &mut R,
    output: &mut W,
    mode: &str,
    record: &Path,
) -> CoreResult<()> {
    let mut delayed = None;
    let mut configured = false;
    let wire_method = if mode == "tcp-launch" { "launch" } else { mode };
    while let Some(req) = read_dap_frame(input)? {
        let args = &req["arguments"];
        let body = match req["command"].as_str().unwrap() {
            "initialize" => {
                assert!(matches!(
                    args["adapterID"].as_str(),
                    Some("demo" | "demo-tcp")
                ));
                assert_eq!(args["supportsRunInTerminalRequest"], false);
                json!({"supportsConfigurationDoneRequest": wire_method!="attach"})
            }
            "launch" | "attach" => {
                if matches!(mode, "launch" | "attach") {
                    assert_eq!(args, &json!({"target":"example"}));
                }
                if mode == "tcp-launch" {
                    assert_eq!(args["program"], "target=example");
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
                        write_dap_frame(output, &error)?;
                    }
                    // Parent must terminate us even though we never read another frame.
                    thread::sleep(Duration::from_secs(30));
                    drop(listener);
                    return Ok(());
                }
                assert_eq!(req["command"], wire_method);
                write_dap_frame(
                    output,
                    &json!({"type":"event","event":"output","body":{"output":"early output"}}),
                )?;
                if wire_method == "attach" {
                    write_dap_frame(output, &reply(&req, json!({})))?;
                }
                write_dap_frame(output, &json!({"type":"event","event":"initialized"}))?;
                if wire_method == "launch" {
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
                assert_eq!(wire_method, "launch");
                write_dap_frame(output, &reply(&req, json!({})))?;
                write_dap_frame(output, &reply(&delayed.take().unwrap(), json!({})))?;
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
                write_dap_frame(output, &reply(&req, json!({})))?;
                return Ok(());
            }
            command => panic!("unexpected request {command}"),
        };
        write_dap_frame(output, &reply(&req, body))?;
    }
    Ok(())
}
