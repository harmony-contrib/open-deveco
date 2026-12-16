//! `open-deveco-dap` 独立调试会话管理模块。
//!
//! 双模式后端支持：
//! 1. 标准 DAP 客户端（Stdio/TCP）驱动 `ohosvscode/arkts-dap` 或 NDK `lldb-dap`；
//! 2. 内置纯 Rust ArkJS CDP WebSocket 客户端直连 `hdc fport tcp:<port> ark:<pid>@Debugger`。

pub mod cdp_bridge;
pub mod dap_client;

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use open_deveco_core::{
    CoreError, CoreResult, DapService, DebugBackendKind, DebugSessionConfig, DebugSessionHandle,
    DebugSessionSnapshot, DebugSessionStatus, SourceBreakpoint, ToolchainSettings,
};
use serde_json::json;

use cdp_bridge::{CdpClient, apply_cdp_event};
use dap_client::{DapClient, apply_dap_event, resolve_dap_adapter};

enum TransportHandle {
    Dap(Arc<DapClient>),
    ArkCdp(Arc<CdpClient>),
}

struct ManagedDebugSession {
    transport: TransportHandle,
    snapshot: Arc<Mutex<DebugSessionSnapshot>>,
}

/// 调试适配器会话管理器。
#[derive(Default)]
pub struct DapManager {
    next_id: AtomicU64,
    sessions: Mutex<HashMap<String, Arc<ManagedDebugSession>>>,
}

impl std::fmt::Debug for DapManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DapManager").finish_non_exhaustive()
    }
}

impl DapManager {
    pub fn new() -> Self {
        Self::default()
    }

    fn get_session(&self, session_id: &str) -> CoreResult<Arc<ManagedDebugSession>> {
        self.sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(session_id)
            .cloned()
            .ok_or_else(|| CoreError::InvalidInput(format!("debug session not found: {session_id}")))
    }

    fn start_dap_session(
        &self,
        session_id: String,
        backend: DebugBackendKind,
        client: Arc<DapClient>,
        ev_rx: std::sync::mpsc::Receiver<serde_json::Value>,
        config: &DebugSessionConfig,
    ) -> CoreResult<DebugSessionHandle> {
        let adapter_id = match backend {
            DebugBackendKind::LldbDap => "lldb",
            _ => "arkts",
        };
        let _ = client.initialize(adapter_id)?;

        let attach_args = if backend == DebugBackendKind::LldbDap {
            json!({
                "request": "attach",
                "pid": config.pid,
                "bundleName": config.bundle_name,
            })
        } else {
            json!({
                "request": "attach",
                "bundleName": config.bundle_name,
                "abilityName": config.ability_name,
                "deviceId": config.device_id,
                "pid": config.pid,
                "port": config.local_debug_port,
                "sourceRoots": config
                    .workspace_root
                    .as_ref()
                    .map(|p| vec![p.to_string_lossy().to_string()])
                    .unwrap_or_default(),
            })
        };
        client.attach(attach_args)?;

        let mut initial_bps = Vec::new();
        let grouped = group_breakpoints(&config.initial_breakpoints);
        for (file, lines) in grouped {
            if let Ok(applied) = client.set_breakpoints(&file, &lines) {
                initial_bps.extend(applied);
            }
        }
        client.configuration_done()?;

        let snapshot = Arc::new(Mutex::new(DebugSessionSnapshot {
            session_id: session_id.clone(),
            backend,
            status: DebugSessionStatus::Running,
            active_thread_id: Some(1),
            selected_frame_id: None,
            frames: Vec::new(),
            scopes: Vec::new(),
            variables: Vec::new(),
            breakpoints: initial_bps,
            console_lines: vec![format!(
                "[dap] Attached via {adapter_id} ({})",
                config.bundle_name
            )],
        }));

        let ev_client = Arc::clone(&client);
        let ev_snapshot = Arc::clone(&snapshot);
        thread::spawn(move || {
            while let Ok(ev) = ev_rx.recv() {
                apply_dap_event(&ev_client, &ev, &ev_snapshot);
            }
        });

        let session = Arc::new(ManagedDebugSession {
            transport: TransportHandle::Dap(client),
            snapshot,
        });
        self.sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(session_id.clone(), session);
        Ok(DebugSessionHandle { session_id })
    }

    pub fn connect_dap_tcp(
        &self,
        addr: &str,
        config: DebugSessionConfig,
    ) -> CoreResult<DebugSessionHandle> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        let session_id = format!("dap-{id}");
        let backend = if config.enable_native_lldb {
            DebugBackendKind::LldbDap
        } else {
            DebugBackendKind::ArktsDap
        };
        let (client, ev_rx) = DapClient::connect_tcp(addr)?;
        self.start_dap_session(session_id, backend, client, ev_rx, &config)
    }

    fn start_cdp_session(
        &self,
        session_id: String,
        port: u16,
        config: &DebugSessionConfig,
    ) -> CoreResult<DebugSessionHandle> {
        let (client, ev_rx) = CdpClient::connect(port)?;
        client.enable()?;

        let mut initial_bps = Vec::new();
        for (file, lines) in group_breakpoints(&config.initial_breakpoints) {
            if let Ok(applied) = client.set_breakpoints(&file, &lines) {
                initial_bps.extend(applied);
            }
        }

        let snapshot = Arc::new(Mutex::new(DebugSessionSnapshot {
            session_id: session_id.clone(),
            backend: DebugBackendKind::ArkCdp,
            status: DebugSessionStatus::Running,
            active_thread_id: Some(1),
            selected_frame_id: None,
            frames: Vec::new(),
            scopes: Vec::new(),
            variables: Vec::new(),
            breakpoints: initial_bps,
            console_lines: vec![format!(
                "[ark-cdp] Connected to 127.0.0.1:{port} ({})",
                config.bundle_name
            )],
        }));

        let ev_client = Arc::clone(&client);
        let ev_snapshot = Arc::clone(&snapshot);
        let ws_root = config.workspace_root.clone();
        thread::spawn(move || {
            while let Ok(ev) = ev_rx.recv() {
                apply_cdp_event(&ev_client, ws_root.as_deref(), &ev, &ev_snapshot);
            }
        });

        let session = Arc::new(ManagedDebugSession {
            transport: TransportHandle::ArkCdp(client),
            snapshot,
        });
        self.sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(session_id.clone(), session);
        Ok(DebugSessionHandle { session_id })
    }
}

fn group_breakpoints(bps: &[SourceBreakpoint]) -> BTreeMap<PathBuf, Vec<u32>> {
    let mut map: BTreeMap<PathBuf, Vec<u32>> = BTreeMap::new();
    for bp in bps {
        map.entry(bp.file.clone()).or_default().push(bp.line);
    }
    map
}

impl DapService for DapManager {
    fn name(&self) -> &'static str {
        "dap-manager(dap+ark-cdp)"
    }

    fn start_session(&self, config: DebugSessionConfig) -> CoreResult<DebugSessionHandle> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        let session_id = format!("dap-{id}");
        let toolchain = config.toolchain.clone().unwrap_or_else(ToolchainSettings::default);

        if config.enable_native_lldb {
            let adapter = resolve_dap_adapter(&toolchain, true).ok_or_else(|| {
                CoreError::ProcessFailed(
                    "lldb-dap / lldb-vscode not found in NDK or PATH (configure SDK path in Toolchain Settings)"
                        .to_owned(),
                )
            })?;
            let (client, ev_rx) =
                DapClient::spawn_stdio(&adapter, &[], config.workspace_root.as_deref())?;
            return self.start_dap_session(
                session_id,
                DebugBackendKind::LldbDap,
                client,
                ev_rx,
                &config,
            );
        }

        if let Some(adapter) = resolve_dap_adapter(&toolchain, false) {
            let (client, ev_rx) =
                DapClient::spawn_stdio(&adapter, &[], config.workspace_root.as_deref())?;
            return self.start_dap_session(
                session_id,
                DebugBackendKind::ArktsDap,
                client,
                ev_rx,
                &config,
            );
        }

        if let Some(port) = config.local_debug_port {
            return self.start_cdp_session(session_id, port, &config);
        }

        log::warn!(
            "No arkts-dap binary or forwarded Ark CDP port available for device={}, bundle={}",
            config.device_id,
            config.bundle_name
        );
        Err(CoreError::ProcessFailed(
            "No debug target available: install 'arkts-dap' in PATH or connect an online device to forward ArkJS CDP port"
                .to_owned(),
        ))
    }

    fn stop_session(&self, handle: &DebugSessionHandle) -> CoreResult<()> {
        let removed = self
            .sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&handle.session_id);
        let Some(session) = removed else {
            return Ok(());
        };
        match &session.transport {
            TransportHandle::Dap(client) => client.disconnect(),
            TransportHandle::ArkCdp(client) => client.close(),
        }
        let mut snap = session.snapshot.lock().unwrap_or_else(|e| e.into_inner());
        snap.status = DebugSessionStatus::Stopped;
        Ok(())
    }

    fn set_breakpoints(
        &self,
        session_id: &str,
        file: &Path,
        lines: &[u32],
    ) -> CoreResult<Vec<SourceBreakpoint>> {
        let session = self.get_session(session_id)?;
        let updated = match &session.transport {
            TransportHandle::Dap(client) => client.set_breakpoints(file, lines)?,
            TransportHandle::ArkCdp(client) => client.set_breakpoints(file, lines)?,
        };
        let mut snap = session.snapshot.lock().unwrap_or_else(|e| e.into_inner());
        snap.breakpoints.retain(|bp| bp.file != file);
        snap.breakpoints.extend(updated.clone());
        Ok(updated)
    }

    fn continue_execution(&self, session_id: &str) -> CoreResult<()> {
        let session = self.get_session(session_id)?;
        let thread_id = session
            .snapshot
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .active_thread_id
            .unwrap_or(1);
        match &session.transport {
            TransportHandle::Dap(c) => c.continue_thread(thread_id)?,
            TransportHandle::ArkCdp(c) => c.resume()?,
        }
        let mut snap = session.snapshot.lock().unwrap_or_else(|e| e.into_inner());
        snap.status = DebugSessionStatus::Running;
        Ok(())
    }

    fn pause_execution(&self, session_id: &str) -> CoreResult<()> {
        let session = self.get_session(session_id)?;
        let thread_id = session
            .snapshot
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .active_thread_id
            .unwrap_or(1);
        match &session.transport {
            TransportHandle::Dap(c) => c.pause_thread(thread_id),
            TransportHandle::ArkCdp(c) => c.pause(),
        }
    }

    fn step_over(&self, session_id: &str) -> CoreResult<()> {
        let session = self.get_session(session_id)?;
        let thread_id = session
            .snapshot
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .active_thread_id
            .unwrap_or(1);
        match &session.transport {
            TransportHandle::Dap(c) => c.next_step(thread_id),
            TransportHandle::ArkCdp(c) => c.step_over(),
        }
    }

    fn step_into(&self, session_id: &str) -> CoreResult<()> {
        let session = self.get_session(session_id)?;
        let thread_id = session
            .snapshot
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .active_thread_id
            .unwrap_or(1);
        match &session.transport {
            TransportHandle::Dap(c) => c.step_in(thread_id),
            TransportHandle::ArkCdp(c) => c.step_into(),
        }
    }

    fn step_out(&self, session_id: &str) -> CoreResult<()> {
        let session = self.get_session(session_id)?;
        let thread_id = session
            .snapshot
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .active_thread_id
            .unwrap_or(1);
        match &session.transport {
            TransportHandle::Dap(c) => c.step_out(thread_id),
            TransportHandle::ArkCdp(c) => c.step_out(),
        }
    }

    fn select_frame(&self, session_id: &str, frame_id: i64) -> CoreResult<()> {
        let session = self.get_session(session_id)?;
        if let TransportHandle::Dap(c) = &session.transport {
            let scopes = c.scopes(frame_id).unwrap_or_default();
            let variables = scopes
                .first()
                .and_then(|sc| c.variables(sc.variables_reference).ok())
                .unwrap_or_default();
            let mut snap = session.snapshot.lock().unwrap_or_else(|e| e.into_inner());
            snap.selected_frame_id = Some(frame_id);
            snap.scopes = scopes;
            snap.variables = variables;
        } else {
            let mut snap = session.snapshot.lock().unwrap_or_else(|e| e.into_inner());
            snap.selected_frame_id = Some(frame_id);
        }
        Ok(())
    }

    fn evaluate(
        &self,
        session_id: &str,
        frame_id: Option<i64>,
        expression: &str,
    ) -> CoreResult<String> {
        let session = self.get_session(session_id)?;
        let effective_frame = frame_id.or_else(|| {
            session
                .snapshot
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .selected_frame_id
        });
        let result = match &session.transport {
            TransportHandle::Dap(c) => c.evaluate(effective_frame, expression)?,
            TransportHandle::ArkCdp(c) => c.evaluate(effective_frame, expression)?,
        };
        session
            .snapshot
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .console_lines
            .push(format!("> {expression} => {result}"));
        Ok(result)
    }

    fn snapshot(&self, session_id: &str) -> Option<DebugSessionSnapshot> {
        let session = self
            .sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(session_id)
            .cloned()?;
        Some(session.snapshot.lock().unwrap_or_else(|e| e.into_inner()).clone())
    }
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::time::Duration;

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
        assert!(paused, "mock DAP session should populate frames and variables");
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
