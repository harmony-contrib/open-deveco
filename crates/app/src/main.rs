//! `open-deveco-app` 应用装配入口。
//!
//! 仅负责实例化各独立功能 crate 并注入 `AppServices`，再移交 `open-deveco-ui` 启动 GPUI 桌面窗口。

use std::process::ExitCode;
use std::sync::Arc;

use open_deveco_build::BuildRunner;
use open_deveco_core::AppServices;
use open_deveco_dap::DapManager;
use open_deveco_device::DeviceManager;
use open_deveco_lsp::LspManager;
use open_deveco_preview::PlaceholderPreviewService;
use open_deveco_profiler::PlaceholderProfilerService;
use open_deveco_project::ProjectManager;
use open_deveco_ui::{inspect_shell_state, run_gpui_app};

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

fn main() -> ExitCode {
    let services = assemble_services();
    let headless = std::env::args().any(|arg| arg == "--headless");

    if headless {
        return match inspect_shell_state(&services) {
            Ok(state) => {
                println!("Open-DevEco GPUI shell initialized (headless):");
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

    match run_gpui_app(services) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("Failed to launch Open-DevEco GPUI app: {err}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_assembles_all_independent_modules() {
        let services = assemble_services();
        let state = inspect_shell_state(&services).expect("assembled shell should inspect");
        assert_eq!(state.lsp_backend, "lsp-manager(stub)");
        assert_eq!(state.preview_backend, "preview-service(placeholder)");
    }
}
