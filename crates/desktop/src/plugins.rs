//! The host alone chooses trusted locations. No workspace search or automatic local execution.
use std::{path::PathBuf, sync::Arc};

use open_deveco_core::plugin::{NoPlugins, NoTools, PluginService, ToolService};
use open_deveco_dap::DapManager;
use open_deveco_lsp::LspManager;
use open_deveco_plugin::PluginHost;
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

fn configure_servers(lsp: &LspManager) -> Result<(), String> {
    let path = open_deveco_core::AppPaths::discover()
        .config_dir
        .join("language-servers.toml");
    let raw = match std::fs::read(&path) {
        Ok(data) => data,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    let config: ServerConfig = toml::from_slice(&raw).map_err(|e| e.to_string())?;
    for server in config.servers {
        if let Err(err) = lsp.register_language_server(
            &server.plugin,
            &server.language,
            server.executable,
            server.args,
        ) {
            log::warn!("Invalid language server for {}: {err}", server.language);
        }
    }
    Ok(())
}

pub(super) struct Services {
    pub plugins: Arc<dyn PluginService>,
    pub plugin_tools: Arc<dyn ToolService>,
    pub lsp: Arc<LspManager>,
    pub syntax: Arc<SyntaxManager>,
}

fn open_host(profile: PathBuf) -> Result<PluginHost, String> {
    let path = open_deveco_core::AppPaths::discover()
        .config_dir
        .join("plugin-sources.toml");
    match std::fs::read(&path) {
        Ok(bytes) => PluginHost::open_with_sources(profile, &bytes),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => PluginHost::open(profile),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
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
    let lsp = Arc::new(
        LspManager::with_plugins(host.clone())
            .with_toolchains(tools)
            .with_system_oxk()
            .with_syntax(syntax.clone()),
    );
    if let Err(err) = configure_servers(&lsp) {
        log::error!("Plugin language server settings: {err}");
    }
    let plugin_tools = crate::tools::Tools::new(host.clone(), dap, project);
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
    host.link_windows();
    Services {
        plugins: host,
        syntax,
        lsp,
        plugin_tools,
    }
}
