//! `open-deveco-core` 公共抽象层。
//!
//! 仅定义跨模块共享的领域 DTO、错误类型与服务 Trait，不包含任何具体业务实现。

#[cfg(feature = "ide")]
pub mod ai;
#[cfg(feature = "ide")]
mod analysis;
pub mod arkui_x;
#[cfg(feature = "ide")]
pub mod change_lists;
pub mod cloud;
#[cfg(feature = "ide")]
pub mod codescanner;
#[cfg(feature = "ide")]
pub use codescanner::*;
#[cfg(feature = "ide")]
pub mod cpp;
#[cfg(feature = "ide")]
pub mod diff;
#[cfg(feature = "ide")]
pub mod editor_support;
#[cfg(feature = "ide")]
pub mod energy;
#[cfg(feature = "ide")]
pub mod git_sync;
#[cfg(feature = "ide")]
pub mod hilog;
#[cfg(feature = "ide")]
pub mod history;
#[cfg(feature = "ide")]
pub mod kit;
#[cfg(feature = "ide")]
mod maintenance;
#[cfg(feature = "ide")]
pub mod mcp;
pub mod plugin;
pub mod plugin_dap_ai;
pub mod plugin_lsp;
#[cfg(feature = "ide")]
pub use analysis::*;
#[cfg(feature = "ide")]
pub use maintenance::*;
pub use plugin_dap_ai::*;
pub use plugin_lsp::*;

#[cfg(feature = "ide")]
pub mod path;
#[cfg(feature = "ide")]
pub use path::AppPaths;

#[cfg(feature = "ide")]
pub mod error;
#[cfg(feature = "ide")]
mod faultlog;
#[cfg(feature = "ide")]
pub use faultlog::{CrashStackFrame, FaultLogOptions, SymbolicatedFaultLog};
#[cfg(feature = "ide")]
mod health;
#[cfg(feature = "ide")]
pub mod migration;
#[cfg(feature = "ide")]
pub mod model;
#[cfg(feature = "ide")]
pub mod ohpm;
#[cfg(feature = "ide")]
pub use model::{
    CustomizationPreferences, DeveloperToolPreferences, EditorOptions, GraphicsCaptureScope,
    GraphicsProfilerPreferences,
};
#[cfg(feature = "ide")]
pub use model::{DocLink, DocMetadata, DocumentationInfo, QuickDefinition, TypeInfo};
#[cfg(feature = "ide")]
pub mod transfer;
#[cfg(feature = "ide")]
pub mod whitescan;
#[cfg(feature = "ide")]
pub use model::{
    ApplicationAgentPreferences, ArchivedRelease, ArkOptions, Bookmark, BreadcrumbPosition,
    BreadcrumbSymbol, ExternalNativeOptions, IdePreferences, InspectionProfileDocument,
    InspectionProfileRule, InspectionRuleOverride, InspectionScope, ModuleBuildOptions,
    NativeLibOptions, NotificationPreferences, Obfuscation, ProgrammingAgentPreferences,
    ProjectOpening, ProjectStructureSnapshot, PullStrategy, ReleaseArchive, ReleaseModule,
    ReleasePlan, SampleProject, StructureModule, StructureSymbol, StructureTarget, WelcomeSettings,
};
#[cfg(feature = "ide")]
pub use model::{BOOKMARK_MNEMONICS, bookmark_mnemonic};
#[cfg(feature = "ide")]
pub use model::{ManifestCatalog, ManifestKind, NewWidgetConfig, WidgetTemplate};
#[cfg(feature = "ide")]
pub use whitescan::*;
#[cfg(feature = "ide")]
pub mod references;
#[cfg(feature = "ide")]
pub use references::{
    CheckState, RefactorConflict, RefactorConflictKind, RefactorFilePreview, RefactorPreview,
    ReferenceFilter, ReferenceNodeKind, ReferencePosition, ReferenceSelection, ReferenceTreeNode,
    ReferenceUsage, ReferenceViewMode, RenameOptions, UsageKind, build_refactor_preview,
    build_source_plan_preview, export_references, highlight_parts, module_name,
    reference_group_ids, reference_group_usages, reference_tree, selected_workspace_edit,
    tri_state,
};
#[cfg(feature = "ide")]
pub mod profile;
#[cfg(feature = "ide")]
pub use health::*;
#[cfg(feature = "ide")]
pub use profile::{
    AllocationSite, FlameNode, FrameMetric, HeapClass, HeapDominator, HeapEdges,
    HeapSnapshotReport, LaunchStage, MonitorSample, PROFILE_SCENARIO_TEMPLATES, ProfileArtifact,
    ProfilePoint, ProfileRecorder, ProfileScenarioLane, ProfileScenarioParameter,
    ProfileScenarioTemplate, ProfileTarget, TraceSpan, profile_scenario,
};
#[cfg(feature = "ide")]
mod cloud_test;
#[cfg(feature = "ide")]
pub use cloud_test::*;
#[cfg(feature = "ide")]
mod quality;
#[cfg(feature = "ide")]
pub use quality::*;
#[cfg(feature = "ide")]
pub mod services;
#[cfg(feature = "ide")]
mod task;
#[cfg(feature = "ide")]
pub use task::TaskContext;
#[cfg(feature = "ide")]
pub mod source;
#[cfg(feature = "ide")]
mod theme;
#[cfg(feature = "ide")]
pub use theme::{
    ColorScheme, THEME_BASE_JSON, THEME_SURFACE_ROLES, ThemeColors, ThemeDocument, ThemeMode,
    ThemeSettings, ThemeUpdate,
};
#[cfg(feature = "ide")]
mod workbench;
#[cfg(feature = "ide")]
pub use workbench::{
    DockMode, DockSlot, KeymapPreset, KeymapSettings, LayoutDeleteError, LayoutNameError,
    LayoutRenameError, LayoutSettings, NamedLayout, ToolPlacement, WorkspaceDock, WorkspacePanel,
    WorkspaceSession, WorkspaceSplit, WorkspaceTab,
};
#[cfg(feature = "ide")]
mod syntax;
#[cfg(feature = "ide")]
pub use syntax::{LexicalRanges, NoSyntax, SyntaxRegion, SyntaxService, SyntaxStructure};

#[cfg(feature = "ide")]
pub use editor_support::{
    BlankLineRules, CopyrightSettings, CopyrightUpdate, EditorConfigOptions, EndOfLine,
    IndentStyle, MAX_BLANK_LINES, TodoMatch, TodoPattern, detect_indent, encode_blank_lines,
    normalize_blank_lines,
};
#[cfg(feature = "ide")]
pub use error::{CoreError, CoreResult};
#[cfg(feature = "ide")]
mod inspection;
#[cfg(feature = "ide")]
pub use inspection::*;
#[cfg(feature = "ide")]
pub use model::{
    AbilityKind, ApiMigrationReport, ApiMigrationRequest, ArkDebugTarget, ArkUiXInfo,
    BeforeLaunchStep, BindingEdit, BreakpointRuntimeStatus, BreakpointTarget, BuildArtifact,
    BuildBackend, BuildMode, BuildReport, BuildRequest, BuildTarget, BuildTask, BundleDetails,
    BundlePermission, CertificateInfo, CodeAction, CodeLens, CompletionItem, CompletionKind,
    CoverageReportFormat, DataBreakpoint, DebugBackendKind, DebugBreakpoints, DebugCapabilities,
    DebugCommand, DebugExecutionControl, DebugResponse, DebugScope, DebugSessionConfig,
    DebugSessionHandle, DebugSessionSnapshot, DebugSessionStatus, DebugStackFrame, DebugThread,
    DebugVariable, DebuggerType, Deployment, DeviceAppearance, DeviceColorMode, DeviceFileEntry,
    DeviceFilePreview, DeviceFoldPosture, DeviceHardware, DeviceInfo, DeviceInput, DeviceKey,
    DevicePlatform, DeviceProcessInfo, DeviceScreen, DeviceState, Diagnostic, DiagnosticSeverity,
    DocumentHighlight, EditorHighlightStyle, EditorTransform, EmulatorBackend,
    EmulatorCapabilities, EmulatorCommand, EmulatorControl, EmulatorDownload, EmulatorFoldState,
    EmulatorImageInfo, EmulatorInstance, EmulatorInventory, EmulatorKey, EmulatorSensor,
    EmulatorSnapshot, EmulatorSpec, EmulatorStatus, ExceptionBreakpoints, ExpandedTemplate,
    ExtensionAbilityTemplateKind, ExternalLibraryRoot, FaultLogSummary, FileCoverage, FileEdit,
    FileEncoding, FoldingRange, FrameOrigin, GitCommitEntry, GpxPlayback, GutterNavigationKind,
    GutterNavigationMarker, GutterPreviewKind, GutterPreviewMarker, GutterTarget, GutterTestKind,
    GutterTestMarker, HiLogEntry, HiLogLevel, HighlightKind, HitCondition, HotReloadPatch,
    HoverInfo, HvigorDaemon, HvigorTask, IdeEvent, ImageConvertFailure, ImageConvertFormat,
    ImageConvertItem, ImageConvertOptions, ImageConvertPreview, ImageConvertReport,
    ImageConvertRequest, InlayHint, InsightIntentMode, KeyRequest, KitTemplateKind,
    LanguageBuildAction, LanguageBuildReport, LanguageBuildRequest, LanguageId,
    LanguageToolchainReport, LaunchConfig, LaunchJsonImport, LayeredIconRequest, LayeredIconResult,
    LensAction, LinkedEditingRanges, LintChange, LintFormat, LintRuleDocumentation,
    LintRuleExample, LintRuleInfo, LintRuleScope, LiveTemplateItem, LiveTemplateVariables,
    LocalHistoryEntry, LocationLink, LogRecordLevel, MediaKind, MediaPreview, ModuleInfo,
    ModuleKind, ModuleTargetInfo, ModuleTemplate, NewAbilityConfig, NewInsightIntentConfig,
    NewKitConfig, NewModuleConfig, NewNapiConfig, NewPageConfig, NewProjectConfig,
    NewStartupTaskConfig, NewWorkerConfig, OhpmCategory, OhpmCategoryCatalog, OhpmDepScope,
    OhpmModuleDeps, OhpmOperation, OhpmPackageChangelog, OhpmPackageDetail, OhpmPackageReadme,
    OhpmRegistryPackage, OhpmSearchResult, OutlineSymbol, PageKind, ParameterInfo, PluginHighlight,
    PostfixExpansion, PostfixTemplate, PreviewComponentSummary, PreviewDebugTarget, PreviewDevice,
    PreviewDeviceProfile, PreviewEntryProblem, PreviewFailure, PreviewFailureKind, PreviewFrame,
    PreviewInputEvent, PreviewNode, PreviewPreset, PreviewRegion, PreviewReload, PreviewRequest,
    PreviewSnapshot, PreviewState, PreviewTarget, PreviewUpdate, PreviewVariant, ProductInfo,
    ProductSigning, ProfileHotspot, ProfileReport, ProfileSampleKind, ProjectDirectoryRole,
    ProjectInfo, ProjectTemplateKind, ProjectTreeItem, RecentProjectRecord, ResourceCatalog,
    ResourceColorMode, ResourceDelete, ResourceDensity, ResourceDevice, ResourceEdit,
    ResourceEntry, ResourceOrientation, ResourceQualifier, ResourceTable, ResourceTableCell,
    ResourceTableRow, ResourceThumbnail, RunConfiguration, RunConfigurationKind, RunConfigurations,
    Sanitizer, SaveActions, ScaffoldResult, ScratchFile, SdkComponentKind, SdkDownloadProgress,
    SdkDownloadStage, SdkInstalledVersion, SdkManagerConfig, SdkPackageInfo, SearchLexicalScope,
    SemanticToken, SignatureHelp, SignatureInfo, SignatureVerification, SigningApp, SigningConfig,
    SigningSettings, SigningTeam, SourceBreakpoint, StepTarget, SysCapDiagnostic, TemplateContext,
    TemplateTabstop, TestCase, TestEvent, TestEvidence, TestId, TestKind, TestOptions,
    TestReportFormat, TestResult, TestRunReport, TestRunRequest, TestStatus, TestSuite, TextEdit,
    TextPosition, TextRange, ToolchainSettings, TreeSortMode, TreeViewPreferences, UiInspectorNode,
    UiInspectorSnapshot, UiRect, UnusedResource, VariableDisplayOptions, ViewDebuggingFeature,
    WatchAccess, WatchedFileChange, WatchedFileKind, WebPEncodingMode, WorkspaceEdit,
    WorkspaceEditSnapshot, WorkspaceFilePreview, WorkspaceReplacePreview, WorkspaceReplaceReport,
    WorkspaceReplaceRequest, WorkspaceSearchMatch, WorkspaceSearchOptions, WorkspaceSymbol,
    hit_test_ui_nodes, preview_entry_problem, valid_checkpoint_name, valid_hit_condition,
};
#[cfg(feature = "ide")]
pub use model::{
    ApiVersionDistribution, ApiVersionShare, ModuleTargetError, ProjectDevice, ProjectInputError,
    ProjectModel, ProjectOptions, ProjectSdkVersion, ProjectTemplateMeta, RESERVED_MODULE_TARGET,
    RESERVED_SCAFFOLD_IDENTIFIERS, ScaffoldDirectoryError, ScaffoldIdentifierError,
    ScaffoldIdentifierKind, validate_module_target, validate_scaffold_directory,
    validate_scaffold_directory_path, validate_scaffold_identifier,
    validate_scaffold_identifier_for,
};
#[cfg(feature = "ide")]
pub use model::{InspectorEvent, InspectorOptions, InspectorSource, StateBindingEntry};
#[cfg(feature = "ide")]
pub use services::{
    ARKDOWN_NPM_PACKAGE, AppServices, ArkTargetMonitor, BuildService, CompanionService, DapService,
    DebugServer, DeviceService, EmulatorService, LanguageToolchainService, LogService, LspService,
    MIN_ARKDOWN_VERSION, PreviewService, ProfilerService, ProjectService, RemoteSigner, SdkService,
    SigningProvider, TerminalLaunch, TerminalService, TerminalTarget, TestService, ToolInstallPlan,
    is_arkdown_version_outdated, npm_tool_install_plan,
};

#[cfg(all(test, feature = "ide"))]
mod tests {
    use super::*;

    #[test]
    fn core_error_display_is_clear() {
        let err = CoreError::NotImplemented("previewer");
        assert_eq!(err.to_string(), "feature not implemented: previewer");
    }

    #[test]
    fn compares_arkdown_versions_against_minimum() {
        assert!(is_arkdown_version_outdated("0.1.9", "0.1.10"));
        assert!(is_arkdown_version_outdated("arkdown v0.1.9", "0.1.10"));
        assert!(is_arkdown_version_outdated("0.1.10-rc.1", "0.1.10"));
        assert!(!is_arkdown_version_outdated("0.1.10", "0.1.10"));
        assert!(!is_arkdown_version_outdated("0.1.11", "0.1.10"));
        assert!(!is_arkdown_version_outdated("0.2.0", "0.1.10"));
        assert!(!is_arkdown_version_outdated("invalid", "0.1.10"));
    }
}
