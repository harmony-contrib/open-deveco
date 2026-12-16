use std::path::PathBuf;

use super::lsp::Diagnostic;
use super::project::ToolchainSettings;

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
