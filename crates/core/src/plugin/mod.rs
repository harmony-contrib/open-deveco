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
pub mod ui;
pub mod vcs;
pub mod webview;
pub use coverage::{
    CoverageBranch, CoverageCount, CoverageFile, CoverageFunction, CoverageImport,
    CoverageImportError, CoverageLine, CoverageSummary,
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
    SCHEMA_VERSION, Setting, SettingFormat, SettingScope, SettingType, Theme,
};
pub use service::{NoPlugins, PluginDiagnostic, PluginService};
