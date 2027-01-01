//! 核心功能模态弹窗：新建项目、克隆 Git 仓库、本地历史记录对比恢复。

use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use nsh_base::{DiffLayout, diff_view, theme};
use nsh_core::LineHeight;
use nsh_core::file_dialog::OpenDialog;
use nsh_core::prelude::*;
use open_deveco_core::{NewProjectConfig, ProjectTemplateKind};

use crate::controls::{
    button, empty_state_card, icon_button, lucide_icon, modal_backdrop, modal_shell,
    primary_icon_button, scope_chip, secondary_button, secondary_icon_button, text_field,
};
use crate::i18n::{tr, tr_string};
use crate::icons::Lucide;
use crate::services::app_services;
use crate::store;

// ── 通用辅助函数 ─────────────────────────────────────────────────────────────

fn default_projects_dir() -> String {
    if let Some(dir) = app_services().project.project_directory() {
        return dir.display().to_string();
    }
    open_deveco_core::AppPaths::discover()
        .default_projects_dir
        .display()
        .to_string()
}

fn open_folder_picker(title_text: String, initial_value: String, on_picked: fn(String)) {
    if app_services().project.project_directory().is_some() {
        super::folders::choose(PathBuf::from(initial_value), Some(on_picked));
        return;
    }
    let confirm_label = nsh_core::t!("interaction.pick_confirm_label");
    spawn(async move {
        let mut dialog = OpenDialog::folders()
            .title(title_text)
            .button_label(confirm_label);
        if let Some(start_dir) = app_services().project.picker_directory(&initial_value) {
            dialog = dialog.directory(start_dir);
        }
        match pick_paths(dialog).await {
            Ok(Some(paths)) => {
                if let Some(path) = paths.into_iter().next() {
                    on_picked(path.display().to_string());
                }
            }
            Ok(None) => {}
            Err(err) => {
                store::notices::picker_error(&err);
                log::warn!("Folder picker dialog unavailable: {err}");
            }
        }
    });
}

fn format_timestamp_ms(ms: i64) -> String {
    if ms <= 0 {
        return "--".to_owned();
    }
    let secs = ms.div_euclid(1000);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let hour = rem / 3600;
    let min = (rem % 3600) / 60;
    let sec = rem % 60;

    // Howard Hinnant civil-from-days (days since 1970-01-01)
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02} {hour:02}:{min:02}:{sec:02} UTC")
}

fn format_byte_size(bytes: usize) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

fn styled_modal_input(
    value: impl Fn() -> String + 'static,
    on_change: impl Fn(&str) + 'static,
    on_submit: impl Fn(&str) + 'static,
    placeholder_key: &'static str,
) -> nsh_core::element::Input {
    text_field()
        .w_full()
        .value(value)
        .on_change(on_change)
        .on_submit(on_submit)
        .placeholder(tr_string(placeholder_key))
}

fn diff_layout_toggle_bar(
    summary: impl Fn() -> SharedString + 'static,
    current_layout: impl Fn() -> DiffLayout + Copy + 'static,
    on_select: impl Fn(DiffLayout) + Copy + 'static,
) -> impl IntoElement {
    view()
        .h(px(34.0))
        .w_full()
        .min_w(px(0.0))
        .px_3()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_2()
        .bg(move || theme().card)
        .border_b_1()
        .border_color(move || theme().border)
        .child(
            text(summary)
                .flex_1()
                .min_w(px(0.0))
                .truncate()
                .text_size(px(11.5))
                .line_height(LineHeight::Normal)
                .text_color(move || theme().muted_foreground),
        )
        .child(
            view()
                .flex_shrink_0()
                .flex_row()
                .items_center()
                .gap_1()
                .child(scope_chip(
                    tr("compare.split"),
                    move || current_layout() == DiffLayout::Split,
                    move || on_select(DiffLayout::Split),
                ))
                .child(scope_chip(
                    tr("compare.unified"),
                    move || current_layout() == DiffLayout::Unified,
                    move || on_select(DiffLayout::Unified),
                )),
        )
}

mod creation;
pub use creation::new_project_modal;

pub(crate) fn dialog_surface(icon: Lucide, key: &'static str) -> View {
    view()
        .w_full()
        .h_full()
        .flex_1()
        .flex_col()
        .min_h(px(0.))
        .min_w(px(0.))
        .overflow_hidden()
        .bg(|| theme().card)
        .text_color(|| theme().foreground)
        .child(crate::windows::window_title_bar(icon, tr(key), None))
}

pub(crate) fn dialog_footer() -> View {
    view()
        .w_full()
        .px_5()
        .py_3()
        .flex_row()
        .items_center()
        .justify_end()
        .gap_2()
        .flex_shrink_0()
        .border_t_1()
        .border_color(|| theme().border)
}

pub(crate) fn form_row(key: &'static str, input: impl IntoElement) -> View {
    form_row_with_id(key, key, input)
}

/// A shared settings form row with an explicit stable id for layout tests.
pub(crate) fn form_row_with_id(
    key: &'static str,
    id: &'static str,
    input: impl IntoElement,
) -> View {
    let narrow = signal(false);
    let test_id = format!("form-row:{id}");
    view()
        .test_id(&test_id)
        .on_layout(move |b: &Bounds<Points>| narrow.set(b.size.width.0 < 420.))
        .w_full()
        .min_w(px(0.))
        .flex_row()
        .items_center()
        .gap_3()
        .style_when(move || narrow.get(), |s| s.flex_col().items_start().gap_1())
        .child(
            text(tr(key))
                .w(px(146.))
                .style_when(move || narrow.get(), |s| s.w_full())
                .flex_shrink_0()
                .text_size(px(13.5))
                .text_color(|| theme().foreground),
        )
        .child(
            view()
                .flex_1()
                .min_w(px(0.))
                // `flex_1` leaves a zero flex basis, which is the container's
                // height in a column; restore the content height once stacked.
                .style_when(
                    move || narrow.get(),
                    |s| s.w_full().flex_none().basis(Length::Auto),
                )
                .child(input),
        )
}

// ── 2. 克隆 Git 仓库弹窗 ─────────────────────────────────────────────────────

#[derive(Clone)]
struct CloneRepoModalState {
    repo_url: String,
    parent_dir: String,
    dir_name: String,
    busy: bool,
    error: Option<SharedString>,
    job_id: u64,
    task: Option<open_deveco_core::TaskContext>,
}

impl Default for CloneRepoModalState {
    fn default() -> Self {
        Self {
            repo_url: String::new(),
            parent_dir: default_projects_dir(),
            dir_name: String::new(),
            busy: false,
            error: None,
            job_id: 0,
            task: None,
        }
    }
}

struct CloneOutcome {
    job_id: u64,
    target_dir: PathBuf,
    result: Result<(), String>,
}

type CloneInbox = std::rc::Rc<Mutex<Option<(u64, Receiver<CloneOutcome>)>>>;
fn clone_inbox() -> CloneInbox {
    crate::projects::local::<CloneInbox>().get_untracked()
}

fn clone_state() -> Signal<CloneRepoModalState> {
    crate::projects::local::<CloneRepoModalState>()
}

fn set_clone_parent_dir(dir: String) {
    clone_state().update(|s| {
        s.parent_dir = dir;
        s.error = None;
    });
}

fn derive_repo_dir_name(repo_url: &str) -> Option<String> {
    let trimmed = repo_url.trim();
    if trimmed.is_empty() {
        return None;
    }
    let without_query = trimmed
        .split(['?', '#'])
        .next()
        .unwrap_or(trimmed)
        .trim_end_matches(['/', '\\']);
    let last = without_query
        .rsplit(['/', '\\', ':'])
        .next()
        .unwrap_or("")
        .trim();
    let name = last.strip_suffix(".git").unwrap_or(last).trim();
    if name.is_empty() || name == "." || name == ".." {
        None
    } else {
        Some(name.to_owned())
    }
}

fn resolve_clone_target(
    repo_url: &str,
    parent_dir: &str,
    dir_name: &str,
) -> Result<PathBuf, String> {
    let parent = parent_dir.trim();
    if parent.is_empty() {
        return Err(nsh_core::t!("modals.clone_missing_parent"));
    }
    let manual = dir_name.trim();
    let resolved_name = if manual.is_empty() {
        derive_repo_dir_name(repo_url).ok_or_else(|| nsh_core::t!("modals.clone_missing_name"))?
    } else {
        if manual == "."
            || manual == ".."
            || manual.contains('/')
            || manual.contains('\\')
            || manual.contains("..")
            || manual.contains('\0')
        {
            return Err(nsh_core::t!("modals.clone_invalid_name"));
        }
        manual.to_owned()
    };
    Ok(open_deveco_core::path::expand_user_input_path(parent).join(resolved_name))
}

fn close_clone_repo() {
    *clone_inbox().lock().unwrap_or_else(|e| e.into_inner()) = None;
    clone_state().update(|s| {
        if let Some(task) = s.task.take() {
            task.cancel();
        }
        s.job_id = s.job_id.wrapping_add(1);
        s.repo_url.clear();
        s.dir_name.clear();
        s.busy = false;
        s.error = None;
    });
    store::close_clone_repo_modal();
}

fn start_clone_repo() {
    let (busy, repo_url, parent_dir, dir_name, next_job) = clone_state().with_untracked(|s| {
        (
            s.busy,
            s.repo_url.trim().to_owned(),
            s.parent_dir.clone(),
            s.dir_name.clone(),
            s.job_id.wrapping_add(1),
        )
    });
    if busy {
        return;
    }
    if repo_url.is_empty() {
        clone_state().update(|s| {
            s.error = Some(nsh_core::t!("modals.clone_missing_url").into());
        });
        return;
    }

    let target_dir = match resolve_clone_target(&repo_url, &parent_dir, &dir_name) {
        Ok(dir) => dir,
        Err(err) => {
            clone_state().update(|s| s.error = Some(err.into()));
            return;
        }
    };

    let task = open_deveco_core::TaskContext::default();
    clone_state().update(|s| {
        s.task = Some(task.clone());
        s.busy = true;
        s.error = None;
        s.job_id = next_job;
    });

    let services = app_services();
    let (tx, rx) = mpsc::channel();
    *clone_inbox().lock().unwrap_or_else(|e| e.into_inner()) = Some((next_job, rx));
    std::thread::spawn(move || {
        let result = services
            .project
            .git_clone_with_progress(&repo_url, &target_dir, &task)
            .map_err(|e| e.to_string());
        let _ = tx.send(CloneOutcome {
            job_id: next_job,
            target_dir,
            result,
        });
    });
}

fn poll_clone_repo_result() {
    let outcome = {
        let inbox = clone_inbox();
        let mut guard = inbox.lock().unwrap_or_else(|e| e.into_inner());
        let Some((rx_job, rx)) = guard.as_ref() else {
            return;
        };
        let rx_job = *rx_job;
        match rx.try_recv() {
            Ok(out) => {
                *guard = None;
                Some(out)
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                *guard = None;
                Some(CloneOutcome {
                    job_id: rx_job,
                    target_dir: PathBuf::new(),
                    result: Err(nsh_core::t!("failures.clone")),
                })
            }
            Err(mpsc::TryRecvError::Empty) => None,
        }
    };

    let Some(outcome) = outcome else {
        return;
    };
    let active_job = clone_state().with_untracked(|s| s.job_id);
    if outcome.job_id != active_job {
        return;
    }

    match outcome.result {
        Ok(()) => {
            let open = store::show_clone_repo_modal();
            clone_state().update(|s| s.task = None);
            close_clone_repo();
            if open {
                store::import_and_open_project(outcome.target_dir);
            }
        }
        Err(err) => {
            clone_state().update(|s| {
                s.task = None;
                s.busy = false;
                s.error = Some(err.into());
            });
        }
    }
}

/// 克隆远程 Git 仓库向导弹窗。
pub fn clone_repo_modal() -> impl IntoElement {
    crate::windows::tool_window(
        "open-deveco-clone",
        nsh_core::desktop::WindowKind::Dialog,
        (690., 350.),
        tr_string("modals.clone_title"),
        store::show_clone_repo_modal,
        |open| {
            if !open {
                close_clone_repo()
            }
        },
        clone_content,
    )
}

fn clone_content() -> impl IntoElement {
    crate::modals::dismiss_on_escape(close_clone_repo);
    let _poll = set_interval(Duration::from_millis(50), poll_clone_repo_result);
    let draft = clone_state();
    let busy = move || draft.with(|s| s.busy);
    let url = styled_modal_input(
        move || draft.with(|s| s.repo_url.clone()),
        move |v| {
            draft.update(|s| {
                s.repo_url = v.to_owned();
                s.error = None;
            })
        },
        |_| start_clone_repo(),
        "modals.clone_url_placeholder",
    )
    .disabled(busy)
    .auto_focus(true);
    let parent = styled_modal_input(
        move || draft.with(|s| s.parent_dir.clone()),
        |v| set_clone_parent_dir(v.to_owned()),
        |_| start_clone_repo(),
        "modals.clone_parent",
    )
    .disabled(busy)
    .flex_1();
    let browse = secondary_icon_button(Lucide::FolderOpen, tr("modals.browse"), move || {
        open_folder_picker(
            nsh_core::t!("modals.clone_parent"),
            draft.with_untracked(|s| s.parent_dir.clone()),
            set_clone_parent_dir,
        );
    })
    .disabled(busy);
    let dir = styled_modal_input(
        move || draft.with(|s| s.dir_name.clone()),
        move |v| {
            draft.update(|s| {
                s.dir_name = v.to_owned();
                s.error = None;
            })
        },
        |_| start_clone_repo(),
        "modals.clone_dir_name",
    )
    .disabled(busy);
    let path = move || {
        draft.with(|s| {
            let dir = if s.dir_name.trim().is_empty() {
                derive_repo_dir_name(&s.repo_url).unwrap_or_default()
            } else {
                s.dir_name.trim().to_owned()
            };
            let path = open_deveco_core::path::expand_user_input_path(&s.parent_dir).join(dir);
            open_deveco_core::path::display_path(&path)
        })
    };
    dialog_surface(Lucide::FolderGit2, "modals.clone_title")
        .child(
            scroll().flex_1().min_h(px(0.)).w_full().child(
                view()
                    .w_full()
                    .flex_col()
                    .gap_3()
                    .p_5()
                    .child(form_row("modals.clone_url", url))
                    .child(form_row(
                        "modals.clone_parent",
                        view()
                            .w_full()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(parent)
                            .child(browse),
                    ))
                    .child(form_row("modals.clone_dir_name", dir))
                    .child(
                        view()
                            .w_full()
                            .tooltip(crate::controls::hint_tooltip(move || {
                                SharedString::from(path())
                            }))
                            .child(
                                text(move || open_deveco_core::path::elide_middle(&path(), 72))
                                    .w_full()
                                    .text_size(px(12.))
                                    .text_color(|| theme().muted_foreground),
                            ),
                    )
                    .child(when(
                        move || draft.with(|s| s.error.is_some()),
                        move || {
                            text(move || draft.with(|s| s.error.clone()).unwrap_or_default())
                                .w_full()
                                .text_size(px(13.))
                                .text_color(|| theme().destructive)
                        },
                    )),
            ),
        )
        .child(
            dialog_footer()
                .child(secondary_button(tr("modals.cancel"), close_clone_repo).min_w(px(80.)))
                .child(
                    primary_icon_button(
                        move || {
                            if busy() {
                                Lucide::LoaderCircle
                            } else {
                                Lucide::GitBranch
                            }
                        },
                        move || {
                            if busy() {
                                tr("modals.cloning")()
                            } else {
                                tr("modals.clone_start")()
                            }
                        },
                        start_clone_repo,
                    )
                    .disabled(busy)
                    .style_when(busy, |s| s.opacity(0.6)),
                ),
        )
}

mod history;
pub use history::local_history_modal;

#[cfg(test)]
mod tests {
    use open_deveco_core::{
        ApiVersionDistribution, ApiVersionShare, LanguageId, LocalHistoryEntry,
        history::{Kind, Preview as HistoryPreview, Review, ReviewMode, Revision, Timeline},
    };
    use std::fs;
    use std::path::Path;
    use std::sync::{Arc, Mutex};
    use std::time::{SystemTime, UNIX_EPOCH};

    use nsh_core::file_dialog::{FileRequest, OpenDialogKind};
    use nsh_engine::{EngineConfig, Points, Root, Size};
    use nsh_testing::Headless;
    use open_deveco_core::{
        AppServices, BuildArtifact, BuildService, BuildTarget, CoreError, CoreResult, DapService,
        DebugSessionConfig, DebugSessionHandle, DeviceInfo, DeviceService, Diagnostic,
        LanguageToolchainReport, LanguageToolchainService, LogRecordLevel, LogService, LspService,
        OutlineSymbol, PreviewService, PreviewState, ProfileSampleKind, ProfilerService,
        ProjectDevice, ProjectInfo, ProjectSdkVersion, ProjectService, ProjectTemplateKind,
        ProjectTemplateMeta, ProjectTreeItem, RecentProjectRecord, ResourceEntry,
        SdkDownloadProgress, SdkInstalledVersion, SdkPackageInfo, SdkService, TerminalService,
        ToolchainSettings,
    };

    use super::*;
    use crate::services::set_app_services;

    static MODAL_TEST_LOCK: Mutex<()> = Mutex::new(());

    struct RestoreServices(AppServices);
    impl Drop for RestoreServices {
        fn drop(&mut self) {
            set_app_services(self.0.clone());
        }
    }

    #[derive(Default)]
    struct MockProjectState {
        created: Vec<NewProjectConfig>,
        sdk_path: Option<String>,
        sdk_versions: Vec<ProjectSdkVersion>,
        api_distributions: Vec<ApiVersionDistribution>,
        templates: Vec<ProjectTemplateMeta>,
        cross_ready: bool,
        cross_started: Option<NewProjectConfig>,
        cross_events: Option<std::sync::mpsc::Sender<&'static str>>,
        recent: Vec<RecentProjectRecord>,
        cloned: Vec<(String, PathBuf)>,
        clone_error: Option<String>,
        fail_history_backup: bool,
        history_entries: Vec<LocalHistoryEntry>,
        fetched: Vec<i64>,
        patches: Vec<(PathBuf, bool)>,
        restored: Vec<i64>,
        restored_paths: Vec<PathBuf>,
        days: Option<u16>,
        disk_content: String,
    }

    struct MockServices(Arc<Mutex<MockProjectState>>);

    impl LspService for MockServices {
        fn name(&self) -> &'static str {
            "mock-lsp"
        }
        fn open_document(&self, _: &Path, _: LanguageId, _: &str) -> CoreResult<()> {
            Ok(())
        }
        fn format_document(&self, _: &Path, content: &str) -> CoreResult<String> {
            Ok(content.to_owned())
        }
        fn lint_document(&self, _: &Path, _: &str) -> CoreResult<Vec<Diagnostic>> {
            Ok(Vec::new())
        }
    }

    impl ProjectService for MockServices {
        fn name(&self) -> &'static str {
            "mock-project"
        }
        fn detect_project(&self, root: &Path) -> CoreResult<ProjectInfo> {
            Ok(ProjectInfo {
                arkui_x: None,
                name: "MockApp".to_owned(),
                root: root.to_path_buf(),
                bundle_name: Some("com.example.mock".to_owned()),
                modules: Vec::new(),
                products: Vec::new(),
                build_modes: Vec::new(),
            })
        }
        fn list_recent_projects(&self) -> CoreResult<Vec<RecentProjectRecord>> {
            Ok(self.0.lock().unwrap().recent.clone())
        }
        fn save_recent_project(&self, project: &ProjectInfo) -> CoreResult<()> {
            self.0.lock().unwrap().recent.push(RecentProjectRecord {
                name: project.name.clone(),
                root: project.root.clone(),
                bundle_name: project.bundle_name.clone(),
                last_opened_ms: 1,
            });
            Ok(())
        }
        fn list_project_files(&self, _: &Path) -> CoreResult<Vec<ProjectTreeItem>> {
            Ok(Vec::new())
        }
        fn read_project_file(&self, _: &Path) -> CoreResult<String> {
            Ok(self.0.lock().unwrap().disk_content.clone())
        }
        fn write_project_file(&self, _: &Path, content: &str) -> CoreResult<()> {
            self.0.lock().unwrap().disk_content = content.to_owned();
            Ok(())
        }
        fn rename_project_file(&self, _: &Path, _: &Path) -> CoreResult<()> {
            Ok(())
        }
        fn create_project_entry(&self, _: &Path, _: &Path, _: bool) -> CoreResult<()> {
            Ok(())
        }
        fn delete_project_entry(&self, _: &Path, _: &Path) -> CoreResult<()> {
            Ok(())
        }
        fn index_resources(&self, _: &Path) -> CoreResult<Vec<ResourceEntry>> {
            Ok(Vec::new())
        }
        fn extract_outline(&self, _: &Path, _: &str) -> CoreResult<Vec<OutlineSymbol>> {
            Ok(Vec::new())
        }
        fn load_toolchain_settings(&self) -> CoreResult<ToolchainSettings> {
            Ok(ToolchainSettings::default())
        }
        fn save_toolchain_settings(&self, _: &ToolchainSettings) -> CoreResult<()> {
            Ok(())
        }
        fn load_ui_locale(&self) -> CoreResult<Option<String>> {
            Ok(None)
        }
        fn save_ui_locale(&self, _: Option<&str>) -> CoreResult<()> {
            Ok(())
        }
        fn load_log_level(&self) -> CoreResult<Option<String>> {
            Ok(None)
        }
        fn save_log_level(&self, _: LogRecordLevel) -> CoreResult<()> {
            Ok(())
        }
        fn detect_toolchain_settings(&self) -> CoreResult<ToolchainSettings> {
            Ok(ToolchainSettings {
                sdk_path: self.0.lock().unwrap().sdk_path.clone(),
                ..Default::default()
            })
        }
        fn project_sdk_versions(&self, _: &Path) -> Vec<ProjectSdkVersion> {
            self.0.lock().unwrap().sdk_versions.clone()
        }
        fn api_version_distribution(&self, runtime_os: &str) -> Option<ApiVersionDistribution> {
            self.0
                .lock()
                .unwrap()
                .api_distributions
                .iter()
                .find(|distribution| distribution.runtime_os.eq_ignore_ascii_case(runtime_os))
                .cloned()
        }
        fn project_templates(&self, _: &str) -> CoreResult<Vec<ProjectTemplateMeta>> {
            Ok(self.0.lock().unwrap().templates.clone())
        }
        fn watch_workspace(&self, _: &Path) -> CoreResult<()> {
            Ok(())
        }
        fn take_workspace_changed(&self) -> bool {
            false
        }
        fn resolve_resource(&self, _: &Path, _: &str) -> CoreResult<Option<String>> {
            Ok(None)
        }
        fn arkui_x_health(
            &self,
            _: &open_deveco_core::arkui_x::ArkUiXToolchainSettings,
            _: &std::sync::atomic::AtomicBool,
        ) -> CoreResult<open_deveco_core::arkui_x::ArkUiXHealth> {
            let ready = self.0.lock().unwrap().cross_ready;
            Ok(open_deveco_core::arkui_x::ArkUiXHealth {
                sdk: ready,
                ace: ready,
                ..Default::default()
            })
        }
        fn create_arkui_x(
            &self,
            config: &NewProjectConfig,
            _: &open_deveco_core::arkui_x::ArkUiXToolchainSettings,
            cancel: &std::sync::atomic::AtomicBool,
        ) -> CoreResult<ProjectInfo> {
            let events = {
                let mut state = self.0.lock().unwrap();
                state.cross_started = Some(config.clone());
                state
                    .cross_events
                    .clone()
                    .expect("expected creation worker")
            };
            events.send("started").unwrap();
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            while !cancel.load(std::sync::atomic::Ordering::Acquire) {
                if std::time::Instant::now() >= deadline {
                    return Err(CoreError::ProcessFailed("Expected cancellation".into()));
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            events.send("cancelled").unwrap();
            Err(CoreError::ProcessFailed("Cancelled".into()))
        }
        fn create_project(&self, config: &NewProjectConfig) -> CoreResult<ProjectInfo> {
            let mut st = self.0.lock().unwrap();
            st.created.push(config.clone());
            let root = config.parent_dir.join(&config.project_name);
            let _ = fs::create_dir_all(&root);
            Ok(ProjectInfo {
                arkui_x: None,
                name: config.project_name.clone(),
                root,
                bundle_name: Some(config.bundle_name.clone()),
                modules: Vec::new(),
                products: Vec::new(),
                build_modes: Vec::new(),
            })
        }
        fn save_local_history(
            &self,
            _: &Path,
            rel: &str,
            content: &str,
            label: Option<&str>,
        ) -> CoreResult<()> {
            let mut st = self.0.lock().unwrap();
            if st.fail_history_backup {
                return Err(CoreError::ProcessFailed("backup rejected".into()));
            }
            let next_id = st.history_entries.len() as i64 + 1;
            st.history_entries.insert(
                0,
                LocalHistoryEntry {
                    id: next_id,
                    file_path: rel.to_owned(),
                    timestamp_ms: 1_700_000_000_000 + next_id * 1000,
                    label: label
                        .map(str::trim)
                        .filter(|l| !l.is_empty())
                        .map(str::to_owned),
                    byte_len: content.len(),
                    content: content.to_owned(),
                },
            );
            Ok(())
        }
        fn local_history_timeline(
            &self,
            _: &Path,
            _: &str,
            directory: bool,
            _query: &str,
        ) -> CoreResult<Timeline> {
            let s = self.0.lock().unwrap();
            Ok(Timeline {
                days: s.days.unwrap_or(5),
                revisions: s
                    .history_entries
                    .iter()
                    .map(|e| Revision {
                        id: e.id,
                        change_id: if directory { 1 } else { e.id },
                        path: e.file_path.clone(),
                        kind: Kind::Text,
                        encoding: None,
                        byte_len: e.byte_len,
                        label: e.label.clone(),
                        timestamp_ms: e.timestamp_ms,
                        deletion: directory && s.disk_content.is_empty(),
                    })
                    .collect(),
            })
        }
        fn preview_local_history(&self, root: &Path, id: i64) -> CoreResult<HistoryPreview> {
            let exists = !self.0.lock().unwrap().disk_content.is_empty();
            let revision = self
                .local_history_timeline(root, "", !exists, "")?
                .revisions
                .into_iter()
                .find(|r| r.id == id)
                .unwrap();
            let mut s = self.0.lock().unwrap();
            s.fetched.push(id);
            let text = s
                .history_entries
                .iter()
                .find(|r| r.id == id)
                .unwrap()
                .content
                .clone();
            Ok(HistoryPreview {
                revision,
                exists,
                text: Some(text),
                current: exists.then(|| s.disk_content.clone()),
            })
        }
        fn review_local_history(
            &self,
            root: &Path,
            scope: &str,
            directory: bool,
            selected: i64,
            mode: ReviewMode,
        ) -> CoreResult<Review> {
            let rows = self
                .local_history_timeline(root, scope, directory, "")?
                .revisions;
            let files = rows
                .iter()
                .map(|r| self.preview_local_history(root, r.id))
                .collect::<CoreResult<_>>()?;
            Ok(Review {
                root: root.into(),
                scope: scope.into(),
                directory,
                selected,
                mode,
                changes: vec![1],
                files,
            })
        }
        fn apply_history_review(&self, root: &Path, review: &Review) -> CoreResult<Vec<PathBuf>> {
            assert_eq!(review.mode, ReviewMode::Rollback);
            self.restore_local_history(
                root,
                &review
                    .files
                    .iter()
                    .map(|v| v.revision.id)
                    .collect::<Vec<_>>(),
                None,
            )
        }
        fn export_history_patch(
            &self,
            _: &Path,
            review: &Review,
            path: &Path,
            reverse: bool,
        ) -> CoreResult<()> {
            assert_eq!(review.mode, ReviewMode::Patch);
            self.0
                .lock()
                .unwrap()
                .patches
                .push((path.to_path_buf(), reverse));
            Ok(())
        }
        fn restore_local_history(
            &self,
            root: &Path,
            ids: &[i64],
            expected: Option<&str>,
        ) -> CoreResult<Vec<PathBuf>> {
            let mut s = self.0.lock().unwrap();
            if let Some(before) = expected {
                assert_eq!(s.disk_content, before);
            }
            s.restored = ids.to_vec();
            let mut paths = vec![];
            for &id in ids {
                let item = s
                    .history_entries
                    .iter()
                    .find(|e| e.id == id)
                    .unwrap()
                    .clone();
                paths.push(root.join(item.file_path));
                s.disk_content = item.content;
            }
            s.restored_paths.clone_from(&paths);
            Ok(paths)
        }
        fn set_local_history_days(&self, days: u16) -> CoreResult<()> {
            self.0.lock().unwrap().days = Some(days);
            Ok(())
        }
        fn list_local_history(&self, _: &Path, _: &str) -> CoreResult<Vec<LocalHistoryEntry>> {
            Ok(self.0.lock().unwrap().history_entries.clone())
        }
        fn git_clone(&self, repo_url: &str, target_dir: &Path) -> CoreResult<()> {
            let mut st = self.0.lock().unwrap();
            if let Some(ref err) = st.clone_error {
                return Err(CoreError::ProcessFailed(err.clone()));
            }
            st.cloned
                .push((repo_url.to_owned(), target_dir.to_path_buf()));
            let _ = fs::create_dir_all(target_dir);
            Ok(())
        }
    }

    impl SdkService for MockServices {
        fn name(&self) -> &'static str {
            "mock-sdk"
        }
        fn scan_installed_versions(&self, _: &Path) -> CoreResult<Vec<SdkInstalledVersion>> {
            Ok(Vec::new())
        }
        fn list_sdk_packages(
            &self,
            _: &Path,
            _: Option<&str>,
            _: Option<&str>,
        ) -> CoreResult<Vec<SdkPackageInfo>> {
            Ok(Vec::new())
        }
        fn install_sdk_packages(
            &self,
            root: &Path,
            _: &[SdkPackageInfo],
            _: Option<&str>,
            _: Option<&str>,
            _: &(dyn Fn(SdkDownloadProgress) + Send + Sync),
            _: &(dyn Fn() -> bool + Send + Sync),
        ) -> CoreResult<Vec<SdkInstalledVersion>> {
            self.scan_installed_versions(root)
        }
        fn uninstall_sdk_package(&self, _: &Path, _: &str, _: Option<&str>) -> CoreResult<()> {
            Ok(())
        }
    }

    impl BuildService for MockServices {
        fn name(&self) -> &'static str {
            "mock-build"
        }
        fn sync_project(&self, _: &Path) -> CoreResult<()> {
            Ok(())
        }
        fn build(&self, _: &Path, _: BuildTarget, _: bool) -> CoreResult<BuildArtifact> {
            Err(CoreError::NotImplemented("build"))
        }
    }

    impl DeviceService for MockServices {
        fn name(&self) -> &'static str {
            "mock-device"
        }
        fn list_devices(&self) -> CoreResult<Vec<DeviceInfo>> {
            Ok(Vec::new())
        }
        fn install_package(&self, _: &str, _: &Path) -> CoreResult<()> {
            Ok(())
        }
    }

    impl DapService for MockServices {
        fn name(&self) -> &'static str {
            "mock-dap"
        }
        fn start_session(&self, _: DebugSessionConfig) -> CoreResult<DebugSessionHandle> {
            Err(CoreError::NotImplemented("dap"))
        }
        fn stop_session(&self, _: &DebugSessionHandle) -> CoreResult<()> {
            Ok(())
        }
    }

    impl PreviewService for MockServices {
        fn name(&self) -> &'static str {
            "mock-preview"
        }
        fn state(&self) -> PreviewState {
            PreviewState::Stopped
        }
        fn start_preview(&self, _: &Path) -> CoreResult<()> {
            Ok(())
        }
        fn stop_preview(&self) -> CoreResult<()> {
            Ok(())
        }
    }

    impl ProfilerService for MockServices {
        fn name(&self) -> &'static str {
            "mock-profiler"
        }
        fn start_capture(&self, _: &str, _: ProfileSampleKind) -> CoreResult<()> {
            Ok(())
        }
        fn stop_capture(&self, _: &str) -> CoreResult<()> {
            Ok(())
        }
    }

    impl TerminalService for MockServices {
        fn name(&self) -> &'static str {
            "mock-terminal"
        }
        fn open_session(&self, _: &Path, _: Option<&Path>, _: u16, _: u16) -> CoreResult<u64> {
            Err(CoreError::NotImplemented("terminal"))
        }
        fn write_input(&self, _: u64, _: &[u8]) -> CoreResult<()> {
            Ok(())
        }
        fn resize_session(&self, _: u64, _: u16, _: u16) -> CoreResult<()> {
            Ok(())
        }
        fn drain_output(&self, _: u64) -> CoreResult<Option<Vec<u8>>> {
            Ok(None)
        }
        fn close_session(&self, _: u64) -> CoreResult<()> {
            Ok(())
        }
    }

    impl LogService for MockServices {
        fn name(&self) -> &'static str {
            "mock-log"
        }
        fn level(&self) -> LogRecordLevel {
            LogRecordLevel::Error
        }
        fn set_level(&self, _: LogRecordLevel) {}
        fn log_dir(&self) -> PathBuf {
            PathBuf::from("logs")
        }
        fn current_log_file(&self) -> PathBuf {
            PathBuf::from("logs/test.log")
        }
        fn write(&self, _: LogRecordLevel, _: &str, _: &str) -> CoreResult<bool> {
            Ok(false)
        }
        fn recent_lines(&self, _: usize) -> CoreResult<Vec<String>> {
            Ok(Vec::new())
        }
    }

    struct MockLang(LanguageId, &'static str);
    impl LanguageToolchainService for MockLang {
        fn name(&self) -> &'static str {
            self.1
        }
        fn language(&self) -> LanguageId {
            self.0
        }
        fn detect_toolchain(
            &self,
            _: Option<&Path>,
            _: &ToolchainSettings,
        ) -> LanguageToolchainReport {
            LanguageToolchainReport {
                language: self.0,
                backend_name: self.1.to_owned(),
                available: false,
                sdk_or_root: None,
                compiler_path: None,
                package_manager_path: None,
                lsp_server_path: None,
                project_files: Vec::new(),
                notes: String::new(),
            }
        }
        fn build_command_preview(
            &self,
            _: &Path,
            _: &ToolchainSettings,
        ) -> CoreResult<Vec<String>> {
            Err(CoreError::NotImplemented(self.1))
        }
    }

    fn install_mock_services(state: Arc<Mutex<MockProjectState>>) -> RestoreServices {
        let prev = app_services();
        let mock = Arc::new(MockServices(state));
        set_app_services(AppServices {
            ai: None,
            tests: app_services().tests,
            plugins: Arc::new(open_deveco_core::plugin::NoPlugins),
            plugin_tools: Arc::new(open_deveco_core::plugin::NoTools),
            syntax: Arc::new(open_deveco_core::NoSyntax),
            lsp: mock.clone(),
            project: mock.clone(),
            sdk: mock.clone(),
            build: mock.clone(),
            device: mock.clone(),
            dap: mock.clone(),
            preview: mock.clone(),
            profiler: mock.clone(),
            terminal: mock.clone(),
            log: mock,
            cj: Arc::new(MockLang(LanguageId::Cangjie, "mock-cj")),
            rs: Arc::new(MockLang(LanguageId::Rust, "mock-rs")),
            cpp: Arc::new(MockLang(LanguageId::Cpp, "mock-cpp")),
        });
        RestoreServices(prev)
    }

    #[component]
    fn ModalsHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::ZhCn);
        view()
            .relative()
            .w_full()
            .h_full()
            .child(
                view()
                    .flex_row()
                    .gap_2()
                    .p_2()
                    .child(
                        button()
                            .on_press(store::open_new_project_modal)
                            .child(text("__open_new_project")),
                    )
                    .child(
                        button()
                            .on_press(store::open_clone_repo_modal)
                            .child(text("__open_clone_repo")),
                    )
                    .child(
                        button()
                            .on_press(|| {
                                store::open_history_path(
                                    &store::current_project_root(),
                                    true,
                                    false,
                                )
                            })
                            .child(text("__open_root_history")),
                    )
                    .child(
                        button()
                            .on_press(|| {
                                store::seed_dirty_project_file("active.ets");
                                store::open_local_history_stub(0, "show_history");
                            })
                            .child(text("__open_local_history")),
                    ),
            )
            .child(new_project_modal())
            .child(clone_repo_modal())
            .child(local_history_modal())
    }

    #[component]
    fn CloneCancellationHarness() -> impl IntoElement {
        let task = open_deveco_core::TaskContext::default();
        store::open_clone_repo_modal();
        clone_state().update(|s| {
            s.repo_url = "repo".into();
            s.dir_name = "folder".into();
            s.busy = true;
            s.task = Some(task.clone());
        });
        let old = clone_state().get_untracked().job_id;
        close_clone_repo();
        assert!(task.cancelled());
        assert!(!store::show_clone_repo_modal());
        store::open_clone_repo_modal();
        clone_state().with_untracked(|s| {
            assert!(!s.busy && s.task.is_none());
            assert!(s.repo_url.is_empty() && s.dir_name.is_empty());
            assert_ne!(old, s.job_id);
        });
        text("clone cleared")
    }

    #[test]
    fn closing_clone_cancels_the_job_and_discards_its_target() -> Result<(), String> {
        let _lock = MODAL_TEST_LOCK.lock().unwrap();
        let mut app =
            Headless::start(EngineConfig::new(Root::of::<CloneCancellationHarness>())).unwrap();
        app.wait_for("clone cleared")
    }

    #[test]
    fn derives_repo_dir_names_and_formats_timestamps() {
        assert_eq!(
            derive_repo_dir_name("https://gitee.com/openharmony/arkui_ace_engine.git").as_deref(),
            Some("arkui_ace_engine")
        );
        assert_eq!(
            derive_repo_dir_name("git@gitee.com:openharmony/arkui.git/").as_deref(),
            Some("arkui")
        );
        assert_eq!(
            derive_repo_dir_name("https://github.com/org/my-app?ref=main").as_deref(),
            Some("my-app")
        );
        assert_eq!(derive_repo_dir_name("   "), None);

        assert_eq!(format_timestamp_ms(0), "--");
        assert_eq!(
            format_timestamp_ms(1_700_000_000_000),
            "2023-11-14 22:13:20 UTC"
        );
        assert_eq!(format_byte_size(512), "512 B");
        assert_eq!(format_byte_size(2048), "2.0 KB");
    }

    #[test]
    fn desktop_wizard_opens_the_project_in_the_welcome_window() -> Result<(), String> {
        let _lock = MODAL_TEST_LOCK.lock().unwrap();
        let state = Arc::new(Mutex::new(MockProjectState::default()));
        let _restore = install_mock_services(state.clone());
        let uniq = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("open_deveco_wizard_{uniq}"));
        fs::create_dir_all(&dir).unwrap();
        let mut config = EngineConfig::new(Root::of::<crate::App>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = Size::new(Points(1150.), Points(800.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:welcome.new_project")?;
        app.press("id:welcome.new_project")?;
        app.wait_for("id:wizard-next")?;
        assert_eq!(app.window_ids()?, ["main", "open-deveco-new-project"]);
        assert!(
            app.screen()
                .accessibility(Some("id:welcome.new_project"))?
                .is_none()
        );
        app.press("id:wizard-next")?;
        app.on_pick_paths(vec![dir.clone()])?;
        app.press("浏览…")?;
        app.press("完成")?;
        app.wait_for("id:workspace-toolbar")?;
        assert_eq!(app.window_ids()?, ["main"]);
        assert_eq!(state.lock().unwrap().created.len(), 1);
        app.press("id:toolbar.project")?;
        app.press("创建项目...")?;
        app.wait_for("id:wizard-next")?;
        app.press_key("escape")?;
        app.wait_for("id:workspace-toolbar")?;
        assert_eq!(app.window_ids()?, ["main"]);
        app.press("id:toolbar.project")?;
        app.press("返回欢迎页")?;
        app.wait_for("MockApp")?;
        assert!(
            app.screen()
                .accessibility(Some("id:welcome.new_project"))?
                .is_some()
        );
        fs::remove_dir_all(dir).unwrap();
        Ok(())
    }

    #[test]
    fn wizard_template_search_empty_state_disables_next_and_restores_selection()
    -> Result<(), String> {
        let _lock = MODAL_TEST_LOCK.lock().unwrap();
        let _restore = install_mock_services(Arc::new(Mutex::new(MockProjectState::default())));
        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(Points(996.), Points(663.)),
            ..EngineConfig::new(Root::of::<ModalsHarness>())
        })
        .map_err(|error| error.to_string())?;
        app.wait_for("__open_new_project")?;
        app.press("__open_new_project")?;
        app.wait_for("id:wizard-search")?;
        app.wait_for("id:native_cpp")?;
        app.press("id:native_cpp")?;
        assert!(app.screen().selected("id:native_cpp")?);

        app.type_text("id:wizard-search", "zzzz")?;
        app.wait_for("id:wizard-no-matches-title")?;
        assert!(!app.screen().enabled("id:wizard-next")?);

        app.press("id:wizard-clear")?;
        app.wait_for_gone("id:wizard-no-matches-title", Duration::from_secs(1))?;
        assert!(app.screen().selected("id:native_cpp")?);
        assert!(app.screen().enabled("id:wizard-next")?);
        Ok(())
    }

    fn assert_wizard_preview(
        app: &Headless,
        expected_content: Option<&str>,
        template_name: &str,
    ) -> Result<(), String> {
        let caption = app
            .screen()
            .accessibility(Some("id:wizard-preview-caption"))?
            .map(|node| node.name);
        assert_eq!(caption.as_deref(), Some(template_name));
        let content = app
            .screen()
            .accessibility(Some("id:wizard-preview-content"))?
            .map(|node| node.name);
        assert_eq!(content.as_deref(), expected_content);
        let occurrences = app
            .screen()
            .texts()
            .iter()
            .filter(|text| text.trim() == template_name)
            .count();
        assert_eq!(
            occurrences,
            1,
            "template name must appear once: {:?}",
            app.screen().texts()
        );
        Ok(())
    }

    #[test]
    fn wizard_preview_uses_generated_sample_once() -> Result<(), String> {
        let _lock = MODAL_TEST_LOCK.lock().unwrap();
        let state = Arc::new(Mutex::new(MockProjectState {
            templates: vec![
                ProjectTemplateMeta {
                    id: "greeting_preset".into(),
                    name: "Greeting Preset".into(),
                    description: "Preset with a greeting".into(),
                    template: ProjectTemplateKind::EmptyAbility,
                    devices: vec![ProjectDevice::Phone],
                    source: "catalog.json".into(),
                    greeting: Some("Hello From Preset".into()),
                },
                ProjectTemplateMeta {
                    id: "blank_greeting_preset".into(),
                    name: "Blank Greeting".into(),
                    description: "Preset without sample content".into(),
                    template: ProjectTemplateKind::EmptyAbility,
                    devices: vec![ProjectDevice::Phone],
                    source: "catalog.json".into(),
                    greeting: Some("   ".into()),
                },
            ],
            ..Default::default()
        }));
        let _restore = install_mock_services(state);
        let mut config = EngineConfig::new(Root::of::<crate::App>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = Size::new(Points(1150.), Points(800.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:welcome.new_project")?;
        app.press("id:welcome.new_project")?;
        app.wait_for("id:wizard-next")?;

        app.press("id:native_cpp")?;
        app.press("id:wizard-next")?;
        app.wait_for("id:wizard-preview-caption")?;
        assert_wizard_preview(&app, Some("Native C++ NAPI"), "原生 C++ (NDK)")?;

        app.press("id:wizard-previous")?;
        app.wait_for("id:wizard-next")?;
        app.press("id:empty_ability")?;
        app.press("id:wizard-next")?;
        app.wait_for("id:wizard-preview-caption")?;
        assert_wizard_preview(&app, Some("Hello World"), "空白 Ability (ArkTS)")?;

        app.press("id:wizard-previous")?;
        app.wait_for("id:wizard-search")?;
        app.press("id:wizard-market-toggle")?;
        app.wait_for("id:wizard-market-source")?;
        app.type_text("id:wizard-market-source", "catalog.json")?;
        app.press("id:wizard-market-load")?;
        app.wait_for("id:greeting_preset")?;
        app.press("id:greeting_preset")?;
        app.press("id:wizard-next")?;
        app.wait_for("id:wizard-preview-caption")?;
        assert_wizard_preview(&app, Some("Hello From Preset"), "Greeting Preset")?;

        app.press("id:wizard-previous")?;
        app.wait_for("id:blank_greeting_preset")?;
        app.press("id:blank_greeting_preset")?;
        app.press("id:wizard-next")?;
        app.wait_for("id:wizard-preview-caption")?;
        assert_wizard_preview(&app, None, "Blank Greeting")?;
        Ok(())
    }

    #[test]
    fn wizard_sdk_scope_tracks_selection_and_offline_distribution_help() -> Result<(), String> {
        let _lock = MODAL_TEST_LOCK.lock().unwrap();
        let state = Arc::new(Mutex::new(MockProjectState {
            sdk_path: Some("/mock/sdk".into()),
            sdk_versions: vec![
                ProjectSdkVersion {
                    api: 12,
                    version: "12".into(),
                    installed: true,
                },
                ProjectSdkVersion {
                    api: 10,
                    version: "10".into(),
                    installed: false,
                },
            ],
            ..Default::default()
        }));
        let _restore = install_mock_services(state.clone());
        let uniq = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("open_deveco_wizard_scope_{uniq}"));
        fs::create_dir_all(&dir).unwrap();
        let mut config = EngineConfig::new(Root::of::<crate::App>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = Size::new(Points(1150.), Points(800.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:welcome.new_project")?;
        app.press("id:welcome.new_project")?;
        app.wait_for("id:wizard-next")?;
        app.press("id:wizard-next")?;
        app.on_pick_paths(vec![dir.clone()])?;
        app.press("浏览…")?;
        app.wait_for("id:wizard-compatible")?;
        app.wait_for("支持 API 12 及以上版本的 OpenHarmony 设备。")?;

        app.press("id:wizard-compatible")?;
        app.wait_for("API 10")?;
        app.press("API 10")?;
        app.wait_for("支持 API 10 及以上版本的 OpenHarmony 设备。")?;

        app.press("id:wizard-api-distribution")?;
        app.wait_for("id:wizard-api-distribution-dialog")?;
        app.wait_for("OpenHarmony 设备各 API 版本使用量占比")?;
        app.wait_for("最低系统要求：OpenHarmony API 10 及以上版本。")?;
        app.wait_for(
            "暂无适用于 OpenHarmony 的可信设备分布数据。不会估算设备覆盖率，离线状态下也可正常创建项目。",
        )?;
        assert!(
            !app.screen().texts().iter().any(|text| text.contains('%')),
            "fallback must not estimate device percentages: {:?}",
            app.screen().texts()
        );

        app.press_key("escape")?;
        app.wait_for_gone("id:wizard-api-distribution-dialog", Duration::from_secs(1))?;
        app.wait_for("id:wizard-compatible")?;
        app.press("id:wizard-finish")?;
        app.wait_until("project created", Duration::from_secs(2), |_| {
            !state.lock().unwrap().created.is_empty()
        })?;
        {
            let created = state.lock().unwrap().created[0].clone();
            assert_eq!(created.options.compatible_sdk, "10");
            assert_eq!(created.options.runtime_os, "OpenHarmony");
        }
        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn wizard_distribution_reports_source_time_and_cumulative_coverage() -> Result<(), String> {
        let _lock = MODAL_TEST_LOCK.lock().unwrap();
        let state = Arc::new(Mutex::new(MockProjectState {
            sdk_path: Some("/mock/sdk".into()),
            sdk_versions: vec![ProjectSdkVersion {
                api: 10,
                version: "5.0.0(10)".into(),
                installed: true,
            }],
            api_distributions: vec![ApiVersionDistribution {
                runtime_os: "HarmonyOS".into(),
                source: "Huawei Device Analytics".into(),
                updated_at: "2026-01-15".into(),
                shares: vec![
                    ApiVersionShare {
                        api: 12,
                        share_percent: 40.0,
                    },
                    ApiVersionShare {
                        api: 10,
                        share_percent: 45.0,
                    },
                    ApiVersionShare {
                        api: 9,
                        share_percent: 10.0,
                    },
                ],
            }],
            ..Default::default()
        }));
        let _restore = install_mock_services(state);
        let mut config = EngineConfig::new(Root::of::<crate::App>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = Size::new(Points(1150.), Points(800.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:welcome.new_project")?;
        app.press("id:welcome.new_project")?;
        app.wait_for("id:wizard-next")?;
        app.press("id:wizard-next")?;
        app.wait_for("id:wizard-compatible")?;
        app.wait_for(
            "约 85% 的 HarmonyOS 设备运行 API 10 及以上版本。来源：Huawei Device Analytics，更新时间：2026-01-15。",
        )?;

        app.press("id:wizard-api-distribution")?;
        app.wait_for("id:wizard-api-distribution-dialog")?;
        app.wait_for("HarmonyOS 设备各 API 版本使用量占比")?;
        app.wait_for("最低系统要求：HarmonyOS API 10 及以上版本。")?;
        app.wait_for("约 85% 的 HarmonyOS 设备运行 API 10 及以上版本。")?;
        app.wait_for("来源：Huawei Device Analytics · 更新时间：2026-01-15")?;
        app.wait_for("API 12")?;
        app.wait_for("API 10")?;
        app.wait_for("40%")?;
        app.wait_for("85%")?;
        app.wait_for("10%")?;
        app.wait_for("95%")?;

        app.press("id:wizard-api-distribution-dismiss")?;
        app.wait_for_gone("id:wizard-api-distribution-dialog", Duration::from_secs(1))?;
        app.wait_for("id:wizard-compatible")?;
        Ok(())
    }

    #[test]
    fn arkui_x_wizard_requires_sdk_and_keeps_the_draft_when_settings_closes() -> Result<(), String>
    {
        let _lock = MODAL_TEST_LOCK.lock().unwrap();
        let state = Arc::new(Mutex::new(MockProjectState::default()));
        let _restore = install_mock_services(state.clone());
        let mut config = EngineConfig::new(Root::of::<crate::App>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = Size::new(Points(1150.), Points(800.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:welcome.new_project")?;
        app.press("id:welcome.new_project")?;
        app.wait_for("id:wizard-search")?;
        app.type_text("id:wizard-search", "ArkUI-X")?;
        for kind in ["empty", "library", "cpp"] {
            app.wait_for(&format!("id:arkui-x-{kind}"))?;
        }
        app.press("id:arkui-x-cpp")?;
        app.press("id:wizard-next")?;
        app.wait_for("id:wizard-arkui-x-sdk")?;
        assert!(
            app.screen()
                .accessibility(Some("id:wizard-finish"))?
                .unwrap()
                .disabled
        );
        for platform in ["Android", "iOS", "Phone"] {
            assert_eq!(
                app.screen().accessibility(Some(platform))?.unwrap().checked,
                Some(nsh_core::Checked::True)
            );
        }
        app.press("iOS")?;
        let android = app.screen().accessibility(Some("Android"))?.unwrap();
        assert!(android.disabled);
        assert_eq!(android.checked, Some(nsh_core::Checked::True));
        assert!(!app.screen().accessibility(Some("iOS"))?.unwrap().disabled);
        app.press("id:wizard-arkui-x-sdk")?;
        app.wait_for("id:settings-ok")?;
        app.press_key("escape")?;
        app.wait_for("id:wizard-arkui-x-sdk")?;
        assert_eq!(
            app.screen().accessibility(Some("iOS"))?.unwrap().checked,
            Some(nsh_core::Checked::False)
        );
        assert_eq!(
            app.screen()
                .accessibility(Some("Android"))?
                .unwrap()
                .checked,
            Some(nsh_core::Checked::True)
        );
        app.press_key("escape")?;
        app.wait_for("id:welcome.new_project")?;
        let state = state.lock().unwrap();
        assert!(state.cross_started.is_none() && state.created.is_empty());
        Ok(())
    }

    #[test]
    fn arkui_x_library_uses_the_worker_and_cancel_stops_it() -> Result<(), String> {
        let _lock = MODAL_TEST_LOCK.lock().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let state = Arc::new(Mutex::new(MockProjectState {
            cross_ready: true,
            cross_events: Some(tx),
            ..Default::default()
        }));
        let _restore = install_mock_services(state.clone());
        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(Points(996.), Points(663.)),
            ..EngineConfig::new(Root::of::<ModalsHarness>())
        })
        .unwrap();
        app.wait_for("__open_new_project")?;
        app.press("__open_new_project")?;
        app.wait_for("id:wizard-search")?;
        app.type_text("id:wizard-search", "ArkUI-X")?;
        app.press("id:arkui-x-library")?;
        app.press("id:wizard-next")?;
        app.wait_until("ArkUI-X SDK ready", Duration::from_secs(2), |screen| {
            screen
                .accessibility(Some("id:wizard-finish"))
                .ok()
                .flatten()
                .is_some_and(|n| !n.disabled)
        })?;
        app.press("Android")?;
        app.press("id:wizard-finish")?;
        app.wait_for("id:wizard-creating")?;
        // The background worker does not render frames after the window
        // closes. Wait on its channel rather than on the UI frame pump.
        assert_eq!(rx.recv_timeout(Duration::from_secs(2)).unwrap(), "started");
        app.press_key("escape")?;
        app.wait_for_gone("id:wizard-creating", Duration::from_secs(1))?;
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(2)).unwrap(),
            "cancelled"
        );
        app.press("__open_new_project")?;
        app.wait_for("id:wizard-next")?;
        app.press("id:wizard-next")?;
        app.wait_for("Tablet")?;
        assert!(app.screen().accessibility(Some("Android"))?.is_none());
        let state = state.lock().unwrap();
        assert!(state.created.is_empty());
        let request = state.cross_started.as_ref().unwrap();
        assert_eq!(request.options.module_name, "entry");
        assert_eq!(
            request.options.device_types,
            [open_deveco_core::ProjectDevice::Phone]
        );
        assert_eq!(
            request.options.arkui_x,
            Some(open_deveco_core::arkui_x::ArkUiXPlatforms {
                android: false,
                ios: true,
                library: true,
            })
        );
        Ok(())
    }

    #[test]
    fn new_project_and_clone_repo_modals_work_in_headless() -> Result<(), String> {
        let _lock = MODAL_TEST_LOCK.lock().unwrap();
        let state = Arc::new(Mutex::new(MockProjectState::default()));
        let _restore = install_mock_services(state.clone());

        let uniq = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let temp_dir = std::env::temp_dir().join(format!("open_deveco_modals_{uniq}"));
        fs::create_dir_all(&temp_dir).unwrap();

        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(Points(880.0), Points(620.0)),
            ..EngineConfig::new(Root::of::<ModalsHarness>())
        })
        .expect("headless modals harness should start");

        // 1. New project modal
        app.wait_for("__open_new_project")?;
        app.press("__open_new_project")?;
        app.wait_for("创建项目")?;
        app.wait_for("空白 Ability (ArkTS)")?;
        app.wait_for("仓颉互操作 (Cangjie @Interop)")?;
        app.press("元服务")?;
        app.wait_for("Atomic Service (元服务)")?;
        app.press("应用")?;
        app.press("原生 Rust (ohpm-rs)")?;
        app.press("下一步")?;
        app.wait_for("配置项目")?;
        app.press("上一步")?;
        app.wait_for("选择项目模板")?;
        app.press("下一步")?;

        app.on_pick_paths(vec![temp_dir.clone()])?;
        app.press("浏览…")?;
        assert!(
            app.screen().file_requests().iter().any(|req| matches!(
                req,
                FileRequest::OpenDialog(d) if d.kind == OpenDialogKind::Folders
            )),
            "new project browse should request folder picker"
        );

        app.press("id:wizard-compatible")?;
        app.press_key("end")?;
        app.press_key("enter")?;
        app.wait_for("配置项目")?;
        assert!(state.lock().unwrap().created.is_empty());
        app.press("Tablet")?;
        app.press("完成")?;
        app.wait_until("project created", Duration::from_secs(2), |_| {
            !state.lock().unwrap().created.is_empty()
        })?;
        {
            let guard = state.lock().unwrap();
            assert_eq!(guard.created[0].project_name, "MyApplication");
            assert_eq!(guard.created[0].bundle_name, "com.example.myapplication");
            assert_eq!(guard.created[0].template, ProjectTemplateKind::RustNative);
            assert_eq!(guard.created[0].options.module_name, "entry");
            assert_eq!(
                guard.created[0].options.device_types,
                [
                    open_deveco_core::ProjectDevice::Phone,
                    open_deveco_core::ProjectDevice::Tablet
                ]
            );
        }

        // 2. Clone repo modal (success path)
        app.wait_for("__open_clone_repo")?;
        app.press("__open_clone_repo")?;
        app.wait_for("从 Git 仓库克隆")?;
        app.on_pick_paths(vec![temp_dir.clone()])?;
        app.press("浏览…")?;
        app.type_text(
            "text:https://gitcode.com/org/repo.git 或 git@...",
            "https://gitee.com/openharmony/docs.git",
        )?;
        app.press("开始克隆")?;
        app.wait_until("clone finished", Duration::from_secs(3), |_| {
            !state.lock().unwrap().cloned.is_empty()
        })?;
        assert_eq!(state.lock().unwrap().cloned[0].1, temp_dir.join("docs"));

        let _ = fs::remove_dir_all(&temp_dir);
        Ok(())
    }

    fn sdk_version(api: u32, version: &str, installed: bool) -> ProjectSdkVersion {
        ProjectSdkVersion {
            api,
            version: version.to_owned(),
            installed,
        }
    }

    struct WizardHarness {
        app: Headless,
        state: Arc<Mutex<MockProjectState>>,
        _services: RestoreServices,
        dir: PathBuf,
    }

    impl WizardHarness {
        fn start(sdk_versions: Vec<ProjectSdkVersion>) -> Result<Self, String> {
            Self::start_with_template(sdk_versions, None)
        }

        fn start_with_template(
            sdk_versions: Vec<ProjectSdkVersion>,
            template: Option<&str>,
        ) -> Result<Self, String> {
            let uniq = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let dir = std::env::temp_dir().join(format!("open_deveco_wizard_sdk_{uniq}"));
            fs::create_dir_all(&dir).unwrap();
            let state = Arc::new(Mutex::new(MockProjectState {
                sdk_path: Some("/mock/sdk".into()),
                sdk_versions,
                ..Default::default()
            }));
            let services = install_mock_services(state.clone());
            let mut app = Headless::start(EngineConfig {
                viewport: Size::new(Points(880.0), Points(620.0)),
                ..EngineConfig::new(Root::of::<ModalsHarness>())
            })
            .map_err(|error| error.to_string())?;
            app.wait_for("__open_new_project")?;
            app.press("__open_new_project")?;
            app.wait_for("id:wizard-next")?;
            if let Some(template) = template {
                let template = format!("id:{template}");
                app.wait_for(&template)?;
                app.press(&template)?;
            }
            app.press("id:wizard-next")?;
            app.wait_for("id:wizard-compatible")?;
            Ok(Self {
                app,
                state,
                _services: services,
                dir,
            })
        }

        fn choose_directory(&mut self) -> Result<(), String> {
            self.app.on_pick_paths(vec![self.dir.clone()])?;
            self.app.press("浏览…")
        }
    }

    impl Drop for WizardHarness {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    fn wizard_defaults_compatible_sdk_to_compile_when_only_latest_is_installed()
    -> Result<(), String> {
        let _lock = MODAL_TEST_LOCK.lock().unwrap();
        let mut wizard = WizardHarness::start(vec![
            sdk_version(26, "26.0.0", true),
            sdk_version(24, "6.1.1(24)", false),
            sdk_version(23, "6.1.0(23)", false),
        ])?;
        assert!(wizard.app.screen().shows("26.0.0"));
        wizard.choose_directory()?;
        wizard.app.press("完成")?;
        let state = wizard.state.clone();
        wizard
            .app
            .wait_until("project created", Duration::from_secs(2), |_| {
                !state.lock().unwrap().created.is_empty()
            })?;
        let state = state.lock().unwrap();
        assert_eq!(state.created.len(), 1);
        assert_eq!(state.created[0].options.compile_sdk, "26.0.0");
        assert_eq!(state.created[0].options.compatible_sdk, "26.0.0");
        Ok(())
    }

    #[test]
    fn wizard_keeps_compatible_sdk_default_with_older_sdks_installed() -> Result<(), String> {
        let _lock = MODAL_TEST_LOCK.lock().unwrap();
        let mut wizard = WizardHarness::start(vec![
            sdk_version(26, "26.0.0", true),
            sdk_version(24, "6.1.1(24)", true),
            sdk_version(23, "6.1.0(23)", true),
        ])?;
        assert!(wizard.app.screen().shows("26.0.0"));
        wizard.choose_directory()?;
        wizard.app.press("完成")?;
        let state = wizard.state.clone();
        wizard
            .app
            .wait_until("project created", Duration::from_secs(2), |_| {
                !state.lock().unwrap().created.is_empty()
            })?;
        let state = state.lock().unwrap();
        assert_eq!(state.created.len(), 1);
        assert_eq!(state.created[0].options.compile_sdk, "26.0.0");
        assert_eq!(state.created[0].options.compatible_sdk, "26.0.0");
        Ok(())
    }

    #[test]
    fn wizard_keeps_manual_compatible_sdk_after_returning_to_previous_step() -> Result<(), String> {
        let _lock = MODAL_TEST_LOCK.lock().unwrap();
        let mut wizard = WizardHarness::start(vec![
            sdk_version(26, "26.0.0", true),
            sdk_version(24, "6.1.1(24)", false),
            sdk_version(23, "6.1.0(23)", false),
        ])?;
        wizard.app.press("id:wizard-compatible")?;
        wizard.app.wait_for("6.1.1(24)")?;
        wizard.app.press_key("end")?;
        wizard.app.press_key("up")?;
        wizard.app.press_key("enter")?;
        wizard.app.wait_until(
            "compatible SDK is 6.1.1(24)",
            Duration::from_secs(2),
            |screen| screen.shows("6.1.1(24)"),
        )?;
        wizard.app.press("上一步")?;
        wizard.app.wait_for("选择项目模板")?;
        wizard.app.press("下一步")?;
        wizard.app.wait_for("id:wizard-compatible")?;
        assert!(wizard.app.screen().shows("6.1.1(24)"));
        wizard.choose_directory()?;
        wizard.app.press("完成")?;
        let state = wizard.state.clone();
        wizard
            .app
            .wait_until("project created", Duration::from_secs(2), |_| {
                !state.lock().unwrap().created.is_empty()
            })?;
        let state = state.lock().unwrap();
        assert_eq!(state.created.len(), 1);
        assert_eq!(state.created[0].options.compile_sdk, "26.0.0");
        assert_eq!(state.created[0].options.compatible_sdk, "6.1.1(24)");
        Ok(())
    }

    fn open_native_cpp_wizard(app: &mut Headless) -> Result<(), String> {
        app.press("__open_new_project")?;
        app.wait_for("id:native_cpp")?;
        app.press("id:native_cpp")?;
        app.press("id:wizard-next")?;
        app.wait_for("id:wizard-cpp-std")?;
        Ok(())
    }

    #[test]
    fn native_cpp_wizard_defaults_to_toolchain_standard_and_keeps_it_on_reopen()
    -> Result<(), String> {
        let _lock = MODAL_TEST_LOCK.lock().unwrap();
        let state = Arc::new(Mutex::new(MockProjectState::default()));
        let _restore = install_mock_services(state.clone());
        let uniq = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("open_deveco_native_default_{uniq}"));
        fs::create_dir_all(&dir).unwrap();
        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(Points(1150.), Points(800.)),
            ..EngineConfig::new(Root::of::<ModalsHarness>())
        })
        .unwrap();
        app.wait_for("__open_new_project")?;
        open_native_cpp_wizard(&mut app)?;
        app.wait_until(
            "toolchain default selected",
            Duration::from_secs(2),
            |screen| {
                screen
                    .accessibility(Some("id:wizard-cpp-std"))
                    .ok()
                    .flatten()
                    .and_then(|node| node.label)
                    .as_deref()
                    == Some("工具链默认值")
            },
        )?;

        app.press_key("escape")?;
        app.wait_for_gone("id:wizard-cpp-std", Duration::from_secs(1))?;
        open_native_cpp_wizard(&mut app)?;
        app.wait_until(
            "toolchain default restored",
            Duration::from_secs(2),
            |screen| {
                screen
                    .accessibility(Some("id:wizard-cpp-std"))
                    .ok()
                    .flatten()
                    .and_then(|node| node.label)
                    .as_deref()
                    == Some("工具链默认值")
            },
        )?;

        app.on_pick_paths(vec![dir.clone()])?;
        app.press("浏览…")?;
        app.press("完成")?;
        let state_clone = state.clone();
        app.wait_until("project created", Duration::from_secs(2), |_| {
            !state_clone.lock().unwrap().created.is_empty()
        })?;
        {
            let created = state.lock().unwrap();
            assert_eq!(created.created.len(), 1);
            assert_eq!(created.created[0].template, ProjectTemplateKind::NativeCpp);
            assert_eq!(
                created.created[0].options.cpp_std,
                open_deveco_core::ProjectOptions::CPP_STANDARD_DEFAULT
            );
        }
        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn native_cpp_wizard_keeps_explicit_standard_across_steps() -> Result<(), String> {
        let _lock = MODAL_TEST_LOCK.lock().unwrap();
        let state = Arc::new(Mutex::new(MockProjectState::default()));
        let _restore = install_mock_services(state.clone());
        let uniq = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("open_deveco_native_explicit_{uniq}"));
        fs::create_dir_all(&dir).unwrap();
        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(Points(1150.), Points(800.)),
            ..EngineConfig::new(Root::of::<ModalsHarness>())
        })
        .unwrap();
        app.wait_for("__open_new_project")?;
        open_native_cpp_wizard(&mut app)?;
        app.press("id:wizard-cpp-std")?;
        app.wait_for("C++20")?;
        app.press("C++20")?;
        app.wait_until(
            "explicit standard selected",
            Duration::from_secs(2),
            |screen| {
                screen
                    .accessibility(Some("id:wizard-cpp-std"))
                    .ok()
                    .flatten()
                    .and_then(|node| node.label)
                    .as_deref()
                    == Some("C++20")
            },
        )?;

        app.press("上一步")?;
        app.wait_for("选择项目模板")?;
        app.press("id:wizard-next")?;
        app.wait_for("id:wizard-cpp-std")?;
        app.wait_until(
            "explicit standard preserved",
            Duration::from_secs(2),
            |screen| {
                screen
                    .accessibility(Some("id:wizard-cpp-std"))
                    .ok()
                    .flatten()
                    .and_then(|node| node.label)
                    .as_deref()
                    == Some("C++20")
            },
        )?;

        app.on_pick_paths(vec![dir.clone()])?;
        app.press("浏览…")?;
        app.press("完成")?;
        let state_clone = state.clone();
        app.wait_until("project created", Duration::from_secs(2), |_| {
            !state_clone.lock().unwrap().created.is_empty()
        })?;
        {
            let created = state.lock().unwrap();
            assert_eq!(created.created.len(), 1);
            assert_eq!(created.created[0].template, ProjectTemplateKind::NativeCpp);
            assert_eq!(created.created[0].options.cpp_std, 20);
        }
        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn native_cpp_standard_sits_by_devices_and_advanced_stays_collapsible() -> Result<(), String> {
        let _lock = MODAL_TEST_LOCK.lock().unwrap();
        let mut wizard = WizardHarness::start_with_template(
            vec![
                sdk_version(26, "26.0.0", true),
                sdk_version(24, "6.1.1(24)", true),
            ],
            Some("native_cpp"),
        )?;
        wizard.app.wait_for("id:wizard-cpp-std")?;
        assert!(wizard.app.screen().shows("C++ 标准"));
        assert!(wizard.app.screen().shows("工具链默认值"));
        let device = wizard
            .app
            .screen()
            .layout("id:wizard-device")?
            .unwrap()
            .bounds;
        let cpp = wizard
            .app
            .screen()
            .layout("id:wizard-cpp-std")?
            .unwrap()
            .bounds;
        let advanced = wizard
            .app
            .screen()
            .layout("id:wizard-advanced")?
            .unwrap()
            .bounds;
        assert!(
            cpp.origin.y >= device.bottom(),
            "C++ standard should sit below device types: {cpp:?} {device:?}"
        );
        assert!(
            advanced.origin.y >= cpp.bottom(),
            "advanced options should follow C++ standard: {advanced:?} {cpp:?}"
        );
        assert!(
            wizard.app.screen().layout("id:wizard-compile")?.is_none(),
            "generic advanced options should start collapsed"
        );

        wizard.app.press("id:wizard-advanced")?;
        wizard.app.wait_for("id:wizard-compile")?;
        assert_eq!(wizard.app.screen().count("id:wizard-cpp-std")?, 1);
        assert!(wizard.app.screen().layout("id:wizard-cpp-std")?.is_some());

        wizard.app.press("id:wizard-advanced")?;
        wizard
            .app
            .wait_for_gone("id:wizard-compile", Duration::from_secs(1))?;
        assert_eq!(wizard.app.screen().count("id:wizard-cpp-std")?, 1);
        Ok(())
    }

    #[test]
    fn native_cpp_standard_survives_navigation_and_sdk_changes() -> Result<(), String> {
        let _lock = MODAL_TEST_LOCK.lock().unwrap();
        let mut wizard = WizardHarness::start_with_template(
            vec![
                sdk_version(26, "26.0.0", true),
                sdk_version(24, "6.1.1(24)", true),
            ],
            Some("native_cpp"),
        )?;
        wizard.app.press("id:wizard-cpp-std")?;
        wizard.app.wait_for("C++14")?;
        wizard.app.press("C++14")?;
        wizard
            .app
            .wait_until("C++14 selected", Duration::from_secs(2), |screen| {
                screen.shows("C++14") && !screen.shows("C++20")
            })?;

        wizard.app.press("id:wizard-advanced")?;
        wizard.app.wait_for("id:wizard-compile")?;
        wizard.app.press("id:wizard-compile")?;
        wizard.app.wait_for("6.1.1(24)")?;
        wizard.app.press("6.1.1(24)")?;
        wizard
            .app
            .wait_until("compile SDK changed", Duration::from_secs(2), |screen| {
                screen.shows("6.1.1(24)") && !screen.shows("26.0.0")
            })?;
        assert!(wizard.app.screen().shows("C++14"));

        wizard.app.press("上一步")?;
        wizard.app.wait_for("选择项目模板")?;
        wizard.app.press("下一步")?;
        wizard.app.wait_for("id:wizard-cpp-std")?;
        assert!(wizard.app.screen().shows("C++ 标准"));
        assert!(wizard.app.screen().shows("C++14"));
        assert!(
            wizard.app.screen().layout("id:wizard-compile")?.is_none(),
            "generic advanced options should stay collapsed after navigation"
        );

        wizard.choose_directory()?;
        wizard.app.press("完成")?;
        let state = wizard.state.clone();
        wizard
            .app
            .wait_until("project created", Duration::from_secs(2), |_| {
                !state.lock().unwrap().created.is_empty()
            })?;
        let state = state.lock().unwrap();
        assert_eq!(state.created.len(), 1);
        assert_eq!(state.created[0].options.cpp_std, 14);
        assert_eq!(state.created[0].options.compile_sdk, "6.1.1(24)");
        Ok(())
    }

    #[test]
    fn history_restore_preserves_unsaved_text_and_stays_open_on_backup_error() -> Result<(), String>
    {
        let _lock = MODAL_TEST_LOCK.lock().unwrap();
        let state = Arc::new(Mutex::new(MockProjectState {
            history_entries: vec![LocalHistoryEntry {
                id: 1,
                file_path: "active.ets".to_owned(),
                timestamp_ms: 1_700_000_000_000,
                label: Some("v1".to_owned()),
                byte_len: 12,
                content: "old snapshot".to_owned(),
            }],
            fail_history_backup: true,
            disk_content: "disk".to_owned(),
            ..Default::default()
        }));
        let _restore = install_mock_services(state.clone());

        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(Points(880.0), Points(620.0)),
            ..EngineConfig::new(Root::of::<ModalsHarness>())
        })
        .expect("headless diff modals should start");

        app.wait_for("__open_local_history")?;
        app.press("__open_local_history")?;
        app.wait_for("id:history-diff")?;
        app.press("id:history-revert-version")?;
        app.wait_for("id:history-confirm")?;
        app.press("id:history-confirm")?;
        app.wait_for("process failed: backup rejected")?;
        {
            let mut project = state.lock().unwrap();
            assert_eq!(project.disk_content, "disk");
            assert_eq!(project.history_entries.len(), 1);
            project.fail_history_backup = false;
        }
        app.press("id:history-confirm")?;
        app.wait_for_gone("id:history-revert-version", Duration::from_secs(2))?;
        let project = state.lock().unwrap();
        assert_eq!(project.history_entries[0].content, "abc");
        assert_eq!(project.history_entries[0].file_path, "active.ets");
        assert_eq!(project.disk_content, "old snapshot");

        Ok(())
    }

    #[component]
    fn HistoryRescanHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::ZhCn);
        store::seed_plugin_editor();
        view()
            .w_full()
            .h_full()
            .child(
                view()
                    .flex_col()
                    .children(["insert", "remove", "delete"].map(|action| {
                        button()
                            .on_press(move || {
                                let before: &[&str] = if action == "remove" {
                                    &["A.ets", "B.ets", "C.ets"]
                                } else {
                                    &["B.ets", "C.ets"]
                                };
                                store::seed_history_listing(before);
                                store::open_local_history_stub(
                                    usize::from(action == "remove"),
                                    "show_history",
                                );
                                // Model a watcher refresh after the modal captured its target.
                                store::seed_history_listing(match action {
                                    "insert" => &["A.ets", "B.ets", "C.ets"],
                                    "remove" => &["B.ets", "C.ets"],
                                    _ => &["C.ets"],
                                });
                            })
                            .child(text(action))
                    })),
            )
            .child(local_history_modal())
    }

    #[test]
    fn history_revalidates_the_displayed_path_after_rescans() -> Result<(), String> {
        let _lock = MODAL_TEST_LOCK.lock().unwrap();
        for action in ["insert", "remove", "delete"] {
            let state = Arc::new(Mutex::new(MockProjectState {
                history_entries: vec![LocalHistoryEntry {
                    id: 1,
                    file_path: "B.ets".into(),
                    timestamp_ms: 1_700_000_000_000,
                    label: None,
                    byte_len: 3,
                    content: "old".into(),
                }],
                disk_content: "disk".into(),
                ..Default::default()
            }));
            let _restore = install_mock_services(state.clone());
            let mut app = Headless::start(EngineConfig {
                viewport: Size::new(Points(880.0), Points(620.0)),
                ..EngineConfig::new(Root::of::<HistoryRescanHarness>())
            })
            .unwrap();
            app.wait_for(action)?;
            app.press(action)?;
            app.wait_for("id:history-diff")?;
            app.press("id:history-revert-version")?;
            app.wait_for("id:history-confirm")?;
            app.press("id:history-confirm")?;
            if action == "delete" {
                app.wait_for("id:history-error")?;
                app.wait_for("id:history-confirm")?;
                let s = state.lock().unwrap();
                assert!(s.restored_paths.is_empty());
                assert_eq!(s.disk_content, "disk");
            } else {
                app.wait_for_gone("id:history-confirm", Duration::from_secs(2))?;
                let s = state.lock().unwrap();
                assert_eq!(s.restored_paths.len(), 1);
                assert!(s.restored_paths[0].ends_with("B.ets"));
                assert_eq!(s.disk_content, "old");
            }
        }
        Ok(())
    }

    #[test]
    fn root_history_loads_only_selected_bodies_and_requires_confirmation() -> Result<(), String> {
        let _lock = MODAL_TEST_LOCK.lock().unwrap();
        let state = Arc::new(Mutex::new(MockProjectState {
            history_entries: (1..=2)
                .map(|id| LocalHistoryEntry {
                    id,
                    file_path: format!("src/{id}.ets"),
                    timestamp_ms: 1_700_000_000_000,
                    label: None,
                    byte_len: 4,
                    content: format!("v{id}"),
                })
                .collect(),
            ..Default::default()
        }));
        let _restore = install_mock_services(state.clone());
        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(Points(1080.), Points(730.)),
            ..EngineConfig::new(Root::of::<ModalsHarness>())
        })
        .unwrap();
        app.wait_for("__open_root_history")?;
        app.press("__open_root_history")?;
        app.wait_for("id:history-diff")?;
        assert_eq!(state.lock().unwrap().fetched, [1]);
        app.press("id:history-collapse")?;
        app.wait_for_gone("id:history-change-2", Duration::from_secs(1))?;
        app.press("id:history-expand")?;
        app.wait_for("id:history-change-2")?;
        app.press("id:history-change-2")?;
        app.wait_for("id:history-diff")?;
        assert_eq!(state.lock().unwrap().fetched, [1, 2]);
        app.press("id:history-revert-change")?;
        app.wait_for("id:history-confirm")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:history-confirm", Duration::from_secs(1))?;
        assert!(state.lock().unwrap().restored.is_empty());
        app.press("id:history-retention")?;
        app.wait_for("id:history-input")?;
        app.clear("id:history-input")?;
        app.type_text("id:history-input", "0")?;
        assert!(!app.screen().enabled("id:history-confirm")?);
        app.clear("id:history-input")?;
        app.type_text("id:history-input", "30")?;
        app.press("id:history-confirm")?;
        app.wait_for_gone("id:history-confirm", Duration::from_secs(2))?;
        app.wait_for("id:history-diff")?;
        assert_eq!(state.lock().unwrap().days, Some(30));
        app.press("id:history-revert-change")?;
        app.wait_for("id:history-confirm")?;
        app.press("id:history-confirm")?;
        app.wait_for_gone("id:history-revert-version", Duration::from_secs(2))?;
        assert_eq!(state.lock().unwrap().restored, [1, 2]);
        Ok(())
    }

    #[test]
    fn history_moves_between_separate_differences_and_stops_at_edges() -> Result<(), String> {
        let _lock = MODAL_TEST_LOCK.lock().unwrap();
        let middle = (0..30).map(|n| format!("same {n}\n")).collect::<String>();
        let old = format!("old start\n{middle}old end\n");
        let state = Arc::new(Mutex::new(MockProjectState {
            history_entries: vec![LocalHistoryEntry {
                id: 1,
                file_path: "src/a.ets".into(),
                timestamp_ms: 1_700_000_000_000,
                label: None,
                byte_len: old.len(),
                content: old,
            }],
            disk_content: format!("new start\n{middle}new end\n"),
            ..Default::default()
        }));
        let _restore = install_mock_services(state);
        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(Points(1080.), Points(730.)),
            ..EngineConfig::new(Root::of::<ModalsHarness>())
        })
        .unwrap();
        app.wait_for("__open_root_history")?;
        app.press("__open_root_history")?;
        app.wait_for("1 / 2")?;
        assert!(!app.screen().enabled("id:history-previous")?);
        app.press("id:history-next")?;
        app.wait_for("2 / 2")?;
        assert!(!app.screen().enabled("id:history-next")?);
        app.press("id:history-previous")?;
        app.wait_for("1 / 2")
    }

    #[test]
    fn history_reviews_keep_selection_and_do_not_write_until_confirmed() -> Result<(), String> {
        let _lock = MODAL_TEST_LOCK.lock().unwrap();
        let state = Arc::new(Mutex::new(MockProjectState {
            history_entries: (1..=2)
                .map(|id| LocalHistoryEntry {
                    id,
                    file_path: format!("src/{id}.ets"),
                    timestamp_ms: 1_700_000_000_000,
                    label: None,
                    byte_len: 4,
                    content: format!("v{id}"),
                })
                .collect(),
            ..Default::default()
        }));
        let _restore = install_mock_services(state.clone());
        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(Points(1080.), Points(730.)),
            ..EngineConfig::new(Root::of::<ModalsHarness>())
        })
        .unwrap();
        app.wait_for("__open_root_history")?;
        app.press("__open_root_history")?;
        app.wait_for("id:history-diff")?;
        assert!(!app.screen().enabled("id:history-next")?);
        app.press("id:history-rollback")?;
        app.wait_for("id:history-review-diff")?;
        app.wait_for("id:history-review-1")?;
        app.press("id:history-review-1")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:history-review-commit", Duration::from_secs(2))?;
        assert!(state.lock().unwrap().restored.is_empty());
        app.press("id:history-patch")?;
        app.wait_for("id:history-review-commit")?;
        app.on_pick_save_path(None)?;
        app.press("id:history-review-commit")?;
        app.wait_for("id:history-review-diff")?;
        assert!(state.lock().unwrap().patches.is_empty());
        let path = std::env::temp_dir().join("review.patch");
        app.on_pick_save_path(Some(path.clone()))?;
        app.press("id:history-review-commit")?;
        app.wait_for_gone("id:history-review-commit", Duration::from_secs(2))?;
        assert_eq!(state.lock().unwrap().patches, [(path, false)]);
        assert!(state.lock().unwrap().restored.is_empty());
        app.press("id:history-rollback")?;
        app.wait_for("id:history-review-commit")?;
        app.press("id:history-review-commit")?;
        app.wait_for_gone("id:history-revert-version", Duration::from_secs(2))?;
        assert_eq!(state.lock().unwrap().restored, [1, 2]);
        Ok(())
    }

    #[component]
    fn HistoryTreeHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        store::seed_sample_workspace_tree();
        view()
            .size_full()
            .flex_row()
            .child(crate::panels::left_explorer_panel())
            .child(local_history_modal())
    }

    #[test]
    fn root_and_directory_expose_the_real_history_menu_and_label_child() -> Result<(), String> {
        let _lock = MODAL_TEST_LOCK.lock().unwrap();
        let _restore = install_mock_services(Arc::new(Mutex::new(MockProjectState::default())));
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<HistoryTreeHarness>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(px(1160.), px(730.));
        let mut app = Headless::start(config).unwrap();
        let source = "id:project-node:entry/src";
        app.wait_for(source)?;
        app.right_click(source)?;
        app.hover("Local History")?;
        app.wait_for("Show History...")?;
        app.press("Show History...")?;
        app.wait_for("Local History: src")?;
        app.press("id:history-label")?;
        app.wait_for("id:history-input")?;
        assert!(!app.screen().enabled("id:history-confirm")?);
        app.type_text("id:history-input", "before")?;
        assert!(app.screen().enabled("id:history-confirm")?);
        app.press_key("escape")?;
        app.wait_for_gone("id:history-input", Duration::from_secs(1))?;
        app.wait_for("Local History: src")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:history-search", Duration::from_secs(1))?;
        app.right_click("id:project-node:")?;
        app.hover("Local History")?;
        app.wait_for("Put Label...")?;
        app.press("Put Label...")?;
        app.wait_for("id:history-input")?;
        app.press("id:history-cancel")?;
        app.wait_for_gone("id:history-input", Duration::from_secs(1))
    }
}
