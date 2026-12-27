//! Shared plugin adapter contracts for DAP transports/locators, MCP context
//! servers, AI slash commands, indexed docs providers, and external agent
//! servers (`PluginDapAiProvider`).

use std::{
    collections::BTreeMap,
    net::{IpAddr, SocketAddr, ToSocketAddrs},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::plugin::Catalog;

/// Validate that `(host, port)` resolves exclusively to loopback IP addresses
/// (`127.0.0.0/8` or `::1`) on a non-zero TCP port.
///
/// Rejects `0.0.0.0`, `::`, LAN/WAN IPs, unbracketed ambiguous colons, and
/// non-`localhost` hostnames before attempting any socket connection.
pub fn validate_loopback_host(host: &str, port: u16) -> Result<Vec<SocketAddr>, String> {
    if port == 0 {
        return Err("DAP TCP port must be between 1 and 65535".into());
    }
    let trimmed = host.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        return Err("DAP TCP host must not be empty or contain control characters".into());
    }
    let bare = trimmed
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(trimmed);
    if bare.is_empty() {
        return Err("DAP TCP host must not be empty".into());
    }
    if let Ok(ip) = bare.parse::<IpAddr>() {
        if !ip.is_loopback() {
            return Err(format!(
                "Refusing non-loopback DAP TCP address '{bare}:{port}'; only loopback (127.0.0.1 / ::1) is permitted"
            ));
        }
        return Ok(vec![SocketAddr::new(ip, port)]);
    }
    if !bare.eq_ignore_ascii_case("localhost") {
        return Err(format!(
            "Refusing remote or non-loopback DAP TCP host '{bare}'; only 127.0.0.1, ::1, or localhost is permitted"
        ));
    }
    let addrs: Vec<SocketAddr> = (bare, port)
        .to_socket_addrs()
        .map_err(|e| format!("Failed resolving loopback DAP host '{bare}': {e}"))?
        .collect();
    if addrs.is_empty() {
        return Err(format!("No socket addresses resolved for '{bare}:{port}'"));
    }
    if addrs.iter().any(|addr| !addr.ip().is_loopback()) {
        return Err(format!(
            "Host '{bare}' resolved to a non-loopback address; refusing DAP TCP connection"
        ));
    }
    Ok(addrs)
}

/// Validate a `"host:port"` or `"[ipv6]:port"` endpoint string for strictly
/// loopback DAP TCP communication.
pub fn validate_loopback_socket_str(addr: &str) -> Result<Vec<SocketAddr>, String> {
    let trimmed = addr.trim();
    let (host, port_str) = if let Some(rest) = trimmed.strip_prefix('[') {
        let Some((inner, tail)) = rest.split_once("]:") else {
            return Err(format!("Invalid IPv6 DAP TCP socket address '{trimmed}'"));
        };
        (inner, tail)
    } else {
        let Some((h, p)) = trimmed.rsplit_once(':') else {
            return Err(format!("Invalid DAP TCP socket address '{trimmed}'"));
        };
        if h.contains(':') {
            return Err(format!(
                "IPv6 DAP TCP socket address must use brackets: '{trimmed}'"
            ));
        }
        (h, p)
    };
    let port: u16 = port_str
        .parse()
        .map_err(|_| format!("Invalid DAP TCP port in '{trimmed}'"))?;
    validate_loopback_host(host, port)
}

/// Optional TCP connection template passed to Zed `get-dap-binary`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginTcpArgumentsTemplate {
    pub port: Option<u16>,
    pub host: Option<IpAddr>,
    pub timeout_ms: Option<u64>,
}

/// Concrete TCP transport arguments returned by `get-dap-binary`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginTcpArguments {
    pub port: u16,
    pub host: IpAddr,
    pub timeout_ms: Option<u64>,
}

/// DAP `startDebugging` request kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PluginDebugStartRequest {
    Launch,
    Attach,
}

/// Normalized launch/attach payload produced by Zed locators or generic configs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PluginDebugRequest {
    Launch {
        program: String,
        cwd: Option<String>,
        args: Vec<String>,
        envs: BTreeMap<String, String>,
    },
    Attach {
        process_id: Option<u32>,
    },
}

/// Generic debug configuration sent to `dap-config-to-scenario`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginDebugConfig {
    pub label: String,
    pub adapter: String,
    pub request: PluginDebugRequest,
    pub stop_on_entry: Option<bool>,
}

/// Build task template passed to / returned from Zed DAP locators.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginTaskTemplate {
    pub label: String,
    pub command: String,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub cwd: Option<String>,
}

/// Build step reference inside a [`PluginDebugScenario`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PluginBuildTaskDefinition {
    ByName(String),
    Template {
        locator_name: Option<String>,
        template: PluginTaskTemplate,
    },
}

/// Concrete debug scenario produced by `dap-config-to-scenario` or
/// `dap-locator-create-scenario`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginDebugScenario {
    pub plugin_id: String,
    pub label: String,
    pub adapter: String,
    pub build: Option<PluginBuildTaskDefinition>,
    pub config: String,
    pub tcp_connection: Option<PluginTcpArgumentsTemplate>,
}

/// Input task definition forwarded to `get-dap-binary`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginDebugTaskDefinition {
    pub label: String,
    pub adapter: String,
    pub config: String,
    pub tcp_connection: Option<PluginTcpArgumentsTemplate>,
}

/// Start debugging request arguments embedded in [`PluginDebugAdapterBinary`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginStartDebuggingArguments {
    pub configuration: String,
    pub request: PluginDebugStartRequest,
}

/// Resolved debug adapter launch description returned by a plugin provider.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginDebugAdapterBinary {
    pub command: Option<String>,
    pub arguments: Vec<String>,
    pub envs: BTreeMap<String, String>,
    pub cwd: Option<String>,
    pub connection: Option<PluginTcpArguments>,
    pub request_args: PluginStartDebuggingArguments,
}

/// Declared debug adapter contributed by an enabled extension.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginDebugAdapterSpec {
    pub plugin_id: String,
    pub adapter_name: String,
    pub schema_path: Option<String>,
}

/// Declared debug locator contributed by an enabled extension.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginDebugLocatorSpec {
    pub plugin_id: String,
    pub locator_name: String,
}

/// Request parameters used to start a plugin-resolved DAP session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginDebugLaunchRequest {
    pub plugin_id: String,
    pub adapter_name: String,
    pub label: String,
    pub config: String,
    pub tcp_connection: Option<PluginTcpArgumentsTemplate>,
    pub user_installed_path: Option<String>,
}

/// Declared MCP context server contributed by an enabled extension.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginContextServerSpec {
    pub plugin_id: String,
    pub server_name: String,
}

/// Command resolved by `context-server-command`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginContextServerCommand {
    pub command: String,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
}

/// Configuration metadata returned by `context-server-configuration`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginContextServerConfiguration {
    pub installation_instructions: String,
    pub settings_schema: String,
    pub default_settings: String,
}

/// Persisted user consent record for spawning a plugin MCP context server.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PluginContextServerTrust {
    pub plugin_id: String,
    pub server_name: String,
    pub trusted: bool,
}

/// Runtime view of a discovered plugin context server for AI Assistant / MCP UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginContextServerState {
    pub plugin_id: String,
    pub server_name: String,
    pub pool_key: String,
    pub installation_instructions: String,
    pub settings_schema: String,
    pub default_settings: String,
    pub trusted: bool,
    pub connected: bool,
}

/// Declared AI slash command contributed by an enabled extension.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginSlashCommandSpec {
    pub plugin_id: String,
    pub name: String,
    pub description: String,
    pub tooltip_text: String,
    pub requires_argument: bool,
}

/// Argument completion item returned by `complete-slash-command-argument`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginSlashCommandCompletion {
    pub label: String,
    pub new_text: String,
    pub run_command: bool,
}

/// Named output section inside a [`PluginSlashCommandOutput`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginSlashCommandSection {
    pub start: u32,
    pub end: u32,
    pub label: String,
}

/// Structured output returned by `run-slash-command`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginSlashCommandOutput {
    pub text: String,
    pub sections: Vec<PluginSlashCommandSection>,
}

/// Declared indexed docs provider contributed by an enabled extension.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginIndexedDocsProviderSpec {
    pub plugin_id: String,
    pub provider_name: String,
}

/// Declared external coding agent server resolved for the host OS/Arch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginAgentServerSpec {
    pub plugin_id: String,
    pub server_id: String,
    pub display_name: String,
    pub icon: Option<String>,
    pub default_mode: Option<String>,
    pub favorite_models: Vec<String>,
    pub target_key: Option<String>,
    pub target_supported: bool,
    pub archive_url: Option<String>,
    pub sha256: Option<String>,
    pub command: Option<String>,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
}

/// Verified launch specification for starting a trusted external agent server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginAgentServerLaunch {
    pub command: String,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub workdir: PathBuf,
    pub default_mode: Option<String>,
    pub favorite_models: Vec<String>,
}

/// Runtime status of an external agent server tracked by the AI service.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginAgentServerStatus {
    pub plugin_id: String,
    pub server_id: String,
    pub display_name: String,
    pub running: bool,
    pub installed: bool,
    pub target_supported: bool,
    pub detail: String,
}

/// Abstract host bridge allowing `open-deveco-dap` and `open-deveco-ai` to
/// invoke plugin-provided DAP, MCP context-server, slash-command, indexed-docs,
/// and agent-server extensions without depending directly on `open-deveco-plugin`.
pub trait PluginDapAiProvider: Send + Sync {
    fn debug_adapters(&self, _catalog: &Catalog) -> Vec<PluginDebugAdapterSpec> {
        Vec::new()
    }

    fn debug_adapter_schema(
        &self,
        _plugin_id: &str,
        _adapter_name: &str,
    ) -> Result<Option<Value>, String> {
        Ok(None)
    }

    fn debug_locators(&self, _catalog: &Catalog) -> Vec<PluginDebugLocatorSpec> {
        Vec::new()
    }

    fn get_dap_binary(
        &self,
        plugin_id: &str,
        adapter_name: &str,
        _config: &PluginDebugTaskDefinition,
        _user_installed_path: Option<&str>,
        _workspace_root: &Path,
    ) -> Result<PluginDebugAdapterBinary, String> {
        Err(format!(
            "No plugin DAP provider available for '{plugin_id}/{adapter_name}'"
        ))
    }

    fn dap_request_kind(
        &self,
        plugin_id: &str,
        adapter_name: &str,
        _config: &str,
    ) -> Result<PluginDebugStartRequest, String> {
        Err(format!(
            "No plugin DAP provider available for '{plugin_id}/{adapter_name}'"
        ))
    }

    fn dap_config_to_scenario(
        &self,
        plugin_id: &str,
        config: &PluginDebugConfig,
    ) -> Result<PluginDebugScenario, String> {
        Err(format!(
            "No plugin DAP provider available for '{plugin_id}/{}'",
            config.adapter
        ))
    }

    fn dap_locator_create_scenario(
        &self,
        _plugin_id: &str,
        _locator_name: &str,
        _build_config_template: &PluginTaskTemplate,
        _resolved_label: &str,
        _debug_adapter_name: &str,
    ) -> Result<Option<PluginDebugScenario>, String> {
        Ok(None)
    }

    fn run_dap_locator(
        &self,
        plugin_id: &str,
        locator_name: &str,
        _config: &PluginTaskTemplate,
    ) -> Result<PluginDebugRequest, String> {
        Err(format!(
            "No plugin DAP locator available for '{plugin_id}/{locator_name}'"
        ))
    }

    fn context_servers(&self, _catalog: &Catalog) -> Vec<PluginContextServerSpec> {
        Vec::new()
    }

    fn context_server_command(
        &self,
        plugin_id: &str,
        server_name: &str,
        _workspace_root: Option<&Path>,
    ) -> Result<PluginContextServerCommand, String> {
        Err(format!(
            "No plugin context server provider for '{plugin_id}/{server_name}'"
        ))
    }

    fn context_server_configuration(
        &self,
        _plugin_id: &str,
        _server_name: &str,
        _workspace_root: Option<&Path>,
    ) -> Result<Option<PluginContextServerConfiguration>, String> {
        Ok(None)
    }

    fn slash_commands(&self, _catalog: &Catalog) -> Vec<PluginSlashCommandSpec> {
        Vec::new()
    }

    fn complete_slash_command_argument(
        &self,
        _plugin_id: &str,
        _command: &PluginSlashCommandSpec,
        _args: &[String],
    ) -> Result<Vec<PluginSlashCommandCompletion>, String> {
        Ok(Vec::new())
    }

    fn run_slash_command(
        &self,
        plugin_id: &str,
        command: &PluginSlashCommandSpec,
        _args: &[String],
        _workspace_root: Option<&Path>,
    ) -> Result<PluginSlashCommandOutput, String> {
        Err(format!(
            "No plugin slash command provider for '{plugin_id}/{}'",
            command.name
        ))
    }

    fn indexed_docs_providers(&self, _catalog: &Catalog) -> Vec<PluginIndexedDocsProviderSpec> {
        Vec::new()
    }

    fn suggest_docs_packages(
        &self,
        _plugin_id: &str,
        _provider_name: &str,
    ) -> Result<Vec<String>, String> {
        Ok(Vec::new())
    }

    fn index_docs(
        &self,
        plugin_id: &str,
        provider_name: &str,
        _package_name: &str,
    ) -> Result<BTreeMap<String, String>, String> {
        Err(format!(
            "No plugin indexed docs provider for '{plugin_id}/{provider_name}'"
        ))
    }

    fn agent_servers(&self, _catalog: &Catalog) -> Vec<PluginAgentServerSpec> {
        Vec::new()
    }

    fn resolve_agent_server(
        &self,
        plugin_id: &str,
        server_id: &str,
        _allow_download: bool,
    ) -> Result<PluginAgentServerLaunch, String> {
        Err(format!(
            "No plugin agent server resolver for '{plugin_id}/{server_id}'"
        ))
    }
}

/// Default no-op provider used when no plugin host is wired.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoPluginDapAiProvider;

impl PluginDapAiProvider for NoPluginDapAiProvider {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loopback_validation_accepts_only_loopback_endpoints() {
        assert!(validate_loopback_host("127.0.0.1", 4711).is_ok());
        assert!(validate_loopback_host("::1", 4711).is_ok());
        assert!(validate_loopback_host("[::1]", 4711).is_ok());
        assert!(validate_loopback_socket_str("127.0.0.1:4711").is_ok());
        assert!(validate_loopback_socket_str("[::1]:4711").is_ok());
        if let Ok(addrs) = validate_loopback_host("localhost", 4711) {
            assert!(addrs.iter().all(|a| a.ip().is_loopback()));
        }

        for (host, port) in [
            ("127.0.0.1", 0),
            ("0.0.0.0", 4711),
            ("::", 4711),
            ("192.168.1.25", 4711),
            ("10.0.0.1", 4711),
            ("::ffff:192.168.1.25", 4711),
            ("example.com", 4711),
            ("", 4711),
        ] {
            assert!(
                validate_loopback_host(host, port).is_err(),
                "expected rejection for {host}:{port}"
            );
        }
        for raw in ["0.0.0.0:4711", "::1:4711", "evil.test:4711", "127.0.0.1:0"] {
            assert!(
                validate_loopback_socket_str(raw).is_err(),
                "expected rejection for {raw}"
            );
        }
    }

    #[test]
    fn no_plugin_provider_defaults_are_safe() {
        let p = NoPluginDapAiProvider;
        let catalog = Catalog::default();
        assert!(p.debug_adapters(&catalog).is_empty());
        assert!(p.debug_locators(&catalog).is_empty());
        assert!(p.context_servers(&catalog).is_empty());
        assert!(p.slash_commands(&catalog).is_empty());
        assert!(p.indexed_docs_providers(&catalog).is_empty());
        assert!(p.agent_servers(&catalog).is_empty());
    }
}
