//! NSH 响应式应用状态仓库（按领域拆分子模块）。

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::mpsc::Receiver;

use nsh_core::prelude::*;
use open_deveco_core::{
    BreakpointRuntimeStatus, BuildReport, CodeAction, DebugSessionSnapshot, DeviceInfo,
    DeviceState, Diagnostic, DiagnosticSeverity, FoldingRange, HiLogEntry, HiLogLevel,
    IdePreferences, LanguageId, LocationLink, LogRecordLevel, OhpmCategoryCatalog, OhpmModuleDeps,
    OhpmRegistryPackage, OhpmSearchResult, OutlineSymbol, ProjectInfo, RecentProjectRecord,
    ResourceEntry, RunConfigurations, ScratchFile, SdkDownloadProgress, SdkInstalledVersion,
    SdkPackageInfo, SignatureHelp, SourceBreakpoint, ToolchainSettings, WorkspaceSymbol,
};

use crate::i18n::LanguageOption;
use crate::services::app_services;

pub(crate) mod ai;
pub(crate) mod analysis;
pub(crate) mod application_agent;
pub(crate) mod arkui_x;
pub(crate) mod banners;
mod build;
pub(crate) mod build_output;
pub(crate) mod cloud;
pub(crate) mod compound;
pub(crate) mod configurations;
pub(crate) mod cpp;
pub(crate) mod kit;
pub(crate) mod programming_agent;
pub(crate) mod run_output;
pub(crate) use configurations::{
    active_product, active_target, apply_signing, can_debug_active, debug_config, duplicate_active,
    run_config, selected_module_label,
};
pub(crate) mod breadcrumbs;
mod debug;
mod device;
pub(crate) mod dock;
mod editor;
mod groups;
mod presentation;
mod presentation_mode;
pub(crate) use presentation_mode::{
    bind_workspace_window, compact_mode, distraction_free, distraction_free_layout,
    effective_interface, effective_zoom_percent, exit_presentation_mode, exit_zen_mode,
    exit_zen_mode_for_navigation, presentation_assistant_enabled, presentation_mode_active,
    set_presentation_zoom, status_bar_visible, toggle_compact_mode, toggle_distraction_free,
    toggle_presentation_assistant, toggle_presentation_mode, toggle_status_bar,
    toggle_tool_window_bars, toggle_toolbar, toggle_zen_mode, tool_window_bars_visible,
    toolbar_visible, zen_mode_active,
};
#[cfg(test)]
pub(crate) use presentation_mode::{status_bar_preference, toolbar_preference};
pub(crate) mod preview;
pub(crate) mod structure;
pub(crate) mod tasks;
pub(crate) mod tree_ops;
pub(crate) mod tree_view;
pub(crate) use presentation::*;
pub(crate) mod gutter;
pub(crate) use groups::*;
pub(crate) mod emulator;
mod execution;
pub(crate) mod format;
pub(crate) mod git;
pub(crate) mod hilog;
pub(crate) mod hvigor;
pub(crate) mod ide_maintenance;
pub(crate) mod inspection;
pub(crate) mod layouts;
pub(crate) mod loading;
mod lsp;
pub(crate) mod mcp;
pub(crate) mod migration;
pub(crate) mod native;
pub(crate) mod navigation;
pub(crate) mod notices;
mod ohpm;
mod plugin;
pub(crate) mod power_save;
mod project;
pub(crate) mod quality_settings;
mod requests;
pub(crate) mod scaffold;
pub(crate) mod scratch;
mod sdk;
pub(crate) mod session;
mod settings;
pub(crate) mod simulator;
pub(crate) mod source;
#[cfg(feature = "terminal")]
pub(crate) mod terminal;
pub(crate) mod testing;
pub(crate) mod todo;
mod tools;
pub(crate) mod transfer;
pub(crate) mod trust;
pub(crate) use trust::{
    InitialSyncStatus, initial_sync_status, project_trusted, retry_initial_sync,
    revoke_current_project_trust, safe_mode_active, trust_current_project,
};
pub(crate) mod view_debugging;
pub(crate) mod vision;

pub use build::*;
pub use debug::*;
pub use device::*;
pub use editor::*;
pub use execution::*;
pub(crate) use lsp::refactor;
pub(crate) use lsp::save::{ReformatScope, optimize_imports, reformat_file};
pub use lsp::*;
pub use ohpm::*;
pub(crate) use plugin::{plugin_file, split_file_index};
#[cfg(test)]
pub(crate) use plugin::{seed_plugin_editor, seed_plugin_editor_arkts};
#[cfg(test)]
pub(crate) use power_save::set_power_save_mode;
pub(crate) use power_save::{power_save_mode, toggle_power_save_mode};
pub use project::*;
mod resources;
pub(crate) use requests::{cancel_annotations, request_annotations};
pub use resources::*;
pub use sdk::*;
pub use settings::*;
pub(crate) use tools::{
    cancel_tool, coverage_decorations, coverage_importing, coverage_view_visible, discover_tests,
    has_report, import_report, launch_tool, open_coverage_report, report_panel, run_coverage,
    test_document_saved, tool_running,
};

/// How a run configuration presents its output tool window on launch.
///
/// DevEco separates "Activate tool window" (show) from "Focus tool window"
/// (move keyboard focus). Focusing an output window also shows it, so the
/// three effective outcomes are: stay hidden, show without stealing editor
/// focus, or show and focus the output window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum OutputActivation {
    #[default]
    Hidden,
    Show,
    Focus,
}

impl OutputActivation {
    pub(super) fn from_config(config: &open_deveco_core::RunConfiguration) -> Self {
        if config.focus_output {
            Self::Focus
        } else if config.activate_output {
            Self::Show
        } else {
            Self::Hidden
        }
    }

    pub(super) fn show(self) -> bool {
        !matches!(self, Self::Hidden)
    }

    pub(super) fn focus(self) -> bool {
        matches!(self, Self::Focus)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppScreen {
    Welcome,
    Workspace,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WelcomeTab {
    Projects,
    Customize,
    Plugins,
    Diagnose,
    Learn,
}

impl WelcomeTab {
    pub const ALL: [Self; 5] = [
        Self::Projects,
        Self::Customize,
        Self::Plugins,
        Self::Diagnose,
        Self::Learn,
    ];

    pub fn i18n_key(self) -> &'static str {
        match self {
            Self::Projects => "welcome.projects",
            Self::Customize => "welcome.customize",
            Self::Plugins => "plugins.title",
            Self::Diagnose => "welcome.diagnose",
            Self::Learn => "welcome.learn",
        }
    }

    pub fn label(self) -> SharedString {
        nsh_core::t!(self.i18n_key()).into()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecentProject {
    pub name: SharedString,
    pub path: SharedString,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeftToolTab {
    Cloud,
    Project,
    Bookmarks,
    Resource,
    Structure,
    Search,
    Git,
    ProgrammingAgent,
    OhpmIndex,
}

impl LeftToolTab {
    pub const ALL: [Self; 9] = [
        Self::Project,
        Self::Bookmarks,
        Self::Git,
        Self::ProgrammingAgent,
        Self::Structure,
        Self::Resource,
        Self::Search,
        Self::Cloud,
        Self::OhpmIndex,
    ];

    pub const DEFAULT_PINNED: [Self; 5] = [
        Self::Project,
        Self::Git,
        Self::ProgrammingAgent,
        Self::Structure,
        Self::OhpmIndex,
    ];

    pub fn i18n_key(self) -> &'static str {
        match self {
            Self::Project => "tabs.project",
            Self::Bookmarks => "tabs.bookmarks",
            Self::Cloud => "cloud.title",
            Self::Resource => "tabs.resource",
            Self::Structure => "tabs.structure",
            Self::Search => "tabs.search",
            Self::Git => "vcs.commit_tab",
            Self::ProgrammingAgent => "programming_agent.title",
            Self::OhpmIndex => "tabs.ohpm_index",
        }
    }

    pub fn label(self) -> SharedString {
        nsh_core::t!(self.i18n_key()).into()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BottomTab {
    Operation,
    Requestor,
    BuildOutput,
    Run,
    Problems,
    CodeLinter,
    CodeScanner,
    ScreenMirroring,
    Inspector,
    UiGeneration,
    HiLog,
    PreviewerLog,
    Profiler,
    SimulatorProfiler,
    Debug,
    Terminal,
    References,
    Git,
    Reports,
    ApiChange,
    MigrateAssistant,
    Tests,
    Todo,
    Find,
    Services,
}

impl BottomTab {
    pub const ALL: [Self; 25] = [
        Self::Operation,
        Self::Requestor,
        Self::BuildOutput,
        Self::Run,
        Self::Tests,
        Self::Problems,
        Self::CodeLinter,
        Self::CodeScanner,
        Self::ScreenMirroring,
        Self::Inspector,
        Self::UiGeneration,
        Self::HiLog,
        Self::PreviewerLog,
        Self::Profiler,
        Self::SimulatorProfiler,
        Self::Debug,
        Self::Terminal,
        Self::References,
        Self::Git,
        Self::Reports,
        Self::ApiChange,
        Self::MigrateAssistant,
        Self::Todo,
        Self::Find,
        Self::Services,
    ];

    pub const DEFAULT_PINNED: [Self; 8] = [
        Self::BuildOutput,
        Self::Run,
        Self::Debug,
        Self::Profiler,
        Self::HiLog,
        Self::Terminal,
        Self::Problems,
        Self::Git,
    ];

    pub fn i18n_key(self) -> &'static str {
        match self {
            Self::BuildOutput => "tabs.build",
            Self::Run => "tabs.run",
            Self::Operation => "cloud.analyzer",
            Self::Requestor => "cloud.requestor",
            Self::Problems => "tabs.problems",
            Self::CodeLinter => "inspection.linter",
            Self::CodeScanner => "codescanner.title",
            Self::ScreenMirroring => "device_tools.mirror",
            Self::Inspector => "tabs.inspector",
            Self::UiGeneration => "ui_generation.title",
            Self::HiLog => "tabs.hilog",
            Self::PreviewerLog => "panels.preview_logs",
            Self::Profiler => "tabs.profiler",
            Self::SimulatorProfiler => "tabs.simulator_profiler",
            Self::Debug => "tabs.debug",
            Self::Terminal => "tabs.terminal",
            Self::References => "tabs.references",
            Self::Git => "vcs.git",
            Self::ApiChange => "migration.title",
            Self::MigrateAssistant => "migration.migrate_title",
            Self::Reports => "plugin_tools.results",
            Self::Tests => "testing.title",
            Self::Todo => "todo.title",
            Self::Find => "find_window.title",
            Self::Services => "services.title",
        }
    }

    pub fn label(self) -> SharedString {
        nsh_core::t!(self.i18n_key()).into()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RightPanelTab {
    QuickStart,
    Kits,
    Notifications,
    Assistant,
    ApplicationAgent,
    Database,
    Hvigor,
    DeviceFiles,
    Obfuscation,
    Hierarchy,
    IncludeHierarchy,
    ApiReference,
    Documentation,
    Previewer,
    GraphicsProfiler,
    Simulator,
    AppAnalyzer,
    /// Legacy session and host command. Redirected to the bottom tool window.
    Inspector,
}

impl RightPanelTab {
    pub fn i18n_key(self) -> &'static str {
        match self {
            Self::QuickStart => "learn.start",
            Self::Kits => "kit.title",
            Self::Notifications => "interaction.notices",
            Self::Assistant => "ai.title",
            Self::ApplicationAgent => "application_agent.title",
            Self::Database => "sandbox.title",
            Self::DeviceFiles => "device_tools.files",
            Self::Hierarchy => "source.hierarchy",
            Self::IncludeHierarchy => "source.include_hierarchy",
            Self::ApiReference => "source.api",
            Self::Documentation => "documentation.title",
            Self::Hvigor => "hvigor.title",
            Self::Previewer => "tabs.previewer",
            Self::GraphicsProfiler => "tabs.graphics_profiler",
            Self::Simulator => "tabs.simulator",
            Self::Inspector => "tabs.inspector",
            Self::Obfuscation => "release.helper",
            Self::AppAnalyzer => "quality.title",
        }
    }

    pub fn label(self) -> SharedString {
        nsh_core::t!(self.i18n_key()).into()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectTreeNode {
    pub root_path: Option<SharedString>,
    pub id: SharedString,
    pub name: SharedString,
    pub parent_id: Option<SharedString>,
    pub depth: usize,
    pub is_dir: bool,
    pub file_index: Option<usize>,
    pub language: Option<LanguageId>,
    pub directory_role: Option<open_deveco_core::ProjectDirectoryRole>,
    pub module_kind: Option<open_deveco_core::ModuleKind>,
    pub module_unloaded: bool,
    pub modified_ms: Option<u64>,
    /// Source line for a Show Members symbol row.
    pub member_line: Option<u32>,
    pub member_kind: Option<SharedString>,
    /// Row owns expandable children even when it is a file (nesting/members).
    pub expandable: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplitDirection {
    Right,
    Down,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopyPathKind {
    Absolute,
    Relative,
    FileName,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEntry {
    pub full_path: PathBuf,
    pub path: SharedString,
    pub display_name: SharedString,
    pub language: LanguageId,
    pub content: Option<SharedString>,
    pub dirty: bool,
    pub pinned: bool,
}

/// 编辑器悬浮提示（诊断原因 / LSP Hover 内容 / 交互式调试变量卡片）。
#[derive(Debug, Clone, PartialEq)]
pub struct HoverTooltip {
    pub text: SharedString,
    pub x: f32,
    pub y: f32,
    pub debug_var: Option<(open_deveco_core::DebugVariable, u64)>,
    pub has_diagnostics: bool,
    pub symbol: Option<SharedString>,
    pub doc: Option<open_deveco_core::DocumentationInfo>,
    pub doc_pinned: bool,
    pub doc_font: i32,
    pub doc_back: Vec<open_deveco_core::DocumentationInfo>,
    pub doc_forward: Vec<open_deveco_core::DocumentationInfo>,
    position: open_deveco_core::TextPosition,
    split: GroupId,
    file: usize,
    source: SharedString,
}

/// 本地历史快照（供重命名 / Code Action 等批量编辑回退追溯）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalHistorySnapshot {
    pub file: PathBuf,
    pub previous_content: String,
    pub reason: SharedString,
}

#[derive(Clone)]
pub(super) enum StatusText {
    Key(&'static str),
    Custom(SharedString),
    DebugNotice(SharedString),
}

impl StatusText {
    fn resolve(&self) -> SharedString {
        match self {
            Self::Key(k) => nsh_core::t!(k).into(),
            Self::Custom(s) | Self::DebugNotice(s) => s.clone(),
        }
    }
}

pub(super) fn format_err_detail(err: &dyn std::fmt::Display) -> String {
    let raw = err.to_string();
    if let Some(feature) = raw.strip_prefix("feature not implemented: ") {
        format!("{} ({feature})", nsh_core::t!("status.not_impl_prefix"))
    } else {
        raw
    }
}

#[derive(Clone)]
pub(super) struct RemovedBreakpointSnapshot {
    pub(super) path: PathBuf,
    pub(super) restores_to: SharedString,
    pub(super) points: Vec<SourceBreakpoint>,
}

#[derive(Clone)]
pub(super) struct IdeState {
    ui_language: LanguageOption,
    log_level: LogRecordLevel,
    screen: AppScreen,
    welcome_tab: WelcomeTab,
    search_query: String,
    recent_projects: Vec<RecentProject>,
    welcome_notice: Option<SharedString>,
    project: ProjectInfo,
    tree_nodes: Vec<ProjectTreeNode>,
    tree_view: tree_view::ViewState,
    scratches: Vec<ScratchFile>,
    scratch_dialog: scratch::ScratchDialog,
    member_outlines: HashMap<usize, Vec<OutlineSymbol>>,
    module_load_dialog: Option<tree_view::ModuleLoadDraft>,
    collapsed_dirs: HashSet<SharedString>,
    files: Vec<FileEntry>,
    open_tabs: Vec<usize>,
    groups: groups::Groups,
    active_file_index: Option<usize>,
    /// Set when the user opens or selects a file after the tree scan publishes
    /// the file table, so session restoration does not replace that choice.
    workspace_files_interacted: bool,
    split_ratio: Option<f32>,
    split_mode: Option<SplitDirection>,
    split_file_index: Option<usize>,
    rename_target: Option<usize>,
    rename_draft: String,
    rename_error: Option<SharedString>,
    resources: Vec<ResourceEntry>,
    resource_revision: u64,
    outline: Vec<OutlineSymbol>,
    toolchain: ToolchainSettings,
    /// Baseline used to separate local toolchain edits from saved changes.
    toolchain_base: ToolchainSettings,
    /// Last toolchain contents read from or written to durable storage.
    toolchain_persisted: ToolchainSettings,
    preferences: IdePreferences,
    pref_draft: IdePreferences,
    /// Raw text for editable Memory Settings heap fields. Kept separately from
    /// the parsed preference draft so empty and non-integer input stays visible
    /// until the user corrects it.
    memory_draft: settings::MemoryDraft,
    /// Last shared preferences read from or written to durable storage.
    pref_persisted: IdePreferences,
    preference_error: Option<SharedString>,
    toolchain_draft: ToolchainSettings,
    show_settings_modal: bool,
    settings_page: SettingsPage,
    /// Font page's Show Typography Settings disclosure; kept outside the page
    /// so navigating away and back preserves it.
    font_typography_expanded: bool,
    plugin_settings_plugin: Option<String>,
    plugin_settings_section: Option<String>,
    mcp: mcp::ServerState,
    show_device_window: bool,
    creating_entry: bool,
    new_entry_parent_dir: String,
    new_entry_is_dir: bool,
    new_entry_draft: String,
    new_entry_error: Option<SharedString>,
    delete_target_rel: Option<String>,
    active_left_tab: LeftToolTab,
    active_bottom_tab: BottomTab,
    active_right_tab: RightPanelTab,
    compact_pane: Option<editor::CompactPane>,
    dock: dock::Layout,
    maximized_tool: Option<dock::Tool>,
    dock_focus_history: Vec<dock::Tool>,
    hidden_tools_snapshot: Option<dock::HiddenToolsSnapshot>,
    distraction_free: bool,
    presentation_mode: Option<presentation_mode::PresentationMode>,
    zen_mode: Option<presentation_mode::ZenMode>,
    signing_products: Vec<open_deveco_core::ProductSigning>,
    profiles: RunConfigurations,
    compound: compound::State,
    profile_editor: Option<configurations::Editor>,
    profile_delete_confirm: Option<(usize, String)>,
    devices: Vec<DeviceInfo>,
    device_history: Vec<DeviceInfo>,
    device_platforms: std::collections::BTreeMap<String, open_deveco_core::DevicePlatform>,
    device_versions: std::collections::BTreeMap<String, device::DeviceVersionMeta>,
    devices_refreshing: bool,
    device_refresh_error: Option<String>,
    selected_device_id: Option<String>,
    run_devices: Option<Vec<String>>,
    view_debugging: view_debugging::State,
    pending_emulator: Option<String>,
    emulator_revision: u64,
    job: Option<execution::Job>,
    inboxes: Inboxes,
    status_message: StatusText,
    analysis: analysis::History,
    output: build_output::Outputs,
    native_projects: Vec<native::NativeProject>,
    cmake_queue: Vec<native::NativeProject>,
    sync_follow_up_cpp: Option<PathBuf>,
    cpp: cpp::Session,
    native_job: Option<native::Job>,
    native_diagnostics: Vec<Diagnostic>,
    diagnostics: Vec<Diagnostic>,
    navigation: navigation::Navigation,
    formats: format::Formats,
    config_changes: BTreeSet<PathBuf>,
    safe_mode: bool,
    /// Normalized root awaiting the one-time initial sync after explicit trust.
    initial_sync_root: Option<PathBuf>,
    initial_sync_status: trust::InitialSyncStatus,
    sync_error: Option<String>,
    cmake_changes: BTreeSet<PathBuf>,
    banner_dismissed: HashSet<String>,
    simplified_editors: HashSet<PathBuf>,
    binding_revision: u64,
    pending_jump: Option<(u32, u32)>,
    hvigor: Option<hvigor::Listing>,
    hvigor_pending: Option<hvigor::Pending>,
    reload: Option<build::ReloadTarget>,
    watches: Vec<String>,
    exceptions: open_deveco_core::ExceptionBreakpoints,
    native_exceptions: (bool, bool),
    breakpoints: Vec<SourceBreakpoint>,
    removed_line_breakpoints: Vec<RemovedBreakpointSnapshot>,
    cloud: cloud::State,
    debug_tabs: debug_sessions::Sessions,
    debug_view: debug::ViewState,
    debug_snapshot: Option<DebugSessionSnapshot>,
    breakpoint_runtime: debug::DebugBreakpointRuntime,
    debug_eval_input: String,
    debug_console_logs: Vec<SharedString>,
    last_paused_location: Option<(Option<PathBuf>, u32)>,
    ohpm_modules: Vec<OhpmModuleDeps>,
    ohpm_selected_module: usize,
    ohpm_search_query: String,
    ohpm_use_custom_host: bool,
    ohpm_custom_host: String,
    ohpm_custom_host_draft: String,
    ohpm_custom_host_pending: Option<ohpm::PendingCustomHost>,
    ohpm_custom_host_error: Option<SharedString>,
    ohpm_page: u32,
    ohpm_pages: usize,
    ohpm_total: usize,
    kit: kit::State,
    ohpm_confirmation: Option<ohpm::Confirmation>,
    ohpm_result_source: Option<String>,
    ohpm_resolved_source: Option<String>,
    ohpm_result_query: String,
    ohpm_search_serial: u64,
    ohpm_category_state: ohpm::CategoryCatalogState,
    ohpm_category_catalog: OhpmCategoryCatalog,
    ohpm_category_key: Option<ohpm::CategoryKey>,
    ohpm_selected_categories: BTreeSet<String>,
    ohpm_result_categories: BTreeSet<String>,
    ohpm_results: Vec<ohpm::OhpmResultEntry>,
    ohpm_selected_result: Option<ohpm::OhpmResultSelection>,
    ohpm_busy: bool,
    ohpm_notice: Option<SharedString>,
    cursor_line: u32,
    cursor_column: u32,
    folding_ranges: Vec<FoldingRange>,
    reference_results: Vec<LocationLink>,
    reference_symbol: SharedString,
    reference_workspace: lsp::ReferenceWorkspace,
    editing_symbol: bool,
    rename_symbol_old_name: String,
    rename_symbol_new_name: String,
    rename_search_comments: bool,
    rename_search_text: bool,
    rename_symbol_file: Option<PathBuf>,
    rename_symbol_position: Option<(u32, u32)>,
    rename_ranges: Vec<open_deveco_core::TextRange>,
    rename_symbol_error: Option<SharedString>,
    binding_edit: Option<open_deveco_core::BindingEdit>,
    code_actions: Vec<CodeAction>,
    showing_actions: bool,
    signature_help: Option<SignatureHelp>,
    show_workspace_symbol_modal: bool,
    workspace_symbol_query: String,
    workspace_symbol_results: Vec<WorkspaceSymbol>,
    workspace_symbol_status: lsp::WorkspaceSymbolStatus,
    show_recent_locations_modal: bool,
    recent_locations_query: String,
    recent_locations_changed_only: bool,
    recent_locations_selected: usize,
    show_recent_files_modal: bool,
    recent_files_query: String,
    recent_files_changed_only: bool,
    recent_files_selected: usize,
    recent_files_return_focus: crate::controls::viewport::InputFocus,
    show_mnemonic_modal: bool,
    mnemonic_description: String,
    local_history: Vec<LocalHistorySnapshot>,
    hover_tooltip: Option<HoverTooltip>,
    refactoring: Option<refactor::Dialog>,
    refactor_preview: Option<lsp::PreviewSession>,
    undo_prompt: Option<lsp::history::Prompt>,
    plugin_undo: Option<lsp::history::History>,
    plugin_preview: Option<lsp::PluginPreview>,
    ohpm_auto_loaded_root: Option<PathBuf>,
    folders: Vec<PathBuf>,
    git_branch: Option<String>,
    editor_cursor_line: u32,
    editor_cursor_col: u32,
    show_new_project_modal: bool,
    show_clone_repo_modal: bool,
    local_history_modal: Option<HistoryTarget>,
    preview_revision: u64,
    sdk_packages: Vec<SdkPackageInfo>,
    sdk_installed: Vec<SdkInstalledVersion>,
    sdk_selected: Vec<String>,
    sdk_progress: Option<SdkDownloadProgress>,
    sdk_busy: bool,
    sdk_installing: bool,
    sdk_notice: Option<SharedString>,
    sdk_mirror_url: String,
    sdk_mirror_saved: String,
    sdk_config_loaded: bool,
    sdk_active_version: Option<String>,
    settings_history: Vec<settings::SettingsLocation>,
    settings_history_pos: usize,
    settings_query: String,
    settings_search_active: bool,
    settings_modified_only: bool,
    settings_manual_location: Option<settings::SettingsLocation>,
    preview_watched: bool,
}

pub(super) enum BuildJobKind {
    Sync,
    Build,
    Run {
        request: open_deveco_core::BuildRequest,
        additional: Vec<(open_deveco_core::BuildRequest, PathBuf)>,
        launch_pid: Option<u32>,
        profile: String,
        device_id: String,
        bundle_name: String,
        ability_name: String,
    },
    Debug {
        peers: Vec<debug_sessions::Peer>,
        request: open_deveco_core::BuildRequest,
        additional: Vec<(open_deveco_core::BuildRequest, PathBuf)>,
        launch_pid: Option<u32>,
        profile: String,
        device_id: String,
        bundle_name: String,
        ability_name: String,
        output: OutputActivation,
    },
}

pub(super) struct BuildJobOutcome {
    kind: BuildJobKind,
    report: Result<BuildReport, String>,
    deploy_note: Option<Result<String, String>>,
    started_hilog: bool,
    debug_session: Option<Result<DebugSessionSnapshot, String>>,
}

// Keep completion channels on the same workspace state as the activity.
// A menu action and a polling timer may run under different NSH owners.
type Inbox<T> = std::rc::Rc<Mutex<Option<Receiver<T>>>>;

#[derive(Clone, Default)]
struct Inboxes {
    search: Inbox<OhpmSearchOutcome>,
    categories: Inbox<OhpmCategoryOutcome>,
    packages: Inbox<OhpmOpOutcome>,
}

pub(super) struct OhpmSearchOutcome {
    serial: u64,
    source: Option<String>,
    root: PathBuf,
    query: String,
    categories: BTreeSet<String>,
    result: Result<OhpmSearchResult, String>,
}

pub(super) struct OhpmCategoryOutcome {
    key: ohpm::CategoryKey,
    result: Result<OhpmCategoryCatalog, String>,
}

pub(super) struct OhpmOpOutcome {
    root: PathBuf,
    dir: PathBuf,
    manifest: PathBuf,
    project_scope: bool,
    pkg_name: String,
    op: open_deveco_core::OhpmOperation,
    before_deps: Option<open_deveco_core::OhpmModuleDeps>,
    report: Result<BuildReport, String>,
}

pub(super) fn ohpm_search_rx_slot() -> Inbox<OhpmSearchOutcome> {
    state().with_untracked(|s| s.inboxes.search.clone())
}

pub(super) fn ohpm_category_rx_slot() -> Inbox<OhpmCategoryOutcome> {
    state().with_untracked(|s| s.inboxes.categories.clone())
}

pub(super) fn ohpm_op_rx_slot() -> Inbox<OhpmOpOutcome> {
    state().with_untracked(|s| s.inboxes.packages.clone())
}

impl Default for IdeState {
    fn default() -> Self {
        let services = app_services();
        let workspace_root = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let project = ProjectInfo {
            arkui_x: None,
            name: "open-deveco".into(),
            root: workspace_root,
            bundle_name: None,
            modules: Vec::new(),
            products: Vec::new(),
            build_modes: Vec::new(),
        };

        let ui_language = services
            .project
            .load_ui_locale()
            .ok()
            .flatten()
            .and_then(|tag| LanguageOption::from_tag(&tag))
            .unwrap_or_else(crate::i18n::default_language);
        let mut notice: Option<SharedString> = None;
        let recent_projects = match services.project.list_recent_projects() {
            Ok(records) => records.into_iter().map(record_to_recent).collect(),
            Err(err) => {
                // State initialization runs before NSH installs its translations.
                let message = crate::i18n::startup_message(ui_language, "failures.recent");
                notice = Some(format!("{message}: {err}").into());
                Vec::new()
            }
        };

        let mut pref_persisted = services.project.load_preferences().unwrap_or_else(|e| {
            notice = Some(e.to_string().into());
            IdePreferences::default()
        });
        pref_persisted.normalize_file_types();
        let mut preferences = pref_persisted.clone();
        // Older releases stored the HTTP proxy only in SDK Manager. Adopt it
        // before taking the shared draft, so visiting SDK cannot create edits.
        if preferences.http_proxy.is_empty() {
            match services.sdk.load_sdk_manager_config() {
                Ok(config) => preferences.http_proxy = config.proxy_url.unwrap_or_default(),
                Err(error) => log::warn!("Loading legacy SDK proxy: {error}"),
            }
        }
        let toolchain_persisted = services
            .project
            .load_toolchain_settings()
            .unwrap_or_default();
        let mut toolchain = toolchain_persisted.clone();
        if (toolchain.sdk_path.is_none()
            || toolchain.arkdown_path.is_none()
            || toolchain.ohpm_path.is_none()
            || toolchain.hvigorw_path.is_none()
            || toolchain.hdc_path.is_none()
            || toolchain.node_path.is_none()
            || toolchain.java_home.is_none()
            || toolchain.ndk_path.is_none()
            || toolchain.previewer_path.is_none())
            && let Ok(detected) = services.project.detect_toolchain_settings()
        {
            if toolchain.sdk_path.is_none() {
                toolchain.sdk_path = detected.sdk_path;
            }
            if toolchain.arkdown_path.is_none() {
                toolchain.arkdown_path = detected.arkdown_path;
            }
            if toolchain.ohpm_path.is_none() {
                toolchain.ohpm_path = detected.ohpm_path;
            }
            if toolchain.hvigorw_path.is_none() {
                toolchain.hvigorw_path = detected.hvigorw_path;
            }
            if toolchain.hdc_path.is_none() {
                toolchain.hdc_path = detected.hdc_path;
            }
            if toolchain.node_path.is_none() {
                toolchain.node_path = detected.node_path;
            }
            if toolchain.java_home.is_none() {
                toolchain.java_home = detected.java_home;
            }
            if toolchain.ndk_path.is_none() {
                toolchain.ndk_path = detected.ndk_path;
            }
            if toolchain.previewer_path.is_none() {
                toolchain.previewer_path = detected.previewer_path;
            }
        }
        services.device.configure_toolchain(&toolchain);

        let log_level = services
            .project
            .load_log_level()
            .ok()
            .flatten()
            .and_then(|raw| LogRecordLevel::parse_str(&raw))
            .unwrap_or_else(|| services.log.level());
        services.log.set_level(log_level);

        let (ohpm_use_custom_host, ohpm_custom_host) = ohpm::load_persisted_custom_host(&services);
        let ohpm_custom_host_draft = ohpm_custom_host.clone();
        power_save::seed_from_preferences(preferences.power_save_mode);

        let profiles = configurations::defaults(&project);
        let memory_draft =
            settings::MemoryDraft::from_settings(&preferences.developer_tools.memory);
        Self {
            ui_language,
            log_level,
            screen: AppScreen::Welcome,
            welcome_tab: WelcomeTab::Projects,
            search_query: String::new(),
            recent_projects,
            welcome_notice: notice,
            project,
            tree_nodes: Vec::new(),
            tree_view: Default::default(),
            scratches: Vec::new(),
            scratch_dialog: Default::default(),
            member_outlines: HashMap::new(),
            module_load_dialog: None,
            collapsed_dirs: HashSet::new(),
            files: Vec::new(),
            open_tabs: Vec::new(),
            groups: Default::default(),
            active_file_index: None,
            workspace_files_interacted: false,
            split_ratio: None,
            split_mode: None,
            split_file_index: None,
            rename_target: None,
            rename_draft: String::new(),
            rename_error: None,
            resources: Vec::new(),
            resource_revision: 0,
            outline: Vec::new(),
            pref_draft: preferences.clone(),
            preferences,
            memory_draft,
            pref_persisted,
            preference_error: None,
            toolchain_base: toolchain.clone(),
            toolchain_draft: toolchain.clone(),
            toolchain_persisted,
            toolchain,
            show_settings_modal: false,
            settings_page: SettingsPage::Appearance,
            font_typography_expanded: false,
            plugin_settings_plugin: None,
            plugin_settings_section: None,
            mcp: Default::default(),
            show_device_window: false,
            creating_entry: false,
            new_entry_parent_dir: String::new(),
            new_entry_is_dir: false,
            new_entry_draft: String::new(),
            new_entry_error: None,
            delete_target_rel: None,
            active_left_tab: LeftToolTab::Project,
            active_bottom_tab: BottomTab::BuildOutput,
            active_right_tab: RightPanelTab::Previewer,
            compact_pane: None,
            dock: Default::default(),
            maximized_tool: None,
            dock_focus_history: Vec::new(),
            hidden_tools_snapshot: None,
            distraction_free: false,
            presentation_mode: None,
            zen_mode: None,
            signing_products: Vec::new(),
            profiles,
            compound: Default::default(),
            profile_editor: None,
            profile_delete_confirm: None,
            devices: Vec::new(),
            device_history: Vec::new(),
            device_platforms: std::collections::BTreeMap::new(),
            device_versions: std::collections::BTreeMap::new(),
            devices_refreshing: false,
            device_refresh_error: None,
            selected_device_id: None,
            run_devices: None,
            view_debugging: Default::default(),
            pending_emulator: None,
            emulator_revision: 0,
            job: None,
            inboxes: Inboxes::default(),
            status_message: StatusText::Key("status.ready"),
            analysis: Default::default(),
            output: Default::default(),
            native_projects: Vec::new(),
            cmake_queue: Vec::new(),
            sync_follow_up_cpp: None,
            cpp: Default::default(),
            native_job: None,
            native_diagnostics: Vec::new(),
            diagnostics: Vec::new(),
            navigation: Default::default(),
            formats: Default::default(),
            config_changes: BTreeSet::new(),
            safe_mode: false,
            initial_sync_root: None,
            initial_sync_status: trust::InitialSyncStatus::Idle,
            sync_error: None,
            cmake_changes: BTreeSet::new(),
            banner_dismissed: HashSet::new(),
            simplified_editors: HashSet::new(),
            binding_revision: 0,
            pending_jump: None,
            hvigor: None,
            hvigor_pending: None,
            reload: None,
            watches: Vec::new(),
            exceptions: Default::default(),
            native_exceptions: (false, false),
            breakpoints: Vec::new(),
            removed_line_breakpoints: Vec::new(),
            cloud: cloud::State::default(),
            debug_tabs: Default::default(),
            debug_view: Default::default(),
            debug_snapshot: None,
            breakpoint_runtime: Default::default(),
            debug_eval_input: String::new(),
            debug_console_logs: Vec::new(),
            last_paused_location: None,
            ohpm_modules: Vec::new(),
            ohpm_selected_module: 0,
            ohpm_search_query: String::new(),
            ohpm_use_custom_host,
            ohpm_custom_host,
            ohpm_custom_host_draft,
            ohpm_custom_host_pending: None,
            ohpm_custom_host_error: None,
            ohpm_page: 1,
            ohpm_pages: 1,
            ohpm_total: 0,
            kit: Default::default(),
            ohpm_confirmation: None,
            ohpm_result_source: None,
            ohpm_resolved_source: None,
            ohpm_result_query: String::new(),
            ohpm_search_serial: 0,
            ohpm_category_state: Default::default(),
            ohpm_category_catalog: Default::default(),
            ohpm_category_key: None,
            ohpm_selected_categories: BTreeSet::new(),
            ohpm_result_categories: BTreeSet::new(),
            ohpm_results: Vec::new(),
            ohpm_selected_result: None,
            ohpm_busy: false,
            ohpm_notice: None,
            cursor_line: 0,
            cursor_column: 0,
            folding_ranges: Vec::new(),
            reference_results: Vec::new(),
            reference_symbol: SharedString::default(),
            reference_workspace: lsp::ReferenceWorkspace::default(),
            editing_symbol: false,
            rename_symbol_old_name: String::new(),
            rename_symbol_new_name: String::new(),
            rename_search_comments: false,
            rename_search_text: false,
            rename_symbol_file: None,
            rename_symbol_position: None,
            rename_ranges: vec![],
            rename_symbol_error: None,
            binding_edit: None,
            code_actions: Vec::new(),
            showing_actions: false,
            signature_help: None,
            show_workspace_symbol_modal: false,
            workspace_symbol_query: String::new(),
            workspace_symbol_results: Vec::new(),
            workspace_symbol_status: lsp::WorkspaceSymbolStatus::Idle,
            show_recent_locations_modal: false,
            recent_locations_query: String::new(),
            recent_locations_changed_only: false,
            recent_locations_selected: 0,
            show_recent_files_modal: false,
            recent_files_query: String::new(),
            recent_files_changed_only: false,
            recent_files_selected: 0,
            recent_files_return_focus: Default::default(),
            show_mnemonic_modal: false,
            mnemonic_description: String::new(),
            local_history: Vec::new(),
            hover_tooltip: None,
            plugin_undo: None,
            refactoring: None,
            refactor_preview: None,
            undo_prompt: None,
            plugin_preview: None,
            ohpm_auto_loaded_root: None,
            folders: Vec::new(),
            git_branch: None,
            editor_cursor_line: 1,
            editor_cursor_col: 1,
            show_new_project_modal: false,
            show_clone_repo_modal: false,
            local_history_modal: None,
            preview_revision: 0,
            sdk_packages: Vec::new(),
            sdk_installed: Vec::new(),
            sdk_selected: Vec::new(),
            sdk_progress: None,
            sdk_busy: false,
            sdk_installing: false,
            sdk_notice: None,
            sdk_mirror_url: String::new(),
            sdk_mirror_saved: String::new(),
            sdk_config_loaded: false,
            sdk_active_version: None,
            settings_history: vec![settings::SettingsLocation::page(SettingsPage::Appearance)],
            settings_history_pos: 0,
            settings_query: String::new(),
            settings_search_active: false,
            settings_modified_only: false,
            settings_manual_location: Some(settings::SettingsLocation::page(
                SettingsPage::Appearance,
            )),
            preview_watched: false,
        }
    }
}

pub(super) fn record_to_recent(rec: RecentProjectRecord) -> RecentProject {
    RecentProject {
        name: rec.name.into(),
        path: rec.root.display().to_string().into(),
    }
}

pub(crate) fn dialog_open() -> bool {
    state().with(|s| {
        s.show_settings_modal
            || s.profile_editor.is_some()
            || s.profile_delete_confirm.is_some()
            || s.show_new_project_modal
            || s.show_clone_repo_modal
            || s.creating_entry
            || s.cloud.draft.is_some()
            || s.cpp.dialog.is_some()
            || s.rename_target.is_some()
            || s.delete_target_rel.is_some()
            || s.editing_symbol
            || s.showing_actions
            || s.show_workspace_symbol_modal
            || s.show_recent_locations_modal
            || s.show_recent_files_modal
            || s.show_mnemonic_modal
            || s.local_history_modal.is_some()
            || s.module_load_dialog.is_some()
            || s.scratch_dialog.action.is_some()
            || s.refactoring.is_some()
    }) || tree_ops::active_edit().is_some()
        || structure::popup_open()
        || source::visible()
        || source::reference::form().with(|form| form.visible)
}

/// Handle to the window's `IdeState` signal. Updates publish together with
/// any related reactive signals written while the state is borrowed, so
/// observers never read an `IdeState` that `Signal::update` temporarily took
/// out of the graph.
#[derive(Clone, Copy)]
pub(super) struct StateSignal(Signal<IdeState>);

impl std::ops::Deref for StateSignal {
    type Target = Signal<IdeState>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl StateSignal {
    /// Runs `f` on `IdeState` and notifies observers only after the state and
    /// every other signal written by `f` hold their new values again.
    pub(super) fn update(&self, f: impl FnOnce(&mut IdeState)) {
        nsh_core::prelude::batch(|| self.0.update(f));
        if nsh_core::prelude::try_global::<()>().is_some() {
            let enabled = self.0.with_untracked(|s| s.preferences.power_save_mode);
            power_save::sync_from_preferences(enabled);
        }
    }
}

pub(super) fn state() -> StateSignal {
    StateSignal(crate::projects::local::<IdeState>())
}

#[cfg(test)]
pub(crate) fn seed_project_root(root: PathBuf) {
    state().update(|s| s.project.root = root);
}

/// Prepare a Welcome-screen state with no open project for inspection tests.
#[cfg(test)]
pub(crate) fn seed_welcome_inspections_state(recent: Vec<RecentProject>) {
    state().update(|s| {
        s.screen = AppScreen::Welcome;
        s.project.root = PathBuf::from("/previous/project");
        s.preferences = IdePreferences::default();
        s.pref_draft = IdePreferences::default();
        s.memory_draft =
            settings::MemoryDraft::from_settings(&s.preferences.developer_tools.memory);
        s.pref_persisted = IdePreferences::default();
        s.recent_projects = recent;
    });
}

pub(super) fn push_log(s: &mut IdeState, line: impl Into<SharedString>) {
    s.output.push(line.into());
}

#[cfg(test)]
pub(crate) fn check_window_isolation(mut visit: impl FnMut(&mut dyn FnMut(u64))) {
    crate::windows::resources::check_window_isolation(&mut visit);
    let mut slots = Vec::new();
    visit(&mut |id| {
        slots.push(ohpm_op_rx_slot());
        state().update(|s| {
            s.project.root = PathBuf::from(format!("project-{id}"));
            s.open_tabs = vec![id as usize];
            if id == 1 {
                let (job, tx) = execution::Job::channel(Activity::Sync);
                tx.send(BuildJobOutcome {
                    kind: BuildJobKind::Sync,
                    report: Ok(BuildReport {
                        success: true,
                        ..Default::default()
                    }),
                    deploy_note: None,
                    started_hilog: false,
                    debug_session: None,
                })
                .unwrap();
                s.job = Some(job);
            }
        });
    });
    assert_eq!(slots.len(), 2);
    assert!(!std::rc::Rc::ptr_eq(&slots[0], &slots[1]));
    visit(&mut |id| {
        state().update(|s| {
            s.ohpm_search_query = format!("query-{id}");
            s.ohpm_page = id as u32 + 1;
        });
    });
    visit(&mut |id| {
        assert_eq!(
            current_project_root(),
            PathBuf::from(format!("project-{id}"))
        );
        assert_eq!(open_tabs(), vec![id as usize]);
        assert_eq!(build_busy(), id == 1);
        assert_eq!(
            state().with(|s| s.ohpm_search_query.clone()),
            format!("query-{id}")
        );
        assert_eq!(state().with(|s| s.ohpm_page), id as u32 + 1);
        let outcome = state().with_untracked(|s| s.job.as_ref().and_then(execution::Job::result));
        if id == 1 {
            assert!(outcome.unwrap().unwrap().report.unwrap().success);
        } else {
            assert!(outcome.is_none());
        }
        state().update(|s| {
            s.open_tabs.clear();
            s.job = None;
            s.ohpm_search_query.clear();
            s.ohpm_page = 1;
        });
    });
}

#[cfg(test)]
pub(crate) fn check_sync_error_isolation(mut visit: impl FnMut(&mut dyn FnMut(u64))) {
    use crate::editor::banner::BannerProvider;

    visit(&mut |id| {
        state().update(|s| {
            s.project.root = PathBuf::from(format!("sync-project-{id}"));
            s.sync_error = (id == 1).then(|| format!("project-{id} sync failed"));
            s.files.clear();
            s.open_tabs.clear();
        });
    });
    // Open the other project window while the failing window keeps its banner.
    visit(&mut |id| {
        let error = state().with_untracked(|s| s.sync_error.clone());
        let stack = banners::for_pane(GroupId::PRIMARY);
        let sync = stack
            .banners
            .iter()
            .find(|banner| banner.provider == BannerProvider::SyncFailed);
        if id == 1 {
            assert_eq!(error.as_deref(), Some("project-1 sync failed"));
            let banner = sync.expect("failing project keeps its sync failure banner");
            assert_eq!(
                banner
                    .actions
                    .iter()
                    .map(|action| action.id.as_str())
                    .collect::<Vec<_>>(),
                ["sync-retry", "sync-logs"]
            );
        } else {
            assert!(
                error.is_none(),
                "another window must not inherit sync_error"
            );
            assert!(
                sync.is_none(),
                "another window must not render the sync failure banner"
            );
        }
    });
    visit(&mut |_| {
        state().update(|s| {
            s.sync_error = None;
            s.project.root.clear();
        });
    });
}
