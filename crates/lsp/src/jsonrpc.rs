//! 第二层标准 LSP JSON-RPC 2.0 Stdio 客户端与 Sidecar 管理（`@arkts/language-server` & `clangd`）。

use std::collections::HashMap;
use std::env;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::Duration;

use open_deveco_core::{
    CodeAction, CompletionItem, CompletionKind, CoreError, CoreResult, Diagnostic,
    DiagnosticSeverity, FileEdit, FoldingRange, HoverInfo, InlayHint, LanguageId, LocationLink,
    ParameterInfo, SignatureHelp, SignatureInfo, TextEdit, TextPosition, TextRange,
    ToolchainSettings, WorkspaceEdit, WorkspaceSymbol,
};
use serde_json::{Value, json};

/// 写入标准 LSP `Content-Length` 帧。
pub fn write_lsp_frame(writer: &mut impl Write, payload: &Value) -> CoreResult<()> {
    let body = serde_json::to_string(payload)
        .map_err(|err| CoreError::Internal(format!("failed to serialize LSP payload: {err}")))?;
    let header = format!("Content-Length: {}\r\n\r\n", body.len());
    writer
        .write_all(header.as_bytes())
        .and_then(|_| writer.write_all(body.as_bytes()))
        .and_then(|_| writer.flush())
        .map_err(|err| CoreError::ProcessFailed(format!("failed writing LSP frame: {err}")))
}

/// 读取一条标准 LSP `Content-Length` 帧。
pub fn read_lsp_frame(reader: &mut impl BufRead) -> CoreResult<Option<Value>> {
    let mut content_length: Option<usize> = None;
    loop {
        let mut line = String::new();
        let n = reader
            .read_line(&mut line)
            .map_err(|err| CoreError::ProcessFailed(format!("failed reading LSP header: {err}")))?;
        if n == 0 {
            return Ok(None);
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            if k.trim().eq_ignore_ascii_case("Content-Length") {
                content_length = v.trim().parse::<usize>().ok();
            }
        }
    }

    let len = content_length.ok_or_else(|| {
        CoreError::ProcessFailed("LSP frame missing Content-Length header".to_owned())
    })?;
    let mut buf = vec![0u8; len];
    reader
        .read_exact(&mut buf)
        .map_err(|err| CoreError::ProcessFailed(format!("failed reading LSP body: {err}")))?;
    let val: Value = serde_json::from_slice(&buf)
        .map_err(|err| CoreError::ProcessFailed(format!("invalid LSP JSON body: {err}")))?;
    Ok(Some(val))
}

pub fn path_to_uri(path: &Path) -> String {
    let abs = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let s = abs.to_string_lossy().replace('\\', "/");
    if s.starts_with('/') {
        format!("file://{s}")
    } else {
        format!("file:///{s}")
    }
}

fn percent_decode(raw: &str) -> String {
    fn hex(b: u8) -> Option<u8> {
        match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            b'A'..=b'F' => Some(b - b'A' + 10),
            _ => None,
        }
    }
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push(h * 16 + l);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn uri_to_path(uri: &str) -> PathBuf {
    let raw = uri.strip_prefix("file://").unwrap_or(uri);
    let raw = percent_decode(raw);
    #[cfg(target_os = "windows")]
    let clean = raw.strip_prefix('/').unwrap_or(&raw);
    #[cfg(not(target_os = "windows"))]
    let clean = raw.as_str();
    PathBuf::from(clean)
}

struct ChannelReader {
    rx: mpsc::Receiver<Vec<u8>>,
    buf: Vec<u8>,
    pos: usize,
}

impl ChannelReader {
    fn new(rx: mpsc::Receiver<Vec<u8>>) -> Self {
        Self {
            rx,
            buf: Vec::new(),
            pos: 0,
        }
    }
}

impl Read for ChannelReader {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        while self.pos >= self.buf.len() {
            match self.rx.recv() {
                Ok(chunk) => {
                    if chunk.is_empty() {
                        return Ok(0);
                    }
                    self.buf = chunk;
                    self.pos = 0;
                }
                Err(_) => return Ok(0),
            }
        }
        let n = (self.buf.len() - self.pos).min(out.len());
        out[..n].copy_from_slice(&self.buf[self.pos..self.pos + n]);
        self.pos += n;
        Ok(n)
    }
}

struct ChannelWriter {
    tx: mpsc::Sender<Vec<u8>>,
}

impl ChannelWriter {
    fn new(tx: mpsc::Sender<Vec<u8>>) -> Self {
        Self { tx }
    }
}

impl Write for ChannelWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.tx
            .send(buf.to_vec())
            .map_err(|_| std::io::Error::new(std::io::ErrorKind::BrokenPipe, "LSP channel closed"))?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

struct LogWriter {
    name: String,
    buf: Vec<u8>,
}

impl LogWriter {
    fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            buf: Vec::new(),
        }
    }

    fn flush_lines(&mut self, all: bool) {
        while let Some(pos) = self.buf.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = self.buf.drain(..=pos).collect();
            let text = String::from_utf8_lossy(&line).trim().to_owned();
            if !text.is_empty() {
                log::info!("[{}] {text}", self.name);
            }
        }
        if all && !self.buf.is_empty() {
            let text = String::from_utf8_lossy(&self.buf).trim().to_owned();
            self.buf.clear();
            if !text.is_empty() {
                log::info!("[{}] {text}", self.name);
            }
        }
    }
}

impl Write for LogWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.buf.extend_from_slice(buf);
        self.flush_lines(false);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.flush_lines(true);
        Ok(())
    }
}

impl Drop for LogWriter {
    fn drop(&mut self) {
        self.flush_lines(true);
    }
}

enum LspBackend {
    Process(Child),
    Embedded,
}

/// 单个正在运行的 LSP Sidecar 客户端（外部子进程或进程内嵌 `arkts-lsp`）。
pub struct LspClient {
    name: String,
    backend: Mutex<Option<LspBackend>>,
    stdin: Arc<Mutex<Option<Box<dyn Write + Send>>>>,
    next_id: AtomicI64,
    pending: Arc<Mutex<HashMap<i64, mpsc::Sender<Value>>>>,
    published_diagnostics: Arc<Mutex<HashMap<PathBuf, Vec<Diagnostic>>>>,
}

impl std::fmt::Debug for LspClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LspClient").field("name", &self.name).finish()
    }
}

fn server_request_result(method: &str, msg: &Value, settings: &Arc<Mutex<Value>>) -> Value {
    if method == "workspace/configuration" {
        let items = msg
            .pointer("/params/items")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let settings = settings.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let mut result = Vec::with_capacity(items.len());
        for item in &items {
            let section = item.get("section").and_then(Value::as_str).unwrap_or("");
            if section.is_empty() {
                result.push(settings.clone());
                continue;
            }
            let mut current = &settings;
            let mut found = true;
            for part in section.split('.') {
                if let Some(next) = current.get(part) {
                    current = next;
                } else {
                    found = false;
                    break;
                }
            }
            result.push(if found { current.clone() } else { json!({}) });
        }
        return json!(result);
    }
    Value::Null
}

impl LspClient {
    pub fn start(
        name: impl Into<String>,
        program: &Path,
        args: &[String],
        workspace_root: &Path,
    ) -> CoreResult<Self> {
        Self::start_with_options(name, program, args, workspace_root, None)
    }

    pub fn start_with_options(
        name: impl Into<String>,
        program: &Path,
        args: &[String],
        workspace_root: &Path,
        init_options: Option<Value>,
    ) -> CoreResult<Self> {
        let name = name.into();
        let mut child = Command::new(program)
            .args(args)
            .current_dir(workspace_root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|err| {
                CoreError::ProcessFailed(format!(
                    "failed to spawn LSP sidecar '{name}' ({}): {err}",
                    program.display()
                ))
            })?;

        let stdin = child.stdin.take().ok_or_else(|| {
            CoreError::ProcessFailed(format!("LSP sidecar '{name}' stdin unavailable"))
        })?;
        let stdout = child.stdout.take().ok_or_else(|| {
            CoreError::ProcessFailed(format!("LSP sidecar '{name}' stdout unavailable"))
        })?;
        if let Some(stderr) = child.stderr.take() {
            let log_name = name.clone();
            thread::spawn(move || {
                let mut log_writer = LogWriter::new(log_name);
                let mut reader = BufReader::new(stderr);
                let mut chunk = [0u8; 4096];
                loop {
                    match reader.read(&mut chunk) {
                        Ok(0) => break,
                        Ok(n) => {
                            let _ = log_writer.write_all(&chunk[..n]);
                        }
                        Err(_) => break,
                    }
                }
                let _ = log_writer.flush();
            });
        }
        Self::from_transport(
            name,
            Box::new(stdin),
            Box::new(stdout),
            LspBackend::Process(child),
            workspace_root,
            init_options,
        )
    }

    /// 以进程内管道运行 `harmony-contrib/oxk-zed` 的 `arkts-lsp`（tsrs + OXC）。
    pub fn start_embedded_arkts(workspace_root: &Path, init_options: Value) -> CoreResult<Self> {
        let (client_tx, server_rx) = mpsc::channel::<Vec<u8>>();
        let (server_tx, client_rx) = mpsc::channel::<Vec<u8>>();
        let cwd = workspace_root.to_path_buf();
        thread::Builder::new()
            .name("arkts-lsp-embedded".to_owned())
            .spawn(move || {
                let reader = ChannelReader::new(server_rx);
                let writer = ChannelWriter::new(server_tx);
                let errors = LogWriter::new("arkts-lsp");
                let fs: Arc<dyn arkts_lsp::FS> = Arc::new(arkts_lsp::osvfs::fs());
                if let Err(err) = arkts_lsp::run(reader, writer, errors, &cwd, fs) {
                    log::warn!("embedded arkts-lsp exited with error: {err}");
                }
            })
            .map_err(|err| {
                CoreError::ProcessFailed(format!(
                    "failed to spawn embedded arkts-lsp thread: {err}"
                ))
            })?;
        Self::from_transport(
            "arkts-lsp(embedded)".to_owned(),
            Box::new(ChannelWriter::new(client_tx)),
            Box::new(ChannelReader::new(client_rx)),
            LspBackend::Embedded,
            workspace_root,
            Some(init_options),
        )
    }

    fn from_transport(
        name: String,
        stdin: Box<dyn Write + Send>,
        stdout: Box<dyn Read + Send>,
        backend: LspBackend,
        workspace_root: &Path,
        init_options: Option<Value>,
    ) -> CoreResult<Self> {
        let stdin = Arc::new(Mutex::new(Some(stdin)));
        let pending = Arc::new(Mutex::new(HashMap::<i64, mpsc::Sender<Value>>::new()));
        let diagnostics = Arc::new(Mutex::new(HashMap::<PathBuf, Vec<Diagnostic>>::new()));
        let settings = Arc::new(Mutex::new(init_options.clone().unwrap_or(Value::Null)));

        let reply_stdin = Arc::clone(&stdin);
        let pending_map = Arc::clone(&pending);
        let diag_map = Arc::clone(&diagnostics);
        let settings_map = Arc::clone(&settings);
        let sidecar_name = name.clone();
        thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            loop {
                match read_lsp_frame(&mut reader) {
                    Ok(Some(msg)) => {
                        if let Some(method) = msg.get("method").and_then(Value::as_str) {
                            if let Some(id) = msg.get("id").cloned() {
                                let result = server_request_result(method, &msg, &settings_map);
                                let response = json!({
                                    "jsonrpc": "2.0",
                                    "id": id,
                                    "result": result
                                });
                                let mut guard = reply_stdin
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner());
                                if let Some(writer) = guard.as_mut() {
                                    let _ = write_lsp_frame(writer, &response);
                                }
                            } else if method == "textDocument/publishDiagnostics" {
                                if let Some(params) = msg.get("params") {
                                    if let Some((path, diags)) = parse_publish_diagnostics(params) {
                                        diag_map
                                            .lock()
                                            .unwrap_or_else(|e| e.into_inner())
                                            .insert(path, diags);
                                    }
                                }
                            }
                        } else if let Some(id) = msg.get("id").and_then(Value::as_i64) {
                            if let Some(tx) = pending_map
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .remove(&id)
                            {
                                let _ = tx.send(msg);
                            }
                        }
                    }
                    Ok(None) => break,
                    Err(err) => {
                        log::debug!("LSP sidecar '{sidecar_name}' reader stopped: {err}");
                        break;
                    }
                }
            }
            log::info!("LSP sidecar '{sidecar_name}' stdout loop exited");
        });

        let client = Self {
            name,
            backend: Mutex::new(Some(backend)),
            stdin,
            next_id: AtomicI64::new(1),
            pending,
            published_diagnostics: diagnostics,
        };

        let mut init_params = json!({
            "processId": std::process::id(),
            "rootUri": path_to_uri(workspace_root),
            "workspaceFolders": [{
                "uri": path_to_uri(workspace_root),
                "name": workspace_root
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("workspace")
            }],
            "capabilities": {
                "general": { "positionEncodings": ["utf-16"] },
                "textDocument": {
                    "completion": { "completionItem": { "snippetSupport": true } },
                    "hover": { "contentFormat": ["plaintext", "markdown"] },
                    "definition": { "linkSupport": false },
                    "references": {},
                    "rename": {},
                    "codeAction": {
                        "codeActionLiteralSupport": {
                            "codeActionKind": { "valueSet": ["quickfix", "refactor", "source"] }
                        }
                    },
                    "signatureHelp": {
                        "signatureInformation": {
                            "parameterInformation": { "labelOffsetSupport": true }
                        }
                    },
                    "inlayHint": {},
                    "foldingRange": {},
                    "diagnostic": {
                        "dynamicRegistration": false,
                        "relatedDocumentSupport": false
                    },
                    "publishDiagnostics": {}
                },
                "workspace": {
                    "symbol": {},
                    "workspaceFolders": true,
                    "configuration": true
                }
            }
        });
        if let Some(options) = init_options {
            init_params["initializationOptions"] = options;
        }
        let _ = client.request("initialize", init_params, Duration::from_secs(60))?;
        client.notify("initialized", json!({}))?;
        log::info!("Initialized LSP sidecar '{}'", client.name);
        Ok(client)
    }

    pub fn notify(&self, method: &str, params: Value) -> CoreResult<()> {
        let payload = json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params
        });
        let mut guard = self.stdin.lock().unwrap_or_else(|e| e.into_inner());
        let Some(stdin) = guard.as_mut() else {
            return Err(CoreError::ProcessFailed(format!(
                "LSP sidecar '{}' stdin closed",
                self.name
            )));
        };
        write_lsp_frame(stdin, &payload)
    }

    pub fn request(&self, method: &str, params: Value, timeout: Duration) -> CoreResult<Value> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::channel();
        self.pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id, tx);

        let payload = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params
        });
        {
            let mut guard = self.stdin.lock().unwrap_or_else(|e| e.into_inner());
            let Some(stdin) = guard.as_mut() else {
                self.pending
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&id);
                return Err(CoreError::ProcessFailed(format!(
                    "LSP sidecar '{}' stdin closed",
                    self.name
                )));
            };
            write_lsp_frame(stdin, &payload)?;
        }

        match rx.recv_timeout(timeout) {
            Ok(resp) => {
                if let Some(err) = resp.get("error") {
                    Err(CoreError::ProcessFailed(format!(
                        "LSP '{method}' error: {err}"
                    )))
                } else {
                    Ok(resp.get("result").cloned().unwrap_or(Value::Null))
                }
            }
            Err(_) => {
                self.pending
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&id);
                Err(CoreError::ProcessFailed(format!(
                    "LSP '{method}' timed out after {}ms",
                    timeout.as_millis()
                )))
            }
        }
    }

    pub fn did_open(&self, path: &Path, language: LanguageId, content: &str) -> CoreResult<()> {
        let lang_id = match language {
            LanguageId::ArkTs => "ets",
            LanguageId::TypeScript => "typescript",
            LanguageId::Json5 => "json5",
            LanguageId::Cpp => "cpp",
            LanguageId::Cangjie => "cangjie",
            LanguageId::Rust => "rust",
        };
        self.notify(
            "textDocument/didOpen",
            json!({
                "textDocument": {
                    "uri": path_to_uri(path),
                    "languageId": lang_id,
                    "version": 1,
                    "text": content
                }
            }),
        )
    }

    pub fn did_change(&self, path: &Path, version: i64, content: &str) -> CoreResult<()> {
        self.notify(
            "textDocument/didChange",
            json!({
                "textDocument": {
                    "uri": path_to_uri(path),
                    "version": version
                },
                "contentChanges": [{ "text": content }]
            }),
        )
    }

    pub fn did_close(&self, path: &Path) -> CoreResult<()> {
        self.notify(
            "textDocument/didClose",
            json!({
                "textDocument": { "uri": path_to_uri(path) }
            }),
        )
    }

    pub fn supports_pull_diagnostics(&self) -> bool {
        self.name.contains("arkts-lsp")
    }

    pub fn diagnostics_for(&self, path: &Path) -> Vec<Diagnostic> {
        let canon = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        self.published_diagnostics
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&canon)
            .cloned()
            .unwrap_or_default()
    }

    pub fn pull_diagnostics(&self, path: &Path) -> CoreResult<Vec<Diagnostic>> {
        let res = self.request(
            "textDocument/diagnostic",
            json!({
                "textDocument": { "uri": path_to_uri(path) }
            }),
            Duration::from_millis(1000),
        )?;
        Ok(parse_pull_diagnostics_response(path, &res))
    }

    pub fn complete(&self, path: &Path, pos: TextPosition) -> CoreResult<Vec<CompletionItem>> {
        let res = self.request(
            "textDocument/completion",
            json!({
                "textDocument": { "uri": path_to_uri(path) },
                "position": { "line": pos.line, "character": pos.column }
            }),
            Duration::from_millis(800),
        )?;
        Ok(parse_completion_response(&res))
    }

    pub fn hover(&self, path: &Path, pos: TextPosition) -> CoreResult<Option<HoverInfo>> {
        let res = self.request(
            "textDocument/hover",
            json!({
                "textDocument": { "uri": path_to_uri(path) },
                "position": { "line": pos.line, "character": pos.column }
            }),
            Duration::from_millis(800),
        )?;
        Ok(parse_hover_response(&res))
    }

    pub fn goto_definition(
        &self,
        path: &Path,
        pos: TextPosition,
    ) -> CoreResult<Option<LocationLink>> {
        let res = self.request(
            "textDocument/definition",
            json!({
                "textDocument": { "uri": path_to_uri(path) },
                "position": { "line": pos.line, "character": pos.column }
            }),
            Duration::from_millis(1200),
        )?;
        Ok(parse_definition_response(&res))
    }

    pub fn references(
        &self,
        path: &Path,
        pos: TextPosition,
        include_declaration: bool,
    ) -> CoreResult<Vec<LocationLink>> {
        let res = self.request(
            "textDocument/references",
            json!({
                "textDocument": { "uri": path_to_uri(path) },
                "position": { "line": pos.line, "character": pos.column },
                "context": { "includeDeclaration": include_declaration }
            }),
            Duration::from_millis(1200),
        )?;
        Ok(parse_locations_response(&res))
    }

    pub fn rename(
        &self,
        path: &Path,
        pos: TextPosition,
        new_name: &str,
    ) -> CoreResult<Option<WorkspaceEdit>> {
        let res = self.request(
            "textDocument/rename",
            json!({
                "textDocument": { "uri": path_to_uri(path) },
                "position": { "line": pos.line, "character": pos.column },
                "newName": new_name
            }),
            Duration::from_millis(1200),
        )?;
        Ok(parse_workspace_edit(&res))
    }

    pub fn code_actions(&self, path: &Path, range: TextRange) -> CoreResult<Vec<CodeAction>> {
        let res = self.request(
            "textDocument/codeAction",
            json!({
                "textDocument": { "uri": path_to_uri(path) },
                "range": range_to_json(range),
                "context": { "diagnostics": [] }
            }),
            Duration::from_millis(1200),
        )?;
        Ok(parse_code_actions_response(&res))
    }

    pub fn signature_help(
        &self,
        path: &Path,
        pos: TextPosition,
    ) -> CoreResult<Option<SignatureHelp>> {
        let res = self.request(
            "textDocument/signatureHelp",
            json!({
                "textDocument": { "uri": path_to_uri(path) },
                "position": { "line": pos.line, "character": pos.column }
            }),
            Duration::from_millis(1000),
        )?;
        Ok(parse_signature_help_response(&res))
    }

    pub fn inlay_hints(&self, path: &Path, range: TextRange) -> CoreResult<Vec<InlayHint>> {
        let res = self.request(
            "textDocument/inlayHint",
            json!({
                "textDocument": { "uri": path_to_uri(path) },
                "range": range_to_json(range)
            }),
            Duration::from_millis(1000),
        )?;
        Ok(parse_inlay_hints_response(&res))
    }

    pub fn folding_ranges(&self, path: &Path) -> CoreResult<Vec<FoldingRange>> {
        let res = self.request(
            "textDocument/foldingRange",
            json!({
                "textDocument": { "uri": path_to_uri(path) }
            }),
            Duration::from_millis(1000),
        )?;
        Ok(parse_folding_ranges_response(&res))
    }

    pub fn workspace_symbols(&self, query: &str) -> CoreResult<Vec<WorkspaceSymbol>> {
        let res = self.request(
            "workspace/symbol",
            json!({ "query": query }),
            Duration::from_millis(1200),
        )?;
        Ok(parse_workspace_symbols_response(&res))
    }

    pub fn shutdown(&self) {
        let _ = self.request("shutdown", Value::Null, Duration::from_millis(800));
        let _ = self.notify("exit", Value::Null);
        let _ = self.stdin.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(backend) = self.backend.lock().unwrap_or_else(|e| e.into_inner()).take() {
            match backend {
                LspBackend::Process(mut child) => {
                    let _ = child.kill();
                    let _ = child.wait();
                }
                LspBackend::Embedded => {}
            }
        }
    }
}

impl Drop for LspClient {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn parse_diagnostic_item(path: &Path, d: &Value) -> Option<Diagnostic> {
    let line = d
        .get("range")
        .and_then(|r| r.get("start"))
        .and_then(|s| s.get("line"))
        .and_then(Value::as_u64)
        .unwrap_or(0) as u32
        + 1;
    let column = d
        .get("range")
        .and_then(|r| r.get("start"))
        .and_then(|s| s.get("character"))
        .and_then(Value::as_u64)
        .unwrap_or(0) as u32
        + 1;
    let severity = match d.get("severity").and_then(Value::as_u64).unwrap_or(1) {
        1 => DiagnosticSeverity::Error,
        2 => DiagnosticSeverity::Warning,
        3 => DiagnosticSeverity::Information,
        _ => DiagnosticSeverity::Hint,
    };
    let message = d
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let code = d.get("code").map(|c| match c {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    });
    Some(Diagnostic {
        file: path.to_path_buf(),
        line,
        column,
        severity,
        code,
        message,
        range: d.get("range").and_then(parse_range_value),
    })
}

fn parse_pull_diagnostics_response(path: &Path, res: &Value) -> Vec<Diagnostic> {
    let Some(items) = res.get("items").and_then(Value::as_array) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|d| parse_diagnostic_item(path, d))
        .collect()
}

fn parse_publish_diagnostics(params: &Value) -> Option<(PathBuf, Vec<Diagnostic>)> {
    let uri = params.get("uri")?.as_str()?;
    let path = uri_to_path(uri);
    let arr = params.get("diagnostics")?.as_array()?;
    let out = arr
        .iter()
        .filter_map(|d| parse_diagnostic_item(&path, d))
        .collect();
    Some((path, out))
}

fn parse_completion_response(res: &Value) -> Vec<CompletionItem> {
    let items_arr = res
        .get("items")
        .and_then(Value::as_array)
        .or_else(|| res.as_array());
    let Some(arr) = items_arr else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|item| {
            let label = item.get("label")?.as_str()?.to_owned();
            let kind = match item.get("kind").and_then(Value::as_u64).unwrap_or(1) {
                2 => CompletionKind::Method,
                3 => CompletionKind::Function,
                5 | 10 => CompletionKind::Property,
                6 => CompletionKind::Variable,
                7 => CompletionKind::Class,
                8 | 9 => CompletionKind::Interface,
                14 => CompletionKind::Keyword,
                15 => CompletionKind::Snippet,
                22 => CompletionKind::Struct,
                _ => CompletionKind::Text,
            };
            let detail = item
                .get("detail")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned)
                .or_else(|| {
                    item.pointer("/labelDetails/description")
                        .and_then(Value::as_str)
                        .map(ToOwned::to_owned)
                });
            let mut range = None;
            let mut text_edit_new_text = None;
            if let Some(edit) = item.get("textEdit") {
                let range_val = edit
                    .get("range")
                    .or_else(|| edit.get("replace"))
                    .or_else(|| edit.get("insert"));
                if let Some(val) = range_val {
                    range = parse_range_value(val);
                }
                text_edit_new_text = edit
                    .get("newText")
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned);
            }
            let insert_text = text_edit_new_text
                .or_else(|| {
                    item.get("textEditText")
                        .and_then(Value::as_str)
                        .map(ToOwned::to_owned)
                })
                .or_else(|| {
                    item.get("insertText")
                        .and_then(Value::as_str)
                        .map(ToOwned::to_owned)
                });
            let filter_text = item
                .get("filterText")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned);
            let sort_text = item
                .get("sortText")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned);
            let documentation = item.get("documentation").and_then(|d| match d {
                Value::String(s) => Some(s.clone()),
                Value::Object(obj) => obj
                    .get("value")
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned),
                _ => None,
            });
            Some(CompletionItem {
                label,
                kind,
                detail,
                documentation,
                insert_text,
                range,
                filter_text,
                sort_text,
            })
        })
        .collect()
}

fn parse_hover_response(res: &Value) -> Option<HoverInfo> {
    let contents = res.get("contents")?;
    let text = match contents {
        Value::String(s) => s.clone(),
        Value::Object(obj) => obj.get("value").and_then(Value::as_str)?.to_owned(),
        Value::Array(arr) => arr
            .iter()
            .filter_map(|v| match v {
                Value::String(s) => Some(s.to_owned()),
                Value::Object(o) => o.get("value").and_then(Value::as_str).map(ToOwned::to_owned),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n"),
        _ => return None,
    };
    (!text.trim().is_empty()).then_some(HoverInfo {
        contents: text,
        range: None,
    })
}

fn parse_definition_response(res: &Value) -> Option<LocationLink> {
    let obj = if let Some(arr) = res.as_array() {
        arr.first()?
    } else {
        res
    };
    parse_location_value(obj)
}

fn range_to_json(range: TextRange) -> Value {
    json!({
        "start": { "line": range.start.line, "character": range.start.column },
        "end": { "line": range.end.line, "character": range.end.column }
    })
}

fn parse_range_value(v: &Value) -> Option<TextRange> {
    let start = v.get("start")?;
    let end = v.get("end")?;
    Some(TextRange {
        start: TextPosition {
            line: start.get("line")?.as_u64()? as u32,
            column: start.get("character")?.as_u64()? as u32,
        },
        end: TextPosition {
            line: end.get("line")?.as_u64()? as u32,
            column: end.get("character")?.as_u64()? as u32,
        },
    })
}

fn parse_location_value(obj: &Value) -> Option<LocationLink> {
    let uri = obj
        .get("uri")
        .or_else(|| obj.get("targetUri"))
        .and_then(Value::as_str)?;
    let range_val = obj
        .get("range")
        .or_else(|| obj.get("targetSelectionRange"))
        .or_else(|| obj.get("targetRange"))?;
    let range = parse_range_value(range_val)?;
    Some(LocationLink {
        file: uri_to_path(uri),
        range,
    })
}

fn parse_locations_response(res: &Value) -> Vec<LocationLink> {
    match res {
        Value::Array(arr) => arr.iter().filter_map(parse_location_value).collect(),
        Value::Object(_) => parse_location_value(res).into_iter().collect(),
        _ => Vec::new(),
    }
}

fn parse_text_edit_value(v: &Value) -> Option<TextEdit> {
    let range = parse_range_value(v.get("range")?)?;
    let new_text = v.get("newText")?.as_str()?.to_owned();
    Some(TextEdit { range, new_text })
}

fn parse_workspace_edit(res: &Value) -> Option<WorkspaceEdit> {
    if res.is_null() {
        return None;
    }
    let mut file_edits: Vec<FileEdit> = Vec::new();
    if let Some(changes) = res.get("changes").and_then(Value::as_object) {
        for (uri, edits_val) in changes {
            let edits: Vec<TextEdit> = edits_val
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(parse_text_edit_value)
                .collect();
            if !edits.is_empty() {
                file_edits.push(FileEdit {
                    file: uri_to_path(uri),
                    edits,
                });
            }
        }
    }
    if let Some(docs) = res.get("documentChanges").and_then(Value::as_array) {
        for doc in docs {
            let Some(uri) = doc
                .get("textDocument")
                .and_then(|td| td.get("uri"))
                .and_then(Value::as_str)
            else {
                continue;
            };
            let edits: Vec<TextEdit> = doc
                .get("edits")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(parse_text_edit_value)
                .collect();
            if edits.is_empty() {
                continue;
            }
            let file = uri_to_path(uri);
            if let Some(existing) = file_edits.iter_mut().find(|f| f.file == file) {
                existing.edits.extend(edits);
            } else {
                file_edits.push(FileEdit { file, edits });
            }
        }
    }
    if file_edits.is_empty() && res.get("changes").is_none() && res.get("documentChanges").is_none()
    {
        return None;
    }
    Some(WorkspaceEdit { file_edits })
}

fn parse_code_actions_response(res: &Value) -> Vec<CodeAction> {
    let Some(arr) = res.as_array() else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|item| {
            let title = item.get("title")?.as_str()?.to_owned();
            let kind = item
                .get("kind")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned);
            let edit = item.get("edit").and_then(parse_workspace_edit);
            let is_preferred = item
                .get("isPreferred")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            Some(CodeAction {
                title,
                kind,
                edit,
                is_preferred,
            })
        })
        .collect()
}

fn markup_text(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Object(obj) => obj
            .get("value")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned),
        _ => None,
    }
}

fn parse_signature_help_response(res: &Value) -> Option<SignatureHelp> {
    if res.is_null() {
        return None;
    }
    let signatures_val = res.get("signatures")?.as_array()?;
    let signatures: Vec<SignatureInfo> = signatures_val
        .iter()
        .filter_map(|sig| {
            let label = sig.get("label")?.as_str()?.to_owned();
            let documentation = sig.get("documentation").and_then(markup_text);
            let label_chars: Vec<char> = label.chars().collect();
            let parameters = sig
                .get("parameters")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|p| {
                            let raw = p.get("label")?;
                            let param_label = match raw {
                                Value::String(s) => s.clone(),
                                Value::Array(pair) => {
                                    let start = pair.first()?.as_u64()? as usize;
                                    let end = pair.get(1)?.as_u64()? as usize;
                                    label_chars
                                        .get(start..end)
                                        .map(|s| s.iter().collect::<String>())
                                        .unwrap_or_default()
                                }
                                _ => return None,
                            };
                            Some(ParameterInfo {
                                label: param_label,
                                documentation: p.get("documentation").and_then(markup_text),
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            Some(SignatureInfo {
                label,
                documentation,
                parameters,
            })
        })
        .collect();
    if signatures.is_empty() {
        return None;
    }
    let active_signature = res
        .get("activeSignature")
        .and_then(Value::as_u64)
        .unwrap_or(0) as u32;
    let active_parameter = res
        .get("activeParameter")
        .and_then(Value::as_u64)
        .unwrap_or(0) as u32;
    Some(SignatureHelp {
        signatures,
        active_signature,
        active_parameter,
    })
}

fn parse_inlay_hints_response(res: &Value) -> Vec<InlayHint> {
    let Some(arr) = res.as_array() else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|h| {
            let pos = h.get("position")?;
            let line = pos.get("line")?.as_u64()? as u32;
            let column = pos.get("character")?.as_u64()? as u32;
            let label = match h.get("label")? {
                Value::String(s) => s.clone(),
                Value::Array(parts) => parts
                    .iter()
                    .filter_map(|p| p.get("value").and_then(Value::as_str))
                    .collect::<Vec<_>>()
                    .join(""),
                _ => return None,
            };
            let kind = match h.get("kind").and_then(Value::as_u64) {
                Some(1) => Some("type".to_owned()),
                Some(2) => Some("parameter".to_owned()),
                _ => None,
            };
            Some(InlayHint {
                position: TextPosition { line, column },
                label,
                kind,
            })
        })
        .collect()
}

fn parse_folding_ranges_response(res: &Value) -> Vec<FoldingRange> {
    let Some(arr) = res.as_array() else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|r| {
            let start_line = r.get("startLine")?.as_u64()? as u32;
            let end_line = r.get("endLine")?.as_u64()? as u32;
            let kind = r
                .get("kind")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned);
            Some(FoldingRange {
                start_line,
                end_line,
                kind,
            })
        })
        .collect()
}

fn completion_kind_from_symbol_kind(kind: u64) -> CompletionKind {
    match kind {
        5 | 10 | 23 => CompletionKind::Class,
        6 => CompletionKind::Method,
        9 => CompletionKind::Method,
        11 => CompletionKind::Interface,
        12 => CompletionKind::Function,
        13 | 14 => CompletionKind::Variable,
        22 => CompletionKind::Struct,
        _ => CompletionKind::Text,
    }
}

fn parse_workspace_symbols_response(res: &Value) -> Vec<WorkspaceSymbol> {
    let Some(arr) = res.as_array() else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|s| {
            let name = s.get("name")?.as_str()?.to_owned();
            let kind =
                completion_kind_from_symbol_kind(s.get("kind").and_then(Value::as_u64).unwrap_or(0));
            let container = s
                .get("containerName")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned);
            let loc = s.get("location")?;
            let link = parse_location_value(loc)?;
            Some(WorkspaceSymbol {
                name,
                kind,
                container,
                file: link.file,
                range: link.range,
            })
        })
        .collect()
}

pub fn find_arkts_sidecar_binary(
    workspace_root: &Path,
    toolchain: &ToolchainSettings,
) -> Option<(PathBuf, Vec<String>)> {
    let node_bin = resolve_tool(
        toolchain.node_path.as_deref(),
        &["node", "node.exe"],
        &[],
    )?;

    let mut script_candidates = Vec::new();
    if let Ok(explicit) = env::var("OPEN_DEVECO_ARKTS_LS") {
        if !explicit.trim().is_empty() {
            script_candidates.push(PathBuf::from(explicit));
        }
    }
    script_candidates.push(
        workspace_root.join("node_modules/@arkts/language-server/bin/arkts-language-server.js"),
    );
    if let Some(sdk) = toolchain.sdk_path.as_deref().filter(|s| !s.trim().is_empty()) {
        script_candidates.push(
            Path::new(sdk).join("ets/build-tools/ets-loader/node_modules/@arkts/language-server/bin/arkts-language-server.js"),
        );
    }

    for script in script_candidates {
        if script.is_file() {
            return Some((
                node_bin,
                vec![script.display().to_string(), "--stdio".to_owned()],
            ));
        }
    }
    None
}

pub fn find_clangd_binary(toolchain: &ToolchainSettings) -> Option<(PathBuf, Vec<String>)> {
    let mut extra_dirs = Vec::new();
    if let Some(sdk) = toolchain.sdk_path.as_deref().filter(|s| !s.trim().is_empty()) {
        let sdk_path = Path::new(sdk);
        extra_dirs.push(sdk_path.join("native/llvm/bin"));
        extra_dirs.push(sdk_path.join("default/openharmony/native/llvm/bin"));
    }
    let clangd = resolve_tool(None, &["clangd", "clangd.exe"], &extra_dirs)?;
    Some((clangd, vec!["--background-index=false".to_owned()]))
}

fn resolve_tool(
    explicit: Option<&str>,
    names: &[&str],
    extra_dirs: &[PathBuf],
) -> Option<PathBuf> {
    if let Some(p) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
        let pb = PathBuf::from(p);
        if pb.is_file() {
            return Some(pb);
        }
    }
    for dir in extra_dirs {
        for name in names {
            let c = dir.join(name);
            if c.is_file() {
                return Some(c);
            }
        }
    }
    let path_var = env::var_os("PATH")?;
    for dir in env::split_paths(&path_var) {
        for name in names {
            let c = dir.join(name);
            if c.is_file() {
                return Some(c);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_lsp_317_references_rename_and_code_actions() {
        let locations = parse_locations_response(&json!([
            {
                "uri": "file:///workspace/Helper.ets",
                "range": {
                    "start": { "line": 1, "character": 2 },
                    "end": { "line": 1, "character": 7 }
                }
            }
        ]));
        assert_eq!(locations.len(), 1);
        assert!(locations[0].file.ends_with("Helper.ets"));
        assert_eq!(locations[0].range.start.line, 1);

        let completions = parse_completion_response(&json!([
            {
                "label": "@ohos.file.fs",
                "kind": 9,
                "insertText": "@ohos.file.fs",
                "filterText": "@ohos.file.fs",
                "sortText": "11",
                "textEdit": {
                    "range": {
                        "start": { "line": 0, "character": 20 },
                        "end": { "line": 0, "character": 31 }
                    },
                    "newText": "@ohos.file.fs"
                }
            }
        ]));
        assert_eq!(completions.len(), 1);
        assert_eq!(completions[0].sort_text.as_deref(), Some("11"));
        assert_eq!(completions[0].insert_text.as_deref(), Some("@ohos.file.fs"));
        let completion_range = completions[0].range.expect("textEdit range");
        assert_eq!(completion_range.start.column, 20);
        assert_eq!(completion_range.end.column, 31);

        let edit = parse_workspace_edit(&json!({
            "changes": {
                "file:///workspace/Index.ets": [
                    {
                        "range": {
                            "start": { "line": 0, "character": 9 },
                            "end": { "line": 0, "character": 14 }
                        },
                        "newText": "hello"
                    }
                ]
            }
        }))
        .expect("workspace edit");
        assert_eq!(edit.file_edits.len(), 1);
        assert_eq!(edit.file_edits[0].edits[0].new_text, "hello");

        let actions = parse_code_actions_response(&json!([
            {
                "title": "Replace 'var' with 'let'",
                "kind": "quickfix",
                "isPreferred": true,
                "edit": {
                    "documentChanges": [{
                        "textDocument": { "uri": "file:///workspace/Index.ets", "version": 1 },
                        "edits": [{
                            "range": {
                                "start": { "line": 2, "character": 2 },
                                "end": { "line": 2, "character": 5 }
                            },
                            "newText": "let"
                        }]
                    }]
                }
            }
        ]));
        assert_eq!(actions.len(), 1);
        assert!(actions[0].is_preferred);
        assert!(actions[0].edit.as_ref().is_some_and(|e| !e.is_empty()));
    }

    #[test]
    fn parses_lsp_317_signature_hints_folding_and_symbols() {
        let help = parse_signature_help_response(&json!({
            "signatures": [{
                "label": "add(a: number, b: number)",
                "documentation": { "kind": "markdown", "value": "Adds two numbers" },
                "parameters": [
                    { "label": "a: number" },
                    { "label": "b: number" }
                ]
            }],
            "activeSignature": 0,
            "activeParameter": 1
        }))
        .expect("signature help");
        assert_eq!(help.active_parameter, 1);
        assert_eq!(help.signatures[0].parameters.len(), 2);

        let hints = parse_inlay_hints_response(&json!([
            {
                "position": { "line": 0, "character": 5 },
                "label": [ { "value": ": " }, { "value": "number" } ],
                "kind": 1
            }
        ]));
        assert_eq!(hints.len(), 1);
        assert_eq!(hints[0].label, ": number");
        assert_eq!(hints[0].kind.as_deref(), Some("type"));

        let folds = parse_folding_ranges_response(&json!([
            { "startLine": 2, "endLine": 8, "kind": "region" }
        ]));
        assert_eq!(folds.len(), 1);
        assert_eq!(folds[0].end_line, 8);

        let symbols = parse_workspace_symbols_response(&json!([
            {
                "name": "Helper",
                "kind": 22,
                "containerName": "Helper.ets",
                "location": {
                    "uri": "file:///workspace/Helper.ets",
                    "range": {
                        "start": { "line": 0, "character": 0 },
                        "end": { "line": 0, "character": 6 }
                    }
                }
            }
        ]));
        assert_eq!(symbols.len(), 1);
        assert_eq!(symbols[0].kind, CompletionKind::Struct);
        assert!(symbols[0].file.ends_with("Helper.ets"));
    }
}
