//! `open-deveco-dap` 独立调试会话管理模块。
//!
//! 双模式后端支持：
//! 1. 标准 DAP 客户端（Stdio/TCP）驱动 `ohosvscode/arkts-dap` 或 NDK `lldb-dap`；
//! 2. 内置纯 Rust ArkJS CDP WebSocket 客户端直连 `hdc fport tcp:<port> ark:<pid>@Debugger`。

pub mod cdp_bridge;
pub mod dap_client;

mod adapter;
mod commands;
#[cfg(test)]
mod commands_roundtrip;
mod controls;
mod inspection;
mod launch;
mod manager;
mod native;
mod native_inspection;
mod orchestration;
mod points;
mod schema;
mod service;
mod source_map;

pub use manager::DapManager;

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::path::PathBuf;
    use std::thread;
    use std::time::Duration;

    use open_deveco_core::{
        CoreError, DapService, DebugBackendKind, DebugSessionConfig, DebugSessionStatus,
        ExceptionBreakpoints, SourceBreakpoint,
    };
    use serde_json::json;

    use super::*;
    use dap_client::{read_dap_frame, write_dap_frame};

    #[test]
    fn missing_adapter_and_port_reports_clear_error() {
        let dap = DapManager::new();
        let err = dap
            .start_session(DebugSessionConfig {
                device_id: "emulator-1".into(),
                bundle_name: "com.example.app".into(),
                ability_name: Some("EntryAbility".into()),
                enable_native_lldb: false,
                ..DebugSessionConfig::default()
            })
            .expect_err("offline session without adapter or port should error cleanly");
        assert!(matches!(err, CoreError::ProcessFailed(_)));
    }

    #[test]
    fn dap_client_handles_handshake_breakpoints_pause_variables_and_eval() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let addr = listener.local_addr().unwrap().to_string();

        let server_thread = thread::spawn(move || {
            let (stream, _) = listener.accept().expect("accept client");
            let mut writer = stream.try_clone().unwrap();
            let mut reader = BufReader::new(stream);
            let mut seq = 1i64;
            let mut count = 6;
            let mut exception_requests = 0;
            while let Ok(Some(req)) = read_dap_frame(&mut reader) {
                let req_seq = req.get("seq").and_then(|v| v.as_i64()).unwrap_or(0);
                let cmd = req.get("command").and_then(|v| v.as_str()).unwrap_or("");
                let body = match cmd {
                    "initialize" => json!({ "supportsConfigurationDoneRequest": true,
                        "exceptionBreakpointFilters":[{"filter":"caught"},{"filter":"uncaught"}] }),
                    "attach" => {
                        write_dap_frame(
                            &mut writer,
                            &json!({"type":"event","event":"initialized"}),
                        )
                        .unwrap();
                        json!({})
                    }
                    "setExceptionBreakpoints" => {
                        let expected = match exception_requests {
                            0 => json!(["uncaught"]),
                            1 => json!(["caught", "uncaught"]),
                            _ => json!([]),
                        };
                        assert_eq!(req["arguments"]["filters"], expected);
                        exception_requests += 1;
                        json!({})
                    }
                    "threads" => {
                        json!({"threads":[{"id":1,"name":"main"},{"id":2,"name":"TaskPool"}]})
                    }
                    "setVariable" => {
                        assert_eq!(
                            req["arguments"],
                            json!({"variablesReference":105,"name":"count","value":"9"})
                        );
                        count = 9;
                        json!({"value":"9"})
                    }
                    "setBreakpoints" => {
                        assert_eq!(
                            req["arguments"]["breakpoints"],
                            json!([{"line":12,"condition":"count > 5","hitCondition":"2"},{"line":13,"logMessage":"now {count}"}])
                        );
                        json!({"breakpoints":[{"verified":true,"line":12},{"verified":true,"line":13}]})
                    }
                    "configurationDone" => {
                        write_dap_frame(
                            &mut writer,
                            &json!({
                                "seq": seq,
                                "type": "response",
                                "request_seq": req_seq,
                                "command": cmd,
                                "success": true,
                                "body": {}
                            }),
                        )
                        .unwrap();
                        seq += 1;
                        write_dap_frame(
                            &mut writer,
                            &json!({
                                "seq": seq,
                                "type": "event",
                                "event": "stopped",
                                "body": { "reason": "breakpoint", "threadId": 1 }
                            }),
                        )
                        .unwrap();
                        seq += 1;
                        continue;
                    }
                    "stackTrace" => json!({
                        "stackFrames": [{
                            "id": if req["arguments"]["threadId"]==1{10}else{20},
                            "name": "Index.build",
                            "source": { "path": "/tmp/Index.ets" },
                            "line": 12,
                            "column": 5
                        },{"id":11,"name":"caller","line":8}]
                    }),
                    "scopes" => json!({
                        "scopes": [{
                            "name": "Locals",
                            "variablesReference": 100,
                            "expensive": false
                        },{"name":"Closure","variablesReference":105},{"name":"Global","variablesReference":110,"expensive":true}]
                    }),
                    "variables" if req["arguments"]["variablesReference"] == 105 => {
                        json!({"variables":[{"name":"count","value":count.to_string()}]})
                    }
                    "variables" => json!({
                        "variables": [{
                            "name": "message",
                            "value": "'Hello World'",
                            "type": "string",
                            "variablesReference": 0
                        }]
                    }),
                    "evaluate" if req["arguments"]["expression"] == "count" => {
                        json!({"result":format!("{}:{count}",req["arguments"]["frameId"])})
                    }
                    "evaluate" => json!({ "result": "'Hello World'!" }),
                    "disconnect" => {
                        write_dap_frame(
                            &mut writer,
                            &json!({
                                "seq": seq,
                                "type": "response",
                                "request_seq": req_seq,
                                "command": cmd,
                                "success": true,
                                "body": {}
                            }),
                        )
                        .unwrap();
                        break;
                    }
                    _ => json!({}),
                };
                write_dap_frame(
                    &mut writer,
                    &json!({
                        "seq": seq,
                        "type": "response",
                        "request_seq": req_seq,
                        "command": cmd,
                        "success": true,
                        "body": body
                    }),
                )
                .unwrap();
                seq += 1;
            }
        });

        let dap = DapManager::new();
        let handle = dap
            .connect_dap_tcp(
                &addr,
                DebugSessionConfig {
                    device_id: "emu".into(),
                    bundle_name: "com.example.app".into(),
                    initial_breakpoints: vec![
                        SourceBreakpoint {
                            file: PathBuf::from("/tmp/Index.ets"),
                            line: 12,
                            condition: Some("count > 5".into()),
                            hit_condition: Some("2".into()),
                            ..Default::default()
                        },
                        SourceBreakpoint {
                            file: "/tmp/Index.ets".into(),
                            enabled: false,
                            ..Default::default()
                        },
                        SourceBreakpoint {
                            file: "/tmp/Index.ets".into(),
                            line: 13,
                            log_message: Some("now {count}".into()),
                            ..Default::default()
                        },
                    ],
                    watches: vec!["count".into()],
                    exceptions: ExceptionBreakpoints::Uncaught,
                    ..DebugSessionConfig::default()
                },
            )
            .expect("connect mock DAP");

        let mut paused = false;
        for _ in 0..30 {
            if let Some(snap) = dap.snapshot(&handle.session_id)
                && matches!(snap.status, DebugSessionStatus::Paused { .. })
                && !snap.variables.is_empty()
            {
                paused = true;
                assert!(
                    snap.capabilities
                        .supports_exceptions(ExceptionBreakpoints::All)
                );
                assert_eq!(snap.exception_mode, ExceptionBreakpoints::Uncaught);
                assert!(!snap.capabilities.supports_step_in_targets);
                assert!(!snap.capabilities.supports_data_breakpoints);
                assert_eq!(snap.frames[0].name, "Index.build");
                assert_eq!(snap.frames[0].line, 12);
                assert_eq!(snap.variables[0].name, "message");
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        assert!(
            paused,
            "mock DAP session should populate frames and variables"
        );
        let id = &handle.session_id;
        let snap = dap.snapshot(id).unwrap();
        dap.set_exception_breakpoints(id, ExceptionBreakpoints::All)
            .unwrap();
        assert_eq!(
            dap.snapshot(id).unwrap().exception_mode,
            ExceptionBreakpoints::All
        );
        dap.set_exception_breakpoints(id, ExceptionBreakpoints::None)
            .unwrap();
        assert_eq!(
            dap.snapshot(id).unwrap().exception_mode,
            ExceptionBreakpoints::None
        );
        assert_eq!(snap.scopes.len(), 3);
        assert_eq!(snap.children[&105][0].value, "6");
        assert!(
            !snap.breakpoints[1].enabled
                && !snap.breakpoints[1].verified
                && snap.breakpoints[2].verified
        );
        assert_eq!(dap.list_watch_results(id).unwrap()[0].value, "10:6");
        dap.select_frame(id, 11).unwrap();
        assert_eq!(dap.list_watch_results(id).unwrap()[0].value, "11:6");
        assert_eq!(dap.list_threads(id).unwrap()[1].name, "TaskPool");
        dap.switch_thread(id, 2).unwrap();
        dap.set_variable(id, 105, "count", "9").unwrap();
        assert_eq!(dap.expand_variables(id, 105).unwrap()[0].value, "9");
        assert_eq!(dap.list_watch_results(id).unwrap()[0].value, "20:9");
        assert_eq!(dap.hover(id, 20, "count").unwrap(), "20:9");
        assert!(dap.hover(id, 10, "count").is_err());
        let eval_res = dap
            .evaluate(&handle.session_id, None, "message + '!'")
            .expect("evaluate");
        assert_eq!(eval_res, "'Hello World'!");
        dap.stop_session(&handle).expect("stop DAP");
        server_thread.join().unwrap();
    }

    #[test]
    fn ark_cdp_websocket_bridge_handles_breakpoints_pause_and_resume() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind WS loopback");
        let port = listener.local_addr().unwrap().port();

        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept WS");
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            loop {
                line.clear();
                let n = reader.read_line(&mut line).unwrap();
                if n == 0 || line == "\r\n" {
                    break;
                }
            }
            stream
                .write_all(
                    b"HTTP/1.1 101 Switching Protocols\r\n\
                      Upgrade: websocket\r\n\
                      Connection: Upgrade\r\n\r\n",
                )
                .unwrap();

            fn send_server_ws<W: Write>(w: &mut W, payload: &[u8]) {
                let mut f = vec![0x81];
                if payload.len() <= 125 {
                    f.push(payload.len() as u8);
                } else {
                    f.push(126);
                    f.extend_from_slice(&(payload.len() as u16).to_be_bytes());
                }
                f.extend_from_slice(payload);
                w.write_all(&f).unwrap();
                w.flush().unwrap();
            }

            let mut stepped = false;
            let mut assigned = false;
            let mut resumes = 0;
            while let Ok(Some((opcode, raw))) = cdp_bridge::read_ws_frame(&mut reader) {
                if opcode == 0x8 {
                    break;
                }
                if opcode != 0x1 {
                    continue;
                }
                let msg: serde_json::Value = serde_json::from_slice(&raw).unwrap();
                let id = msg.get("id").and_then(|v| v.as_i64()).unwrap_or(0);
                let method = msg.get("method").and_then(|v| v.as_str()).unwrap_or("");
                let result = match method {
                    "Debugger.enable" if msg["sessionId"] == "worker" => json!({}),
                    "Debugger.enable" => {
                        send_server_ws(
                            &mut stream,
                            &serde_json::to_vec(&json!({ "id": id, "result": {} })).unwrap(),
                        );
                        send_server_ws(
                            &mut stream,
                            &serde_json::to_vec(&json!({
                                "method": "Debugger.paused",
                                "params": {
                                    "reason": "breakpoint",
                                    "asyncStackTrace":{"description":"await","callFrames":[{"functionName":"request","url":"/tmp/Async.ets","lineNumber":1,"columnNumber":3}],"parent":{"description":"TaskPool","callFrames":[{"functionName":"dispatch","lineNumber":2,"columnNumber":0}]}},
                                    "callFrames": [{
                                        "callFrameId": "cf-0",
                                        "functionName": "onClick",
                                        "url": "/tmp/Index.ets",
                                        "location": { "scriptId":"script", "lineNumber": 9, "columnNumber": 3 },
                                        "scopeChain": [{
                                            "type": "local",
                                            "object": { "objectId": "obj-1" }
                                        },{"type":"closure","object":{"objectId":"closure"}},{"type":"global","object":{"objectId":"global"}}]
                                    }]
                                }
                            }))
                            .unwrap(),
                        );
                        continue;
                    }
                    "Debugger.getPossibleBreakpoints"
                        if msg["params"]["start"]["scriptId"] == "bytecode" =>
                    {
                        json!({"locations":[
                            {"type":"call","scriptId":"bytecode","lineNumber":0,"columnNumber":2},
                            {"type":"call","scriptId":"bytecode","lineNumber":0,"columnNumber":8}
                        ]})
                    }
                    "Debugger.getPossibleBreakpoints" => {
                        assert_eq!(msg["params"]["start"]["scriptId"], "script");
                        assert_eq!(msg["params"]["end"]["lineNumber"], 10);
                        json!({"locations":[
                            {"type":"return","scriptId":"script","lineNumber":9,"columnNumber":4},
                            {"type":"call","scriptId":"script","lineNumber":10,"columnNumber":3}
                        ]})
                    }
                    "Debugger.getScriptSource" => {
                        assert_eq!(msg["params"]["scriptId"], "bytecode");
                        json!({"scriptSource":"  first(second())"})
                    }
                    "Debugger.stepInto" => {
                        stepped = true;
                        json!({})
                    }
                    "Debugger.setPauseOnExceptions" => {
                        assert_eq!(msg["params"]["state"], "all");
                        json!({})
                    }
                    "Debugger.setVariableValue" => {
                        assert_eq!(
                            msg["params"],
                            json!({"scopeNumber":0,"callFrameId":"cf-0","variableName":"count","newValue":{"value":43}})
                        );
                        assigned = true;
                        json!({})
                    }
                    "Debugger.setBreakpointByUrl" if msg["params"]["lineNumber"] == 10 => {
                        let guard = msg["params"]["condition"].as_str().unwrap();
                        assert!(
                            guard.contains("console.log(")
                                && guard.contains("String((count))")
                                && guard.ends_with("false)")
                        );
                        json!({"breakpointId":"bp-log","locations":[{"lineNumber":10}]})
                    }
                    "Debugger.resume" => {
                        resumes += 1;
                        if resumes == 1 {
                            send_server_ws(
                                &mut stream,
                                br#"{"method":"Target.detachedFromTarget","params":{"sessionId":"worker"}}"#,
                            );
                        }
                        if resumes <= 2 {
                            send_server_ws(
                                &mut stream,
                                &serde_json::to_vec(&json!({"method":"Debugger.resumed"})).unwrap(),
                            );
                            send_server_ws(&mut stream,&serde_json::to_vec(&json!({"method":"Debugger.paused","params":{"reason":"breakpoint","hitBreakpoints":["bp-1"],"callFrames":[{"callFrameId":"counted","functionName":format!("hit-{resumes}"),"url":"app.abc","location":{"scriptId":"bytecode","lineNumber":0,"columnNumber":2}}]}})).unwrap());
                        }
                        json!({})
                    }
                    "Debugger.setBreakpointByUrl" => {
                        assert_eq!(msg["params"]["condition"], "count > 5");
                        if msg["params"]["url"] == "app.abc" {
                            assert_eq!(msg["params"]["lineNumber"], 0);
                            assert_eq!(msg["params"]["columnNumber"], 2);
                        }
                        json!({ "breakpointId": "bp-1", "locations": [{ "lineNumber": 9 }] })
                    }
                    "Runtime.getProperties" => match msg["params"]["objectId"].as_str().unwrap() {
                        "obj-1" => {
                            json!({"result":[{"name":"count","value":{"type":"number","value":if assigned{43}else{42}}},{"name":"obj","value":{"type":"object","subtype":"map","objectId":"nested"}}]})
                        }
                        "nested" => {
                            json!({"internalProperties":[{"name":"[[Entries]]","value":{"type":"object","subtype":"array","objectId":"arr"}}]})
                        }
                        "arr" => json!({"result":[{"name":"0","value":{"value":1}}]}),
                        _ => json!({"result":[]}),
                    },
                    "Target.setAutoAttach" => {
                        send_server_ws(&mut stream,&serde_json::to_vec(&json!({"method":"Target.attachedToTarget","params":{"sessionId":"worker","targetInfo":{"title":"Worker"}}})).unwrap());
                        json!({})
                    }
                    "Debugger.evaluateOnCallFrame" => json!({
                        "result": { "type": "number", "value": 43 }
                    }),
                    _ => json!({}),
                };
                send_server_ws(
                    &mut stream,
                    &serde_json::to_vec(&json!({ "id": id, "result": result })).unwrap(),
                );
            }
            assert!(stepped);
        });

        let dap = DapManager::new();
        let handle = dap
            .start_session(DebugSessionConfig {
                device_id: "emu".into(),
                bundle_name: "com.example.app".into(),
                local_debug_port: Some(port),
                exceptions: ExceptionBreakpoints::All,
                initial_breakpoints: vec![SourceBreakpoint {
                    file: PathBuf::from("/tmp/Index.ets"),
                    line: 10,
                    condition: Some("count > 5".into()),
                    ..Default::default()
                }],
                ..DebugSessionConfig::default()
            })
            .expect("connect mock CDP");

        let mut hit = false;
        for _ in 0..30 {
            if let Some(snap) = dap.snapshot(&handle.session_id)
                && matches!(snap.status, DebugSessionStatus::Paused { .. })
                && !snap.variables.is_empty()
                && snap.threads.len() == 2
            {
                hit = true;
                assert_eq!(snap.backend, DebugBackendKind::ArkCdp);
                assert_eq!(snap.frames[0].line, 10);
                assert_eq!(snap.frames[1].origin, open_deveco_core::FrameOrigin::Async);
                assert_eq!(snap.frames[1].name, "[await] request");
                assert_eq!(snap.frames[1].line, 2);
                assert_eq!(snap.frames[2].name, "[TaskPool] dispatch");
                assert!(
                    dap.select_frame(&handle.session_id, snap.frames[1].id)
                        .is_err()
                );
                assert_eq!(snap.variables[0].name, "count");
                assert_eq!(snap.variables[0].value, "42");
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        assert!(hit, "CDP session should process Debugger.paused");
        let id = &handle.session_id;
        let snap = dap.snapshot(id).unwrap();
        assert!(snap.capabilities.supports_step_in_targets);
        assert!(!snap.capabilities.supports_data_breakpoints);
        assert!(
            snap.capabilities
                .supports_exceptions(ExceptionBreakpoints::Uncaught)
        );
        assert_eq!(snap.exception_mode, ExceptionBreakpoints::All);
        assert_eq!(
            dap.debug_command(
                id,
                snap.revision,
                open_deveco_core::DebugCommand::StepTargets
            )
            .unwrap(),
            open_deveco_core::DebugResponse::StepTargets(Vec::new())
        );
        assert_eq!(snap.scopes.len(), 3);
        let entries = dap
            .expand_variables(id, snap.variables[1].variables_reference)
            .unwrap();
        assert_eq!(entries[0].name, "[[Entries]]");
        assert_eq!(
            dap.expand_variables(id, entries[0].variables_reference)
                .unwrap()[0]
                .value,
            "1"
        );
        dap.set_variable(id, snap.scopes[0].variables_reference, "count", "43")
            .unwrap();
        assert_eq!(dap.snapshot(id).unwrap().variables[0].value, "43");
        let threads = dap.list_threads(id).unwrap();
        assert_eq!(threads[1].name, "Worker");
        dap.switch_thread(id, threads[1].id).unwrap();
        assert!(dap.snapshot(id).unwrap().frames.is_empty());
        assert!(
            !dap.snapshot(id)
                .unwrap()
                .capabilities
                .supports_step_in_targets
        );
        dap.switch_thread(id, 1).unwrap();
        let eval_out = dap
            .evaluate(&handle.session_id, None, "count + 1")
            .expect("CDP evaluate");
        assert_eq!(eval_out, "43");
        let mut point = snap.breakpoints[0].clone();
        point.hit_condition = Some("2".into());
        let file = point.file.clone();
        let log = SourceBreakpoint {
            file: file.clone(),
            line: 11,
            log_message: Some("n = {count}".into()),
            ..Default::default()
        };
        dap.set_source_breakpoints(id, &file, &[point, log])
            .unwrap();
        dap.update_source_map(
            id,
            br#"{"version":3,"file":"app.abc","sources":["/tmp/Index.ets"],"mappings":"EASG"}"#,
        )
        .unwrap();
        dap.continue_execution(id).expect("resume");
        for _ in 0..60 {
            let snapshot = dap.snapshot(id).unwrap();
            if snapshot.selected_frame_id.is_some()
                && snapshot.frames.first().is_some_and(|f| f.name == "hit-2")
            {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        let stopped = dap.snapshot(id).unwrap();
        assert_eq!(stopped.frames[0].name, "hit-2");
        assert_eq!(stopped.threads.len(), 1);
        assert!(dap.switch_thread(id, threads[1].id).is_err());
        dap.set_source_breakpoints(id, &file, &[]).unwrap();
        assert_eq!(stopped.frames[0].file.as_ref(), Some(&file));
        assert_eq!((stopped.frames[0].line, stopped.frames[0].column), (10, 4));
        assert!(
            dap.expand_variables(id, snap.variables[1].variables_reference)
                .is_err()
        );
        use open_deveco_core::{DebugCommand, DebugResponse};
        let DebugResponse::StepTargets(targets) = dap
            .debug_command(id, stopped.revision, DebugCommand::StepTargets)
            .unwrap()
        else {
            panic!("Expected CDP call targets");
        };
        assert_eq!(targets.len(), 2);
        assert!(targets[0].label.contains("first("));
        assert!(targets[1].label.contains("second("));
        assert_eq!(
            dap.debug_command(id, stopped.revision, DebugCommand::StepInto(targets[0].id))
                .unwrap(),
            DebugResponse::Done
        );
        dap.stop_session(&handle).expect("stop");
        server.join().unwrap();
    }
}
