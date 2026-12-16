//! 第二层标准 LSP JSON-RPC 2.0 Stdio 客户端与 Sidecar 管理（`@arkts/language-server` & `clangd`）。

use std::collections::HashMap;
use std::env;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::Duration;

use open_deveco_core::{
    CompletionItem, CompletionKind, CoreError, CoreResult, Diagnostic, DiagnosticSeverity,
    HoverInfo, LanguageId, LocationLink, TextPosition, TextRange, ToolchainSettings,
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

pub fn uri_to_path(uri: &str) -> PathBuf {
    let raw = uri.strip_prefix("file://").unwrap_or(uri);
    #[cfg(target_os = "windows")]
    let clean = raw.strip_prefix('/').unwrap_or(raw);
    #[cfg(not(target_os = "windows"))]
    let clean = raw;
    PathBuf::from(clean)
}

/// 单个正在运行的 LSP Sidecar 子进程客户端。
pub struct LspClient {
    name: String,
    child: Mutex<Option<Child>>,
    stdin: Mutex<Option<ChildStdin>>,
    next_id: AtomicI64,
    pending: Arc<Mutex<HashMap<i64, mpsc::Sender<Value>>>>,
    published_diagnostics: Arc<Mutex<HashMap<PathBuf, Vec<Diagnostic>>>>,
}

impl std::fmt::Debug for LspClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LspClient").field("name", &self.name).finish()
    }
}

impl LspClient {
    pub fn start(
        name: impl Into<String>,
        program: &Path,
        args: &[String],
        workspace_root: &Path,
    ) -> CoreResult<Self> {
        let name = name.into();
        let mut child = Command::new(program)
            .args(args)
            .current_dir(workspace_root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|err| {
                CoreError::ProcessFailed(format!(
                    "failed to spawn LSP sidecar '{name}' ({}): {err}",
                    program.display()
                ))
            })?;

        let stdin = child.stdin.take();
        let stdout = child.stdout.take();
        let pending = Arc::new(Mutex::new(HashMap::<i64, mpsc::Sender<Value>>::new()));
        let diagnostics = Arc::new(Mutex::new(HashMap::<PathBuf, Vec<Diagnostic>>::new()));

        if let Some(out) = stdout {
            let pending_map = Arc::clone(&pending);
            let diag_map = Arc::clone(&diagnostics);
            let sidecar_name = name.clone();
            thread::spawn(move || {
                let mut reader = BufReader::new(out);
                while let Ok(Some(msg)) = read_lsp_frame(&mut reader) {
                    if let Some(id) = msg.get("id").and_then(Value::as_i64) {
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
                        if let Some(params) = msg.get("params") {
                            if let Some((path, diags)) = parse_publish_diagnostics(params) {
                                diag_map
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner())
                                    .insert(path, diags);
                            }
                        }
                    }
                }
                log::info!("LSP sidecar '{sidecar_name}' stdout loop exited");
            });
        }

        let client = Self {
            name,
            child: Mutex::new(Some(child)),
            stdin: Mutex::new(stdin),
            next_id: AtomicI64::new(1),
            pending,
            published_diagnostics: diagnostics,
        };

        let init_params = json!({
            "processId": std::process::id(),
            "rootUri": path_to_uri(workspace_root),
            "capabilities": {
                "textDocument": {
                    "completion": { "completionItem": { "snippetSupport": true } },
                    "hover": { "contentFormat": ["plaintext", "markdown"] },
                    "definition": { "linkSupport": false }
                }
            }
        });
        let _ = client.request("initialize", init_params, Duration::from_secs(5))?;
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

    pub fn diagnostics_for(&self, path: &Path) -> Vec<Diagnostic> {
        let canon = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        self.published_diagnostics
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&canon)
            .cloned()
            .unwrap_or_default()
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

    pub fn shutdown(&self) {
        let _ = self.request("shutdown", Value::Null, Duration::from_millis(500));
        let _ = self.notify("exit", Value::Null);
        let _ = self.stdin.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(mut child) = self.child.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for LspClient {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn parse_publish_diagnostics(params: &Value) -> Option<(PathBuf, Vec<Diagnostic>)> {
    let uri = params.get("uri")?.as_str()?;
    let path = uri_to_path(uri);
    let arr = params.get("diagnostics")?.as_array()?;
    let mut out = Vec::new();
    for d in arr {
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
        out.push(Diagnostic {
            file: path.clone(),
            line,
            column,
            severity,
            code,
            message,
        });
    }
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
                8 => CompletionKind::Interface,
                14 => CompletionKind::Keyword,
                15 => CompletionKind::Snippet,
                22 => CompletionKind::Struct,
                _ => CompletionKind::Text,
            };
            let detail = item
                .get("detail")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned);
            let insert_text = item
                .get("insertText")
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
    let uri = obj
        .get("uri")
        .or_else(|| obj.get("targetUri"))
        .and_then(Value::as_str)?;
    let range_val = obj
        .get("range")
        .or_else(|| obj.get("targetSelectionRange"))
        .or_else(|| obj.get("targetRange"))?;
    let start_line = range_val
        .get("start")
        .and_then(|s| s.get("line"))
        .and_then(Value::as_u64)? as u32;
    let start_col = range_val
        .get("start")
        .and_then(|s| s.get("character"))
        .and_then(Value::as_u64)? as u32;
    let end_line = range_val
        .get("end")
        .and_then(|s| s.get("line"))
        .and_then(Value::as_u64)
        .unwrap_or(start_line as u64) as u32;
    let end_col = range_val
        .get("end")
        .and_then(|s| s.get("character"))
        .and_then(Value::as_u64)
        .unwrap_or(start_col as u64) as u32;

    Some(LocationLink {
        file: uri_to_path(uri),
        range: TextRange {
            start: TextPosition {
                line: start_line,
                column: start_col,
            },
            end: TextPosition {
                line: end_line,
                column: end_col,
            },
        },
    })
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
