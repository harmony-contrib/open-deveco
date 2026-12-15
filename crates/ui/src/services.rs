use std::path::Path;
use std::sync::{Arc, RwLock};

use open_deveco_core::{
    AppServices, BuildArtifact, BuildService, BuildTarget, CoreError, CoreResult, DapService,
    DebugSessionConfig, DebugSessionHandle, DeviceInfo, DeviceService, Diagnostic, LanguageId,
    LspService, PreviewService, PreviewState, ProfileSampleKind, ProfilerService, ProjectInfo,
    ProjectService, ProjectTreeItem, RecentProjectRecord,
};

static APP_SERVICES: RwLock<Option<AppServices>> = RwLock::new(None);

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

/// 由宿主入口（如 `crates/desktop` 或未来鸿蒙宿主）在启动 UI 前注入后端服务。
pub fn set_app_services(services: AppServices) {
    *APP_SERVICES.write().unwrap_or_else(|e| e.into_inner()) = Some(services);
}

/// 获取当前注入的服务集合；独立运行 UI 测试且未显式注入时回退到内部默认桩。
pub fn app_services() -> AppServices {
    APP_SERVICES
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .unwrap_or_else(fallback_services)
}

/// 无头检测服务装配快照（不创建桌面窗口）。
pub fn inspect_shell_state(services: &AppServices) -> CoreResult<WorkspaceShellState> {
    Ok(WorkspaceShellState::from_services(services))
}

struct FallbackStub;

impl LspService for FallbackStub {
    fn name(&self) -> &'static str {
        "fallback-lsp"
    }
    fn open_document(&self, _: &Path, _: LanguageId, _: &str) -> CoreResult<()> {
        Ok(())
    }
    fn format_document(&self, _: &Path, content: &str) -> CoreResult<String> {
        Ok(content.to_string())
    }
    fn lint_document(&self, _: &Path, _: &str) -> CoreResult<Vec<Diagnostic>> {
        Ok(Vec::new())
    }
}

impl ProjectService for FallbackStub {
    fn name(&self) -> &'static str {
        "fallback-project"
    }
    fn detect_project(&self, root: &Path) -> CoreResult<ProjectInfo> {
        Ok(ProjectInfo {
            name: "open-deveco".into(),
            root: root.to_path_buf(),
            bundle_name: Some("com.opendeveco.sample".into()),
            modules: Vec::new(),
        })
    }
    fn list_recent_projects(&self) -> CoreResult<Vec<RecentProjectRecord>> {
        Ok(Vec::new())
    }
    fn save_recent_project(&self, _: &ProjectInfo) -> CoreResult<()> {
        Ok(())
    }
    fn list_project_files(&self, _: &Path) -> CoreResult<Vec<ProjectTreeItem>> {
        Ok(Vec::new())
    }
    fn read_project_file(&self, _: &Path) -> CoreResult<String> {
        Ok(String::new())
    }
    fn write_project_file(&self, _: &Path, _: &str) -> CoreResult<()> {
        Ok(())
    }
    fn rename_project_file(&self, _: &Path, _: &Path) -> CoreResult<()> {
        Ok(())
    }
    fn resolve_resource(&self, _: &Path, _: &str) -> CoreResult<Option<String>> {
        Ok(None)
    }
}

impl BuildService for FallbackStub {
    fn name(&self) -> &'static str {
        "fallback-build"
    }
    fn sync_project(&self, _: &Path) -> CoreResult<()> {
        Err(CoreError::NotImplemented("hvigorw sync"))
    }
    fn build(&self, _: &Path, _: BuildTarget, _: bool) -> CoreResult<BuildArtifact> {
        Err(CoreError::NotImplemented("hvigorw build"))
    }
}

impl DeviceService for FallbackStub {
    fn name(&self) -> &'static str {
        "fallback-device"
    }
    fn list_devices(&self) -> CoreResult<Vec<DeviceInfo>> {
        Ok(Vec::new())
    }
    fn install_package(&self, _: &str, _: &Path) -> CoreResult<()> {
        Err(CoreError::NotImplemented("hdc install"))
    }
}

impl DapService for FallbackStub {
    fn name(&self) -> &'static str {
        "fallback-dap"
    }
    fn start_session(&self, _: DebugSessionConfig) -> CoreResult<DebugSessionHandle> {
        Err(CoreError::NotImplemented("arkts-dap"))
    }
    fn stop_session(&self, _: &DebugSessionHandle) -> CoreResult<()> {
        Ok(())
    }
}

impl PreviewService for FallbackStub {
    fn name(&self) -> &'static str {
        "fallback-preview"
    }
    fn state(&self) -> PreviewState {
        PreviewState::Stopped
    }
    fn start_preview(&self, _: &Path) -> CoreResult<()> {
        Err(CoreError::NotImplemented("previewer"))
    }
    fn stop_preview(&self) -> CoreResult<()> {
        Ok(())
    }
}

impl ProfilerService for FallbackStub {
    fn name(&self) -> &'static str {
        "fallback-profiler"
    }
    fn start_capture(&self, _: &str, _: ProfileSampleKind) -> CoreResult<()> {
        Err(CoreError::NotImplemented("profiler"))
    }
    fn stop_capture(&self, _: &str) -> CoreResult<()> {
        Ok(())
    }
}

fn fallback_services() -> AppServices {
    let stub = Arc::new(FallbackStub);
    AppServices {
        lsp: stub.clone(),
        project: stub.clone(),
        build: stub.clone(),
        device: stub.clone(),
        dap: stub.clone(),
        preview: stub.clone(),
        profiler: stub,
    }
}
