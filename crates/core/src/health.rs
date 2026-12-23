//! Portable results for environment diagnostics and OHPM resolution.
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum CheckGroup {
    Computer,
    Network,
    Tools,
    Sdk,
    Languages,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum HealthStatus {
    Passed,
    Missing,
    Unavailable,
    TimedOut,
    InUse,
    Incomplete,
    Failed,
    Disabled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum HealthAction {
    Toolchains,
    Sdk,
    Registry,
    Proxy,
    None,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EnvironmentCheck {
    pub group: CheckGroup,
    pub name: String,
    pub status: HealthStatus,
    /// Safe version, component or measurement data. Never raw subprocess output.
    pub detail: String,
    pub action: HealthAction,
    /// A working local alternative, never part of the diagnostic archive.
    #[serde(skip)]
    pub suggested_path: Option<PathBuf>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct EnvironmentReport {
    pub checks: Vec<EnvironmentCheck>,
    pub timestamp: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OhpmDependencyNode {
    pub name: String,
    pub requested: String,
    pub resolved: Option<String>,
    pub cycle: bool,
    pub children: Vec<OhpmDependencyNode>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OhpmDependencyTree {
    pub module: String,
    pub lockfile: PathBuf,
    pub dependencies: Vec<OhpmDependencyNode>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OhpmVersionConflict {
    pub name: String,
    pub versions: Vec<String>,
    pub modules: Vec<String>,
    pub current_override: Option<String>,
    pub can_override: bool,
}
/// 本地 advisory feed 命中的安全公告条目。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OhpmAdvisory {
    pub id: String,
    pub package: String,
    pub range: String,
    pub severity: String,
    pub summary: String,
}

/// 依赖包详情：体积、协议、安全公告与本地 README/Changelog。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OhpmPackageInfo {
    pub name: String,
    pub version: String,
    pub description: String,
    pub license: String,
    pub homepage: String,
    pub size_bytes: u64,
    pub readme: String,
    pub changelog: String,
    pub installed: bool,
    pub versions: Vec<String>,
    pub vulnerabilities: Vec<OhpmAdvisory>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OhpmAnalysis {
    pub trees: Vec<OhpmDependencyTree>,
    pub conflicts: Vec<OhpmVersionConflict>,
    /// 以 `name@version` 为键的包元数据。
    pub packages: BTreeMap<String, OhpmPackageInfo>,
}

/// Ordered connection checks. No step restarts the bridge or modifies a target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HdcStep {
    Executable,
    Server,
    Targets,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HdcCheck {
    pub status: HealthStatus,
    pub path: Option<PathBuf>,
    /// Bounded local CLI output. Not included in diagnostic archives.
    pub detail: String,
    pub devices: Vec<crate::DeviceInfo>,
}
