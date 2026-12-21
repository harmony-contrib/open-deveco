use serde::{Deserialize, Serialize};
use std::path::PathBuf;

use super::lsp::Diagnostic;
use super::project::ToolchainSettings;

/// Select the wrapper only for projects that need TypeScript lifecycle hooks.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum BuildBackend {
    #[default]
    Arkdown,
    Hvigor,
}

/// Management commands are separate from user-provided task names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HvigorDaemon {
    Status,
    Stop,
}

/// No module denotes a project task. Target names are relative to the module.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HvigorTask {
    pub module: Option<(String, String)>,
    pub group: String,
    pub name: String,
    pub description: String,
}

impl HvigorTask {
    /// Package type used by the assembly task, if it goes through the build pipeline.
    pub fn assembly_target(&self) -> Option<BuildTarget> {
        match (self.name.as_str(), &self.module) {
            ("assembleApp", None) => Some(BuildTarget::App),
            ("assembleHap", Some(_)) => Some(BuildTarget::Hap),
            ("assembleHsp", Some(_)) => Some(BuildTarget::Hsp),
            ("assembleHar", Some(_)) => Some(BuildTarget::Har),
            _ => None,
        }
    }
}

/// 构建目标类型。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum BuildTarget {
    #[default]
    Hap,
    Hsp,
    Har,
    App,
    ArkUiX(crate::arkui_x::ArkUiXTarget),
}

impl BuildTarget {
    /// Standard HarmonyOS targets. Cross-platform bridges expose their own targets.
    pub const ALL: [Self; 4] = [Self::Hap, Self::Hsp, Self::Har, Self::App];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Hap => "hap",
            Self::Hsp => "hsp",
            Self::Har => "har",
            Self::App => "app",
            Self::ArkUiX(target) => target.as_str(),
        }
    }
}

/// Lifecycle and output kind are independent so rebuild retains the chosen artifact.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum BuildTask {
    #[default]
    Build,
    Clean,
    Rebuild,
    HotReload,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum BuildMode {
    #[default]
    Debug,
    Release,
    Custom(String),
}

impl BuildMode {
    pub fn as_str(&self) -> &str {
        match self {
            Self::Debug => "debug",
            Self::Release => "release",
            Self::Custom(mode) => mode,
        }
    }
}

impl From<&str> for BuildMode {
    fn from(mode: &str) -> Self {
        match mode {
            "debug" => Self::Debug,
            "release" => Self::Release,
            name => Self::Custom(name.to_owned()),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Deployment {
    #[default]
    InstallAndLaunch,
    InstallOnly,
    LaunchOnly,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RunConfiguration {
    pub build_backend: Option<BuildBackend>,
    pub auto_apply: bool,
    pub name: String,
    pub module_name: String,
    pub product_name: String,
    pub target_name: String,
    pub build_mode: BuildMode,
    pub target: BuildTarget,
    pub sign: bool,
    pub extra_args: Vec<String>,
    pub deployment: Deployment,
    pub replace: bool,
    pub auto_dependencies: bool,
    pub auto_webview: bool,
    pub multi_deploy: bool,
    pub deploy_modules: Vec<String>,
    pub install_args: Vec<String>,
    pub specified_ability: bool,
    pub store_as_file: bool,
    pub allow_multiple: bool,
    pub multi_thread_check: bool,
    pub enhanced_error: bool,
    pub debugger: DebuggerType,
    pub symbol_directories: Vec<String>,
    pub show_globals: bool,
    pub lldb_log_packets: bool,
    pub lldb_port: u16,
    pub environment: Vec<(String, String)>,
    pub activate_output: bool,
    pub sync_before_build: bool,
    pub clean_before_build: bool,
    pub sanitizer: Option<Sanitizer>,
    /// Emit source line information with the Hvigor compiler plugin.
    pub debug_line: bool,
    pub black_coverage: bool,
    pub binxo: bool,
    pub ability_name: String,
    pub launch_args: Vec<String>,
}

impl RunConfiguration {
    pub fn supports_debug_line(&self, default_backend: BuildBackend) -> bool {
        self.target == BuildTarget::Hap
            && self.deployment != Deployment::LaunchOnly
            && self.build_backend.unwrap_or(default_backend) == BuildBackend::Hvigor
    }
}

impl Default for RunConfiguration {
    fn default() -> Self {
        Self {
            build_backend: None,
            auto_apply: false,
            name: "entry".into(),
            module_name: "entry".into(),
            product_name: "default".into(),
            target_name: "default".into(),
            build_mode: BuildMode::Debug,
            target: BuildTarget::Hap,
            sign: false,
            extra_args: Vec::new(),
            deployment: Deployment::InstallAndLaunch,
            replace: true,
            auto_dependencies: true,
            auto_webview: false,
            multi_deploy: false,
            deploy_modules: Vec::new(),
            install_args: Vec::new(),
            specified_ability: false,
            store_as_file: false,
            allow_multiple: false,
            multi_thread_check: false,
            enhanced_error: false,
            debugger: DebuggerType::Auto,
            symbol_directories: Vec::new(),
            show_globals: true,
            lldb_log_packets: false,
            lldb_port: 1234,
            environment: Vec::new(),
            activate_output: true,
            sync_before_build: false,
            clean_before_build: false,
            sanitizer: None,
            debug_line: false,
            black_coverage: false,
            binxo: false,
            ability_name: "EntryAbility".into(),
            launch_args: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DebuggerType {
    #[default]
    Auto,
    ArkTs,
    Native,
    Dual,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Sanitizer {
    Address,
    Thread,
    Undefined,
    HardwareAddress,
}

/// A project's profiles and active selection are saved together.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunConfigurations {
    pub items: Vec<RunConfiguration>,
    pub active: usize,
}

impl RunConfigurations {
    pub fn validate(&self) -> crate::CoreResult<()> {
        let mut names = std::collections::HashSet::new();
        if self.active >= self.items.len()
            || self
                .items
                .iter()
                .any(|c| c.name.trim().is_empty() || !names.insert(c.name.trim()))
        {
            return Err(crate::CoreError::InvalidInput(
                "missing active configuration or duplicate/empty name".into(),
            ));
        }
        Ok(())
    }
}

/// 构建产出信息。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BuildArtifact {
    pub target: BuildTarget,
    pub output_path: PathBuf,
    pub signed: bool,
}

/// `build-profile.json5` 中的签名配置项。
#[derive(Clone, Default, PartialEq, Eq)]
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
    pub task: BuildTask,
    /// Resolved module srcPath, which may differ from the logical name.
    pub module_root: Option<PathBuf>,
    pub target_name: String,
    pub build_mode: BuildMode,
    pub extra_args: Vec<String>,
    pub sign: bool,
    pub toolchain: ToolchainSettings,
    pub package_registry: Option<String>,
    pub package_proxy: Option<String>,
    pub environment: Vec<(String, String)>,
    pub sanitizer: Option<Sanitizer>,
    /// Emit source line information with the Hvigor compiler plugin.
    pub debug_line: bool,
    pub black_coverage: bool,
    pub binxo: bool,
}

/// 同步或构建流水线执行结果报告。
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BuildReport {
    pub task_timings: Vec<crate::BuildTaskTiming>,
    /// The deployed HAP has a fresh ArkTS symbol table for quick fixes.
    pub reload_ready: bool,
    pub success: bool,
    pub artifact: Option<BuildArtifact>,
    pub logs: Vec<String>,
    pub diagnostics: Vec<Diagnostic>,
    pub elapsed_ms: u64,
}

impl BuildReport {
    /// Concatenate sequential phases while retaining overlapping spans within each phase.
    pub fn append_timings(&mut self, tasks: Vec<crate::BuildTaskTiming>, elapsed_ms: u64) {
        self.task_timings
            .extend(tasks.into_iter().map(|mut timing| {
                timing.start_ms = timing.start_ms.map(|ms| ms.saturating_add(self.elapsed_ms));
                timing
            }));
        self.elapsed_ms = self.elapsed_ms.saturating_add(elapsed_ms);
    }
}

/// Signed quick fix and the optional map of its changed scripts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HotReloadPatch {
    pub package: PathBuf,
    pub source_map: Option<Vec<u8>>,
}
