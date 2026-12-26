//! Stable plugin protocol. Depends only on serde, independent of the IDE and Wasm runtime.
mod condition;
mod manifest;
pub mod marketplace;
pub mod point;
pub mod ui;
pub mod zed;
pub use manifest::{
    Json5Schema, PluginManifest, ProjectFileTemplate, ProjectFileTemplateFile,
    ProjectFileTemplateGroup, ProjectTemplate, ProjectTemplateV2, TemplateField, TemplateKind,
};
pub use point::ExtensionPoint;
mod coverage;
pub mod host;
pub mod psi;
pub mod refactor;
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
mod source;

pub use catalog::{Catalog, MenuEntry};
pub use condition::{
    Condition, Context, ContextValue, is_reserved_context_key, valid_context_key,
    validate_context_value,
};
pub use protocol::{
    API_VERSION, Action, ActionGroup, Annotation, Command, Dependency, DependencyState, Extension,
    GrammarQueries, HOST_API_VERSION, Language, Menu, PluginInfo, Release, Request, Response,
    SCHEMA_VERSION, Setting, SettingFormat, SettingScope, SettingType, Theme, ThemeAppearance,
    ThemeFontStyle, ThemePlayerColor, ThemeSyntaxStyle,
};
pub use service::{NoPlugins, PluginDiagnostic, PluginService};
pub use source::{PluginSourceIssue, PluginSourceStatus};
pub use zed::{
    DirectoryIconSet, FileIconEntry, IconTheme, PackageFormat, ZedAgentServerManifest,
    ZedAgentServerTarget, ZedCapability, ZedContextServerManifest, ZedDebugAdapterManifest,
    ZedDebugLocatorManifest, ZedExtensionManifest, ZedGrammarManifest,
    ZedIndexedDocsProviderManifest, ZedLanguageConfig, ZedLanguageServerManifest, ZedLibManifest,
    ZedSlashCommandManifest, ZedSnippetsPaths, composite_over, detect_package_format,
    format_hex_rgba, normalize_hex_color, normalize_icon_rel_path, parse_hex_rgba,
    parse_zed_icon_theme_family, parse_zed_theme_family,
};
