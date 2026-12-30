//! The ArkUI surface owns window creation and supplies the application files directory.
mod sandbox;

use std::{path::Path, sync::Arc};

use open_deveco_core::{
    AppServices, CoreError, CoreResult, LanguageId, LogRecordLevel, ProjectService, plugin::NoTools,
};
use open_deveco_log::{LogConfig, LogLevel, init_global_logger};
use open_deveco_lsp::LspManager;
use open_deveco_preview::ArkPreviewService;
use open_deveco_project::ProjectManager;
use open_deveco_syntax::SyntaxManager;
use sandbox::Sandbox;

/// Assemble the local IDE without a desktop SDK, command interpreter or device bridge.
pub fn assemble_services(files: &Path) -> CoreResult<AppServices> {
    assemble_with_terminal(files, None)
}

/// Only inject a PTY granted by the developer host. Ordinary ArkUI abilities
/// use the paired terminal and never try to launch a system shell.
pub fn assemble_with_terminal(
    files: &Path,
    terminal: Option<Arc<dyn open_deveco_core::TerminalService>>,
) -> CoreResult<AppServices> {
    if !files.is_absolute() {
        return Err(CoreError::InvalidInput(
            "Ability filesDir must be absolute".into(),
        ));
    }
    let paths = open_deveco_core::AppPaths::harmonyos(files);
    let root = paths.data_dir;
    let projects = paths.default_projects_dir;
    for dir in [&root, &projects] {
        std::fs::create_dir_all(dir).map_err(|e| CoreError::Internal(e.to_string()))?;
    }
    let project = Arc::new(
        ProjectManager::with_db_path(root.join("projects.db")).with_project_directory(projects),
    );
    let level = project
        .load_log_level()?
        .as_deref()
        .and_then(LogRecordLevel::parse_str)
        .map(LogLevel::from_record_level)
        .unwrap_or(LogLevel::Error);
    let log = init_global_logger(LogConfig {
        log_dir: paths.log_dir,
        level,
        ..Default::default()
    })?;
    let sandbox = Arc::new(Sandbox);
    let assistant =
        open_deveco_ai::Assistant::open_sandboxed(paths.config_dir.join("assistant.json"))?;
    let plugins =
        open_deveco_plugin::PluginHost::open(root.join("plugins")).map_err(CoreError::Internal)?;
    let client = Arc::new(open_deveco_companion::Client::new(
        Arc::new(LspManager::in_process()),
        terminal,
    ));
    let syntax: Arc<dyn open_deveco_core::SyntaxService> = Arc::new(SyntaxManager::default());
    project.attach_syntax(syntax.clone());
    Ok(AppServices {
        ai: Some(Arc::new(assistant)),
        plugins: Arc::new(plugins),
        plugin_tools: Arc::new(NoTools),
        syntax,
        lsp: client.clone(),
        sdk: sandbox,
        project,
        preview: Arc::new(ArkPreviewService::in_process()),
        log,
        build: client.clone(),
        device: client.clone(),
        terminal: client.clone(),
        tests: client.clone(),
        profiler: client.clone(),
        dap: client.clone(),
        cj: client.native_toolchain(LanguageId::Cangjie),
        rs: client.native_toolchain(LanguageId::Rust),
        cpp: client.native_toolchain(LanguageId::Cpp),
    })
}

#[cfg(target_env = "ohos")]
mod surface {
    use super::*;
    use nsh_core::{
        element::{Registry, Root},
        prelude::*,
    };
    use nsh_platform_harmonyos as platform;

    #[component]
    fn Ide() -> impl IntoElement {
        let services = platform::files_dir()
            .ok_or_else(|| CoreError::Internal("Ability filesDir unavailable".into()))
            .and_then(|dir| assemble_services(&dir));
        open_deveco_ui::embedded_app(services)
    }

    fn root() -> Root {
        Root::of::<Ide>().app_id("org.harmonycontrib.opendeveco")
    }

    fn ui_sets() -> Vec<Registry> {
        Vec::new()
    }

    platform::app!(rust = ui_sets, root);
}

#[cfg(test)]
mod tests;
