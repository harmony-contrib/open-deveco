//! Isolate credentials, request IDs and cancellation per configured server.
//! An interrupted request is never replayed. Only a subsequent explicit
//! operation may open another transport.
use super::*;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    sync::{Arc, Mutex},
};

type Connection = Arc<Mutex<Option<Client>>>;
#[derive(Default)]
pub(crate) struct Pool(Mutex<BTreeMap<String, Connection>>);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ResolvedPluginServer {
    pub plugin_id: String,
    pub server_name: String,
    pub pool_key: String,
}

fn slug_part(raw: &str, max_len: usize) -> String {
    let mut out = String::with_capacity(raw.len().min(max_len));
    let mut prev_underscore = false;
    for b in raw.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.') {
            out.push(b as char);
            prev_underscore = false;
        } else if !prev_underscore && !out.is_empty() {
            out.push('_');
            prev_underscore = true;
        }
        if out.len() >= max_len {
            break;
        }
    }
    while out.ends_with('_') {
        out.pop();
    }
    if out.is_empty() {
        out.push_str("ext");
    }
    out
}

pub(crate) fn plugin_pool_key(plugin_id: &str, server_name: &str) -> String {
    let mut hash = Sha256::new();
    hash.update(plugin_id.as_bytes());
    hash.update([0]);
    hash.update(server_name.as_bytes());
    let digest = hash.finalize();
    let tag = format!(
        "{:02x}{:02x}{:02x}{:02x}",
        digest[0], digest[1], digest[2], digest[3]
    );
    let p = slug_part(plugin_id, 20);
    let s = slug_part(server_name, 20);
    // Single underscores guarantee no accidental `__` routing separator inside the key.
    format!("zed_{p}_{s}_{tag}")
}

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

pub(crate) fn servers(settings: &AiSettings) -> impl Iterator<Item = &str> {
    (!settings.mcp_endpoint.is_empty() || !settings.mcp_command.is_empty())
        .then_some("")
        .into_iter()
        .chain(settings.mcp_servers.iter().map(|s| s.name.as_str()))
}

pub(crate) fn active_plugin_servers(session: &Session) -> Vec<ResolvedPluginServer> {
    if session.sandboxed {
        return Vec::new();
    }
    let Some(bridge) = &session.plugin_bridge else {
        return Vec::new();
    };
    let catalog = bridge.plugins.catalog();
    let specs = bridge.provider.context_servers(&catalog);
    let mut out = Vec::new();
    for spec in specs {
        let enabled = catalog
            .plugins
            .iter()
            .any(|p| p.id == spec.plugin_id && p.enabled);
        let trusted = session.settings.trusted_plugin_mcp.iter().any(|t| {
            t.plugin_id == spec.plugin_id && t.server_name == spec.server_name && t.trusted
        });
        if !enabled || !trusted {
            continue;
        }
        let pool_key = plugin_pool_key(&spec.plugin_id, &spec.server_name);
        out.push(ResolvedPluginServer {
            plugin_id: spec.plugin_id,
            server_name: spec.server_name,
            pool_key,
        });
    }
    out
}

pub(super) fn route<'a>(
    settings: &AiSettings,
    plugin_servers: &[ResolvedPluginServer],
    name: &'a str,
) -> (&'a str, &'a str) {
    if let Some((server, tool)) = name.split_once("__")
        && (settings.mcp_servers.iter().any(|s| s.name == server)
            || plugin_servers.iter().any(|p| p.pool_key == server))
    {
        return (server, tool);
    }
    ("", name)
}

impl Pool {
    pub(crate) fn evict(&self, key: &str) {
        if let Ok(mut map) = self.0.lock()
            && let Some(slot) = map.remove(key)
            && let Ok(mut guard) = slot.try_lock()
        {
            guard.take();
        }
    }

    pub(crate) fn retain_only(&self, allowed: &HashSet<String>) {
        let mut evicted = Vec::new();
        if let Ok(mut map) = self.0.lock() {
            let stale: Vec<String> = map
                .keys()
                .filter(|k| !allowed.contains(k.as_str()))
                .cloned()
                .collect();
            for key in stale {
                if let Some(slot) = map.remove(&key) {
                    evicted.push(slot);
                }
            }
        }
        for slot in evicted {
            if let Ok(mut guard) = slot.try_lock() {
                guard.take();
            }
        }
    }

    pub(crate) fn has_live(&self, key: &str) -> bool {
        self.0
            .lock()
            .ok()
            .and_then(|map| map.get(key).cloned())
            .is_some_and(|slot| slot.try_lock().is_ok_and(|g| g.is_some()))
    }

    pub(super) fn run<T>(
        &self,
        session: &Session,
        name: &str,
        cancel: &AtomicBool,
        op: impl FnOnce(&mut Client) -> Result<T, CallError>,
    ) -> CoreResult<T> {
        check(cancel)?;
        let active_plugins = active_plugin_servers(session);
        let plugin_entry = active_plugins.iter().find(|p| p.pool_key == name);
        let is_static =
            name.is_empty() || session.settings.mcp_servers.iter().any(|s| s.name == name);
        if !is_static && plugin_entry.is_none() {
            self.evict(name);
            return Err(invalid("MCP server is disabled or requires user trust"));
        }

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
            let client = if let Some(plugin) = plugin_entry {
                let bridge = session
                    .plugin_bridge
                    .as_ref()
                    .ok_or_else(|| invalid("Plugin context provider unavailable"))?;
                let resolved = bridge
                    .provider
                    .context_server_command(&plugin.plugin_id, &plugin.server_name, None)
                    .map_err(failed)?;
                Client::connect_plugin_stdio(&resolved, &secrets, cancel)?
            } else if name.is_empty() {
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
