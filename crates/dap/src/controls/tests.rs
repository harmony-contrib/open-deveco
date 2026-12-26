use super::*;
use crate::{
    cdp_bridge::{CdpClient, read_ws_frame, write_ws_frame},
    dap_client::{read_dap_frame, write_dap_frame},
};
use open_deveco_core::{DapService, DebugSessionConfig};
use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    thread,
    time::{Duration, Instant},
};

fn pause(dap: &DapManager, sid: &str, after: u64) -> DebugSessionSnapshot {
    let start = Instant::now();
    loop {
        let s = dap.snapshot(sid).unwrap();
        if s.revision > after && s.selected_frame_id.is_some() {
            return s;
        }
        assert!(start.elapsed().as_secs() < 4, "{:?}", s.console_lines);
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn negotiated_execution_requests_temporarily_replace_then_restore_breakpoints() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut sets = Vec::new();
        let mut scopes = 0;
        let mut requests = Vec::new();
        while let Some(r) = read_dap_frame(&mut reader).unwrap() {
            let cmd = r["command"].as_str().unwrap();
            let a = &r["arguments"];
            let body = match cmd {
                "initialize" => {
                    json!({"supportsRestartFrame":true,"supportsGotoTargetsRequest":true,"supportsConfigurationDoneRequest":true})
                }
                "attach" => {
                    write_dap_frame(&mut stream, &json!({"type":"event","event":"initialized"}))
                        .unwrap();
                    json!({})
                }
                "setBreakpoints" => {
                    sets.push(a["breakpoints"].clone());
                    json!({"breakpoints":[{"verified":true}]})
                }
                "threads" => json!({"threads":[{"id":5,"name":"main"}]}),
                "stackTrace" => {
                    json!({"stackFrames":[{"id":17,"name":"call(int)","moduleId":"engine","line":8},{"id":18,"name":"entry","canRestart":false}]})
                }
                "scopes" => {
                    scopes += 1;
                    json!({"scopes":[{"name":"local","variablesReference":10}]})
                }
                "variables" if a["variablesReference"] == 10 => {
                    json!({"variables":[{"name":"p","value":"Point","variablesReference":11}]})
                }
                "variables" => {
                    json!({"variables":[{"name":"x","value":"42"},{"name":"id","value":"42","type":"string"}]})
                }
                "evaluate" => {
                    json!({"result":"Point","type":"struct Point","variablesReference":11})
                }
                "restartFrame" => {
                    assert_eq!(a, &json!({"frameId":17}));
                    requests.push("restart");
                    json!({})
                }
                "gotoTargets" => {
                    assert_eq!(a, &json!({"source":{"path":"main.cpp"},"line":9}));
                    json!({"targets":[{"line":8,"id":1},{"line":9,"id":29}]})
                }
                "goto" => {
                    assert_eq!(a, &json!({"threadId":5,"targetId":29}));
                    requests.push("goto");
                    json!({})
                }
                "continue" => {
                    requests.push("continue");
                    json!({})
                }
                _ => json!({}),
            };
            write_dap_frame(&mut stream,&json!({"type":"response","command":cmd,"request_seq":r["seq"],"success":true,"body":body})).unwrap();
            if cmd == "disconnect" {
                break;
            }
            if matches!(
                cmd,
                "configurationDone" | "restartFrame" | "goto" | "continue"
            ) {
                write_dap_frame(&mut stream,&json!({"type":"event","event":"stopped","body":{"threadId":5,"reason":"step"}})).unwrap();
            }
        }
        assert_eq!(requests, ["restart", "goto", "continue"]);
        assert_eq!(scopes, 2, "no evaluation while muted");
        assert_eq!(
            sets,
            [
                json!([{"line":8,"condition":"x"}]),
                json!([{"line":10}]),
                json!([{"line":8,"condition":"x"}])
            ]
        );
    });
    let dap = DapManager::new();
    let file = PathBuf::from("main.cpp");
    let h = dap
        .connect_dap_tcp(
            &addr,
            DebugSessionConfig {
                initial_breakpoints: vec![SourceBreakpoint {
                    file: file.clone(),
                    line: 8,
                    condition: Some("x".into()),
                    ..Default::default()
                }],
                ..Default::default()
            },
        )
        .unwrap();
    let sid = &h.session_id;
    let s = pause(&dap, sid, 0);
    assert!(s.capabilities.restart_frame && s.capabilities.goto_targets);
    assert_eq!(s.frames[0].module.as_deref(), Some("engine"));
    assert!(
        dap.execution_control(sid, DebugExecutionControl::RestartFrame(18))
            .is_err()
    );
    let object: Value = serde_json::from_str(&dap.variable_json(sid, 10, "p").unwrap()).unwrap();
    assert_eq!(object, json!({"x":42,"id":"42"}));
    let hovered = dap.hover_variable(sid, 17, "p").unwrap();
    assert_eq!(hovered.name, "p");
    assert_eq!(hovered.variables_reference, 11);
    let evaluated = dap.evaluate_variable(sid, Some(17), "p").unwrap();
    assert_eq!(evaluated.value, "Point");
    assert_eq!(evaluated.var_type.as_deref(), Some("struct Point"));
    assert_eq!(evaluated.variables_reference, 11);
    dap.variable_display(
        sid,
        VariableDisplayOptions {
            mute: true,
            ..Default::default()
        },
    )
    .unwrap();
    for op in [
        DebugExecutionControl::RestartFrame(17),
        DebugExecutionControl::SetExecutionPoint {
            file: file.clone(),
            line: 9,
        },
        DebugExecutionControl::RunToCursor {
            file,
            line: 10,
            force: true,
        },
    ] {
        let previous = dap.snapshot(sid).unwrap().revision;
        dap.execution_control(sid, op).unwrap();
        let s = pause(&dap, sid, previous);
        assert!(s.variables.is_empty());
    }
    dap.variable_display(sid, Default::default()).unwrap();
    assert_eq!(dap.snapshot(sid).unwrap().variables.len(), 1);
    dap.stop_session(&h).unwrap();
    server.join().unwrap();
}

#[test]
fn cdp_restart_uses_runtime_frame_id_or_ark_drop_protocol() {
    for ark in [false, true] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(socket.try_clone().unwrap());
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line == "\r\n" {
                    break;
                }
            }
            socket.write_all(b"HTTP/1.1 101 Switching Protocols\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\r\n").unwrap();
            while let Some((1, message)) = read_ws_frame(&mut reader).unwrap() {
                let r: Value = serde_json::from_slice(&message).unwrap();
                let cmd = r["method"].as_str().unwrap();
                let data = if cmd == "Debugger.enable" && ark {
                    json!({"protocols":["dropFrame"]})
                } else {
                    json!({})
                };
                write_ws_frame(
                    &mut socket,
                    1,
                    &serde_json::to_vec(&json!({"id":r["id"],"result":data})).unwrap(),
                )
                .unwrap();
                if cmd == "Runtime.runIfWaitingForDebugger" {
                    write_ws_frame(&mut socket,1,&serde_json::to_vec(&json!({"method":"Debugger.paused","params":{"callFrames":[{"callFrameId":"frame#1","functionName":"foo"},{"callFrameId":"frame#2"}]}})).unwrap()).unwrap();
                } else if matches!(cmd, "Debugger.dropFrame" | "Debugger.restartFrame") {
                    if ark {
                        assert_eq!(cmd, "Debugger.dropFrame");
                        assert_eq!(r["params"], json!({"droppedDepth":1}));
                    } else {
                        assert_eq!(cmd, "Debugger.restartFrame");
                        assert_eq!(
                            r["params"],
                            json!({"callFrameId":"frame#1","mode":"StepInto"})
                        );
                    }
                    return;
                }
            }
            panic!("missing restart");
        });
        let (api, events) = CdpClient::connect(port).unwrap();
        api.enable().unwrap();
        let snapshot = std::sync::Arc::default();
        let event = events.recv_timeout(Duration::from_secs(3)).unwrap();
        crate::cdp_bridge::apply_cdp_event(&api, None, &event, &snapshot);
        let frame = snapshot.lock().unwrap().selected_frame_id.unwrap();
        api.restart(frame).unwrap();
        server.join().unwrap();
    }
}

#[test]
fn set_source_breakpoints_propagates_verification_messages_events_and_errors() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let (event_tx, event_rx) = std::sync::mpsc::channel::<()>();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut set_calls = 0usize;
        while let Some(req) = read_dap_frame(&mut reader).unwrap() {
            let cmd = req["command"].as_str().unwrap_or("");
            match cmd {
                "initialize" => {
                    write_dap_frame(
                        &mut stream,
                        &json!({"type":"response","request_seq":req["seq"],"command":cmd,"success":true,"body":{}}),
                    )
                    .unwrap();
                    write_dap_frame(&mut stream, &json!({"type":"event","event":"initialized"}))
                        .unwrap();
                }
                "attach" | "configurationDone" => {
                    write_dap_frame(
                        &mut stream,
                        &json!({"type":"response","request_seq":req["seq"],"command":cmd,"success":true,"body":{}}),
                    )
                    .unwrap();
                }
                "threads" => {
                    write_dap_frame(
                        &mut stream,
                        &json!({"type":"response","request_seq":req["seq"],"command":cmd,"success":true,"body":{"threads":[{"id":1,"name":"main"}]}}),
                    )
                    .unwrap();
                }
                "setBreakpoints" => {
                    set_calls += 1;
                    let source_path = req["arguments"]["source"]["path"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned();
                    if set_calls == 1 {
                        write_dap_frame(
                            &mut stream,
                            &json!({
                                "type": "response",
                                "request_seq": req["seq"],
                                "command": cmd,
                                "success": true,
                                "body": {
                                    "breakpoints": [
                                        { "id": 1, "verified": true, "line": 4 },
                                        { "id": 2, "verified": false, "line": 8, "message": "No executable code" }
                                    ]
                                }
                            }),
                        )
                        .unwrap();
                    } else if set_calls == 2 {
                        write_dap_frame(
                            &mut stream,
                            &json!({
                                "type": "response",
                                "request_seq": req["seq"],
                                "command": cmd,
                                "success": false,
                                "message": "adapter busy"
                            }),
                        )
                        .unwrap();
                        write_dap_frame(
                            &mut stream,
                            &json!({
                                "type": "event",
                                "event": "breakpoint",
                                "body": {
                                    "reason": "changed",
                                    "breakpoint": {
                                        "source": { "path": source_path },
                                        "line": 8,
                                        "verified": true
                                    }
                                }
                            }),
                        )
                        .unwrap();
                        let _ = event_rx.recv_timeout(Duration::from_secs(2));
                        write_dap_frame(
                            &mut stream,
                            &json!({
                                "type": "event",
                                "event": "breakpoint",
                                "body": {
                                    "reason": "changed",
                                    "breakpoint": {
                                        "source": { "path": source_path },
                                        "line": 8,
                                        "verified": false,
                                        "message": "Source unloaded"
                                    }
                                }
                            }),
                        )
                        .unwrap();
                    }
                }
                "disconnect" => {
                    write_dap_frame(
                        &mut stream,
                        &json!({"type":"response","request_seq":req["seq"],"command":cmd,"success":true,"body":{}}),
                    )
                    .unwrap();
                    break;
                }
                other => panic!("unexpected {other}"),
            }
        }
    });

    let dap = DapManager::new();
    let file = std::env::temp_dir().join("dap-bp-verification-test.ets");
    let points = vec![
        SourceBreakpoint {
            file: file.clone(),
            line: 4,
            ..Default::default()
        },
        SourceBreakpoint {
            file: file.clone(),
            line: 8,
            ..Default::default()
        },
    ];
    let h = dap
        .connect_dap_tcp(&addr, DebugSessionConfig::default())
        .unwrap();
    let sid = &h.session_id;
    let first = dap.set_source_breakpoints(sid, &file, &points).unwrap();
    assert!(first[0].verified);
    assert_eq!(first[0].verification_message, None);
    assert!(!first[1].verified);
    assert_eq!(
        first[1].verification_message.as_deref(),
        Some("No executable code")
    );

    let err = dap.set_source_breakpoints(sid, &file, &points).unwrap_err();
    assert!(err.to_string().contains("adapter busy"), "{err}");

    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        if let Some(snap) = dap.snapshot(sid)
            && snap.breakpoints.len() == 2
            && snap.breakpoints[1].verified
            && snap.breakpoints[1].verification_message.is_none()
        {
            break;
        }
        assert!(Instant::now() < deadline, "breakpoint event did not bind");
        thread::sleep(Duration::from_millis(5));
    }
    let _ = event_tx.send(());
    loop {
        if let Some(snap) = dap.snapshot(sid)
            && snap.breakpoints.len() == 2
            && !snap.breakpoints[1].verified
            && snap.breakpoints[1].verification_message.as_deref() == Some("Source unloaded")
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "breakpoint event did not unverify"
        );
        thread::sleep(Duration::from_millis(5));
    }
    dap.stop_session(&h).unwrap();
    server.join().unwrap();
}
