//! Public DTOs and version definitions for the Zed Wasm extension runtime.

use serde::{Deserialize, Serialize};

/// Semantic version tracks of the Zed `zed:extension` WIT ABI supported by
/// Open-DevEco.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ZedApiVersion {
    /// `zed_extension_api` `0.0.1..0.0.4`.
    V0_0_1,
    /// `zed_extension_api` `0.0.4..0.0.6`.
    V0_0_4,
    /// `zed_extension_api` `0.0.6..0.1.0`.
    V0_0_6,
    /// `zed_extension_api` `0.1.0..0.2.0`.
    V0_1_0,
    /// `zed_extension_api` `0.2.0..0.3.0`.
    V0_2_0,
    /// `zed_extension_api` `0.3.0..0.4.0`.
    V0_3_0,
    /// `zed_extension_api` `0.4.0..0.5.0`.
    V0_4_0,
    /// `zed_extension_api` `0.5.0..0.6.0`.
    V0_5_0,
    /// `zed_extension_api` `0.6.0..0.8.0` (covers both `0.6.x` and `0.7.x`).
    V0_6_0,
    /// `zed_extension_api` `0.8.0..0.9.0`.
    V0_8_0,
}

impl ZedApiVersion {
    /// Select the compatible WIT ABI track for a parsed `semver::Version`.
    pub fn from_semver(version: &semver::Version) -> Result<Self, String> {
        if version.major != 0 {
            return Err(format!("Unsupported zed:api-version: {version}"));
        }
        match (version.minor, version.patch) {
            (0, 1..=3) => Ok(Self::V0_0_1),
            (0, 4..=5) => Ok(Self::V0_0_4),
            (0, 6..) => Ok(Self::V0_0_6),
            (1, _) => Ok(Self::V0_1_0),
            (2, _) => Ok(Self::V0_2_0),
            (3, _) => Ok(Self::V0_3_0),
            (4, _) => Ok(Self::V0_4_0),
            (5, _) => Ok(Self::V0_5_0),
            (6..=7, _) => Ok(Self::V0_6_0),
            (8, _) => Ok(Self::V0_8_0),
            _ => Err(format!("Unsupported zed:api-version: {version}")),
        }
    }

    /// Representative baseline version for this ABI track.
    pub fn baseline_semver(self) -> semver::Version {
        match self {
            Self::V0_0_1 => semver::Version::new(0, 0, 1),
            Self::V0_0_4 => semver::Version::new(0, 0, 4),
            Self::V0_0_6 => semver::Version::new(0, 0, 6),
            Self::V0_1_0 => semver::Version::new(0, 1, 0),
            Self::V0_2_0 => semver::Version::new(0, 2, 0),
            Self::V0_3_0 => semver::Version::new(0, 3, 0),
            Self::V0_4_0 => semver::Version::new(0, 4, 0),
            Self::V0_5_0 => semver::Version::new(0, 5, 0),
            Self::V0_6_0 => semver::Version::new(0, 6, 0),
            Self::V0_8_0 => semver::Version::new(0, 8, 0),
        }
    }
}

/// Execution budget class for Zed guest calls.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ZedCallKind {
    /// Short interactive hooks (`label-for-*`, `complete-slash-command-argument`,
    /// schema/config lookups, DAP locator translation).
    #[default]
    Interactive,
    /// Long-running install/resolution calls (`init-extension`,
    /// `language-server-command`, `get-dap-binary`, `index-docs`, `run-slash-command`).
    Background,
}

/// Configurable time and fuel ceilings per Zed extension call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ZedCallBudget {
    pub kind: ZedCallKind,
    pub timeout: std::time::Duration,
    pub fuel: u64,
}

impl ZedCallBudget {
    /// Default tight interactive budget (2s wall clock, 100M instructions).
    pub fn interactive() -> Self {
        Self {
            kind: ZedCallKind::Interactive,
            timeout: std::time::Duration::from_secs(2),
            fuel: 100_000_000,
        }
    }

    /// Default cancellable background budget (5 minutes wall clock, 20B instructions).
    pub fn background() -> Self {
        Self {
            kind: ZedCallKind::Background,
            timeout: std::time::Duration::from_secs(300),
            fuel: 20_000_000_000,
        }
    }

    /// Build a custom budget for the supplied call class.
    pub fn custom(kind: ZedCallKind, timeout: std::time::Duration, fuel: u64) -> Self {
        Self {
            kind,
            timeout,
            fuel,
        }
    }
}

impl From<ZedCallKind> for ZedCallBudget {
    fn from(kind: ZedCallKind) -> Self {
        match kind {
            ZedCallKind::Interactive => Self::interactive(),
            ZedCallKind::Background => Self::background(),
        }
    }
}

/// Workspace worktree metadata supplied to Zed guest resource handles.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZedWorktreeSnapshot {
    pub id: u64,
    pub root_path: std::path::PathBuf,
    pub shell_env: Vec<(String, String)>,
}

impl ZedWorktreeSnapshot {
    /// Construct a worktree snapshot rooted at `root_path` with curated env.
    pub fn new(id: u64, root_path: impl Into<std::path::PathBuf>) -> Self {
        Self {
            id,
            root_path: root_path.into(),
            shell_env: Vec::new(),
        }
    }
}

/// Project handle metadata supplied to context-server exports.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ZedProjectSnapshot {
    pub worktree_ids: Vec<u64>,
}

/// Captured guest stdout and stderr bytes from the singleton WASI pipes.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ZedCapturedOutput {
    pub stdout: String,
    pub stderr: String,
}

/// Host operating system reported via `zed:extension/platform`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZedOs {
    Mac,
    Linux,
    Windows,
}

/// Host CPU architecture reported via `zed:extension/platform`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZedArchitecture {
    Aarch64,
    X86,
    X8664,
}

/// Archive extraction format requested by `download-file`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZedDownloadedFileType {
    Bzip2,
    Bzip2Tar,
    Gzip,
    GzipTar,
    Zip,
    Uncompressed,
}

/// Status updates emitted by `set-language-server-installation-status`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ZedLsInstallationStatus {
    None,
    Downloading,
    CheckingForUpdate,
    Failed(String),
}

/// Location tuple supplied to `get-settings`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZedSettingsLocation {
    pub worktree_id: u64,
    pub path: String,
}

/// External command returned by `language-server-command`,
/// `context-server-command`, or passed to `process::run-command`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ZedCommand {
    pub command: String,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
}

/// Child process output returned by `process::run-command`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZedProcessOutput {
    pub status: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// Half-open UTF-8 byte range `[start, end)` used in code labels and sections.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ZedRange {
    pub start: u32,
    pub end: u32,
}

/// Styled code label returned by `labels-for-completions` / `labels-for-symbols`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZedCodeLabel {
    pub code: String,
    pub spans: Vec<ZedCodeLabelSpan>,
    pub filter_range: ZedRange,
}

/// Styled fragment inside a [`ZedCodeLabel`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ZedCodeLabelSpan {
    CodeRange(ZedRange),
    Literal {
        text: String,
        highlight_name: Option<String>,
    },
}

/// LSP completion item forwarded to `labels-for-completions`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZedCompletion {
    pub label: String,
    pub label_details: Option<ZedCompletionLabelDetails>,
    pub detail: Option<String>,
    pub kind: Option<ZedCompletionKind>,
    pub insert_text_format: Option<ZedInsertTextFormat>,
}

/// Extra detail/description attached to a completion label (`v0.2.0+`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZedCompletionLabelDetails {
    pub detail: Option<String>,
    pub description: Option<String>,
}

/// Completion item kind (`zed:extension/lsp`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZedCompletionKind {
    Text,
    Method,
    Function,
    Constructor,
    Field,
    Variable,
    Class,
    Interface,
    Module,
    Property,
    Unit,
    Value,
    Enum,
    Keyword,
    Snippet,
    Color,
    File,
    Reference,
    Folder,
    EnumMember,
    Constant,
    Struct,
    Event,
    Operator,
    TypeParameter,
    Other(i32),
}

/// Completion insert text mode (`zed:extension/lsp`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZedInsertTextFormat {
    PlainText,
    Snippet,
    Other(i32),
}

/// LSP symbol forwarded to `labels-for-symbols`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZedSymbol {
    pub kind: ZedSymbolKind,
    pub name: String,
    pub container_name: Option<String>,
}

/// LSP symbol kind (`zed:extension/lsp`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZedSymbolKind {
    File,
    Module,
    Namespace,
    Package,
    Class,
    Method,
    Property,
    Field,
    Constructor,
    Enum,
    Interface,
    Function,
    Variable,
    Constant,
    String,
    Number,
    Boolean,
    Array,
    Object,
    Key,
    Null,
    EnumMember,
    Struct,
    Event,
    Operator,
    TypeParameter,
    Other(i32),
}

/// Slash command metadata forwarded to completion and execution exports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZedSlashCommand {
    pub name: String,
    pub description: String,
    pub tooltip_text: String,
    pub requires_argument: bool,
}

/// Argument completion returned by `complete-slash-command-argument`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZedSlashCommandCompletion {
    pub label: String,
    pub new_text: String,
    pub run_command: bool,
}

/// Rendered output returned by `run-slash-command`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZedSlashCommandOutput {
    pub text: String,
    pub sections: Vec<ZedSlashCommandSection>,
}

/// Named section inside a [`ZedSlashCommandOutput`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZedSlashCommandSection {
    pub range: ZedRange,
    pub label: String,
}

/// Context server configuration returned by `context-server-configuration`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZedContextServerConfig {
    pub installation_instructions: String,
    pub settings_schema: String,
    pub default_settings: String,
}

/// IP address representation aligned with Zed DAP (`v0.6.0` IPv4 u32 and `v0.8.0` IPv4/IPv6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZedIpAddress {
    V4([u8; 4]),
    V6([u16; 8]),
}

impl From<std::net::IpAddr> for ZedIpAddress {
    fn from(addr: std::net::IpAddr) -> Self {
        match addr {
            std::net::IpAddr::V4(v4) => Self::V4(v4.octets()),
            std::net::IpAddr::V6(v6) => Self::V6(v6.segments()),
        }
    }
}

/// TCP template passed to `dap::resolve-tcp-template` or `debug-task-definition`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ZedTcpArgumentsTemplate {
    pub port: Option<u16>,
    pub host: Option<ZedIpAddress>,
    pub timeout: Option<u64>,
}

/// Resolved TCP transport endpoint for DAP adapters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZedTcpArguments {
    pub port: u16,
    pub host: ZedIpAddress,
    pub timeout: Option<u64>,
}

/// DAP request kind (`launch` or `attach`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZedDebugStartRequest {
    Launch,
    Attach,
}

/// DAP launch/attach request returned by `run-dap-locator` or embedded in [`ZedDebugConfig`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ZedDebugRequest {
    Launch {
        program: String,
        cwd: Option<String>,
        args: Vec<String>,
        envs: Vec<(String, String)>,
    },
    Attach {
        process_id: Option<u32>,
    },
}

/// Generic debug config forwarded to `dap-config-to-scenario`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZedDebugConfig {
    pub label: String,
    pub adapter: String,
    pub request: ZedDebugRequest,
    pub stop_on_entry: Option<bool>,
}

/// Task template shared by `build-task-template` and `resolved-task`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZedTaskTemplate {
    pub label: String,
    pub command: String,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub cwd: Option<String>,
}

/// Build step reference inside a [`ZedDebugScenario`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ZedBuildTaskDefinition {
    ByName(String),
    Template {
        locator_name: Option<String>,
        template: ZedTaskTemplate,
    },
}

/// Debug scenario returned by `dap-config-to-scenario` / `dap-locator-create-scenario`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZedDebugScenario {
    pub label: String,
    pub adapter: String,
    pub build: Option<ZedBuildTaskDefinition>,
    pub config: String,
    pub tcp_connection: Option<ZedTcpArgumentsTemplate>,
}

/// Input definition passed to `get-dap-binary`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZedDebugTaskDefinition {
    pub label: String,
    pub adapter: String,
    pub config: String,
    pub tcp_connection: Option<ZedTcpArgumentsTemplate>,
}

/// Start debugging arguments embedded in [`ZedDebugAdapterBinary`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZedStartDebuggingArguments {
    pub configuration: String,
    pub request: ZedDebugStartRequest,
}

/// Debug adapter spawn description returned by `get-dap-binary`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZedDebugAdapterBinary {
    pub command: Option<String>,
    pub arguments: Vec<String>,
    pub envs: Vec<(String, String)>,
    pub cwd: Option<String>,
    pub connection: Option<ZedTcpArguments>,
    pub request_args: ZedStartDebuggingArguments,
}

/// Status summary for an installed Zed Wasm extension.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZedExtensionStatus {
    pub extension_id: String,
    pub api_version: ZedApiVersion,
    pub initialized: bool,
    pub cancelled: bool,
    pub workdir: std::path::PathBuf,
    pub ls_statuses: Vec<(String, ZedLsInstallationStatus)>,
    pub captured_output: ZedCapturedOutput,
}
