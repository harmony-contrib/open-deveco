//! 第二层标准 LSP JSON-RPC 2.0 Stdio 客户端与 Sidecar 管理。

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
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

mod actions;
mod completion;
mod discovery;
mod events;
mod protocol;
mod semantic;
mod sync;
mod vision;
mod writer;

type Pending = Arc<Mutex<HashMap<i64, mpsc::Sender<Value>>>>;

struct Diagnostics {
    version: i64,
    // Some servers reuse a version after close/reopen.
    stamp: u64,
    // CodeAction requires the server's own codes, tags and opaque data.
    published: Option<Arc<Vec<Value>>>,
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
    resolve_completion_supported: bool,
    completions: Mutex<completion::Cache>,
    semantic: Option<semantic::Legend>,
    save: Option<bool>,
    watchers: Arc<Mutex<events::Watchers>>,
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

pub(crate) type ConfigResolver = std::sync::Arc<dyn Fn() -> Option<Value> + Send + Sync>;

#[derive(Clone, Default)]
pub(crate) struct ServerLaunchConfig {
    pub env: std::collections::BTreeMap<String, String>,
    pub init_options: Value,
    pub config_resolver: Option<ConfigResolver>,
    pub has_workspace_configuration: bool,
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
        Self::start_configured(
            name,
            program,
            args,
            workspace_root,
            ServerLaunchConfig {
                init_options: options,
                ..Default::default()
            },
            startup_cancelled,
        )
    }

    pub(crate) fn start_configured(
        name: String,
        program: &Path,
        args: &[String],
        workspace_root: &Path,
        launch: ServerLaunchConfig,
        startup_cancelled: Option<&AtomicBool>,
    ) -> CoreResult<Self> {
        let mut command = Command::new(program);
        command.args(args);
        if !launch.env.is_empty() {
            command.envs(&launch.env);
        }
        Self::start_command_configured(
            name,
            &mut command,
            workspace_root,
            launch,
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
        Self::start_command_configured(
            name,
            command,
            workspace_root,
            ServerLaunchConfig {
                init_options: options,
                ..Default::default()
            },
            startup_cancelled,
        )
    }

    fn start_command_configured(
        name: String,
        command: &mut Command,
        workspace_root: &Path,
        launch: ServerLaunchConfig,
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

        let watchers = Arc::new(Mutex::new(events::Watchers::new(workspace_root)));
        let diagnostic_publication = Arc::new(Condvar::new());
        let options = launch.init_options;
        let has_workspace_configuration = launch.has_workspace_configuration
            || launch.config_resolver.is_some()
            || options.get("ets").is_some();
        if let Some(out) = stdout {
            let watches = watchers.clone();
            let publication = diagnostic_publication.clone();
            let pending_map = Arc::clone(&pending);
            let diag_map = Arc::clone(&diagnostics);
            let sidecar_name = name.clone();
            let output = writer.clone();
            let options = options.clone();
            let config_resolver = launch.config_resolver.clone();
            let folders = folders.clone();
            thread::spawn(move || {
                let mut reader = BufReader::new(out);
                while let Ok(Some(mut msg)) = read_lsp_frame(&mut reader) {
                    if msg.get("id").is_some() && msg.get("method").is_some() {
                        let dynamic = if msg.get("method").and_then(Value::as_str)
                            == Some("workspace/configuration")
                        {
                            config_resolver.as_ref().and_then(|resolver| resolver())
                        } else {
                            None
                        };
                        let reply = protocol::server_reply_with_config(
                            &msg,
                            &options,
                            dynamic.as_ref(),
                            &folders,
                            &watches,
                        );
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
                        let Some(params) = msg.get_mut("params") else {
                            continue;
                        };
                        let Some(Value::Array(diags)) =
                            params.get_mut("diagnostics").map(Value::take)
                        else {
                            continue;
                        };
                        if let Some(uri) = params["uri"].as_str()
                            && let Some(snapshot) = diag_map
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .get_mut(&uri_to_path(uri))
                            && params["version"]
                                .as_i64()
                                .is_none_or(|v| v == snapshot.version)
                        {
                            snapshot.published = Some(Arc::new(diags));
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
            semantic: None,
            resolve_completion_supported: false,
            completions: Mutex::default(),
            save: None,
            watchers,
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
        let configuration = has_workspace_configuration;
        let init_params = json!({
            "processId": std::process::id(),
            "rootUri": path_to_uri(workspace_root),
            "workspaceFolders": folders,
            "initializationOptions": options,
            "capabilities": {
                "general": { "positionEncodings": ["utf-16"] },
                "textDocument": {
                    "diagnostic": {},
                    "publishDiagnostics": { "versionSupport": true, "dataSupport":true,"tagSupport":{"valueSet":[1,2]} },
                    "synchronization":{"didSave":true},
                    "completion": completion::capabilities(),
                    "semanticTokens":semantic::capabilities(),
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
                        "isPreferredSupport":true,
                        "disabledSupport":true,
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
                "workspace": { "configuration": configuration, "workspaceFolders": true, "symbol": {},
                    "didChangeWatchedFiles":{"dynamicRegistration":true,"relativePatternSupport":true}
                }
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
        client.resolve_completion_supported =
            capabilities["completionProvider"]["resolveProvider"] == true;
        client.semantic = semantic::Legend::parse(&capabilities["semanticTokensProvider"]);
        client.save = events::save_support(sync);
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

    fn stamp(&self, path: &Path) -> Option<u64> {
        self.published_diagnostics
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&protocol::absolute(path))
            .map(|slot| slot.stamp)
    }

    fn require_stamp(&self, path: &Path, stamp: Option<u64>) -> CoreResult<()> {
        if self.stamp(path) != stamp {
            return Err(CoreError::InvalidInput(
                "LSP document changed during request".into(),
            ));
        }
        Ok(())
    }

    pub(crate) fn track_document(&self, path: &Path, version: i64) {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let previous = self
            .published_diagnostics
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(
                protocol::absolute(path),
                Diagnostics {
                    version,
                    stamp: NEXT.fetch_add(1, Ordering::Relaxed),
                    published: None,
                },
            );
        self.expire(previous);
    }

    fn expire(&self, previous: Option<Diagnostics>) {
        if let Some(old) = previous {
            self.completions
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .expire(old.stamp);
            self.diagnostic_publication.notify_all();
        }
    }

    pub(super) fn clear_diagnostics(&self, path: &Path) {
        let previous = self
            .published_diagnostics
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&protocol::absolute(path));
        self.expire(previous);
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
        let source = d.get("source").and_then(Value::as_str).unwrap_or_default();
        let raw_code = d.get("code").map(|c| match c {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        });
        let code = if source == "clang-tidy"
            || raw_code
                .as_deref()
                .is_some_and(|c| c.starts_with("clang-tidy"))
        {
            let check = raw_code
                .as_deref()
                .map(|c| c.strip_prefix("clang-tidy/").unwrap_or(c).trim())
                .filter(|c| !c.is_empty() && *c != "clang-tidy")
                .map(str::to_owned)
                .or_else(|| {
                    message
                        .rsplit_once(" [")
                        .and_then(|(_, tail)| tail.strip_suffix(']'))
                        .map(|tail| tail.trim().to_owned())
                        .filter(|tail| !tail.is_empty())
                });
            Some(match check {
                Some(check) if !check.starts_with("clang-tidy/") => format!("clang-tidy/{check}"),
                Some(check) => check,
                None => "clang-tidy".to_owned(),
            })
        } else {
            raw_code
        };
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

#[cfg(test)]
pub(super) fn parse_completion_response(res: &Value) -> Vec<CompletionItem> {
    completion::parse(res)
}

pub(super) fn parse_completion_response_with_raw(res: &Value) -> Vec<(CompletionItem, Value)> {
    completion::parse_with_raw(res)
}

pub(super) fn resolve_completion_value(
    initial: Value,
    response: Value,
) -> CoreResult<CompletionItem> {
    completion::resolved(initial, response)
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
            let edit = item
                .get("edit")
                .and_then(parse_workspace_edit)
                .filter(|e| !e.is_empty())?;
            let is_preferred = item
                .get("isPreferred")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            Some(CodeAction {
                title,
                kind,
                edit: Some(edit),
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

    #[test]
    fn normalizes_clang_tidy_diagnostic_sources_and_check_codes() {
        let rows = parse_diagnostics(
            Path::new("/work/main.cpp"),
            &[json!({
                "range": {
                    "start": { "line": 2, "character": 4 },
                    "end": { "line": 2, "character": 9 }
                },
                "severity": 2,
                "source": "clang-tidy",
                "code": "modernize-use-nullptr",
                "message": "use nullptr"
            })],
        );
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0].code.as_deref(),
            Some("clang-tidy/modernize-use-nullptr")
        );
        assert_eq!(rows[0].line, 3);
        let fallback = parse_diagnostics(
            Path::new("/work/main.cpp"),
            &[json!({
                "range": {
                    "start": { "line": 0, "character": 0 },
                    "end": { "line": 0, "character": 1 }
                },
                "severity": 2,
                "source": "clang-tidy",
                "code": "clang-tidy",
                "message": "do it [readability-magic-numbers]"
            })],
        );
        assert_eq!(
            fallback[0].code.as_deref(),
            Some("clang-tidy/readability-magic-numbers")
        );
    }
}
