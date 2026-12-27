//! `PluginDapAiProvider` implementation exposing Zed Debug Adapters/Locators,
//! Context Servers, Slash Commands, Indexed Docs Providers, and Agent Servers
//! over the shared `open-deveco-core` trait boundary.

use std::{
    collections::BTreeMap,
    fs,
    io::Read,
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    path::{Component, Path, PathBuf},
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};

use open_deveco_core::{
    PluginAgentServerLaunch, PluginAgentServerSpec, PluginBuildTaskDefinition,
    PluginContextServerCommand, PluginContextServerConfiguration, PluginContextServerSpec,
    PluginDapAiProvider, PluginDebugAdapterBinary, PluginDebugAdapterSpec, PluginDebugConfig,
    PluginDebugLocatorSpec, PluginDebugRequest, PluginDebugScenario, PluginDebugStartRequest,
    PluginDebugTaskDefinition, PluginIndexedDocsProviderSpec, PluginSlashCommandCompletion,
    PluginSlashCommandOutput, PluginSlashCommandSection, PluginSlashCommandSpec,
    PluginStartDebuggingArguments, PluginTaskTemplate, PluginTcpArguments,
    PluginTcpArgumentsTemplate,
    plugin::{
        Catalog, ZedAgentServerManifest, ZedAgentServerTarget, ZedContextServerManifest,
        ZedDebugAdapterManifest, ZedDebugLocatorManifest, ZedIndexedDocsProviderManifest,
        ZedSlashCommandManifest,
    },
    validate_loopback_host,
};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::{
    PluginHost,
    zed_runtime::{
        ZedApiVersion, ZedArchitecture, ZedBuildTaskDefinition, ZedCapabilityKind,
        ZedCapabilityRequest, ZedContextServerConfig, ZedDebugAdapterBinary, ZedDebugConfig,
        ZedDebugRequest, ZedDebugScenario, ZedDebugStartRequest, ZedDebugTaskDefinition,
        ZedDownloadedFileType, ZedIpAddress, ZedOs, ZedProjectSnapshot, ZedSlashCommand,
        ZedSlashCommandOutput, ZedTaskTemplate, ZedTcpArguments, ZedTcpArgumentsTemplate,
        ZedWorktreeSnapshot,
        capabilities::authorize,
        host::detect_host_platform,
        http::download_bytes,
        sandbox::{
            ensure_workdir, normalize_sandbox_rel, open_dir_checked, prune_sandbox_entries,
            resolve_command_binary, resolve_sandbox_command_binary, workdir_path,
        },
    },
};

const MAX_SCHEMA_BYTES: u64 = 1 << 20;

fn enabled_zed_extension_id(
    snapshot: &crate::registry::Registry,
    plugin_id: &str,
) -> Result<(), String> {
    if !snapshot
        .catalog
        .plugins
        .iter()
        .any(|p| p.id == plugin_id && p.enabled)
    {
        return Err(format!(
            "Plugin '{plugin_id}' is missing, disabled, or not approved in the active workspace"
        ));
    }
    let entry = snapshot
        .entries
        .get(plugin_id)
        .ok_or_else(|| format!("Unknown plugin '{plugin_id}'"))?;
    let pkg = entry.package.as_ref().map_err(Clone::clone)?;
    if pkg.manifest.format != crate::api::PackageFormat::Zed {
        return Err(format!("Plugin '{plugin_id}' is not a Zed extension"));
    }
    Ok(())
}

fn zed_capabilities_map<T: serde::de::DeserializeOwned>(
    catalog: &Catalog,
    table_key: &str,
) -> Vec<(String, BTreeMap<String, T>)> {
    let mut out = Vec::new();
    for ext in &catalog.extensions {
        if ext.point != "zed.capabilities"
            || !catalog
                .plugins
                .iter()
                .any(|p| p.id == ext.plugin_id && p.enabled)
        {
            continue;
        }
        let Some(raw) = ext.config.get(table_key) else {
            continue;
        };
        if let Ok(map) = serde_json::from_value::<BTreeMap<String, T>>(raw.clone()) {
            out.push((ext.plugin_id.clone(), map));
        }
    }
    out
}

fn resolve_contained_plugin_file(root: &Path, rel: &str) -> Result<PathBuf, String> {
    if rel.is_empty()
        || rel.len() > 1024
        || rel.starts_with(['/', '\\'])
        || rel.contains(['\0', '\\', ':'])
        || rel.chars().any(char::is_control)
    {
        return Err(format!("Unsafe plugin schema path '{rel}'"));
    }
    let canonical_root = fs::canonicalize(root)
        .map_err(|e| format!("Failed resolving installed plugin directory: {e}"))?;
    let mut candidate = canonical_root.clone();
    for comp in Path::new(rel).components() {
        match comp {
            Component::CurDir => {}
            Component::Normal(seg) => {
                candidate.push(seg);
                let meta = fs::symlink_metadata(&candidate).map_err(|e| {
                    format!("Schema file path error '{}': {}", candidate.display(), e)
                })?;
                if meta.file_type().is_symlink() {
                    return Err(format!("Refusing symlink inside schema_path '{rel}'"));
                }
            }
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(format!("Schema path escapes plugin directory: '{rel}'"));
            }
        }
    }
    let canonical_file = fs::canonicalize(&candidate)
        .map_err(|e| format!("Failed resolving schema_path '{rel}': {e}"))?;
    if !canonical_file.starts_with(&canonical_root) {
        return Err(format!("Schema path escapes plugin directory: '{rel}'"));
    }
    let meta = fs::metadata(&canonical_file)
        .map_err(|e| format!("Failed inspecting schema_path '{rel}': {e}"))?;
    if !meta.is_file() || meta.len() > MAX_SCHEMA_BYTES {
        return Err(format!(
            "Debug adapter schema '{rel}' must be a regular file <= 1 MiB"
        ));
    }
    Ok(canonical_file)
}

fn to_ip_addr(ip: ZedIpAddress) -> IpAddr {
    match ip {
        ZedIpAddress::V4(o) => IpAddr::V4(Ipv4Addr::from(o)),
        ZedIpAddress::V6(s) => IpAddr::V6(Ipv6Addr::from(s)),
    }
}

fn to_zed_tcp_template(t: &PluginTcpArgumentsTemplate) -> ZedTcpArgumentsTemplate {
    ZedTcpArgumentsTemplate {
        port: t.port,
        host: t.host.map(ZedIpAddress::from),
        timeout: t.timeout_ms,
    }
}

fn from_zed_tcp_template(t: ZedTcpArgumentsTemplate) -> PluginTcpArgumentsTemplate {
    PluginTcpArgumentsTemplate {
        port: t.port,
        host: t.host.map(to_ip_addr),
        timeout_ms: t.timeout,
    }
}

fn to_zed_task_template(t: &PluginTaskTemplate) -> ZedTaskTemplate {
    ZedTaskTemplate {
        label: t.label.clone(),
        command: t.command.clone(),
        args: t.args.clone(),
        env: t.env.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
        cwd: t.cwd.clone(),
    }
}

fn from_zed_task_template(t: ZedTaskTemplate) -> PluginTaskTemplate {
    PluginTaskTemplate {
        label: t.label,
        command: t.command,
        args: t.args,
        env: t.env.into_iter().collect(),
        cwd: t.cwd,
    }
}

fn to_zed_debug_request(req: &PluginDebugRequest) -> ZedDebugRequest {
    match req {
        PluginDebugRequest::Launch {
            program,
            cwd,
            args,
            envs,
        } => ZedDebugRequest::Launch {
            program: program.clone(),
            cwd: cwd.clone(),
            args: args.clone(),
            envs: envs.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
        },
        PluginDebugRequest::Attach { process_id } => ZedDebugRequest::Attach {
            process_id: *process_id,
        },
    }
}

fn from_zed_debug_request(req: ZedDebugRequest) -> PluginDebugRequest {
    match req {
        ZedDebugRequest::Launch {
            program,
            cwd,
            args,
            envs,
        } => PluginDebugRequest::Launch {
            program,
            cwd,
            args,
            envs: envs.into_iter().collect(),
        },
        ZedDebugRequest::Attach { process_id } => PluginDebugRequest::Attach { process_id },
    }
}

fn from_zed_scenario(plugin_id: &str, s: ZedDebugScenario) -> PluginDebugScenario {
    PluginDebugScenario {
        plugin_id: plugin_id.to_owned(),
        label: s.label,
        adapter: s.adapter,
        build: s.build.map(|b| match b {
            ZedBuildTaskDefinition::ByName(name) => PluginBuildTaskDefinition::ByName(name),
            ZedBuildTaskDefinition::Template {
                locator_name,
                template,
            } => PluginBuildTaskDefinition::Template {
                locator_name,
                template: from_zed_task_template(template),
            },
        }),
        config: s.config,
        tcp_connection: s.tcp_connection.map(from_zed_tcp_template),
    }
}

fn from_zed_start_request(r: ZedDebugStartRequest) -> PluginDebugStartRequest {
    match r {
        ZedDebugStartRequest::Launch => PluginDebugStartRequest::Launch,
        ZedDebugStartRequest::Attach => PluginDebugStartRequest::Attach,
    }
}

fn from_zed_tcp_args(tcp: ZedTcpArguments) -> Result<PluginTcpArguments, String> {
    let host = to_ip_addr(tcp.host);
    let _ = validate_loopback_host(&host.to_string(), tcp.port)?;
    Ok(PluginTcpArguments {
        port: tcp.port,
        host,
        timeout_ms: tcp.timeout,
    })
}

fn convert_dap_binary(
    workdir: &Path,
    bin: ZedDebugAdapterBinary,
) -> Result<PluginDebugAdapterBinary, String> {
    let command = match bin.command {
        Some(raw) => {
            if raw.trim().is_empty() {
                return Err("Debug adapter returned an empty binary command".into());
            }
            Some(resolve_command_binary(workdir, &raw)?)
        }
        None => None,
    };
    let connection = bin.connection.map(from_zed_tcp_args).transpose()?;
    if command.is_none() && connection.is_none() {
        return Err(
            "Debug adapter binary must provide either a command or a loopback TCP connection"
                .into(),
        );
    }
    Ok(PluginDebugAdapterBinary {
        command,
        arguments: bin.arguments,
        envs: bin.envs.into_iter().collect(),
        cwd: bin.cwd,
        connection,
        request_args: PluginStartDebuggingArguments {
            configuration: bin.request_args.configuration,
            request: from_zed_start_request(bin.request_args.request),
        },
    })
}

fn to_zed_slash_command(spec: &PluginSlashCommandSpec) -> ZedSlashCommand {
    ZedSlashCommand {
        name: spec.name.clone(),
        description: spec.description.clone(),
        tooltip_text: spec.tooltip_text.clone(),
        requires_argument: spec.requires_argument,
    }
}

fn from_zed_slash_output(out: ZedSlashCommandOutput) -> PluginSlashCommandOutput {
    PluginSlashCommandOutput {
        text: out.text,
        sections: out
            .sections
            .into_iter()
            .map(|sec| PluginSlashCommandSection {
                start: sec.range.start,
                end: sec.range.end,
                label: sec.label,
            })
            .collect(),
    }
}

fn from_zed_context_config(cfg: ZedContextServerConfig) -> PluginContextServerConfiguration {
    PluginContextServerConfiguration {
        installation_instructions: cfg.installation_instructions,
        settings_schema: cfg.settings_schema,
        default_settings: cfg.default_settings,
    }
}

fn platform_target_candidates(os: ZedOs, arch: ZedArchitecture) -> &'static [&'static str] {
    match (os, arch) {
        (ZedOs::Mac, ZedArchitecture::Aarch64) => &[
            "darwin-aarch64",
            "macos-aarch64",
            "darwin-arm64",
            "macos-arm64",
        ],
        (ZedOs::Mac, ZedArchitecture::X8664 | ZedArchitecture::X86) => {
            &["darwin-x86_64", "macos-x86_64", "darwin-x64", "macos-x64"]
        }
        (ZedOs::Linux, ZedArchitecture::Aarch64) => &["linux-aarch64", "linux-arm64"],
        (ZedOs::Linux, ZedArchitecture::X8664) => &["linux-x86_64", "linux-x64"],
        (ZedOs::Linux, ZedArchitecture::X86) => &["linux-x86"],
        (ZedOs::Windows, ZedArchitecture::Aarch64) => &["windows-aarch64", "windows-arm64"],
        (ZedOs::Windows, ZedArchitecture::X8664) => &["windows-x86_64", "windows-x64"],
        (ZedOs::Windows, ZedArchitecture::X86) => &["windows-x86"],
    }
}

fn select_agent_target(
    manifest: &ZedAgentServerManifest,
    os: ZedOs,
    arch: ZedArchitecture,
) -> Option<(&'static str, &ZedAgentServerTarget)> {
    for &key in platform_target_candidates(os, arch) {
        if let Some(target) = manifest.targets.get(key) {
            return Some((key, target));
        }
    }
    None
}

fn safe_agent_subdir(server_id: &str) -> Result<String, String> {
    if server_id.is_empty()
        || server_id.len() > 128
        || matches!(server_id, "." | "..")
        || !server_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
    {
        return Err(format!("Invalid agent server identifier '{server_id}'"));
    }
    Ok(format!("agent-servers/{server_id}"))
}

fn detect_archive_type(url: &str) -> ZedDownloadedFileType {
    let lower = url
        .split(['?', '#'])
        .next()
        .unwrap_or(url)
        .to_ascii_lowercase();
    if lower.ends_with(".tar.gz") || lower.ends_with(".tgz") {
        ZedDownloadedFileType::GzipTar
    } else if lower.ends_with(".zip") {
        ZedDownloadedFileType::Zip
    } else if lower.ends_with(".gz") {
        ZedDownloadedFileType::Gzip
    } else {
        ZedDownloadedFileType::Uncompressed
    }
}

fn verify_sha256_hex(expected_hex: &str, bytes: &[u8]) -> Result<(), String> {
    let expected = expected_hex.trim();
    if expected.len() != 64 || !expected.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("Agent server target has invalid sha256 digest".into());
    }
    let mut actual_bytes = [0u8; 32];
    for (idx, slot) in actual_bytes.iter_mut().enumerate() {
        let pair = &expected[idx * 2..idx * 2 + 2];
        *slot = u8::from_str_radix(pair, 16)
            .map_err(|_| "Agent server target has invalid sha256 digest".to_owned())?;
    }
    let digest = Sha256::digest(bytes);
    if digest.as_slice() != actual_bytes {
        return Err("Downloaded agent server archive failed SHA-256 verification".into());
    }
    Ok(())
}

fn agent_cache_key(archive_url: &str, sha256: Option<&str>, cmd: &str) -> String {
    use std::fmt::Write as _;

    let mut hasher = Sha256::new();
    hasher.update(archive_url.as_bytes());
    hasher.update(b"\0");
    if let Some(expected) = sha256 {
        hasher.update(expected.trim().to_ascii_lowercase().as_bytes());
    }
    hasher.update(b"\0");
    hasher.update(cmd.as_bytes());
    let digest = hasher.finalize();
    let mut out = String::with_capacity(16);
    for byte in &digest[..8] {
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

fn default_binary_name_from_url(url: &str) -> Option<String> {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let leaf = path.rsplit('/').next()?.trim();
    if leaf.is_empty() || matches!(leaf, "." | "..") {
        None
    } else {
        Some(leaf.to_owned())
    }
}

impl PluginDapAiProvider for PluginHost {
    fn debug_adapters(&self, catalog: &Catalog) -> Vec<PluginDebugAdapterSpec> {
        let mut out = Vec::new();
        for (plugin_id, adapters) in
            zed_capabilities_map::<ZedDebugAdapterManifest>(catalog, "debug_adapters")
        {
            for (adapter_name, manifest) in adapters {
                out.push(PluginDebugAdapterSpec {
                    plugin_id: plugin_id.clone(),
                    adapter_name,
                    schema_path: manifest.schema_path,
                });
            }
        }
        out
    }

    fn debug_adapter_schema(
        &self,
        plugin_id: &str,
        adapter_name: &str,
    ) -> Result<Option<Value>, String> {
        let snapshot = self.snapshot();
        enabled_zed_extension_id(&snapshot, plugin_id)?;
        let Some(manifest) = snapshot
            .catalog
            .extensions
            .iter()
            .filter(|e| e.plugin_id == plugin_id && e.point == "zed.capabilities")
            .find_map(|e| {
                serde_json::from_value::<BTreeMap<String, ZedDebugAdapterManifest>>(
                    e.config.get("debug_adapters")?.clone(),
                )
                .ok()
                .and_then(|mut map| map.remove(adapter_name))
            })
        else {
            return Err(format!(
                "Plugin '{plugin_id}' does not declare debug adapter '{adapter_name}'"
            ));
        };
        let Some(schema_path) = manifest
            .schema_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return Ok(None);
        };
        let record = snapshot
            .index
            .records
            .get(plugin_id)
            .ok_or_else(|| format!("Plugin '{plugin_id}' has no installed package record"))?;
        if !record.valid_digest() {
            return Err(format!(
                "Plugin '{plugin_id}' has an invalid package digest"
            ));
        }
        let pkg_dir = self.dir.join("packages").join(&record.digest);
        let schema_file = resolve_contained_plugin_file(&pkg_dir, schema_path)?;
        let mut raw = String::new();
        fs::File::open(&schema_file)
            .map_err(|e| format!("Failed reading schema '{}': {e}", schema_file.display()))?
            .take(MAX_SCHEMA_BYTES + 1)
            .read_to_string(&mut raw)
            .map_err(|e| format!("Failed reading schema '{}': {e}", schema_file.display()))?;
        if raw.len() as u64 > MAX_SCHEMA_BYTES {
            return Err(format!(
                "Debug adapter schema '{schema_path}' exceeds 1 MiB"
            ));
        }
        let value: Value = serde_json::from_str(&raw)
            .map_err(|e| format!("Invalid debug adapter schema JSON in '{schema_path}': {e}"))?;
        Ok(Some(value))
    }

    fn debug_locators(&self, catalog: &Catalog) -> Vec<PluginDebugLocatorSpec> {
        let mut out = Vec::new();
        for (plugin_id, locators) in
            zed_capabilities_map::<ZedDebugLocatorManifest>(catalog, "debug_locators")
        {
            for (locator_name, _) in locators {
                out.push(PluginDebugLocatorSpec {
                    plugin_id: plugin_id.clone(),
                    locator_name,
                });
            }
        }
        out
    }

    fn get_dap_binary(
        &self,
        plugin_id: &str,
        adapter_name: &str,
        config: &PluginDebugTaskDefinition,
        user_installed_path: Option<&str>,
        workspace_root: &Path,
    ) -> Result<PluginDebugAdapterBinary, String> {
        let ext = self.zed_extension(plugin_id)?;
        let wt = ZedWorktreeSnapshot::new(1, workspace_root);
        let task = ZedDebugTaskDefinition {
            label: config.label.clone(),
            adapter: config.adapter.clone(),
            config: config.config.clone(),
            tcp_connection: config.tcp_connection.as_ref().map(to_zed_tcp_template),
        };
        let bin =
            self.zed_get_dap_binary(plugin_id, adapter_name, &task, user_installed_path, &wt)?;
        convert_dap_binary(ext.workdir(), bin)
    }

    fn dap_request_kind(
        &self,
        plugin_id: &str,
        adapter_name: &str,
        config: &str,
    ) -> Result<PluginDebugStartRequest, String> {
        let ext = self.zed_extension(plugin_id)?;
        if ext.api_version() < ZedApiVersion::V0_6_0 || !ext.has_export("dap-request-kind") {
            return Err(format!(
                "Extension '{plugin_id}' does not export 'dap-request-kind'"
            ));
        }
        self.zed_dap_request_kind(plugin_id, adapter_name, config)
            .map(from_zed_start_request)
    }

    fn dap_config_to_scenario(
        &self,
        plugin_id: &str,
        config: &PluginDebugConfig,
    ) -> Result<PluginDebugScenario, String> {
        let ext = self.zed_extension(plugin_id)?;
        if ext.api_version() < ZedApiVersion::V0_6_0 || !ext.has_export("dap-config-to-scenario") {
            return Err(format!(
                "Extension '{plugin_id}' does not export 'dap-config-to-scenario'"
            ));
        }
        let zed_cfg = ZedDebugConfig {
            label: config.label.clone(),
            adapter: config.adapter.clone(),
            request: to_zed_debug_request(&config.request),
            stop_on_entry: config.stop_on_entry,
        };
        let scenario = self.zed_dap_config_to_scenario(plugin_id, &zed_cfg)?;
        Ok(from_zed_scenario(plugin_id, scenario))
    }

    fn dap_locator_create_scenario(
        &self,
        plugin_id: &str,
        locator_name: &str,
        build_config_template: &PluginTaskTemplate,
        resolved_label: &str,
        debug_adapter_name: &str,
    ) -> Result<Option<PluginDebugScenario>, String> {
        let ext = self.zed_extension(plugin_id)?;
        if ext.api_version() < ZedApiVersion::V0_6_0
            || !ext.has_export("dap-locator-create-scenario")
        {
            return Ok(None);
        }
        let tpl = to_zed_task_template(build_config_template);
        let opt = self.zed_dap_locator_create_scenario(
            plugin_id,
            locator_name,
            &tpl,
            resolved_label,
            debug_adapter_name,
        )?;
        Ok(opt.map(|scenario| from_zed_scenario(plugin_id, scenario)))
    }

    fn run_dap_locator(
        &self,
        plugin_id: &str,
        locator_name: &str,
        config: &PluginTaskTemplate,
    ) -> Result<PluginDebugRequest, String> {
        let ext = self.zed_extension(plugin_id)?;
        if ext.api_version() < ZedApiVersion::V0_6_0 || !ext.has_export("run-dap-locator") {
            return Err(format!(
                "Extension '{plugin_id}' does not export 'run-dap-locator'"
            ));
        }
        let tpl = to_zed_task_template(config);
        self.zed_run_dap_locator(plugin_id, locator_name, &tpl)
            .map(from_zed_debug_request)
    }

    fn context_servers(&self, catalog: &Catalog) -> Vec<PluginContextServerSpec> {
        let mut out = Vec::new();
        for (plugin_id, servers) in
            zed_capabilities_map::<ZedContextServerManifest>(catalog, "context_servers")
        {
            for (server_name, _) in servers {
                out.push(PluginContextServerSpec {
                    plugin_id: plugin_id.clone(),
                    server_name,
                });
            }
        }
        out
    }

    fn context_server_command(
        &self,
        plugin_id: &str,
        server_name: &str,
        workspace_root: Option<&Path>,
    ) -> Result<PluginContextServerCommand, String> {
        let ext = self.zed_extension(plugin_id)?;
        if ext.api_version() < ZedApiVersion::V0_2_0 || !ext.has_export("context-server-command") {
            return Err(format!(
                "Extension '{plugin_id}' does not export 'context-server-command'"
            ));
        }
        let project = ZedProjectSnapshot {
            worktree_ids: workspace_root.map(|_| vec![1]).unwrap_or_default(),
        };
        let cmd = self.zed_context_server_command(plugin_id, server_name, &project)?;
        let resolved = resolve_command_binary(ext.workdir(), &cmd.command)?;
        Ok(PluginContextServerCommand {
            command: resolved,
            args: cmd.args,
            env: cmd.env.into_iter().collect(),
        })
    }

    fn context_server_configuration(
        &self,
        plugin_id: &str,
        server_name: &str,
        workspace_root: Option<&Path>,
    ) -> Result<Option<PluginContextServerConfiguration>, String> {
        let ext = self.zed_extension(plugin_id)?;
        if ext.api_version() < ZedApiVersion::V0_5_0
            || !ext.has_export("context-server-configuration")
        {
            return Ok(None);
        }
        let project = ZedProjectSnapshot {
            worktree_ids: workspace_root.map(|_| vec![1]).unwrap_or_default(),
        };
        self.zed_context_server_configuration(plugin_id, server_name, &project)
            .map(|opt| opt.map(from_zed_context_config))
    }

    fn slash_commands(&self, catalog: &Catalog) -> Vec<PluginSlashCommandSpec> {
        let mut out = Vec::new();
        for (plugin_id, commands) in
            zed_capabilities_map::<ZedSlashCommandManifest>(catalog, "slash_commands")
        {
            for (name, manifest) in commands {
                out.push(PluginSlashCommandSpec {
                    plugin_id: plugin_id.clone(),
                    name: name.clone(),
                    description: manifest.description.clone(),
                    tooltip_text: if manifest.description.is_empty() {
                        format!("/{name}")
                    } else {
                        manifest.description
                    },
                    requires_argument: manifest.requires_argument,
                });
            }
        }
        out
    }

    fn complete_slash_command_argument(
        &self,
        plugin_id: &str,
        command: &PluginSlashCommandSpec,
        args: &[String],
    ) -> Result<Vec<PluginSlashCommandCompletion>, String> {
        let ext = self.zed_extension(plugin_id)?;
        if ext.api_version() < ZedApiVersion::V0_1_0
            || !ext.has_export("complete-slash-command-argument")
        {
            return Ok(Vec::new());
        }
        let cmd = to_zed_slash_command(command);
        let items = self.zed_complete_slash_command_argument(plugin_id, &cmd, args)?;
        Ok(items
            .into_iter()
            .map(|item| PluginSlashCommandCompletion {
                label: item.label,
                new_text: item.new_text,
                run_command: item.run_command,
            })
            .collect())
    }

    fn run_slash_command(
        &self,
        plugin_id: &str,
        command: &PluginSlashCommandSpec,
        args: &[String],
        workspace_root: Option<&Path>,
    ) -> Result<PluginSlashCommandOutput, String> {
        let ext = self.zed_extension(plugin_id)?;
        if ext.api_version() < ZedApiVersion::V0_1_0 || !ext.has_export("run-slash-command") {
            return Err(format!(
                "Extension '{plugin_id}' does not export 'run-slash-command'"
            ));
        }
        let cmd = to_zed_slash_command(command);
        let wt = workspace_root.map(|root| ZedWorktreeSnapshot::new(1, root));
        self.zed_run_slash_command(plugin_id, &cmd, args, wt.as_ref())
            .map(from_zed_slash_output)
    }

    fn indexed_docs_providers(&self, catalog: &Catalog) -> Vec<PluginIndexedDocsProviderSpec> {
        let mut out = Vec::new();
        for (plugin_id, providers) in zed_capabilities_map::<ZedIndexedDocsProviderManifest>(
            catalog,
            "indexed_docs_providers",
        ) {
            for (provider_name, _) in providers {
                out.push(PluginIndexedDocsProviderSpec {
                    plugin_id: plugin_id.clone(),
                    provider_name,
                });
            }
        }
        out
    }

    fn suggest_docs_packages(
        &self,
        plugin_id: &str,
        provider_name: &str,
    ) -> Result<Vec<String>, String> {
        let ext = self.zed_extension(plugin_id)?;
        if ext.api_version() < ZedApiVersion::V0_1_0 || !ext.has_export("suggest-docs-packages") {
            return Ok(Vec::new());
        }
        self.zed_suggest_docs_packages(plugin_id, provider_name)
    }

    fn index_docs(
        &self,
        plugin_id: &str,
        provider_name: &str,
        package_name: &str,
    ) -> Result<BTreeMap<String, String>, String> {
        let ext = self.zed_extension(plugin_id)?;
        if ext.api_version() < ZedApiVersion::V0_1_0 || !ext.has_export("index-docs") {
            return Err(format!(
                "Extension '{plugin_id}' does not export 'index-docs'"
            ));
        }
        self.zed_index_docs(plugin_id, provider_name, package_name)
    }

    fn agent_servers(&self, catalog: &Catalog) -> Vec<PluginAgentServerSpec> {
        let callbacks = self.zed_callbacks();
        let (os, arch) = callbacks.platform.unwrap_or_else(detect_host_platform);
        let mut out = Vec::new();
        for (plugin_id, servers) in
            zed_capabilities_map::<ZedAgentServerManifest>(catalog, "agent_servers")
        {
            for (server_id, manifest) in servers {
                let target = select_agent_target(&manifest, os, arch);
                let target_key = target.map(|(k, _)| k.to_owned());
                let target_supported = target.is_some();
                let archive_url = target.and_then(|(_, t)| t.archive.clone());
                let sha256 = target.and_then(|(_, t)| t.sha256.clone());
                let command = target.and_then(|(_, t)| t.cmd.clone());
                let args = target.map(|(_, t)| t.args.clone()).unwrap_or_default();
                let mut env = manifest.env.clone();
                if let Some((_, t)) = target {
                    for (k, v) in &t.env {
                        env.insert(k.clone(), v.clone());
                    }
                }
                let display_name = if manifest.name.trim().is_empty() {
                    server_id.clone()
                } else {
                    manifest.name.clone()
                };
                out.push(PluginAgentServerSpec {
                    plugin_id: plugin_id.clone(),
                    server_id,
                    display_name,
                    icon: manifest.icon,
                    default_mode: manifest.default_mode,
                    favorite_models: manifest.favorite_models,
                    target_key,
                    target_supported,
                    archive_url,
                    sha256,
                    command,
                    args,
                    env,
                });
            }
        }
        out
    }

    fn resolve_agent_server(
        &self,
        plugin_id: &str,
        server_id: &str,
        allow_download: bool,
    ) -> Result<PluginAgentServerLaunch, String> {
        let snapshot = self.snapshot();
        enabled_zed_extension_id(&snapshot, plugin_id)?;
        let Some(manifest) = snapshot
            .catalog
            .extensions
            .iter()
            .filter(|e| e.plugin_id == plugin_id && e.point == "zed.capabilities")
            .find_map(|e| {
                serde_json::from_value::<BTreeMap<String, ZedAgentServerManifest>>(
                    e.config.get("agent_servers")?.clone(),
                )
                .ok()
                .and_then(|mut map| map.remove(server_id))
            })
        else {
            return Err(format!(
                "Plugin '{plugin_id}' does not declare agent server '{server_id}'"
            ));
        };
        let callbacks = self.zed_callbacks();
        let (os, arch) = callbacks.platform.unwrap_or_else(detect_host_platform);
        let Some((_, target)) = select_agent_target(&manifest, os, arch) else {
            return Err(format!(
                "Agent server '{server_id}' has no target for the current OS/architecture"
            ));
        };
        let workdir = if target
            .archive
            .as_deref()
            .map(str::trim)
            .is_some_and(|s| !s.is_empty())
            && !allow_download
        {
            workdir_path(&self.dir, plugin_id)?
        } else {
            ensure_workdir(&self.dir, plugin_id)?
        };
        let server_rel = safe_agent_subdir(server_id)?;
        let server_dir = workdir.join(&server_rel);

        let cmd_raw = target
            .cmd
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .or_else(|| {
                target
                    .archive
                    .as_deref()
                    .and_then(default_binary_name_from_url)
            })
            .ok_or_else(|| format!("Agent server '{server_id}' has no executable command"))?;

        let (resolved, launch_dir) = if let Some(archive_url) = target
            .archive
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if Path::new(&cmd_raw).is_absolute() || cmd_raw.starts_with(['/', '\\']) {
                return Err(format!(
                    "Agent server '{server_id}' command '{cmd_raw}' must be a sandbox-relative path"
                ));
            }
            let cmd_parts = normalize_sandbox_rel(&cmd_raw.replace('\\', "/"), false)?;
            let cache_key = agent_cache_key(archive_url, target.sha256.as_deref(), &cmd_raw);
            let cache_rel = format!("{server_rel}/{cache_key}");
            let agent_dir = workdir.join(&cache_rel);

            let resolved = if agent_dir.is_dir()
                && let Ok(found) = resolve_sandbox_command_binary(&agent_dir, &cmd_raw)
            {
                found
            } else {
                if !allow_download {
                    return Err(format!(
                        "Agent server '{server_id}' archive download requires explicit confirmation"
                    ));
                }
                authorize(
                    callbacks.approval.as_ref(),
                    ZedCapabilityRequest {
                        extension_id: plugin_id.to_owned(),
                        kind: ZedCapabilityKind::DownloadFile,
                        target: archive_url.to_owned(),
                        detail: format!("Download external agent server '{server_id}'"),
                    },
                )?;
                let deadline = Instant::now() + Duration::from_secs(120);
                let cancel = AtomicBool::new(false);
                let bytes =
                    download_bytes(callbacks.http.as_ref(), archive_url, deadline, &cancel)?;
                if let Some(expected_sha) = target.sha256.as_deref() {
                    verify_sha256_hex(expected_sha, &bytes)?;
                }
                let file_type = detect_archive_type(archive_url);
                let _ = open_dir_checked(&workdir)?;
                prune_sandbox_entries(&server_dir, Some(&cache_key))?;
                let target_rel = match file_type {
                    ZedDownloadedFileType::Uncompressed | ZedDownloadedFileType::Gzip => {
                        format!("{cache_rel}/{}", cmd_parts.join("/"))
                    }
                    _ => cache_rel.clone(),
                };
                if let Err(err) = crate::zed_runtime::sandbox::extract_downloaded_payload(
                    &workdir,
                    &target_rel,
                    file_type,
                    &bytes,
                ) {
                    let _ = prune_sandbox_entries(&server_dir, None);
                    return Err(err);
                }
                if matches!(
                    file_type,
                    ZedDownloadedFileType::Uncompressed | ZedDownloadedFileType::Gzip
                ) && let Err(err) =
                    crate::zed_runtime::sandbox::make_file_executable(&workdir, &target_rel)
                {
                    let _ = prune_sandbox_entries(&server_dir, None);
                    return Err(err);
                }
                match resolve_sandbox_command_binary(&agent_dir, &cmd_raw) {
                    Ok(path) => path,
                    Err(_) => {
                        let _ = prune_sandbox_entries(&server_dir, None);
                        return Err(format!(
                            "Downloaded agent archive for '{server_id}' did not provide executable '{cmd_raw}'"
                        ));
                    }
                }
            };
            (resolved, agent_dir)
        } else {
            (resolve_command_binary(&workdir, &cmd_raw)?, workdir)
        };

        let mut env = manifest.env.clone();
        for (k, v) in &target.env {
            env.insert(k.clone(), v.clone());
        }
        Ok(PluginAgentServerLaunch {
            command: resolved,
            args: target.args.clone(),
            env,
            workdir: launch_dir,
            default_mode: manifest.default_mode,
            favorite_models: manifest.favorite_models,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::resolve_contained_plugin_file;

    #[test]
    fn schema_path_containment_rejects_traversal_and_symlinks() {
        let dir = tempfile::tempdir().unwrap();
        let pkg = dir.path().join("pkg");
        let schemas = pkg.join("schemas");
        std::fs::create_dir_all(&schemas).unwrap();
        std::fs::write(schemas.join("ok.json"), "{}").unwrap();
        let outside = dir.path().join("outside.json");
        std::fs::write(&outside, "{}").unwrap();

        assert!(resolve_contained_plugin_file(&pkg, "schemas/ok.json").is_ok());
        assert!(resolve_contained_plugin_file(&pkg, "../outside.json").is_err());
        assert!(resolve_contained_plugin_file(&pkg, "a\\b.json").is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside, pkg.join("link.json")).unwrap();
            assert!(resolve_contained_plugin_file(&pkg, "link.json").is_err());
        }
    }
}
