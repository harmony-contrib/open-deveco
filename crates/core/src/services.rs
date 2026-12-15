use std::path::Path;
use std::sync::Arc;

use crate::error::CoreResult;
use crate::model::{
    BuildArtifact, BuildTarget, DebugSessionConfig, DebugSessionHandle, DeviceInfo, Diagnostic,
    LanguageId, PreviewState, ProfileSampleKind, ProjectInfo, ProjectTreeItem, RecentProjectRecord,
};

/// 语言服务抽象接口（由 `crates/lsp` 实现）。
pub trait LspService: Send + Sync {
    fn name(&self) -> &'static str;
    fn open_document(&self, path: &Path, language: LanguageId, content: &str) -> CoreResult<()>;
    fn format_document(&self, path: &Path, content: &str) -> CoreResult<String>;
    fn lint_document(&self, path: &Path, content: &str) -> CoreResult<Vec<Diagnostic>>;
}

/// 工程识别、持久化与文件树加载抽象接口（由 `crates/project` 实现）。
pub trait ProjectService: Send + Sync {
    fn name(&self) -> &'static str;
    fn detect_project(&self, workspace_root: &Path) -> CoreResult<ProjectInfo>;
    fn list_recent_projects(&self) -> CoreResult<Vec<RecentProjectRecord>>;
    fn save_recent_project(&self, project: &ProjectInfo) -> CoreResult<()>;
    fn list_project_files(&self, workspace_root: &Path) -> CoreResult<Vec<ProjectTreeItem>>;
    fn read_project_file(&self, file_path: &Path) -> CoreResult<String>;
    fn write_project_file(&self, file_path: &Path, content: &str) -> CoreResult<()>;
    fn rename_project_file(&self, old_path: &Path, new_path: &Path) -> CoreResult<()>;
    fn resolve_resource(&self, workspace_root: &Path, resource_expr: &str) -> CoreResult<Option<String>>;
}

/// 构建与签名流水线抽象接口（由 `crates/build` 实现）。
pub trait BuildService: Send + Sync {
    fn name(&self) -> &'static str;
    fn sync_project(&self, workspace_root: &Path) -> CoreResult<()>;
    fn build(&self, workspace_root: &Path, target: BuildTarget, sign: bool) -> CoreResult<BuildArtifact>;
}

/// 设备与模拟器管理抽象接口（由 `crates/device` 实现）。
pub trait DeviceService: Send + Sync {
    fn name(&self) -> &'static str;
    fn list_devices(&self) -> CoreResult<Vec<DeviceInfo>>;
    fn install_package(&self, device_id: &str, package_path: &Path) -> CoreResult<()>;
}

/// 调试适配器抽象接口（由 `crates/dap` 实现）。
pub trait DapService: Send + Sync {
    fn name(&self) -> &'static str;
    fn start_session(&self, config: DebugSessionConfig) -> CoreResult<DebugSessionHandle>;
    fn stop_session(&self, handle: &DebugSessionHandle) -> CoreResult<()>;
}

/// ArkUI Previewer 占位抽象接口（由 `crates/preview` 实现）。
pub trait PreviewService: Send + Sync {
    fn name(&self) -> &'static str;
    fn state(&self) -> PreviewState;
    fn start_preview(&self, entry_file: &Path) -> CoreResult<()>;
    fn stop_preview(&self) -> CoreResult<()>;
}

/// Profiler 性能与内存分析占位抽象接口（由 `crates/profiler` 实现）。
pub trait ProfilerService: Send + Sync {
    fn name(&self) -> &'static str;
    fn start_capture(&self, device_id: &str, kind: ProfileSampleKind) -> CoreResult<()>;
    fn stop_capture(&self, device_id: &str) -> CoreResult<()>;
}

/// 注入到 UI 层的服务聚合容器，保证 `crates/ui` 不直接依赖任何后端具体实现 crate。
#[derive(Clone)]
pub struct AppServices {
    pub lsp: Arc<dyn LspService>,
    pub project: Arc<dyn ProjectService>,
    pub build: Arc<dyn BuildService>,
    pub device: Arc<dyn DeviceService>,
    pub dap: Arc<dyn DapService>,
    pub preview: Arc<dyn PreviewService>,
    pub profiler: Arc<dyn ProfilerService>,
}
