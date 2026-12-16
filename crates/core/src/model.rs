use std::path::PathBuf;

/// 支持的语言类型标识。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LanguageId {
    ArkTs,
    TypeScript,
    Json5,
    Cpp,
    Cangjie,
    Rust,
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

/// 编辑器文本位置（0-based 行/列）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct TextPosition {
    pub line: u32,
    pub column: u32,
}

/// 编辑器文本范围（0-based）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct TextRange {
    pub start: TextPosition,
    pub end: TextPosition,
}

/// 代码补全条目类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum CompletionKind {
    Keyword,
    Function,
    Method,
    Class,
    Struct,
    Interface,
    Property,
    Variable,
    Snippet,
    #[default]
    Text,
}

/// 跨模块传递的代码补全建议 DTO。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompletionItem {
    pub label: String,
    pub kind: CompletionKind,
    pub detail: Option<String>,
    pub documentation: Option<String>,
    pub insert_text: Option<String>,
}

/// 跳转到定义位置链接 DTO。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocationLink {
    pub file: PathBuf,
    pub range: TextRange,
}

/// 悬浮提示信息 DTO。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HoverInfo {
    pub contents: String,
    pub range: Option<TextRange>,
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

/// `build-profile.json5` 中的签名配置项（用于 `hap-sign-tool.jar` 本地签名）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SigningConfig {
    pub name: String,
    pub material_type: Option<String>,
    pub store_file: Option<PathBuf>,
    pub store_password: Option<String>,
    pub key_alias: Option<String>,
    pub key_password: Option<String>,
    pub sign_alg: Option<String>,
    pub profile: Option<PathBuf>,
    pub certpath: Option<PathBuf>,
}

/// 构建任务请求参数。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BuildRequest {
    pub workspace_root: PathBuf,
    pub module_name: String,
    pub product_name: String,
    pub target: Option<BuildTarget>,
    pub sign: bool,
    pub toolchain: ToolchainSettings,
}

/// 同步或构建流水线执行结果报告。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BuildReport {
    pub success: bool,
    pub artifact: Option<BuildArtifact>,
    pub logs: Vec<String>,
    pub diagnostics: Vec<Diagnostic>,
    pub elapsed_ms: u64,
}

/// HiLog 日志等级（D/I/W/E/F）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum HiLogLevel {
    Debug = 0,
    #[default]
    Info = 1,
    Warn = 2,
    Error = 3,
    Fatal = 4,
}

impl HiLogLevel {
    pub const fn as_char(self) -> char {
        match self {
            Self::Debug => 'D',
            Self::Info => 'I',
            Self::Warn => 'W',
            Self::Error => 'E',
            Self::Fatal => 'F',
        }
    }

    pub fn parse_char(ch: char) -> Option<Self> {
        match ch.to_ascii_uppercase() {
            'D' => Some(Self::Debug),
            'I' => Some(Self::Info),
            'W' => Some(Self::Warn),
            'E' => Some(Self::Error),
            'F' => Some(Self::Fatal),
            _ => None,
        }
    }
}

/// 结构化 HiLog 单行记录（来自 `hdc shell hilog`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HiLogEntry {
    pub timestamp: String,
    pub pid: u32,
    pub tid: u32,
    pub level: HiLogLevel,
    pub domain: String,
    pub tag: String,
    pub message: String,
    pub raw: String,
}

/// 拉起设备端 Ability 参数。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LaunchConfig {
    pub device_id: String,
    pub bundle_name: String,
    pub ability_name: String,
    pub module_name: Option<String>,
    pub debug_mode: bool,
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

/// 调试适配器后端类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DebugBackendKind {
    #[default]
    ArktsDap,
    LldbDap,
    ArkCdp,
}

/// 源码断点（1-based 行号）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceBreakpoint {
    pub file: PathBuf,
    pub line: u32,
    pub condition: Option<String>,
    pub verified: bool,
}

/// 调试调用栈帧。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DebugStackFrame {
    pub id: i64,
    pub name: String,
    pub file: Option<PathBuf>,
    pub line: u32,
    pub column: u32,
}

/// 调试作用域条目。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DebugScope {
    pub name: String,
    pub variables_reference: i64,
    pub expensive: bool,
}

/// 调试变量值条目。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DebugVariable {
    pub name: String,
    pub value: String,
    pub var_type: Option<String>,
    pub variables_reference: i64,
}

/// 调试会话运行状态。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum DebugSessionStatus {
    #[default]
    Starting,
    Running,
    Paused {
        thread_id: i64,
        reason: String,
    },
    Stopped,
    Error(String),
}

/// 调试会话实时快照（供 UI 调试控制台/栈/变量窗格读取）。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DebugSessionSnapshot {
    pub session_id: String,
    pub backend: DebugBackendKind,
    pub status: DebugSessionStatus,
    pub active_thread_id: Option<i64>,
    pub selected_frame_id: Option<i64>,
    pub frames: Vec<DebugStackFrame>,
    pub scopes: Vec<DebugScope>,
    pub variables: Vec<DebugVariable>,
    pub breakpoints: Vec<SourceBreakpoint>,
    pub console_lines: Vec<String>,
}

/// 调试会话启动配置。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DebugSessionConfig {
    pub device_id: String,
    pub bundle_name: String,
    pub ability_name: Option<String>,
    pub enable_native_lldb: bool,
    pub workspace_root: Option<PathBuf>,
    pub pid: Option<u32>,
    pub local_debug_port: Option<u16>,
    pub toolchain: Option<ToolchainSettings>,
    pub initial_breakpoints: Vec<SourceBreakpoint>,
}

/// 调试会话句柄。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DebugSessionHandle {
    pub session_id: String,
}

/// 独立语言工具链模块探测报告（由 `crates/cj`、`crates/rs`、`crates/cpp` 返回）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanguageToolchainReport {
    pub language: LanguageId,
    pub backend_name: String,
    pub available: bool,
    pub sdk_or_root: Option<PathBuf>,
    pub compiler_path: Option<PathBuf>,
    pub package_manager_path: Option<PathBuf>,
    pub lsp_server_path: Option<PathBuf>,
    pub project_files: Vec<PathBuf>,
    pub notes: String,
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

/// 工程中单个模块/根目录的 `oh-package.json5` 依赖摘要。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OhpmModuleDeps {
    pub module_name: String,
    pub oh_package_path: PathBuf,
    pub package_dir: PathBuf,
    pub dependencies: Vec<(String, String)>,
}

/// OHPM 在线仓库返回的单个包条目（兼容官方与自建私服）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OhpmRegistryPackage {
    pub id: Option<String>,
    pub name: String,
    pub description: String,
    pub org: Option<String>,
    pub author_name: String,
    pub latest_version: String,
    pub license: String,
    pub keywords: Vec<String>,
    pub likes: i64,
    pub popularity: i64,
}

/// OHPM 仓库分页搜索结果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OhpmSearchResult {
    pub total: usize,
    pub page: u32,
    pub pages: usize,
    pub rows: Vec<OhpmRegistryPackage>,
}
