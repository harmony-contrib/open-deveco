//! Streamable HTTP, one explicitly initiated operation per session.
//! No provider credentials or project context are passed to a tool.
use super::*;
const VERSION: &str = "2025-06-18";

struct Client<'a> {
    agent: ureq::Agent,
    endpoint: &'a str,
    cancel: &'a AtomicBool,
    session: Option<String>,
}

impl<'a> Client<'a> {
    fn connect(endpoint: &'a str, cancel: &'a AtomicBool) -> CoreResult<Self> {
        let mut client = Self {
            agent: agent(endpoint)?,
            endpoint,
            cancel,
            session: None,
        };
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
        let mut post = self
            .agent
            .post(self.endpoint)
            .header("Content-Type", "application/json")
            .header("Accept", "application/json, text/event-stream");
        if let Some(id) = id {
            data["id"] = id.into()
        }
        if id != Some(1) {
            post = post.header("MCP-Protocol-Version", VERSION);
        }
        if let Some(key) = &self.session {
            post = post.header("Mcp-Session-Id", key);
        }
        let response = post.send(data.to_string().as_bytes()).map_err(failed)?;
        if !response.status().is_success() {
            return Err(failed(response.status()));
        }
        let Some(id) = id else { return Ok(Value::Null) };
        if id == 1 {
            self.session = response
                .headers()
                .get("Mcp-Session-Id")
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned);
        }
        let sse = response
            .headers()
            .get("Content-Type")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|s| s.starts_with("text/event-stream"));
        let reader = response.into_body().into_reader().take(MAX_REPLY + 1);
        let result = if sse {
            use std::io::BufRead;
            let mut result = None;
            for line in std::io::BufReader::new(reader).lines() {
                check(self.cancel)?;
                if let Some(s) = line.map_err(failed)?.strip_prefix("data:") {
                    let item: Value = serde_json::from_str(s).map_err(invalid)?;
                    if item["id"] == id {
                        result = Some(item);
                        break;
                    }
                }
            }
            result.ok_or_else(|| invalid("No matching MCP response"))?
        } else {
            serde_json::from_reader(reader).map_err(invalid)?
        };
        check(self.cancel)?;
        if result["jsonrpc"] != "2.0"
            || result["id"] != id
            || !result["error"].is_null()
            || result["result"]["isError"] == true
        {
            return Err(failed("MCP request failed"));
        }
        Ok(result["result"].clone())
    }
}

pub(super) fn tools(endpoint: &str, cancel: &AtomicBool) -> CoreResult<Vec<McpTool>> {
    let result = Client::connect(endpoint, cancel)?.send(Some(2), "tools/list", json!({}))?;
    result["tools"]
        .as_array()
        .ok_or_else(|| invalid("Missing tool list"))?
        .iter()
        .map(|item| {
            Ok(McpTool {
                name: item["name"]
                    .as_str()
                    .ok_or_else(|| invalid("Invalid tool name"))?
                    .into(),
                description: item["description"].as_str().unwrap_or_default().into(),
                input_schema: item["inputSchema"].to_string(),
            })
        })
        .collect()
}
pub(super) fn call(
    endpoint: &str,
    name: &str,
    arguments: &str,
    cancel: &AtomicBool,
) -> CoreResult<String> {
    let args: Value = serde_json::from_str(arguments).map_err(invalid)?;
    if !args.is_object() {
        return Err(invalid("Expected a JSON object"));
    }
    let result = Client::connect(endpoint, cancel)?.send(
        Some(2),
        "tools/call",
        json!({"name":name,"arguments":args}),
    )?;
    Ok(result["content"].to_string())
}
