//! The host alone chooses trusted locations. No workspace search or automatic local execution.
use std::{path::PathBuf, sync::Arc};

use open_deveco_core::plugin::{NoPlugins, NoTools, PluginService, ToolService};
use open_deveco_dap::DapManager;
use open_deveco_lsp::LspManager;
use open_deveco_plugin::{
    PluginHost,
    zed_runtime::{ZedCapabilityKind, ZedCapabilityRequest},
};
use open_deveco_syntax::SyntaxManager;
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Server {
    plugin: String,
    language: String,
    executable: PathBuf,
    #[serde(default)]
    args: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ServerConfig {
    servers: Vec<Server>,
}

fn servers_path() -> std::path::PathBuf {
    open_deveco_core::AppPaths::discover()
        .config_dir
        .join("language-servers.toml")
}

type ParsedServer = (String, String, std::path::PathBuf, Vec<String>);

fn parse_servers(raw: &[u8]) -> Result<Vec<ParsedServer>, String> {
    let config: ServerConfig = toml::from_slice(raw).map_err(|e| e.to_string())?;
    let mut servers = Vec::new();
    for server in config.servers {
        if server.plugin.is_empty()
            || server.language.is_empty()
            || !server.executable.is_absolute()
            || !server.executable.is_file()
        {
            log::warn!(
                "Invalid language server for {}: expected plugin and language ids and an absolute executable",
                server.language
            );
            continue;
        }
        servers.push((
            server.plugin,
            server.language,
            server.executable,
            server.args,
        ));
    }
    Ok(servers)
}

fn desktop_zed_approval(host: &PluginHost, req: &ZedCapabilityRequest) -> bool {
    let catalog = host.catalog();
    if !catalog.workspace_active
        || !catalog
            .plugins
            .iter()
            .any(|p| p.id == req.extension_id && p.enabled)
    {
        return false;
    }
    match req.kind {
        ZedCapabilityKind::HttpRequest
        | ZedCapabilityKind::GithubApi
        | ZedCapabilityKind::DownloadFile
        | ZedCapabilityKind::NpmInstallPackage => true,
        ZedCapabilityKind::RunCommand => catalog
            .extensions
            .iter()
            .filter(|ext| ext.plugin_id == req.extension_id && ext.point == "zed.capabilities")
            .any(|ext| zed_allows_process_exec(&ext.config, &req.target)),
    }
}

fn zed_allows_process_exec(config: &serde_json::Value, target: &str) -> bool {
    let Some(caps) = config
        .get("capabilities")
        .and_then(serde_json::Value::as_array)
    else {
        return false;
    };
    let target_name = std::path::Path::new(target)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(target);
    caps.iter().any(|cap| {
        cap.get("kind").and_then(serde_json::Value::as_str) == Some("process:exec")
            && match cap.get("command").and_then(serde_json::Value::as_str) {
                None | Some("*") => true,
                Some(allowed) => allowed == target || allowed == target_name,
            }
    })
}

/// Read and atomically publish `.toml` language server mappings. Called at
/// startup and whenever the config file changes, so edits need no restart.
fn configure_servers(lsp: &LspManager) -> Result<(), String> {
    let path = servers_path();
    let servers = match std::fs::read(&path) {
        Ok(raw) => parse_servers(&raw)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    lsp.replace_language_servers(servers)
        .map_err(|e| e.to_string())
}

pub(super) struct Services {
    pub plugins: Arc<dyn PluginService>,
    pub plugin_tools: Arc<dyn ToolService>,
    pub lsp: Arc<LspManager>,
    pub syntax: Arc<SyntaxManager>,
    pub(super) _watchers: Vec<crate::config_watch::WatcherHandle>,
}

fn open_host(profile: PathBuf) -> Result<PluginHost, String> {
    let path = open_deveco_core::AppPaths::discover()
        .config_dir
        .join("plugin-sources.toml");
    let host = PluginHost::open_with_source_file(profile, &path)?;
    let status = host.source_status();
    if let Some(error) = &status.file_error {
        log::warn!("Plugin sources {}: {error}", path.display());
    }
    for issue in &status.issues {
        log::warn!(
            "Ignoring plugin source entry {} ({}): {}",
            issue.entry,
            issue.source.as_deref().unwrap_or("unnamed"),
            issue.message
        );
    }
    Ok(host)
}

pub(super) fn assemble(
    dap: Arc<DapManager>,
    project: Arc<dyn open_deveco_core::ProjectService>,
    tools: [Arc<dyn open_deveco_core::LanguageToolchainService>; 3],
) -> Services {
    let paths = open_deveco_core::AppPaths::discover();
    let opened = open_host(paths.data_dir.join("plugins")).and_then(|host| {
        host.with_builtin_languages(&[
            include_str!("../../../plugins/arkts/extension.toml"),
            include_str!("../../../plugins/cpp/extension.toml"),
            include_str!("../../../plugins/cangjie/extension.toml"),
            include_str!("../../../plugins/rust/extension.toml"),
        ])
    });
    let declarative = if std::env::var_os("OPEN_DEVECO_HOME").is_some_and(|v| !v.is_empty()) {
        paths.config_dir.join("plugins")
    } else {
        open_deveco_core::path::expand_user_input_path("~/.open-deveco/plugins")
    };
    if let Ok(host) = &opened
        && declarative.is_absolute()
        && let Err(e) = host.discover_declarative(&declarative)
    {
        log::warn!("Plugin discovery failed: {e}");
    }
    let host = match opened {
        Ok(host) => Arc::new(host),
        Err(error) => {
            log::error!("Plugin registry unavailable: {error}");
            return Services {
                plugins: Arc::new(NoPlugins),
                lsp: Arc::new(LspManager::new().with_toolchains(tools).with_system_oxk()),
                syntax: Arc::new(SyntaxManager::default()),
                plugin_tools: Arc::new(NoTools),
                _watchers: Vec::new(),
            };
        }
    };
    if let Err(e) = host.start_event_dispatch() {
        log::error!("Cannot start plugin events: {e}");
    }
    let syntax = SyntaxManager::new(host.clone());
    let syntax = Arc::new(match std::env::current_exe() {
        Ok(executable) => syntax.with_worker(executable),
        Err(error) => {
            log::error!("Cannot start grammar workers: {error}");
            syntax
        }
    });
    let reader = Arc::downgrade(&syntax);
    host.set_syntax_reader(Arc::new(move |language, text| {
        reader
            .upgrade()
            .ok_or("Syntax service unavailable")?
            .syntax_tree(language, text)
            .map_err(|e| e.to_string())
    }))
    .expect("fresh host has no syntax reader");
    host.set_syntax_service(syntax.clone())
        .expect("fresh host has no syntax service");
    host.set_zed_approval_callback(Arc::new({
        let host = Arc::clone(&host);
        move |req| desktop_zed_approval(&host, req)
    }));
    let lsp = Arc::new(
        LspManager::with_plugins(host.clone())
            .with_lsp_provider(host.clone())
            .with_toolchains(tools)
            .with_system_oxk()
            .with_syntax(syntax.clone()),
    );
    host.set_lsp_read_bridge(lsp.as_lsp_read_bridge())
        .expect("fresh host has no lsp bridge");
    if let Err(err) = configure_servers(&lsp) {
        log::error!("Plugin language server settings: {err}");
    }
    let mut watchers = Vec::new();
    if let Some(watcher) = crate::config_watch::watch_file(&servers_path(), {
        let lsp = lsp.clone();
        move || {
            if let Err(err) = configure_servers(&lsp) {
                log::warn!("Plugin language server settings reload failed: {err}");
            }
        }
    }) {
        watchers.push(watcher);
    }
    let plugin_tools = crate::tools::Tools::new(host.clone(), dap, project);
    if let Some(watcher) = crate::config_watch::watch_file(&crate::tools::config_path(), {
        let tools = Arc::downgrade(&plugin_tools);
        move || {
            if let Some(tools) = tools.upgrade()
                && let Err(err) = tools.reload()
            {
                log::warn!("Plugin tools configuration reload failed: {err}");
            }
        }
    }) {
        watchers.push(watcher);
    }
    let tools = Arc::downgrade(&plugin_tools);
    let weak = Arc::downgrade(&lsp);
    let parsers = Arc::downgrade(&syntax);
    host.on_change(move || {
        if let Some(syntax) = parsers.upgrade() {
            syntax.refresh_plugins();
        }
        if let Some(tools) = tools.upgrade() {
            tools.retire();
        }
        if let Some(lsp) = weak.upgrade() {
            lsp.refresh_plugins();
        }
    })
    .expect("new plugin host has no previous callback");
    if let Err(error) = host.watch_profile() {
        log::warn!("Plugin profile watcher unavailable: {error}");
    }
    if let Err(error) = host.watch_dev_sources() {
        log::warn!("Plugin dev extension watcher unavailable: {error}");
    }
    host.link_windows();
    Services {
        plugins: host,
        syntax,
        lsp,
        plugin_tools,
        _watchers: watchers,
    }
}
