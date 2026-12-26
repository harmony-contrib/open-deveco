//! 纯 Rust 内置 ArkJS CDP WebSocket 调试客户端（RFC 6455 + Chrome DevTools Protocol）。
//!
//! 对接通过 `hdc fport tcp:<port> ark:<pid>@Debugger` 转发到本地的方舟运行时调试端口，
//! 在未安装外部 `arkts-dap` 二进制时提供开箱即用的断点、暂停/继续、单步、调用栈与变量查看能力。

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::Duration;

use crate::{
    inspection::{Inspector, clear, invalid},
    source_map::Maps,
};
use open_deveco_core::{
    CoreError, CoreResult, DebugScope, DebugSessionSnapshot, DebugSessionStatus, DebugStackFrame,
    DebugVariable, SourceBreakpoint,
};
use open_deveco_core::{DebugThread, ExceptionBreakpoints};
use serde_json::{Value, json};

pub struct CdpClient {
    pub(crate) mixed: crate::orchestration::stepping::Mixed,
    pub(super) cursor: crate::controls::Cursor,
    preview: bool,
    stream: Arc<Mutex<TcpStream>>,
    next_id: AtomicI64,
    pending: Arc<Mutex<HashMap<i64, mpsc::Sender<CoreResult<Value>>>>>,
    next_handle: AtomicI64,
    state: Mutex<Runtime>,
    node: bool,
    pub(super) maps: Mutex<Maps>,
    breakpoint_lock: Mutex<()>,
    local_test: std::sync::atomic::AtomicBool,
    skip_sdk_scripts: std::sync::atomic::AtomicBool,
    heap: Arc<Mutex<Option<CoreResult<String>>>>,
}

impl Drop for CdpClient {
    fn drop(&mut self) {
        if let Ok(stream) = self.stream.lock() {
            let _ = stream.shutdown(Shutdown::Both);
        }
    }
}

impl CdpClient {
    pub fn connect(port: u16) -> CoreResult<(Arc<Self>, mpsc::Receiver<Value>)> {
        Self::connect_target(port, None, false)
    }

    pub(super) fn connect_target(
        port: u16,
        target: Option<&str>,
        preview: bool,
    ) -> CoreResult<(Arc<Self>, mpsc::Receiver<Value>)> {
        Self::connect_inner(port, target, preview, None)
    }

    /// A dedicated profiler connection. Keep the event backlog bounded without
    /// blocking the reader that also routes body responses and enable/disable.
    pub(super) fn connect_network(port: u16) -> CoreResult<(Arc<Self>, mpsc::Receiver<Value>)> {
        let (tx, rx) = mpsc::sync_channel(64);
        let (client, _) = Self::connect_inner(port, None, false, Some(tx))?;
        Ok((client, rx))
    }

    fn connect_inner(
        port: u16,
        target: Option<&str>,
        preview: bool,
        network: Option<mpsc::SyncSender<Value>>,
    ) -> CoreResult<(Arc<Self>, mpsc::Receiver<Value>)> {
        use base64::Engine;
        let target = target.unwrap_or_default();
        if !target.is_empty() && (target.len() != 36 || uuid::Uuid::parse_str(target).is_err()) {
            return Err(CoreError::InvalidInput(
                "Invalid Node Inspector target".into(),
            ));
        }
        let nonce =
            base64::engine::general_purpose::STANDARD.encode(uuid::Uuid::new_v4().as_bytes());
        let addr = format!("127.0.0.1:{port}");
        // The SDK starts its debugger thread after the image websocket.
        // Wait only for bind/listen, never retry a protocol failure.
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let mut stream = loop {
            match TcpStream::connect(&addr) {
                Ok(s) => break s,
                Err(e)
                    if preview
                        && e.kind() == std::io::ErrorKind::ConnectionRefused
                        && std::time::Instant::now() < deadline =>
                {
                    thread::sleep(Duration::from_millis(20))
                }
                Err(e) => {
                    return Err(CoreError::ProcessFailed(format!(
                        "failed to connect ArkJS CDP {addr}: {e}"
                    )));
                }
            }
        };
        let handshake_secs = if network.is_some() { 5 } else { 30 };
        let _ = stream.set_read_timeout(Some(Duration::from_secs(handshake_secs)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));

        let handshake = format!(
            "GET /{target} HTTP/1.1\r\n\
             Host: {addr}\r\n\
             Upgrade: websocket\r\n\
             Connection: Upgrade\r\n\
             Sec-WebSocket-Key: {nonce}\r\n\
             Sec-WebSocket-Version: 13\r\n\r\n"
        );
        stream
            .write_all(handshake.as_bytes())
            .and_then(|_| stream.flush())
            .map_err(|e| {
                CoreError::ProcessFailed(format!("failed to write WebSocket handshake: {e}"))
            })?;

        let read_half = stream.try_clone().map_err(|e| {
            CoreError::ProcessFailed(format!("failed to clone CDP TCP stream: {e}"))
        })?;
        let mut reader = BufReader::new(read_half);

        let mut status_line = String::new();
        reader.read_line(&mut status_line).map_err(|e| {
            CoreError::ProcessFailed(format!("failed to read WebSocket handshake status: {e}"))
        })?;
        if !status_line.contains("101") {
            return Err(CoreError::ProcessFailed(format!(
                "ArkJS CDP expected HTTP 101 Switching Protocols, got: {}",
                status_line.trim()
            )));
        }

        let mut hdr = String::new();
        loop {
            hdr.clear();
            let n = reader.read_line(&mut hdr).map_err(|e| {
                CoreError::ProcessFailed(format!("failed to read WebSocket header: {e}"))
            })?;
            if n == 0 || hdr == "\r\n" || hdr == "\n" {
                break;
            }
        }
        let _ = reader.get_ref().set_read_timeout(None);

        let pending: Arc<Mutex<HashMap<i64, mpsc::Sender<CoreResult<Value>>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let pending_reader = Arc::clone(&pending);
        let (ev_tx, ev_rx) = mpsc::channel::<Value>();
        let pong_stream = Arc::new(Mutex::new(stream));

        let heap = Arc::new(Mutex::new(None));
        let client = Arc::new(Self {
            preview,
            cursor: Mutex::default(),
            mixed: Default::default(),
            heap: heap.clone(),
            stream: Arc::clone(&pong_stream),
            next_id: AtomicI64::new(1),
            pending,
            next_handle: AtomicI64::new(2),
            state: Mutex::new(Runtime::main()),
            node: !target.is_empty(),
            maps: Mutex::default(),
            breakpoint_lock: Mutex::default(),
            local_test: Default::default(),
            skip_sdk_scripts: Default::default(),
        });

        thread::spawn(move || {
            let max_frame = if network.is_some() {
                1024 * 1024
            } else {
                usize::MAX
            };
            loop {
                match read_limited_frame(&mut reader, max_frame) {
                    Ok(Some((0x8, _))) | Ok(None) | Err(_) => {
                        let mut guard = pending_reader.lock().unwrap_or_else(|e| e.into_inner());
                        for (_, tx) in guard.drain() {
                            let _ = tx.send(Err(CoreError::ProcessFailed(
                                "ArkJS CDP WebSocket closed".to_owned(),
                            )));
                        }
                        let _ = ev_tx.send(json!({ "method": "Debugger.closed" }));
                        break;
                    }
                    Ok(Some((0x9, ping_payload))) => {
                        if let Ok(mut s) = pong_stream.lock() {
                            let _ = write_ws_frame(&mut *s, 0xA, &ping_payload);
                        }
                    }
                    Ok(Some((0x1, payload))) => {
                        if let Ok(msg) = serde_json::from_slice::<Value>(&payload) {
                            if let Some(id) = msg.get("id").and_then(Value::as_i64) {
                                let tx = pending_reader
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner())
                                    .remove(&id);
                                if let Some(tx) = tx {
                                    if let Some(err) = msg.get("error").or_else(|| {
                                        msg.get("result").filter(|r| {
                                            r["code"].as_i64().is_some_and(|c| c != 0)
                                                && r["message"].is_string()
                                        })
                                    }) {
                                        let m = err
                                            .get("message")
                                            .and_then(Value::as_str)
                                            .unwrap_or("CDP error")
                                            .to_owned();
                                        let _ = tx.send(Err(CoreError::ProcessFailed(m)));
                                    } else {
                                        let res = msg.get("result").cloned().unwrap_or(Value::Null);
                                        let _ = tx.send(Ok(res));
                                    }
                                }
                            } else if let Some(tx) = &network {
                                if msg["method"]
                                    .as_str()
                                    .is_some_and(|s| s.starts_with("Network."))
                                    && (payload.len() > 256 * 1024 || tx.try_send(msg).is_err())
                                {
                                    // Never lose a request's first event and assign the rest
                                    // of its data to the wrong redirect hop.
                                    break;
                                }
                            } else if msg["method"] == "HeapProfiler.addHeapSnapshotChunk" {
                                let mut output = heap.lock().unwrap();
                                if let Some(result) = output.as_mut()
                                    && let Ok(buf) = result
                                {
                                    match msg.pointer("/params/chunk").and_then(Value::as_str) {
                                        Some(chunk)
                                            if buf.len() + chunk.len() <= 256 * 1024 * 1024 =>
                                        {
                                            buf.push_str(chunk)
                                        }
                                        _ => {
                                            *result = Err(CoreError::ProcessFailed(
                                                "Invalid or oversized heap snapshot chunk".into(),
                                            ))
                                        }
                                    }
                                }
                            } else if msg.get("method").is_some() {
                                let _ = ev_tx.send(msg);
                            }
                        }
                    }
                    Ok(Some(_)) => {}
                }
            }
        });

        Ok((client, ev_rx))
    }

    pub(super) fn start_cpu(&self) -> CoreResult<()> {
        self.request("Profiler.enable", json!({}))?;
        self.request("Profiler.start", json!({})).map(|_| ())
    }
    pub(super) fn stop_cpu(&self) -> CoreResult<String> {
        let result = self.request("Profiler.stop", json!({}))?;
        Ok(result.to_string())
    }
    pub(super) fn start_allocations(&self) -> CoreResult<()> {
        self.request("HeapProfiler.enable", json!({}))?;
        self.request(
            "HeapProfiler.startSampling",
            json!({"samplingInterval":32768}),
        )
        .map(|_| ())
    }
    pub(super) fn stop_allocations(&self) -> CoreResult<String> {
        let result = self.request("HeapProfiler.stopSampling", json!({}))?;
        Ok(result.to_string())
    }
    pub(super) fn take_heap_snapshot(&self) -> CoreResult<String> {
        self.request("HeapProfiler.enable", json!({}))?;
        *self.heap.lock().unwrap() = Some(Ok(String::new()));
        // The socket reader assembles all chunks before completing the request.
        let response = self.request(
            "HeapProfiler.takeHeapSnapshot",
            json!({"reportProgress":false}),
        );
        let snapshot = self
            .heap
            .lock()
            .unwrap()
            .take()
            .expect("active heap recording");
        response?;
        let raw = snapshot?;
        if raw.is_empty() {
            return Err(CoreError::ProcessFailed(
                "No heap snapshot chunks returned".into(),
            ));
        }
        Ok(raw)
    }

    pub fn request(&self, method: &str, params: Value) -> CoreResult<Value> {
        let thread = self.state.lock().unwrap().active;
        self.send(thread, method, params)
    }

    fn send(&self, thread: i64, method: &str, params: Value) -> CoreResult<Value> {
        let (id, rx) = self.dispatch(thread, method, params)?;
        let timeout = if method == "HeapProfiler.takeHeapSnapshot" {
            120
        } else {
            8
        };
        rx.recv_timeout(Duration::from_secs(timeout)).map_err(|_| {
            self.discard(id);
            CoreError::ProcessFailed(format!("CDP request '{method}' timed out"))
        })?
    }

    pub(super) fn discard(&self, id: i64) {
        self.pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&id);
    }

    pub(super) fn dispatch(
        &self,
        thread: i64,
        method: &str,
        params: Value,
    ) -> CoreResult<(i64, mpsc::Receiver<CoreResult<Value>>)> {
        let session = self
            .state
            .lock()
            .unwrap()
            .targets
            .get(&thread)
            .ok_or_else(invalid)?
            .session
            .clone();
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::channel();
        self.pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id, tx);

        let mut payload = json!({
            "id": id,
            "method": method,
            "params": params,
        });
        if let Some(session) = session {
            payload["sessionId"] = json!(session)
        }
        let body = serde_json::to_vec(&payload)
            .map_err(|e| CoreError::Internal(format!("failed to serialize CDP call: {e}")))?;

        {
            let mut s = self.stream.lock().unwrap_or_else(|e| e.into_inner());
            if let Err(err) = write_ws_frame(&mut *s, 0x1, &body) {
                self.discard(id);
                return Err(err);
            }
        }

        Ok((id, rx))
    }

    fn handle(&self) -> i64 {
        self.next_handle.fetch_add(1, Ordering::Relaxed)
    }

    pub(super) fn prepare(
        &self,
        root: Option<&Path>,
        product: Option<&str>,
        local_test: bool,
        skip_sdk_scripts: bool,
    ) -> CoreResult<()> {
        self.skip_sdk_scripts
            .store(skip_sdk_scripts, Ordering::Release);
        self.local_test.store(local_test, Ordering::Release);
        *self.maps.lock().unwrap() = Maps::load_from(
            root,
            product,
            if local_test { ".test" } else { "build" },
            self.node,
        );
        self.enable_target(1)?;
        // Some Ark builds only expose a single debugger, without the Target domain.
        if let Err(e) = self.send(
            1,
            "Target.setAutoAttach",
            json!({"autoAttach":true,"waitForDebuggerOnStart":true,"flatten":true}),
        ) {
            log::info!("CDP worker auto-attach unavailable: {e}");
        }
        Ok(())
    }

    pub(super) fn prepare_preview(&self, root: &Path, path: &Path) -> CoreResult<()> {
        let mut maps = Maps::default();
        maps.root = root.into();
        let data = std::fs::read(path).map_err(|e| CoreError::InvalidInput(e.to_string()))?;
        maps.overlay(&data)?;
        *self.maps.lock().unwrap() = maps;
        self.send(1, "Runtime.enable", json!({}))?;
        self.enable_target(1)
    }

    fn enable_target(&self, id: i64) -> CoreResult<()> {
        let result = self.send(id, "Debugger.enable", json!({}))?;
        if id == 1 {
            self.mixed.advertise(&result);
        }
        self.state.lock().unwrap().target(id)?.drop_frame = result["protocols"]
            .as_array()
            .is_some_and(|p| p.iter().any(|v| v == "dropFrame"));
        if self.skip_sdk_scripts.load(Ordering::Acquire)
            && let Err(error) = self.send(
                id,
                "Debugger.setBlackboxPatterns",
                json!({"patterns": ["/ets/(api|kits)/", "/oh_modules/"]}),
            )
        {
            log::warn!("Skipping SDK sources is unavailable on this target: {error}");
        }
        if !self.preview {
            self.send(id, "Runtime.enable", json!({}))?;
        }
        if !self.preview
            && let Err(e) = self.send(
                id,
                "Debugger.setAsyncCallStackDepth",
                json!({"maxDepth":32}),
            )
        {
            log::info!("Async call stacks unavailable: {e}");
        }
        Ok(())
    }

    pub fn enable(&self) -> CoreResult<()> {
        self.prepare(None, None, false, false)?;
        self.run(1)
    }

    pub(super) fn run(&self, id: i64) -> CoreResult<()> {
        self.send(id, "Runtime.runIfWaitingForDebugger", json!({}))?;
        Ok(())
    }

    pub fn set_breakpoints(&self, file: &Path, lines: &[u32]) -> CoreResult<Vec<SourceBreakpoint>> {
        self.set_points(
            file,
            &lines
                .iter()
                .map(|line| SourceBreakpoint {
                    file: file.into(),
                    line: *line,
                    ..Default::default()
                })
                .collect::<Vec<_>>(),
        )
    }

    pub(super) fn set_points(
        &self,
        file: &Path,
        points: &[SourceBreakpoint],
    ) -> CoreResult<Vec<SourceBreakpoint>> {
        let _lock = self.breakpoint_lock.lock().unwrap();
        let ids = self
            .state
            .lock()
            .unwrap()
            .targets
            .keys()
            .copied()
            .collect::<Vec<_>>();
        let mut points = points.to_vec();
        for point in &mut points {
            point.verified = false;
            if point.enabled {
                hit_count(point)?;
            }
        }
        for id in ids {
            self.install(id, file, &mut points)?;
        }
        Ok(points)
    }

    fn install(&self, id: i64, file: &Path, points: &mut [SourceBreakpoint]) -> CoreResult<()> {
        // A worker may detach after set_points collected the target IDs.
        let old: Vec<String> = self
            .state
            .lock()
            .unwrap()
            .target(id)?
            .points
            .iter()
            .filter(|(_, p)| p.file == file)
            .map(|(key, _)| key.clone())
            .collect();
        for key in old {
            self.send(id, "Debugger.removeBreakpoint", json!({"breakpointId":key}))?;
            self.state.lock().unwrap().target(id)?.points.remove(&key);
        }
        for bp in points.iter_mut().filter(|p| p.enabled) {
            let response = if let open_deveco_core::BreakpointTarget::ArkSymbol { method } =
                &bp.target
            {
                // Resolve only identifiers. Never evaluate a free-form expression as a name.
                if !method.split('.').all(|name| {
                    !name.is_empty()
                        && name.chars().enumerate().all(|(i, c)| {
                            c == '_' || c == '$' || c.is_alphabetic() || i > 0 && c.is_ascii_digit()
                        })
                }) {
                    return Err(CoreError::InvalidInput("Invalid ArkTS method name".into()));
                }
                let method_object = self.send(
                    id,
                    "Runtime.evaluate",
                    json!({"expression":method,"throwOnSideEffect":true,"silent":true}),
                )?;
                let Some(object_id) = method_object["result"]["objectId"]
                    .as_str()
                    .filter(|_| method_object["result"]["type"] == "function")
                else {
                    continue;
                };
                let mut params = json!({"objectId":object_id});
                if let Some(expr) = condition(bp) {
                    params["condition"] = json!(expr);
                }
                self.send(id, "Debugger.setBreakpointOnFunctionCall", params)?
            } else {
                let args = {
                    let maps = self.maps.lock().unwrap();
                    let line = bp.line.saturating_sub(1);
                    let column = bp.column.unwrap_or(1).saturating_sub(1);
                    let mut args = if self.node {
                        let Some((url, (l, c))) = maps.node_breakpoint(file, (line, column)) else {
                            // Breakpoints from another workspace root do not belong to this session.
                            continue;
                        };
                        json!({"url":url,"lineNumber":l,"columnNumber":c})
                    } else if let Some((url, (l, c))) = maps.generated(file, (line, column)) {
                        json!({"url":url,"lineNumber":l,"columnNumber":c})
                    } else {
                        let path = open_deveco_core::path::to_posix_rel_path(&maps.root, file)
                            .unwrap_or_else(|| file.to_string_lossy().replace('\\', "/"));
                        json!({"urlRegex":format!("(?:^|/|\\|){}$",regex_escape_literal(path.trim_start_matches('/'))),"lineNumber":line,"columnNumber":column})
                    };
                    if let Some(condition) = condition(bp) {
                        args["condition"] = json!(condition)
                    }
                    args
                };
                if (self.local_test.load(Ordering::Acquire) || self.preview)
                    && !self
                        .state
                        .lock()
                        .unwrap()
                        .target(id)?
                        .scripts
                        .values()
                        .any(|key| Some(key.as_str()) == args["url"].as_str())
                {
                    continue;
                }
                self.send(id, "Debugger.setBreakpointByUrl", args)?
            };
            let key = response["breakpointId"]
                .as_str()
                .ok_or_else(|| CoreError::ProcessFailed("Missing breakpointId".into()))?;
            self.state.lock().unwrap().target(id)?.points.insert(
                key.into(),
                Hit {
                    file: file.into(),
                    count: 0,
                    limit: hit_count(bp)?,
                    point: bp.clone(),
                },
            );
            let bound = bp.target != open_deveco_core::BreakpointTarget::Source
                || response["locations"]
                    .as_array()
                    .is_some_and(|v| !v.is_empty());
            bp.verified = bound;
            bp.verification_message = None;
        }
        Ok(())
    }

    pub(super) fn exceptions(&self, mode: ExceptionBreakpoints) -> CoreResult<()> {
        let _lock = self.breakpoint_lock.lock().unwrap();
        let ids = self
            .state
            .lock()
            .unwrap()
            .targets
            .keys()
            .copied()
            .collect::<Vec<_>>();
        for id in ids {
            self.set_mode(id, mode)?
        }
        self.state.lock().unwrap().exceptions = mode;
        Ok(())
    }
    fn set_mode(&self, id: i64, mode: ExceptionBreakpoints) -> CoreResult<()> {
        let state = match mode {
            ExceptionBreakpoints::None => "none",
            ExceptionBreakpoints::Uncaught => "uncaught",
            ExceptionBreakpoints::All => "all",
        };
        self.send(id, "Debugger.setPauseOnExceptions", json!({"state":state}))?;
        Ok(())
    }

    pub(super) fn restart(&self, frame: i64) -> CoreResult<()> {
        let (id, raw, drop_frame) = {
            let mut state = self.state.lock().unwrap();
            let id = state.active;
            let target = state.target(id)?;
            (id, target.frame(frame)?.raw.clone(), target.drop_frame)
        };
        if drop_frame {
            self.send(id, "Debugger.dropFrame", json!({"droppedDepth":1}))?;
        } else {
            self.send(
                id,
                "Debugger.restartFrame",
                json!({"callFrameId":raw,"mode":"StepInto"}),
            )?;
        }
        Ok(())
    }

    pub fn resume(&self) -> CoreResult<()> {
        self.request("Debugger.resume", json!({}))?;
        Ok(())
    }
    pub fn pause(&self) -> CoreResult<()> {
        self.request("Debugger.pause", json!({}))?;
        Ok(())
    }
    pub fn step_over(&self) -> CoreResult<()> {
        self.request("Debugger.stepOver", json!({}))?;
        Ok(())
    }
    pub(crate) fn force_step(&self) -> CoreResult<()> {
        let id = self.state.lock().unwrap().active;
        if !self.skip_sdk_scripts.load(Ordering::Acquire) {
            return self.step_into();
        }
        self.send(id, "Debugger.setBlackboxPatterns", json!({"patterns":[]}))?;
        self.state.lock().unwrap().target(id)?.restore_patterns = true;
        if let Err(error) = self.step_into() {
            self.restore_patterns(id)?;
            return Err(error);
        }
        Ok(())
    }
    fn restore_patterns(&self, id: i64) -> CoreResult<()> {
        if self.state.lock().unwrap().target(id)?.restore_patterns {
            self.send(
                id,
                "Debugger.setBlackboxPatterns",
                json!({"patterns":["/ets/(api|kits)/","/oh_modules/"]}),
            )?;
            self.state.lock().unwrap().target(id)?.restore_patterns = false;
        }
        Ok(())
    }
    pub fn step_into(&self) -> CoreResult<()> {
        self.request("Debugger.stepInto", json!({}))?;
        Ok(())
    }
    /// CDP does not negotiate DAP flags. Only an active script location
    /// can be passed to Debugger.getPossibleBreakpoints.
    pub(super) fn can_query_calls(&self, frame: i64) -> bool {
        let s = self.state.lock().unwrap();
        s.targets
            .get(&s.active)
            .and_then(|t| t.frame(frame).ok())
            .is_some_and(|f| {
                !f.raw.is_null()
                    && f.location["scriptId"]
                        .as_str()
                        .is_some_and(|id| !id.is_empty())
                    && f.location["lineNumber"]
                        .as_u64()
                        .is_some_and(|n| n < u64::from(u32::MAX))
            })
    }

    pub(super) fn step_targets(&self, frame: i64) -> CoreResult<Vec<open_deveco_core::StepTarget>> {
        let (thread, start) = {
            let mut s = self.state.lock().unwrap();
            let thread = s.active;
            let target = s.target(thread)?;
            let start = target.frame(frame)?.location.clone();
            target.calls.clear();
            (thread, start)
        };
        let Some(script) = start["scriptId"].as_str().filter(|id| !id.is_empty()) else {
            // Some generated or native frames have no addressable script.
            return Ok(Vec::new());
        };
        let line = start["lineNumber"]
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .ok_or_else(invalid)?;
        let end = json!({"scriptId":script,"lineNumber":line.checked_add(1).ok_or_else(invalid)?,"columnNumber":0});
        let response = self.send(
            thread,
            "Debugger.getPossibleBreakpoints",
            json!({"start":start,"end":end,"restrictToFunction":true}),
        )?;
        let mut calls = response["locations"]
            .as_array()
            .ok_or_else(invalid)?
            .iter()
            .filter(|loc| {
                loc["type"] == "call" && loc["scriptId"] == script && loc["lineNumber"] == line
            })
            .peekable();
        if calls.peek().is_none() {
            return Ok(Vec::new());
        }
        // Bytecode-only runtimes can expose locations without the source
        // text. Keep the targets usable with a line:column label.
        let source = self
            .send(
                thread,
                "Debugger.getScriptSource",
                json!({"scriptId":script}),
            )
            .unwrap_or_else(|e| {
                log::debug!("Cannot label CDP step targets with source text: {e}");
                Value::Null
            });
        let text = source["scriptSource"]
            .as_str()
            .and_then(|v| v.lines().nth(line as usize))
            .unwrap_or_default();
        let mut s = self.state.lock().unwrap();
        let target = s.target(thread)?;
        target.frame(frame)?;
        let mut choices = vec![];
        for loc in calls {
            let col = loc["columnNumber"]
                .as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .ok_or_else(invalid)?;
            let label = String::from_utf16_lossy(
                &text
                    .encode_utf16()
                    .skip(col as usize)
                    .take(60)
                    .collect::<Vec<_>>(),
            );
            let id = self.handle();
            choices.push(open_deveco_core::StepTarget {
                id,
                label: format!("{}:{}  {label}", line + 1, u64::from(col) + 1)
                    .trim_end()
                    .into(),
            });
            target.calls.insert(
                id,
                (
                    frame,
                    json!({"scriptId":loc["scriptId"],"lineNumber":line,"columnNumber":col}),
                ),
            );
        }
        Ok(choices)
    }
    pub(super) fn smart_step(&self, frame: i64, id: i64) -> CoreResult<()> {
        let (thread, loc, direct) = {
            let mut s = self.state.lock().unwrap();
            let thread = s.active;
            let target = s.target(thread)?;
            let (_, loc) = target
                .calls
                .get(&id)
                .filter(|(fid, _)| *fid == frame)
                .cloned()
                .ok_or_else(invalid)?;
            let direct = target.frame(frame)?.location == loc;
            if !direct {
                target.pending_call = Some(loc.clone());
            }
            (thread, loc, direct)
        };
        if direct {
            return self.step_into();
        }
        if let Err(e) = self.send(
            thread,
            "Debugger.continueToLocation",
            json!({"location":loc,"targetCallFrames":"current"}),
        ) {
            self.state.lock().unwrap().target(thread)?.pending_call = None;
            return Err(e);
        }
        Ok(())
    }
    pub fn step_out(&self) -> CoreResult<()> {
        self.request("Debugger.stepOut", json!({}))?;
        Ok(())
    }

    fn variable(
        &self,
        thread: i64,
        name: &str,
        value: &Value,
        scope: Option<(i64, usize)>,
    ) -> CoreResult<DebugVariable> {
        let reference = if let Some(id) = value["objectId"].as_str() {
            let mut state = self.state.lock().unwrap();
            let target = state.target(thread)?;
            let key = Object {
                id: id.into(),
                scope,
            };
            if let Some(reference) = target.references.get(&key) {
                *reference
            } else {
                let reference = self.handle();
                target.references.insert(key.clone(), reference);
                target.objects.insert(reference, key);
                reference
            }
        } else {
            0
        };
        Ok(DebugVariable {
            memory_reference: None,
            name: name.into(),
            value: display(value),
            var_type: value["subtype"]
                .as_str()
                .or(value["type"].as_str())
                .map(String::from),
            variables_reference: reference,
        })
    }

    pub fn object_properties(&self, object_id: &str) -> CoreResult<Vec<DebugVariable>> {
        let thread = self.state.lock().unwrap().active;
        self.properties(thread, object_id)
    }

    fn properties(&self, thread: i64, id: &str) -> CoreResult<Vec<DebugVariable>> {
        let data = self.send(
            thread,
            "Runtime.getProperties",
            json!({"objectId":id,"ownProperties":true}),
        )?;
        let mut variables = Vec::new();
        for key in ["result", "internalProperties", "privateProperties"] {
            for prop in data[key].as_array().into_iter().flatten() {
                if let (Some(name), Some(value)) = (prop["name"].as_str(), prop.get("value")) {
                    variables.push(self.variable(thread, name, value, None)?);
                }
            }
        }
        Ok(variables)
    }

    fn eval(&self, thread: i64, frame: Option<i64>, expr: &str, hover: bool) -> CoreResult<Value> {
        let mut args = json!({"expression":expr,"returnByValue":false});
        if hover {
            args["throwOnSideEffect"] = json!(true);
            args["silent"] = json!(true);
        }
        let method = if let Some(frame) = frame {
            let mut state = self.state.lock().unwrap();
            args["callFrameId"] = state.target(thread)?.frame(frame)?.raw.clone();
            "Debugger.evaluateOnCallFrame"
        } else {
            "Runtime.evaluate"
        };
        result(self.send(thread, method, args)?)
    }

    pub fn evaluate(&self, frame: Option<i64>, expr: &str) -> CoreResult<String> {
        let thread = self.state.lock().unwrap().active;
        Ok(display(&self.eval(thread, frame, expr, false)?))
    }

    pub fn close(&self) {
        if let Ok(mut stream) = self.stream.lock() {
            let _ = write_ws_frame(&mut *stream, 0x8, &[]);
            let _ = stream.shutdown(Shutdown::Both);
        }
    }
}

#[derive(Default)]
struct Runtime {
    active: i64,
    targets: std::collections::BTreeMap<i64, Target>,
    exceptions: ExceptionBreakpoints,
}

impl Runtime {
    fn main() -> Self {
        let mut state = Self {
            active: 1,
            ..Default::default()
        };
        state.targets.insert(
            1,
            Target {
                name: "main".into(),
                ..Default::default()
            },
        );
        state
    }
    fn target(&mut self, id: i64) -> CoreResult<&mut Target> {
        self.targets.get_mut(&id).ok_or_else(invalid)
    }
}

#[derive(Default)]
struct Target {
    restore_patterns: bool,
    drop_frame: bool,
    session: Option<String>,
    name: String,
    scripts: HashMap<String, String>,
    frames: Vec<Frame>,
    calls: HashMap<i64, (i64, Value)>,
    pending_call: Option<Value>,
    references: HashMap<Object, i64>,
    objects: HashMap<i64, Object>,
    points: HashMap<String, Hit>,
    seen: std::collections::BTreeSet<(PathBuf, u32)>,
}
impl Target {
    fn reset(&mut self) {
        self.frames.clear();
        self.calls.clear();
        self.references.clear();
        self.objects.clear();
    }
    fn frame(&self, id: i64) -> CoreResult<&Frame> {
        self.frames
            .iter()
            .find(|f| f.info.id == id)
            .ok_or_else(invalid)
    }
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct Object {
    id: String,
    scope: Option<(i64, usize)>,
}
struct Frame {
    location: Value,
    info: DebugStackFrame,
    raw: Value,
    scopes: Vec<DebugScope>,
}
struct Hit {
    file: PathBuf,
    count: u64,
    limit: Option<open_deveco_core::HitCondition>,
    point: SourceBreakpoint,
}

fn result(body: Value) -> CoreResult<Value> {
    if let Some(error) = body.get("exceptionDetails") {
        return Err(CoreError::ProcessFailed(
            error["exception"]["description"]
                .as_str()
                .or(error["text"].as_str())
                .unwrap_or("Evaluation failed")
                .into(),
        ));
    }
    Ok(body["result"].clone())
}

fn display(value: &Value) -> String {
    value["description"]
        .as_str()
        .or(value["unserializableValue"].as_str())
        .map(String::from)
        .or_else(|| value.get("value").map(Value::to_string))
        .unwrap_or_else(|| value["type"].as_str().unwrap_or("undefined").to_string())
}

impl Inspector for CdpClient {
    fn threads_named(&self) -> CoreResult<Vec<DebugThread>> {
        Ok(self
            .state
            .lock()
            .unwrap()
            .targets
            .iter()
            .map(|(&id, t)| DebugThread {
                id,
                name: t.name.clone(),
            })
            .collect())
    }
    fn stack(&self, id: i64) -> CoreResult<Vec<DebugStackFrame>> {
        let mut state = self.state.lock().unwrap();
        let frames = state
            .target(id)?
            .frames
            .iter()
            .map(|f| f.info.clone())
            .collect();
        state.active = id;
        Ok(frames)
    }
    fn stack_for_dump(&self, id: i64) -> CoreResult<Vec<DebugStackFrame>> {
        let state = self.state.lock().unwrap();
        Ok(state
            .targets
            .get(&id)
            .ok_or_else(invalid)?
            .frames
            .iter()
            .map(|f| f.info.clone())
            .collect())
    }
    fn scopes_for(&self, frame: i64) -> CoreResult<Vec<DebugScope>> {
        let state = self.state.lock().unwrap();
        Ok(state.targets[&state.active].frame(frame)?.scopes.clone())
    }
    fn children(&self, parent: i64) -> CoreResult<Vec<DebugVariable>> {
        let (thread, obj) = {
            let state = self.state.lock().unwrap();
            (
                state.active,
                state.targets[&state.active]
                    .objects
                    .get(&parent)
                    .ok_or_else(invalid)?
                    .clone(),
            )
        };
        self.properties(thread, &obj.id)
    }
    fn inspect(&self, frame: i64, expr: &str, context: &str) -> CoreResult<DebugVariable> {
        let thread = self.state.lock().unwrap().active;
        let value = self.eval(thread, Some(frame), expr, context == "hover")?;
        self.variable(thread, expr, &value, None)
    }
    fn assign(&self, frame: i64, parent: i64, name: &str, value: &str) -> CoreResult<()> {
        let (thread, raw, obj) = {
            let state = self.state.lock().unwrap();
            let target = &state.targets[&state.active];
            (
                state.active,
                target.frame(frame)?.raw.clone(),
                target.objects.get(&parent).ok_or_else(invalid)?.clone(),
            )
        };
        let val = self.eval(thread, Some(frame), value, false)?;
        let mut arg = json!({});
        for k in ["objectId", "unserializableValue", "value"] {
            if let Some(v) = val.get(k) {
                arg[k] = v.clone();
                break;
            }
        }
        if let Some((owner, index)) = obj.scope {
            if owner != frame {
                return Err(invalid());
            }
            self.send(
                thread,
                "Debugger.setVariableValue",
                json!({"scopeNumber":index,"variableName":name,"newValue":arg,"callFrameId":raw}),
            )?;
        } else {
            result(self.send(thread,"Runtime.callFunctionOn",json!({"objectId":obj.id,"functionDeclaration":"function(k,v){'use strict';this[k]=v;}","arguments":[{"value":name},arg]}))?)?;
        }
        Ok(())
    }
}

fn hit_count(bp: &SourceBreakpoint) -> CoreResult<Option<open_deveco_core::HitCondition>> {
    bp.hit_condition
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(|s| {
            open_deveco_core::HitCondition::parse(s).ok_or_else(|| {
                CoreError::InvalidInput("Expected a positive count, >=N or %N".into())
            })
        })
        .transpose()
}

/// Compile DAP-style text with {expression} substitutions. Literal text is
/// always JSON quoted, including backticks, dollar signs and backslashes.
fn log_expression(mut text: &str) -> String {
    let mut parts = Vec::new();
    while let Some((prefix, tail)) = text.split_once('{') {
        let Some((expr, rest)) = tail.split_once('}') else {
            break;
        };
        if expr.trim().is_empty() {
            break;
        }
        parts.push(json!(prefix).to_string());
        parts.push(format!("String(({expr}))"));
        text = rest;
    }
    parts.push(json!(text).to_string());
    parts.join("+")
}

fn condition(bp: &SourceBreakpoint) -> Option<String> {
    if bp.hit_condition.is_none()
        && !bp.suspends()
        && bp.after.is_none()
        && !bp.temporary
        && let Some(log) = &bp.log_message
    {
        // Evaluated in the target. The final false keeps the VM running.
        let expr = log_expression(log);
        return Some(format!(
            "({}) && (console.log({expr}), false)",
            bp.condition.as_deref().unwrap_or("true")
        ));
    }
    bp.condition.clone()
}

impl CdpClient {
    fn filter_hits(
        &self,
        id: i64,
        params: &Value,
        snapshot: &Mutex<DebugSessionSnapshot>,
    ) -> CoreResult<bool> {
        let Some(hits) = params["hitBreakpoints"]
            .as_array()
            .filter(|h| !h.is_empty())
        else {
            return Ok(false);
        };
        if matches!(
            params["reason"].as_str(),
            Some("exception" | "promiseRejection")
        ) {
            return Ok(false);
        }
        let mut stop = false;
        let mut logs = Vec::new();
        let mut consumed = Vec::new();
        {
            let mut state = self.state.lock().unwrap();
            let target = state.target(id)?;
            for key in hits {
                let key = key.as_str().unwrap_or_default();
                let Some(hit) = target.points.get_mut(key) else {
                    stop = true;
                    continue;
                };
                let point = &hit.point;
                if point
                    .after
                    .as_ref()
                    .is_some_and(|a| !target.seen.contains(a))
                {
                    continue;
                }
                hit.count = hit.count.saturating_add(1);
                if hit.limit.is_some_and(|limit| !limit.matches(hit.count)) {
                    continue;
                }
                if point.line != 0 && point.column.is_none() {
                    target.seen.insert((point.file.clone(), point.line));
                }
                if let Some(text) = &point.log_message {
                    logs.push(log_expression(text));
                }
                stop |= point.suspends();
                if point.temporary {
                    consumed.push(point.clone());
                }
            }
        }
        if !consumed.is_empty() {
            let _guard = self.breakpoint_lock.lock().unwrap();
            let keys = self
                .state
                .lock()
                .unwrap()
                .targets
                .iter()
                .flat_map(|(&id, t)| {
                    t.points
                        .iter()
                        .filter(|(_, hit)| consumed.iter().any(|p| p.same_location(&hit.point)))
                        .map(move |(k, _)| (id, k.clone()))
                })
                .collect::<Vec<_>>();
            for (tid, key) in keys {
                self.send(
                    tid,
                    "Debugger.removeBreakpoint",
                    json!({"breakpointId":key}),
                )?;
                self.state.lock().unwrap().target(tid)?.points.remove(&key);
            }
            let mut snap = snapshot.lock().unwrap();
            snap.breakpoints
                .retain(|p| !consumed.iter().any(|hit| hit.same_location(p)));
            snap.consumed_breakpoints.extend(consumed);
        }
        for expr in logs {
            let response = self.send(
                id,
                "Debugger.evaluateOnCallFrame",
                json!({"callFrameId":params["callFrames"][0]["callFrameId"],"expression":expr}),
            );
            let line = response
                .and_then(result)
                .map(|v| display(&v))
                .unwrap_or_else(|e| e.to_string());
            snapshot.lock().unwrap().console_lines.push(line);
        }
        if !stop {
            self.send(id, "Debugger.resume", json!({}))?;
        }
        Ok(!stop)
    }

    fn receive_frames(&self, id: i64, params: &Value, root: Option<&Path>) -> CoreResult<()> {
        let drop_frame = {
            let mut state = self.state.lock().unwrap();
            let target = state.target(id)?;
            target.reset();
            target.drop_frame
        };
        let mut frames = Vec::new();
        let mut calls: Vec<_> = params["callFrames"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|cf| (cf, None))
            .collect();
        let mut parent = &params["asyncStackTrace"];
        for _ in 0..32 {
            let Some(chain) = parent["callFrames"].as_array() else {
                break;
            };
            let cause = parent["description"].as_str().unwrap_or("async");
            calls.extend(chain.iter().take(128).map(|cf| (cf, Some(cause))));
            parent = &parent["parent"];
        }
        for (cf, cause) in calls {
            let fid = self.handle();
            let loc = if cause.is_some() { cf } else { &cf["location"] };
            let url = cf["url"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(String::from)
                .or_else(|| {
                    self.state
                        .lock()
                        .unwrap()
                        .targets
                        .get(&id)?
                        .scripts
                        .get(loc["scriptId"].as_str()?)
                        .cloned()
                })
                .unwrap_or_default();
            let pos = (
                loc["lineNumber"].as_u64().unwrap_or(0) as u32,
                loc["columnNumber"].as_u64().unwrap_or(0) as u32,
            );
            let (file, (line, column)) =
                if let Some((file, pos)) = self.maps.lock().unwrap().original(&url, pos) {
                    (Some(file), pos)
                } else {
                    (crate::source_map::frame_path(root, &url), pos)
                };
            let mut scopes = Vec::new();
            for (index, scope) in cf["scopeChain"]
                .as_array()
                .into_iter()
                .flatten()
                .enumerate()
            {
                let name = scope["type"].as_str().unwrap_or("local");
                let object = self.variable(id, name, &scope["object"], Some((fid, index)))?;
                if object.variables_reference != 0 {
                    scopes.push(DebugScope {
                        name: name.into(),
                        variables_reference: object.variables_reference,
                        expensive: name == "global",
                    });
                }
            }
            frames.push(Frame {
                location: loc.clone(),
                raw: cf["callFrameId"].clone(),
                scopes,
                info: DebugStackFrame {
                    module: url.split_once('|').map(|(name, _)| name.into()),
                    can_restart: cause.is_none()
                        && (!drop_frame
                            || (frames.is_empty()
                                && params["callFrames"].as_array().is_some_and(|f| f.len() > 1))),
                    id: fid,
                    origin: if cause.is_some() {
                        open_deveco_core::FrameOrigin::Async
                    } else {
                        open_deveco_core::FrameOrigin::ArkTs
                    },
                    instruction_pointer: None,
                    name: {
                        let name = cf["functionName"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .unwrap_or("(anonymous)");
                        cause.map_or_else(|| name.to_string(), |c| format!("[{c}] {name}"))
                    },
                    file,
                    line: line.saturating_add(1),
                    column: column.saturating_add(1),
                },
            });
        }
        self.state.lock().unwrap().target(id)?.frames = frames;
        Ok(())
    }

    fn event(
        &self,
        root: Option<&Path>,
        event: &Value,
        snapshot: &Mutex<DebugSessionSnapshot>,
    ) -> CoreResult<()> {
        let method = event["method"].as_str().unwrap_or_default();
        let params = &event["params"];
        let session = if method == "Target.detachedFromTarget" {
            params["sessionId"].as_str()
        } else {
            event["sessionId"].as_str()
        };
        let id = self
            .state
            .lock()
            .unwrap()
            .targets
            .iter()
            .find_map(|(&id, t)| (t.session.as_deref() == session).then_some(id))
            .ok_or_else(invalid)?;
        if id == 1 && self.mixed.event(self, method, params, root, snapshot)? {
            return Ok(());
        }
        match method {
            "Target.attachedToTarget" => {
                let id = self.handle();
                let info = &params["targetInfo"];
                let name = ["title", "url", "type"]
                    .into_iter()
                    .find_map(|k| info[k].as_str().filter(|s| !s.is_empty()))
                    .unwrap_or("Worker");
                let session = params["sessionId"].as_str().ok_or_else(invalid)?;
                self.state.lock().unwrap().targets.insert(
                    id,
                    Target {
                        name: name.into(),
                        session: Some(session.into()),
                        ..Default::default()
                    },
                );
                let setup = (|| -> CoreResult<()> {
                    self.enable_target(id)?;
                    let _lock = self.breakpoint_lock.lock().unwrap();
                    let mode = self.state.lock().unwrap().exceptions;
                    if mode != ExceptionBreakpoints::None {
                        self.set_mode(id, mode)?;
                    }
                    let points = snapshot.lock().unwrap().breakpoints.clone();
                    for (path, mut group) in crate::manager::group_breakpoints(&points) {
                        self.install(id, &path, &mut group)?
                    }
                    Ok(())
                })();
                let run = self.run(id);
                snapshot.lock().unwrap().threads = self.threads_named()?;
                setup?;
                run?;
            }
            "Target.detachedFromTarget" if id != 1 => {
                let active = {
                    let mut state = self.state.lock().unwrap();
                    state.targets.remove(&id);
                    let active = state.active == id;
                    if active {
                        state.active = 1
                    }
                    active
                };
                snapshot.lock().unwrap().threads = self.threads_named()?;
                if active {
                    self.switch(1, snapshot)?
                }
            }
            "Debugger.scriptParsed" => {
                if let (Some(script), Some(url)) =
                    (params["scriptId"].as_str(), params["url"].as_str())
                {
                    self.state
                        .lock()
                        .unwrap()
                        .target(id)?
                        .scripts
                        .insert(script.into(), url.into());
                    if self.local_test.load(Ordering::Acquire) || self.preview {
                        // Previewer rejects breakpoints before the script has been parsed.
                        let pending = snapshot.lock().unwrap().breakpoints.clone();
                        for (file, mut points) in crate::manager::group_breakpoints(&pending) {
                            let matches = points.iter().any(|p| {
                                self.maps
                                    .lock()
                                    .unwrap()
                                    .generated(
                                        &file,
                                        (
                                            p.line.saturating_sub(1),
                                            p.column.unwrap_or(1).saturating_sub(1),
                                        ),
                                    )
                                    .is_some_and(|(script, _)| script == url)
                            });
                            if matches {
                                let _guard = self.breakpoint_lock.lock().unwrap();
                                self.install(id, &file, &mut points)?;
                                let mut state = snapshot.lock().unwrap();
                                for point in points {
                                    if let Some(orig) = state
                                        .breakpoints
                                        .iter_mut()
                                        .find(|p| p.same_location(&point))
                                    {
                                        orig.verified = point.verified;
                                        orig.verification_message =
                                            point.verification_message.clone();
                                    }
                                }
                            }
                        }
                    }
                }
            }
            "Debugger.paused" => {
                if let Err(error) = self.restore_patterns(id) {
                    snapshot
                        .lock()
                        .unwrap()
                        .console_lines
                        .push(error.to_string());
                }
                if (self.local_test.load(Ordering::Acquire)
                    || (self.preview && params["callFrames"][0]["location"]["lineNumber"] == -1))
                    && params["reason"] == "Break on start"
                {
                    self.send(id, "Debugger.resume", json!({}))?;
                    return Ok(());
                }
                let call = self.state.lock().unwrap().target(id)?.pending_call.take();
                if let Some(loc) = call
                    && params["callFrames"][0]["location"] == loc
                    && params["hitBreakpoints"]
                        .as_array()
                        .is_none_or(|v| v.is_empty())
                    && params["reason"] != "exception"
                {
                    self.send(id, "Debugger.stepInto", json!({}))?;
                    return Ok(());
                }
                match self.filter_hits(id, params, snapshot) {
                    Ok(true) => return Ok(()),
                    Err(e) => snapshot.lock().unwrap().console_lines.push(e.to_string()),
                    _ => {}
                }
                if let Err(e) = crate::controls::restore(&self.cursor, &|file, points| {
                    self.set_points(file, points)
                }) {
                    snapshot.lock().unwrap().console_lines.push(e.to_string());
                }
                self.receive_frames(id, params, root)?;
                Inspector::pause(
                    self,
                    snapshot,
                    id,
                    params["reason"].as_str().unwrap_or("breakpoint").into(),
                );
            }
            "Debugger.resumed" => {
                let mut state = self.state.lock().unwrap();
                state.target(id)?.reset();
                if state.active == id {
                    let mut s = snapshot.lock().unwrap();
                    clear(&mut s);
                    s.status = DebugSessionStatus::Running;
                }
            }
            "Runtime.consoleAPICalled" => {
                let args = params["args"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|a| {
                        a["value"]
                            .as_str()
                            .map(String::from)
                            .unwrap_or_else(|| display(a))
                    })
                    .collect::<Vec<_>>()
                    .join(" ");
                let mut s = snapshot.lock().unwrap();
                s.console_lines.push(format!("[console] {args}"));
                if s.console_lines.len() > 1000 {
                    s.console_lines.remove(0);
                }
            }
            "Debugger.closed" => {
                let mut s = snapshot.lock().unwrap();
                clear(&mut s);
                s.status = DebugSessionStatus::Stopped;
                s.console_lines
                    .push("[ark-cdp] Debugger connection closed".into());
            }
            _ => {}
        }
        Ok(())
    }

    pub(super) fn switch(&self, id: i64, snapshot: &Mutex<DebugSessionSnapshot>) -> CoreResult<()> {
        if self.stack(id)?.is_empty() {
            let mut s = snapshot.lock().unwrap();
            clear(&mut s);
            s.active_thread_id = Some(id);
            s.status = DebugSessionStatus::Running;
        } else {
            Inspector::pause(self, snapshot, id, "thread".into());
        }
        Ok(())
    }
}

pub fn apply_cdp_event(
    client: &CdpClient,
    root: Option<&Path>,
    event: &Value,
    snapshot: &Arc<Mutex<DebugSessionSnapshot>>,
) {
    if let Err(e) = client.event(root, event, snapshot) {
        snapshot
            .lock()
            .unwrap()
            .console_lines
            .push(format!("[ark-cdp] {e}"));
    }
}

fn regex_escape_literal(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if matches!(
            ch,
            '.' | '+' | '*' | '?' | '^' | '$' | '(' | ')' | '[' | ']' | '{' | '}' | '|' | '\\'
        ) {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

pub fn write_ws_frame<W: Write>(writer: &mut W, opcode: u8, payload: &[u8]) -> CoreResult<()> {
    let mut frame = Vec::with_capacity(14 + payload.len());
    frame.push(0x80 | (opcode & 0x0F));
    let len = payload.len();
    if len <= 125 {
        frame.push(0x80 | (len as u8));
    } else if len <= 65535 {
        frame.push(0x80 | 126);
        frame.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        frame.push(0x80 | 127);
        frame.extend_from_slice(&(len as u64).to_be_bytes());
    }
    let mask = [0x4F_u8, 0x50, 0x45, 0x4E];
    frame.extend_from_slice(&mask);
    for (idx, b) in payload.iter().enumerate() {
        frame.push(b ^ mask[idx & 3]);
    }
    writer
        .write_all(&frame)
        .and_then(|_| writer.flush())
        .map_err(|e| CoreError::ProcessFailed(format!("failed to write WebSocket frame: {e}")))
}

pub fn read_ws_frame<R: Read>(reader: &mut R) -> CoreResult<Option<(u8, Vec<u8>)>> {
    read_limited_frame(reader, usize::MAX)
}

fn read_limited_frame<R: Read>(reader: &mut R, limit: usize) -> CoreResult<Option<(u8, Vec<u8>)>> {
    let mut header = [0u8; 2];
    match reader.read_exact(&mut header) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => {
            return Err(CoreError::ProcessFailed(format!(
                "failed to read WebSocket frame header: {e}"
            )));
        }
    }
    let opcode = header[0] & 0x0F;
    let masked = (header[1] & 0x80) != 0;
    let len7 = (header[1] & 0x7F) as u64;
    let len: usize = match len7 {
        126 => {
            let mut ext = [0u8; 2];
            reader
                .read_exact(&mut ext)
                .map_err(|e| CoreError::ProcessFailed(format!("WS read u16 len error: {e}")))?;
            u16::from_be_bytes(ext) as usize
        }
        127 => {
            let mut ext = [0u8; 8];
            reader
                .read_exact(&mut ext)
                .map_err(|e| CoreError::ProcessFailed(format!("WS read u64 len error: {e}")))?;
            usize::try_from(u64::from_be_bytes(ext))
                .map_err(|_| CoreError::ProcessFailed("Invalid WebSocket frame length".into()))?
        }
        n => n as usize,
    };

    if len > limit {
        return Err(CoreError::ProcessFailed("Oversized Inspector frame".into()));
    }
    let mask_key = if masked {
        let mut m = [0u8; 4];
        reader
            .read_exact(&mut m)
            .map_err(|e| CoreError::ProcessFailed(format!("WS read mask error: {e}")))?;
        Some(m)
    } else {
        None
    };

    let mut payload = vec![0u8; len];
    if len > 0 {
        reader
            .read_exact(&mut payload)
            .map_err(|e| CoreError::ProcessFailed(format!("WS read payload error: {e}")))?;
    }
    if let Some(m) = mask_key {
        for (i, b) in payload.iter_mut().enumerate() {
            *b ^= m[i & 3];
        }
    }
    Ok(Some((opcode, payload)))
}

#[cfg(test)]
mod profiler_tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn cpu_stop_and_heap_chunks_are_delivered_in_order() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = thread::spawn(move || {
            let mut io = BufReader::new(listener.accept().unwrap().0);
            io.get_ref()
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut line = String::new();
            loop {
                line.clear();
                assert!(io.read_line(&mut line).unwrap() > 0);
                if line == "\r\n" {
                    break;
                }
            }
            io.get_mut()
                .write_all(b"HTTP/1.1 101 Switching Protocols\r\n\r\n")
                .unwrap();
            for expected in [
                "Profiler.enable",
                "Profiler.start",
                "Profiler.stop",
                "HeapProfiler.enable",
                "HeapProfiler.takeHeapSnapshot",
            ] {
                let (_, bytes) = read_ws_frame(&mut io).unwrap().unwrap();
                let request: Value = serde_json::from_slice(&bytes).unwrap();
                assert_eq!(request["method"], expected);
                if expected == "HeapProfiler.takeHeapSnapshot" {
                    for chunk in [r#"{"nodes":"#, "[7]}"] {
                        let event = json!({"method":"HeapProfiler.addHeapSnapshotChunk","params":{"chunk":chunk}});
                        write_ws_frame(io.get_mut(), 1, &serde_json::to_vec(&event).unwrap())
                            .unwrap();
                    }
                }
                let result = if expected == "Profiler.stop" {
                    json!({"profile":{"nodes":[{"id":1}]}})
                } else {
                    json!({})
                };
                let reply = json!({"id":request["id"],"result":result});
                write_ws_frame(io.get_mut(), 1, &serde_json::to_vec(&reply).unwrap()).unwrap();
            }
        });
        let (client, _) = CdpClient::connect(port).unwrap();
        client.start_cpu().unwrap();
        assert_eq!(
            client.stop_cpu().unwrap(),
            r#"{"profile":{"nodes":[{"id":1}]}}"#
        );
        assert_eq!(client.take_heap_snapshot().unwrap(), r#"{"nodes":[7]}"#);
        server.join().unwrap();
    }
}
