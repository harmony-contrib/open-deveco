//! 标准 DAP（Debug Adapter Protocol）`Content-Length` 帧收发与 Stdio/TCP 客户端。
//!
//! 兼容 `ohosvscode/arkts-dap`（ArkTS 调试）与 LLVM `lldb-dap` / `lldb-vscode`（Native C++/Rust 调试）。

use std::collections::HashMap;
use std::env;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::Duration;

use open_deveco_core::{
    CoreError, CoreResult, DebugScope, DebugSessionSnapshot, DebugSessionStatus, DebugStackFrame,
    DebugVariable, SourceBreakpoint, ToolchainSettings,
};
use serde_json::{Value, json};

pub fn write_dap_frame<W: Write>(writer: &mut W, payload: &Value) -> CoreResult<()> {
    let body = serde_json::to_vec(payload)
        .map_err(|e| CoreError::Internal(format!("failed to serialize DAP message: {e}")))?;
    let header = format!("Content-Length: {}\r\n\r\n", body.len());
    writer
        .write_all(header.as_bytes())
        .map_err(|e| CoreError::ProcessFailed(format!("failed to write DAP header: {e}")))?;
    writer
        .write_all(&body)
        .map_err(|e| CoreError::ProcessFailed(format!("failed to write DAP body: {e}")))?;
    writer
        .flush()
        .map_err(|e| CoreError::ProcessFailed(format!("failed to flush DAP stream: {e}")))?;
    Ok(())
}

pub fn read_dap_frame<R: BufRead>(reader: &mut R) -> CoreResult<Option<Value>> {
    let mut content_length: Option<usize> = None;
    let mut header_line = String::new();
    loop {
        header_line.clear();
        let n = reader
            .read_line(&mut header_line)
            .map_err(|e| CoreError::ProcessFailed(format!("failed to read DAP header: {e}")))?;
        if n == 0 {
            return Ok(None);
        }
        let trimmed = header_line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            if k.eq_ignore_ascii_case("Content-Length") {
                if let Ok(len) = v.trim().parse::<usize>() {
                    content_length = Some(len);
                }
            }
        }
    }
    let Some(len) = content_length else {
        return Err(CoreError::Internal(
            "DAP frame missing Content-Length header".to_owned(),
        ));
    };
    let mut buf = vec![0u8; len];
    reader
        .read_exact(&mut buf)
        .map_err(|e| CoreError::ProcessFailed(format!("failed to read DAP body: {e}")))?;
    let msg: Value = serde_json::from_slice(&buf)
        .map_err(|e| CoreError::Internal(format!("invalid DAP JSON body: {e}")))?;
    Ok(Some(msg))
}

/// 查找本机可用的 `arkts-dap` 或 `lldb-dap` 可执行文件。
pub fn resolve_dap_adapter(toolchain: &ToolchainSettings, native_lldb: bool) -> Option<PathBuf> {
    let names: &[&str] = if native_lldb {
        if cfg!(target_os = "windows") {
            &["lldb-dap.exe", "lldb-vscode.exe", "lldb-dap", "lldb-vscode"]
        } else {
            &["lldb-dap", "lldb-vscode"]
        }
    } else if cfg!(target_os = "windows") {
        &["arkts-dap.exe", "arkts-dap"]
    } else {
        &["arkts-dap"]
    };

    if let Some(sdk) = toolchain
        .sdk_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let root = Path::new(sdk);
        let candidates = [
            root.join("toolchains"),
            root.join("native/llvm/bin"),
            root.join("default/openharmony/toolchains"),
            root.join("default/openharmony/native/llvm/bin"),
            root.join("default/hms/toolchains"),
        ];
        for dir in candidates {
            for name in names {
                let p = dir.join(name);
                if p.is_file() {
                    return Some(p);
                }
            }
        }
    }

    if let Some(path_var) = env::var_os("PATH") {
        for dir in env::split_paths(&path_var) {
            for name in names {
                let p = dir.join(name);
                if p.is_file() {
                    return Some(p);
                }
            }
        }
    }
    None
}

type PendingMap = HashMap<i64, mpsc::Sender<CoreResult<Value>>>;

pub struct DapClient {
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    next_seq: AtomicI64,
    pending: Arc<Mutex<PendingMap>>,
    child: Mutex<Option<Child>>,
}

impl DapClient {
    pub fn spawn_stdio(program: &Path, args: &[&str], cwd: Option<&Path>) -> CoreResult<(Arc<Self>, mpsc::Receiver<Value>)> {
        let mut cmd = Command::new(program);
        cmd.args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(dir) = cwd {
            cmd.current_dir(dir);
        }
        let mut child = cmd.spawn().map_err(|e| {
            CoreError::ProcessFailed(format!("failed to spawn {}: {e}", program.display()))
        })?;
        let stdin = child.stdin.take().ok_or_else(|| {
            CoreError::ProcessFailed("DAP child stdin unavailable".to_owned())
        })?;
        let stdout = child.stdout.take().ok_or_else(|| {
            CoreError::ProcessFailed("DAP child stdout unavailable".to_owned())
        })?;
        Ok(Self::from_streams(
            Box::new(stdin),
            Box::new(BufReader::new(stdout)),
            Some(child),
        ))
    }

    pub fn connect_tcp(addr: &str) -> CoreResult<(Arc<Self>, mpsc::Receiver<Value>)> {
        let stream = TcpStream::connect(addr)
            .map_err(|e| CoreError::ProcessFailed(format!("failed to connect DAP {addr}: {e}")))?;
        let reader_stream = stream.try_clone().map_err(|e| {
            CoreError::ProcessFailed(format!("failed to clone DAP TCP stream: {e}"))
        })?;
        Ok(Self::from_streams(
            Box::new(stream),
            Box::new(BufReader::new(reader_stream)),
            None,
        ))
    }

    fn from_streams(
        writer: Box<dyn Write + Send>,
        mut reader: Box<dyn BufRead + Send>,
        child: Option<Child>,
    ) -> (Arc<Self>, mpsc::Receiver<Value>) {
        let pending: Arc<Mutex<PendingMap>> = Arc::new(Mutex::new(HashMap::new()));
        let pending_reader = Arc::clone(&pending);
        let (ev_tx, ev_rx) = mpsc::channel::<Value>();

        let client = Arc::new(Self {
            writer: Arc::new(Mutex::new(writer)),
            next_seq: AtomicI64::new(1),
            pending,
            child: Mutex::new(child),
        });

        thread::spawn(move || {
            loop {
                match read_dap_frame(&mut reader) {
                    Ok(Some(msg)) => {
                        let msg_type = msg.get("type").and_then(Value::as_str).unwrap_or("");
                        match msg_type {
                            "response" => {
                                if let Some(req_seq) = msg.get("request_seq").and_then(Value::as_i64) {
                                    let tx = pending_reader
                                        .lock()
                                        .unwrap_or_else(|e| e.into_inner())
                                        .remove(&req_seq);
                                    if let Some(tx) = tx {
                                        let ok = msg
                                            .get("success")
                                            .and_then(Value::as_bool)
                                            .unwrap_or(false);
                                        if ok {
                                            let body = msg.get("body").cloned().unwrap_or(Value::Null);
                                            let _ = tx.send(Ok(body));
                                        } else {
                                            let err = msg
                                                .get("message")
                                                .and_then(Value::as_str)
                                                .unwrap_or("DAP request failed")
                                                .to_owned();
                                            let _ = tx.send(Err(CoreError::ProcessFailed(err)));
                                        }
                                    }
                                }
                            }
                            "event" => {
                                let _ = ev_tx.send(msg);
                            }
                            _ => {}
                        }
                    }
                    Ok(None) | Err(_) => {
                        let mut guard = pending_reader.lock().unwrap_or_else(|e| e.into_inner());
                        for (_, tx) in guard.drain() {
                            let _ = tx.send(Err(CoreError::ProcessFailed(
                                "DAP transport closed".to_owned(),
                            )));
                        }
                        break;
                    }
                }
            }
        });

        (client, ev_rx)
    }

    pub fn request(&self, command: &str, arguments: Value) -> CoreResult<Value> {
        let seq = self.next_seq.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::channel();
        self.pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(seq, tx);

        let payload = json!({
            "seq": seq,
            "type": "request",
            "command": command,
            "arguments": arguments,
        });

        {
            let mut w = self.writer.lock().unwrap_or_else(|e| e.into_inner());
            if let Err(err) = write_dap_frame(&mut *w, &payload) {
                self.pending
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&seq);
                return Err(err);
            }
        }

        rx.recv_timeout(Duration::from_secs(8)).map_err(|_| {
            self.pending
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&seq);
            CoreError::ProcessFailed(format!("DAP request '{command}' timed out"))
        })?
    }

    pub fn initialize(&self, adapter_id: &str) -> CoreResult<Value> {
        self.request(
            "initialize",
            json!({
                "clientID": "open-deveco",
                "clientName": "Open-DevEco",
                "adapterID": adapter_id,
                "linesStartAt1": true,
                "columnsStartAt1": true,
                "pathFormat": "path",
                "supportsVariableType": true,
                "supportsRunInTerminalRequest": false
            }),
        )
    }

    pub fn attach(&self, args: Value) -> CoreResult<Value> {
        self.request("attach", args)
    }

    pub fn configuration_done(&self) -> CoreResult<Value> {
        self.request("configurationDone", json!({}))
    }

    pub fn set_breakpoints(
        &self,
        file: &Path,
        lines: &[u32],
    ) -> CoreResult<Vec<SourceBreakpoint>> {
        let bps: Vec<Value> = lines.iter().map(|&line| json!({ "line": line })).collect();
        let body = self.request(
            "setBreakpoints",
            json!({
                "source": {
                    "name": file.file_name().and_then(|n| n.to_str()).unwrap_or("source.ets"),
                    "path": file.to_string_lossy(),
                },
                "breakpoints": bps,
                "sourceModified": false,
            }),
        )?;
        let out = body
            .get("breakpoints")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .enumerate()
                    .map(|(i, bp)| SourceBreakpoint {
                        file: file.to_path_buf(),
                        line: bp
                            .get("line")
                            .and_then(Value::as_u64)
                            .map(|v| v as u32)
                            .unwrap_or_else(|| lines.get(i).copied().unwrap_or(1)),
                        condition: None,
                        verified: bp.get("verified").and_then(Value::as_bool).unwrap_or(false),
                    })
                    .collect()
            })
            .unwrap_or_else(|| {
                lines
                    .iter()
                    .map(|&line| SourceBreakpoint {
                        file: file.to_path_buf(),
                        line,
                        condition: None,
                        verified: false,
                    })
                    .collect()
            });
        Ok(out)
    }

    pub fn continue_thread(&self, thread_id: i64) -> CoreResult<()> {
        let _ = self.request("continue", json!({ "threadId": thread_id }))?;
        Ok(())
    }

    pub fn pause_thread(&self, thread_id: i64) -> CoreResult<()> {
        let _ = self.request("pause", json!({ "threadId": thread_id }))?;
        Ok(())
    }

    pub fn next_step(&self, thread_id: i64) -> CoreResult<()> {
        let _ = self.request("next", json!({ "threadId": thread_id }))?;
        Ok(())
    }

    pub fn step_in(&self, thread_id: i64) -> CoreResult<()> {
        let _ = self.request("stepIn", json!({ "threadId": thread_id }))?;
        Ok(())
    }

    pub fn step_out(&self, thread_id: i64) -> CoreResult<()> {
        let _ = self.request("stepOut", json!({ "threadId": thread_id }))?;
        Ok(())
    }

    pub fn threads(&self) -> CoreResult<Vec<i64>> {
        let body = self.request("threads", json!({}))?;
        let ids = body
            .get("threads")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|t| t.get("id").and_then(Value::as_i64))
                    .collect()
            })
            .unwrap_or_default();
        Ok(ids)
    }

    pub fn stack_trace(&self, thread_id: i64) -> CoreResult<Vec<DebugStackFrame>> {
        let body = self.request(
            "stackTrace",
            json!({
                "threadId": thread_id,
                "startFrame": 0,
                "levels": 30
            }),
        )?;
        let frames = body
            .get("stackFrames")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|f| {
                        let id = f.get("id").and_then(Value::as_i64)?;
                        let name = f
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or("<frame>")
                            .to_owned();
                        let file = f
                            .get("source")
                            .and_then(|s| s.get("path"))
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                            .map(PathBuf::from);
                        let line = f.get("line").and_then(Value::as_u64).unwrap_or(0) as u32;
                        let column = f.get("column").and_then(Value::as_u64).unwrap_or(1) as u32;
                        Some(DebugStackFrame {
                            id,
                            name,
                            file,
                            line,
                            column,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(frames)
    }

    pub fn scopes(&self, frame_id: i64) -> CoreResult<Vec<DebugScope>> {
        let body = self.request("scopes", json!({ "frameId": frame_id }))?;
        let scopes = body
            .get("scopes")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|s| {
                        let name = s.get("name").and_then(Value::as_str)?.to_owned();
                        let variables_reference = s
                            .get("variablesReference")
                            .and_then(Value::as_i64)
                            .unwrap_or(0);
                        let expensive = s.get("expensive").and_then(Value::as_bool).unwrap_or(false);
                        Some(DebugScope {
                            name,
                            variables_reference,
                            expensive,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(scopes)
    }

    pub fn variables(&self, variables_reference: i64) -> CoreResult<Vec<DebugVariable>> {
        if variables_reference <= 0 {
            return Ok(Vec::new());
        }
        let body = self.request(
            "variables",
            json!({ "variablesReference": variables_reference }),
        )?;
        let vars = body
            .get("variables")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| {
                        let name = v.get("name").and_then(Value::as_str)?.to_owned();
                        let value = v.get("value").and_then(Value::as_str).unwrap_or("").to_owned();
                        let var_type = v.get("type").and_then(Value::as_str).map(str::to_owned);
                        let variables_reference = v
                            .get("variablesReference")
                            .and_then(Value::as_i64)
                            .unwrap_or(0);
                        Some(DebugVariable {
                            name,
                            value,
                            var_type,
                            variables_reference,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(vars)
    }

    pub fn evaluate(&self, frame_id: Option<i64>, expression: &str) -> CoreResult<String> {
        let mut args = json!({
            "expression": expression,
            "context": "repl",
        });
        if let Some(fid) = frame_id {
            args["frameId"] = json!(fid);
        }
        let body = self.request("evaluate", args)?;
        Ok(body
            .get("result")
            .and_then(Value::as_str)
            .unwrap_or("<empty>")
            .to_owned())
    }

    pub fn disconnect(&self) {
        let _ = self.request("disconnect", json!({ "terminateDebuggee": true }));
        if let Some(mut child) = self.child.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

pub fn apply_dap_event(
    client: &DapClient,
    event: &Value,
    snapshot: &Arc<Mutex<DebugSessionSnapshot>>,
) {
    let ev_name = event.get("event").and_then(Value::as_str).unwrap_or("");
    let body = event.get("body").cloned().unwrap_or(Value::Null);
    match ev_name {
        "stopped" => {
            let reason = body
                .get("reason")
                .and_then(Value::as_str)
                .unwrap_or("breakpoint")
                .to_owned();
            let thread_id = body.get("threadId").and_then(Value::as_i64).unwrap_or(1);
            let frames = client.stack_trace(thread_id).unwrap_or_default();
            let first_frame_id = frames.first().map(|f| f.id);
            let scopes = first_frame_id
                .and_then(|fid| client.scopes(fid).ok())
                .unwrap_or_default();
            let variables = scopes
                .first()
                .and_then(|sc| client.variables(sc.variables_reference).ok())
                .unwrap_or_default();
            let mut snap = snapshot.lock().unwrap_or_else(|e| e.into_inner());
            snap.status = DebugSessionStatus::Paused {
                thread_id,
                reason: reason.clone(),
            };
            snap.active_thread_id = Some(thread_id);
            snap.selected_frame_id = first_frame_id;
            snap.frames = frames;
            snap.scopes = scopes;
            snap.variables = variables;
            snap.console_lines
                .push(format!("[dap] Paused (thread={thread_id}, reason={reason})"));
        }
        "continued" => {
            let mut snap = snapshot.lock().unwrap_or_else(|e| e.into_inner());
            snap.status = DebugSessionStatus::Running;
            snap.frames.clear();
            snap.scopes.clear();
            snap.variables.clear();
        }
        "terminated" | "exited" => {
            let mut snap = snapshot.lock().unwrap_or_else(|e| e.into_inner());
            snap.status = DebugSessionStatus::Stopped;
            snap.console_lines.push(format!("[dap] Session {ev_name}"));
        }
        "output" => {
            if let Some(txt) = body.get("output").and_then(Value::as_str) {
                let mut snap = snapshot.lock().unwrap_or_else(|e| e.into_inner());
                for line in txt.lines() {
                    snap.console_lines.push(line.to_owned());
                }
                if snap.console_lines.len() > 1000 {
                    let drop_n = snap.console_lines.len() - 1000;
                    snap.console_lines.drain(0..drop_n);
                }
            }
        }
        _ => {}
    }
}
