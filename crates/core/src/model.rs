use std::path::PathBuf;

/// 支持的语言类型标识。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LanguageId {
    ArkTs,
    TypeScript,
    Json5,
    Cpp,
    Cangjie,
}

/// 诊断严重级别。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiagnosticSeverity {
    Error,
    Warning,
    Information,
    Hint,
}

/// 跨模块传递的代码诊断 DTO。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub file: PathBuf,
    pub line: u32,
    pub column: u32,
    pub severity: DiagnosticSeverity,
    pub code: Option<String>,
    pub message: String,
}

/// 鸿蒙工程模块类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModuleKind {
    Entry,
    Feature,
    Har,
    Hsp,
}

/// 工程内单个模块描述。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleInfo {
    pub name: String,
    pub kind: ModuleKind,
    pub root: PathBuf,
    pub targets: Vec<String>,
    pub abilities: Vec<String>,
    pub device_types: Vec<String>,
    pub compile_sdk_version: Option<String>,
    pub compatible_sdk_version: Option<String>,
}

/// 工程概要信息。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectInfo {
    pub name: String,
    pub root: PathBuf,
    pub bundle_name: Option<String>,
    pub modules: Vec<ModuleInfo>,
}

/// `$r('app.xxx.xxx')` 资源索引条目。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourceEntry {
    pub module_name: String,
    pub kind: String,
    pub name: String,
    pub resource_expr: String,
    pub value: String,
    pub qualifier: String,
    pub file_path: PathBuf,
    pub line: u32,
}

/// 文件结构大纲符号（用于左侧 Structure 面板）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutlineSymbol {
    pub name: String,
    pub kind: String,
    pub line: u32,
    pub depth: usize,
}

/// SDK 与工具链路径配置（持久化至本地 SQLite settings 表）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ToolchainSettings {
    pub sdk_path: Option<String>,
    pub ohpm_path: Option<String>,
    pub hvigorw_path: Option<String>,
    pub hdc_path: Option<String>,
    pub node_path: Option<String>,
    pub java_home: Option<String>,
}

/// 持久化在本地数据库中的最近项目记录。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecentProjectRecord {
    pub name: String,
    pub root: PathBuf,
    pub bundle_name: Option<String>,
    pub last_opened_ms: i64,
}

/// 工程目录树节点（对应真实磁盘目录与文件）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectTreeItem {
    pub relative_path: String,
    pub name: String,
    pub parent_relative_path: Option<String>,
    pub depth: usize,
    pub is_dir: bool,
    pub language: Option<LanguageId>,
}

/// 构建目标类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuildTarget {
    Hap,
    Hsp,
    App,
}

/// 构建产出信息。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildArtifact {
    pub target: BuildTarget,
    pub output_path: PathBuf,
    pub signed: bool,
}

/// 设备连接状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceState {
    Online,
    Offline,
    Unauthorized,
}

/// 已连接的真机或模拟器信息。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceInfo {
    pub id: String,
    pub name: String,
    pub is_emulator: bool,
    pub state: DeviceState,
}

/// 调试会话启动配置。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DebugSessionConfig {
    pub device_id: String,
    pub bundle_name: String,
    pub ability_name: Option<String>,
    pub enable_native_lldb: bool,
}

/// 调试会话句柄。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DebugSessionHandle {
    pub session_id: String,
}

/// 实时预览器状态（占位模型）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewState {
    Stopped,
    Starting,
    Running,
}

/// 性能采样类型（占位模型）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProfileSampleKind {
    Cpu,
    Heap,
    Trace,
}

/// 跨模块日志记录等级（默认 `Error`，支持运行期设置切换）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum LogRecordLevel {
    Info = 0,
    Warning = 1,
    #[default]
    Error = 2,
}

impl LogRecordLevel {
    pub const ALL: [Self; 3] = [Self::Error, Self::Warning, Self::Info];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Error => "error",
        }
    }

    pub fn parse_str(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "info" => Some(Self::Info),
            "warn" | "warning" => Some(Self::Warning),
            "err" | "error" => Some(Self::Error),
            _ => None,
        }
    }
}

/// 全局事件总线消息定义（供各模块向 UI/宿主广播状态）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdeEvent {
    DiagnosticsUpdated {
        file: PathBuf,
        count: usize,
    },
    BuildFinished {
        success: bool,
        summary: String,
    },
    DeviceListChanged {
        count: usize,
    },
    LogLine {
        source: String,
        line: String,
    },
}
