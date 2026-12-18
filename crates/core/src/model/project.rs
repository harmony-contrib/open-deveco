use std::path::PathBuf;

use super::lsp::LanguageId;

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
    pub target_products: std::collections::BTreeMap<String, Vec<String>>,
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
    pub products: Vec<String>,
    pub build_modes: Vec<String>,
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
    pub arkdown_path: Option<String>,
    /// Optional ohpm-rs executable for standalone Rust native builds only.
    pub ohpm_path: Option<String>,
    /// Optional SDK PreviewBuild wrapper for Stage previews only.
    pub hvigorw_path: Option<String>,
    pub disable_build_cache: bool,
    pub build_jobs: Option<std::num::NonZeroU16>,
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

/// OHPM 依赖分组作用域（对应 `oh-package.json5` 中的字段）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum OhpmDepScope {
    #[default]
    Dependencies,
    DevDependencies,
    DynamicDependencies,
}

/// Package operations translated to ohpm-core options by the build service.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OhpmOperation {
    Install,
    InstallAll,
    Add {
        scope: OhpmDepScope,
        name: String,
        version: String,
    },
    Remove {
        name: String,
    },
    Update,
}

impl OhpmDepScope {
    pub const ALL: [Self; 3] = [
        Self::Dependencies,
        Self::DevDependencies,
        Self::DynamicDependencies,
    ];

    pub const fn json_key(self) -> &'static str {
        match self {
            Self::Dependencies => "dependencies",
            Self::DevDependencies => "devDependencies",
            Self::DynamicDependencies => "dynamicDependencies",
        }
    }

    pub const fn short_label(self) -> &'static str {
        match self {
            Self::Dependencies => "dependencies",
            Self::DevDependencies => "devDependencies",
            Self::DynamicDependencies => "dynamicDependencies",
        }
    }
}

/// 工程中单个模块/根目录的 `oh-package.json5` 依赖摘要。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OhpmModuleDeps {
    pub module_name: String,
    pub oh_package_path: PathBuf,
    pub package_dir: PathBuf,
    pub local_dependency_roots: Vec<PathBuf>,
    pub dependencies: Vec<(String, String)>,
    pub dev_dependencies: Vec<(String, String)>,
    pub dynamic_dependencies: Vec<(String, String)>,
}

/// 新建工程支持的模板类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ProjectTemplateKind {
    #[default]
    EmptyAbility,
    AtomicService,
    NativeCpp,
    RustNative,
    CangjieInterop,
}

impl ProjectTemplateKind {
    pub const ALL: [Self; 5] = [
        Self::EmptyAbility,
        Self::AtomicService,
        Self::NativeCpp,
        Self::RustNative,
        Self::CangjieInterop,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::EmptyAbility => "empty_ability",
            Self::AtomicService => "atomic_service",
            Self::NativeCpp => "native_cpp",
            Self::RustNative => "rust_native",
            Self::CangjieInterop => "cangjie_interop",
        }
    }
}

/// 新建工程配置参数。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewProjectConfig {
    pub parent_dir: PathBuf,
    pub project_name: String,
    pub bundle_name: String,
    pub template: ProjectTemplateKind,
}

/// 工作区全文检索匹配条目（1-based 行列）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceSearchMatch {
    pub relative_path: String,
    pub full_path: PathBuf,
    pub line: u32,
    pub column: u32,
    pub preview: String,
}

/// 本地历史记录快照条目。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalHistoryEntry {
    pub id: i64,
    pub file_path: String,
    pub timestamp_ms: i64,
    pub label: Option<String>,
    pub byte_len: usize,
    pub content: String,
}

/// Git 单文件提交记录条目。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitCommitEntry {
    pub hash: String,
    pub short_hash: String,
    pub author: String,
    pub date: String,
    pub message: String,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LanguageBuildAction {
    Build,
    Clean,
    Test,
}

pub struct LanguageBuildRequest<'a> {
    /// Directory of the chosen manifest, not necessarily the IDE workspace.
    pub root: &'a std::path::Path,
    pub toolchain: &'a ToolchainSettings,
    pub cancel: &'a std::sync::atomic::AtomicBool,
    pub output: &'a mut dyn FnMut(String),
}

#[derive(Debug, Default, Clone)]
pub struct LanguageBuildReport {
    pub success: bool,
    pub diagnostics: Vec<super::Diagnostic>,
    pub artifacts: Vec<PathBuf>,
}
