//! Each explicitly initiated operation owns a fresh MCP session. The model
//! key and project context are never forwarded over either transport.
use super::*;
use std::io::{BufRead, BufReader};
use ureq::http::HeaderName;

mod stdio;

const VERSION: &str = "2025-06-18";

pub(super) fn validate(settings: &AiSettings, key: &str) -> CoreResult<()> {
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
        return Ok(());
    }
    if !settings.mcp_args.is_empty()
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
    endpoint: String,
    header: String,
    key: String,
    session: Option<String>,
}

impl Http {
    fn send(&mut self, data: String, id: Option<u32>, cancel: &AtomicBool) -> CoreResult<Value> {
        let endpoint = self.endpoint.clone();
        let header = self.header.clone();
        let key = self.key.clone();
        let session = self.session.clone();
        let (result, next) = transport::exchange(cancel, &mut |_| {}, move |stop, _| {
            let mut post = agent(&endpoint)?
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
                post = post.header("MCP-Protocol-Version", VERSION);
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
                serde_json::from_reader(&mut reader).map_err(invalid)?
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
            let item: Value = serde_json::from_str(&data).map_err(invalid)?;
            if item["id"] == id {
                return Ok(item);
            }
            data.clear();
        }
    }
    Err(invalid("No matching MCP response"))
}

enum Transport {
    Http(Http),
    Stdio(stdio::Pipe),
}

struct Client<'a> {
    transport: Transport,
    cancel: &'a AtomicBool,
}

impl<'a> Client<'a> {
    fn connect(session: &Session, cancel: &'a AtomicBool) -> CoreResult<Self> {
        check(cancel)?;
        if session.credentials.state.mcp == CredentialStatus::Unavailable {
            return Err(invalid("Unlock the MCP credential or enter the key again"));
        }
        let prefs = &session.settings;
        validate(prefs, &session.mcp_key)?;
        let transport = if !prefs.mcp_command.is_empty() {
            Transport::Stdio(stdio::Pipe::open(prefs)?)
        } else if !prefs.mcp_endpoint.is_empty() {
            Transport::Http(Http {
                endpoint: prefs.mcp_endpoint.clone(),
                header: prefs.mcp_header.clone(),
                key: session.mcp_key.clone(),
                session: None,
            })
        } else {
            return Err(invalid("Configure an MCP server"));
        };
        let mut client = Self { transport, cancel };
        let handshake = client.send(
            Some(1),
            "initialize",
            json!({
                "protocolVersion": VERSION,
                "capabilities": {},
                "clientInfo": {"name": "Open-DevEco", "version": env!("CARGO_PKG_VERSION")}
            }),
        )?;
        if handshake["protocolVersion"] != VERSION {
            return Err(invalid("Unsupported MCP protocol version"));
        }
        client.send(None, "notifications/initialized", json!({}))?;
        Ok(client)
    }

    fn send(&mut self, id: Option<u32>, method: &str, params: Value) -> CoreResult<Value> {
        check(self.cancel)?;
        let mut data = json!({"jsonrpc":"2.0","method":method,"params":params});
        if let Some(id) = id {
            data["id"] = id.into()
        }
        let result = match &mut self.transport {
            Transport::Http(http) => http.send(data.to_string(), id, self.cancel)?,
            Transport::Stdio(pipe) => pipe.send(data.to_string(), id, self.cancel)?,
        };
        check(self.cancel)?;
        let Some(id) = id else { return Ok(Value::Null) };
        if result["jsonrpc"] != "2.0"
            || result["id"] != id
            || !result["error"].is_null()
            || !result["result"].is_object()
            || result["result"]["isError"] == true
        {
            return Err(failed("MCP request failed"));
        }
        Ok(result["result"].clone())
    }
}

pub(super) fn tools(session: &Session, cancel: &AtomicBool) -> CoreResult<Vec<McpTool>> {
    let mut client = Client::connect(session, cancel)?;
    let mut tools = Vec::new();
    let mut params = json!({});
    let mut bytes = 0;
    for page in 2..=17 {
        let result = client.send(Some(page), "tools/list", params)?;
        for item in result["tools"]
            .as_array()
            .ok_or_else(|| invalid("Missing tool list"))?
        {
            let name = item["name"].as_str().unwrap_or_default();
            if tools.len() >= turns::MAX_TOOLS
                || !turns::valid_name(name)
                || !item["inputSchema"].is_object()
                || tools.iter().any(|t: &McpTool| t.name == name)
            {
                return Err(invalid("Invalid or duplicate MCP tool"));
            }
            let description = item["description"].as_str().unwrap_or_default();
            let input_schema = item["inputSchema"].to_string();
            bytes += name.len() + description.len() + input_schema.len();
            if bytes > turns::MAX_REQUEST {
                return Err(invalid("MCP tool declarations exceed 2 MiB"));
            }
            tools.push(McpTool {
                name: name.to_owned(),
                description: description.into(),
                input_schema,
            });
        }
        let Some(next) = result["nextCursor"].as_str().filter(|v| !v.is_empty()) else {
            return Ok(tools);
        };
        params = json!({"cursor":next});
    }
    Err(invalid("Too many MCP tool pages"))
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
    let args: Value = serde_json::from_str(arguments).map_err(invalid)?;
    if !args.is_object() {
        return Err(invalid("Expected a JSON object"));
    }
    let result = Client::connect(session, cancel)?.send(
        Some(2),
        "tools/call",
        json!({"name":name,"arguments":args}),
    )?;
    if !result["structuredContent"].is_null() {
        return Ok(result["structuredContent"].to_string());
    }
    if !result["content"].is_array() {
        return Err(invalid("Missing MCP tool result"));
    }
    Ok(result["content"].to_string())
}
