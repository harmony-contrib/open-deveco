//! `open-deveco-ui` 独立桌面界面模块（基于 GPUI）。
//!
//! 严格遵守 `AGENTS.md` 边界约定：
//! - 仅依赖 `open-deveco-core` 抽象层与 `gpui` / `gpui_platform`，禁止直接依赖后端实现 crate。

mod state;
mod theme;
mod workspace_view;

use gpui::{AppContext, Bounds, TitlebarOptions, WindowBounds, WindowOptions, px, size};
use open_deveco_core::{AppServices, CoreResult};

pub use state::{BottomTab, FileEntry, RightPanelTab, WorkspaceViewState};
pub use workspace_view::IdeWorkspaceView;

/// 后端服务状态快照（可用于无头检查与测试）。
#[derive(Debug, Clone)]
pub struct WorkspaceShellState {
    pub lsp_backend: &'static str,
    pub project_backend: &'static str,
    pub build_backend: &'static str,
    pub device_backend: &'static str,
    pub dap_backend: &'static str,
    pub preview_backend: &'static str,
    pub profiler_backend: &'static str,
}

impl WorkspaceShellState {
    pub fn from_services(services: &AppServices) -> Self {
        Self {
            lsp_backend: services.lsp.name(),
            project_backend: services.project.name(),
            build_backend: services.build.name(),
            device_backend: services.device.name(),
            dap_backend: services.dap.name(),
            preview_backend: services.preview.name(),
            profiler_backend: services.profiler.name(),
        }
    }
}

/// 无头检测服务装配快照（不创建桌面窗口）。
pub fn inspect_shell_state(services: &AppServices) -> CoreResult<WorkspaceShellState> {
    Ok(WorkspaceShellState::from_services(services))
}

/// 启动 GPUI 桌面窗口主事件循环。
pub fn run_gpui_app(services: AppServices) -> CoreResult<()> {
    gpui_platform::application().run(move |cx| {
        let bounds = Bounds::centered(None, size(px(1280.0), px(820.0)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some("Open-DevEco".into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        let services_for_window = services.clone();
        cx.open_window(options, move |_window, cx| {
            cx.new(|_| IdeWorkspaceView::new(services_for_window))
        })
        .expect("failed to open Open-DevEco GPUI window");
        cx.on_window_closed(|cx, _| cx.quit()).detach();
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::Arc;

    use open_deveco_core::{
        BuildArtifact, BuildService, BuildTarget, CoreError, CoreResult, DapService,
        DebugSessionConfig, DebugSessionHandle, DeviceInfo, DeviceService, Diagnostic,
        LanguageId, LspService, PreviewService, PreviewState, ProfileSampleKind, ProfilerService,
        ProjectInfo, ProjectService,
    };

    use super::*;

    struct MockServices;

    impl LspService for MockServices {
        fn name(&self) -> &'static str { "mock-lsp" }
        fn open_document(&self, _: &Path, _: LanguageId, _: &str) -> CoreResult<()> { Ok(()) }
        fn format_document(&self, _: &Path, s: &str) -> CoreResult<String> { Ok(s.to_string()) }
        fn lint_document(&self, _: &Path, _: &str) -> CoreResult<Vec<Diagnostic>> { Ok(vec![]) }
    }

    impl ProjectService for MockServices {
        fn name(&self) -> &'static str { "mock-project" }
        fn detect_project(&self, root: &Path) -> CoreResult<ProjectInfo> {
            Ok(ProjectInfo { name: "mock".into(), root: root.into(), bundle_name: None, modules: vec![] })
        }
        fn resolve_resource(&self, _: &Path, _: &str) -> CoreResult<Option<String>> { Ok(None) }
    }

    impl BuildService for MockServices {
        fn name(&self) -> &'static str { "mock-build" }
        fn sync_project(&self, _: &Path) -> CoreResult<()> { Ok(()) }
        fn build(&self, _: &Path, _: BuildTarget, _: bool) -> CoreResult<BuildArtifact> {
            Err(CoreError::NotImplemented("mock"))
        }
    }

    impl DeviceService for MockServices {
        fn name(&self) -> &'static str { "mock-device" }
        fn list_devices(&self) -> CoreResult<Vec<DeviceInfo>> { Ok(vec![]) }
        fn install_package(&self, _: &str, _: &Path) -> CoreResult<()> { Ok(()) }
    }

    impl DapService for MockServices {
        fn name(&self) -> &'static str { "mock-dap" }
        fn start_session(&self, _: DebugSessionConfig) -> CoreResult<DebugSessionHandle> {
            Err(CoreError::NotImplemented("mock"))
        }
        fn stop_session(&self, _: &DebugSessionHandle) -> CoreResult<()> { Ok(()) }
    }

    impl PreviewService for MockServices {
        fn name(&self) -> &'static str { "mock-preview" }
        fn state(&self) -> PreviewState { PreviewState::Stopped }
        fn start_preview(&self, _: &Path) -> CoreResult<()> { Ok(()) }
        fn stop_preview(&self) -> CoreResult<()> { Ok(()) }
    }

    impl ProfilerService for MockServices {
        fn name(&self) -> &'static str { "mock-profiler" }
        fn start_capture(&self, _: &str, _: ProfileSampleKind) -> CoreResult<()> { Ok(()) }
        fn stop_capture(&self, _: &str) -> CoreResult<()> { Ok(()) }
    }

    #[test]
    fn ui_shell_binds_only_to_core_traits() {
        let mock = Arc::new(MockServices);
        let services = AppServices {
            lsp: mock.clone(),
            project: mock.clone(),
            build: mock.clone(),
            device: mock.clone(),
            dap: mock.clone(),
            preview: mock.clone(),
            profiler: mock,
        };
        let state = inspect_shell_state(&services).expect("inspect should succeed");
        assert_eq!(state.lsp_backend, "mock-lsp");
        assert_eq!(state.profiler_backend, "mock-profiler");
    }
}
