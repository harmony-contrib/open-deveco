//! NSH 响应式应用状态仓库（接入 SQLite 项目持久化与真实磁盘工程文件加载）。

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Mutex, OnceLock};

use nsh_core::file_dialog::OpenDialog;
use nsh_core::prelude::*;
use open_deveco_core::{
    BuildReport, BuildRequest, BuildTarget, CompletionItem, DebugBackendKind, DebugSessionConfig,
    DebugSessionHandle, DebugSessionSnapshot, DebugSessionStatus, DeviceInfo, DeviceState,
    Diagnostic, HiLogEntry, HiLogLevel, HoverInfo, LanguageId, LaunchConfig, LocationLink,
    LogRecordLevel, OhpmModuleDeps, OhpmRegistryPackage, OhpmSearchResult, OutlineSymbol,
    PreviewState, ProfileSampleKind, ProjectInfo, ProjectTreeItem, RecentProjectRecord,
    ResourceEntry, SourceBreakpoint, TextPosition, ToolchainSettings,
};

use crate::i18n::{self, LanguageOption};
use crate::services::app_services;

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
    pub badge_letter: SharedString,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeftToolTab {
    Project,
    Resource,
    Structure,
}

impl LeftToolTab {
    pub fn i18n_key(self) -> &'static str {
        match self {
            Self::Project => "tabs.project",
            Self::Resource => "tabs.resource",
            Self::Structure => "tabs.structure",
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
}

impl BottomTab {
    pub const ALL: [Self; 5] = [
        Self::BuildOutput,
        Self::Problems,
        Self::HiLog,
        Self::Debug,
        Self::Terminal,
    ];

    pub fn i18n_key(self) -> &'static str {
        match self {
            Self::BuildOutput => "tabs.build",
            Self::Problems => "tabs.problems",
            Self::HiLog => "tabs.hilog",
            Self::Debug => "tabs.debug",
            Self::Terminal => "tabs.terminal",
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
    Device,
    Ohpm,
}

impl RightPanelTab {
    pub fn i18n_key(self) -> &'static str {
        match self {
            Self::Previewer => "tabs.previewer",
            Self::Inspector => "tabs.inspector",
            Self::Profiler => "tabs.profiler",
            Self::Device => "tabs.device",
            Self::Ohpm => "tabs.ohpm",
        }
    }

    pub fn label(self) -> SharedString {
        nsh_core::t!(self.i18n_key()).into()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OhpmTab {
    Online,
    Installed,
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

#[derive(Clone)]
enum StatusText {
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

fn format_err_detail(err: &dyn std::fmt::Display) -> String {
    let raw = err.to_string();
    if let Some(feature) = raw.strip_prefix("feature not implemented: ") {
        format!("{} ({feature})", nsh_core::t!("status.not_impl_prefix"))
    } else {
        raw
    }
}

#[derive(Clone)]
struct IdeState {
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
    ohpm_tab: OhpmTab,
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
}

enum BuildJobKind {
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

struct BuildJobOutcome {
    kind: BuildJobKind,
    report: Result<BuildReport, String>,
    deploy_note: Option<Result<String, String>>,
    started_hilog: bool,
    debug_session: Option<Result<DebugSessionSnapshot, String>>,
}

static PENDING_BUILD_RX: OnceLock<Mutex<Option<Receiver<BuildJobOutcome>>>> = OnceLock::new();

fn build_rx_slot() -> &'static Mutex<Option<Receiver<BuildJobOutcome>>> {
    PENDING_BUILD_RX.get_or_init(|| Mutex::new(None))
}

struct OhpmSearchOutcome {
    append: bool,
    result: Result<OhpmSearchResult, String>,
}

struct OhpmOpOutcome {
    pkg_name: String,
    report: Result<BuildReport, String>,
}

static PENDING_OHPM_SEARCH_RX: OnceLock<Mutex<Option<Receiver<OhpmSearchOutcome>>>> =
    OnceLock::new();
static PENDING_OHPM_OP_RX: OnceLock<Mutex<Option<Receiver<OhpmOpOutcome>>>> = OnceLock::new();

fn ohpm_search_rx_slot() -> &'static Mutex<Option<Receiver<OhpmSearchOutcome>>> {
    PENDING_OHPM_SEARCH_RX.get_or_init(|| Mutex::new(None))
}

fn ohpm_op_rx_slot() -> &'static Mutex<Option<Receiver<OhpmOpOutcome>>> {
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

        let toolchain = match services.project.load_toolchain_settings() {
            Ok(saved) => saved,
            Err(_) => ToolchainSettings::default(),
        };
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
            ohpm_tab: OhpmTab::Online,
            ohpm_modules: Vec::new(),
            ohpm_selected_module: 0,
            ohpm_search_query: String::new(),
            ohpm_use_custom_host: false,
            ohpm_custom_host: String::new(),
            ohpm_page: 1,
            ohpm_pages: 1,
            ohpm_total: 0,
            ohpm_results: Vec::new(),
            ohpm_busy: false,
            ohpm_notice: None,
        }
    }
}

fn format_device_summary(devices: &[DeviceInfo], selected_id: Option<&str>) -> SharedString {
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

fn record_to_recent(rec: RecentProjectRecord) -> RecentProject {
    let badge_letter: SharedString = rec
        .name
        .chars()
        .next()
        .map(|c| c.to_ascii_uppercase().to_string())
        .unwrap_or_else(|| "P".to_owned())
        .into();
    RecentProject {
        name: rec.name.into(),
        path: rec.root.display().to_string().into(),
        badge_letter,
    }
}

fn state() -> Signal<IdeState> {
    global::<IdeState>()
}

pub fn ui_language() -> LanguageOption {
    state().with(|s| s.ui_language)
}

pub fn set_ui_language(lang: LanguageOption) {
    i18n::apply_locale(lang);
    let _ = app_services().project.save_ui_locale(Some(lang.tag()));
    log::info!("Switched UI language to {}", lang.tag());
    state().update(|s| {
        s.ui_language = lang;
        s.status_message = StatusText::Key("status.language_switched");
    });
}

pub fn log_level() -> LogRecordLevel {
    state().with(|s| s.log_level)
}

pub fn log_dir_summary() -> SharedString {
    let dir = app_services().log.log_dir();
    format!("{}{}", nsh_core::t!("welcome.log_dir_prefix"), dir.display()).into()
}

pub fn set_log_level(level: LogRecordLevel) {
    let services = app_services();
    services.log.set_level(level);
    if let Err(err) = services.project.save_log_level(level) {
        log::error!("Failed to persist log level '{}': {err}", level.as_str());
    } else {
        log::info!("Switched log level mode to {}", level.as_str());
    }
    state().update(|s| {
        s.log_level = level;
        s.status_message = StatusText::Key("status.log_level_switched");
        push_log(s, format!("[log] Level switched to {}", level.as_str()));
    });
}

pub fn current_screen() -> AppScreen {
    state().with(|s| s.screen)
}

pub fn window_title() -> String {
    state().with(|s| match s.screen {
        AppScreen::Welcome => nsh_core::t!("app.welcome_title"),
        AppScreen::Workspace => format!("Open-DevEco — {} ({})", s.project.name, s.project.root.display()),
    })
}

pub fn welcome_tab() -> WelcomeTab {
    state().with(|s| s.welcome_tab)
}

pub fn set_welcome_tab(tab: WelcomeTab) {
    state().update(|s| {
        s.welcome_tab = tab;
        s.welcome_notice = None;
    });
}

pub fn search_query() -> String {
    state().with(|s| s.search_query.clone())
}

pub fn set_search_query(query: String) {
    state().update(|s| s.search_query = query);
}

pub fn filtered_recent_projects() -> Vec<RecentProject> {
    state().with(|s| {
        let q = s.search_query.trim().to_lowercase();
        if q.is_empty() {
            s.recent_projects.clone()
        } else {
            s.recent_projects
                .iter()
                .filter(|p| {
                    p.name.to_lowercase().contains(&q) || p.path.to_lowercase().contains(&q)
                })
                .cloned()
                .collect()
        }
    })
}

pub fn welcome_notice() -> Option<SharedString> {
    state().with(|s| s.welcome_notice.clone())
}

/// 打开/导入本地鸿蒙项目目录，写入 SQLite 数据库并加载该目录真实文件树。
pub fn open_project_dialog() {
    spawn(async move {
        let picked = pick_paths(
            OpenDialog::folders()
                .title("打开或导入鸿蒙项目")
                .button_label("打开"),
        )
        .await;

        match picked {
            Ok(Some(paths)) => {
                if let Some(folder) = paths.into_iter().next() {
                    import_and_open_project(folder);
                }
            }
            Ok(None) => {}
            Err(err) => {
                state().update(|s| {
                    s.welcome_notice = Some(
                        format!("{}: {err}", nsh_core::t!("status.err_open_dialog")).into(),
                    );
                });
            }
        }
    });
}

/// 选择父目录并在其中创建一个真实鸿蒙示例工程，然后保存到 SQLite 并打开。
pub fn create_project_stub() {
    spawn(async move {
        let picked = pick_paths(
            OpenDialog::folders()
                .title("选择新建项目存放目录")
                .button_label("创建 HarmonyDemo"),
        )
        .await;

        match picked {
            Ok(Some(paths)) => {
                if let Some(parent_dir) = paths.into_iter().next() {
                    let target = parent_dir.join("HarmonyDemo");
                    match scaffold_sample_project(&target) {
                        Ok(()) => import_and_open_project(target),
                        Err(err) => {
                            state().update(|s| {
                                s.welcome_notice = Some(
                                    format!("{}: {err}", nsh_core::t!("status.err_create_project"))
                                        .into(),
                                );
                            });
                        }
                    }
                }
            }
            Ok(None) => {}
            Err(err) => {
                state().update(|s| {
                    s.welcome_notice = Some(
                        format!("{}: {err}", nsh_core::t!("status.err_pick_new_dir")).into(),
                    );
                });
            }
        }
    });
}

fn scaffold_sample_project(root: &Path) -> Result<(), String> {
    if !root.exists() {
        fs::create_dir_all(root.join("AppScope")).map_err(|e| e.to_string())?;
        fs::create_dir_all(root.join("entry/src/main/ets/pages")).map_err(|e| e.to_string())?;
        fs::create_dir_all(root.join("entry/src/main/ets/entryability"))
            .map_err(|e| e.to_string())?;
        fs::write(
            root.join("oh-package.json5"),
            "{\n  \"modelVersion\": \"5.0.0\",\n  \"name\": \"harmony-demo\",\n  \"version\": \"1.0.0\",\n  \"dependencies\": {}\n}\n",
        )
        .map_err(|e| e.to_string())?;
        fs::write(
            root.join("AppScope/app.json5"),
            "{\n  \"app\": {\n    \"bundleName\": \"com.opendeveco.demo\",\n    \"versionCode\": 1000000,\n    \"versionName\": \"1.0.0\"\n  }\n}\n",
        )
        .map_err(|e| e.to_string())?;
        fs::write(
            root.join("build-profile.json5"),
            "{\n  \"app\": {\n    \"products\": [{ \"name\": \"default\", \"compatibleSdkVersion\": \"5.0.0(12)\" }]\n  },\n  \"modules\": [{ \"name\": \"entry\", \"srcPath\": \"./entry\" }]\n}\n",
        )
        .map_err(|e| e.to_string())?;
        fs::write(
            root.join("entry/src/main/module.json5"),
            "{\n  \"module\": {\n    \"name\": \"entry\",\n    \"type\": \"entry\",\n    \"mainElement\": \"EntryAbility\",\n    \"deviceTypes\": [\"phone\", \"tablet\"]\n  }\n}\n",
        )
        .map_err(|e| e.to_string())?;
        fs::write(
            root.join("entry/src/main/ets/pages/Index.ets"),
            "@Entry\n@Component\nstruct Index {\n  @State message: string = 'Hello Open-DevEco';\n\n  build() {\n    Column({ space: 12 }) {\n      Text(this.message)\n        .fontSize(24)\n        .fontWeight(FontWeight.Bold)\n    }\n    .width('100%')\n    .height('100%')\n    .justifyContent(FlexAlign.Center)\n  }\n}\n",
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// 识别并持久化项目到 SQLite，同时从磁盘扫描该路径下的真实文件树。
pub fn import_and_open_project(folder: PathBuf) {
    let services = app_services();
    let project = match services.project.detect_project(&folder) {
        Ok(info) => info,
        Err(err) => {
            state().update(|s| {
                s.welcome_notice =
                    Some(format!("{}: {err}", nsh_core::t!("status.err_open_project")).into());
            });
            return;
        }
    };

    let toolchain = state().with(|s| s.toolchain.clone());
    let _ = services.lsp.configure_workspace(&project.root, &toolchain);

    let db_err = services.project.save_recent_project(&project).err();
    let scanned = services.project.list_project_files(&project.root);

    let (tree_nodes, mut files, collapsed_dirs) = match scanned {
        Ok(items) => build_tree_and_files(&project.root, items),
        Err(err) => {
            state().update(|s| {
                s.welcome_notice =
                    Some(format!("{}: {err}", nsh_core::t!("status.err_scan_project")).into());
            });
            return;
        }
    };

    let initial_file_idx = pick_initial_file_index(&files);
    let mut open_tabs = Vec::new();
    let mut active_file_index = None;
    let mut initial_diagnostics = Vec::new();
    let mut initial_log = format!(
        "[project] Opened {} ({} entries)",
        project.root.display(),
        tree_nodes.len()
    );

    if let Some(idx) = initial_file_idx {
        if let Some(entry) = files.get_mut(idx) {
            match services.project.read_project_file(&entry.full_path) {
                Ok(text) => {
                    let _ = services.lsp.open_document(
                        &entry.full_path,
                        entry.language,
                        &text,
                    );
                    initial_diagnostics = services
                        .lsp
                        .lint_document(&entry.full_path, &text)
                        .unwrap_or_default();
                    entry.content = Some(text.into());
                    open_tabs.push(idx);
                    active_file_index = Some(idx);
                }
                Err(err) => {
                    initial_log = format!("[project] Failed to read {}: {err}", entry.path);
                }
            }
        }
    }

    let recent_projects = match services.project.list_recent_projects() {
        Ok(records) => records.into_iter().map(record_to_recent).collect(),
        Err(_) => Vec::new(),
    };

    let module_label: SharedString = project
        .modules
        .first()
        .map(|m| {
            let target = m.targets.first().map(String::as_str).unwrap_or("default");
            format!("{} | {}", m.name, target)
        })
        .unwrap_or_else(|| "entry | default".to_owned())
        .into();

    let resources = services
        .project
        .index_resources(&project.root)
        .unwrap_or_default();
    let initial_outline = active_file_index
        .and_then(|idx| files.get(idx))
        .and_then(|f| {
            f.content
                .as_ref()
                .and_then(|c| services.project.extract_outline(&f.full_path, c.as_str()).ok())
        })
        .unwrap_or_default();
    let watch_err = services.project.watch_workspace(&project.root).err();
    let ohpm_modules = services
        .project
        .list_ohpm_modules(&project.root)
        .unwrap_or_default();

    let root_display = project.root.display().to_string();

    state().update(|s| {
        if !recent_projects.is_empty() {
            s.recent_projects = recent_projects;
        }
        s.project = project;
        s.tree_nodes = tree_nodes;
        s.collapsed_dirs = collapsed_dirs;
        s.files = files;
        s.open_tabs = open_tabs;
        s.active_file_index = active_file_index;
        s.split_mode = None;
        s.split_file_index = None;
        s.rename_target = None;
        s.rename_draft.clear();
        s.rename_error = None;
        s.resources = resources;
        s.outline = initial_outline;
        s.diagnostics = initial_diagnostics;
        s.pending_jump = None;
        s.ohpm_modules = ohpm_modules;
        s.ohpm_selected_module = 0;
        s.ohpm_notice = None;
        s.show_new_entry_modal = false;
        s.delete_target_rel = None;
        s.selected_module = module_label;
        s.screen = AppScreen::Workspace;
        s.welcome_notice = db_err
            .as_ref()
            .map(|e| format!("{}: {e}", nsh_core::t!("status.err_sqlite_warn")).into());
        s.status_message = StatusText::Custom(
            format!("{}{root_display}", nsh_core::t!("status.loaded_project")).into(),
        );
        push_log(s, initial_log);
        push_log(
            s,
            format!("[resource] Indexed {} resource entry(s)", s.resources.len()),
        );
        if let Some(err) = watch_err {
            push_log(s, format!("[watch] Warning: {err}"));
        }
        if let Some(err) = db_err {
            push_log(s, format!("[sqlite] Warning: {err}"));
        } else {
            push_log(s, format!("[sqlite] Saved recent project: {root_display}"));
        }
    });
}

fn build_tree_and_files(
    root: &Path,
    items: Vec<ProjectTreeItem>,
) -> (Vec<ProjectTreeNode>, Vec<FileEntry>, Vec<SharedString>) {
    let mut tree_nodes = Vec::with_capacity(items.len());
    let mut files = Vec::new();
    let mut collapsed_dirs = Vec::new();

    for item in items {
        let node_id: SharedString = item.relative_path.clone().into();
        if item.is_dir {
            // 默认展开最上两层目录，深层目录折叠以保持工程树清晰
            if item.depth >= 2 {
                collapsed_dirs.push(node_id.clone());
            }
            tree_nodes.push(ProjectTreeNode {
                id: node_id,
                name: item.name.into(),
                parent_id: item.parent_relative_path.map(Into::into),
                depth: item.depth,
                is_dir: true,
                file_index: None,
                language: None,
            });
        } else {
            let file_idx = files.len();
            let lang = item.language.unwrap_or(LanguageId::TypeScript);
            let full_path = root.join(&item.relative_path);
            files.push(FileEntry {
                full_path,
                path: item.relative_path.into(),
                display_name: item.name.clone().into(),
                language: lang,
                content: None,
                dirty: false,
                pinned: false,
            });
            tree_nodes.push(ProjectTreeNode {
                id: node_id,
                name: item.name.into(),
                parent_id: item.parent_relative_path.map(Into::into),
                depth: item.depth,
                is_dir: false,
                file_index: Some(file_idx),
                language: item.language,
            });
        }
    }

    (tree_nodes, files, collapsed_dirs)
}

fn pick_initial_file_index(files: &[FileEntry]) -> Option<usize> {
    let priorities = [
        "Index.ets",
        "EntryAbility.ets",
        "build-profile.json5",
        "oh-package.json5",
        "module.json5",
        "Cargo.toml",
        "README.md",
    ];
    for target in priorities {
        if let Some(pos) = files.iter().position(|f| f.display_name.as_str() == target) {
            return Some(pos);
        }
    }
    files
        .iter()
        .position(|f| matches!(f.language, LanguageId::ArkTs | LanguageId::Json5 | LanguageId::TypeScript))
        .or_else(|| (!files.is_empty()).then_some(0))
}

pub fn open_recent_project(path: &str) {
    import_and_open_project(PathBuf::from(path));
}

pub fn clone_repo_stub() {
    state().update(|s| {
        s.welcome_notice = Some(nsh_core::t!("welcome.clone_notice").into());
    });
}

pub fn back_to_welcome() {
    state().update(|s| {
        s.screen = AppScreen::Welcome;
    });
}

pub fn backend_diagnostics() -> Vec<(&'static str, SharedString)> {
    let services = app_services();
    vec![
        ("diag.lsp", services.lsp.name().into()),
        ("diag.project", services.project.name().into()),
        ("diag.build", services.build.name().into()),
        ("diag.device", services.device.name().into()),
        ("diag.dap", services.dap.name().into()),
        ("diag.preview", services.preview.name().into()),
        ("diag.profiler", services.profiler.name().into()),
        ("diag.terminal", services.terminal.name().into()),
    ]
}

pub fn visible_tree_nodes() -> Vec<ProjectTreeNode> {
    state().with(|s| {
        s.tree_nodes
            .iter()
            .filter(|node| is_node_visible(node, &s.collapsed_dirs, &s.tree_nodes))
            .cloned()
            .collect()
    })
}

fn is_node_visible(
    node: &ProjectTreeNode,
    collapsed: &[SharedString],
    all: &[ProjectTreeNode],
) -> bool {
    let mut current_parent = node.parent_id.as_ref();
    while let Some(pid) = current_parent {
        if collapsed.iter().any(|c| c == pid) {
            return false;
        }
        current_parent = all
            .iter()
            .find(|n| &n.id == pid)
            .and_then(|n| n.parent_id.as_ref());
    }
    true
}

pub fn is_dir_collapsed(dir_id: &SharedString) -> bool {
    state().with(|s| s.collapsed_dirs.iter().any(|d| d == dir_id))
}

pub fn toggle_dir(dir_id: SharedString) {
    state().update(|s| {
        if let Some(pos) = s.collapsed_dirs.iter().position(|d| d == &dir_id) {
            s.collapsed_dirs.remove(pos);
        } else {
            s.collapsed_dirs.push(dir_id);
        }
    });
}

pub fn collapse_all_dirs() {
    state().update(|s| {
        s.collapsed_dirs = s
            .tree_nodes
            .iter()
            .filter(|n| n.is_dir)
            .map(|n| n.id.clone())
            .collect();
        s.status_message = StatusText::Key("status.collapsed_all");
    });
}

pub fn locate_active_file() {
    state().update(|s| {
        s.show_left_sidebar = true;
        s.active_left_tab = LeftToolTab::Project;
        let Some(idx) = s.active_file_index else {
            return;
        };
        let Some(node_idx) = s.tree_nodes.iter().position(|n| n.file_index == Some(idx)) else {
            return;
        };
        let mut parent = s.tree_nodes[node_idx].parent_id.clone();
        while let Some(pid) = parent {
            s.collapsed_dirs.retain(|d| d != &pid);
            parent = s
                .tree_nodes
                .iter()
                .find(|n| n.id == pid)
                .and_then(|n| n.parent_id.clone());
        }
        if let Some(file) = s.files.get(idx) {
            s.status_message = StatusText::Custom(
                format!("{}{}", nsh_core::t!("status.located_file"), file.path).into(),
            );
        }
    });
}

pub fn tab_language(idx: usize) -> Option<LanguageId> {
    state().with(|s| s.files.get(idx).map(|f| f.language))
}

pub fn breadcrumb_segments() -> Vec<(SharedString, bool)> {
    state().with(|s| {
        let mut out: Vec<(SharedString, bool)> = vec![(s.project.name.clone().into(), false)];
        if let Some(rel) = s
            .active_file_index
            .and_then(|idx| s.files.get(idx))
            .map(|f| f.path.as_str())
        {
            let parts: Vec<&str> = rel.split('/').filter(|p| !p.is_empty()).collect();
            let last = parts.len().saturating_sub(1);
            for (i, part) in parts.into_iter().enumerate() {
                out.push((part.to_owned().into(), i == last));
            }
        }
        out
    })
}

pub fn open_tabs() -> Vec<(usize, SharedString)> {
    state().with(|s| {
        s.open_tabs
            .iter()
            .filter_map(|&idx| s.files.get(idx).map(|f| (idx, format_tab_title(f))))
            .collect()
    })
}

fn format_tab_title(f: &FileEntry) -> SharedString {
    if f.dirty {
        format!("{} *", f.display_name).into()
    } else {
        f.display_name.clone()
    }
}

pub fn tab_label(idx: usize) -> SharedString {
    state().with(|s| {
        s.files
            .get(idx)
            .map(format_tab_title)
            .unwrap_or_else(|| "Unknown".into())
    })
}

pub fn is_tab_pinned(idx: usize) -> bool {
    state().with(|s| s.files.get(idx).is_some_and(|f| f.pinned))
}

pub fn can_close_other_tabs(idx: usize) -> bool {
    state().with(|s| {
        s.open_tabs
            .iter()
            .any(|&other| other != idx && s.files.get(other).is_some_and(|f| !f.pinned))
    })
}

pub fn can_close_all_tabs() -> bool {
    state().with(|s| {
        s.open_tabs
            .iter()
            .any(|&idx| s.files.get(idx).is_some_and(|f| !f.pinned))
    })
}

pub fn can_close_unmodified_tabs() -> bool {
    state().with(|s| {
        s.open_tabs
            .iter()
            .any(|&idx| s.files.get(idx).is_some_and(|f| !f.dirty && !f.pinned))
    })
}

pub fn active_file_index() -> Option<usize> {
    state().with(|s| s.active_file_index)
}

pub fn active_content() -> SharedString {
    state().with(|s| {
        s.active_file_index
            .and_then(|idx| s.files.get(idx))
            .and_then(|f| f.content.clone())
            .unwrap_or_default()
    })
}

fn language_for_editor(lang: LanguageId) -> SharedString {
    match lang {
        LanguageId::ArkTs => "arkts",
        LanguageId::TypeScript => "typescript",
        LanguageId::Json5 => "json",
        LanguageId::Cpp => "cpp",
        LanguageId::Cangjie | LanguageId::Rust => "rust",
    }
    .into()
}

pub fn active_editor_language() -> SharedString {
    state().with(|s| {
        let lang = s
            .active_file_index
            .and_then(|idx| s.files.get(idx))
            .map(|f| f.language)
            .unwrap_or(LanguageId::ArkTs);
        language_for_editor(lang)
    })
}

pub fn split_mode() -> Option<SplitDirection> {
    state().with(|s| s.split_mode)
}

pub fn split_file_title() -> SharedString {
    state().with(|s| {
        s.split_file_index
            .and_then(|idx| s.files.get(idx))
            .map(format_tab_title)
            .unwrap_or_else(|| "Split".into())
    })
}

pub fn split_content() -> SharedString {
    state().with(|s| {
        s.split_file_index
            .and_then(|idx| s.files.get(idx))
            .and_then(|f| f.content.clone())
            .unwrap_or_default()
    })
}

pub fn split_editor_language() -> SharedString {
    state().with(|s| {
        let lang = s
            .split_file_index
            .and_then(|idx| s.files.get(idx))
            .map(|f| f.language)
            .unwrap_or(LanguageId::ArkTs);
        language_for_editor(lang)
    })
}

pub fn rename_target() -> Option<usize> {
    state().with(|s| s.rename_target)
}

pub fn rename_draft() -> String {
    state().with(|s| s.rename_draft.clone())
}

pub fn rename_error() -> Option<SharedString> {
    state().with(|s| s.rename_error.clone())
}

pub fn rename_target_rel_path() -> SharedString {
    state().with(|s| {
        s.rename_target
            .and_then(|idx| s.files.get(idx))
            .map(|f| f.path.clone())
            .unwrap_or_default()
    })
}

pub fn active_language_label() -> SharedString {
    state().with(|s| {
        s.active_file_index
            .and_then(|idx| s.files.get(idx))
            .map(|f| match f.language {
                LanguageId::ArkTs => "ArkTS",
                LanguageId::TypeScript => "TypeScript",
                LanguageId::Json5 => "JSON5",
                LanguageId::Cpp => "C++",
                LanguageId::Cangjie => "Cangjie",
                LanguageId::Rust => "Rust",
            })
            .unwrap_or("Plain")
            .into()
    })
}

pub fn show_left_sidebar() -> bool {
    state().with(|s| s.show_left_sidebar)
}

pub fn show_right_panel() -> bool {
    state().with(|s| s.show_right_panel)
}

pub fn show_bottom_panel() -> bool {
    state().with(|s| s.show_bottom_panel)
}

pub fn active_left_tab() -> LeftToolTab {
    state().with(|s| s.active_left_tab)
}

pub fn active_bottom_tab() -> BottomTab {
    state().with(|s| s.active_bottom_tab)
}

pub fn active_right_tab() -> RightPanelTab {
    state().with(|s| s.active_right_tab)
}

pub fn selected_module_label() -> SharedString {
    state().with(|s| s.selected_module.clone())
}

pub fn target_label() -> SharedString {
    state().with(|s| format!("{:?}", s.selected_target).into())
}

pub fn cycle_build_target() {
    state().update(|s| {
        s.selected_target = match s.selected_target {
            BuildTarget::Hap => BuildTarget::Hsp,
            BuildTarget::Hsp => BuildTarget::App,
            BuildTarget::App => BuildTarget::Hap,
        };
        s.status_message = StatusText::Custom(
            format!("{}{:?}", nsh_core::t!("status.target_switched"), s.selected_target).into(),
        );
    });
}

pub fn refresh_devices() {
    let services = app_services();
    let toolchain = state().with(|s| s.toolchain.clone());
    services.device.configure_toolchain(&toolchain);

    state().update(|s| match services.device.list_devices() {
        Ok(list) if !list.is_empty() => {
            let keep = s
                .selected_device_id
                .as_deref()
                .filter(|id| list.iter().any(|d| d.id == *id))
                .map(ToOwned::to_owned)
                .or_else(|| {
                    list.iter()
                        .find(|d| d.state == DeviceState::Online)
                        .or_else(|| list.first())
                        .map(|d| d.id.clone())
                });
            s.selected_device_id = keep.clone();
            s.device_summary = format_device_summary(&list, keep.as_deref());
            s.devices = list;
            s.status_message = StatusText::Custom(
                format!("{}{}", nsh_core::t!("status.devices_detected"), s.devices.len()).into(),
            );
            push_log(s, format!("[hdc] Found {} device(s)", s.devices.len()));
        }
        Ok(_) => {
            s.devices.clear();
            s.selected_device_id = None;
            s.device_summary = nsh_core::t!("status.no_device").into();
            s.status_message = StatusText::Key("status.no_hdc_device");
            push_log(s, "[hdc] No connected device found");
        }
        Err(err) => {
            s.status_message = StatusText::Custom(
                format!("{}: {}", nsh_core::t!("status.hdc_prefix"), format_err_detail(&err)).into(),
            );
            push_log(s, format!("[hdc] Device refresh failed: {err}"));
        }
    });
}

pub fn devices() -> Vec<DeviceInfo> {
    state().with(|s| s.devices.clone())
}

pub fn selected_device_id() -> Option<String> {
    state().with(|s| s.selected_device_id.clone())
}

pub fn select_device(device_id: String) {
    state().update(|s| {
        s.selected_device_id = Some(device_id.clone());
        s.device_summary = format_device_summary(&s.devices, Some(&device_id));
        s.status_message = StatusText::Custom(
            format!("{}{device_id}", nsh_core::t!("status.target_device")).into(),
        );
    });
}

pub fn hilog_running() -> bool {
    state().with(|s| s.hilog_running)
}

pub fn hilog_min_level() -> HiLogLevel {
    state().with(|s| s.hilog_min_level)
}

pub fn set_hilog_min_level(level: HiLogLevel) {
    state().update(|s| s.hilog_min_level = level);
}

pub fn hilog_filter() -> String {
    state().with(|s| s.hilog_filter.clone())
}

pub fn set_hilog_filter(filter: String) {
    state().update(|s| s.hilog_filter = filter);
}

pub fn clear_hilog() {
    state().update(|s| s.hilog_entries.clear());
}

pub fn filtered_hilog_entries() -> Vec<HiLogEntry> {
    state().with(|s| {
        let min_lvl = s.hilog_min_level;
        let query = s.hilog_filter.trim().to_ascii_lowercase();
        s.hilog_entries
            .iter()
            .filter(|entry| {
                if (entry.level as u8) < (min_lvl as u8) {
                    return false;
                }
                if query.is_empty() {
                    return true;
                }
                entry.tag.to_ascii_lowercase().contains(&query)
                    || entry.domain.to_ascii_lowercase().contains(&query)
                    || entry.message.to_ascii_lowercase().contains(&query)
                    || entry.pid.to_string().contains(&query)
            })
            .cloned()
            .collect()
    })
}

pub fn toggle_hilog() {
    let services = app_services();
    let (running, dev_id, toolchain) = state().with(|s| {
        (
            s.hilog_running,
            s.selected_device_id.clone().unwrap_or_default(),
            s.toolchain.clone(),
        )
    });
    if running {
        let _ = services.device.stop_hilog();
        state().update(|s| {
            s.hilog_running = false;
            s.status_message = StatusText::Key("status.hilog_stopped");
        });
        return;
    }

    services.device.configure_toolchain(&toolchain);
    match services.device.start_hilog(&dev_id, None) {
        Ok(()) => {
            state().update(|s| {
                s.hilog_running = true;
                s.show_bottom_panel = true;
                s.active_bottom_tab = BottomTab::HiLog;
                s.status_message = StatusText::Custom(
                    format!(
                        "{}{}",
                        nsh_core::t!("status.hilog_streaming"),
                        if dev_id.is_empty() { "default" } else { &dev_id }
                    )
                    .into(),
                );
            });
        }
        Err(err) => {
            state().update(|s| {
                s.hilog_running = false;
                s.status_message = StatusText::Custom(
                    format!("{}: {}", nsh_core::t!("status.hilog_prefix"), format_err_detail(&err)).into(),
                );
                push_log(s, format!("[hilog] Start failed: {err}"));
            });
        }
    }
}

pub fn build_busy() -> bool {
    state().with(|s| s.build_busy)
}

pub fn clear_output_logs() {
    state().update(|s| s.output_logs.clear());
}

pub fn cancel_active_build() {
    let _ = app_services().build.cancel_active();
    state().update(|s| {
        s.status_message = StatusText::Key("status.build_cancelling");
    });
}

pub fn device_summary() -> SharedString {
    state().with(|s| {
        if s.devices.is_empty() {
            nsh_core::t!("status.no_device").into()
        } else {
            s.device_summary.clone()
        }
    })
}

pub fn status_message() -> SharedString {
    state().with(|s| s.status_message.resolve())
}

pub fn output_logs() -> Vec<SharedString> {
    state().with(|s| s.output_logs.clone())
}

pub fn diagnostics() -> Vec<Diagnostic> {
    state().with(|s| s.diagnostics.clone())
}

pub fn preview_state_label() -> SharedString {
    match app_services().preview.state() {
        PreviewState::Stopped => nsh_core::t!("panels.preview_state_stopped").into(),
        PreviewState::Starting => nsh_core::t!("panels.preview_state_starting").into(),
        PreviewState::Running => nsh_core::t!("panels.preview_state_running").into(),
    }
}

pub fn toggle_left_sidebar() {
    state().update(|s| s.show_left_sidebar = !s.show_left_sidebar);
}

pub fn toggle_right_panel() {
    state().update(|s| s.show_right_panel = !s.show_right_panel);
}

pub fn toggle_bottom_panel() {
    state().update(|s| s.show_bottom_panel = !s.show_bottom_panel);
}

pub fn select_left_stripe_tab(tab: LeftToolTab) {
    state().update(|s| {
        if s.show_left_sidebar && s.active_left_tab == tab {
            s.show_left_sidebar = false;
        } else {
            s.active_left_tab = tab;
            s.show_left_sidebar = true;
        }
    });
}

pub fn select_right_stripe_tab(tab: RightPanelTab) {
    state().update(|s| {
        if s.show_right_panel && s.active_right_tab == tab {
            s.show_right_panel = false;
        } else {
            s.active_right_tab = tab;
            s.show_right_panel = true;
        }
    });
}

pub fn select_bottom_stripe_tab(tab: BottomTab) {
    state().update(|s| {
        if s.show_bottom_panel && s.active_bottom_tab == tab {
            s.show_bottom_panel = false;
        } else {
            s.active_bottom_tab = tab;
            s.show_bottom_panel = true;
        }
    });
}

pub fn select_file(index: usize) {
    let services = app_services();
    state().update(|s| {
        let (full_path, rel_path, language, loaded_text) = {
            let Some(entry) = s.files.get_mut(index) else {
                return;
            };
            if entry.content.is_none() {
                match services.project.read_project_file(&entry.full_path) {
                    Ok(text) => {
                        entry.content = Some(text.into());
                    }
                    Err(err) => {
                        let msg = format!("{}: {} ({err})", nsh_core::t!("status.err_read_file"), entry.path);
                        s.status_message = StatusText::Custom(msg.clone().into());
                        push_log(s, format!("[fs] {msg}"));
                        return;
                    }
                }
            }
            (
                entry.full_path.clone(),
                entry.path.clone(),
                entry.language,
                entry.content.clone().unwrap_or_default(),
            )
        };

        if !s.open_tabs.contains(&index) {
            s.open_tabs.push(index);
        }
        s.active_file_index = Some(index);
        let _ = services
            .lsp
            .open_document(&full_path, language, loaded_text.as_str());
        s.diagnostics = services
            .lsp
            .lint_document(&full_path, loaded_text.as_str())
            .unwrap_or_default();
        s.outline = services
            .project
            .extract_outline(&full_path, loaded_text.as_str())
            .unwrap_or_default();
        s.status_message = StatusText::Custom(
            format!("{}{rel_path}", nsh_core::t!("status.opened_file")).into(),
        );
    });
}

fn reconcile_open_tabs(s: &mut IdeState, preferred_pos: Option<usize>) {
    if let Some(active) = s.active_file_index {
        if !s.open_tabs.contains(&active) {
            s.active_file_index = if s.open_tabs.is_empty() {
                None
            } else {
                let pos = preferred_pos.unwrap_or(0).min(s.open_tabs.len() - 1);
                Some(s.open_tabs[pos])
            };
        }
    }
    if let Some(split_idx) = s.split_file_index {
        if !s.open_tabs.contains(&split_idx) {
            s.split_file_index = s.active_file_index;
            if s.split_file_index.is_none() {
                s.split_mode = None;
            }
        }
    }
}

pub fn close_tab(index: usize) {
    let services = app_services();
    state().update(|s| {
        if let Some(file) = s.files.get_mut(index) {
            file.pinned = false;
            let _ = services.lsp.close_document(&file.full_path);
        }
        if let Some(pos) = s.open_tabs.iter().position(|&t| t == index) {
            s.open_tabs.remove(pos);
            reconcile_open_tabs(s, Some(pos));
        }
    });
}

pub fn close_active_tab() {
    if let Some(idx) = active_file_index() {
        close_tab(idx);
    }
}

pub fn close_other_tabs(keep_index: usize) {
    state().update(|s| {
        s.open_tabs
            .retain(|&idx| idx == keep_index || s.files.get(idx).is_some_and(|f| f.pinned));
        if s.open_tabs.contains(&keep_index) {
            s.active_file_index = Some(keep_index);
        }
        reconcile_open_tabs(s, None);
        s.status_message = StatusText::Key("status.closed_other_tabs");
    });
}

pub fn close_all_tabs() {
    state().update(|s| {
        s.open_tabs
            .retain(|&idx| s.files.get(idx).is_some_and(|f| f.pinned));
        reconcile_open_tabs(s, None);
        s.status_message = StatusText::Key("status.closed_all_tabs");
    });
}

pub fn close_unmodified_tabs() {
    state().update(|s| {
        let mut closed = 0usize;
        s.open_tabs.retain(|&idx| {
            let keep = s
                .files
                .get(idx)
                .is_some_and(|f| f.pinned || f.dirty);
            if !keep {
                closed += 1;
            }
            keep
        });
        reconcile_open_tabs(s, None);
        s.status_message = StatusText::Custom(
            format!("{}{closed}", nsh_core::t!("status.closed_unmodified_tabs")).into(),
        );
    });
}

pub fn toggle_pin_tab(index: usize) {
    state().update(|s| {
        let Some(file) = s.files.get_mut(index) else {
            return;
        };
        file.pinned = !file.pinned;
        let now_pinned = file.pinned;
        let name = file.display_name.clone();

        // 将已固定标签页前置，未固定标签页按原顺序保留在右侧
        let mut pinned_tabs = Vec::new();
        let mut regular_tabs = Vec::new();
        for &tab_idx in &s.open_tabs {
            if s.files.get(tab_idx).is_some_and(|f| f.pinned) {
                pinned_tabs.push(tab_idx);
            } else {
                regular_tabs.push(tab_idx);
            }
        }
        pinned_tabs.extend(regular_tabs);
        s.open_tabs = pinned_tabs;

        s.status_message = StatusText::Custom(
            if now_pinned {
                format!("{}{name}", nsh_core::t!("status.tab_pinned"))
            } else {
                format!("{}{name}", nsh_core::t!("status.tab_unpinned"))
            }
            .into(),
        );
    });
}

pub fn copy_tab_path(index: usize, kind: CopyPathKind) {
    state().update(|s| {
        let Some(file) = s.files.get(index) else {
            return;
        };
        let (value, label) = match kind {
            CopyPathKind::Absolute => (file.full_path.display().to_string(), nsh_core::t!("status.copy_abs")),
            CopyPathKind::Relative => (file.path.to_string(), nsh_core::t!("status.copy_rel")),
            CopyPathKind::FileName => (file.display_name.to_string(), nsh_core::t!("status.copy_name")),
        };
        let _ = set_clipboard_text(value.clone());
        s.status_message = StatusText::Custom(
            format!("{}{label}: {value}", nsh_core::t!("status.copied_prefix")).into(),
        );
        push_log(s, format!("[clipboard] Copied {label}: {value}"));
    });
}

pub fn split_tab(index: usize, dir: SplitDirection) {
    let services = app_services();
    state().update(|s| {
        let (display_name, rel_path) = {
            let Some(entry) = s.files.get_mut(index) else {
                return;
            };
            if entry.content.is_none() {
                match services.project.read_project_file(&entry.full_path) {
                    Ok(text) => entry.content = Some(text.into()),
                    Err(err) => {
                        let msg = format!("{}: {} ({err})", nsh_core::t!("status.err_read_file"), entry.path);
                        s.status_message = StatusText::Custom(msg.clone().into());
                        push_log(s, format!("[fs] {msg}"));
                        return;
                    }
                }
            }
            (entry.display_name.clone(), entry.path.clone())
        };
        if !s.open_tabs.contains(&index) {
            s.open_tabs.push(index);
        }
        s.split_mode = Some(dir);
        s.split_file_index = Some(index);
        let dir_key = match dir {
            SplitDirection::Right => "status.split_right_done",
            SplitDirection::Down => "status.split_down_done",
        };
        s.status_message = StatusText::Custom(
            format!("{}{display_name}", nsh_core::t!(dir_key)).into(),
        );
        push_log(s, format!("[editor] Split -> {rel_path}"));
    });
}

pub fn close_split() {
    state().update(|s| {
        s.split_mode = None;
        s.split_file_index = None;
        s.status_message = StatusText::Key("status.split_closed");
    });
}

pub fn open_in_file_manager(index: usize) {
    state().update(|s| {
        let Some(file) = s.files.get(index) else {
            return;
        };
        let _ = nsh_core::element::reveal_path(&file.full_path);
        s.status_message = StatusText::Custom(
            format!("{}{}", nsh_core::t!("status.revealed_in_fm"), file.path).into(),
        );
        push_log(s, format!("[os] Reveal path: {}", file.full_path.display()));
    });
}

pub fn open_in_system_app(index: usize) {
    state().update(|s| {
        let Some(file) = s.files.get(index) else {
            return;
        };
        let _ = nsh_core::element::open_path(&file.full_path);
        s.status_message = StatusText::Custom(
            format!("{}{}", nsh_core::t!("status.opened_in_app"), file.display_name).into(),
        );
        push_log(s, format!("[os] Open path: {}", file.full_path.display()));
    });
}

pub fn open_in_terminal(index: usize) {
    let services = app_services();
    state().update(|s| {
        let Some(file) = s.files.get(index) else {
            return;
        };
        let parent = file
            .full_path
            .parent()
            .unwrap_or(&s.project.root)
            .display()
            .to_string();
        let escaped = parent.replace('\'', "'\\''");
        let cmd = format!("cd '{escaped}'\r");
        s.show_bottom_panel = true;
        s.active_bottom_tab = BottomTab::Terminal;
        if let Some(sid) = s.terminal_session_id {
            let _ = services.terminal.write_input(sid, cmd.as_bytes());
        } else {
            s.pending_terminal_cd = Some(cmd);
        }
        s.status_message = StatusText::Custom(
            format!("{}{parent}", nsh_core::t!("status.located_in_terminal")).into(),
        );
        push_log(s, format!("[terminal] cd {parent}"));
    });
}

pub fn open_local_history_stub(index: usize, action: &'static str) {
    state().update(|s| {
        let target = s
            .files
            .get(index)
            .map(|f| f.path.as_str())
            .unwrap_or("<unknown>");
        s.show_bottom_panel = true;
        s.active_bottom_tab = BottomTab::BuildOutput;
        s.status_message = StatusText::Custom(
            format!("{} ({action}): {target}", nsh_core::t!("status.local_history_stub")).into(),
        );
        push_log(s, format!("[history] Local History ({action}) -> {target}"));
    });
}

pub fn open_git_stub(index: usize, action: &'static str) {
    state().update(|s| {
        let target = s
            .files
            .get(index)
            .map(|f| f.path.as_str())
            .unwrap_or("<unknown>");
        s.show_bottom_panel = true;
        s.active_bottom_tab = BottomTab::BuildOutput;
        s.status_message = StatusText::Custom(
            format!("{} ({action}): {target}", nsh_core::t!("status.git_stub")).into(),
        );
        push_log(s, format!("[git] Git ({action}) -> {target}"));
    });
}

pub fn begin_rename_tab(index: usize) {
    state().update(|s| {
        let Some(file) = s.files.get(index) else {
            return;
        };
        s.rename_target = Some(index);
        s.rename_draft = file.display_name.to_string();
        s.rename_error = None;
    });
}

pub fn set_rename_draft(next: String) {
    state().update(|s| {
        s.rename_draft = next;
        s.rename_error = None;
    });
}

pub fn cancel_rename_tab() {
    state().update(|s| {
        s.rename_target = None;
        s.rename_draft.clear();
        s.rename_error = None;
    });
}

pub fn commit_rename_tab() {
    let services = app_services();
    state().update(|s| {
        let Some(idx) = s.rename_target else {
            return;
        };
        let new_name = s.rename_draft.trim().to_owned();
        if new_name.is_empty() || new_name == "." || new_name == ".." {
            s.rename_error = Some(nsh_core::t!("status.err_empty_name").into());
            return;
        }
        if new_name.contains('/') || new_name.contains('\\') {
            s.rename_error = Some(nsh_core::t!("status.err_rename_sep").into());
            return;
        }
        let Some(file) = s.files.get(idx).cloned() else {
            s.rename_target = None;
            return;
        };
        if new_name == file.display_name.as_str() {
            s.rename_target = None;
            s.rename_draft.clear();
            s.rename_error = None;
            return;
        }
        let Some(parent_dir) = file.full_path.parent() else {
            s.rename_error = Some(nsh_core::t!("status.err_resolve_parent").into());
            return;
        };
        let new_full_path = parent_dir.join(&new_name);
        if let Err(err) = services
            .project
            .rename_project_file(&file.full_path, &new_full_path)
        {
            s.rename_error = Some(format!("{}: {err}", nsh_core::t!("status.err_rename_failed")).into());
            return;
        }

        let old_rel = file.path.clone();
        let new_rel: SharedString = match old_rel.rsplit_once('/') {
            Some((dir_prefix, _)) => format!("{dir_prefix}/{new_name}").into(),
            None => new_name.clone().into(),
        };
        let new_lang = infer_language_from_name(&new_name);

        if let Some(entry) = s.files.get_mut(idx) {
            entry.full_path = new_full_path;
            entry.path = new_rel.clone();
            entry.display_name = new_name.clone().into();
            if let Some(lang) = new_lang {
                entry.language = lang;
            }
        }
        for node in &mut s.tree_nodes {
            if node.file_index == Some(idx) {
                node.id = new_rel.clone();
                node.name = new_name.clone().into();
                if let Some(lang) = new_lang {
                    node.language = Some(lang);
                }
            }
        }

        s.rename_target = None;
        s.rename_draft.clear();
        s.rename_error = None;
        s.status_message = StatusText::Custom(
            format!("{}{} -> {}", nsh_core::t!("status.renamed_file"), old_rel, new_rel).into(),
        );
        push_log(s, format!("[fs] Renamed {} -> {}", old_rel, new_rel));
    });
}

fn infer_language_from_name(name: &str) -> Option<LanguageId> {
    let ext = Path::new(name).extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "ets" => Some(LanguageId::ArkTs),
        "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" => Some(LanguageId::TypeScript),
        "json5" | "json" => Some(LanguageId::Json5),
        "c" | "cc" | "cpp" | "cxx" | "h" | "hh" | "hpp" => Some(LanguageId::Cpp),
        "cj" => Some(LanguageId::Cangjie),
        "rs" => Some(LanguageId::Rust),
        _ => None,
    }
}

pub fn update_active_content(next: SharedString) {
    let services = app_services();
    state().update(|s| {
        let Some(idx) = s.active_file_index else {
            return;
        };
        let (full_path, language) = {
            let Some(file) = s.files.get_mut(idx) else {
                return;
            };
            if file.content.as_ref() == Some(&next) {
                return;
            }
            file.content = Some(next.clone());
            file.dirty = true;
            (file.full_path.clone(), file.language)
        };
        let _ = services
            .lsp
            .change_document(&full_path, language, next.as_str());
        if let Ok(diags) = services.lsp.lint_document(&full_path, next.as_str()) {
            s.diagnostics = diags;
        }
        s.outline = services
            .project
            .extract_outline(&full_path, next.as_str())
            .unwrap_or_default();
    });
}

pub fn update_split_content(next: SharedString) {
    state().update(|s| {
        if let Some(idx) = s.split_file_index {
            if let Some(file) = s.files.get_mut(idx) {
                if file.content.as_ref() != Some(&next) {
                    file.content = Some(next);
                    file.dirty = true;
                }
            }
        }
    });
}

pub fn save_active_file() {
    let services = app_services();
    state().update(|s| {
        let Some(idx) = s.active_file_index else {
            return;
        };
        let (full_path, rel_path, snapshot, write_res) = {
            let Some(file) = s.files.get_mut(idx) else {
                return;
            };
            let Some(content) = file.content.as_ref() else {
                return;
            };
            let snapshot = content.clone();
            let res = services
                .project
                .write_project_file(&file.full_path, snapshot.as_str());
            if res.is_ok() {
                file.dirty = false;
            }
            (file.full_path.clone(), file.path.clone(), snapshot, res)
        };
        match write_res {
            Ok(()) => {
                log::info!("Saved active file {}", rel_path);
                if let Ok(diags) = services.lsp.lint_document(&full_path, snapshot.as_str()) {
                    s.diagnostics = diags;
                }
                s.status_message = StatusText::Custom(
                    format!("{}{rel_path}", nsh_core::t!("status.saved_file")).into(),
                );
                push_log(s, format!("[fs] Saved {rel_path}"));
            }
            Err(err) => {
                log::error!("Failed to save active file {rel_path}: {err}");
                s.status_message = StatusText::Custom(
                    format!("{}: {err}", nsh_core::t!("status.save_file_failed")).into(),
                );
                push_log(s, format!("[fs] Save failed {rel_path}: {err}"));
            }
        }
    });
}

pub fn trigger_sync() {
    let services = app_services();
    let (busy, root, toolchain) = state().with(|s| {
        (s.build_busy, s.project.root.clone(), s.toolchain.clone())
    });
    if busy {
        return;
    }

    state().update(|s| {
        s.build_busy = true;
        s.show_bottom_panel = true;
        s.active_bottom_tab = BottomTab::BuildOutput;
        s.status_message = StatusText::Key("status.syncing");
        push_log(s, format!("[sync] Starting project sync at {}", root.display()));
    });

    let (tx, rx) = mpsc::channel();
    *build_rx_slot().lock().unwrap_or_else(|e| e.into_inner()) = Some(rx);
    std::thread::spawn(move || {
        let report = services
            .build
            .run_sync(&root, &toolchain)
            .map_err(|e| e.to_string());
        let _ = tx.send(BuildJobOutcome {
            kind: BuildJobKind::Sync,
            report,
            deploy_note: None,
            started_hilog: false,
            debug_session: None,
        });
    });
}

fn active_module_name(selected_module: &str) -> String {
    selected_module
        .split('|')
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("entry")
        .to_owned()
}

pub fn trigger_build() {
    let services = app_services();
    let (busy, root, selected_module, target, toolchain) = state().with(|s| {
        (
            s.build_busy,
            s.project.root.clone(),
            s.selected_module.to_string(),
            s.selected_target,
            s.toolchain.clone(),
        )
    });
    if busy {
        return;
    }

    let module_name = active_module_name(&selected_module);
    state().update(|s| {
        s.build_busy = true;
        s.show_bottom_panel = true;
        s.active_bottom_tab = BottomTab::BuildOutput;
        s.status_message = StatusText::Custom(
            format!("{}{module_name} ({target:?})...", nsh_core::t!("status.building")).into(),
        );
        push_log(s, format!("[build] Starting {target:?} build for module '{module_name}'"));
    });

    let (tx, rx) = mpsc::channel();
    *build_rx_slot().lock().unwrap_or_else(|e| e.into_inner()) = Some(rx);
    std::thread::spawn(move || {
        let req = BuildRequest {
            workspace_root: root,
            module_name,
            product_name: "default".to_owned(),
            target: Some(target),
            sign: false,
            toolchain,
        };
        let report = services.build.run_build(&req).map_err(|e| e.to_string());
        let _ = tx.send(BuildJobOutcome {
            kind: BuildJobKind::Build,
            report,
            deploy_note: None,
            started_hilog: false,
            debug_session: None,
        });
    });
}

pub fn trigger_run() {
    let services = app_services();
    let (busy, root, selected_module, target, toolchain, device_id, bundle_name, ability_name) =
        state().with(|s| {
            let module_name = active_module_name(s.selected_module.as_str());
            let ability = s
                .project
                .modules
                .iter()
                .find(|m| m.name == module_name)
                .and_then(|m| m.abilities.first().cloned())
                .unwrap_or_else(|| "EntryAbility".to_owned());
            let bundle = s
                .project
                .bundle_name
                .clone()
                .unwrap_or_else(|| "com.opendeveco.sample".to_owned());
            (
                s.build_busy,
                s.project.root.clone(),
                module_name,
                s.selected_target,
                s.toolchain.clone(),
                s.selected_device_id.clone().unwrap_or_default(),
                bundle,
                ability,
            )
        });
    if busy {
        return;
    }

    state().update(|s| {
        s.build_busy = true;
        s.show_bottom_panel = true;
        s.active_bottom_tab = BottomTab::BuildOutput;
        s.status_message = StatusText::Custom(
            format!("{}{selected_module}...", nsh_core::t!("status.running_deploy")).into(),
        );
        push_log(
            s,
            format!("[run] Pipeline: build + sign + install + launch ({bundle_name}/{ability_name})"),
        );
    });

    let (tx, rx) = mpsc::channel();
    *build_rx_slot().lock().unwrap_or_else(|e| e.into_inner()) = Some(rx);
    std::thread::spawn(move || {
        services.device.configure_toolchain(&toolchain);
        let req = BuildRequest {
            workspace_root: root,
            module_name: selected_module.clone(),
            product_name: "default".to_owned(),
            target: Some(target),
            sign: true,
            toolchain,
        };
        let report = services.build.run_build(&req).map_err(|e| e.to_string());
        let mut deploy_note = None;
        let mut started_hilog = false;

        if let Ok(ref rep) = report {
            if rep.success {
                if let Some(ref artifact) = rep.artifact {
                    let install_res = services
                        .device
                        .install_package(&device_id, &artifact.output_path);
                    match install_res {
                        Ok(()) => {
                            let launch_res = services.device.launch_ability(&LaunchConfig {
                                device_id: device_id.clone(),
                                bundle_name: bundle_name.clone(),
                                ability_name: ability_name.clone(),
                                module_name: Some(selected_module.clone()),
                                debug_mode: false,
                            });
                            match launch_res {
                                Ok(_) => {
                                    started_hilog = services
                                        .device
                                        .start_hilog(&device_id, None)
                                        .is_ok();
                                    deploy_note = Some(Ok(format!(
                                        "Installed & launched {bundle_name}/{ability_name}"
                                    )));
                                }
                                Err(err) => {
                                    deploy_note = Some(Err(format!("Launch failed: {err}")));
                                }
                            }
                        }
                        Err(err) => {
                            deploy_note = Some(Err(format!("Install failed: {err}")));
                        }
                    }
                } else {
                    deploy_note = Some(Err("No artifact found to install".to_owned()));
                }
            }
        }

        let _ = tx.send(BuildJobOutcome {
            kind: BuildJobKind::Run {
                device_id,
                bundle_name,
                ability_name,
                module_name: selected_module,
            },
            report,
            deploy_note,
            started_hilog,
            debug_session: None,
        });
    });
}

fn allocate_free_local_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .and_then(|l| l.local_addr())
        .map(|a| a.port())
        .unwrap_or(18765)
}

/// 轮询后台构建流、HiLog 流、DAP 调试快照与异步任务完成状态（UI 线程定时调用）。
pub fn poll_runtime_streams() {
    let services = app_services();
    let streamed = services.build.drain_output();
    let hilogs = services.device.drain_hilog();
    let active_debug_sid = state().with(|s| s.debug_session_id.clone());
    let live_debug_snap = active_debug_sid
        .as_deref()
        .and_then(|sid| services.dap.snapshot(sid));

    let finished = {
        let mut guard = build_rx_slot().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(rx) = guard.as_ref() {
            match rx.try_recv() {
                Ok(outcome) => {
                    *guard = None;
                    Some(outcome)
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    *guard = None;
                    None
                }
                Err(mpsc::TryRecvError::Empty) => None,
            }
        } else {
            None
        }
    };

    let ohpm_search_done = {
        let mut guard = ohpm_search_rx_slot().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(rx) = guard.as_ref() {
            match rx.try_recv() {
                Ok(out) => {
                    *guard = None;
                    Some(out)
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    *guard = None;
                    None
                }
                Err(mpsc::TryRecvError::Empty) => None,
            }
        } else {
            None
        }
    };

    let ohpm_op_done = {
        let mut guard = ohpm_op_rx_slot().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(rx) = guard.as_ref() {
            match rx.try_recv() {
                Ok(out) => {
                    *guard = None;
                    Some(out)
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    *guard = None;
                    None
                }
                Err(mpsc::TryRecvError::Empty) => None,
            }
        } else {
            None
        }
    };

    let debug_changed = match (&live_debug_snap, state().with(|s| s.debug_snapshot.clone())) {
        (Some(new_s), Some(old_s)) => new_s != &old_s,
        (Some(_), None) => true,
        _ => false,
    };

    if streamed.is_empty()
        && hilogs.is_empty()
        && finished.is_none()
        && ohpm_search_done.is_none()
        && ohpm_op_done.is_none()
        && !debug_changed
    {
        return;
    }

    let mut jump_to_paused: Option<(PathBuf, u32, u32)> = None;

    state().update(|s| {
        for line in streamed {
            push_log(s, line);
        }
        if !hilogs.is_empty() {
            s.hilog_entries.extend(hilogs);
            if s.hilog_entries.len() > 2000 {
                let overflow = s.hilog_entries.len() - 2000;
                s.hilog_entries.drain(0..overflow);
            }
        }
        if let Some(snap) = live_debug_snap {
            for line in &snap.console_lines {
                let shared: SharedString = line.clone().into();
                if !s.debug_console_logs.contains(&shared) {
                    s.debug_console_logs.push(shared);
                }
            }
            if matches!(snap.status, DebugSessionStatus::Paused { .. }) {
                if let Some(top) = snap.frames.first() {
                    let loc = (top.file.clone(), top.line);
                    if s.last_paused_location.as_ref() != Some(&loc) {
                        s.last_paused_location = Some(loc);
                        if let Some(ref f) = top.file {
                            jump_to_paused = Some((f.clone(), top.line, top.column));
                        }
                    }
                }
            } else {
                s.last_paused_location = None;
            }
            s.debug_snapshot = Some(snap);
        }
        if let Some(search_out) = ohpm_search_done {
            s.ohpm_busy = false;
            match search_out.result {
                Ok(res) => {
                    s.ohpm_page = res.page;
                    s.ohpm_pages = res.pages;
                    s.ohpm_total = res.total;
                    if search_out.append {
                        for row in res.rows {
                            if !s.ohpm_results.iter().any(|r| r.name == row.name) {
                                s.ohpm_results.push(row);
                            }
                        }
                    } else {
                        s.ohpm_results = res.rows;
                    }
                    let msg = format!(
                        "{}{} ({}/{})",
                        nsh_core::t!("status.ohpm_search_done"),
                        s.ohpm_total,
                        s.ohpm_page,
                        s.ohpm_pages
                    );
                    s.ohpm_notice = Some(msg.clone().into());
                    s.status_message = StatusText::Custom(msg.into());
                }
                Err(err) => {
                    s.ohpm_notice = Some(err.clone().into());
                    s.status_message = StatusText::Custom(err.into());
                }
            }
        }
        if let Some(op_out) = ohpm_op_done {
            s.ohpm_busy = false;
            if let Ok(mods) = services.project.list_ohpm_modules(&s.project.root) {
                s.ohpm_modules = mods;
                if s.ohpm_selected_module >= s.ohpm_modules.len() {
                    s.ohpm_selected_module = 0;
                }
            }
            match op_out.report {
                Ok(rep) if rep.success => {
                    let msg = format!(
                        "{}: {}",
                        nsh_core::t!("status.ohpm_install_done"),
                        op_out.pkg_name
                    );
                    s.ohpm_notice = Some(msg.clone().into());
                    s.status_message = StatusText::Custom(msg.into());
                    push_log(s, format!("[ohpm] Installed/synced {}", op_out.pkg_name));
                }
                Ok(_) => {
                    let msg = format!(
                        "{}: {}",
                        nsh_core::t!("status.ohpm_install_failed"),
                        op_out.pkg_name
                    );
                    s.ohpm_notice = Some(msg.clone().into());
                    s.status_message = StatusText::Custom(msg.into());
                }
                Err(err) => {
                    let msg = format!(
                        "{}{}",
                        nsh_core::t!("status.ohpm_updated_manifest"),
                        op_out.pkg_name
                    );
                    s.ohpm_notice = Some(format!("{msg} ({err})").into());
                    s.status_message = StatusText::Custom(msg.into());
                    push_log(s, format!("[ohpm] CLI sync note ({}): {err}", op_out.pkg_name));
                }
            }
        }
        if let Some(outcome) = finished {
            s.build_busy = false;
            match outcome.report {
                Ok(rep) => {
                    if !rep.diagnostics.is_empty() || !rep.success {
                        s.diagnostics = rep.diagnostics;
                    }
                    match outcome.kind {
                        BuildJobKind::Sync => {
                            if rep.success {
                                s.status_message = StatusText::Custom(
                                    format!(
                                        "{} ({} ms)",
                                        nsh_core::t!("status.sync_completed"),
                                        rep.elapsed_ms
                                    )
                                    .into(),
                                );
                                push_log(
                                    s,
                                    format!("[sync] Completed in {} ms", rep.elapsed_ms),
                                );
                            } else {
                                s.status_message = StatusText::Key("status.sync_failed");
                                if !s.diagnostics.is_empty() {
                                    s.active_bottom_tab = BottomTab::Problems;
                                }
                            }
                        }
                        BuildJobKind::Build => {
                            if rep.success {
                                if let Some(art) = rep.artifact {
                                    s.status_message = StatusText::Custom(
                                        format!(
                                            "{}{}",
                                            nsh_core::t!("status.built_artifact"),
                                            art.output_path.display()
                                        )
                                        .into(),
                                    );
                                    push_log(
                                        s,
                                        format!(
                                            "[build] Artifact ready (signed={}): {}",
                                            art.signed,
                                            art.output_path.display()
                                        ),
                                    );
                                } else {
                                    s.status_message = StatusText::Custom(
                                        format!(
                                            "{} ({} ms)",
                                            nsh_core::t!("status.build_finished"),
                                            rep.elapsed_ms
                                        )
                                        .into(),
                                    );
                                }
                            } else {
                                s.status_message = StatusText::Key("status.build_failed");
                                if !s.diagnostics.is_empty() {
                                    s.active_bottom_tab = BottomTab::Problems;
                                }
                            }
                        }
                        BuildJobKind::Run {
                            device_id,
                            bundle_name,
                            ability_name,
                            module_name,
                        } => {
                            let _ = (device_id, module_name);
                            match outcome.deploy_note {
                                Some(Ok(msg)) => {
                                    s.status_message = StatusText::Custom(msg.clone().into());
                                    push_log(s, format!("[run] {msg}"));
                                    if outcome.started_hilog {
                                        s.hilog_running = true;
                                        s.active_bottom_tab = BottomTab::HiLog;
                                    }
                                }
                                Some(Err(err)) => {
                                    s.status_message =
                                        StatusText::Custom(format_err_detail(&err).into());
                                    push_log(s, format!("[run] {err}"));
                                }
                                None => {
                                    s.status_message = StatusText::Custom(
                                        format!(
                                            "{}{bundle_name}/{ability_name}",
                                            nsh_core::t!("status.run_aborted")
                                        )
                                        .into(),
                                    );
                                    if !s.diagnostics.is_empty() {
                                        s.active_bottom_tab = BottomTab::Problems;
                                    }
                                }
                            }
                        }
                        BuildJobKind::Debug {
                            device_id,
                            bundle_name,
                            ability_name,
                            module_name,
                        } => {
                            let _ = (device_id, module_name);
                            if outcome.started_hilog {
                                s.hilog_running = true;
                            }
                            match outcome.debug_session {
                                Some(Ok(snap)) => {
                                    s.debug_session_id = Some(snap.session_id.clone());
                                    for line in &snap.console_lines {
                                        s.debug_console_logs.push(line.clone().into());
                                    }
                                    s.status_message = StatusText::Custom(
                                        format!(
                                            "{}{}",
                                            nsh_core::t!("status.debug_started"),
                                            snap.session_id
                                        )
                                        .into(),
                                    );
                                    s.debug_snapshot = Some(snap);
                                    s.active_bottom_tab = BottomTab::Debug;
                                }
                                Some(Err(err)) => {
                                    s.status_message = StatusText::Custom(
                                        format!(
                                            "{}: {}",
                                            nsh_core::t!("status.debug_prefix"),
                                            format_err_detail(&err)
                                        )
                                        .into(),
                                    );
                                    s.debug_console_logs
                                        .push(format!("[dap] Error: {err}").into());
                                    push_log(s, format!("[dap] Debug failed: {err}"));
                                    s.active_bottom_tab = BottomTab::Debug;
                                }
                                None => {
                                    let note = outcome
                                        .deploy_note
                                        .and_then(|r| r.err())
                                        .unwrap_or_else(|| {
                                            format!(
                                                "{}{bundle_name}/{ability_name}",
                                                nsh_core::t!("status.run_aborted")
                                            )
                                        });
                                    s.status_message = StatusText::Custom(note.clone().into());
                                    s.debug_console_logs.push(format!("[dap] {note}").into());
                                    if !s.diagnostics.is_empty() {
                                        s.active_bottom_tab = BottomTab::Problems;
                                    }
                                }
                            }
                        }
                    }
                }
                Err(err) => {
                    s.status_message = StatusText::Custom(
                        format!(
                            "{}{}",
                            nsh_core::t!("status.pipeline_error"),
                            format_err_detail(&err)
                        )
                        .into(),
                    );
                    push_log(s, format!("[build] Error: {err}"));
                }
            }
        }
    });

    if let Some((file, line, col)) = jump_to_paused {
        open_diagnostic_location(file, line, col);
    }
}

pub fn open_diagnostic_location(file: PathBuf, line: u32, column: u32) {
    let services = app_services();
    state().update(|s| {
        let canon = file.canonicalize().unwrap_or_else(|_| file.clone());
        if let Some(idx) = s.files.iter().position(|f| {
            f.full_path == file
                || f.full_path.canonicalize().unwrap_or_else(|_| f.full_path.clone()) == canon
        }) {
            if let Some(entry) = s.files.get_mut(idx) {
                if entry.content.is_none() {
                    if let Ok(text) = services.project.read_project_file(&entry.full_path) {
                        entry.content = Some(text.into());
                    }
                }
            }
            if !s.open_tabs.contains(&idx) {
                s.open_tabs.push(idx);
            }
            s.active_file_index = Some(idx);
            s.pending_jump = Some((line.saturating_sub(1), column.saturating_sub(1)));
            s.status_message = StatusText::Custom(
                format!("{}:{line}:{column}", file.display()).into(),
            );
            return;
        }
        if file.is_file() {
            if let Ok(text) = services.project.read_project_file(&file) {
                let rel = file
                    .strip_prefix(&s.project.root)
                    .map(|p| p.to_string_lossy().replace('\\', "/"))
                    .unwrap_or_else(|_| file.to_string_lossy().to_string());
                let name = file
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("file")
                    .to_owned();
                let language = infer_language_from_name(&name).unwrap_or(LanguageId::ArkTs);
                let idx = s.files.len();
                s.files.push(FileEntry {
                    full_path: file.clone(),
                    path: rel.into(),
                    display_name: name.into(),
                    language,
                    content: Some(text.clone().into()),
                    dirty: false,
                    pinned: false,
                });
                s.open_tabs.push(idx);
                s.active_file_index = Some(idx);
                s.pending_jump = Some((line.saturating_sub(1), column.saturating_sub(1)));
                let _ = services.lsp.open_document(&file, language, &text);
                s.status_message = StatusText::Custom(
                    format!("{}:{line}:{column}", file.display()).into(),
                );
            }
        }
    });
}

pub fn trigger_debug() {
    let services = app_services();
    let (
        busy,
        root,
        selected_module,
        target,
        toolchain,
        device_id,
        bundle_name,
        ability_name,
        breakpoints,
        existing_sid,
    ) = state().with(|s| {
        let module_name = active_module_name(s.selected_module.as_str());
        let ability = s
            .project
            .modules
            .iter()
            .find(|m| m.name == module_name)
            .and_then(|m| m.abilities.first().cloned())
            .unwrap_or_else(|| "EntryAbility".to_owned());
        let bundle = s
            .project
            .bundle_name
            .clone()
            .unwrap_or_else(|| "com.opendeveco.sample".to_owned());
        (
            s.build_busy,
            s.project.root.clone(),
            module_name,
            s.selected_target,
            s.toolchain.clone(),
            s.selected_device_id.clone().unwrap_or_default(),
            bundle,
            ability,
            s.breakpoints.clone(),
            s.debug_session_id.clone(),
        )
    });
    if busy {
        return;
    }
    if let Some(old_sid) = existing_sid {
        let _ = services.dap.stop_session(&DebugSessionHandle { session_id: old_sid });
    }

    if device_id.is_empty() {
        state().update(|s| {
            s.show_bottom_panel = true;
            s.active_bottom_tab = BottomTab::Debug;
            s.status_message = StatusText::Key("status.no_hdc_device");
            s.debug_console_logs
                .push("[dap] Aborted: no connected HDC device selected".into());
            push_log(s, "[dap] Aborted: no connected HDC device");
        });
        return;
    }

    state().update(|s| {
        s.build_busy = true;
        s.show_bottom_panel = true;
        s.active_bottom_tab = BottomTab::Debug;
        s.debug_session_id = None;
        s.debug_snapshot = None;
        s.last_paused_location = None;
        s.debug_console_logs.clear();
        s.debug_console_logs.push(
            format!("[dap] Starting debug pipeline ({bundle_name}/{ability_name}, bps={})...", breakpoints.len())
                .into(),
        );
        s.status_message = StatusText::Custom(
            format!("{}{selected_module}...", nsh_core::t!("status.running_deploy")).into(),
        );
    });

    let (tx, rx) = mpsc::channel();
    *build_rx_slot().lock().unwrap_or_else(|e| e.into_inner()) = Some(rx);
    std::thread::spawn(move || {
        services.device.configure_toolchain(&toolchain);
        let req = BuildRequest {
            workspace_root: root.clone(),
            module_name: selected_module.clone(),
            product_name: "default".to_owned(),
            target: Some(target),
            sign: true,
            toolchain: toolchain.clone(),
        };
        let report = services.build.run_build(&req).map_err(|e| e.to_string());
        let mut deploy_note = None;
        let mut started_hilog = false;
        let mut debug_session = None;

        if let Ok(ref rep) = report {
            if rep.success {
                if let Some(ref artifact) = rep.artifact {
                    match services
                        .device
                        .install_package(&device_id, &artifact.output_path)
                    {
                        Ok(()) => {
                            let launch_res = services.device.launch_ability(&LaunchConfig {
                                device_id: device_id.clone(),
                                bundle_name: bundle_name.clone(),
                                ability_name: ability_name.clone(),
                                module_name: Some(selected_module.clone()),
                                debug_mode: true,
                            });
                            match launch_res {
                                Ok(_) => {
                                    let mut pid = None;
                                    for _ in 0..5 {
                                        if let Ok(Some(found)) =
                                            services.device.resolve_pid(&device_id, &bundle_name)
                                        {
                                            pid = Some(found);
                                            break;
                                        }
                                        std::thread::sleep(std::time::Duration::from_millis(350));
                                    }
                                    let pid_str = pid.map(|p| p.to_string());
                                    started_hilog = services
                                        .device
                                        .start_hilog(&device_id, pid_str.as_deref())
                                        .is_ok();

                                    let local_port = if let Some(p) = pid {
                                        let port = allocate_free_local_port();
                                        let _ = services.device.port_forward(
                                            &device_id,
                                            &format!("tcp:{port}"),
                                            &format!("ark:{p}@Debugger"),
                                        );
                                        Some(port)
                                    } else {
                                        None
                                    };

                                    let cfg = DebugSessionConfig {
                                        device_id: device_id.clone(),
                                        bundle_name: bundle_name.clone(),
                                        ability_name: Some(ability_name.clone()),
                                        enable_native_lldb: false,
                                        workspace_root: Some(root),
                                        pid,
                                        local_debug_port: local_port,
                                        toolchain: Some(toolchain),
                                        initial_breakpoints: breakpoints,
                                    };
                                    debug_session = Some(match services.dap.start_session(cfg) {
                                        Ok(handle) => Ok(services
                                            .dap
                                            .snapshot(&handle.session_id)
                                            .unwrap_or_else(|| DebugSessionSnapshot {
                                                session_id: handle.session_id,
                                                backend: DebugBackendKind::ArktsDap,
                                                status: DebugSessionStatus::Running,
                                                ..DebugSessionSnapshot::default()
                                            })),
                                        Err(err) => Err(err.to_string()),
                                    });
                                }
                                Err(err) => {
                                    deploy_note = Some(Err(format!("Debug launch failed: {err}")));
                                }
                            }
                        }
                        Err(err) => {
                            deploy_note = Some(Err(format!("Install failed: {err}")));
                        }
                    }
                } else {
                    deploy_note = Some(Err("No artifact found to install".to_owned()));
                }
            }
        }

        let _ = tx.send(BuildJobOutcome {
            kind: BuildJobKind::Debug {
                device_id,
                bundle_name,
                ability_name,
                module_name: selected_module,
            },
            report,
            deploy_note,
            started_hilog,
            debug_session,
        });
    });
}

pub fn toggle_breakpoint_at_line(line0: u32) {
    let services = app_services();
    let line1 = line0.saturating_add(1);
    state().update(|s| {
        let Some(idx) = s.active_file_index else {
            return;
        };
        let Some(file) = s.files.get(idx).cloned() else {
            return;
        };
        let removed = if let Some(pos) = s
            .breakpoints
            .iter()
            .position(|bp| bp.file == file.full_path && bp.line == line1)
        {
            s.breakpoints.remove(pos);
            true
        } else {
            s.breakpoints.push(SourceBreakpoint {
                file: file.full_path.clone(),
                line: line1,
                condition: None,
                verified: false,
            });
            false
        };

        let file_lines: Vec<u32> = s
            .breakpoints
            .iter()
            .filter(|bp| bp.file == file.full_path)
            .map(|bp| bp.line)
            .collect();

        if let Some(ref sid) = s.debug_session_id {
            if let Ok(applied) = services.dap.set_breakpoints(sid, &file.full_path, &file_lines) {
                s.breakpoints.retain(|bp| bp.file != file.full_path);
                s.breakpoints.extend(applied);
            }
        }

        let msg = if removed {
            format!("{} {}:{line1}", nsh_core::t!("status.bp_removed"), file.display_name)
        } else {
            format!("{} {}:{line1}", nsh_core::t!("status.bp_added"), file.display_name)
        };
        s.status_message = StatusText::Custom(msg.into());
    });
}

pub fn all_breakpoints() -> Vec<SourceBreakpoint> {
    state().with(|s| s.breakpoints.clone())
}

pub fn active_file_breakpoints() -> Vec<u32> {
    state().with(|s| {
        let Some(idx) = s.active_file_index else {
            return Vec::new();
        };
        let Some(file) = s.files.get(idx) else {
            return Vec::new();
        };
        s.breakpoints
            .iter()
            .filter(|bp| bp.file == file.full_path)
            .map(|bp| bp.line)
            .collect()
    })
}

pub fn active_debug_paused_line() -> Option<u32> {
    state().with(|s| {
        let snap = s.debug_snapshot.as_ref()?;
        if !matches!(snap.status, DebugSessionStatus::Paused { .. }) {
            return None;
        }
        let idx = s.active_file_index?;
        let file = s.files.get(idx)?;
        let selected = snap
            .selected_frame_id
            .and_then(|fid| snap.frames.iter().find(|f| f.id == fid))
            .or_else(|| snap.frames.first())?;
        if selected
            .file
            .as_ref()
            .is_some_and(|p| p == &file.full_path || p.ends_with(file.path.as_str()))
        {
            Some(selected.line)
        } else {
            None
        }
    })
}

pub fn debug_snapshot() -> Option<DebugSessionSnapshot> {
    state().with(|s| s.debug_snapshot.clone())
}

pub fn debug_console_logs() -> Vec<SharedString> {
    state().with(|s| s.debug_console_logs.clone())
}

pub fn debug_eval_input() -> String {
    state().with(|s| s.debug_eval_input.clone())
}

pub fn set_debug_eval_input(value: String) {
    state().update(|s| s.debug_eval_input = value);
}

pub fn debug_eval_result() -> Option<SharedString> {
    state().with(|s| s.debug_eval_result.clone())
}

pub fn debug_continue() {
    let services = app_services();
    if let Some(sid) = state().with(|s| s.debug_session_id.clone()) {
        if let Err(err) = services.dap.continue_execution(&sid) {
            state().update(|s| s.debug_console_logs.push(format!("[dap] {err}").into()));
        } else {
            poll_runtime_streams();
        }
    }
}

pub fn debug_pause() {
    let services = app_services();
    if let Some(sid) = state().with(|s| s.debug_session_id.clone()) {
        if let Err(err) = services.dap.pause_execution(&sid) {
            state().update(|s| s.debug_console_logs.push(format!("[dap] {err}").into()));
        } else {
            poll_runtime_streams();
        }
    }
}

pub fn debug_step_over() {
    let services = app_services();
    if let Some(sid) = state().with(|s| s.debug_session_id.clone()) {
        if let Err(err) = services.dap.step_over(&sid) {
            state().update(|s| s.debug_console_logs.push(format!("[dap] {err}").into()));
        } else {
            poll_runtime_streams();
        }
    }
}

pub fn debug_step_into() {
    let services = app_services();
    if let Some(sid) = state().with(|s| s.debug_session_id.clone()) {
        if let Err(err) = services.dap.step_into(&sid) {
            state().update(|s| s.debug_console_logs.push(format!("[dap] {err}").into()));
        } else {
            poll_runtime_streams();
        }
    }
}

pub fn debug_step_out() {
    let services = app_services();
    if let Some(sid) = state().with(|s| s.debug_session_id.clone()) {
        if let Err(err) = services.dap.step_out(&sid) {
            state().update(|s| s.debug_console_logs.push(format!("[dap] {err}").into()));
        } else {
            poll_runtime_streams();
        }
    }
}

pub fn debug_stop() {
    let services = app_services();
    if let Some(sid) = state().with(|s| s.debug_session_id.clone()) {
        let _ = services.dap.stop_session(&DebugSessionHandle { session_id: sid });
    }
    state().update(|s| {
        s.debug_session_id = None;
        s.debug_snapshot = None;
        s.last_paused_location = None;
        s.status_message = StatusText::Key("status.debug_stopped");
        s.debug_console_logs
            .push("[dap] Debug session stopped".into());
    });
}

pub fn debug_select_frame(frame_id: i64, file: Option<PathBuf>, line: u32, column: u32) {
    let services = app_services();
    if let Some(sid) = state().with(|s| s.debug_session_id.clone()) {
        let _ = services.dap.select_frame(&sid, frame_id);
        if let Some(snap) = services.dap.snapshot(&sid) {
            state().update(|s| s.debug_snapshot = Some(snap));
        }
    }
    if let Some(path) = file {
        open_diagnostic_location(path, line.max(1), column.max(1));
    }
}

pub fn debug_evaluate_expr() {
    let services = app_services();
    let (sid, expr, frame_id) = state().with(|s| {
        (
            s.debug_session_id.clone(),
            s.debug_eval_input.trim().to_owned(),
            s.debug_snapshot
                .as_ref()
                .and_then(|snap| snap.selected_frame_id),
        )
    });
    if expr.is_empty() {
        return;
    }
    let Some(sid) = sid else {
        state().update(|s| {
            s.debug_eval_result = Some(nsh_core::t!("panels.debug_no_session").into());
        });
        return;
    };
    match services.dap.evaluate(&sid, frame_id, &expr) {
        Ok(res) => {
            state().update(|s| {
                s.debug_eval_result = Some(res.clone().into());
                s.debug_console_logs
                    .push(format!("> {expr} => {res}").into());
            });
        }
        Err(err) => {
            state().update(|s| {
                s.debug_eval_result = Some(format!("{err}").into());
                s.debug_console_logs
                    .push(format!("> {expr} [err] {err}").into());
            });
        }
    }
}

pub fn trigger_lint() {
    let services = app_services();
    state().update(|s| {
        s.show_bottom_panel = true;
        s.active_bottom_tab = BottomTab::Problems;
        let Some(idx) = s.active_file_index else {
            return;
        };
        let Some(file) = s.files.get(idx).cloned() else {
            return;
        };
        let content = file.content.as_deref().unwrap_or("");
        match services.lsp.lint_document(&file.full_path, content) {
            Ok(diags) => {
                s.status_message = StatusText::Custom(
                    format!(
                        "{}: {} ({})",
                        nsh_core::t!("status.lint_done"),
                        file.display_name,
                        diags.len()
                    )
                    .into(),
                );
                push_log(
                    s,
                    format!("[lsp] Linted {} -> {} diagnostic(s)", file.path, diags.len()),
                );
                s.diagnostics = diags;
            }
            Err(err) => {
                s.status_message = StatusText::Custom(
                    format!("{}: {}", nsh_core::t!("status.lint_prefix"), format_err_detail(&err))
                        .into(),
                );
                push_log(s, format!("[lsp] Lint error: {err}"));
            }
        }
    });
}

pub fn trigger_preview() {
    let services = app_services();
    state().update(|s| {
        s.show_right_panel = true;
        s.active_right_tab = RightPanelTab::Previewer;
        let path = s
            .active_file_index
            .and_then(|idx| s.files.get(idx))
            .map(|f| f.full_path.clone())
            .unwrap_or_else(|| s.project.root.join("entry/src/main/ets/pages/Index.ets"));
        match services.preview.start_preview(&path) {
            Ok(()) => {
                s.status_message = StatusText::Key("status.preview_running");
                push_log(s, "[preview] Previewer started");
            }
            Err(err) => {
                s.status_message = StatusText::Custom(
                    format!("{}: {}", nsh_core::t!("status.preview_prefix"), format_err_detail(&err))
                        .into(),
                );
                push_log(s, format!("[preview] Placeholder: {err}"));
            }
        }
    });
}

pub fn trigger_profiler() {
    let services = app_services();
    state().update(|s| {
        s.show_right_panel = true;
        s.active_right_tab = RightPanelTab::Profiler;
        match services
            .profiler
            .start_capture(s.device_summary.as_str(), ProfileSampleKind::Cpu)
        {
            Ok(()) => {
                s.status_message = StatusText::Key("status.profiler_capturing");
                push_log(s, "[profiler] CPU capture started");
            }
            Err(err) => {
                s.status_message = StatusText::Custom(
                    format!("{}: {}", nsh_core::t!("status.profiler_prefix"), format_err_detail(&err))
                        .into(),
                );
                push_log(s, format!("[profiler] Placeholder: {err}"));
            }
        }
    });
}

fn push_log(s: &mut IdeState, line: impl Into<SharedString>) {
    s.output_logs.push(line.into());
    if s.output_logs.len() > 200 {
        let overflow = s.output_logs.len() - 200;
        s.output_logs.drain(0..overflow);
    }
}

pub fn cycle_selected_module() {
    state().update(|s| {
        if s.project.modules.is_empty() {
            s.selected_module = "entry | default".into();
            return;
        }
        let mut choices = Vec::new();
        for m in &s.project.modules {
            if m.targets.is_empty() {
                choices.push(format!("{} | default", m.name));
            } else {
                for t in &m.targets {
                    choices.push(format!("{} | {t}", m.name));
                }
            }
        }
        if choices.is_empty() {
            return;
        }
        let next_idx = choices
            .iter()
            .position(|c| c.as_str() == s.selected_module.as_str())
            .map(|i| (i + 1) % choices.len())
            .unwrap_or(0);
        s.selected_module = choices[next_idx].clone().into();
        s.status_message = StatusText::Custom(
            format!("{}{}", nsh_core::t!("status.module_switched"), s.selected_module).into(),
        );
    });
}

pub fn project_modules_summary() -> SharedString {
    state().with(|s| {
        if s.project.modules.is_empty() {
            return nsh_core::t!("status.no_modules_detected").into();
        }
        let sdk = s
            .project
            .modules
            .first()
            .and_then(|m| m.compile_sdk_version.as_deref())
            .unwrap_or("API ?");
        let names: Vec<String> = s
            .project
            .modules
            .iter()
            .map(|m| format!("{}({:?})", m.name, m.kind))
            .collect();
        format!("{} · SDK {}", names.join(", "), sdk).into()
    })
}

pub fn indexed_resources() -> Vec<ResourceEntry> {
    state().with(|s| s.resources.clone())
}

pub fn outline_symbols() -> Vec<OutlineSymbol> {
    state().with(|s| s.outline.clone())
}

pub fn open_resource_entry(entry: ResourceEntry) {
    let services = app_services();
    state().update(|s| {
        if let Some(idx) = s.files.iter().position(|f| f.full_path == entry.file_path) {
            if let Some(file) = s.files.get_mut(idx) {
                if file.content.is_none() {
                    if let Ok(text) = services.project.read_project_file(&file.full_path) {
                        file.content = Some(text.into());
                    }
                }
            }
            if !s.open_tabs.contains(&idx) {
                s.open_tabs.push(idx);
            }
            s.active_file_index = Some(idx);
            s.status_message = StatusText::Custom(
                format!("{} ({}:{})", entry.resource_expr, entry.qualifier, entry.line).into(),
            );
        } else {
            s.status_message = StatusText::Custom(
                format!("{} -> {}", entry.resource_expr, entry.value).into(),
            );
        }
    });
}

pub fn poll_workspace_fs_changes() {
    let services = app_services();
    if !services.project.take_workspace_changed() {
        return;
    }
    refresh_workspace_tree_inner("[watch] Refreshed workspace tree after disk change");
}

pub fn refresh_workspace_tree() {
    refresh_workspace_tree_inner("[project] Workspace tree refreshed");
}

fn refresh_workspace_tree_inner(log_msg: &str) {
    let services = app_services();
    let log_owned = log_msg.to_owned();
    let root = state().with(|s| s.project.root.clone());
    let Ok(items) = services.project.list_project_files(&root) else {
        return;
    };
    let resources = services.project.index_resources(&root).unwrap_or_default();
    let (tree_nodes, mut new_files, _) = build_tree_and_files(&root, items);

    state().update(|s| {
        // 保留已打开文件的脏缓冲、固定状态与标签顺序
        let old_by_path: Vec<FileEntry> = s.files.clone();
        let old_tabs: Vec<PathBuf> = s
            .open_tabs
            .iter()
            .filter_map(|&i| old_by_path.get(i).map(|f| f.full_path.clone()))
            .collect();
        let old_active = s
            .active_file_index
            .and_then(|i| old_by_path.get(i).map(|f| f.full_path.clone()));
        let old_split = s
            .split_file_index
            .and_then(|i| old_by_path.get(i).map(|f| f.full_path.clone()));

        for nf in &mut new_files {
            if let Some(prev) = old_by_path.iter().find(|o| o.full_path == nf.full_path) {
                nf.content = prev.content.clone();
                nf.dirty = prev.dirty;
                nf.pinned = prev.pinned;
            }
        }

        let mut next_tabs = Vec::new();
        for p in old_tabs {
            if let Some(pos) = new_files.iter().position(|f| f.full_path == p) {
                next_tabs.push(pos);
            }
        }
        let next_active =
            old_active.and_then(|p| new_files.iter().position(|f| f.full_path == p));
        let next_split = old_split.and_then(|p| new_files.iter().position(|f| f.full_path == p));

        s.tree_nodes = tree_nodes;
        s.files = new_files;
        s.open_tabs = next_tabs;
        s.active_file_index = next_active;
        s.split_file_index = next_split;
        if s.split_file_index.is_none() {
            s.split_mode = None;
        }
        s.resources = resources;
        push_log(s, log_owned);
    });
}

pub fn begin_new_entry(parent_rel: String, is_dir: bool) {
    state().update(|s| {
        s.show_new_entry_modal = true;
        s.new_entry_parent_dir = parent_rel;
        s.new_entry_is_dir = is_dir;
        s.new_entry_draft.clear();
        s.new_entry_error = None;
    });
}

pub fn show_new_entry_modal() -> bool {
    state().with(|s| s.show_new_entry_modal)
}

pub fn new_entry_is_dir() -> bool {
    state().with(|s| s.new_entry_is_dir)
}

pub fn new_entry_parent_dir() -> SharedString {
    state().with(|s| {
        if s.new_entry_parent_dir.is_empty() {
            nsh_core::t!("status.root_dir_label").into()
        } else {
            s.new_entry_parent_dir.clone().into()
        }
    })
}

pub fn new_entry_draft() -> String {
    state().with(|s| s.new_entry_draft.clone())
}

pub fn new_entry_error() -> Option<SharedString> {
    state().with(|s| s.new_entry_error.clone())
}

pub fn set_new_entry_draft(next: String) {
    state().update(|s| {
        s.new_entry_draft = next;
        s.new_entry_error = None;
    });
}

pub fn cancel_new_entry() {
    state().update(|s| {
        s.show_new_entry_modal = false;
        s.new_entry_draft.clear();
        s.new_entry_error = None;
    });
}

pub fn commit_new_entry() {
    let services = app_services();
    let (root, parent, name, is_dir) = state().with(|s| {
        (
            s.project.root.clone(),
            s.new_entry_parent_dir.clone(),
            s.new_entry_draft.trim().to_owned(),
            s.new_entry_is_dir,
        )
    });
    if name.is_empty() || name == "." || name == ".." {
        state().update(|s| {
            s.new_entry_error = Some(nsh_core::t!("status.err_empty_name").into());
        });
        return;
    }
    let rel_str = if parent.is_empty() {
        name
    } else {
        format!("{parent}/{name}")
    };
    let rel_path = PathBuf::from(&rel_str);
    if let Err(err) = services.project.create_project_entry(&root, &rel_path, is_dir) {
        state().update(|s| {
            s.new_entry_error =
                Some(format!("{}: {err}", nsh_core::t!("status.err_create_failed")).into());
        });
        return;
    }
    state().update(|s| {
        s.show_new_entry_modal = false;
        s.new_entry_draft.clear();
        s.new_entry_error = None;
        if !parent.is_empty() {
            let p_id: SharedString = parent.into();
            s.collapsed_dirs.retain(|d| d != &p_id);
        }
    });
    refresh_workspace_tree_inner("[fs] Created entry");
    if !is_dir {
        let idx = state().with(|s| s.files.iter().position(|f| f.path.as_str() == rel_str));
        if let Some(i) = idx {
            select_file(i);
        }
    }
}

pub fn begin_delete_entry(rel_path: String) {
    state().update(|s| {
        s.delete_target_rel = Some(rel_path);
    });
}

pub fn delete_target_rel() -> Option<SharedString> {
    state().with(|s| s.delete_target_rel.clone().map(Into::into))
}

pub fn cancel_delete_entry() {
    state().update(|s| s.delete_target_rel = None);
}

pub fn commit_delete_entry() {
    let services = app_services();
    let (root, target) = state().with(|s| (s.project.root.clone(), s.delete_target_rel.clone()));
    let Some(rel) = target else {
        return;
    };
    match services.project.delete_project_entry(&root, Path::new(&rel)) {
        Ok(()) => {
            state().update(|s| {
                s.delete_target_rel = None;
                s.status_message = StatusText::Custom(
                    format!("{}{rel}", nsh_core::t!("status.deleted_entry")).into(),
                );
            });
            refresh_workspace_tree_inner(&format!("[fs] Deleted {rel}"));
        }
        Err(err) => {
            state().update(|s| {
                s.delete_target_rel = None;
                s.status_message = StatusText::Custom(
                    format!("{}: {err}", nsh_core::t!("status.delete_failed")).into(),
                );
                push_log(s, format!("[fs] Delete failed {rel}: {err}"));
            });
        }
    }
}

pub fn open_settings_modal() {
    state().update(|s| {
        s.toolchain_draft = s.toolchain.clone();
        s.show_settings_modal = true;
    });
}

pub fn close_settings_modal() {
    state().update(|s| {
        s.show_settings_modal = false;
    });
}

pub fn show_settings_modal() -> bool {
    state().with(|s| s.show_settings_modal)
}

pub fn toolchain_summary() -> SharedString {
    state().with(|s| {
        let not_configured = nsh_core::t!("settings.not_configured");
        let not_detected = nsh_core::t!("settings.not_detected");
        let sdk = s.toolchain.sdk_path.as_deref().unwrap_or(&not_configured);
        let ohpm = s.toolchain.ohpm_path.as_deref().unwrap_or(&not_detected);
        let hdc = s.toolchain.hdc_path.as_deref().unwrap_or(&not_detected);
        format!("SDK: {sdk} · ohpm: {ohpm} · hdc: {hdc}").into()
    })
}

pub fn draft_sdk_path() -> String {
    state().with(|s| s.toolchain_draft.sdk_path.clone().unwrap_or_default())
}
pub fn set_draft_sdk_path(v: String) {
    state().update(|s| s.toolchain_draft.sdk_path = (!v.trim().is_empty()).then_some(v));
}

pub fn draft_ohpm_path() -> String {
    state().with(|s| s.toolchain_draft.ohpm_path.clone().unwrap_or_default())
}
pub fn set_draft_ohpm_path(v: String) {
    state().update(|s| s.toolchain_draft.ohpm_path = (!v.trim().is_empty()).then_some(v));
}

pub fn draft_hvigorw_path() -> String {
    state().with(|s| s.toolchain_draft.hvigorw_path.clone().unwrap_or_default())
}
pub fn set_draft_hvigorw_path(v: String) {
    state().update(|s| s.toolchain_draft.hvigorw_path = (!v.trim().is_empty()).then_some(v));
}

pub fn draft_hdc_path() -> String {
    state().with(|s| s.toolchain_draft.hdc_path.clone().unwrap_or_default())
}
pub fn set_draft_hdc_path(v: String) {
    state().update(|s| s.toolchain_draft.hdc_path = (!v.trim().is_empty()).then_some(v));
}

pub fn draft_node_path() -> String {
    state().with(|s| s.toolchain_draft.node_path.clone().unwrap_or_default())
}
pub fn set_draft_node_path(v: String) {
    state().update(|s| s.toolchain_draft.node_path = (!v.trim().is_empty()).then_some(v));
}

pub fn draft_java_home() -> String {
    state().with(|s| s.toolchain_draft.java_home.clone().unwrap_or_default())
}
pub fn set_draft_java_home(v: String) {
    state().update(|s| s.toolchain_draft.java_home = (!v.trim().is_empty()).then_some(v));
}

pub fn detect_toolchain_draft() {
    let services = app_services();
    if let Ok(detected) = services.project.detect_toolchain_settings() {
        state().update(|s| {
            s.toolchain_draft = detected;
            s.status_message = StatusText::Key("status.detected_toolchain");
        });
    }
}

pub fn save_toolchain_modal() {
    let services = app_services();
    let draft = state().with(|s| s.toolchain_draft.clone());
    match services.project.save_toolchain_settings(&draft) {
        Ok(()) => {
            services.device.configure_toolchain(&draft);
            let root = state().with(|s| s.project.root.clone());
            let _ = services.lsp.configure_workspace(&root, &draft);
            state().update(|s| {
                s.toolchain = draft;
                s.show_settings_modal = false;
                s.status_message = StatusText::Key("status.saved_toolchain");
                push_log(s, "[settings] Saved toolchain settings to sqlite");
            });
            refresh_devices();
        }
        Err(err) => {
            log::error!("Failed to save toolchain settings modal: {err}");
            state().update(|s| {
                s.status_message = StatusText::Custom(
                    format!("{}: {err}", nsh_core::t!("status.save_failed")).into(),
                );
                push_log(s, format!("[settings] Save error: {err}"));
            });
        }
    }
}

pub fn ensure_terminal_session(cols: u16, rows: u16) -> Option<u64> {
    if let Some(existing) = state().with(|s| s.terminal_session_id) {
        return Some(existing);
    }
    let services = app_services();
    let (cwd, pending_cd) = state().with(|s| (s.project.root.clone(), s.pending_terminal_cd.clone()));
    match services.terminal.open_session(&cwd, cols, rows) {
        Ok(sid) => {
            if let Some(cmd) = pending_cd {
                let _ = services.terminal.write_input(sid, cmd.as_bytes());
            }
            state().update(|s| {
                s.terminal_session_id = Some(sid);
                s.pending_terminal_cd = None;
                s.terminal_status =
                    StatusText::Custom(format!("PTY #{sid} ({})", cwd.display()).into());
            });
            Some(sid)
        }
        Err(err) => {
            log::error!("Failed to initialize embedded PTY terminal: {err}");
            state().update(|s| {
                s.terminal_status = StatusText::Custom(
                    format!("{}: {err}", nsh_core::t!("status.pty_unavailable")).into(),
                );
            });
            None
        }
    }
}

pub fn write_terminal_input(data: &[u8]) {
    let Some(sid) = ensure_terminal_session(80, 24) else {
        return;
    };
    let _ = app_services().terminal.write_input(sid, data);
}

pub fn resize_terminal(cols: u16, rows: u16) {
    if let Some(sid) = state().with(|s| s.terminal_session_id) {
        let _ = app_services().terminal.resize_session(sid, cols, rows);
    }
}

pub fn drain_terminal_output() -> Vec<u8> {
    let Some(sid) = state().with(|s| s.terminal_session_id) else {
        return Vec::new();
    };
    app_services()
        .terminal
        .drain_output(sid)
        .unwrap_or_default()
}

pub fn restart_terminal_session() {
    let services = app_services();
    let old = state().with(|s| s.terminal_session_id);
    if let Some(sid) = old {
        let _ = services.terminal.close_session(sid);
    }
    state().update(|s| {
        s.terminal_session_id = None;
        s.terminal_status = StatusText::Key("status.terminal_restarting");
    });
    let _ = ensure_terminal_session(80, 24);
}

pub fn terminal_status() -> SharedString {
    state().with(|s| s.terminal_status.resolve())
}

/// 返回当前激活文件对应的诊断信息（供编辑器内联波浪线高亮）。
pub fn active_file_diagnostics() -> Vec<Diagnostic> {
    state().with(|s| {
        let Some(idx) = s.active_file_index else {
            return Vec::new();
        };
        let Some(file) = s.files.get(idx) else {
            return Vec::new();
        };
        s.diagnostics
            .iter()
            .filter(|d| d.file == file.full_path || d.file.ends_with(file.path.as_str()))
            .cloned()
            .collect()
    })
}

/// 读取并消费待跳转的光标行列位置（0-based）。
pub fn take_pending_jump() -> Option<(u32, u32)> {
    state().with(|s| s.pending_jump).and_then(|pos| {
        state().update(|s| s.pending_jump = None);
        Some(pos)
    })
}

/// 使用 LSP / oxc_codegen 格式化当前打开的源码文件。
pub fn format_active_file() {
    let services = app_services();
    state().update(|s| {
        let Some(idx) = s.active_file_index else {
            return;
        };
        let (full_path, rel_path, display_name, language, content) = {
            let Some(file) = s.files.get(idx) else {
                return;
            };
            (
                file.full_path.clone(),
                file.path.clone(),
                file.display_name.clone(),
                file.language,
                file.content.clone().unwrap_or_default(),
            )
        };
        match services.lsp.format_document(&full_path, content.as_str()) {
            Ok(formatted) => {
                if formatted != content.as_str() {
                    if let Some(file) = s.files.get_mut(idx) {
                        file.content = Some(formatted.clone().into());
                        file.dirty = true;
                    }
                    let _ = services
                        .lsp
                        .change_document(&full_path, language, &formatted);
                    s.outline = services
                        .project
                        .extract_outline(&full_path, &formatted)
                        .unwrap_or_default();
                    if let Ok(diags) = services.lsp.lint_document(&full_path, &formatted) {
                        s.diagnostics = diags;
                    }
                }
                s.status_message = StatusText::Custom(
                    format!("{}{}", nsh_core::t!("status.formatted_file"), display_name).into(),
                );
                push_log(s, format!("[lsp] Formatted {rel_path}"));
            }
            Err(err) => {
                s.status_message = StatusText::Custom(
                    format!("{}: {}", nsh_core::t!("status.format_failed"), format_err_detail(&err))
                        .into(),
                );
                push_log(s, format!("[lsp] Format error ({rel_path}): {err}"));
            }
        }
    });
}

/// 在当前激活文件中查询代码补全候选项（0-based 行列）。
pub fn request_completions(line: u32, column: u32) -> Vec<CompletionItem> {
    let services = app_services();
    let Some((full_path, content)) = state().with(|s| {
        s.active_file_index
            .and_then(|idx| s.files.get(idx))
            .map(|f| (f.full_path.clone(), f.content.clone().unwrap_or_default()))
    }) else {
        return Vec::new();
    };
    services
        .lsp
        .complete(&full_path, content.as_str(), TextPosition { line, column })
        .unwrap_or_default()
}

/// 查询当前位置悬浮提示并更新状态栏摘要（0-based 行列）。
pub fn request_hover(line: u32, column: u32, inline_diag: Option<&str>) -> Option<HoverInfo> {
    let services = app_services();
    let (full_path, content) = state().with(|s| {
        s.active_file_index
            .and_then(|idx| s.files.get(idx))
            .map(|f| (f.full_path.clone(), f.content.clone().unwrap_or_default()))
    })?;
    let info = services
        .lsp
        .hover(&full_path, content.as_str(), TextPosition { line, column })
        .ok()
        .flatten();

    let summary = inline_diag
        .map(str::to_owned)
        .or_else(|| {
            info.as_ref().map(|h| {
                h.contents
                    .lines()
                    .find(|l| !l.trim().is_empty() && !l.starts_with("```"))
                    .unwrap_or(h.contents.as_str())
                    .trim()
                    .to_owned()
            })
        });
    if let Some(text) = summary {
        state().update(|s| {
            s.status_message = StatusText::Custom(
                format!("{}{text}", nsh_core::t!("status.hover_prefix")).into(),
            );
        });
    }
    info
}

/// 查询符号定义位置（0-based 行列），并按需触发文件/光标跳转。
pub fn lookup_definition(line: u32, column: u32, jump: bool) -> Option<LocationLink> {
    let services = app_services();
    let (full_path, content) = state().with(|s| {
        s.active_file_index
            .and_then(|idx| s.files.get(idx))
            .map(|f| (f.full_path.clone(), f.content.clone().unwrap_or_default()))
    })?;
    let found = services
        .lsp
        .goto_definition(&full_path, content.as_str(), TextPosition { line, column })
        .ok()
        .flatten();
    if jump {
        if let Some(ref loc) = found {
            open_diagnostic_location(
                loc.file.clone(),
                loc.range.start.line + 1,
                loc.range.start.column + 1,
            );
        } else {
            state().update(|s| {
                s.status_message = StatusText::Key("status.goto_def_not_found");
            });
        }
    }
    found
}

pub fn ohpm_tab() -> OhpmTab {
    state().with(|s| s.ohpm_tab)
}

pub fn set_ohpm_tab(tab: OhpmTab) {
    state().update(|s| s.ohpm_tab = tab);
    if tab == OhpmTab::Installed {
        refresh_ohpm_modules();
    }
}

pub fn ohpm_modules() -> Vec<OhpmModuleDeps> {
    state().with(|s| s.ohpm_modules.clone())
}

pub fn ohpm_active_module() -> Option<OhpmModuleDeps> {
    state().with(|s| {
        s.ohpm_modules
            .get(s.ohpm_selected_module)
            .or_else(|| s.ohpm_modules.first())
            .cloned()
    })
}

pub fn cycle_ohpm_module() {
    state().update(|s| {
        if !s.ohpm_modules.is_empty() {
            s.ohpm_selected_module = (s.ohpm_selected_module + 1) % s.ohpm_modules.len();
        }
    });
}

pub fn refresh_ohpm_modules() {
    let services = app_services();
    let root = state().with(|s| s.project.root.clone());
    if let Ok(mods) = services.project.list_ohpm_modules(&root) {
        state().update(|s| {
            s.ohpm_modules = mods;
            if s.ohpm_selected_module >= s.ohpm_modules.len() {
                s.ohpm_selected_module = 0;
            }
        });
    }
}

pub fn ohpm_search_query() -> String {
    state().with(|s| s.ohpm_search_query.clone())
}

pub fn set_ohpm_search_query(query: String) {
    state().update(|s| s.ohpm_search_query = query);
}

pub fn ohpm_use_custom_host() -> bool {
    state().with(|s| s.ohpm_use_custom_host)
}

pub fn toggle_ohpm_custom_host() {
    state().update(|s| s.ohpm_use_custom_host = !s.ohpm_use_custom_host);
}

pub fn ohpm_custom_host() -> String {
    state().with(|s| s.ohpm_custom_host.clone())
}

pub fn set_ohpm_custom_host(host: String) {
    state().update(|s| s.ohpm_custom_host = host);
}

pub fn ohpm_results() -> Vec<OhpmRegistryPackage> {
    state().with(|s| s.ohpm_results.clone())
}

pub fn ohpm_page_summary() -> SharedString {
    state().with(|s| {
        if s.ohpm_results.is_empty() {
            SharedString::default()
        } else {
            format!("{} · {}/{}", s.ohpm_total, s.ohpm_page, s.ohpm_pages).into()
        }
    })
}

pub fn ohpm_can_next_page() -> bool {
    state().with(|s| !s.ohpm_busy && (s.ohpm_page as usize) < s.ohpm_pages)
}

pub fn ohpm_busy() -> bool {
    state().with(|s| s.ohpm_busy)
}

pub fn ohpm_notice() -> Option<SharedString> {
    state().with(|s| s.ohpm_notice.clone())
}

pub fn ohpm_installed_version_for(pkg_name: &str) -> Option<String> {
    state().with(|s| {
        let active = s
            .ohpm_modules
            .get(s.ohpm_selected_module)
            .or_else(|| s.ohpm_modules.first())?;
        active
            .dependencies
            .iter()
            .find(|(name, _)| name == pkg_name)
            .map(|(_, ver)| ver.clone())
    })
}

pub fn ohpm_search(next_page: bool) {
    let services = app_services();
    let (busy, query, use_custom, custom_host, current_page) = state().with(|s| {
        (
            s.ohpm_busy,
            s.ohpm_search_query.clone(),
            s.ohpm_use_custom_host,
            s.ohpm_custom_host.clone(),
            s.ohpm_page,
        )
    });
    if busy {
        return;
    }
    let page = if next_page { current_page.saturating_add(1) } else { 1 };
    let host = if use_custom && !custom_host.trim().is_empty() {
        Some(custom_host)
    } else {
        None
    };

    state().update(|s| {
        s.ohpm_busy = true;
        s.ohpm_notice = Some(nsh_core::t!("status.ohpm_searching").into());
        s.status_message = StatusText::Key("status.ohpm_searching");
    });

    let (tx, rx) = mpsc::channel();
    *ohpm_search_rx_slot().lock().unwrap_or_else(|e| e.into_inner()) = Some(rx);
    std::thread::spawn(move || {
        let result = services
            .project
            .search_ohpm_registry(host.as_deref(), &query, page)
            .map_err(|e| e.to_string());
        let _ = tx.send(OhpmSearchOutcome {
            append: next_page,
            result,
        });
    });
}

fn spawn_ohpm_install_job(pkg_name: String, package_dir: PathBuf, toolchain: ToolchainSettings) {
    let services = app_services();
    let (tx, rx) = mpsc::channel();
    *ohpm_op_rx_slot().lock().unwrap_or_else(|e| e.into_inner()) = Some(rx);
    std::thread::spawn(move || {
        let report = services
            .build
            .run_ohpm_install(&package_dir, &toolchain)
            .map_err(|e| e.to_string());
        let _ = tx.send(OhpmOpOutcome { pkg_name, report });
    });
}

pub fn ohpm_install_or_update(pkg_name: String, latest_version: String) {
    let services = app_services();
    let (busy, module_opt, toolchain) = state().with(|s| {
        let mod_opt = s
            .ohpm_modules
            .get(s.ohpm_selected_module)
            .or_else(|| s.ohpm_modules.first())
            .cloned();
        (s.ohpm_busy, mod_opt, s.toolchain.clone())
    });
    if busy {
        return;
    }
    let Some(module) = module_opt else {
        state().update(|s| {
            s.ohpm_notice = Some(nsh_core::t!("panels.ohpm_no_modules").into());
        });
        return;
    };
    let ver_spec = format!("^{}", latest_version.trim_start_matches('^'));
    match services
        .project
        .update_ohpm_dependency(&module.oh_package_path, &pkg_name, Some(&ver_spec))
    {
        Ok(pkg_dir) => {
            refresh_ohpm_modules();
            state().update(|s| {
                s.ohpm_busy = true;
                s.ohpm_notice = Some(
                    format!("{}{pkg_name}@{ver_spec}", nsh_core::t!("status.ohpm_installing"))
                        .into(),
                );
                s.status_message = StatusText::Custom(
                    format!("{}{pkg_name}", nsh_core::t!("status.ohpm_installing")).into(),
                );
            });
            spawn_ohpm_install_job(pkg_name, pkg_dir, toolchain);
        }
        Err(err) => {
            state().update(|s| s.ohpm_notice = Some(format!("{err}").into()));
        }
    }
}

pub fn ohpm_remove_dependency(pkg_name: String) {
    let services = app_services();
    let (busy, module_opt, toolchain) = state().with(|s| {
        let mod_opt = s
            .ohpm_modules
            .get(s.ohpm_selected_module)
            .or_else(|| s.ohpm_modules.first())
            .cloned();
        (s.ohpm_busy, mod_opt, s.toolchain.clone())
    });
    if busy {
        return;
    }
    let Some(module) = module_opt else {
        return;
    };
    match services
        .project
        .update_ohpm_dependency(&module.oh_package_path, &pkg_name, None)
    {
        Ok(pkg_dir) => {
            refresh_ohpm_modules();
            state().update(|s| {
                s.ohpm_busy = true;
                s.ohpm_notice = Some(
                    format!("{}{pkg_name}", nsh_core::t!("status.ohpm_installing")).into(),
                );
            });
            spawn_ohpm_install_job(pkg_name, pkg_dir, toolchain);
        }
        Err(err) => {
            state().update(|s| s.ohpm_notice = Some(format!("{err}").into()));
        }
    }
}

pub fn ohpm_run_install_active() {
    let (busy, module_opt, toolchain) = state().with(|s| {
        let mod_opt = s
            .ohpm_modules
            .get(s.ohpm_selected_module)
            .or_else(|| s.ohpm_modules.first())
            .cloned();
        (s.ohpm_busy, mod_opt, s.toolchain.clone())
    });
    if busy {
        return;
    }
    let Some(module) = module_opt else {
        state().update(|s| {
            s.ohpm_notice = Some(nsh_core::t!("panels.ohpm_no_modules").into());
        });
        return;
    };
    state().update(|s| {
        s.ohpm_busy = true;
        s.ohpm_notice = Some(
            format!("{}{}", nsh_core::t!("status.ohpm_installing"), module.module_name).into(),
        );
    });
    spawn_ohpm_install_job(module.module_name, module.package_dir, toolchain);
}

pub fn ohpm_open_detail_url(pkg_name: String, pkg_id: Option<String>) {
    let (use_custom, custom_host) =
        state().with(|s| (s.ohpm_use_custom_host, s.ohpm_custom_host.clone()));
    let encoded: String = pkg_name
        .as_bytes()
        .iter()
        .map(|b| {
            let ch = *b as char;
            if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.' | '~') {
                ch.to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect();
    let url = if use_custom && !custom_host.trim().is_empty() {
        let base = custom_host.trim().trim_end_matches('/');
        match pkg_id {
            Some(id) => format!("{base}/#/cn/detail/{encoded}?id={id}"),
            None => format!("{base}/#/cn/detail/{encoded}"),
        }
    } else {
        format!("https://ohpm.openharmony.cn/#/cn/detail/{encoded}")
    };
    let _ = nsh_core::element::open_url(url);
}
