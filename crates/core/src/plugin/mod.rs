//! Stable plugin protocol. Depends only on serde, independent of the IDE and Wasm runtime.
mod condition;
mod manifest;
pub mod marketplace;
pub mod point;
pub use manifest::{Json5Schema, PluginManifest, ProjectTemplate};
pub use point::ExtensionPoint;
mod coverage;
pub mod host;
pub mod psi;
pub mod refactor;
pub mod vcs;
pub use coverage::{
    CoverageBranch, CoverageCount, CoverageFile, CoverageFunction, CoverageLine, CoverageSummary,
};
mod report;
pub use report::{
    ChangeKind, TestCase, TestRequest, TestStatus, TestTarget, ToolReport, VcsChange,
};
#[doc(hidden)]
pub mod storage;

#[cfg(feature = "ide")]
mod tools;
#[cfg(feature = "ide")]
pub use tools::{NoTools, ToolAction, ToolRequest, ToolResult, ToolService};

mod catalog;
mod protocol;
mod service;

pub use catalog::Catalog;
pub use condition::{Condition, Context};
pub use protocol::{
    API_VERSION, Action, Annotation, Command, Dependency, DependencyState, Extension,
    GrammarQueries, HOST_API_VERSION, Language, Menu, PluginInfo, Release, Request, Response,
    SCHEMA_VERSION, Setting, Theme,
};
pub use service::{NoPlugins, PluginService};

/// Runtime health of one plugin for diagnostics UI. Counters reset with the host.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct PluginDiagnostic {
    pub id: String,
    pub load_ms: Option<u64>,
    pub last_error: Option<String>,
    pub timeouts: u64,
    pub traps: u64,
}
