//! The ArkUI surface owns window creation and supplies the application files directory.
mod sandbox;

use std::{path::Path, sync::Arc};

use open_deveco_core::{
    AppServices, CoreError, CoreResult, LanguageId, LogRecordLevel, ProjectService,
    plugin::{NoPlugins, NoTools},
};
use open_deveco_log::{LogConfig, LogLevel, init_global_logger};
use open_deveco_lsp::LspManager;
use open_deveco_preview::ArkPreviewService;
use open_deveco_project::ProjectManager;
use open_deveco_syntax::SyntaxManager;
use sandbox::{Sandbox, Toolchain};

/// Assemble the local IDE without a desktop SDK, command interpreter or device bridge.
pub fn assemble_services(files: &Path) -> CoreResult<AppServices> {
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
    Ok(AppServices {
        ai: None,
        plugins: Arc::new(NoPlugins),
        plugin_tools: Arc::new(NoTools),
        syntax: Arc::new(SyntaxManager::default()),
        lsp: Arc::new(LspManager::in_process()),
        sdk: sandbox.clone(),
        project,
        preview: Arc::new(ArkPreviewService::in_process()),
        log,
        build: sandbox.clone(),
        device: sandbox.clone(),
        terminal: sandbox.clone(),
        tests: sandbox.clone(),
        profiler: sandbox.clone(),
        dap: sandbox,
        cj: Arc::new(Toolchain(LanguageId::Cangjie, "cj")),
        rs: Arc::new(Toolchain(LanguageId::Rust, "rs")),
        cpp: Arc::new(Toolchain(LanguageId::Cpp, "cpp")),
        maintenance: Arc::new(open_deveco_core::NoMaintenance),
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
