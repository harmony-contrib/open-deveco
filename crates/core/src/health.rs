//! Portable results for environment diagnostics and OHPM resolution.
use serde::Serialize;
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
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OhpmAnalysis {
    pub trees: Vec<OhpmDependencyTree>,
    pub conflicts: Vec<OhpmVersionConflict>,
}
