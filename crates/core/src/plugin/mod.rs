//! Stable plugin protocol. Depends only on serde, independent of the IDE and Wasm runtime.
mod condition;
pub mod domain;
mod manifest;
pub mod marketplace;
pub mod point;
pub mod ui;
pub mod zed;
pub use domain::{
    AiContextProviderInput, AiContextProviderManifest, AiContextProviderOutput,
    AiContextProviderPoint, AiContextSnippet, AiInlineCompletionInput, AiInlineCompletionManifest,
    AiInlineCompletionOutput, AiInlineCompletionPoint, AiInlineCompletionSpec, AiToolInput,
    AiToolManifest, AiToolOutput, AiToolPoint, AiToolSpec, BuildBeforeInput,
    DEFAULT_DOMAIN_TIMEOUT_MS, DEFAULT_PRE_HOOK_TIMEOUT_MS, DeviceInspectorActionInput,
    DeviceInspectorActionManifest, DeviceInspectorActionOutput, DeviceInspectorActionPoint,
    DeviceInspectorActionSpec, DeviceInspectorNodePayload, EVENT_BUILD_BEFORE,
    EVENT_DOCUMENT_WILL_SAVE, EVENT_VCS_PRE_COMMIT, MAX_HOOK_TEXT_BYTES, MAX_PRE_HOOK_TIMEOUT_MS,
    MIN_PRE_HOOK_TIMEOUT_MS, POINT_AI_CONTEXT_PROVIDER, POINT_AI_INLINE_COMPLETION, POINT_AI_TOOL,
    POINT_DEVICE_INSPECTOR_ACTION, POINT_IDE_EVENTS, POINT_PREVIEW_INSPECTOR_EXTENSION,
    POINT_PROFILER_ANALYZER, POINT_RUN_CONFIGURATION_TYPE, PluginBeforeLaunchSpec,
    PluginDeviceDecoration, PluginPreviewInspection, PluginProfilerAnalysis, PluginProfilerFinding,
    PluginProfilerPoint, PluginRunConfigAction, PluginRunConfigInput, PluginRunConfigOutput,
    PluginRunConfigurationType, PluginRunFieldKind, PluginRunFieldSpec, PreHookDecision,
    PreHookOutcome, PreviewExtensionSpec, PreviewInspectorDiagnostic, PreviewInspectorInput,
    PreviewInspectorNodeSummary, PreviewInspectorOutput, ProfilerAnalyzerInput,
    ProfilerAnalyzerManifest, ProfilerAnalyzerOutput, ProfilerAnalyzerPoint, ProfilerAnalyzerSpec,
    RunConfigurationTypePoint, VcsPreCommitInput, WillSaveEdit, WillSaveInput, WillSaveOutcome,
    WillSaveOutput, ai_inline_completion_providers, ai_tools, clamp_hook_timeout_ms,
    collect_ai_context, device_inspector_actions, find_run_configuration_type,
    invoke_ai_inline_completion, invoke_ai_tool, invoke_build_before, invoke_document_will_save,
    invoke_vcs_pre_commit, invoke_with_timeout, preview_inspector_extensions, profiler_analyzers,
    run_configuration_types,
};
#[cfg(feature = "ide")]
pub use domain::{
    build_plugin_run_configuration, execute_plugin_run_configuration, match_runnable_configuration,
    run_device_inspector_action, run_preview_inspector_extensions, run_profiler_analyzers,
    validate_plugin_run_configuration,
};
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
