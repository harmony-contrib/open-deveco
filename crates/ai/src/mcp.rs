//! Connections belong to one immutable settings snapshot. The model
//! key and project context are never forwarded over either transport.
use super::*;
use std::io::{BufRead, BufReader};
use ureq::http::HeaderName;

mod pool;
mod stdio;
pub(super) use pool::Pool;

const VERSION: &str = "2025-11-25";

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

struct Client {
    transport: Transport,
    next_id: u32,
    capabilities: Value,
}

impl Client {
    fn connect(prefs: &AiSettings, key: &str, cancel: &AtomicBool) -> CoreResult<Self> {
        check(cancel)?;
        let transport = if !prefs.mcp_command.is_empty() {
            Transport::Stdio(stdio::Pipe::open(prefs)?)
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
        let mut client = Self {
            transport,
            next_id: 1,
            capabilities: Value::Null,
        };
        let handshake = client.send(
            cancel,
            "initialize",
            json!({
                "protocolVersion": VERSION,
                "capabilities": {},
                "clientInfo": {"name": "Open-DevEco", "version": env!("CARGO_PKG_VERSION")}
            }),
        )?;
        let Some(version @ (VERSION | "2025-06-18" | "2025-03-26" | "2024-11-05")) =
            handshake["protocolVersion"].as_str()
        else {
            return Err(invalid("Unsupported MCP protocol version"));
        };
        if let Transport::Http(http) = &mut client.transport {
            http.version = version.to_owned();
        }
        client.capabilities = handshake["capabilities"].clone();
        client.send(cancel, "notifications/initialized", json!({}))?;
        Ok(client)
    }

    fn send(&mut self, cancel: &AtomicBool, method: &str, params: Value) -> CoreResult<Value> {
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
        let result = match &mut self.transport {
            Transport::Http(http) => http.send(data.to_string(), id, cancel)?,
            Transport::Stdio(pipe) => pipe.send(data.to_string(), id, cancel)?,
        };
        check(cancel)?;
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
    validate(&session.settings, &session.mcp_key)?;
    if session.credentials.state.mcp == CredentialStatus::Unavailable {
        return Err(invalid("Unlock the MCP credential or enter the key again"));
    }
    if pool::servers(&session.settings).next().is_none() {
        return Err(invalid("Configure an MCP server"));
    }
    let mut tools = Vec::new();
    let mut bytes = 0;
    for server in pool::servers(&session.settings) {
        let prefix = if server.is_empty() {
            String::new()
        } else {
            format!("{server}__")
        };
        session.clients.run(session, server, cancel, |client| {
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
                    .ok_or_else(|| invalid("Missing tool list"))?
                {
                    let name = item["name"].as_str().unwrap_or_default();
                    if name.starts_with("mcp__")
                        || (!prefix.is_empty() && name.is_empty())
                        || (prefix.is_empty() && !pool::route(&session.settings, name).0.is_empty())
                    {
                        return Err(invalid("Reserved MCP tool name"));
                    }
                    let name = format!("{prefix}{name}");
                    if tools.len() >= turns::MAX_TOOLS
                        || !turns::valid_name(&name)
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
                        name,
                        description: description.into(),
                        input_schema,
                    });
                }
                let Some(next) = result["nextCursor"].as_str().filter(|v| !v.is_empty()) else {
                    return Ok(());
                };
                params = json!({"cursor":next});
            }
            Err(invalid("Too many MCP tool pages"))
        })?;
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
    let args: Value = serde_json::from_str(arguments).map_err(invalid)?;
    if !args.is_object() {
        return Err(invalid("Expected a JSON object"));
    }
    validate(&session.settings, &session.mcp_key)?;
    let (server, name) = pool::route(&session.settings, name);
    let result = session.clients.run(session, server, cancel, |client| {
        if name.starts_with("mcp__") {
            let method = pool::interfaces(&client.capabilities)
                .into_iter()
                .find(|(tool, _, _)| *tool == name)
                .map(|(_, method, _)| method)
                .ok_or_else(|| invalid("Unsupported MCP interface"))?;
            return client.send(cancel, method, args);
        }
        client.send(cancel, "tools/call", json!({"name":name,"arguments":args}))
    })?;
    if name.starts_with("mcp__") {
        return Ok(result.to_string());
    }
    if !result["structuredContent"].is_null() {
        return Ok(result["structuredContent"].to_string());
    }
    if !result["content"].is_array() {
        return Err(invalid("Missing MCP tool result"));
    }
    Ok(result["content"].to_string())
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
}
