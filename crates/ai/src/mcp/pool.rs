//! Isolate credentials, request IDs and cancellation per configured server.
//! An interrupted request is never replayed. Only a subsequent explicit
//! operation may open another transport.
use super::*;
use std::{
    collections::{BTreeMap, HashSet},
    sync::{Arc, Mutex},
};

type Connection = Arc<Mutex<Option<Client>>>;
#[derive(Default)]
pub(crate) struct Pool(Mutex<BTreeMap<String, Connection>>);

fn config(server: &McpServer) -> AiSettings {
    AiSettings {
        mcp_endpoint: server.endpoint.clone(),
        mcp_command: server.command.clone(),
        mcp_args: server.args.clone(),
        mcp_env: server.env.clone(),
        ..Default::default()
    }
}
pub(super) fn validate_servers(settings: &AiSettings) -> CoreResult<()> {
    let mut names = HashSet::new();
    if settings.mcp_servers.len() > 8 {
        return Err(invalid("Too many MCP servers"));
    }
    for server in &settings.mcp_servers {
        if !turns::valid_name(&server.name)
            || server.name.len() > 32
            || server.name.contains("__")
            || server.name.ends_with('_')
            || server.name == "mcp"
            || !names.insert(&server.name)
            || (server.command.is_empty() && server.endpoint.is_empty())
        {
            return Err(invalid("Invalid or duplicate MCP server"));
        }
        validate(&config(server), "")?;
    }
    Ok(())
}

pub(super) fn servers(settings: &AiSettings) -> impl Iterator<Item = &str> {
    (!settings.mcp_endpoint.is_empty() || !settings.mcp_command.is_empty())
        .then_some("")
        .into_iter()
        .chain(settings.mcp_servers.iter().map(|s| s.name.as_str()))
}

pub(super) fn route<'a>(settings: &AiSettings, name: &'a str) -> (&'a str, &'a str) {
    name.split_once("__")
        .filter(|(server, _)| settings.mcp_servers.iter().any(|s| s.name == *server))
        .unwrap_or(("", name))
}

impl Pool {
    pub(super) fn run<T>(
        &self,
        session: &Session,
        name: &str,
        cancel: &AtomicBool,
        op: impl FnOnce(&mut Client) -> Result<T, CallError>,
    ) -> CoreResult<T> {
        check(cancel)?;
        let slot = self
            .0
            .lock()
            .map_err(|_| failed("MCP pool unavailable"))?
            .entry(name.into())
            .or_default()
            .clone();
        let mut guard = slot.try_lock().map_err(|_| failed("MCP server busy"))?;
        if guard.is_none() {
            let secrets = session_secrets(session);
            let client = if name.is_empty() {
                if session.credentials.state.mcp == CredentialStatus::Unavailable {
                    return Err(invalid("Unlock the MCP credential or enter the key again"));
                }
                Client::connect(&session.settings, &session.mcp_key, &secrets, cancel)?
            } else {
                let server = session
                    .settings
                    .mcp_servers
                    .iter()
                    .find(|s| s.name == name)
                    .ok_or_else(|| invalid("Unknown MCP server"))?;
                Client::connect(&config(server), "", &secrets, cancel)?
            };
            *guard = Some(client);
        }
        match op(guard.as_mut().expect("connected")) {
            Ok(value) => Ok(value),
            Err(err) => {
                // Keep healthy connections alive for application/RPC rejections;
                // drop the connection only on transport or protocol framing errors.
                if !err.keep_connection {
                    guard.take();
                }
                Err(err.error)
            }
        }
    }
}

// Resource and prompt requests use the same explicit approval surface as
// tools. They are never fetched merely by listing a server's declarations.
pub(super) fn interfaces(capabilities: &Value) -> Vec<(&'static str, &'static str, Value)> {
    let mut entries = Vec::new();
    let list = json!({"type":"object","properties":{"cursor":{"type":"string"}}});
    if capabilities["resources"].is_object() {
        entries.push(("mcp__resources_list", "resources/list", list.clone()));
        entries.push((
            "mcp__templates_list",
            "resources/templates/list",
            list.clone(),
        ));
        entries.push((
            "mcp__resources_read",
            "resources/read",
            json!({"type":"object","properties":{"uri":{"type":"string"}},"required":["uri"]}),
        ));
    }
    if capabilities["prompts"].is_object() {
        entries.push(("mcp__prompts_list", "prompts/list", list));
        entries.push(("mcp__prompts_get","prompts/get",json!({"type":"object","properties":{"name":{"type":"string"},"arguments":{"type":"object"}},"required":["name"]})));
    }
    entries
}
