//! 核心功能模态弹窗：新建项目、克隆 Git 仓库、本地历史记录对比恢复。

use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use nsh_base::{DiffLayout, diff_view, theme};
use nsh_core::LineHeight;
use nsh_core::file_dialog::OpenDialog;
use nsh_core::prelude::*;
use open_deveco_core::{LocalHistoryEntry, NewProjectConfig, ProjectTemplateKind};

use crate::controls::{
    badge_pill, button, empty_state_card, icon_button, lucide_icon, modal_backdrop, modal_shell,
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
    on_select: fn(DiffLayout),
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
    let narrow = signal(false);
    view()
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
                .style_when(move || narrow.get(), |s| s.w_full().flex_none())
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

// ── 3. 本地历史记录弹窗 ──────────────────────────────────────────────────────

#[derive(Clone)]
struct LocalHistoryModalState {
    loaded_key: Option<(usize, String)>,
    file_idx: usize,
    rel_path: String,
    language: Option<SharedString>,
    current_content: String,
    entries: Vec<LocalHistoryEntry>,
    selected_id: Option<i64>,
    label_draft: String,
    loaded: bool,
    diff_layout: DiffLayout,
    error: Option<SharedString>,
}

impl Default for LocalHistoryModalState {
    fn default() -> Self {
        Self {
            loaded_key: None,
            file_idx: 0,
            rel_path: String::new(),
            language: None,
            current_content: String::new(),
            entries: Vec::new(),
            selected_id: None,
            label_draft: String::new(),
            loaded: false,
            diff_layout: DiffLayout::Split,
            error: None,
        }
    }
}

fn local_history_state() -> Signal<LocalHistoryModalState> {
    crate::projects::local::<LocalHistoryModalState>()
}

fn load_local_history_for(idx: usize, action: String) {
    let services = app_services();
    let root = store::current_project_root();
    local_history_state().update(|s| s.loaded = false);
    let Some((full_path, rel_path, language, current_content)) = store::file_info_at(idx) else {
        local_history_state().update(|s| {
            s.loaded_key = Some((idx, action));
            s.file_idx = idx;
            s.rel_path.clear();
            s.language = None;
            s.current_content.clear();
            s.entries.clear();
            s.selected_id = None;
            s.error = Some(nsh_core::t!("failures.file_info").into());
        });
        return;
    };

    match services.project.list_local_history(&root, &rel_path) {
        Ok(entries) => {
            let selected_id = entries.first().map(|e| e.id);
            local_history_state().update(|s| {
                s.loaded_key = Some((idx, action));
                s.file_idx = idx;
                s.rel_path = rel_path;
                s.language =
                    Some(crate::highlighter::editor_language_name(&full_path, language).into());
                s.loaded = true;
                s.current_content = current_content;
                s.entries = entries;
                s.selected_id = selected_id;
                s.label_draft.clear();
                s.error = None;
            });
        }
        Err(err) => {
            local_history_state().update(|s| {
                s.loaded_key = Some((idx, action));
                s.file_idx = idx;
                s.rel_path = rel_path;
                s.language =
                    Some(crate::highlighter::editor_language_name(&full_path, language).into());
                s.current_content = current_content;
                s.entries.clear();
                s.selected_id = None;
                s.label_draft.clear();
                s.error = Some(err.to_string().into());
            });
        }
    }
}

fn close_local_history() {
    local_history_state().update(|s| {
        s.loaded_key = None;
        s.error = None;
    });
    store::close_local_history_modal();
}

fn history_unavailable() -> bool {
    local_history_state().with(|s| !s.loaded)
}

fn save_local_history_label() {
    if history_unavailable() {
        return;
    }
    let (rel_path, current_content, label) = local_history_state().with_untracked(|s| {
        (
            s.rel_path.clone(),
            s.current_content.clone(),
            s.label_draft.trim().to_owned(),
        )
    });
    if rel_path.is_empty() {
        return;
    }
    if label.is_empty() {
        local_history_state().update(|s| {
            s.error = Some(nsh_core::t!("modals.local_history_label_placeholder").into());
        });
        return;
    }
    let services = app_services();
    let root = store::current_project_root();
    if let Err(err) =
        services
            .project
            .save_local_history(&root, &rel_path, &current_content, Some(&label))
    {
        local_history_state().update(|s| s.error = Some(err.to_string().into()));
        return;
    }
    match services.project.list_local_history(&root, &rel_path) {
        Ok(entries) => {
            let selected_id = entries.first().map(|e| e.id);
            local_history_state().update(|s| {
                s.entries = entries;
                s.selected_id = selected_id;
                s.label_draft.clear();
                s.error = None;
            });
        }
        Err(err) => {
            local_history_state().update(|s| s.error = Some(err.to_string().into()));
        }
    }
}

fn selected_history_entry() -> Option<LocalHistoryEntry> {
    local_history_state().with(|s| {
        s.selected_id
            .and_then(|id| s.entries.iter().find(|e| e.id == id))
            .or_else(|| s.entries.first())
            .cloned()
    })
}

fn restore_selected_history() {
    let (idx, rel_path) =
        local_history_state().with_untracked(|s| (s.file_idx, s.rel_path.clone()));
    let Some(entry) = untracked(selected_history_entry) else {
        return;
    };
    let tag = entry
        .label
        .clone()
        .unwrap_or_else(|| format_timestamp_ms(entry.timestamp_ms));
    let status_msg = format!(
        "{}: {rel_path} ({tag})",
        nsh_core::t!("modals.history_restore")
    );
    if history_unavailable() {
        return;
    }
    if !store::file_info_at(idx).is_some_and(|(_, path, _, _)| path == rel_path) {
        local_history_state().update(|s| s.error = Some(nsh_core::t!("failures.file_info").into()));
        return;
    }
    match store::apply_restored_file_content(idx, entry.content, status_msg) {
        Ok(()) => close_local_history(),
        Err(error) => local_history_state().update(|s| s.error = Some(error.into())),
    }
}

/// 本地历史记录时间轴与版本对比/恢复弹窗。
pub fn local_history_modal() -> impl IntoElement {
    when(
        move || store::local_history_modal().is_some(),
        || {
            effect(move || {
                if let Some((idx, action)) = store::local_history_modal() {
                    untracked(move || {
                        let needs_load = local_history_state().with_untracked(|s| {
                            s.loaded_key.as_ref() != Some(&(idx, action.clone()))
                        });
                        if needs_load {
                            load_local_history_for(idx, action);
                        }
                    });
                }
            });

            cleanup(|| {
                if let Some(sig) = crate::projects::try_local::<LocalHistoryModalState>() {
                    sig.update(|s| s.loaded_key = None);
                }
            });

            super::dismiss_on_escape(close_local_history);
            let is_put_label =
                store::local_history_modal().is_some_and(|(_, action)| action == "put_label");

            let label_input = styled_modal_input(
                move || local_history_state().with(|s| s.label_draft.clone()),
                move |val: &str| {
                    local_history_state().update(|s| {
                        s.label_draft = val.to_owned();
                        s.error = None;
                    });
                },
                move |_: &str| save_local_history_label(),
                "modals.history_label_placeholder",
            )
            .disabled(history_unavailable)
            .flex_1()
            .when(is_put_label, |el| el.auto_focus(true));

            modal_backdrop(
                tr("modals.history_title"),
                modal_shell(960.0)
                    .h(px(590.0))
                    .p_0()
                    .gap_0()
                    .overflow_hidden()
                    .child(
                        view()
                            .w_full()
                            .px_5()
                            .pt_3p5()
                            .pb_3()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .border_b_1()
                            .border_color(move || theme().border)
                            .child(
                                view()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .flex_row()
                                    .items_center()
                                    .gap_2p5()
                                    .child(
                                        view()
                                            .w(px(30.0))
                                            .h(px(30.0))
                                            .flex_shrink_0()
                                            .rounded(move || theme().radius)
                                            .bg(move || theme().muted)
                                            .border_1()
                                            .border_color(move || theme().border)
                                            .items_center()
                                            .justify_center()
                                            .child(lucide_icon(
                                                Lucide::RotateCcwClock,
                                                15.0,
                                                move || color(theme().ring),
                                            )),
                                    )
                                    .child(
                                        view()
                                            .flex_1()
                                            .min_w(px(0.0))
                                            .flex_col()
                                            .gap_0p5()
                                            .child(
                                                text(tr("modals.history_title"))
                                                    .truncate()
                                                    .text_size(px(14.5))
                                                    .line_height(LineHeight::Normal)
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(move || theme().popover_foreground),
                                            )
                                            .child(
                                                text(move || {
                                                    local_history_state()
                                                        .with(|s| s.rel_path.clone())
                                                })
                                                .truncate()
                                                .text_size(px(11.5))
                                                .line_height(LineHeight::Normal)
                                                .text_color(move || theme().muted_foreground),
                                            ),
                                    ),
                            )
                            .child(icon_button(
                                Lucide::X,
                                tr("modals.close"),
                                || false,
                                close_local_history,
                            )),
                    )
                    .child(
                        view()
                            .w_full()
                            .px_5()
                            .py_2p5()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .bg(move || theme().card)
                            .border_b_1()
                            .border_color(move || theme().border)
                            .child(label_input)
                            .child(
                                primary_icon_button(
                                    Lucide::Tag,
                                    tr("modals.history_save_label"),
                                    save_local_history_label,
                                )
                                .disabled(|| {
                                    history_unavailable()
                                        || local_history_state()
                                            .with(|s| s.label_draft.trim().is_empty())
                                }),
                            ),
                    )
                    .child(
                        when(
                            move || local_history_state().with(|s| s.entries.is_empty()),
                            || {
                                view()
                                    .flex_1()
                                    .w_full()
                                    .min_w(px(0.0))
                                    .min_h(px(0.0))
                                    .p_6()
                                    .items_center()
                                    .justify_center()
                                    .child(empty_state_card(
                                        Lucide::RotateCcwClock,
                                        tr("modals.history_empty"),
                                        move || local_history_state().with(|s| s.rel_path.clone()),
                                    ))
                            },
                        )
                        .otherwise(|| {
                            view()
                                .flex_1()
                                .w_full()
                                .min_w(px(0.0))
                                .min_h(px(0.0))
                                .flex_row()
                                .child(
                                    view()
                                        .w(px(236.0))
                                        .h_full()
                                        .min_h(px(0.0))
                                        .flex_col()
                                        .bg(move || theme().sidebar)
                                        .border_r_1()
                                        .border_color(move || theme().border)
                                        .child(scroll().flex_1().w_full().min_h(px(0.0)).child(
                                            view().w_full().p_2().flex_col().gap_1().child(each(
                                                move || {
                                                    local_history_state()
                                                        .with(|s| s.entries.clone())
                                                },
                                                |entry| entry.id,
                                                |item, _| {
                                                    let entry = item.get_untracked();
                                                    let entry_id = entry.id;
                                                    let ts_label =
                                                        format_timestamp_ms(entry.timestamp_ms);
                                                    let size_label =
                                                        format_byte_size(entry.byte_len);
                                                    let label_opt = entry.label.clone();
                                                    let selected = move || {
                                                        local_history_state().with(|s| {
                                                            s.selected_id == Some(entry_id)
                                                                || (s.selected_id.is_none()
                                                                    && s.entries
                                                                        .first()
                                                                        .is_some_and(|e| {
                                                                            e.id == entry_id
                                                                        }))
                                                        })
                                                    };
                                                    button()
                                                        .selected(selected)
                                                        .on_press(move || {
                                                            local_history_state().update(|s| {
                                                                s.selected_id = Some(entry_id);
                                                            });
                                                        })
                                                        .w_full()
                                                        .min_w(px(0.0))
                                                        .p_2()
                                                        .flex_col()
                                                        .items_start()
                                                        .gap_1()
                                                        .rounded(move || theme().radius)
                                                        .bg(move || {
                                                            if selected() {
                                                                theme().accent
                                                            } else {
                                                                theme().card
                                                            }
                                                        })
                                                        .border_1()
                                                        .border_color(move || {
                                                            if selected() {
                                                                theme().ring
                                                            } else {
                                                                theme().border
                                                            }
                                                        })
                                                        .hover(|s| s.bg(move || theme().accent))
                                                        .when_some(label_opt, |btn, lbl| {
                                                            btn.child(badge_pill(lbl, move || {
                                                                theme().ring
                                                            }))
                                                        })
                                                        .child(
                                                            view()
                                                                .w_full()
                                                                .flex_row()
                                                                .items_center()
                                                                .gap_1()
                                                                .child(lucide_icon(
                                                                    Lucide::Clock,
                                                                    11.0,
                                                                    move || {
                                                                        color(
                                                                            theme()
                                                                                .muted_foreground,
                                                                        )
                                                                    },
                                                                ))
                                                                .child(
                                                                    text(ts_label)
                                                                        .flex_1()
                                                                        .min_w(px(0.0))
                                                                        .truncate()
                                                                        .text_size(px(11.5))
                                                                        .line_height(
                                                                            LineHeight::Normal,
                                                                        )
                                                                        .text_color(move || {
                                                                            theme().foreground
                                                                        }),
                                                                ),
                                                        )
                                                        .child(
                                                            text(size_label)
                                                                .text_size(px(10.5))
                                                                .line_height(LineHeight::Normal)
                                                                .text_color(move || {
                                                                    theme().muted_foreground
                                                                }),
                                                        )
                                                },
                                            )),
                                        )),
                                )
                                .child(
                                    view()
                                        .flex_1()
                                        .h_full()
                                        .min_w(px(0.0))
                                        .min_h(px(0.0))
                                        .flex_col()
                                        .child(diff_layout_toggle_bar(
                                            move || -> SharedString {
                                                selected_history_entry()
                                                    .map(|e| {
                                                        let ts =
                                                            format_timestamp_ms(e.timestamp_ms);
                                                        match e.label {
                                                            Some(lbl) => format!("[{lbl}] {ts}"),
                                                            None => ts,
                                                        }
                                                    })
                                                    .unwrap_or_default()
                                                    .into()
                                            },
                                            || local_history_state().with(|s| s.diff_layout),
                                            |layout| {
                                                local_history_state()
                                                    .update(|s| s.diff_layout = layout);
                                            },
                                        ))
                                        .child(
                                            diff_view()
                                                .classes(crate::theme::diff_classes())
                                                .flex_1()
                                                .w_full()
                                                .h_full()
                                                .min_w(px(0.0))
                                                .min_h(px(0.0))
                                                .layout(move || {
                                                    local_history_state().with(|s| s.diff_layout)
                                                })
                                                .language(move || {
                                                    local_history_state()
                                                        .with(|s| s.language.clone())
                                                })
                                                .old_value(move || -> Option<SharedString> {
                                                    selected_history_entry()
                                                        .map(|e| SharedString::from(e.content))
                                                })
                                                .new_value(move || -> Option<SharedString> {
                                                    Some(SharedString::from(
                                                        local_history_state()
                                                            .with(|s| s.current_content.clone()),
                                                    ))
                                                }),
                                        ),
                                )
                        }),
                    )
                    .child(
                        view()
                            .w_full()
                            .px_5()
                            .py_3()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .border_t_1()
                            .border_color(move || theme().border)
                            .child(view().flex_1().min_w(px(0.0)).child(when(
                                move || local_history_state().with(|s| s.error.is_some()),
                                || {
                                    text(move || {
                                        local_history_state()
                                            .with(|s| s.error.clone())
                                            .unwrap_or_default()
                                    })
                                    .truncate()
                                    .text_size(px(12.0))
                                    .line_height(LineHeight::Normal)
                                    .text_color(move || theme().destructive)
                                },
                            )))
                            .child(
                                view()
                                    .flex_shrink_0()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .child(secondary_button(
                                        tr("modals.close"),
                                        close_local_history,
                                    ))
                                    .child(
                                        primary_icon_button(
                                            Lucide::RotateCcw,
                                            tr("modals.history_restore"),
                                            restore_selected_history,
                                        )
                                        .disabled(
                                            move || {
                                                history_unavailable()
                                                    || selected_history_entry().is_none()
                                            },
                                        ),
                                    ),
                            ),
                    ),
            )
        },
    )
}

#[cfg(test)]
mod tests {
    use open_deveco_core::LanguageId;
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
        ProjectInfo, ProjectService, ProjectTreeItem, RecentProjectRecord, ResourceEntry,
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
        cross_ready: bool,
        cross_started: Option<NewProjectConfig>,
        cross_events: Option<std::sync::mpsc::Sender<&'static str>>,
        recent: Vec<RecentProjectRecord>,
        cloned: Vec<(String, PathBuf)>,
        clone_error: Option<String>,
        fail_history_backup: bool,
        history_entries: Vec<LocalHistoryEntry>,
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
            Ok(ToolchainSettings::default())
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
        app.wait_for("恢复此版本")?;
        app.press("恢复此版本")?;
        app.wait_for("process failed: backup rejected")?;
        {
            let mut project = state.lock().unwrap();
            assert_eq!(project.disk_content, "disk");
            assert_eq!(project.history_entries.len(), 1);
            project.fail_history_backup = false;
        }
        app.press("恢复此版本")?;
        app.wait_for_gone("恢复此版本", Duration::from_secs(1))?;
        let project = state.lock().unwrap();
        assert_eq!(project.history_entries[0].content, "abc");
        assert_eq!(project.history_entries[0].file_path, "active.ets");
        assert_eq!(project.disk_content, "old snapshot");

        Ok(())
    }
}
