//! NSH 响应式应用状态仓库（包含启动欢迎页与 IDE 工作区状态）。

use std::path::PathBuf;

use nsh_core::file_dialog::OpenDialog;
use nsh_core::prelude::*;
use open_deveco_core::{
    BuildTarget, DebugSessionConfig, Diagnostic, LanguageId, PreviewState, ProfileSampleKind,
    ProjectInfo,
};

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

    pub fn label(self) -> &'static str {
        match self {
            Self::Projects => "项目",
            Self::Customize => "自定义",
            Self::Diagnose => "诊断",
            Self::Learn => "学习",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecentProject {
    pub name: SharedString,
    pub path: SharedString,
    pub badge_letter: SharedString,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BottomTab {
    BuildOutput,
    Problems,
    HiLog,
    Terminal,
}

impl BottomTab {
    pub const ALL: [Self; 4] = [
        Self::BuildOutput,
        Self::Problems,
        Self::HiLog,
        Self::Terminal,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::BuildOutput => "Build Output",
            Self::Problems => "Problems",
            Self::HiLog => "HiLog",
            Self::Terminal => "Terminal",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RightPanelTab {
    Previewer,
    Inspector,
    Profiler,
}

impl RightPanelTab {
    pub const ALL: [Self; 3] = [Self::Previewer, Self::Inspector, Self::Profiler];

    pub fn label(self) -> &'static str {
        match self {
            Self::Previewer => "Previewer",
            Self::Inspector => "Inspector",
            Self::Profiler => "Profiler",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEntry {
    pub path: SharedString,
    pub display_name: SharedString,
    pub language: LanguageId,
    pub depth: usize,
    pub content: SharedString,
}

#[derive(Clone)]
struct IdeState {
    screen: AppScreen,
    welcome_tab: WelcomeTab,
    search_query: String,
    recent_projects: Vec<RecentProject>,
    welcome_notice: Option<SharedString>,
    project: ProjectInfo,
    files: Vec<FileEntry>,
    active_file_index: usize,
    active_bottom_tab: BottomTab,
    active_right_tab: RightPanelTab,
    show_left_sidebar: bool,
    show_right_panel: bool,
    show_bottom_panel: bool,
    selected_target: BuildTarget,
    device_summary: SharedString,
    status_message: SharedString,
    output_logs: Vec<SharedString>,
    diagnostics: Vec<Diagnostic>,
}

impl Default for IdeState {
    fn default() -> Self {
        let services = app_services();
        let workspace_root = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let project = ProjectInfo {
            name: "open-deveco".into(),
            root: workspace_root,
            bundle_name: Some("com.opendeveco.sample".into()),
            modules: Vec::new(),
        };

        let files = sample_workspace_files();
        let device_summary: SharedString = match services.device.list_devices() {
            Ok(devices) if !devices.is_empty() => format!("{} device(s)", devices.len()).into(),
            Ok(_) => "No Device (HDC)".into(),
            Err(err) => format!("Device Err: {err}").into(),
        };

        let output_logs: Vec<SharedString> = vec![
            format!("[lsp] Backend: {}", services.lsp.name()).into(),
            format!("[build] Backend: {}", services.build.name()).into(),
            format!("[device] Backend: {}", services.device.name()).into(),
            format!("[dap] Backend: {}", services.dap.name()).into(),
            format!("[preview] Backend: {}", services.preview.name()).into(),
            format!("[profiler] Backend: {}", services.profiler.name()).into(),
        ];

        Self {
            screen: AppScreen::Welcome,
            welcome_tab: WelcomeTab::Projects,
            search_query: String::new(),
            recent_projects: Vec::new(),
            welcome_notice: None,
            project,
            files,
            active_file_index: 0,
            active_bottom_tab: BottomTab::BuildOutput,
            active_right_tab: RightPanelTab::Previewer,
            show_left_sidebar: true,
            show_right_panel: true,
            show_bottom_panel: true,
            selected_target: BuildTarget::Hap,
            device_summary,
            status_message: "Ready".into(),
            output_logs,
            diagnostics: Vec::new(),
        }
    }
}

fn state() -> Signal<IdeState> {
    global::<IdeState>()
}

pub fn current_screen() -> AppScreen {
    state().with(|s| s.screen)
}

pub fn window_title() -> String {
    state().with(|s| match s.screen {
        AppScreen::Welcome => "欢迎访问 Open-DevEco".to_owned(),
        AppScreen::Workspace => format!("Open-DevEco — {}", s.project.name),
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

pub fn open_project_dialog() {
    spawn(async move {
        let picked = pick_paths(
            OpenDialog::folders()
                .title("打开鸿蒙项目")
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
                    s.welcome_notice = Some(format!("打开项目对话框不可用: {err}").into());
                });
            }
        }
    });
}

pub fn import_and_open_project(folder: PathBuf) {
    let services = app_services();
    let project = services
        .project
        .detect_project(&folder)
        .unwrap_or_else(|_| ProjectInfo {
            name: folder
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("unnamed")
                .to_owned(),
            root: folder.clone(),
            bundle_name: None,
            modules: Vec::new(),
        });

    let path_str: SharedString = folder.display().to_string().into();
    let name_str: SharedString = project.name.clone().into();
    let badge_letter: SharedString = project
        .name
        .chars()
        .next()
        .map(|c| c.to_ascii_uppercase().to_string())
        .unwrap_or_else(|| "P".to_owned())
        .into();

    state().update(|s| {
        s.recent_projects.retain(|item| item.path != path_str);
        s.recent_projects.insert(
            0,
            RecentProject {
                name: name_str,
                path: path_str.clone(),
                badge_letter,
            },
        );
        s.project = project;
        s.screen = AppScreen::Workspace;
        s.welcome_notice = None;
        s.status_message = format!("Opened {path_str}").into();
        push_log(s, format!("[project] Opened workspace: {path_str}"));
    });
}

pub fn open_recent_project(path: &str) {
    import_and_open_project(PathBuf::from(path));
}

pub fn create_project_stub() {
    state().update(|s| {
        s.welcome_notice = Some("「新建项目」向导待接入工程模板库（PLACEHOLDER-08）".into());
    });
}

pub fn clone_repo_stub() {
    state().update(|s| {
        s.welcome_notice = Some("「克隆仓库」待接入 Git 仓库拉取流程".into());
    });
}

pub fn back_to_welcome() {
    state().update(|s| {
        s.screen = AppScreen::Welcome;
    });
}

pub fn backend_diagnostics() -> Vec<(SharedString, SharedString)> {
    let services = app_services();
    vec![
        ("语言服务 (LSP)".into(), services.lsp.name().into()),
        ("工程解析 (Project)".into(), services.project.name().into()),
        ("构建流水线 (Build)".into(), services.build.name().into()),
        ("设备管理 (HDC)".into(), services.device.name().into()),
        ("调试器 (DAP)".into(), services.dap.name().into()),
        ("UI 预览 (Preview)".into(), services.preview.name().into()),
        ("性能分析 (Profiler)".into(), services.profiler.name().into()),
    ]
}

pub fn project_name() -> SharedString {
    state().with(|s| s.project.name.clone().into())
}

pub fn files() -> Vec<FileEntry> {
    state().with(|s| s.files.clone())
}

pub fn active_file_index() -> usize {
    state().with(|s| s.active_file_index)
}

pub fn active_file_path() -> SharedString {
    state().with(|s| {
        s.files
            .get(s.active_file_index)
            .map(|f| f.path.clone())
            .unwrap_or_default()
    })
}

pub fn active_content() -> SharedString {
    state().with(|s| {
        s.files
            .get(s.active_file_index)
            .map(|f| f.content.clone())
            .unwrap_or_default()
    })
}

pub fn active_editor_language() -> SharedString {
    state().with(|s| {
        let lang = s
            .files
            .get(s.active_file_index)
            .map(|f| f.language)
            .unwrap_or(LanguageId::ArkTs);
        match lang {
            LanguageId::ArkTs | LanguageId::TypeScript => "typescript",
            LanguageId::Json5 => "json",
            LanguageId::Cpp => "cpp",
            LanguageId::Cangjie => "rust",
        }
        .into()
    })
}

pub fn active_language_label() -> SharedString {
    state().with(|s| {
        s.files
            .get(s.active_file_index)
            .map(|f| match f.language {
                LanguageId::ArkTs => "ArkTS",
                LanguageId::TypeScript => "TypeScript",
                LanguageId::Json5 => "JSON5",
                LanguageId::Cpp => "C++",
                LanguageId::Cangjie => "Cangjie",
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

pub fn active_bottom_tab() -> BottomTab {
    state().with(|s| s.active_bottom_tab)
}

pub fn active_right_tab() -> RightPanelTab {
    state().with(|s| s.active_right_tab)
}

pub fn target_label() -> SharedString {
    state().with(|s| format!("Target: {:?}", s.selected_target).into())
}

pub fn device_summary() -> SharedString {
    state().with(|s| s.device_summary.clone())
}

pub fn status_message() -> SharedString {
    state().with(|s| s.status_message.clone())
}

pub fn output_logs() -> Vec<SharedString> {
    state().with(|s| s.output_logs.clone())
}

pub fn diagnostics() -> Vec<Diagnostic> {
    state().with(|s| s.diagnostics.clone())
}

pub fn preview_state_label() -> SharedString {
    let preview_state: PreviewState = app_services().preview.state();
    format!("State: {preview_state:?}").into()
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

pub fn set_bottom_tab(tab: BottomTab) {
    state().update(|s| s.active_bottom_tab = tab);
}

pub fn set_right_tab(tab: RightPanelTab) {
    state().update(|s| s.active_right_tab = tab);
}

pub fn select_file(index: usize) {
    let services = app_services();
    state().update(|s| {
        if let Some(file) = s.files.get(index) {
            s.active_file_index = index;
            let _ = services.lsp.open_document(
                PathBuf::from(file.path.as_str()).as_path(),
                file.language,
                file.content.as_str(),
            );
            s.status_message = format!("Opened {}", file.path).into();
        }
    });
}

pub fn update_active_content(next: SharedString) {
    state().update(|s| {
        if let Some(file) = s.files.get_mut(s.active_file_index) {
            if file.content != next {
                file.content = next;
            }
        }
    });
}

pub fn trigger_sync() {
    let services = app_services();
    state().update(|s| {
        s.active_bottom_tab = BottomTab::BuildOutput;
        match services.build.sync_project(&s.project.root) {
            Ok(()) => {
                s.status_message = "Project synced".into();
                push_log(s, "[build] Project sync completed.");
            }
            Err(err) => {
                s.status_message = format!("Sync: {err}").into();
                push_log(s, format!("[build] Sync pending: {err}"));
            }
        }
    });
}

pub fn trigger_build() {
    let services = app_services();
    state().update(|s| {
        s.active_bottom_tab = BottomTab::BuildOutput;
        match services
            .build
            .build(&s.project.root, s.selected_target, false)
        {
            Ok(artifact) => {
                s.status_message = format!("Built {}", artifact.output_path.display()).into();
                push_log(
                    s,
                    format!("[build] Artifact ready: {}", artifact.output_path.display()),
                );
            }
            Err(err) => {
                s.status_message = format!("Build: {err}").into();
                push_log(s, format!("[build] Build pending: {err}"));
            }
        }
    });
}

pub fn trigger_debug() {
    let services = app_services();
    state().update(|s| {
        s.active_bottom_tab = BottomTab::BuildOutput;
        let bundle_name = s
            .project
            .bundle_name
            .clone()
            .unwrap_or_else(|| "com.opendeveco.sample".into());
        let cfg = DebugSessionConfig {
            device_id: s.device_summary.to_string(),
            bundle_name,
            ability_name: Some("EntryAbility".into()),
            enable_native_lldb: false,
        };
        match services.dap.start_session(cfg) {
            Ok(handle) => {
                s.status_message = format!("Debugging ({})", handle.session_id).into();
                push_log(s, format!("[dap] Session started: {}", handle.session_id));
            }
            Err(err) => {
                s.status_message = format!("Debug: {err}").into();
                push_log(s, format!("[dap] Debug pending: {err}"));
            }
        }
    });
}

pub fn trigger_lint() {
    let services = app_services();
    state().update(|s| {
        s.active_bottom_tab = BottomTab::Problems;
        let Some(file) = s.files.get(s.active_file_index).cloned() else {
            return;
        };
        match services.lsp.lint_document(
            PathBuf::from(file.path.as_str()).as_path(),
            file.content.as_str(),
        ) {
            Ok(diags) => {
                s.status_message =
                    format!("Lint {}: {} issue(s)", file.display_name, diags.len()).into();
                push_log(
                    s,
                    format!("[lsp] Linted {} -> {} diagnostic(s)", file.path, diags.len()),
                );
                s.diagnostics = diags;
            }
            Err(err) => {
                s.status_message = format!("Lint: {err}").into();
                push_log(s, format!("[lsp] Lint error: {err}"));
            }
        }
    });
}

pub fn trigger_preview() {
    let services = app_services();
    state().update(|s| {
        s.active_right_tab = RightPanelTab::Previewer;
        let path = s
            .files
            .get(s.active_file_index)
            .map(|f| PathBuf::from(f.path.as_str()))
            .unwrap_or_else(|| PathBuf::from("entry/src/main/ets/pages/Index.ets"));
        match services.preview.start_preview(&path) {
            Ok(()) => {
                s.status_message = "Previewer running".into();
                push_log(s, "[preview] Previewer started");
            }
            Err(err) => {
                s.status_message = format!("Preview: {err}").into();
                push_log(s, format!("[preview] Placeholder: {err}"));
            }
        }
    });
}

pub fn trigger_profiler() {
    let services = app_services();
    state().update(|s| {
        s.active_right_tab = RightPanelTab::Profiler;
        match services
            .profiler
            .start_capture(s.device_summary.as_str(), ProfileSampleKind::Cpu)
        {
            Ok(()) => {
                s.status_message = "Profiler capturing CPU".into();
                push_log(s, "[profiler] CPU capture started");
            }
            Err(err) => {
                s.status_message = format!("Profiler: {err}").into();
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

fn sample_workspace_files() -> Vec<FileEntry> {
    vec![
        FileEntry {
            path: "entry/src/main/ets/pages/Index.ets".into(),
            display_name: "Index.ets".into(),
            language: LanguageId::ArkTs,
            depth: 2,
            content: [
                "@Entry",
                "@Component",
                "struct Index {",
                "  @State message: string = 'Hello Open-DevEco';",
                "",
                "  build() {",
                "    Column({ space: 12 }) {",
                "      Text(this.message)",
                "        .fontSize(24)",
                "        .fontWeight(FontWeight.Bold)",
                "      Button('Build & Run')",
                "        .onClick(() => {",
                "          this.message = 'Powered by Rust + NSH';",
                "        })",
                "    }",
                "    .width('100%')",
                "    .height('100%')",
                "    .justifyContent(FlexAlign.Center)",
                "  }",
                "}",
            ]
            .join("\n")
            .into(),
        },
        FileEntry {
            path: "entry/src/main/module.json5".into(),
            display_name: "module.json5".into(),
            language: LanguageId::Json5,
            depth: 2,
            content: [
                "{",
                "  \"module\": {",
                "    \"name\": \"entry\",",
                "    \"type\": \"entry\",",
                "    \"mainElement\": \"EntryAbility\",",
                "    \"deviceTypes\": [\"phone\", \"tablet\"]",
                "  }",
                "}",
            ]
            .join("\n")
            .into(),
        },
        FileEntry {
            path: "build-profile.json5".into(),
            display_name: "build-profile.json5".into(),
            language: LanguageId::Json5,
            depth: 0,
            content: [
                "{",
                "  \"app\": {",
                "    \"signingConfigs\": [],",
                "    \"products\": [{ \"name\": \"default\", \"compatibleSdkVersion\": \"5.0.0(12)\" }]",
                "  },",
                "  \"modules\": [{ \"name\": \"entry\", \"srcPath\": \"./entry\" }]",
                "}",
            ]
            .join("\n")
            .into(),
        },
        FileEntry {
            path: "oh-package.json5".into(),
            display_name: "oh-package.json5".into(),
            language: LanguageId::Json5,
            depth: 0,
            content: [
                "{",
                "  \"modelVersion\": \"5.0.0\",",
                "  \"name\": \"open-deveco-sample\",",
                "  \"version\": \"1.0.0\",",
                "  \"dependencies\": {}",
                "}",
            ]
            .join("\n")
            .into(),
        },
    ]
}
