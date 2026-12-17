//! `open-deveco-dap` 独立调试会话管理模块。
//!
//! 双模式后端支持：
//! 1. 标准 DAP 客户端（Stdio/TCP）驱动 `ohosvscode/arkts-dap` 或 NDK `lldb-dap`；
//! 2. 内置纯 Rust ArkJS CDP WebSocket 客户端直连 `hdc fport tcp:<port> ark:<pid>@Debugger`。

pub mod cdp_bridge;
pub mod dap_client;

mod adapter;
mod manager;
mod service;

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
        SourceBreakpoint,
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
            while let Ok(Some(req)) = read_dap_frame(&mut reader) {
                let req_seq = req.get("seq").and_then(|v| v.as_i64()).unwrap_or(0);
                let cmd = req.get("command").and_then(|v| v.as_str()).unwrap_or("");
                let body = match cmd {
                    "initialize" => json!({ "supportsConfigurationDoneRequest": true }),
                    "attach" => json!({}),
                    "setBreakpoints" => json!({
                        "breakpoints": [{ "verified": true, "line": 12 }]
                    }),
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
                            "id": 10,
                            "name": "Index.build",
                            "source": { "path": "/tmp/Index.ets" },
                            "line": 12,
                            "column": 5
                        }]
                    }),
                    "scopes" => json!({
                        "scopes": [{
                            "name": "Locals",
                            "variablesReference": 100,
                            "expensive": false
                        }]
                    }),
                    "variables" => json!({
                        "variables": [{
                            "name": "message",
                            "value": "'Hello World'",
                            "type": "string",
                            "variablesReference": 0
                        }]
                    }),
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
                    initial_breakpoints: vec![SourceBreakpoint {
                        file: PathBuf::from("/tmp/Index.ets"),
                        line: 12,
                        condition: None,
                        verified: false,
                    }],
                    ..DebugSessionConfig::default()
                },
            )
            .expect("connect mock DAP");

        let mut paused = false;
        for _ in 0..30 {
            if let Some(snap) = dap.snapshot(&handle.session_id) {
                if matches!(snap.status, DebugSessionStatus::Paused { .. })
                    && !snap.variables.is_empty()
                {
                    paused = true;
                    assert_eq!(snap.frames[0].name, "Index.build");
                    assert_eq!(snap.frames[0].line, 12);
                    assert_eq!(snap.variables[0].name, "message");
                    break;
                }
            }
            thread::sleep(Duration::from_millis(20));
        }
        assert!(
            paused,
            "mock DAP session should populate frames and variables"
        );
        let eval_res = dap
            .evaluate(&handle.session_id, None, "message + '!'")
            .expect("evaluate");
        assert_eq!(eval_res, "'Hello World'!");
        dap.stop_session(&handle).expect("stop DAP");
        let _ = server_thread.join();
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
                                    "callFrames": [{
                                        "callFrameId": "cf-0",
                                        "functionName": "onClick",
                                        "url": "/tmp/Index.ets",
                                        "location": { "lineNumber": 9, "columnNumber": 3 },
                                        "scopeChain": [{
                                            "type": "local",
                                            "object": { "objectId": "obj-1" }
                                        }]
                                    }]
                                }
                            }))
                            .unwrap(),
                        );
                        continue;
                    }
                    "Debugger.setBreakpointByUrl" => {
                        json!({ "breakpointId": "bp-1", "locations": [{ "lineNumber": 9 }] })
                    }
                    "Runtime.getProperties" => json!({
                        "result": [{ "name": "count", "value": { "type": "number", "description": "42" } }]
                    }),
                    "Debugger.evaluateOnCallFrame" => json!({
                        "result": { "type": "number", "description": "43" }
                    }),
                    _ => json!({}),
                };
                send_server_ws(
                    &mut stream,
                    &serde_json::to_vec(&json!({ "id": id, "result": result })).unwrap(),
                );
            }
        });

        let dap = DapManager::new();
        let handle = dap
            .start_session(DebugSessionConfig {
                device_id: "emu".into(),
                bundle_name: "com.example.app".into(),
                local_debug_port: Some(port),
                initial_breakpoints: vec![SourceBreakpoint {
                    file: PathBuf::from("/tmp/Index.ets"),
                    line: 10,
                    condition: None,
                    verified: false,
                }],
                ..DebugSessionConfig::default()
            })
            .expect("connect mock CDP");

        let mut hit = false;
        for _ in 0..30 {
            if let Some(snap) = dap.snapshot(&handle.session_id) {
                if matches!(snap.status, DebugSessionStatus::Paused { .. })
                    && !snap.variables.is_empty()
                {
                    hit = true;
                    assert_eq!(snap.backend, DebugBackendKind::ArkCdp);
                    assert_eq!(snap.frames[0].line, 10);
                    assert_eq!(snap.variables[0].name, "count");
                    assert_eq!(snap.variables[0].value, "42");
                    break;
                }
            }
            thread::sleep(Duration::from_millis(20));
        }
        assert!(hit, "CDP session should process Debugger.paused");
        let eval_out = dap
            .evaluate(&handle.session_id, None, "count + 1")
            .expect("CDP evaluate");
        assert_eq!(eval_out, "43");
        dap.continue_execution(&handle.session_id).expect("resume");
        dap.stop_session(&handle).expect("stop");
        let _ = server.join();
    }
}
