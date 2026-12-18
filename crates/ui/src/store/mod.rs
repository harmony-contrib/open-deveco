//! NSH 响应式应用状态仓库（按领域拆分子模块）。

use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::sync::{Mutex, OnceLock};

use nsh_core::prelude::*;
use open_deveco_core::{
    BuildReport, BuildTarget, CodeAction, DebugSessionSnapshot, DeviceInfo, DeviceState,
    Diagnostic, DiagnosticSeverity, FoldingRange, HiLogEntry, HiLogLevel, LanguageId, LocationLink,
    LogRecordLevel, OhpmModuleDeps, OhpmRegistryPackage, OhpmSearchResult, OutlineSymbol,
    ProjectInfo, RecentProjectRecord, ResourceEntry, SdkDownloadProgress, SdkInstalledVersion,
    SdkPackageInfo, SignatureHelp, SourceBreakpoint, ToolchainSettings, WorkspaceSymbol,
};

use crate::i18n::LanguageOption;
use crate::services::app_services;

mod build;
mod debug;
mod device;
mod editor;
mod lsp;
mod ohpm;
mod plugin;
mod project;
mod requests;
mod sdk;
mod settings;
mod tools;

pub use build::*;
pub use debug::*;
pub use device::*;
pub use editor::*;
pub(crate) use lsp::refactor;
pub use lsp::*;
pub use ohpm::*;
#[cfg(test)]
pub(crate) use plugin::{seed_plugin_editor, seed_plugin_editor_arkts};
pub(crate) use plugin::{plugin_file, split_file_index};
pub use project::*;
pub(crate) use requests::{cancel_annotations, request_annotations};
pub use sdk::*;
pub use settings::*;
pub(crate) use tools::{
    cancel_tool, coverage_decorations, discover_tests, has_report, launch_tool, report_panel,
    run_coverage, test_document_saved, tool_running,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppScreen {
    Welcome,
    Workspace,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WelcomeTab {
    Projects,
    Customize,
    Diagnose,
    Learn,
}

impl WelcomeTab {
    pub const ALL: [Self; 4] = [Self::Projects, Self::Customize, Self::Diagnose, Self::Learn];

    pub fn i18n_key(self) -> &'static str {
        match self {
            Self::Projects => "welcome.projects",
            Self::Customize => "welcome.customize",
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
    Project,
    Resource,
    Structure,
    Search,
}

impl LeftToolTab {
    pub fn i18n_key(self) -> &'static str {
        match self {
            Self::Project => "tabs.project",
            Self::Resource => "tabs.resource",
            Self::Structure => "tabs.structure",
            Self::Search => "tabs.search",
        }
    }

    pub fn label(self) -> SharedString {
        nsh_core::t!(self.i18n_key()).into()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BottomTab {
    BuildOutput,
    Problems,
    HiLog,
    Debug,
    Terminal,
    References,
    Reports,
}

impl BottomTab {
    pub const ALL: [Self; 7] = [
        Self::BuildOutput,
        Self::Problems,
        Self::HiLog,
        Self::Debug,
        Self::Terminal,
        Self::References,
        Self::Reports,
    ];

    pub fn i18n_key(self) -> &'static str {
        match self {
            Self::BuildOutput => "tabs.build",
            Self::Problems => "tabs.problems",
            Self::HiLog => "tabs.hilog",
            Self::Debug => "tabs.debug",
            Self::Terminal => "tabs.terminal",
            Self::References => "tabs.references",
            Self::Reports => "plugin_tools.results",
        }
    }

    pub fn label(self) -> SharedString {
        nsh_core::t!(self.i18n_key()).into()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RightPanelTab {
    Previewer,
    Inspector,
    Profiler,
}

impl RightPanelTab {
    pub fn i18n_key(self) -> &'static str {
        match self {
            Self::Previewer => "tabs.previewer",
            Self::Inspector => "tabs.inspector",
            Self::Profiler => "tabs.profiler",
        }
    }

    pub fn label(self) -> SharedString {
        nsh_core::t!(self.i18n_key()).into()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectTreeNode {
    pub id: SharedString,
    pub name: SharedString,
    pub parent_id: Option<SharedString>,
    pub depth: usize,
    pub is_dir: bool,
    pub file_index: Option<usize>,
    pub language: Option<LanguageId>,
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

/// 编辑器悬浮提示（诊断原因 / LSP Hover 内容）。
#[derive(Debug, Clone, PartialEq)]
pub struct HoverTooltip {
    pub text: SharedString,
    pub x: f32,
    pub y: f32,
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
}

impl StatusText {
    fn resolve(&self) -> SharedString {
        match self {
            Self::Key(k) => nsh_core::t!(k).into(),
            Self::Custom(s) => s.clone(),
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
    collapsed_dirs: Vec<SharedString>,
    files: Vec<FileEntry>,
    open_tabs: Vec<usize>,
    active_file_index: Option<usize>,
    split_mode: Option<SplitDirection>,
    split_file_index: Option<usize>,
    rename_target: Option<usize>,
    rename_draft: String,
    rename_error: Option<SharedString>,
    resources: Vec<ResourceEntry>,
    outline: Vec<OutlineSymbol>,
    toolchain: ToolchainSettings,
    toolchain_draft: ToolchainSettings,
    show_settings_modal: bool,
    settings_page: SettingsPage,
    show_ohpm_window: bool,
    show_device_window: bool,
    show_new_entry_modal: bool,
    new_entry_parent_dir: String,
    new_entry_is_dir: bool,
    new_entry_draft: String,
    new_entry_error: Option<SharedString>,
    delete_target_rel: Option<String>,
    terminal_session_id: Option<u64>,
    terminal_status: StatusText,
    pending_terminal_cd: Option<String>,
    active_left_tab: LeftToolTab,
    active_bottom_tab: BottomTab,
    active_right_tab: RightPanelTab,
    show_left_sidebar: bool,
    show_right_panel: bool,
    show_bottom_panel: bool,
    selected_module: SharedString,
    selected_target: BuildTarget,
    devices: Vec<DeviceInfo>,
    selected_device_id: Option<String>,
    device_summary: SharedString,
    hilog_entries: Vec<HiLogEntry>,
    hilog_running: bool,
    hilog_min_level: HiLogLevel,
    hilog_filter: String,
    build_busy: bool,
    status_message: StatusText,
    output_logs: Vec<SharedString>,
    diagnostics: Vec<Diagnostic>,
    pending_jump: Option<(u32, u32)>,
    breakpoints: Vec<SourceBreakpoint>,
    debug_session_id: Option<String>,
    debug_snapshot: Option<DebugSessionSnapshot>,
    debug_eval_input: String,
    debug_eval_result: Option<SharedString>,
    debug_console_logs: Vec<SharedString>,
    last_paused_location: Option<(Option<PathBuf>, u32)>,
    ohpm_modules: Vec<OhpmModuleDeps>,
    ohpm_selected_module: usize,
    ohpm_search_query: String,
    ohpm_use_custom_host: bool,
    ohpm_custom_host: String,
    ohpm_page: u32,
    ohpm_pages: usize,
    ohpm_total: usize,
    ohpm_results: Vec<OhpmRegistryPackage>,
    ohpm_busy: bool,
    ohpm_notice: Option<SharedString>,
    cursor_line: u32,
    cursor_column: u32,
    folding_ranges: Vec<FoldingRange>,
    reference_results: Vec<LocationLink>,
    reference_symbol: SharedString,
    show_rename_symbol_modal: bool,
    rename_symbol_old_name: String,
    rename_symbol_new_name: String,
    rename_symbol_file: Option<PathBuf>,
    rename_symbol_position: Option<(u32, u32)>,
    rename_symbol_error: Option<SharedString>,
    code_actions: Vec<CodeAction>,
    show_code_actions_modal: bool,
    signature_help: Option<SignatureHelp>,
    show_workspace_symbol_modal: bool,
    workspace_symbol_query: String,
    workspace_symbol_results: Vec<WorkspaceSymbol>,
    local_history: Vec<LocalHistorySnapshot>,
    hover_tooltip: Option<HoverTooltip>,
    refactoring: Option<refactor::Dialog>,
    plugin_undo: Option<lsp::history::History>,
    plugin_preview: Option<lsp::PluginPreview>,
    ohpm_auto_loaded_root: Option<PathBuf>,
    git_branch: Option<String>,
    editor_cursor_line: u32,
    editor_cursor_col: u32,
    show_new_project_modal: bool,
    show_clone_repo_modal: bool,
    local_history_modal: Option<(usize, String)>,
    git_modal: Option<(usize, String)>,
    preview_revision: u64,
    sdk_packages: Vec<SdkPackageInfo>,
    sdk_installed: Vec<SdkInstalledVersion>,
    sdk_selected: Vec<String>,
    sdk_progress: Option<SdkDownloadProgress>,
    sdk_busy: bool,
    sdk_notice: Option<SharedString>,
    sdk_mirror_url: String,
    sdk_proxy_url: String,
}

pub(super) enum BuildJobKind {
    Sync,
    Build,
    Run {
        device_id: String,
        bundle_name: String,
        ability_name: String,
        module_name: String,
    },
    Debug {
        device_id: String,
        bundle_name: String,
        ability_name: String,
        module_name: String,
    },
}

pub(super) struct BuildJobOutcome {
    kind: BuildJobKind,
    report: Result<BuildReport, String>,
    deploy_note: Option<Result<String, String>>,
    started_hilog: bool,
    debug_session: Option<Result<DebugSessionSnapshot, String>>,
}

static PENDING_BUILD_RX: OnceLock<Mutex<Option<Receiver<BuildJobOutcome>>>> = OnceLock::new();

pub(super) fn build_rx_slot() -> &'static Mutex<Option<Receiver<BuildJobOutcome>>> {
    PENDING_BUILD_RX.get_or_init(|| Mutex::new(None))
}

pub(super) struct OhpmSearchOutcome {
    append: bool,
    result: Result<OhpmSearchResult, String>,
}

pub(super) struct OhpmOpOutcome {
    pkg_name: String,
    report: Result<BuildReport, String>,
}

static PENDING_OHPM_SEARCH_RX: OnceLock<Mutex<Option<Receiver<OhpmSearchOutcome>>>> =
    OnceLock::new();
static PENDING_OHPM_OP_RX: OnceLock<Mutex<Option<Receiver<OhpmOpOutcome>>>> = OnceLock::new();

pub(super) fn ohpm_search_rx_slot() -> &'static Mutex<Option<Receiver<OhpmSearchOutcome>>> {
    PENDING_OHPM_SEARCH_RX.get_or_init(|| Mutex::new(None))
}

pub(super) fn ohpm_op_rx_slot() -> &'static Mutex<Option<Receiver<OhpmOpOutcome>>> {
    PENDING_OHPM_OP_RX.get_or_init(|| Mutex::new(None))
}

impl Default for IdeState {
    fn default() -> Self {
        let services = app_services();
        let workspace_root = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let project = ProjectInfo {
            name: "open-deveco".into(),
            root: workspace_root,
            bundle_name: None,
            modules: Vec::new(),
        };

        let mut notice: Option<SharedString> = None;
        let recent_projects = match services.project.list_recent_projects() {
            Ok(records) => records.into_iter().map(record_to_recent).collect(),
            Err(err) => {
                notice = Some(format!("读取历史项目数据库失败: {err}").into());
                Vec::new()
            }
        };

        let mut toolchain = match services.project.load_toolchain_settings() {
            Ok(saved) => saved,
            Err(_) => ToolchainSettings::default(),
        };
        if toolchain.sdk_path.is_none()
            || toolchain.ohpm_path.is_none()
            || toolchain.hvigorw_path.is_none()
            || toolchain.hdc_path.is_none()
            || toolchain.node_path.is_none()
            || toolchain.java_home.is_none()
        {
            if let Ok(detected) = services.project.detect_toolchain_settings() {
                if toolchain.sdk_path.is_none() {
                    toolchain.sdk_path = detected.sdk_path;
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
            }
        }
        services.device.configure_toolchain(&toolchain);

        let (devices, selected_device_id, device_summary): (
            Vec<DeviceInfo>,
            Option<String>,
            SharedString,
        ) = match services.device.list_devices() {
            Ok(list) if !list.is_empty() => {
                let first_online = list
                    .iter()
                    .find(|d| d.state == DeviceState::Online)
                    .or_else(|| list.first())
                    .map(|d| d.id.clone());
                let summary = format_device_summary(&list, first_online.as_deref());
                (list, first_online, summary)
            }
            Ok(_) => (Vec::new(), None, "No Device".into()),
            Err(err) => (Vec::new(), None, format!("Device Err: {err}").into()),
        };

        let ui_language = services
            .project
            .load_ui_locale()
            .ok()
            .flatten()
            .and_then(|tag| LanguageOption::from_tag(&tag))
            .unwrap_or(LanguageOption::ZhCn);
        let log_level = services
            .project
            .load_log_level()
            .ok()
            .flatten()
            .and_then(|raw| LogRecordLevel::parse_str(&raw))
            .unwrap_or_else(|| services.log.level());
        services.log.set_level(log_level);

        let ohpm_custom_host = services
            .project
            .load_ohpm_custom_host()
            .ok()
            .flatten()
            .unwrap_or_default();
        let ohpm_use_custom_host = !ohpm_custom_host.trim().is_empty();

        let output_logs: Vec<SharedString> = vec![
            format!("[project] Backend: {}", services.project.name()).into(),
            format!("[lsp] Backend: {}", services.lsp.name()).into(),
            format!("[build] Backend: {}", services.build.name()).into(),
            format!("[device] Backend: {}", services.device.name()).into(),
            format!("[dap] Backend: {}", services.dap.name()).into(),
            format!("[preview] Backend: {}", services.preview.name()).into(),
            format!("[profiler] Backend: {}", services.profiler.name()).into(),
            format!("[terminal] Backend: {}", services.terminal.name()).into(),
            format!("[log] Backend: {}", services.log.name()).into(),
        ];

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
            collapsed_dirs: Vec::new(),
            files: Vec::new(),
            open_tabs: Vec::new(),
            active_file_index: None,
            split_mode: None,
            split_file_index: None,
            rename_target: None,
            rename_draft: String::new(),
            rename_error: None,
            resources: Vec::new(),
            outline: Vec::new(),
            toolchain_draft: toolchain.clone(),
            toolchain,
            show_settings_modal: false,
            settings_page: SettingsPage::Appearance,
            show_ohpm_window: false,
            show_device_window: false,
            show_new_entry_modal: false,
            new_entry_parent_dir: String::new(),
            new_entry_is_dir: false,
            new_entry_draft: String::new(),
            new_entry_error: None,
            delete_target_rel: None,
            terminal_session_id: None,
            terminal_status: StatusText::Key("status.terminal_idle"),
            pending_terminal_cd: None,
            active_left_tab: LeftToolTab::Project,
            active_bottom_tab: BottomTab::BuildOutput,
            active_right_tab: RightPanelTab::Previewer,
            show_left_sidebar: true,
            show_right_panel: true,
            show_bottom_panel: true,
            selected_module: "entry | default".into(),
            selected_target: BuildTarget::Hap,
            devices,
            selected_device_id,
            device_summary,
            hilog_entries: Vec::new(),
            hilog_running: false,
            hilog_min_level: HiLogLevel::Debug,
            hilog_filter: String::new(),
            build_busy: false,
            status_message: StatusText::Key("status.ready"),
            output_logs,
            diagnostics: Vec::new(),
            pending_jump: None,
            breakpoints: Vec::new(),
            debug_session_id: None,
            debug_snapshot: None,
            debug_eval_input: String::new(),
            debug_eval_result: None,
            debug_console_logs: Vec::new(),
            last_paused_location: None,
            ohpm_modules: Vec::new(),
            ohpm_selected_module: 0,
            ohpm_search_query: String::new(),
            ohpm_use_custom_host,
            ohpm_custom_host,
            ohpm_page: 1,
            ohpm_pages: 1,
            ohpm_total: 0,
            ohpm_results: Vec::new(),
            ohpm_busy: false,
            ohpm_notice: None,
            cursor_line: 0,
            cursor_column: 0,
            folding_ranges: Vec::new(),
            reference_results: Vec::new(),
            reference_symbol: SharedString::default(),
            show_rename_symbol_modal: false,
            rename_symbol_old_name: String::new(),
            rename_symbol_new_name: String::new(),
            rename_symbol_file: None,
            rename_symbol_position: None,
            rename_symbol_error: None,
            code_actions: Vec::new(),
            show_code_actions_modal: false,
            signature_help: None,
            show_workspace_symbol_modal: false,
            workspace_symbol_query: String::new(),
            workspace_symbol_results: Vec::new(),
            local_history: Vec::new(),
            hover_tooltip: None,
            plugin_undo: None,
            refactoring: None,
            plugin_preview: None,
            ohpm_auto_loaded_root: None,
            git_branch: None,
            editor_cursor_line: 1,
            editor_cursor_col: 1,
            show_new_project_modal: false,
            show_clone_repo_modal: false,
            local_history_modal: None,
            git_modal: None,
            preview_revision: 0,
            sdk_packages: Vec::new(),
            sdk_installed: Vec::new(),
            sdk_selected: Vec::new(),
            sdk_progress: None,
            sdk_busy: false,
            sdk_notice: None,
            sdk_mirror_url: String::new(),
            sdk_proxy_url: String::new(),
        }
    }
}

pub(super) fn format_device_summary(
    devices: &[DeviceInfo],
    selected_id: Option<&str>,
) -> SharedString {
    if devices.is_empty() {
        return nsh_core::t!("status.no_device").into();
    }
    if let Some(id) = selected_id {
        if let Some(dev) = devices.iter().find(|d| d.id == id) {
            return format!("{} ({})", dev.id, devices.len()).into();
        }
    }
    format!("{} ({})", devices.len(), devices.len()).into()
}

pub(super) fn record_to_recent(rec: RecentProjectRecord) -> RecentProject {
    RecentProject {
        name: rec.name.into(),
        path: rec.root.display().to_string().into(),
    }
}

pub(super) fn state() -> Signal<IdeState> {
    global::<IdeState>()
}

pub(super) fn push_log(s: &mut IdeState, line: impl Into<SharedString>) {
    s.output_logs.push(line.into());
    if s.output_logs.len() > 200 {
        let overflow = s.output_logs.len() - 200;
        s.output_logs.drain(0..overflow);
    }
}
