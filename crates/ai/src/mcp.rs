//! Connections belong to one immutable settings snapshot. The model
//! key and project context are never forwarded over either transport.
use super::*;
use std::io::{BufRead, BufReader};
use ureq::http::HeaderName;

mod pool;
mod stdio;
pub(crate) use pool::{Pool, plugin_pool_key, servers};
pub(crate) use stdio::validate_env_key;

const VERSION: &str = "2025-11-25";
const MAX_ERROR_CHARS: usize = 240;
const MAX_ERROR_SCAN_BYTES: usize = 8192;
const MAX_TOOL_DETAIL_BYTES: usize = 4096;

pub(super) struct CallError {
    pub(super) error: CoreError,
    pub(super) keep_connection: bool,
}

impl CallError {
    fn transport(error: CoreError) -> Self {
        Self {
            error,
            keep_connection: false,
        }
    }

    fn protocol(reason: impl std::fmt::Display) -> Self {
        Self {
            error: invalid(format!("Invalid MCP protocol response: {reason}")),
            keep_connection: false,
        }
    }

    fn rpc(code: i64, message: &str, secrets: &[&str]) -> Self {
        let clean = sanitize_error_text(message, secrets);
        let text = if clean.is_empty() {
            format!("MCP server error ({code})")
        } else {
            format!("MCP server error ({code}): {clean}")
        };
        Self {
            error: failed(text),
            keep_connection: true,
        }
    }

    fn tool(detail: &str, secrets: &[&str]) -> Self {
        let clean = sanitize_error_text(detail, secrets);
        let text = if clean.is_empty() {
            "MCP tool error: Tool execution failed".to_owned()
        } else {
            format!("MCP tool error: {clean}")
        };
        Self {
            error: failed(text),
            keep_connection: true,
        }
    }
}

impl From<CoreError> for CallError {
    fn from(error: CoreError) -> Self {
        Self::transport(error)
    }
}

pub(super) fn session_secrets(session: &Session) -> [&str; 2] {
    [session.mcp_key.as_str(), session.key.as_str()]
}

fn normalize_secrets(inputs: &[&str]) -> Vec<String> {
    let mut secrets: Vec<String> = inputs
        .iter()
        .flat_map(|raw| {
            let trimmed = raw.strip_prefix("Bearer ").unwrap_or_default();
            [(*raw).to_owned(), trimmed.to_owned()]
        })
        .filter(|s| !s.is_empty())
        .collect();
    secrets.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
    secrets.dedup();
    secrets
}

fn strip_ansi_and_normalize_ws(input: &str) -> String {
    let bounded = match input
        .char_indices()
        .find(|&(idx, _)| idx >= MAX_ERROR_SCAN_BYTES)
    {
        Some((idx, _)) => &input[..idx],
        None => input,
    };
    let mut stripped = String::with_capacity(bounded.len().min(512));
    let mut chars = bounded.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\x1b' {
            match chars.peek().copied() {
                Some('[') => {
                    chars.next();
                    for next in chars.by_ref() {
                        if ('@'..='~').contains(&next) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    chars.next();
                    while let Some(next) = chars.next() {
                        if next == '\x07' {
                            break;
                        }
                        if next == '\x1b' && chars.peek() == Some(&'\\') {
                            chars.next();
                            break;
                        }
                    }
                }
                Some(next) if next.is_control() => {
                    chars.next();
                }
                _ => {}
            }
            stripped.push(' ');
            continue;
        }
        if ch.is_control() {
            stripped.push(' ');
        } else {
            stripped.push(ch);
        }
    }
    stripped.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn redact_url_userinfo(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(scheme_pos) = rest.find("://") {
        let auth_start = scheme_pos + 3;
        out.push_str(&rest[..auth_start]);
        let after_scheme = &rest[auth_start..];
        let auth_end = after_scheme
            .find(['/', '?', '#', ' '])
            .unwrap_or(after_scheme.len());
        let authority = &after_scheme[..auth_end];
        if let Some(at_pos) = authority.rfind('@') {
            if at_pos > 0 {
                out.push_str("•••");
            }
            out.push_str(&authority[at_pos..]);
        } else {
            out.push_str(authority);
        }
        rest = &after_scheme[auth_end..];
    }
    out.push_str(rest);
    out
}

fn scan_unquoted_token_end(bytes: &[u8], start: usize) -> usize {
    let mut idx = start;
    while idx < bytes.len() {
        let b = bytes[idx];
        if b.is_ascii_whitespace()
            || matches!(b, b',' | b';' | b'&' | b'"' | b'\'' | b')' | b']' | b'}')
        {
            break;
        }
        idx += 1;
    }
    idx
}

fn match_scheme_secret(input: &str, start: usize, out: &mut String) -> Option<usize> {
    let bytes = input.as_bytes();
    if start > 0 && (bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_') {
        return None;
    }
    let kw = ["bearer ", "basic "].into_iter().find(|kw| {
        bytes
            .get(start..start + kw.len())
            .is_some_and(|slice| slice.eq_ignore_ascii_case(kw.as_bytes()))
    })?;
    let mut val_start = start + kw.len();
    while bytes.get(val_start) == Some(&b' ') {
        val_start += 1;
    }
    let val_end = scan_unquoted_token_end(bytes, val_start);
    if val_end == val_start {
        return None;
    }
    out.push_str(&input[start..val_start]);
    out.push_str("•••");
    Some(val_end)
}

fn match_keyed_secret(input: &str, start: usize, out: &mut String) -> Option<usize> {
    const KEYS: &[&str] = &[
        "client_secret",
        "refresh_token",
        "access_token",
        "authorization",
        "x-api-key",
        "x_api_key",
        "password",
        "mcp_key",
        "api_key",
        "apikey",
        "id_token",
        "passwd",
        "secret",
        "token",
    ];
    let bytes = input.as_bytes();
    if start > 0
        && (bytes[start - 1].is_ascii_alphanumeric()
            || bytes[start - 1] == b'_'
            || bytes[start - 1] == b'-')
    {
        return None;
    }
    let open_quote = bytes
        .get(start)
        .copied()
        .filter(|b| matches!(b, b'"' | b'\''));
    let key_start = start + usize::from(open_quote.is_some());
    let key = KEYS.iter().copied().find(|k| {
        bytes
            .get(key_start..key_start + k.len())
            .is_some_and(|slice| slice.eq_ignore_ascii_case(k.as_bytes()))
    })?;
    let mut pos = key_start + key.len();
    if let Some(q) = open_quote {
        if bytes.get(pos).copied() != Some(q) {
            return None;
        }
        pos += 1;
    } else if bytes
        .get(pos)
        .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_' || *b == b'-')
    {
        return None;
    }
    while bytes.get(pos) == Some(&b' ') {
        pos += 1;
    }
    let sep = *bytes.get(pos)?;
    let colon_header =
        open_quote == Some(b'"') || matches!(key, "authorization" | "x-api-key" | "x_api_key");
    if sep != b'=' && !(sep == b':' && colon_header) {
        return None;
    }
    pos += 1;
    while bytes.get(pos) == Some(&b' ') {
        pos += 1;
    }
    if sep == b':'
        && key == "authorization"
        && (bytes
            .get(pos..pos + 7)
            .is_some_and(|s| s.eq_ignore_ascii_case(b"bearer "))
            || bytes
                .get(pos..pos + 6)
                .is_some_and(|s| s.eq_ignore_ascii_case(b"basic ")))
    {
        return None;
    }
    let val_quote = bytes
        .get(pos)
        .copied()
        .filter(|b| matches!(b, b'"' | b'\''));
    if let Some(q) = val_quote {
        let val_inner_start = pos + 1;
        let mut val_end = val_inner_start;
        let mut escaped = false;
        while val_end < bytes.len() {
            let b = bytes[val_end];
            if escaped {
                escaped = false;
                val_end += 1;
                continue;
            }
            if b == b'\\' {
                escaped = true;
                val_end += 1;
                continue;
            }
            if b == q {
                break;
            }
            val_end += 1;
        }
        if val_end == val_inner_start {
            return None;
        }
        out.push_str(&input[start..val_inner_start]);
        out.push_str("•••");
        if bytes.get(val_end).copied() == Some(q) {
            out.push(q as char);
            Some(val_end + 1)
        } else {
            Some(val_end)
        }
    } else {
        let val_end = scan_unquoted_token_end(bytes, pos);
        if val_end == pos {
            return None;
        }
        let raw_val = &input[pos..val_end];
        if sep == b':'
            && matches!(
                raw_val.to_ascii_lowercase().as_str(),
                "null" | "true" | "false"
            )
        {
            return None;
        }
        out.push_str(&input[start..pos]);
        out.push_str("•••");
        Some(val_end)
    }
}

fn redact_credential_patterns(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    let bytes = input.as_bytes();
    while i < bytes.len() {
        if let Some(next) = match_scheme_secret(input, i, &mut out) {
            i = next;
            continue;
        }
        if let Some(next) = match_keyed_secret(input, i, &mut out) {
            i = next;
            continue;
        }
        let ch = input[i..].chars().next().expect("valid utf8 boundary");
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn cap_error_text(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    let cutoff = text
        .char_indices()
        .nth(max_chars.saturating_sub(1))
        .map_or(text.len(), |(idx, _)| idx);
    let mut clipped = text[..cutoff].trim_end().to_owned();
    clipped.push('…');
    clipped
}

fn sanitize_error_text(text: &str, secrets: &[&str]) -> String {
    let mut clean = strip_ansi_and_normalize_ws(text);
    if clean.is_empty() {
        return clean;
    }
    for secret in normalize_secrets(secrets) {
        if clean.contains(&secret) {
            clean = clean.replace(&secret, "•••");
        }
    }
    clean = redact_url_userinfo(&clean);
    clean = redact_credential_patterns(&clean);
    cap_error_text(&clean, MAX_ERROR_CHARS)
}

fn sanitize_core_error(error: CoreError, secrets: &[&str]) -> CoreError {
    match error {
        CoreError::ProcessFailed(msg) if msg == "Cancelled" => CoreError::ProcessFailed(msg),
        CoreError::ProcessFailed(msg) => {
            CoreError::ProcessFailed(sanitize_error_text(&msg, secrets))
        }
        CoreError::InvalidInput(msg) => CoreError::InvalidInput(sanitize_error_text(&msg, secrets)),
        other => other,
    }
}

fn extract_tool_error_detail(
    res_obj: &serde_json::Map<String, Value>,
) -> Result<String, CallError> {
    let mut parts = Vec::new();
    let mut collected_bytes = 0usize;
    if let Some(content) = res_obj.get("content").filter(|v| !v.is_null()) {
        let Some(items) = content.as_array() else {
            return Err(CallError::protocol("malformed tool error content"));
        };
        for item in items {
            let Some(obj) = item.as_object() else {
                return Err(CallError::protocol(
                    "tool error content item must be an object",
                ));
            };
            if obj.get("type").and_then(Value::as_str) == Some("text")
                && obj.get("text").is_some_and(|v| !v.is_string())
            {
                return Err(CallError::protocol(
                    "tool error text block must have a string",
                ));
            }
            if collected_bytes >= MAX_TOOL_DETAIL_BYTES {
                continue;
            }
            let text_piece = obj
                .get("text")
                .and_then(Value::as_str)
                .or_else(|| {
                    obj.get("resource")
                        .and_then(Value::as_object)
                        .and_then(|r| r.get("text"))
                        .and_then(Value::as_str)
                })
                .map(str::trim)
                .filter(|s| !s.is_empty());
            if let Some(piece) = text_piece {
                collected_bytes += piece.len();
                parts.push(piece.to_owned());
            }
        }
    }
    if parts.is_empty()
        && let Some(structured) = res_obj.get("structuredContent").filter(|v| !v.is_null())
    {
        let fallback = if let Some(s) = structured.as_str() {
            s.trim().to_owned()
        } else if let Some(obj) = structured.as_object() {
            ["error", "message", "detail"]
                .into_iter()
                .find_map(|key| obj.get(key).and_then(Value::as_str).map(str::trim))
                .filter(|s| !s.is_empty())
                .map_or_else(|| structured.to_string(), str::to_owned)
        } else {
            structured.to_string()
        };
        if !fallback.is_empty() {
            parts.push(fallback);
        }
    }
    Ok(parts.join(" "))
}

pub(super) fn validate(settings: &AiSettings, key: &str) -> CoreResult<()> {
    pool::validate_servers(settings)?;
    let header = &settings.mcp_header;
    if !settings.mcp_command.is_empty() {
        if !settings.mcp_endpoint.is_empty() || !header.is_empty() || !key.is_empty() {
            return Err(invalid("Choose either stdio or an MCP HTTP endpoint"));
        }
        let path = std::path::Path::new(&settings.mcp_command);
        if !path.is_absolute()
            || !path.is_file()
            || path
                .extension()
                .is_some_and(|v| v.eq_ignore_ascii_case("cmd") || v.eq_ignore_ascii_case("bat"))
        {
            return Err(invalid("Use an absolute path to an MCP executable"));
        }
        if settings.mcp_args.len() > 128 || settings.mcp_args.iter().any(|arg| arg.contains('\0')) {
            return Err(invalid("Invalid MCP argument vector"));
        }
        if settings.mcp_env.len() > 64
            || settings.mcp_env.iter().any(|name| {
                let upper = name.to_ascii_uppercase();
                name.is_empty()
                    || name.len() > 128
                    || !name.bytes().all(|v| v.is_ascii_alphanumeric() || v == b'_')
                    || ["PATH", "HOME", "SHELL", "BASH_ENV", "ENV", "IFS"].contains(&upper.as_str())
                    || ["LD_", "DYLD_", "NODE_", "PYTHON", "RUBY", "PERL"]
                        .iter()
                        .any(|k| upper.starts_with(k))
            })
        {
            return Err(invalid("Invalid MCP environment allowlist"));
        }
        return Ok(());
    }
    if !settings.mcp_env.is_empty()
        || !settings.mcp_args.is_empty()
        || (settings.mcp_endpoint.is_empty() && (!header.is_empty() || !key.is_empty()))
    {
        return Err(invalid("Missing MCP command or endpoint"));
    }
    if !settings.mcp_endpoint.is_empty() {
        local(&settings.mcp_endpoint)?;
    }
    if key.chars().any(char::is_control) || key.len() > 8192 {
        return Err(invalid("Invalid MCP credential"));
    }
    if !header.is_empty() {
        let name = HeaderName::from_bytes(header.as_bytes())
            .map_err(|_| invalid("Invalid MCP header name"))?;
        if matches!(
            name.as_str(),
            "host"
                | "accept"
                | "content-type"
                | "content-length"
                | "content-encoding"
                | "transfer-encoding"
                | "accept-encoding"
                | "connection"
                | "upgrade"
                | "te"
                | "trailer"
                | "expect"
                | "proxy-authorization"
                | "mcp-session-id"
                | "mcp-protocol-version"
        ) {
            return Err(invalid("MCP credentials cannot override a protocol header"));
        }
    }
    Ok(())
}

struct Http {
    agent: ureq::Agent,
    version: String,
    endpoint: String,
    header: String,
    key: String,
    session: Option<String>,
}

impl Http {
    fn send(&mut self, data: String, id: Option<u32>, cancel: &AtomicBool) -> CoreResult<Value> {
        let endpoint = self.endpoint.clone();
        let http = self.agent.clone();
        let version = self.version.clone();
        let header = self.header.clone();
        let key = self.key.clone();
        let session = self.session.clone();
        let (result, next) = transport::exchange(cancel, &mut |_| {}, move |stop, _| {
            let mut post = http
                .post(endpoint)
                .header("Content-Type", "application/json")
                .header("Accept", "application/json, text/event-stream");
            if !key.is_empty() {
                post = if header.is_empty() {
                    post.header("Authorization", format!("Bearer {key}"))
                } else {
                    post.header(header.as_str(), key)
                };
            }
            if id != Some(1) {
                post = post.header("MCP-Protocol-Version", version);
            }
            if let Some(session) = session {
                post = post.header("Mcp-Session-Id", session);
            }
            check(stop)?;
            let response = post.send(data.as_bytes()).map_err(failed)?;
            if !response.status().is_success() {
                return Err(failed(response.status()));
            }
            let Some(id) = id else {
                return Ok((Value::Null, None));
            };
            let next = response
                .headers()
                .get("Mcp-Session-Id")
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned);
            let sse = response
                .headers()
                .get("Content-Type")
                .and_then(|v| v.to_str().ok())
                .is_some_and(|s| s.starts_with("text/event-stream"));
            let mut reader = response.into_body().into_reader().take(MAX_REPLY + 1);
            let result = if sse {
                sse_result(&mut reader, id, stop)?
            } else {
                serde_json::from_reader(&mut reader).map_err(|e| {
                    invalid(format!(
                        "Invalid MCP protocol response: malformed JSON payload ({e})"
                    ))
                })?
            };
            if reader.limit() == 0 {
                return Err(failed("MCP response exceeds 4 MiB"));
            }
            Ok((result, next))
        })?;
        if id == Some(1) {
            self.session = next;
        }
        Ok(result)
    }
}

fn sse_result(reader: impl Read, id: u32, cancel: &AtomicBool) -> CoreResult<Value> {
    let mut data = String::new();
    for line in BufReader::new(reader)
        .lines()
        .chain(std::iter::once(Ok(String::new())))
    {
        check(cancel)?;
        let line = line.map_err(failed)?;
        if let Some(chunk) = line.strip_prefix("data:") {
            data.push_str(chunk.trim_start());
            data.push('\n');
        } else if line.is_empty() && !data.is_empty() {
            let item: Value = serde_json::from_str(&data).map_err(|e| {
                invalid(format!(
                    "Invalid MCP protocol response: malformed JSON in SSE event ({e})"
                ))
            })?;
            if item["id"] == id {
                return Ok(item);
            }
            data.clear();
        }
    }
    Err(invalid(
        "Invalid MCP protocol response: no matching response ID in SSE stream",
    ))
}

enum Transport {
    Http(Http),
    Stdio(stdio::Pipe),
}

struct Client {
    transport: Transport,
    next_id: u32,
    capabilities: Value,
    secrets: Vec<String>,
}

impl Client {
    fn connect(
        prefs: &AiSettings,
        key: &str,
        extra_secrets: &[&str],
        cancel: &AtomicBool,
    ) -> CoreResult<Self> {
        check(cancel)?;
        let mut all_secrets = Vec::with_capacity(extra_secrets.len() + 1);
        all_secrets.push(key);
        all_secrets.extend_from_slice(extra_secrets);
        let secrets = normalize_secrets(&all_secrets);
        let secret_refs: Vec<&str> = secrets.iter().map(String::as_str).collect();
        let transport = if !prefs.mcp_command.is_empty() {
            Transport::Stdio(
                stdio::Pipe::open(prefs).map_err(|e| sanitize_core_error(e, &secret_refs))?,
            )
        } else if !prefs.mcp_endpoint.is_empty() {
            Transport::Http(Http {
                endpoint: prefs.mcp_endpoint.clone(),
                header: prefs.mcp_header.clone(),
                key: key.into(),
                version: VERSION.into(),
                agent: agent(&prefs.mcp_endpoint)?,
                session: None,
            })
        } else {
            return Err(invalid("Configure an MCP server"));
        };
        Self::handshake(transport, secrets, cancel)
    }

    fn connect_plugin_stdio(
        resolved: &open_deveco_core::PluginContextServerCommand,
        extra_secrets: &[&str],
        cancel: &AtomicBool,
    ) -> CoreResult<Self> {
        check(cancel)?;
        let mut all_secrets: Vec<&str> = extra_secrets.to_vec();
        for (k, v) in &resolved.env {
            let upper = k.to_ascii_uppercase();
            let looks_sensitive = upper.contains("SECRET")
                || upper.contains("TOKEN")
                || upper.contains("KEY")
                || upper.contains("PASS")
                || upper.contains("AUTH");
            if looks_sensitive || v.len() >= 8 {
                all_secrets.push(v.as_str());
            }
        }
        let secrets = normalize_secrets(&all_secrets);
        let secret_refs: Vec<&str> = secrets.iter().map(String::as_str).collect();
        let pipe = stdio::Pipe::open_exec(&resolved.command, &resolved.args, &[], &resolved.env)
            .map_err(|e| sanitize_core_error(e, &secret_refs))?;
        Self::handshake(Transport::Stdio(pipe), secrets, cancel)
    }

    fn handshake(
        transport: Transport,
        secrets: Vec<String>,
        cancel: &AtomicBool,
    ) -> CoreResult<Self> {
        let mut client = Self {
            transport,
            next_id: 1,
            capabilities: Value::Null,
            secrets,
        };
        let handshake = client
            .send(
                cancel,
                "initialize",
                json!({
                    "protocolVersion": VERSION,
                    "capabilities": {},
                    "clientInfo": {"name": "Open-DevEco", "version": env!("CARGO_PKG_VERSION")}
                }),
            )
            .map_err(|e| e.error)?;
        let Some(version @ (VERSION | "2025-06-18" | "2025-03-26" | "2024-11-05")) =
            handshake["protocolVersion"].as_str()
        else {
            return Err(invalid("Unsupported MCP protocol version"));
        };
        if let Transport::Http(http) = &mut client.transport {
            http.version = version.to_owned();
        }
        client.capabilities = handshake["capabilities"].clone();
        client
            .send(cancel, "notifications/initialized", json!({}))
            .map_err(|e| e.error)?;
        Ok(client)
    }

    fn send(
        &mut self,
        cancel: &AtomicBool,
        method: &str,
        params: Value,
    ) -> Result<Value, CallError> {
        check(cancel)?;
        let mut data = json!({"jsonrpc":"2.0","method":method,"params":params});
        let id = if method.starts_with("notifications/") {
            None
        } else {
            let id = self.next_id;
            self.next_id = id
                .checked_add(1)
                .ok_or_else(|| failed("MCP session exhausted"))?;
            Some(id)
        };
        if let Some(id) = id {
            data["id"] = id.into()
        }
        let secret_refs: Vec<&str> = self.secrets.iter().map(String::as_str).collect();
        let envelope = match &mut self.transport {
            Transport::Http(http) => http.send(data.to_string(), id, cancel),
            Transport::Stdio(pipe) => pipe.send(data.to_string(), id, cancel),
        }
        .map_err(|e| CallError::transport(sanitize_core_error(e, &secret_refs)))?;
        check(cancel)?;
        let Some(id) = id else { return Ok(Value::Null) };
        let Some(obj) = envelope.as_object() else {
            return Err(CallError::protocol("envelope must be a JSON object"));
        };
        if obj.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
            return Err(CallError::protocol("missing or invalid jsonrpc version"));
        }
        if !obj.get("id").is_some_and(|v| *v == id) {
            return Err(CallError::protocol("mismatched response id"));
        }
        let error_val = obj.get("error").filter(|v| !v.is_null());
        let result_val = obj.get("result").filter(|v| !v.is_null());
        match (error_val, result_val) {
            (Some(_), Some(_)) => Err(CallError::protocol(
                "envelope cannot contain both result and error",
            )),
            (None, None) => Err(CallError::protocol("envelope missing result and error")),
            (Some(err), None) => {
                let Some(err_obj) = err.as_object() else {
                    return Err(CallError::protocol("error field must be a JSON object"));
                };
                let Some(code) = err_obj.get("code").and_then(Value::as_i64) else {
                    return Err(CallError::protocol("error object missing integer code"));
                };
                let message = match err_obj.get("message") {
                    None | Some(Value::Null) => "",
                    Some(Value::String(s)) => s.as_str(),
                    Some(_) => {
                        return Err(CallError::protocol("error message must be a string"));
                    }
                };
                Err(CallError::rpc(code, message, &secret_refs))
            }
            (None, Some(res)) => {
                let Some(res_obj) = res.as_object() else {
                    return Err(CallError::protocol("result field must be a JSON object"));
                };
                let is_error = match res_obj.get("isError") {
                    None | Some(Value::Null) | Some(Value::Bool(false)) => false,
                    Some(Value::Bool(true)) => true,
                    Some(_) => {
                        return Err(CallError::protocol("result isError flag must be a boolean"));
                    }
                };
                if is_error {
                    let detail = extract_tool_error_detail(res_obj)?;
                    return Err(CallError::tool(&detail, &secret_refs));
                }
                Ok(res.clone())
            }
        }
    }
}

pub(super) fn tools(session: &Session, cancel: &AtomicBool) -> CoreResult<Vec<McpTool>> {
    validate(&session.settings, &session.mcp_key)?;
    if session.credentials.state.mcp == CredentialStatus::Unavailable {
        return Err(invalid("Unlock the MCP credential or enter the key again"));
    }
    let plugin_servers = pool::active_plugin_servers(session);
    if pool::servers(&session.settings).next().is_none() && plugin_servers.is_empty() {
        return Err(invalid("Configure an MCP server"));
    }
    let mut tools = Vec::new();
    let mut bytes = 0;
    let server_names: Vec<&str> = pool::servers(&session.settings)
        .chain(plugin_servers.iter().map(|p| p.pool_key.as_str()))
        .collect();
    for server in server_names {
        let prefix = if server.is_empty() {
            String::new()
        } else {
            format!("{server}__")
        };
        session
            .clients
            .run(session, server, cancel, |client| {
                for (name, description, schema) in pool::interfaces(&client.capabilities) {
                    tools.push(McpTool {
                        name: format!("{prefix}{name}"),
                        description: description.into(),
                        input_schema: schema.to_string(),
                    });
                }
                if client.capabilities.is_object() && !client.capabilities["tools"].is_object() {
                    return Ok(());
                }
                let mut params = json!({});
                for _ in 0..16 {
                    let result = client.send(cancel, "tools/list", params)?;
                    for item in result["tools"]
                        .as_array()
                        .ok_or_else(|| CallError::protocol("missing tool list"))?
                    {
                        let name = item["name"].as_str().unwrap_or_default();
                        if name.starts_with("mcp__")
                            || (!prefix.is_empty() && name.is_empty())
                            || (prefix.is_empty()
                                && !pool::route(&session.settings, &plugin_servers, name)
                                    .0
                                    .is_empty())
                        {
                            return Err(CallError::protocol("reserved MCP tool name"));
                        }
                        let name = format!("{prefix}{name}");
                        if tools.len() >= turns::MAX_TOOLS
                            || !turns::valid_name(&name)
                            || !item["inputSchema"].is_object()
                            || tools.iter().any(|t: &McpTool| t.name == name)
                        {
                            return Err(CallError::protocol("invalid or duplicate tool schema"));
                        }
                        let description = item["description"].as_str().unwrap_or_default();
                        let input_schema = item["inputSchema"].to_string();
                        bytes += name.len() + description.len() + input_schema.len();
                        if bytes > turns::MAX_REQUEST {
                            return Err(CallError::protocol("tool declarations exceed 2 MiB"));
                        }
                        tools.push(McpTool {
                            name,
                            description: description.into(),
                            input_schema,
                        });
                    }
                    match result.get("nextCursor") {
                        None | Some(Value::Null) => return Ok(()),
                        Some(Value::String(next)) if next.is_empty() => return Ok(()),
                        Some(Value::String(next)) => params = json!({"cursor": next}),
                        Some(_) => return Err(CallError::protocol("nextCursor must be a string")),
                    }
                }
                Err(CallError::protocol("too many tool pages"))
            })
            .map_err(|e| sanitize_core_error(e, &session_secrets(session)))?;
    }
    if tools.len() > turns::MAX_TOOLS {
        return Err(invalid("Too many MCP tools"));
    }
    Ok(tools)
}

pub(super) fn call(
    session: &Session,
    name: &str,
    arguments: &str,
    cancel: &AtomicBool,
) -> CoreResult<String> {
    if !turns::valid_name(name) || arguments.len() > stream::MAX_ARGUMENTS {
        return Err(invalid("Invalid MCP tool name or arguments"));
    }
    let args: Value = serde_json::from_str(arguments)
        .map_err(|e| invalid(format!("Invalid tool arguments JSON: {e}")))?;
    if !args.is_object() {
        return Err(invalid("Expected a JSON object for tool arguments"));
    }
    validate(&session.settings, &session.mcp_key)?;
    let plugin_servers = pool::active_plugin_servers(session);
    let (server, name) = pool::route(&session.settings, &plugin_servers, name);
    session
        .clients
        .run(session, server, cancel, |client| {
            if name.starts_with("mcp__") {
                let method = pool::interfaces(&client.capabilities)
                    .into_iter()
                    .find(|(tool, _, _)| *tool == name)
                    .map(|(_, method, _)| method)
                    .ok_or_else(|| CallError::transport(invalid("Unsupported MCP interface")))?;
                return client.send(cancel, method, args).map(|v| v.to_string());
            }
            let result = client.send(
                cancel,
                "tools/call",
                json!({"name": name, "arguments": args}),
            )?;
            if !result["structuredContent"].is_null() {
                return Ok(result["structuredContent"].to_string());
            }
            if !result["content"].is_array() {
                return Err(CallError::protocol("missing tool result content"));
            }
            Ok(result["content"].to_string())
        })
        .map_err(|e| sanitize_core_error(e, &session_secrets(session)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_checks_http_endpoint_rules_and_allows_off_mode() {
        assert!(validate(&AiSettings::default(), "").is_ok());

        let with_header_only = AiSettings {
            mcp_header: "X-Auth".into(),
            ..Default::default()
        };
        assert_eq!(
            validate(&with_header_only, "").unwrap_err().to_string(),
            "invalid input: Missing MCP command or endpoint"
        );

        let malformed = AiSettings {
            mcp_endpoint: "not a url".into(),
            ..Default::default()
        };
        assert!(validate(&malformed, "").is_err());

        let non_local_http = AiSettings {
            mcp_endpoint: "http://example.com/mcp".into(),
            ..Default::default()
        };
        assert_eq!(
            validate(&non_local_http, "").unwrap_err().to_string(),
            "invalid input: Use HTTPS or a loopback endpoint"
        );

        let loopback_http = AiSettings {
            mcp_endpoint: "http://127.0.0.1:8080/mcp".into(),
            ..Default::default()
        };
        assert!(validate(&loopback_http, "").is_ok());

        let remote_https = AiSettings {
            mcp_endpoint: "https://mcp.example.com/v1".into(),
            ..Default::default()
        };
        assert!(validate(&remote_https, "").is_ok());
    }

    #[test]
    fn sanitize_error_text_strips_controls_redacts_secrets_and_preserves_prose() {
        let dirty = "\x1b[31mFailed\x1b[0m\nAuthorization: Bearer top-secret-token https://alice:hunter2@mcp.example.com/v1?token=qsec&mode=1 api_key=abc123 {\"secret\":\"json-sec\",\"ok\":null} 错误: api_key=测试密钥";
        let clean = sanitize_error_text(dirty, &["Bearer explicit-mcp-key", "api-key-val"]);
        assert!(!clean.contains('\x1b'));
        assert!(!clean.contains('\n'));
        assert!(!clean.contains("top-secret-token"));
        assert!(!clean.contains("alice:hunter2"));
        assert!(!clean.contains("qsec"));
        assert!(!clean.contains("abc123"));
        assert!(!clean.contains("json-sec"));
        assert!(!clean.contains("测试密钥"));
        assert!(clean.contains("https://•••@mcp.example.com/v1?token=•••&mode=1"));
        assert!(clean.contains("Authorization: Bearer •••"));

        let prose = "Parameter 'token': expected string; missing api_key in arguments";
        assert_eq!(sanitize_error_text(prose, &[]), prose);

        let huge = format!("Bearer huge-secret {}", "界".repeat(300));
        let capped = sanitize_error_text(&huge, &[]);
        assert!(!capped.contains("huge-secret"));
        assert!(capped.ends_with('…'));
        assert!(capped.chars().count() <= MAX_ERROR_CHARS);
    }

    #[test]
    fn extract_tool_error_detail_reads_text_and_structured_fallback_safely() {
        let obj = json!({
            "isError": true,
            "content": [
                {"type": "text", "text": "Line 1"},
                {"type": "image", "data": "AA=="},
                {"type": "text", "text": "Line 2"}
            ]
        });
        let detail = extract_tool_error_detail(obj.as_object().unwrap())
            .ok()
            .unwrap();
        assert_eq!(detail, "Line 1 Line 2");

        let fallback = json!({
            "isError": true,
            "content": [],
            "structuredContent": {"error": "Permission denied for workspace"}
        });
        let detail = extract_tool_error_detail(fallback.as_object().unwrap())
            .ok()
            .unwrap();
        assert_eq!(detail, "Permission denied for workspace");

        let bad_content = json!({"isError": true, "content": "not-an-array"});
        assert!(extract_tool_error_detail(bad_content.as_object().unwrap()).is_err());

        let bad_text = json!({"isError": true, "content": [{"type": "text", "text": 42}]});
        assert!(extract_tool_error_detail(bad_text.as_object().unwrap()).is_err());
    }
}
