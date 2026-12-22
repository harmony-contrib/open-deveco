//! Exercise the same request/response and asynchronous stop path as lldb-dap.
use crate::{
    DapManager,
    dap_client::{read_dap_frame, write_dap_frame},
};
use open_deveco_core::{
    DapService, DebugCommand as Command, DebugResponse as Reply, DebugSessionConfig, WatchAccess,
};
use serde_json::json;
use std::{
    io::BufReader,
    net::TcpListener,
    thread,
    time::{Duration, Instant},
};
#[test]
fn step_targets_native_views_and_data_breakpoints_use_the_selected_stop() {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut stepped = false;
        let mut watched = false;
        let mut written = false;
        let mut symbols = Vec::new();
        let mut got_hex = false;
        while let Some(req) = read_dap_frame(&mut reader).unwrap() {
            let args = &req["arguments"];
            let command = req["command"].as_str().unwrap();
            let body = match command {
                "initialize" => {
                    json!({"supportsReadMemoryRequest":true,"supportsWriteMemoryRequest":true,"supportsValueFormattingOptions":true,"supportsInstructionBreakpoints":true,"supportsFunctionBreakpoints":true,"exceptionBreakpointFilters":[{"filter":"cpp_catch"},{"filter":"cpp_throw"}],"supportsDisassembleRequest":true,"supportsStepInTargetsRequest":true,"supportsDataBreakpoints":true})
                }
                "attach" => {
                    write_dap_frame(&mut stream,&json!({"type":"event","event":"stopped","body":{"threadId":2,"reason":"breakpoint"}})).unwrap();
                    json!({})
                }
                "threads" => json!({"threads":[{"id":2,"name":"main"}]}),
                "stackTrace" => {
                    assert_eq!(args["levels"], 64);
                    if args["startFrame"] == 0 {
                        json!({"totalFrames":2,"stackFrames":[{"id":4,"line":3,"column":1,"name":"add","instructionPointerReference":"0x100"}]})
                    } else {
                        assert_eq!(args["startFrame"], 1);
                        json!({"totalFrames":2,"stackFrames":[{"id":5,"line":7,"column":1,"name":"caller"}]})
                    }
                }
                "scopes" => json!({"scopes":[{"name":"Registers","variablesReference":20}]}),
                "variables" => {
                    assert_eq!(args["count"], 128);
                    got_hex |= args["format"]["hex"] == true;
                    if args["start"] == 0 {
                        json!({"variables":(0..128).map(|i|json!({"name":if i==0{"pc".into()}else{format!("item{i}")},"value":"0x100","variablesReference":0})).collect::<Vec<_>>()})
                    } else {
                        assert_eq!(args["start"], 128);
                        json!({"variables":[{"name":"last","value":"0x101","variablesReference":0}]})
                    }
                }
                "readMemory" => {
                    assert_eq!(args["count"], 2);
                    json!({"address":"0x100","data":if written {"AwQ="} else {"AQI="}})
                }
                "writeMemory" => {
                    assert_eq!(
                        *args,
                        json!({"memoryReference":"0x100","offset":0,"allowPartial":false,"data":"AwQ="})
                    );
                    written = true;
                    json!({"bytesWritten":2})
                }
                "setExceptionBreakpoints" => {
                    assert_eq!(args["filters"], json!(["cpp_throw"]));
                    json!({})
                }
                "setFunctionBreakpoints" | "setInstructionBreakpoints" => {
                    let bps = &args["breakpoints"];
                    if !bps.as_array().unwrap().is_empty() {
                        assert_eq!(
                            bps[0],
                            if command == "setFunctionBreakpoints" {
                                json!({"name":"add"})
                            } else {
                                json!({"instructionReference":"0x100"})
                            }
                        );
                    }
                    symbols.push(bps.as_array().unwrap().len());
                    json!({"breakpoints":[{"id":77,"verified":true}]})
                }
                "disassemble" => {
                    assert_eq!(args["instructionCount"], 1);
                    json!({"instructions":[{"address":"0x100","instruction":"ret"}]})
                }
                "dataBreakpointInfo" => {
                    assert_eq!(args["variablesReference"], 20);
                    json!({"dataId":"byte","accessTypes":["write"]})
                }
                "setDataBreakpoints" => {
                    if watched {
                        assert_eq!(args["breakpoints"], json!([]));
                        json!({"breakpoints":[]})
                    } else {
                        watched = true;
                        assert_eq!(
                            args["breakpoints"],
                            json!([{"dataId":"byte","accessType":"write"}])
                        );
                        json!({"breakpoints":[{"verified":true}]})
                    }
                }
                "stepInTargets" => {
                    assert_eq!(args["frameId"], 4);
                    json!({"targets":[{"id":3,"label":"add"},{"id":5,"label":"multiply"}]})
                }
                "stepIn" => {
                    assert_eq!(args["targetId"], 5);
                    assert_eq!(args["threadId"], 2);
                    stepped = true;
                    json!({})
                }
                "disconnect" => json!({}),
                other => panic!("unexpected request: {other}"),
            };
            write_dap_frame(&mut stream,&json!({"type":"response","success":true,"request_seq":req["seq"],"command":command,"body":body})).unwrap();
            if command == "disconnect" {
                break;
            }
        }
        assert!(stepped && watched && written && got_hex);
        assert_eq!(symbols, [1, 1, 0, 0, 1, 1]);
    });
    let dap = DapManager::new();
    let h = dap
        .connect_dap_tcp(
            &address,
            DebugSessionConfig {
                enable_native_lldb: true,
                pid: Some(9),
                ..Default::default()
            },
        )
        .unwrap();
    let id = &h.session_id;
    let deadline = Instant::now() + Duration::from_secs(3);
    let snapshot = loop {
        let s = dap.snapshot(id).unwrap();
        if s.selected_frame_id == Some(4) {
            break s;
        }
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(10));
    };
    assert!(snapshot.capabilities.supports_step_in_targets);
    assert!(snapshot.capabilities.supports_data_breakpoints);
    assert_eq!(
        snapshot.capabilities.supported_exception_filters,
        ["cpp_catch", "cpp_throw"]
    );
    let address = snapshot.frames[0].instruction_pointer.clone().unwrap();
    assert_eq!(snapshot.frames.len(), 2);
    assert_eq!(snapshot.children[&20].len(), 129);
    use open_deveco_core::{BreakpointTarget, SourceBreakpoint};
    let points = [
        BreakpointTarget::CppSymbol {
            symbol: "add".into(),
            module: None,
        },
        BreakpointTarget::Instruction {
            address: "0x100".into(),
        },
    ]
    .map(|target| SourceBreakpoint {
        target,
        line: 0,
        ..Default::default()
    });
    let updated = dap
        .set_source_breakpoints(id, std::path::Path::new(""), &points)
        .unwrap();
    assert!(updated.iter().all(|p| p.verified));
    dap.set_native_exceptions(id, false, true).unwrap();
    assert_eq!(dap.snapshot(id).unwrap().native_exceptions, (false, true));
    dap.mute_breakpoints(id, true).unwrap();
    let muted = dap.snapshot(id).unwrap();
    assert!(muted.breakpoints_muted && muted.breakpoints.iter().all(|p| p.enabled && !p.verified));
    dap.mute_breakpoints(id, false).unwrap();
    dap.variable_display(
        id,
        open_deveco_core::VariableDisplayOptions {
            hex: true,
            ..Default::default()
        },
    )
    .unwrap();
    let snapshot = dap.snapshot(id).unwrap();
    let send = |cmd| dap.debug_command(id, snapshot.revision, cmd).unwrap();
    assert!(
        dap.debug_command(id, snapshot.revision + 1, Command::StepTargets)
            .is_err()
    );
    assert_eq!(
        send(Command::ReadMemory {
            address: address.clone(),
            offset: 0,
            count: 2
        }),
        Reply::Memory {
            address: address.clone(),
            bytes: vec![1, 2],
            unreadable: 0
        }
    );
    let change = Command::WriteMemory {
        address: address.clone(),
        offset: 0,
        bytes: vec![3, 4],
    };
    assert!(
        dap.debug_command(id, snapshot.revision + 1, change.clone())
            .is_err()
    );
    assert_eq!(
        send(change),
        Reply::Memory {
            address: address.clone(),
            bytes: vec![3, 4],
            unreadable: 0
        }
    );
    assert_eq!(
        send(Command::Disassemble {
            address: address.clone(),
            offset: 0,
            count: 1
        }),
        Reply::Instructions(vec![(address, "ret".into())])
    );
    assert!(
        dap.debug_command(
            id,
            snapshot.revision,
            Command::Watch {
                parent: 20,
                name: "pc".into(),
                access: WatchAccess::Read
            }
        )
        .is_err()
    );
    assert!(dap.snapshot(id).unwrap().data_breakpoints.is_empty());
    assert_eq!(
        send(Command::Watch {
            parent: 20,
            name: "pc".into(),
            access: WatchAccess::Write
        }),
        Reply::Done
    );
    assert_eq!(dap.snapshot(id).unwrap().data_breakpoints.len(), 1);
    send(Command::RemoveWatch("byte".into()));
    assert!(dap.snapshot(id).unwrap().data_breakpoints.is_empty());
    assert!(matches!(send(Command::StepTargets),Reply::StepTargets(t) if t.len()==2));
    assert!(
        dap.debug_command(id, snapshot.revision, Command::StepInto(99))
            .is_err()
    );
    send(Command::StepInto(5));
    dap.stop_session(&h).unwrap();
    server.join().unwrap();
}

#[test]
fn legacy_lldb_core_uses_numeric_command_arguments_and_keeps_the_faulting_thread() {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        while let Some(req) = read_dap_frame(&mut reader).unwrap() {
            let cmd = req["command"].as_str().unwrap();
            let args = &req["arguments"];
            let body = match cmd {
                "initialize" | "disconnect" => json!({}),
                "attach" => {
                    for thread_id in [11, 12] {
                        let stop = json!({"type":"event","event":"stopped","body":{"threadId":thread_id,"reason":"exception","preserveFocusHint":thread_id==12}});
                        write_dap_frame(&mut stream, &stop).unwrap();
                    }
                    json!({})
                }
                "threads" => json!({"threads":[{"id":11,"name":"main"},{"id":12,"name":"worker"}]}),
                "stackTrace" => {
                    assert_eq!(args["threadId"], 11);
                    json!({"stackFrames":[{"id":7,"name":"start","line":1,"column":1}]})
                }
                "scopes" => json!({"scopes":[]}),
                "evaluate" => {
                    assert_eq!(args["frameId"], 7);
                    let reply = match args["expression"].as_str().unwrap() {
                        "$pc" => "4194304",
                        "\x60memory read --format x --size 1 --count 2 0x40000f" => {
                            "0x0040000f: 0xaa 0xbb\n"
                        }
                        "\x60target list" => {
                            "* target #1: <none> ( arch=aarch64-*-linux, platform=host )\n"
                        }
                        "\x60disassemble --start-address 0x400004 --count 1" => {
                            "->  0x400004: ret\n"
                        }
                        other => panic!("Unexpected LLDB expression {other}"),
                    };
                    json!({"result":reply,"variablesReference":0})
                }
                other => panic!("Unexpected DAP command {other}"),
            };
            let response = json!({"type":"response","success":true,"request_seq":req["seq"],"command":cmd,"body":body});
            write_dap_frame(&mut stream, &response).unwrap();
            if cmd == "disconnect" {
                break;
            }
        }
    });
    let dap = DapManager::new();
    let h = dap
        .connect_dap_tcp(
            &address,
            DebugSessionConfig {
                enable_native_lldb: true,
                core_dump: Some(std::env::current_exe().unwrap()),
                ..Default::default()
            },
        )
        .unwrap();
    let id = &h.session_id;
    let deadline = Instant::now() + Duration::from_secs(3);
    let s = loop {
        let s = dap.snapshot(id).unwrap();
        if s.selected_frame_id == Some(7) {
            break s;
        }
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(10));
    };
    assert!(s.offline);
    assert_eq!(s.capabilities, Default::default());
    assert_eq!(s.active_thread_id, Some(11));
    assert_eq!(s.frames[0].instruction_pointer.as_deref(), Some("0x400000"));
    assert!(dap.set_variable(id, 2, "x", "1").is_err());
    assert!(dap.continue_execution(id).is_err());
    let cmd = |c| dap.debug_command(id, s.revision, c);
    assert!(
        cmd(Command::ReadMemory {
            address: "0x400000;continue".into(),
            offset: 0,
            count: 2
        })
        .is_err()
    );
    assert_eq!(
        cmd(Command::ReadMemory {
            address: "0x400000".into(),
            offset: 15,
            count: 2
        })
        .unwrap(),
        Reply::Memory {
            address: "0x40000f".into(),
            bytes: vec![170, 187],
            unreadable: 0
        }
    );
    assert_eq!(
        cmd(Command::Disassemble {
            address: "4194304".into(),
            offset: 1,
            count: 1
        })
        .unwrap(),
        Reply::Instructions(vec![("0x400004".into(), "ret".into())])
    );
    dap.stop_session(&h).unwrap();
    server.join().unwrap();
}

#[test]
fn unsupported_requests_never_reach_dap_until_the_adapter_advertises_them() {
    use open_deveco_core::{CoreError, ExceptionBreakpoints};
    for native in [false, true] {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut advertised = false;
            while let Some(req) = read_dap_frame(&mut reader).unwrap() {
                let command = req["command"].as_str().unwrap();
                let body = match command {
                    "initialize" => json!({"supportsRestartFrame":true}),
                    "attach" => {
                        // No filters and no configurationDone: don't wait for initialized.
                        write_dap_frame(&mut stream,&json!({"type":"event","event":"stopped","body":{"threadId":2,"reason":"breakpoint"}})).unwrap();
                        json!({})
                    }
                    "threads" => json!({"threads":[{"id":2,"name":"main"}]}),
                    "stackTrace" => {
                        json!({"stackFrames":[{"id":4,"line":3,"column":1,"name":"entry","instructionPointerReference":"0x100"}]})
                    }
                    "scopes" => json!({"scopes":[]}),
                    "setBreakpoints" => {
                        advertised = true;
                        write_dap_frame(
                            &mut stream,
                            &json!({
                                "type":"event", "event":"capabilities",
                                "body":{"capabilities":{
                                    "supportsStepInTargetsRequest":true,
                                    "exceptionBreakpointFilters":[{"filter":"uncaught"}]
                                }}
                            }),
                        )
                        .unwrap();
                        json!({"breakpoints":[]})
                    }
                    "stepInTargets" if advertised => json!({"targets":[]}),
                    "setExceptionBreakpoints" if advertised => {
                        assert_eq!(req["arguments"]["filters"], json!(["uncaught"]));
                        json!({})
                    }
                    "disconnect" => json!({}),
                    other => panic!("Unexpected DAP request: {other}"),
                };
                write_dap_frame(&mut stream,&json!({"type":"response","success":true,"request_seq":req["seq"],"command":command,"body":body})).unwrap();
                if command == "disconnect" {
                    break;
                }
            }
        });
        let dap = DapManager::new();
        let h = dap
            .connect_dap_tcp(
                &address,
                DebugSessionConfig {
                    enable_native_lldb: native,
                    pid: Some(9),
                    exceptions: ExceptionBreakpoints::All,
                    ..Default::default()
                },
            )
            .unwrap();
        let id = &h.session_id;
        let pause = |available: bool| {
            let deadline = Instant::now() + Duration::from_secs(3);
            loop {
                let s = dap.snapshot(id).unwrap();
                if s.selected_frame_id == Some(4)
                    && s.capabilities.supports_step_in_targets == available
                {
                    break s;
                }
                assert!(Instant::now() < deadline);
                thread::sleep(Duration::from_millis(10));
            }
        };
        let s = pause(false);
        assert_eq!(s.exception_mode, ExceptionBreakpoints::None);
        assert!(!s.capabilities.supports_data_breakpoints);
        for command in [
            Command::StepTargets,
            Command::StepInto(1),
            Command::Watch {
                parent: 1,
                name: "v".into(),
                access: WatchAccess::Write,
            },
            Command::RemoveWatch("x".into()),
        ] {
            assert!(matches!(
                dap.debug_command(id, s.revision, command),
                Err(CoreError::InvalidInput(_))
            ));
        }
        dap.set_exception_breakpoints(id, ExceptionBreakpoints::None)
            .unwrap();
        assert!(
            dap.set_exception_breakpoints(id, ExceptionBreakpoints::All)
                .is_err()
        );

        let source = if native { "test.cpp" } else { "test.ets" };
        dap.set_source_breakpoints(id, std::path::Path::new(source), &[])
            .unwrap();
        let updated = pause(true);
        assert_ne!(updated.revision, s.revision);
        assert!(updated.capabilities.restart_frame);
        assert!(
            dap.set_exception_breakpoints(id, ExceptionBreakpoints::All)
                .is_err()
        );
        dap.set_exception_breakpoints(id, ExceptionBreakpoints::Uncaught)
            .unwrap();
        assert_eq!(
            dap.snapshot(id).unwrap().exception_mode,
            ExceptionBreakpoints::Uncaught
        );
        assert_eq!(
            dap.debug_command(id, updated.revision, Command::StepTargets)
                .unwrap(),
            Reply::StepTargets(vec![])
        );
        dap.stop_session(&h).unwrap();
        server.join().unwrap();
    }
}

#[test]
fn thread_stacks_snapshots_each_thread_without_changing_the_selected_stop() {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut stack_requests = Vec::new();
        while let Some(req) = read_dap_frame(&mut reader).unwrap() {
            let cmd = req["command"].as_str().unwrap();
            let args = &req["arguments"];
            let body = match cmd {
                "initialize" => json!({}),
                "attach" => {
                    write_dap_frame(
                        &mut stream,
                        &json!({"type":"event","event":"stopped","body":{"threadId":2,"reason":"breakpoint"}}),
                    )
                    .unwrap();
                    json!({})
                }
                "threads" => json!({"threads":[{"id":2,"name":"main"},{"id":3,"name":"worker"}]}),
                "stackTrace" => {
                    let thread = args["threadId"].as_i64().unwrap();
                    stack_requests.push(thread);
                    if thread == 2 {
                        json!({"stackFrames":[{"id":4,"name":"run","source":{"path":"/tmp/a.ets"},"line":3,"column":1}]})
                    } else {
                        json!({"stackFrames":[{"id":5,"name":"work","source":{"path":"/tmp/b.ets"},"line":7,"column":2}]})
                    }
                }
                "scopes" => json!({"scopes":[]}),
                "evaluate" => json!({"result":"42"}),
                "disconnect" => json!({}),
                other => panic!("unexpected request: {other}"),
            };
            write_dap_frame(
                &mut stream,
                &json!({"type":"response","success":true,"request_seq":req["seq"],"command":cmd,"body":body}),
            )
            .unwrap();
            if cmd == "disconnect" {
                break;
            }
        }
        stack_requests
    });
    let dap = DapManager::new();
    let h = dap
        .connect_dap_tcp(
            &address,
            DebugSessionConfig {
                enable_native_lldb: true,
                pid: Some(9),
                ..Default::default()
            },
        )
        .unwrap();
    let id = &h.session_id;
    let deadline = Instant::now() + Duration::from_secs(3);
    let snapshot = loop {
        let s = dap.snapshot(id).unwrap();
        if s.selected_frame_id == Some(4) {
            break s;
        }
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(10));
    };
    let stacks = dap.thread_stacks(id, snapshot.revision).unwrap();
    assert_eq!(stacks.len(), 2);
    assert_eq!(stacks[0].0.name, "main");
    assert_eq!(stacks[0].1[0].name, "run");
    assert_eq!(stacks[1].0.name, "worker");
    assert_eq!(stacks[1].1[0].name, "work");
    assert_eq!(
        stacks[1].1[0].file.as_deref(),
        Some(std::path::Path::new("/tmp/b.ets"))
    );
    assert!(dap.thread_stacks(id, snapshot.revision + 1).is_err());
    let after = dap.snapshot(id).unwrap();
    assert_eq!(after.selected_frame_id, Some(4));
    assert_eq!(after.active_thread_id, Some(2));
    assert_eq!(after.frames.len(), 1);
    let variable = open_deveco_core::DebugVariable {
        memory_reference: None,
        name: "answer".into(),
        value: "42".into(),
        var_type: Some("int".into()),
        variables_reference: 0,
    };
    assert_eq!(dap.variable_json_at(id, 0, &variable).unwrap(), "42");
    dap.stop_session(&h).unwrap();
    let stack_requests = server.join().unwrap();
    assert!(stack_requests.contains(&2));
    assert!(stack_requests.contains(&3));
}
