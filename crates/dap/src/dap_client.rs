//! 标准 DAP（Debug Adapter Protocol）`Content-Length` 帧收发与 Stdio/TCP 客户端。
//!
//! 兼容 `ohosvscode/arkts-dap`（ArkTS 调试）与 LLVM `lldb-dap` / `lldb-vscode`（Native C++/Rust 调试）。

mod capabilities;
mod points;

use std::collections::HashMap;
use std::env;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use crate::inspection::{Inspector, clear};
use open_deveco_core::DebugThread;
use open_deveco_core::{
    CoreError, CoreResult, DebugScope, DebugSessionSnapshot, DebugSessionStatus, DebugStackFrame,
    DebugVariable, SourceBreakpoint, ToolchainSettings, validate_loopback_host,
    validate_loopback_socket_str,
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
    let mut remaining = 8192_u64;
    loop {
        header_line.clear();
        let n = reader
            .by_ref()
            .take(remaining)
            .read_line(&mut header_line)
            .map_err(|e| CoreError::ProcessFailed(format!("failed to read DAP header: {e}")))?;
        if n == 0 {
            return Ok(None);
        }
        remaining -= n as u64;
        if remaining == 0 {
            return Err(CoreError::ProcessFailed("Oversized DAP header".into()));
        }
        let trimmed = header_line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':')
            && k.eq_ignore_ascii_case("Content-Length")
        {
            let len = v
                .trim()
                .parse::<usize>()
                .map_err(|_| CoreError::ProcessFailed("Invalid DAP content length".into()))?;
            if len > 16 * 1024 * 1024 || content_length.replace(len).is_some() {
                return Err(CoreError::ProcessFailed(
                    "Invalid or oversized DAP frame".into(),
                ));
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

    if native_lldb && let Some(root) = crate::native::ndk(toolchain) {
        for name in names {
            let executable = root.join("llvm/bin").join(name);
            if executable.is_file() {
                return Some(executable);
            }
        }
    }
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

#[derive(Default)]
struct PendingMap {
    requests: HashMap<i64, mpsc::Sender<CoreResult<Value>>>,
    // A child may close stdout before the very first request is enqueued.
    closed: Option<CoreError>,
}

pub struct DapClient {
    pub(crate) supports_modules: std::sync::OnceLock<bool>,
    pub(crate) symbols_lock: Mutex<()>,
    pub(crate) mixed_entry: std::sync::atomic::AtomicU64,
    pub(super) hex: std::sync::atomic::AtomicBool,
    hits: Mutex<points::Breakpoints>,
    pub(super) native_caps: std::sync::OnceLock<crate::native_inspection::Capabilities>,
    pub(super) cursor: crate::controls::Cursor,
    pub(super) capabilities: Mutex<open_deveco_core::DebugCapabilities>,
    pub(super) maps: Mutex<crate::source_map::Maps>,
    pub(super) step_targets: Mutex<Option<crate::commands::StepTargets>>,
    writer: mpsc::SyncSender<Value>,
    terminate_debuggee: bool,
    next_seq: AtomicI64,
    pending: Arc<Mutex<PendingMap>>,
    child: Mutex<Option<Child>>,
}

impl DapClient {
    pub fn spawn_stdio(
        program: &Path,
        args: &[&str],
        cwd: Option<&Path>,
    ) -> CoreResult<(Arc<Self>, mpsc::Receiver<Value>)> {
        Self::spawn_process(program, args, cwd, false)
    }

    pub(super) fn spawn_process(
        program: &Path,
        args: &[&str],
        cwd: Option<&Path>,
        terminate_debuggee: bool,
    ) -> CoreResult<(Arc<Self>, mpsc::Receiver<Value>)> {
        Self::spawn_process_with_env(program, args, &[], cwd, terminate_debuggee)
    }

    pub(super) fn spawn_process_with_env(
        program: &Path,
        args: &[&str],
        env: &[(&str, &str)],
        cwd: Option<&Path>,
        terminate_debuggee: bool,
    ) -> CoreResult<(Arc<Self>, mpsc::Receiver<Value>)> {
        let mut cmd = Command::new(program);
        cmd.args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        for (k, v) in env {
            cmd.env(k, v);
        }
        if let Some(dir) = cwd {
            cmd.current_dir(dir);
        }
        let mut child = cmd.spawn().map_err(|e| {
            CoreError::ProcessFailed(format!("failed to spawn {}: {e}", program.display()))
        })?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            reap(child);
            return Err(CoreError::ProcessFailed(
                "DAP child pipes unavailable".into(),
            ));
        };
        Ok(Self::from_streams(
            Box::new(stdin),
            Box::new(BufReader::new(stdout)),
            Some(child),
            terminate_debuggee,
        ))
    }

    /// Connect strictly to a verified loopback TCP DAP endpoint.
    pub fn connect_tcp(addr: &str) -> CoreResult<(Arc<Self>, mpsc::Receiver<Value>)> {
        let addrs = validate_loopback_socket_str(addr).map_err(CoreError::InvalidInput)?;
        Self::connect_tcp_loopback(&addrs, Duration::from_secs(5), false, None, &|| false)
    }

    /// Connect with bounded retries over pre-validated loopback `SocketAddr`s,
    /// synchronously reaping `child` if the handshake or connection fails.
    pub(super) fn connect_tcp_loopback(
        addrs: &[SocketAddr],
        timeout: Duration,
        terminate_debuggee: bool,
        mut child: Option<Child>,
        cancelled: &dyn Fn() -> bool,
    ) -> CoreResult<(Arc<Self>, mpsc::Receiver<Value>)> {
        if addrs.is_empty() || addrs.iter().any(|a| !a.ip().is_loopback() || a.port() == 0) {
            if let Some(child) = child.take() {
                reap(child);
            }
            return Err(CoreError::InvalidInput(
                "DAP TCP connection requires non-zero loopback socket addresses".into(),
            ));
        }
        let deadline = Instant::now() + timeout.max(Duration::from_millis(50));
        let mut last_err = None;
        loop {
            if cancelled() {
                if let Some(child) = child.take() {
                    reap(child);
                }
                return Err(CoreError::ProcessFailed("DAP TCP connect cancelled".into()));
            }
            if let Some(proc_child) = child.as_mut()
                && let Ok(Some(status)) = proc_child.try_wait()
            {
                child.take();
                return Err(CoreError::ProcessFailed(format!(
                    "DAP TCP adapter exited prematurely ({status})"
                )));
            }
            for addr in addrs {
                let remaining = deadline.saturating_duration_since(Instant::now());
                let slice = remaining.min(Duration::from_millis(250));
                if !slice.is_zero() {
                    match TcpStream::connect_timeout(addr, slice) {
                        Ok(stream) => {
                            let reader_stream = match stream.try_clone() {
                                Ok(s) => s,
                                Err(e) => {
                                    if let Some(child) = child.take() {
                                        reap(child);
                                    }
                                    return Err(CoreError::ProcessFailed(format!(
                                        "failed to clone DAP TCP stream: {e}"
                                    )));
                                }
                            };
                            return Ok(Self::from_streams(
                                Box::new(stream),
                                Box::new(BufReader::new(reader_stream)),
                                child,
                                terminate_debuggee,
                            ));
                        }
                        Err(err) => last_err = Some(err),
                    }
                }
            }
            if Instant::now() >= deadline {
                if let Some(child) = child.take() {
                    reap(child);
                }
                let detail = last_err
                    .map(|e| e.to_string())
                    .unwrap_or_else(|| "timed out".into());
                return Err(CoreError::ProcessFailed(format!(
                    "failed to connect loopback DAP TCP socket: {detail}"
                )));
            }
            thread::sleep(Duration::from_millis(20));
        }
    }

    /// Spawn a local DAP adapter process listening on a strictly loopback TCP
    /// endpoint and connect with bounded retries.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn spawn_tcp_adapter(
        program: &Path,
        args: &[&str],
        env: &[(&str, &str)],
        cwd: Option<&Path>,
        host: &str,
        port: u16,
        timeout: Duration,
        terminate_debuggee: bool,
        cancelled: &dyn Fn() -> bool,
    ) -> CoreResult<(Arc<Self>, mpsc::Receiver<Value>)> {
        let addrs = validate_loopback_host(host, port).map_err(CoreError::InvalidInput)?;
        let mut cmd = Command::new(program);
        cmd.args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        for (k, v) in env {
            cmd.env(k, v);
        }
        if let Some(dir) = cwd {
            cmd.current_dir(dir);
        }
        let child = cmd.spawn().map_err(|e| {
            CoreError::ProcessFailed(format!("failed to spawn {}: {e}", program.display()))
        })?;
        Self::connect_tcp_loopback(&addrs, timeout, terminate_debuggee, Some(child), cancelled)
    }

    fn from_streams(
        mut writer: Box<dyn Write + Send>,
        mut reader: Box<dyn BufRead + Send>,
        child: Option<Child>,
        terminate_debuggee: bool,
    ) -> (Arc<Self>, mpsc::Receiver<Value>) {
        let pending: Arc<Mutex<PendingMap>> = Arc::new(Mutex::new(PendingMap::default()));
        let pending_reader = Arc::clone(&pending);
        let (ev_tx, ev_rx) = mpsc::channel::<Value>();

        // A sidecar may stop reading its stdin. Keep writes off the caller
        // thread so the launch deadline can still cancel and reap that process.
        let (outgoing, requests) = mpsc::sync_channel::<Value>(64);
        let client = Arc::new(Self {
            hex: Default::default(),
            hits: Default::default(),
            native_caps: std::sync::OnceLock::new(),
            maps: Mutex::default(),
            cursor: Mutex::default(),
            supports_modules: Default::default(),
            symbols_lock: Default::default(),
            mixed_entry: Default::default(),
            capabilities: Mutex::default(),
            step_targets: Mutex::default(),
            writer: outgoing,
            terminate_debuggee,
            next_seq: AtomicI64::new(1),
            pending,
            child: Mutex::new(child),
        });

        let pending_writer = Arc::clone(&client.pending);
        thread::spawn(move || {
            for message in requests {
                if let Err(error) = write_dap_frame(&mut writer, &message) {
                    fail_pending(&pending_writer, error);
                    break;
                }
            }
        });
        thread::spawn(move || {
            loop {
                match read_dap_frame(&mut reader) {
                    Ok(Some(msg)) => {
                        let msg_type = msg.get("type").and_then(Value::as_str).unwrap_or("");
                        match msg_type {
                            "response" => {
                                if let Some(req_seq) =
                                    msg.get("request_seq").and_then(Value::as_i64)
                                {
                                    let tx = pending_reader
                                        .lock()
                                        .unwrap_or_else(|e| e.into_inner())
                                        .requests
                                        .remove(&req_seq);
                                    if let Some(tx) = tx {
                                        let ok = msg
                                            .get("success")
                                            .and_then(Value::as_bool)
                                            .unwrap_or(false);
                                        if ok {
                                            let body =
                                                msg.get("body").cloned().unwrap_or(Value::Null);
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
                                let Ok(()) = ev_tx.send(msg) else {
                                    fail_pending(
                                        &pending_reader,
                                        CoreError::ProcessFailed(
                                            "DAP event receiver closed".into(),
                                        ),
                                    );
                                    break;
                                };
                            }
                            _ => {}
                        }
                    }
                    result => {
                        fail_pending(
                            &pending_reader,
                            result.err().unwrap_or_else(|| {
                                CoreError::ProcessFailed("DAP transport closed".into())
                            }),
                        );
                        break;
                    }
                }
            }
        });

        (client, ev_rx)
    }

    pub(super) fn begin(&self, command: &str, arguments: Value) -> CoreResult<Pending<'_>> {
        let seq = self.next_seq.fetch_add(1, Ordering::Relaxed);
        let (tx, response) = mpsc::channel();
        {
            let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(error) = &pending.closed {
                return Err(error.clone());
            }
            pending.requests.insert(seq, tx);
        }
        let request = Pending {
            client: self,
            seq,
            response,
        };
        let payload = json!({
            "seq": seq,
            "type": "request",
            "command": command,
            "arguments": arguments
        });
        self.writer
            .try_send(payload)
            .map_err(|e| CoreError::ProcessFailed(format!("DAP writer unavailable: {e}")))?;
        Ok(request)
    }

    pub fn request(&self, command: &str, arguments: Value) -> CoreResult<Value> {
        self.begin(command, arguments)?.wait(command)
    }

    pub(super) fn initialize_args(adapter_id: &str) -> Value {
        json!({
            "clientID":"open-deveco","clientName":"Open-DevEco","adapterID":adapter_id,
            "linesStartAt1":true,"columnsStartAt1":true,"pathFormat":"path",
            "supportsVariableType":true, "supportsVariablePaging":true,"supportsRunInTerminalRequest":false,
            "supportsStartDebuggingRequest":false
        })
    }

    pub fn initialize(&self, adapter_id: &str) -> CoreResult<Value> {
        let caps = self.request("initialize", Self::initialize_args(adapter_id))?;
        self.supports_modules
            .get_or_init(|| caps["supportsModulesRequest"] == true);
        if adapter_id == "lldb" {
            self.native_caps
                .get_or_init(|| crate::native_inspection::Capabilities::from_dap(&caps));
        }
        self.update_capabilities(&caps);
        Ok(caps)
    }

    pub fn attach(&self, args: Value) -> CoreResult<Value> {
        self.request("attach", args)
    }

    pub fn configuration_done(&self) -> CoreResult<Value> {
        self.request("configurationDone", json!({}))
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

    pub(super) fn configure_maps(&self, root: Option<&Path>, product: Option<&str>) {
        *self.maps.lock().unwrap() = crate::source_map::Maps::load(root, product);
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
        Ok(self.threads_named()?.into_iter().map(|t| t.id).collect())
    }

    pub fn stack_trace(&self, thread_id: i64) -> CoreResult<Vec<DebugStackFrame>> {
        let body = self.pages("stackTrace", json!({"threadId": thread_id}))?;
        let maps = self.maps.lock().unwrap();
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
                        let (file, line, column) = file
                            .as_ref()
                            .and_then(|p| {
                                maps.original(
                                    p.to_str()?,
                                    (line.saturating_sub(1), column.saturating_sub(1)),
                                )
                            })
                            .map(|(p, (l, c))| (Some(p), l.saturating_add(1), c.saturating_add(1)))
                            .unwrap_or((file, line, column));
                        Some(DebugStackFrame {
                            origin: open_deveco_core::FrameOrigin::Adapter,
                            instruction_pointer: f["instructionPointerReference"]
                                .as_str()
                                .map(String::from),
                            module: f.get("moduleId").filter(|v| !v.is_null()).map(|x| {
                                x.as_str()
                                    .map(str::to_string)
                                    .unwrap_or_else(|| x.to_string())
                            }),
                            can_restart: f["canRestart"] != false,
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
                        let expensive =
                            s.get("expensive").and_then(Value::as_bool).unwrap_or(false);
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
        let body = self.pages(
            "variables",
            json!({"variablesReference":variables_reference}),
        )?;
        let vars = body
            .get("variables")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| {
                        let name = v.get("name").and_then(Value::as_str)?.to_owned();
                        let value = v
                            .get("value")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_owned();
                        let var_type = v.get("type").and_then(Value::as_str).map(str::to_owned);
                        let variables_reference = v
                            .get("variablesReference")
                            .and_then(Value::as_i64)
                            .unwrap_or(0);
                        Some(DebugVariable {
                            memory_reference: v["memoryReference"].as_str().map(str::to_owned),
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
        if let Ok(request) = self.begin(
            "disconnect",
            json!({"terminateDebuggee":self.terminate_debuggee}),
        ) {
            // A crashed adapter should not block UI teardown.
            let _ = request.response.recv_timeout(Duration::from_secs(1));
        }
        self.shutdown();
    }

    pub(super) fn shutdown(&self) {
        if let Some(child) = self.child.lock().unwrap_or_else(|e| e.into_inner()).take() {
            reap(child);
        }
    }
}

impl Drop for DapClient {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn reap(mut child: Child) {
    if let Err(error) = child.kill() {
        log::debug!("DAP child termination: {error}");
    }
    if let Err(error) = child.wait() {
        log::warn!("Failed to reap DAP child: {error}");
    }
}

fn fail_pending(pending: &Mutex<PendingMap>, error: CoreError) {
    let mut pending = pending.lock().unwrap_or_else(|e| e.into_inner());
    pending.closed.get_or_insert_with(|| error.clone());
    for (_, tx) in pending.requests.drain() {
        let _ = tx.send(Err(error.clone()));
    }
}

#[cfg(test)]
#[test]
fn closing_event_receiver_releases_pending_requests() {
    let (reader, mut adapter) = std::io::pipe().unwrap();
    let (client, events) = DapClient::from_streams(
        Box::new(std::io::sink()),
        Box::new(BufReader::new(reader)),
        None,
        false,
    );
    let pending = client.begin("launch", json!({})).unwrap();
    drop(events);
    write_dap_frame(
        &mut adapter,
        &json!({"type":"event", "event":"initialized"}),
    )
    .unwrap();
    let result = pending
        .response
        .recv_timeout(Duration::from_secs(2))
        .unwrap();
    assert!(
        matches!(result, Err(CoreError::ProcessFailed(message)) if message == "DAP event receiver closed")
    );
    assert!(client.begin("threads", json!({})).is_err());
}

pub(super) struct Pending<'a> {
    client: &'a DapClient,
    seq: i64,
    pub(super) response: mpsc::Receiver<CoreResult<Value>>,
}

impl Pending<'_> {
    pub(super) fn wait(self, command: &str) -> CoreResult<Value> {
        self.response
            .recv_timeout(Duration::from_secs(8))
            .map_err(|_| CoreError::ProcessFailed(format!("DAP request '{command}' timed out")))?
    }
}

impl Drop for Pending<'_> {
    fn drop(&mut self) {
        self.client
            .pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .requests
            .remove(&self.seq);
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
        "capabilities" => {
            let mut snap = snapshot.lock().unwrap();
            let caps = client.update_capabilities(&body["capabilities"]);
            if !snap.offline && snap.capabilities != caps {
                if !caps.supports_exceptions(snap.exception_mode) {
                    snap.exception_mode = Default::default();
                }
                snap.capabilities = caps;
                snap.revision += 1;
            }
        }
        "stopped" => {
            if let Err(e) =
                crate::controls::restore(&client.cursor, &|file, pts| client.set_points(file, pts))
            {
                snapshot.lock().unwrap().console_lines.push(e.to_string());
            }
            let reason = body
                .get("reason")
                .and_then(Value::as_str)
                .unwrap_or("breakpoint")
                .to_owned();
            let thread_id = body.get("threadId").and_then(Value::as_i64).unwrap_or(1);
            // LLDB can report one stop per thread in a core file. Keep the
            // faulting thread selected while listing all threads for inspection.
            {
                let snap = snapshot.lock().unwrap();
                if snap.offline
                    && snap.selected_frame_id.is_some()
                    && (body["preserveFocusHint"] == true
                        || snap.active_thread_id == Some(thread_id))
                {
                    return;
                }
            }
            match client.filter_breakpoints(snapshot, &body, thread_id) {
                Ok(true) => return,
                Err(e) => snapshot.lock().unwrap().console_lines.push(e.to_string()),
                _ => {}
            }
            crate::orchestration::stepping::restore(client, snapshot);
            client.pause(snapshot, thread_id, reason);
        }
        "thread" => match client.threads_named() {
            Ok(threads) => snapshot.lock().unwrap().threads = threads,
            Err(e) => snapshot.lock().unwrap().console_lines.push(e.to_string()),
        },
        "continued" => {
            let mut snap = snapshot.lock().unwrap_or_else(|e| e.into_inner());
            snap.status = DebugSessionStatus::Running;
            clear(&mut snap);
        }
        "terminated" | "exited" => {
            let mut snap = snapshot.lock().unwrap_or_else(|e| e.into_inner());
            clear(&mut snap);
            snap.status = DebugSessionStatus::Stopped;
            snap.console_lines.push(format!("[dap] Session {ev_name}"));
        }
        "breakpoint" => {
            // A pending native breakpoint can resolve when a shared object loads.
            let bp = &body["breakpoint"];
            let message = bp["message"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            if let (Some(path), Some(line), Some(verified)) = (
                bp["source"]["path"].as_str(),
                bp["line"].as_u64(),
                bp["verified"].as_bool(),
            ) {
                let event_path = Path::new(path);
                let norm_event = open_deveco_core::path::normalize_workspace_path(event_path);
                let next_verified = verified && body["reason"] != "removed";
                let mut snap = snapshot.lock().unwrap_or_else(|e| e.into_inner());
                for point in &mut snap.breakpoints {
                    let same_file = point.file == event_path
                        || open_deveco_core::path::normalize_workspace_path(&point.file)
                            == norm_event;
                    if same_file && u64::from(point.line) == line {
                        point.verified = point.enabled && next_verified;
                        point.verification_message = if point.verified || !point.enabled {
                            None
                        } else {
                            message.clone()
                        };
                    }
                }
            }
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

impl Inspector for DapClient {
    fn threads_named(&self) -> CoreResult<Vec<DebugThread>> {
        let body = self.request("threads", json!({}))?;
        Ok(body["threads"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|t| {
                Some(DebugThread {
                    id: t["id"].as_i64()?,
                    name: t["name"].as_str().unwrap_or("Thread").into(),
                })
            })
            .collect())
    }
    fn stack(&self, thread: i64) -> CoreResult<Vec<DebugStackFrame>> {
        self.stack_trace(thread)
    }
    fn scopes_for(&self, frame: i64) -> CoreResult<Vec<DebugScope>> {
        self.scopes(frame)
    }
    fn children(&self, parent: i64) -> CoreResult<Vec<DebugVariable>> {
        self.variables(parent)
    }
    fn inspect(&self, frame: i64, expr: &str, context: &str) -> CoreResult<DebugVariable> {
        let data = self.request(
            "evaluate",
            json!({"frameId":frame,"expression":expr,"context":context}),
        )?;
        Ok(DebugVariable {
            memory_reference: data["memoryReference"].as_str().map(str::to_owned),
            name: expr.into(),
            value: data["result"].as_str().unwrap_or_default().into(),
            var_type: data["type"].as_str().map(String::from),
            variables_reference: data["variablesReference"].as_i64().unwrap_or(0),
        })
    }
    fn assign(&self, _frame: i64, parent: i64, name: &str, value: &str) -> CoreResult<()> {
        self.request(
            "setVariable",
            json!({"variablesReference":parent,"name":name,"value":value}),
        )?;
        Ok(())
    }
}
