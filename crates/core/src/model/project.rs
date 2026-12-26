use std::path::PathBuf;

use super::lsp::LanguageId;

/// 鸿蒙工程模块类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ModuleKind {
    Entry,
    Feature,
    Har,
    Hsp,
}

impl ModuleKind {
    /// Concise badge shown beside a module directory in the project tree.
    pub const fn badge(self) -> &'static str {
        match self {
            Self::Entry => "Entry",
            Self::Feature => "Feature",
            Self::Har => "HAR",
            Self::Hsp => "HSP",
        }
    }

    /// Longer type name used by tooltips and module pickers.
    pub const fn tree_label(self) -> &'static str {
        match self {
            Self::Entry => "Entry HAP",
            Self::Feature => "Feature HAP",
            Self::Har => "Static (HAR)",
            Self::Hsp => "Shared (HSP)",
        }
    }

    pub const fn i18n_key(self) -> &'static str {
        match self {
            Self::Entry => "explorer.module_entry",
            Self::Feature => "explorer.module_feature",
            Self::Har => "explorer.module_har",
            Self::Hsp => "explorer.module_hsp",
        }
    }
}

/// Semantic role of a directory root inside a HarmonyOS project.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum ProjectDirectoryRole {
    Source,
    Test,
    Resources,
    Generated,
    Excluded,
}

impl ProjectDirectoryRole {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Source => "source",
            Self::Test => "test",
            Self::Resources => "resources",
            Self::Generated => "generated",
            Self::Excluded => "excluded",
        }
    }

    pub const fn i18n_key(self) -> &'static str {
        match self {
            Self::Source => "explorer.role_source",
            Self::Test => "explorer.role_test",
            Self::Resources => "explorer.role_resources",
            Self::Generated => "explorer.role_generated",
            Self::Excluded => "explorer.role_excluded",
        }
    }
}

/// 工程内单个模块描述。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleInfo {
    pub name: String,
    pub kind: ModuleKind,
    pub root: PathBuf,
    pub targets: Vec<ModuleTargetInfo>,
    pub abilities: Vec<String>,
    pub device_types: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleTargetInfo {
    pub name: String,
    /// An empty mapping makes a production target available to every product.
    pub apply_to_products: Vec<String>,
}

impl ModuleTargetInfo {
    /// Device tests build their own HAP, separate from the product's target.
    pub fn applies_to(&self, product: &str) -> bool {
        self.name != "ohosTest"
            && (self.apply_to_products.is_empty()
                || self.apply_to_products.iter().any(|p| p == product))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProductInfo {
    pub name: String,
    pub signing_config: Option<String>,
    pub bundle_name: Option<String>,
    pub runtime_os: Option<String>,
    pub target_sdk_version: Option<String>,
    pub compile_sdk_version: Option<String>,
    pub compatible_sdk_version: Option<String>,
}

/// Marker paths confirmed by the workspace scanner. No platform tools are run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArkUiXInfo {
    pub bridge: Option<PathBuf>,
    pub config: Option<PathBuf>,
    pub android: Option<PathBuf>,
    pub ios: Option<PathBuf>,
}

/// 工程概要信息。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectInfo {
    pub arkui_x: Option<ArkUiXInfo>,
    pub name: String,
    pub root: PathBuf,
    pub bundle_name: Option<String>,
    pub modules: Vec<ModuleInfo>,
    pub products: Vec<ProductInfo>,
    pub build_modes: Vec<String>,
}

impl ModuleInfo {
    /// Check only product mappings for this module. A missing SDK constraint
    /// in an older profile is not evidence of an unsupported API level.
    pub fn supports_navigation(&self, products: &[ProductInfo]) -> bool {
        !products.iter().any(|p| {
            (self.targets.is_empty() || self.targets.iter().any(|t| t.applies_to(&p.name)))
                && [
                    p.compatible_sdk_version.as_deref(),
                    p.compile_sdk_version.as_deref(),
                ]
                .into_iter()
                .flatten()
                .filter_map(super::ProjectSdkVersion::parse_api)
                .any(|api| api < 12)
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModuleTemplate {
    EmptyAbility,
    FeatureAbility,
    StaticLibrary,
    SharedLibrary,
    /// Legacy native HAR, using the toolchain's default C++ standard.
    NativeCpp,
    /// The argument is the C++ standard, or zero for the toolchain default.
    NativeEntry(u8),
    NativeFeature(u8),
    NativeHar(u8),
    NativeHsp(u8),
    RustNative,
    CangjieInterop,
    AtomicService,
    ArkUiWidget,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewModuleConfig {
    pub template: ModuleTemplate,
    pub ability_name: String,
    pub exported: bool,
    pub name: String,
    /// Parent folder relative to the project root.
    pub directory: PathBuf,
    pub target: String,
    pub products: Vec<String>,
    pub device_types: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageKind {
    Page,
    Navigation,
    Component,
    /// A navigable page exported from a Shared Library (HSP) module.
    Shared,
    /// A reusable component package in a Static Library (HAR) module.
    Package,
    /// A page pre-configured with the Map Kit template.
    Map,
    /// A page pre-configured with the Payment Kit template.
    Payment,
    /// A page pre-configured with the IAP Kit template.
    Iap,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AbilityKind {
    Ui,
    Stage,
    Form,
    Extension(ExtensionAbilityTemplateKind),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ExtensionAbilityTemplateKind {
    #[default]
    EmbeddedUi,
    Ui,
    Backup,
    WorkScheduler,
    Service,
    DataShare,
    Driver,
    RemoteNotification,
    Agent,
    AgentUi,
}

impl ExtensionAbilityTemplateKind {
    pub const ALL: [Self; 10] = [
        Self::EmbeddedUi,
        Self::Ui,
        Self::Backup,
        Self::WorkScheduler,
        Self::Service,
        Self::DataShare,
        Self::Driver,
        Self::RemoteNotification,
        Self::Agent,
        Self::AgentUi,
    ];

    /// Extensions that DevEco 26.0 allows inside a HAR or HSP module.
    pub const HAR_HSP: [Self; 2] = [Self::EmbeddedUi, Self::WorkScheduler];

    pub fn class_name(self) -> &'static str {
        match self {
            Self::EmbeddedUi => "EmbeddedUIExtensionAbility",
            Self::Ui => "UIExtensionAbility",
            Self::Backup => "BackupExtensionAbility",
            Self::WorkScheduler => "WorkSchedulerExtensionAbility",
            Self::Service => "ServiceExtensionAbility",
            Self::DataShare => "DataShareExtensionAbility",
            Self::Driver => "DriverExtensionAbility",
            Self::RemoteNotification => "RemoteNotificationExtensionAbility",
            Self::Agent => "AgentExtensionAbility",
            Self::AgentUi => "AgentUIExtensionAbility",
        }
    }

    pub fn allowed_in(self, kind: ModuleKind) -> bool {
        match kind {
            ModuleKind::Har | ModuleKind::Hsp => Self::HAR_HSP.contains(&self),
            ModuleKind::Entry | ModuleKind::Feature => true,
        }
    }

    pub fn for_module(kind: ModuleKind) -> Vec<Self> {
        Self::ALL
            .into_iter()
            .filter(|extension| extension.allowed_in(kind))
            .collect()
    }
}

/// Kit class templates available from `New -> Kit`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum KitTemplateKind {
    #[default]
    AvSession,
}

impl KitTemplateKind {
    pub const ALL: [Self; 1] = [Self::AvSession];

    pub const fn id(self) -> &'static str {
        match self {
            Self::AvSession => "avsession",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewKitConfig {
    pub module: String,
    pub name: String,
    pub template: KitTemplateKind,
    /// Relative to the module's `src/main/ets` directory.
    pub directory: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewNapiConfig {
    pub module: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewWorkerConfig {
    pub module: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewStartupTaskConfig {
    pub module: String,
    pub name: String,
    pub run_on_task_pool: bool,
    pub dependencies: Vec<String>,
    pub wait_on_main_thread: bool,
    pub exclude_from_auto_start: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum InsightIntentMode {
    #[default]
    Foreground,
    Background,
    UiExtension,
    ServiceExtension,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewInsightIntentConfig {
    pub module: String,
    pub name: String,
    pub domain: String,
    pub version: String,
    pub ability: String,
    pub mode: InsightIntentMode,
    pub input_params: Vec<serde_json::Value>,
    pub output_params: Vec<serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewPageConfig {
    pub module: String,
    pub kind: PageKind,
    pub name: String,
    /// Relative to the module's src/main/ets.
    pub directory: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewAbilityConfig {
    pub module: String,
    pub kind: AbilityKind,
    pub exported: bool,
    pub name: String,
    /// Relative to the module's src/main/ets.
    pub directory: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScaffoldResult {
    pub project: ProjectInfo,
    /// Source file to reveal after creation.
    pub file: PathBuf,
    pub changed_files: Vec<PathBuf>,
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

/// A single inspection finding and the source revision on which it is based.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnusedResource {
    pub file: PathBuf,
    pub line: u32,
    pub kind: String,
    pub name: String,
    pub revision: [u8; 32],
}

/// 文件结构大纲符号（用于左侧 Structure 面板）。
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct OutlineSymbol {
    pub name: String,
    pub kind: String,
    pub line: u32,
    pub depth: usize,
    #[serde(default)]
    pub start_line: Option<u32>,
    #[serde(default)]
    pub end_line: Option<u32>,
    #[serde(default)]
    pub range_exact: bool,
}

/// SDK 与工具链路径配置（持久化至本地 SQLite settings 表）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ToolchainSettings {
    pub arkui_x: crate::arkui_x::ArkUiXToolchainSettings,
    pub sdk_path: Option<String>,
    pub arkdown_path: Option<String>,
    /// Optional ohpm-rs executable for standalone Rust native builds only.
    pub ohpm_path: Option<String>,
    pub build_backend: super::BuildBackend,
    /// Optional Hvigor wrapper for builds, Stage previews, releases and Hypium tests.
    pub hvigorw_path: Option<String>,
    pub disable_hvigor_daemon: bool,
    pub disable_build_cache: bool,
    pub build_jobs: Option<std::num::NonZeroU16>,
    pub hdc_path: Option<String>,
    pub node_path: Option<String>,
    pub java_home: Option<String>,
    pub cargo_home: Option<String>,
    pub cangjie_home: Option<String>,
    /// Active build mode and target, scoped to one native job.
    pub native_profile: Option<(String, String)>,
    /// Upper bound for resolving the host module of a native project.
    pub native_workspace: Option<PathBuf>,
    pub cmake: Option<String>,
    pub clangd: Option<String>,
    pub ndk_path: Option<String>,
    pub previewer_path: Option<String>,
}

/// 持久化在本地数据库中的最近项目记录。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecentProjectRecord {
    pub name: String,
    pub root: PathBuf,
    pub bundle_name: Option<String>,
    pub last_opened_ms: i64,
}

/// A read-only dependency or SDK directory. Child paths are relative to this
/// directory, not to an attached workspace folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalLibraryRoot {
    pub name: String,
    pub root: PathBuf,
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
    /// Semantic directory root role for tree badges and folder coloring.
    pub directory_role: Option<ProjectDirectoryRole>,
    /// Set when this directory is a module root declared by build-profile.json5.
    pub module_kind: Option<ModuleKind>,
    /// Best-effort modification time in milliseconds since the Unix epoch.
    pub modified_ms: Option<u64>,
}

/// A standalone scratch file stored outside any project workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScratchFile {
    pub name: String,
    pub path: PathBuf,
    pub language: LanguageId,
}

/// 独立语言工具链模块探测报告（由 `crates/cj`、`crates/rs`、`crates/cpp` 返回）。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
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
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Default, serde::Serialize, serde::Deserialize,
)]
pub enum OhpmDepScope {
    #[default]
    Dependencies,
    DevDependencies,
    DynamicDependencies,
}

/// Package operations translated to ohpm-core options by the build service.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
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
    WebAbility,
    ServiceWidget,
    CloudProgram,
}

impl ProjectTemplateKind {
    pub const ALL: [Self; 8] = [
        Self::EmptyAbility,
        Self::AtomicService,
        Self::NativeCpp,
        Self::RustNative,
        Self::CangjieInterop,
        Self::WebAbility,
        Self::ServiceWidget,
        Self::CloudProgram,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::EmptyAbility => "empty_ability",
            Self::AtomicService => "atomic_service",
            Self::NativeCpp => "native_cpp",
            Self::RustNative => "rust_native",
            Self::CangjieInterop => "cangjie_interop",
            Self::WebAbility => "web_ability",
            Self::ServiceWidget => "service_widget",
            Self::CloudProgram => "cloud_program",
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
    pub options: super::ProjectOptions,
}

/// 工作区全文检索匹配条目（行和 UTF-16 列均从 1 开始）。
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

/// OHPM 包元数据中的源码仓库与版本信息（由注册表详情接口返回）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OhpmPackageDetail {
    pub name: String,
    pub version: String,
    pub repository: Option<String>,
    /// 注册表声明的历史版本，新版本在前。
    pub versions: Vec<String>,
}

/// OHPM 指定版本在注册表元数据中提供的更新日志内容。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OhpmPackageChangelog {
    pub name: String,
    pub version: String,
    /// 缺失 `None` 表示该版本未声明更新日志；`Some` 保留原始 Markdown。
    pub content: Option<String>,
}

/// OHPM 指定版本在注册表元数据中提供的 README 内容。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OhpmPackageReadme {
    pub name: String,
    pub version: String,
    /// 缺失 `None` 表示该版本未声明 README；`Some` 保留原始 Markdown。
    pub content: Option<String>,
    /// 获取 README 内容的源地址，用于限制远程图片的来源。
    pub source_url: Option<String>,
}

/// OHPM 仓库分页搜索结果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OhpmSearchResult {
    pub registry: Option<String>,
    pub total: usize,
    pub page: u32,
    pub pages: usize,
    pub rows: Vec<OhpmRegistryPackage>,
}

/// OHPM 仓库元数据提供的单个分类节点。
///
/// 分类来自注册表的 `tech-map` 元数据，名称按中文与可选英文提供；`packages`
/// 仅包含直接挂在该分类下的包名，子分类通过 `children` 递归展开。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OhpmCategory {
    pub name: String,
    pub name_en: Option<String>,
    pub packages: Vec<String>,
    pub children: Vec<OhpmCategory>,
}

/// OHPM 仓库分类树与分类条目对应的包元数据。
///
/// 当仓库未提供分类元数据（例如自建私服不支持 `tech-map`）时
/// `available` 为 `false`，调用方应提示不可用而不是把筛选结果当作空搜索。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OhpmCategoryCatalog {
    pub registry: Option<String>,
    pub available: bool,
    pub categories: Vec<OhpmCategory>,
    /// 由仓库优选库元数据解析出的包卡片信息，供分类过滤后分页展示。
    pub packages: Vec<OhpmRegistryPackage>,
}

/// OpenHarmony SDK 组件类别（对应 DevEco Studio SDK Manager 分组）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SdkComponentKind {
    Ets,
    Js,
    Native,
    Toolchains,
    Previewer,
    Cangjie,
    /// 官方镜像发布的整包 SDK（包含 Ets/Js/Native/Toolchains/Previewer 全部组件）。
    Bundle,
}

impl SdkComponentKind {
    pub const ALL: [Self; 6] = [
        Self::Ets,
        Self::Js,
        Self::Native,
        Self::Toolchains,
        Self::Previewer,
        Self::Cangjie,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Ets => "ets",
            Self::Js => "js",
            Self::Native => "native",
            Self::Toolchains => "toolchains",
            Self::Previewer => "previewer",
            Self::Cangjie => "cangjie",
            Self::Bundle => "bundle",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Ets => "ArkTS (ets)",
            Self::Js => "JS",
            Self::Native => "Native (NDK)",
            Self::Toolchains => "Toolchains",
            Self::Previewer => "Previewer",
            Self::Cangjie => "Cangjie",
            Self::Bundle => "OpenHarmony SDK (all components)",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        match id.trim().to_ascii_lowercase().as_str() {
            "ets" | "arkts" => Some(Self::Ets),
            "js" => Some(Self::Js),
            "native" | "ndk" => Some(Self::Native),
            "toolchains" | "toolchain" => Some(Self::Toolchains),
            "previewer" => Some(Self::Previewer),
            "cangjie" => Some(Self::Cangjie),
            "bundle" | "sdk" | "full" => Some(Self::Bundle),
            _ => None,
        }
    }
}

/// 在线 SDK 清单中的单个组件包。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SdkPackageInfo {
    pub api_version: String,
    pub component: SdkComponentKind,
    pub name: String,
    pub version: String,
    pub platform: String,
    pub size_bytes: u64,
    pub sha256: String,
    pub url: String,
    pub installed: bool,
    /// Component revision advertised by the installed package metadata.
    pub installed_version: Option<String>,
    /// True only when the candidate is newer than the installed revision.
    pub update_available: bool,
    pub installed_path: Option<PathBuf>,
    pub disk_size_bytes: u64,
}

/// SDK 下载/校验/解压阶段。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SdkDownloadStage {
    Queued,
    Downloading,
    Verifying,
    Extracting,
    Completed,
    Failed,
    Cancelled,
}

impl SdkDownloadStage {
    pub const fn id(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Downloading => "downloading",
            Self::Verifying => "verifying",
            Self::Extracting => "extracting",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }
}

/// SDK 任务实时进度（由后端回调上报）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SdkDownloadProgress {
    pub package_name: String,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub stage: SdkDownloadStage,
    pub message: Option<String>,
}

/// 已安装到本机的 SDK API 版本目录与组件状态。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SdkInstalledVersion {
    pub api_version: String,
    pub root: PathBuf,
    pub components: Vec<SdkComponentKind>,
    pub disk_size_bytes: u64,
}

/// SDK 管理器持久化配置（安装根目录、镜像源与代理）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SdkManagerConfig {
    pub install_dir: Option<String>,
    pub mirror_url: Option<String>,
    pub proxy_url: Option<String>,
    /// 当前选中的已安装 API 版本（用于工具链/HDC/NDK/Previewer 路径切换）。
    pub active_version: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum LanguageBuildAction {
    GenerateBindings,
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

#[derive(Debug, Default, Clone, serde::Serialize, serde::Deserialize)]
pub struct LanguageBuildReport {
    pub success: bool,
    pub diagnostics: Vec<super::Diagnostic>,
    pub artifacts: Vec<PathBuf>,
}

/// An indexed project inside an upstream repository. Opening never runs a project script.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SampleProject {
    pub name: String,
    pub category: String,
    pub repository: String,
    pub path: String,
    pub tags: Vec<String>,
}
