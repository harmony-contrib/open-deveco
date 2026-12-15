//! `open-deveco-desktop` 桌面版宿主入口（Windows / Linux / macOS）。
//!
//! 仅负责实例化各独立功能 crate 并注入 `open-deveco-ui`，再通过对应桌面平台 `nsh-platform-*` 后端启动窗口。

#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

use std::process::ExitCode;
use std::sync::Arc;

use nsh_core::platform::Appearance;
use open_deveco_build::BuildRunner;
use open_deveco_core::AppServices;
use open_deveco_dap::DapManager;
use open_deveco_device::DeviceManager;
use open_deveco_lsp::LspManager;
use open_deveco_preview::PlaceholderPreviewService;
use open_deveco_profiler::PlaceholderProfilerService;
use open_deveco_project::ProjectManager;
use open_deveco_ui::{inspect_shell_state, set_app_services};

#[cfg(target_os = "linux")]
use nsh_platform_linux as platform;
#[cfg(target_os = "macos")]
use nsh_platform_macos as platform;
#[cfg(target_os = "windows")]
use nsh_platform_windows as platform;

fn assemble_services() -> AppServices {
    AppServices {
        lsp: Arc::new(LspManager::new()),
        project: Arc::new(ProjectManager::new()),
        build: Arc::new(BuildRunner::new()),
        device: Arc::new(DeviceManager::new()),
        dap: Arc::new(DapManager::new()),
        preview: Arc::new(PlaceholderPreviewService::new()),
        profiler: Arc::new(PlaceholderProfilerService::new()),
    }
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
fn main() -> ExitCode {
    env_logger::init();
    let services = assemble_services();

    if std::env::args().any(|arg| arg == "--headless") {
        return match inspect_shell_state(&services) {
            Ok(state) => {
                println!("Open-DevEco NSH desktop shell initialized (headless):");
                println!("  lsp      : {}", state.lsp_backend);
                println!("  project  : {}", state.project_backend);
                println!("  build    : {}", state.build_backend);
                println!("  device   : {}", state.device_backend);
                println!("  dap      : {}", state.dap_backend);
                println!("  preview  : {}", state.preview_backend);
                println!("  profiler : {}", state.profiler_backend);
                ExitCode::SUCCESS
            }
            Err(err) => {
                eprintln!("Failed to inspect Open-DevEco shell: {err}");
                ExitCode::FAILURE
            }
        };
    }

    set_app_services(services);
    platform::run_app(
        platform::AppSource::Rust(
            platform::Root::of::<open_deveco_ui::App>().font(open_deveco_ui::LUCIDE_FONT),
        ),
        platform::AppOptions {
            title: "欢迎访问 Open-DevEco".to_owned(),
            #[cfg(any(target_os = "linux", target_os = "windows"))]
            app_id: "com.opendeveco.desktop".to_owned(),
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            icon: dev_icon(),
            size: (1160, 740),
            appearance: Appearance::Dark,
            ..Default::default()
        },
    );
    ExitCode::SUCCESS
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn dev_icon() -> Option<std::path::PathBuf> {
    let exe = std::env::current_exe().ok()?;
    if exe
        .components()
        .any(|c| c.as_os_str().to_string_lossy().ends_with(".app"))
    {
        return None;
    }
    let name = if cfg!(target_os = "windows") {
        "icon.ico"
    } else {
        "icon.png"
    };
    let icon = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../assets")
        .join(name);
    icon.exists().then_some(icon)
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
compile_error!(
    "crates/desktop targets Windows, macOS and Linux; add a dedicated host crate for other targets."
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_assembles_all_independent_modules() {
        let services = assemble_services();
        let state = inspect_shell_state(&services).expect("assembled shell should inspect");
        assert_eq!(state.lsp_backend, "lsp-manager(stub)");
        assert_eq!(state.preview_backend, "preview-service(placeholder)");
    }
}
