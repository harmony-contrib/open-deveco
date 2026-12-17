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

use open_deveco_core::{
    CoreError, CoreResult, DebugScope, DebugSessionSnapshot, DebugSessionStatus, DebugStackFrame,
    DebugVariable, SourceBreakpoint,
};
use serde_json::{Value, json};

pub struct CdpClient {
    stream: Arc<Mutex<TcpStream>>,
    next_id: AtomicI64,
    pending: Arc<Mutex<HashMap<i64, mpsc::Sender<CoreResult<Value>>>>>,
    call_frame_ids: Mutex<HashMap<i64, String>>,
    breakpoint_ids: Mutex<HashMap<PathBuf, Vec<String>>>,
}

impl CdpClient {
    pub fn connect(port: u16) -> CoreResult<(Arc<Self>, mpsc::Receiver<Value>)> {
        let addr = format!("127.0.0.1:{port}");
        let mut stream = TcpStream::connect(&addr).map_err(|e| {
            CoreError::ProcessFailed(format!("failed to connect ArkJS CDP {addr}: {e}"))
        })?;
        let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));

        let handshake = format!(
            "GET / HTTP/1.1\r\n\
             Host: {addr}\r\n\
             Upgrade: websocket\r\n\
             Connection: Upgrade\r\n\
             Sec-WebSocket-Key: b3Blbi1kZXZlY28tZGFw\r\n\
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

        let client = Arc::new(Self {
            stream: Arc::clone(&pong_stream),
            next_id: AtomicI64::new(1),
            pending,
            call_frame_ids: Mutex::new(HashMap::new()),
            breakpoint_ids: Mutex::new(HashMap::new()),
        });

        thread::spawn(move || {
            loop {
                match read_ws_frame(&mut reader) {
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
                                    if let Some(err) = msg.get("error") {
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

    pub fn request(&self, method: &str, params: Value) -> CoreResult<Value> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::channel();
        self.pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id, tx);

        let body = serde_json::to_vec(&json!({
            "id": id,
            "method": method,
            "params": params,
        }))
        .map_err(|e| CoreError::Internal(format!("failed to serialize CDP call: {e}")))?;

        {
            let mut s = self.stream.lock().unwrap_or_else(|e| e.into_inner());
            if let Err(err) = write_ws_frame(&mut *s, 0x1, &body) {
                self.pending
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&id);
                return Err(err);
            }
        }

        rx.recv_timeout(Duration::from_secs(8)).map_err(|_| {
            self.pending
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&id);
            CoreError::ProcessFailed(format!("CDP request '{method}' timed out"))
        })?
    }

    pub fn enable(&self) -> CoreResult<()> {
        let _ = self.request("Debugger.enable", json!({}))?;
        let _ = self.request("Runtime.enable", json!({}));
        let _ = self.request("Runtime.runIfWaitingForDebugger", json!({}));
        Ok(())
    }

    pub fn set_breakpoints(&self, file: &Path, lines: &[u32]) -> CoreResult<Vec<SourceBreakpoint>> {
        if let Some(old_ids) = self
            .breakpoint_ids
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(file)
        {
            for bp_id in old_ids {
                let _ = self.request(
                    "Debugger.removeBreakpoint",
                    json!({ "breakpointId": bp_id }),
                );
            }
        }

        let file_name = file
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("source.ets");
        let url_regex = format!(".*{}$", regex_escape_literal(file_name));

        let mut new_ids = Vec::new();
        let mut results = Vec::new();
        for &line1 in lines {
            let line0 = line1.saturating_sub(1);
            match self.request(
                "Debugger.setBreakpointByUrl",
                json!({
                    "lineNumber": line0,
                    "columnNumber": 0,
                    "urlRegex": url_regex,
                }),
            ) {
                Ok(res) => {
                    if let Some(bp_id) = res.get("breakpointId").and_then(Value::as_str) {
                        new_ids.push(bp_id.to_owned());
                    }
                    let locs = res
                        .get("locations")
                        .and_then(Value::as_array)
                        .map(|a| !a.is_empty())
                        .unwrap_or(false);
                    results.push(SourceBreakpoint {
                        file: file.to_path_buf(),
                        line: line1,
                        condition: None,
                        verified: locs || res.get("breakpointId").is_some(),
                    });
                }
                Err(_) => {
                    results.push(SourceBreakpoint {
                        file: file.to_path_buf(),
                        line: line1,
                        condition: None,
                        verified: false,
                    });
                }
            }
        }

        if !new_ids.is_empty() {
            self.breakpoint_ids
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(file.to_path_buf(), new_ids);
        }
        Ok(results)
    }

    pub fn resume(&self) -> CoreResult<()> {
        let _ = self.request("Debugger.resume", json!({}))?;
        Ok(())
    }

    pub fn pause(&self) -> CoreResult<()> {
        let _ = self.request("Debugger.pause", json!({}))?;
        Ok(())
    }

    pub fn step_over(&self) -> CoreResult<()> {
        let _ = self.request("Debugger.stepOver", json!({}))?;
        Ok(())
    }

    pub fn step_into(&self) -> CoreResult<()> {
        let _ = self.request("Debugger.stepInto", json!({}))?;
        Ok(())
    }

    pub fn step_out(&self) -> CoreResult<()> {
        let _ = self.request("Debugger.stepOut", json!({}))?;
        Ok(())
    }

    pub fn object_properties(&self, object_id: &str) -> CoreResult<Vec<DebugVariable>> {
        let res = self.request(
            "Runtime.getProperties",
            json!({
                "objectId": object_id,
                "ownProperties": true,
            }),
        )?;
        let vars = res
            .get("result")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|prop| {
                        let name = prop.get("name").and_then(Value::as_str)?.to_owned();
                        let val_obj = prop.get("value")?;
                        let var_type = val_obj
                            .get("type")
                            .and_then(Value::as_str)
                            .map(str::to_owned);
                        let value = val_obj
                            .get("description")
                            .and_then(Value::as_str)
                            .map(str::to_owned)
                            .or_else(|| val_obj.get("value").map(|v| v.to_string()))
                            .unwrap_or_else(|| {
                                var_type.clone().unwrap_or_else(|| "undefined".to_owned())
                            });
                        Some(DebugVariable {
                            name,
                            value,
                            var_type,
                            variables_reference: 0,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(vars)
    }

    pub fn evaluate(&self, frame_id: Option<i64>, expression: &str) -> CoreResult<String> {
        let cdp_frame_id = frame_id.and_then(|id| {
            self.call_frame_ids
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&id)
                .cloned()
        });
        let res = if let Some(fid) = cdp_frame_id {
            self.request(
                "Debugger.evaluateOnCallFrame",
                json!({
                    "callFrameId": fid,
                    "expression": expression,
                    "returnByValue": false,
                }),
            )?
        } else {
            self.request(
                "Runtime.evaluate",
                json!({
                    "expression": expression,
                    "returnByValue": false,
                }),
            )?
        };
        let result_obj = res.get("result").unwrap_or(&Value::Null);
        let text = result_obj
            .get("description")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .or_else(|| result_obj.get("value").map(|v| v.to_string()))
            .or_else(|| {
                result_obj
                    .get("type")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            })
            .unwrap_or_else(|| "<undefined>".to_owned());
        Ok(text)
    }

    pub fn close(&self) {
        if let Ok(mut s) = self.stream.lock() {
            let _ = write_ws_frame(&mut *s, 0x8, &[]);
            let _ = s.shutdown(Shutdown::Both);
        }
    }
}

pub fn apply_cdp_event(
    client: &CdpClient,
    workspace_root: Option<&Path>,
    event: &Value,
    snapshot: &Arc<Mutex<DebugSessionSnapshot>>,
) {
    let method = event.get("method").and_then(Value::as_str).unwrap_or("");
    let params = event.get("params").cloned().unwrap_or(Value::Null);
    match method {
        "Debugger.paused" => {
            let reason = params
                .get("reason")
                .and_then(Value::as_str)
                .unwrap_or("breakpoint")
                .to_owned();
            let call_frames = params
                .get("callFrames")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();

            let mut frames = Vec::new();
            let mut id_map = HashMap::new();
            let mut first_scopes = Vec::new();
            let mut first_vars = Vec::new();

            for (idx, cf) in call_frames.iter().enumerate() {
                let fid = (idx as i64) + 1;
                if let Some(raw_id) = cf.get("callFrameId").and_then(Value::as_str) {
                    id_map.insert(fid, raw_id.to_owned());
                }
                let name = cf
                    .get("functionName")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("(anonymous)")
                    .to_owned();
                let url = cf.get("url").and_then(Value::as_str).unwrap_or("");
                let line0 = cf
                    .get("location")
                    .and_then(|l| l.get("lineNumber"))
                    .and_then(Value::as_u64)
                    .unwrap_or(0) as u32;
                let col0 = cf
                    .get("location")
                    .and_then(|l| l.get("columnNumber"))
                    .and_then(Value::as_u64)
                    .unwrap_or(0) as u32;
                let file = resolve_cdp_url_to_path(url, workspace_root);
                frames.push(DebugStackFrame {
                    id: fid,
                    name,
                    file,
                    line: line0 + 1,
                    column: col0 + 1,
                });

                if idx == 0 {
                    if let Some(scope_arr) = cf.get("scopeChain").and_then(Value::as_array) {
                        for (sidx, sc) in scope_arr.iter().enumerate() {
                            let sname = sc
                                .get("type")
                                .and_then(Value::as_str)
                                .unwrap_or("local")
                                .to_owned();
                            let obj_id = sc
                                .get("object")
                                .and_then(|o| o.get("objectId"))
                                .and_then(Value::as_str);
                            first_scopes.push(DebugScope {
                                name: sname.clone(),
                                variables_reference: (sidx as i64) + 1,
                                expensive: sname == "global",
                            });
                            if sidx == 0 {
                                if let Some(oid) = obj_id {
                                    first_vars = client.object_properties(oid).unwrap_or_default();
                                }
                            }
                        }
                    }
                }
            }

            *client
                .call_frame_ids
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = id_map;

            let mut snap = snapshot.lock().unwrap_or_else(|e| e.into_inner());
            snap.status = DebugSessionStatus::Paused {
                thread_id: 1,
                reason: reason.clone(),
            };
            snap.active_thread_id = Some(1);
            snap.selected_frame_id = frames.first().map(|f| f.id);
            snap.frames = frames;
            snap.scopes = first_scopes;
            snap.variables = first_vars;
            snap.console_lines
                .push(format!("[ark-cdp] Paused (reason={reason})"));
        }
        "Debugger.resumed" => {
            let mut snap = snapshot.lock().unwrap_or_else(|e| e.into_inner());
            snap.status = DebugSessionStatus::Running;
            snap.frames.clear();
            snap.scopes.clear();
            snap.variables.clear();
        }
        "Runtime.consoleAPICalled" => {
            let args = params
                .get("args")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|a| {
                            a.get("value")
                                .map(|v| v.to_string().trim_matches('"').to_owned())
                                .or_else(|| {
                                    a.get("description")
                                        .and_then(Value::as_str)
                                        .map(str::to_owned)
                                })
                        })
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .unwrap_or_default();
            if !args.is_empty() {
                let mut snap = snapshot.lock().unwrap_or_else(|e| e.into_inner());
                snap.console_lines.push(format!("[console] {args}"));
            }
        }
        "Debugger.closed" => {
            let mut snap = snapshot.lock().unwrap_or_else(|e| e.into_inner());
            snap.status = DebugSessionStatus::Stopped;
            snap.console_lines
                .push("[ark-cdp] Debugger connection closed".to_owned());
        }
        _ => {}
    }
}

fn resolve_cdp_url_to_path(url: &str, workspace_root: Option<&Path>) -> Option<PathBuf> {
    let stripped = url.strip_prefix("file://").unwrap_or(url);
    if stripped.is_empty() {
        return None;
    }
    let direct = PathBuf::from(stripped);
    if direct.is_file() {
        return Some(direct);
    }
    if let Some(root) = workspace_root {
        let joined = root.join(stripped.trim_start_matches('/'));
        if joined.is_file() {
            return Some(joined);
        }
        if let Some(name) = Path::new(stripped).file_name().and_then(|n| n.to_str()) {
            let entry_ets = root.join("entry/src/main/ets/pages").join(name);
            if entry_ets.is_file() {
                return Some(entry_ets);
            }
        }
    }
    Some(direct)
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
            u64::from_be_bytes(ext) as usize
        }
        n => n as usize,
    };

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
