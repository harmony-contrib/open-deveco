//! 第二层标准 LSP JSON-RPC 2.0 Stdio 客户端与 Sidecar 管理。

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::thread;
use std::time::Duration;

use open_deveco_core::{
    CodeAction, CompletionItem, CompletionKind, CoreError, CoreResult, Diagnostic,
    DiagnosticSeverity, FileEdit, FoldingRange, HoverInfo, InlayHint, LanguageId, LocationLink,
    ParameterInfo, SignatureHelp, SignatureInfo, TextEdit, TextPosition, TextRange, WorkspaceEdit,
    WorkspaceSymbol,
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
        if let Some((k, v)) = trimmed.split_once(':')
            && k.trim().eq_ignore_ascii_case("Content-Length")
        {
            content_length = v.trim().parse::<usize>().ok();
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

mod discovery;
mod protocol;
mod sync;
mod vision;
mod writer;

type Pending = Arc<Mutex<HashMap<i64, mpsc::Sender<Value>>>>;

struct Diagnostics {
    version: i64,
    published: Option<Vec<Diagnostic>>,
}

pub use discovery::{find_arkts_sidecar_binary, find_clangd_binary};
pub(crate) use discovery::{start_arkts, start_native};
pub use protocol::{path_to_uri, uri_to_path};

/// 单个正在运行的 LSP Sidecar 子进程客户端。
pub struct LspClient {
    name: String,
    child: Mutex<Option<Child>>,
    writer: writer::Writer,
    next_id: AtomicI64,
    incremental: bool,
    pull_diagnostics: bool,
    vision: vision::Features,
    supports_formatting: bool,
    supports_document_symbols: bool,
    pub(crate) supports_workspace_symbols: bool,
    pending: Pending,
    published_diagnostics: Arc<Mutex<HashMap<PathBuf, Diagnostics>>>,
    diagnostic_publication: Arc<Condvar>,
}

impl std::fmt::Debug for LspClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LspClient")
            .field("name", &self.name)
            .finish()
    }
}

impl LspClient {
    pub fn start(
        name: impl Into<String>,
        program: &Path,
        args: &[String],
        workspace_root: &Path,
    ) -> CoreResult<Self> {
        Self::start_with_options(
            name.into(),
            program,
            args,
            workspace_root,
            Value::Null,
            None,
        )
    }

    pub(crate) fn start_with_options(
        name: String,
        program: &Path,
        args: &[String],
        workspace_root: &Path,
        options: Value,
        startup_cancelled: Option<&AtomicBool>,
    ) -> CoreResult<Self> {
        Self::start_command(
            name,
            Command::new(program).args(args),
            workspace_root,
            options,
            startup_cancelled,
        )
    }

    fn start_command(
        name: String,
        command: &mut Command,
        workspace_root: &Path,
        options: Value,
        startup_cancelled: Option<&AtomicBool>,
    ) -> CoreResult<Self> {
        let mut child = command
            .current_dir(workspace_root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|err| {
                CoreError::ProcessFailed(format!(
                    "failed to spawn LSP sidecar '{name}' ({}): {err}",
                    command.get_program().to_string_lossy()
                ))
            })?;

        let stdin = child.stdin.take().expect("LSP stdin configured as piped");
        let folders = json!([{
            "uri":path_to_uri(workspace_root),
            "name":workspace_root.file_name().unwrap_or_default().to_string_lossy()
        }]);
        let stdout = child.stdout.take();
        let pending = Arc::new(Mutex::new(HashMap::<i64, mpsc::Sender<Value>>::new()));
        let writer = writer::Writer::new(stdin, pending.clone());
        let diagnostics = Arc::new(Mutex::new(HashMap::<PathBuf, Diagnostics>::new()));

        let diagnostic_publication = Arc::new(Condvar::new());
        if let Some(out) = stdout {
            let publication = diagnostic_publication.clone();
            let pending_map = Arc::clone(&pending);
            let diag_map = Arc::clone(&diagnostics);
            let sidecar_name = name.clone();
            let output = writer.clone();
            let options = options.clone();
            let folders = folders.clone();
            thread::spawn(move || {
                let mut reader = BufReader::new(out);
                while let Ok(Some(msg)) = read_lsp_frame(&mut reader) {
                    if msg.get("id").is_some() && msg.get("method").is_some() {
                        let reply = protocol::server_reply(&msg, &options, &folders);
                        if let Err(error) = output.send(reply) {
                            log::warn!("LSP server reply failed: {error}");
                            break;
                        }
                    } else if let Some(id) = msg.get("id").and_then(Value::as_i64) {
                        if let Some(tx) = pending_map
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .remove(&id)
                        {
                            let _ = tx.send(msg);
                        }
                    } else if msg.get("method").and_then(Value::as_str)
                        == Some("textDocument/publishDiagnostics")
                    {
                        let params = &msg["params"];
                        if let Some((path, diags)) = parse_publish_diagnostics(params)
                            && let Some(snapshot) = diag_map
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .get_mut(&path)
                            && params["version"]
                                .as_i64()
                                .is_none_or(|v| v == snapshot.version)
                        {
                            snapshot.published = Some(diags);
                            publication.notify_all();
                        }
                    }
                }
                output.close();
                pending_map
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clear();
                log::info!("LSP sidecar '{sidecar_name}' stdout loop exited");
            });
        }

        let mut client = Self {
            name,
            child: Mutex::new(Some(child)),
            writer,
            next_id: AtomicI64::new(1),
            incremental: false,
            pull_diagnostics: false,
            vision: vision::Features::default(),
            supports_formatting: false,
            supports_document_symbols: false,
            supports_workspace_symbols: false,
            pending,
            published_diagnostics: diagnostics,
            diagnostic_publication,
        };

        // Only ArkTS has host-managed configuration sections. oxk initializes
        // from settings in initializationOptions and would otherwise process
        // the first didOpen before its workspace/configuration round-trip.
        let configuration = options.get("ets").is_some();
        let init_params = json!({
            "processId": std::process::id(),
            "rootUri": path_to_uri(workspace_root),
            "workspaceFolders": folders,
            "initializationOptions": options,
            "capabilities": {
                "general": { "positionEncodings": ["utf-16"] },
                "textDocument": {
                    "diagnostic": {},
                    "publishDiagnostics": { "versionSupport": true },
                    "completion": { "completionItem": { "snippetSupport": true } },
                    "hover": { "contentFormat": ["plaintext", "markdown"] },
                    "definition": { "linkSupport": false },
                    "implementation": { "linkSupport": true },
                    "typeDefinition": { "linkSupport": false },
                    "callHierarchy": { "dynamicRegistration": false },
                    "typeHierarchy": { "dynamicRegistration": false },
                    "references": {},
                    "documentHighlight": {},
                    "codeLens": {},
                    "linkedEditingRange": {},
                    "rename": {},
                    "codeAction": {
                        "resolveSupport": { "properties": ["edit"] },
                        "dataSupport": true,
                        "codeActionLiteralSupport": {
                            "codeActionKind": { "valueSet": ["quickfix", "refactor", "source", "source.organizeImports"] }
                        }
                    },
                    "signatureHelp": {
                        "signatureInformation": {
                            "parameterInformation": { "labelOffsetSupport": true }
                        }
                    },
                    "inlayHint": {},
                    "documentSymbol": { "hierarchicalDocumentSymbolSupport": true },
                    "foldingRange": {}
                },
                "workspace": { "configuration": configuration, "workspaceFolders": true, "symbol": {} }
            }
        });
        // The native ArkTS server loads SDK declarations and system resources
        // before replying. Bound cold startup separately from query latency.
        let timeout = Duration::from_secs(if startup_cancelled.is_some() { 90 } else { 5 });
        let init = client.request_inner("initialize", init_params, timeout, startup_cancelled)?;
        let capabilities = &init["capabilities"];
        if capabilities["positionEncoding"]
            .as_str()
            .is_some_and(|encoding| encoding != "utf-16")
        {
            return Err(CoreError::ProcessFailed(
                "LSP server requires a non-UTF-16 encoding".into(),
            ));
        }
        let sync = &capabilities["textDocumentSync"];
        client.incremental = sync.as_u64().or_else(|| sync["change"].as_u64()) == Some(2);
        client.pull_diagnostics = capabilities["diagnosticProvider"].is_object()
            || capabilities["diagnosticProvider"] == true;
        let formatting = &init["capabilities"]["documentFormattingProvider"];
        client.supports_formatting = formatting == true || formatting.is_object();
        let symbols = &init["capabilities"]["documentSymbolProvider"];
        client.supports_document_symbols = symbols == true || symbols.is_object();
        let symbols = &capabilities["workspaceSymbolProvider"];
        client.vision = vision::Features::new(capabilities);
        client.supports_workspace_symbols = symbols == true || symbols.is_object();
        client.notify("initialized", json!({}))?;
        log::info!("Initialized LSP sidecar '{}'", client.name);
        Ok(client)
    }

    pub fn notify(&self, method: &str, params: Value) -> CoreResult<()> {
        let mut payload = json!({"jsonrpc":"2.0", "method":method});
        if !params.is_null() {
            payload["params"] = params;
        }
        self.writer.send(payload)
    }

    pub(super) fn document_symbols(&self, path: &Path) -> CoreResult<Value> {
        if !self.supports_document_symbols {
            return Ok(Value::Null);
        }
        self.request(
            "textDocument/documentSymbol",
            json!({ "textDocument": { "uri": path_to_uri(path) } }),
            Duration::from_millis(1200),
        )
    }

    pub fn request(&self, method: &str, params: Value, timeout: Duration) -> CoreResult<Value> {
        self.request_inner(method, params, timeout, None)
    }

    fn request_inner(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
        cancelled: Option<&AtomicBool>,
    ) -> CoreResult<Value> {
        // rust-analyzer invalidates in-flight reads while loading Cargo metadata.
        // Repeat only ContentModified reads against the same open revision,
        // within the original deadline. Never replay an edit or a command.
        let revision = || {
            let path = uri_to_path(params.get("textDocument")?.get("uri")?.as_str()?);
            self.published_diagnostics
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&path)
                .map(|doc| doc.version)
        };
        let read = self.name == "rust-analyzer"
            && matches!(
                method,
                "textDocument/hover"
                    | "textDocument/definition"
                    | "textDocument/completion"
                    | "textDocument/diagnostic"
            );
        let original = if read { revision() } else { None };
        let started = std::time::Instant::now();
        let mut remaining = timeout;
        let mut replays = 0;
        loop {
            let response = self.exchange(method, &params, remaining, cancelled)?;
            let Some(error) = response.get("error") else {
                return Ok(response.get("result").cloned().unwrap_or(Value::Null));
            };
            if replays == 3
                || error["code"] != -32801
                || original.is_none()
                || revision() != original
                || started.elapsed() >= timeout
            {
                return Err(CoreError::ProcessFailed(format!(
                    "LSP '{method}' error: {error}"
                )));
            }
            replays += 1;
            remaining = timeout.saturating_sub(started.elapsed());
        }
    }

    fn exchange(
        &self,
        method: &str,
        params: &Value,
        timeout: Duration,
        cancelled: Option<&AtomicBool>,
    ) -> CoreResult<Value> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::channel();
        self.pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id, tx);

        let mut payload = json!({"jsonrpc":"2.0", "id":id, "method":method});
        if !params.is_null() {
            payload["params"] = params.clone();
        }
        if let Err(error) = self.writer.send(payload) {
            self.pending
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&id);
            return Err(error);
        }
        let reply = if let Some(cancelled) = cancelled {
            let started = std::time::Instant::now();
            loop {
                if cancelled.load(Ordering::Acquire) {
                    self.pending
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .remove(&id);
                    if method != "initialize" {
                        let _ = self.notify("$/cancelRequest", json!({"id":id}));
                        return Ok(json!({"result": null}));
                    }
                    return Err(CoreError::ProcessFailed("LSP workspace retired".into()));
                }
                let remaining = timeout.saturating_sub(started.elapsed());
                match rx.recv_timeout(remaining.min(Duration::from_millis(100))) {
                    Err(mpsc::RecvTimeoutError::Timeout) if started.elapsed() < timeout => continue,
                    result => break result,
                }
            }
        } else {
            rx.recv_timeout(timeout)
        };
        match reply {
            Ok(resp) => Ok(resp),
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(CoreError::ProcessFailed(format!(
                "LSP '{method}' disconnected"
            ))),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                self.pending
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&id);
                let _ = self.notify("$/cancelRequest", json!({"id":id}));
                Err(CoreError::ProcessFailed(format!(
                    "LSP '{method}' timed out after {}ms",
                    timeout.as_millis()
                )))
            }
        }
    }

    pub fn did_open(&self, path: &Path, language: LanguageId, content: &str) -> CoreResult<()> {
        self.open_version(path, language, 1, content)
    }

    pub(super) fn open_version(
        &self,
        path: &Path,
        language: LanguageId,
        version: i64,
        content: &str,
    ) -> CoreResult<()> {
        self.open_with_id(path, sync::language_id(path, language)?, version, content)
    }

    pub(super) fn did_open_as(&self, path: &Path, lang_id: &str, content: &str) -> CoreResult<()> {
        self.open_with_id(path, lang_id, 1, content)
    }

    fn open_with_id(
        &self,
        path: &Path,
        lang_id: &str,
        version: i64,
        content: &str,
    ) -> CoreResult<()> {
        self.track_document(path, version);
        self.notify(
            "textDocument/didOpen",
            json!({
                "textDocument": {
                    "uri": path_to_uri(path),
                    "languageId": lang_id,
                    "version": version,
                    "text": content
                }
            }),
        )
    }

    pub fn did_change(&self, path: &Path, version: i64, content: &str) -> CoreResult<()> {
        self.send_change(path, version, json!({"text":content}))
    }

    pub(super) fn change_from(
        &self,
        path: &Path,
        version: i64,
        old: &str,
        new: &str,
    ) -> CoreResult<()> {
        if self.incremental {
            self.send_change(path, version, sync::replacement(old, new))
        } else {
            self.did_change(path, version, new)
        }
    }

    fn send_change(&self, path: &Path, version: i64, replacement: Value) -> CoreResult<()> {
        self.track_document(path, version);
        self.notify(
            "textDocument/didChange",
            json!({
                "textDocument": {
                    "uri": path_to_uri(path),
                    "version": version
                },
                "contentChanges": [replacement]
            }),
        )
    }

    pub fn did_close(&self, path: &Path) -> CoreResult<()> {
        self.clear_diagnostics(path);
        self.notify(
            "textDocument/didClose",
            json!({
                "textDocument": { "uri": path_to_uri(path) }
            }),
        )
    }

    /// An empty successful report is authoritative. Absence means the server
    /// could not provide a report and the local engine may supply diagnostics.
    pub(super) fn document_diagnostics(&self, path: &Path) -> Option<Vec<Diagnostic>> {
        if self.pull_diagnostics {
            match self.request(
                "textDocument/diagnostic",
                json!({"textDocument":{"uri": path_to_uri(path)}}),
                Duration::from_secs(3),
            ) {
                Ok(report) => {
                    if let Some(items) = report["items"].as_array() {
                        return Some(parse_diagnostics(path, items));
                    }
                }
                Err(err) => log::debug!("LSP diagnostics failed: {err}"),
            }
        }
        // Push-only servers (clangd and oxk lint) publish asynchronously.
        // Wait only on the analysis worker, with a short bounded deadline.
        self.wait_for_diagnostics(path)
    }

    fn track_document(&self, path: &Path, version: i64) {
        self.published_diagnostics
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(
                protocol::absolute(path),
                Diagnostics {
                    version,
                    published: None,
                },
            );
    }

    pub fn diagnostics_for(&self, path: &Path) -> Vec<Diagnostic> {
        let canon = protocol::absolute(path);
        self.published_diagnostics
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&canon)
            .and_then(|slot| slot.published.clone())
            .unwrap_or_default()
    }

    pub(super) fn clear_diagnostics(&self, path: &Path) {
        let canonical = protocol::absolute(path);
        self.published_diagnostics
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&canonical);
    }

    /// Servers may publish after didOpen/didChange. Bound the wait on
    /// the worker thread so a silent server cannot stall the editor.
    fn wait_for_diagnostics(&self, path: &Path) -> Option<Vec<Diagnostic>> {
        let canonical = protocol::absolute(path);
        let diagnostics = self
            .published_diagnostics
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let (diagnostics, _) = self
            .diagnostic_publication
            .wait_timeout_while(diagnostics, Duration::from_millis(250), |entries| {
                entries
                    .get(&canonical)
                    .is_some_and(|slot| slot.published.is_none())
            })
            .unwrap_or_else(|e| e.into_inner());
        diagnostics
            .get(&canonical)
            .and_then(|slot| slot.published.clone())
    }

    pub(super) fn format(
        &self,
        path: &Path,
        text: &str,
        tab_size: u32,
    ) -> CoreResult<Option<String>> {
        if !self.supports_formatting {
            return Ok(None);
        }
        let result = self.request(
            "textDocument/formatting",
            json!({
                "textDocument": { "uri": path_to_uri(path) },
                "options": { "tabSize": tab_size, "insertSpaces": true }
            }),
            Duration::from_millis(1200),
        )?;
        if result.is_null() {
            return Ok(None);
        }
        let edits = result
            .as_array()
            .and_then(|items| {
                items
                    .iter()
                    .map(parse_text_edit_value)
                    .collect::<Option<Vec<_>>>()
            })
            .ok_or_else(|| CoreError::InvalidInput("invalid formatting edits".into()))?;
        TextEdit::apply_all(text, &edits).map(Some)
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

    pub(super) fn retire(self: Arc<Self>) {
        thread::spawn(move || self.shutdown());
    }

    pub fn shutdown(&self) {
        let Some(mut child) = self.child.lock().unwrap_or_else(|e| e.into_inner()).take() else {
            return;
        };
        let _ = self.request("shutdown", Value::Null, Duration::from_millis(500));
        let _ = self.notify("exit", Value::Null);
        // Allow the queued exit notification to reach a responsive server.
        for _ in 0..10 {
            if matches!(child.try_wait(), Ok(Some(_))) {
                return;
            }
            thread::sleep(Duration::from_millis(5));
        }
        let _ = child.kill();
        let _ = child.wait();
    }
}

impl Drop for LspClient {
    fn drop(&mut self) {
        self.shutdown();
    }
}

pub(super) fn parse_publish_diagnostics(params: &Value) -> Option<(PathBuf, Vec<Diagnostic>)> {
    let uri = params.get("uri")?.as_str()?;
    let path = uri_to_path(uri);
    let arr = params.get("diagnostics")?.as_array()?;
    let diagnostics = parse_diagnostics(&path, arr);
    Some((path, diagnostics))
}

fn parse_diagnostics(path: &Path, arr: &[Value]) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    for d in arr {
        let line = d
            .get("range")
            .and_then(|r| r.get("start"))
            .and_then(|s| s.get("line"))
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
            .unwrap_or(0)
            .saturating_add(1);
        let column = d
            .get("range")
            .and_then(|r| r.get("start"))
            .and_then(|s| s.get("character"))
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
            .unwrap_or(0)
            .saturating_add(1);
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
        out.push(Diagnostic {
            file: path.to_owned(),
            line,
            column,
            severity,
            code,
            message,
            range: d.get("range").and_then(parse_range_value),
        });
    }
    out
}

pub(super) fn parse_completion_response(res: &Value) -> Vec<CompletionItem> {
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
                8 => CompletionKind::Interface,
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

pub(super) fn parse_hover_response(res: &Value) -> Option<HoverInfo> {
    let contents = res.get("contents")?;
    let text = match contents {
        Value::String(s) => s.clone(),
        Value::Object(obj) => obj.get("value").and_then(Value::as_str)?.to_owned(),
        Value::Array(arr) => arr
            .iter()
            .filter_map(|v| match v {
                Value::String(s) => Some(s.to_owned()),
                Value::Object(o) => o
                    .get("value")
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n"),
        _ => return None,
    };
    (!text.trim().is_empty()).then_some(HoverInfo {
        contents: text,
        range: res.get("range").and_then(parse_range_value),
    })
}

pub(super) fn parse_definition_response(res: &Value) -> Option<LocationLink> {
    let obj = if let Some(arr) = res.as_array() {
        arr.first()?
    } else {
        res
    };
    parse_location_value(obj)
}

pub(super) fn range_to_json(range: TextRange) -> Value {
    json!({
        "start": { "line": range.start.line, "character": range.start.column },
        "end": { "line": range.end.line, "character": range.end.column }
    })
}

pub(super) fn parse_range_value(v: &Value) -> Option<TextRange> {
    let start = v.get("start")?;
    let end = v.get("end")?;
    Some(TextRange {
        start: TextPosition {
            line: u32::try_from(start.get("line")?.as_u64()?).ok()?,
            column: u32::try_from(start.get("character")?.as_u64()?).ok()?,
        },
        end: TextPosition {
            line: u32::try_from(end.get("line")?.as_u64()?).ok()?,
            column: u32::try_from(end.get("character")?.as_u64()?).ok()?,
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

pub(super) fn parse_locations_response(res: &Value) -> Vec<LocationLink> {
    match res {
        Value::Array(arr) => arr.iter().filter_map(parse_location_value).collect(),
        Value::Object(_) => parse_location_value(res).into_iter().collect(),
        _ => Vec::new(),
    }
}

pub(super) fn parse_text_edit_value(v: &Value) -> Option<TextEdit> {
    let range = parse_range_value(v.get("range")?)?;
    let new_text = v.get("newText")?.as_str()?.to_owned();
    Some(TextEdit { range, new_text })
}

pub(super) fn parse_workspace_edit(res: &Value) -> Option<WorkspaceEdit> {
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
    Some(WorkspaceEdit {
        file_edits,
        snapshot: None,
    })
}

pub(super) fn parse_code_actions_response(res: &Value) -> Vec<CodeAction> {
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

pub(super) fn parse_signature_help_response(res: &Value) -> Option<SignatureHelp> {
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

pub(super) fn parse_inlay_hints_response(res: &Value) -> Vec<InlayHint> {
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

pub(super) fn parse_folding_ranges_response(res: &Value) -> Vec<FoldingRange> {
    let Some(arr) = res.as_array() else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|r| {
            let start_line = r.get("startLine")?.as_u64()? as u32;
            let end_line = r.get("endLine")?.as_u64()? as u32;
            let kind = r.get("kind").and_then(Value::as_str).map(ToOwned::to_owned);
            Some(FoldingRange {
                start_line,
                end_line,
                kind,
            })
        })
        .collect()
}

pub(super) fn completion_kind_from_symbol_kind(kind: u64) -> CompletionKind {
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
            let kind = completion_kind_from_symbol_kind(
                s.get("kind").and_then(Value::as_u64).unwrap_or(0),
            );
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

    #[test]
    fn parses_completion_filter_and_range_fields() {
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
        let range = completions[0].range.expect("textEdit range");
        assert_eq!(range.start.column, 20);
        assert_eq!(range.end.column, 31);
    }
}
