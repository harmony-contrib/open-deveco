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
