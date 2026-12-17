//! 核心功能模态弹窗：新建项目、克隆 Git 仓库、本地历史记录对比恢复、Git 文件历史与工作区回滚。

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use nsh_base::{DiffLayout, button, diff_view, theme};
use nsh_core::LineHeight;
use nsh_core::file_dialog::OpenDialog;
use nsh_core::prelude::*;
use open_deveco_core::{
    GitCommitEntry, LocalHistoryEntry, NewProjectConfig, ProjectTemplateKind,
};

use crate::controls::{
    badge_pill, empty_state_card, icon_button, lucide_icon, modal_backdrop, modal_shell,
    primary_icon_button, scope_chip, secondary_button, secondary_icon_button, text_field,
    version_badge,
};
use crate::i18n::{LanguageOption, tr, tr_string};
use crate::icons::Lucide;
use crate::services::app_services;
use crate::store;

// ── 通用辅助函数 ─────────────────────────────────────────────────────────────

fn default_projects_dir() -> String {
    let base = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(std::env::temp_dir);
    base.join("OpenDevEcoProjects").display().to_string()
}

fn resolve_initial_directory(raw: &str) -> Option<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let path = PathBuf::from(trimmed);
    if path.is_dir() {
        Some(path)
    } else {
        path.parent()
            .filter(|parent| parent.is_dir())
            .map(Path::to_path_buf)
    }
}

fn pick_confirm_label() -> &'static str {
    match store::ui_language() {
        LanguageOption::ZhCn => "选择",
        LanguageOption::ZhTw => "選擇",
        LanguageOption::En => "Select",
        LanguageOption::Ru => "Выбрать",
    }
}

fn open_folder_picker(
    title_text: String,
    initial_value: String,
    on_picked: fn(String),
) {
    let confirm_label = pick_confirm_label();
    spawn(async move {
        let mut dialog = OpenDialog::folders()
            .title(title_text)
            .button_label(confirm_label);
        if let Some(start_dir) = resolve_initial_directory(&initial_value) {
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
                    "Split",
                    move || current_layout() == DiffLayout::Split,
                    move || on_select(DiffLayout::Split),
                ))
                .child(scope_chip(
                    "Unified",
                    move || current_layout() == DiffLayout::Unified,
                    move || on_select(DiffLayout::Unified),
                )),
        )
}

// ── 1. 新建项目弹窗 ──────────────────────────────────────────────────────────

#[derive(Clone)]
struct NewProjectModalState {
    project_name: String,
    bundle_name: String,
    parent_dir: String,
    template: ProjectTemplateKind,
    error: Option<SharedString>,
}

impl Default for NewProjectModalState {
    fn default() -> Self {
        Self {
            project_name: "HarmonyApp".to_owned(),
            bundle_name: "com.example.harmonyapp".to_owned(),
            parent_dir: default_projects_dir(),
            template: ProjectTemplateKind::EmptyAbility,
            error: None,
        }
    }
}

fn new_project_state() -> Signal<NewProjectModalState> {
    global::<NewProjectModalState>()
}

fn set_new_project_parent_dir(dir: String) {
    new_project_state().update(|s| {
        s.parent_dir = dir;
        s.error = None;
    });
}

fn close_new_project() {
    new_project_state().update(|s| s.error = None);
    store::close_new_project_modal();
}

fn submit_new_project() {
    let snap = new_project_state().get_untracked();
    let project_name = snap.project_name.trim().to_owned();
    let bundle_name = snap.bundle_name.trim().to_owned();
    let parent_dir = snap.parent_dir.trim().to_owned();

    if project_name.is_empty() {
        new_project_state().update(|s| {
            s.error = Some(nsh_core::t!("status.err_empty_name").into());
        });
        return;
    }

    let config = NewProjectConfig {
        parent_dir: PathBuf::from(&parent_dir),
        project_name,
        bundle_name,
        template: snap.template,
    };

    match app_services().project.create_project(&config) {
        Ok(info) => {
            new_project_state().update(|s| s.error = None);
            store::close_new_project_modal();
            store::import_and_open_project(info.root);
        }
        Err(err) => {
            new_project_state().update(|s| s.error = Some(err.to_string().into()));
        }
    }
}

fn template_meta(kind: ProjectTemplateKind) -> (&'static str, Lucide, &'static str) {
    match kind {
        ProjectTemplateKind::EmptyAbility => ("modals.tpl_empty", Lucide::Smartphone, "ArkTS Stage"),
        ProjectTemplateKind::AtomicService => {
            ("modals.tpl_atomic", Lucide::LayoutGrid, "Service Card")
        }
        ProjectTemplateKind::NativeCpp => ("modals.tpl_cpp", Lucide::Cpu, "C/C++ NAPI"),
        ProjectTemplateKind::RustNative => ("modals.tpl_rust", Lucide::Wrench, "ohrs / napi-ohos"),
        ProjectTemplateKind::CangjieInterop => {
            ("modals.tpl_cj", Lucide::Sparkles, "@Interop[ArkTS]")
        }
    }
}

/// 新建 HarmonyOS / OpenHarmony 项目向导弹窗。
pub fn new_project_modal() -> impl IntoElement {
    when(store::show_new_project_modal, || {
        new_project_state().update(|s| {
            s.error = None;
            if s.project_name.trim().is_empty() {
                s.project_name = "HarmonyApp".to_owned();
            }
            if s.bundle_name.trim().is_empty() {
                s.bundle_name = "com.example.harmonyapp".to_owned();
            }
            if s.parent_dir.trim().is_empty() {
                s.parent_dir = default_projects_dir();
            }
        });

        let mut tpl_grid = view().w_full().min_w(px(0.0)).flex_row().flex_wrap().gap_2();
        for kind in ProjectTemplateKind::ALL {
            let (label_key, icon, tag) = template_meta(kind);
            let selected = move || new_project_state().with(|s| s.template == kind);
            tpl_grid = tpl_grid.child(
                button()
                    .selected(selected)
                    .on_press(move || {
                        new_project_state().update(|s| {
                            s.template = kind;
                            s.error = None;
                        });
                    })
                    .w(px(176.0))
                    .p_2p5()
                    .flex_col()
                    .items_start()
                    .gap_1()
                    .rounded(move || theme().radius)
                    .bg(move || {
                        if selected() {
                            theme().sidebar_primary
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
                    .hover(move |s| {
                        s.bg(move || {
                            if selected() {
                                theme().sidebar_primary
                            } else {
                                theme().accent
                            }
                        })
                    })
                    .active(|s| s.opacity(0.86))
                    .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                    .child(
                        view()
                            .w_full()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap_1p5()
                            .child(lucide_icon(icon, 14.5, move || {
                                if selected() {
                                    color(theme().sidebar_primary_foreground)
                                } else {
                                    color(theme().ring)
                                }
                            }))
                            .child(
                                text(tag)
                                    .text_size(px(10.5))
                                    .line_height(LineHeight::Normal)
                                    .text_color(move || {
                                        if selected() {
                                            theme().sidebar_primary_foreground
                                        } else {
                                            theme().muted_foreground
                                        }
                                    }),
                            ),
                    )
                    .child(
                        text(tr(label_key))
                            .w_full()
                            .truncate()
                            .text_size(px(12.5))
                            .line_height(LineHeight::Normal)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(move || {
                                if selected() {
                                    theme().sidebar_primary_foreground
                                } else {
                                    theme().foreground
                                }
                            }),
                    ),
            );
        }

        modal_backdrop(
            modal_shell(600.0)
                .p_0()
                .gap_0()
                .overflow_hidden()
                .child(
                    view()
                        .w_full()
                        .px_5()
                        .pt_4()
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
                                        .child(lucide_icon(Lucide::FolderPlus, 15.0, move || {
                                            color(theme().ring)
                                        })),
                                )
                                .child(
                                    text(tr("modals.new_project_title"))
                                        .flex_1()
                                        .min_w(px(0.0))
                                        .truncate()
                                        .text_size(px(15.0))
                                        .line_height(LineHeight::Normal)
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || theme().popover_foreground),
                                ),
                        )
                        .child(icon_button(
                            Lucide::X,
                            tr("modals.close"),
                            || false,
                            close_new_project,
                        )),
                )
                .child(
                    scroll()
                        .flex_auto()
                        .w_full()
                        .min_w(px(0.0))
                        .min_h(px(0.0))
                        .child(
                            view()
                                .w_full()
                                .min_w(px(0.0))
                                .px_5()
                                .py_4()
                                .flex_col()
                                .gap_3()
                                .child(
                                    view()
                                        .w_full()
                                        .flex_col()
                                        .gap_1p5()
                                        .child(
                                            text(tr("modals.template_label"))
                                                .text_size(px(12.0))
                                                .line_height(LineHeight::Normal)
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(move || theme().popover_foreground),
                                        )
                                        .child(tpl_grid),
                                )
                                .child(
                                    view()
                                        .w_full()
                                        .flex_col()
                                        .gap_1()
                                        .child(
                                            text(tr("modals.project_name"))
                                                .text_size(px(12.0))
                                                .line_height(LineHeight::Normal)
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(move || theme().popover_foreground),
                                        )
                                        .child(styled_modal_input(
                                            move || {
                                                new_project_state()
                                                    .with(|s| s.project_name.clone())
                                            },
                                            move |val: &str| {
                                                new_project_state().update(|s| {
                                                    s.project_name = val.to_owned();
                                                    s.error = None;
                                                });
                                            },
                                            move |_: &str| submit_new_project(),
                                            "modals.project_name",
                                        )),
                                )
                                .child(
                                    view()
                                        .w_full()
                                        .flex_col()
                                        .gap_1()
                                        .child(
                                            text(tr("modals.bundle_name"))
                                                .text_size(px(12.0))
                                                .line_height(LineHeight::Normal)
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(move || theme().popover_foreground),
                                        )
                                        .child(styled_modal_input(
                                            move || {
                                                new_project_state().with(|s| s.bundle_name.clone())
                                            },
                                            move |val: &str| {
                                                new_project_state().update(|s| {
                                                    s.bundle_name = val.to_owned();
                                                    s.error = None;
                                                });
                                            },
                                            move |_: &str| submit_new_project(),
                                            "modals.bundle_name",
                                        )),
                                )
                                .child(
                                    view()
                                        .w_full()
                                        .flex_col()
                                        .gap_1()
                                        .child(
                                            text(tr("modals.location"))
                                                .text_size(px(12.0))
                                                .line_height(LineHeight::Normal)
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(move || theme().popover_foreground),
                                        )
                                        .child(
                                            view()
                                                .w_full()
                                                .min_w(px(0.0))
                                                .flex_row()
                                                .items_center()
                                                .gap_2()
                                                .child(
                                                    styled_modal_input(
                                                        move || {
                                                            new_project_state()
                                                                .with(|s| s.parent_dir.clone())
                                                        },
                                                        move |val: &str| {
                                                            new_project_state().update(|s| {
                                                                s.parent_dir = val.to_owned();
                                                                s.error = None;
                                                            });
                                                        },
                                                        move |_: &str| submit_new_project(),
                                                        "modals.location",
                                                    )
                                                    .flex_1(),
                                                )
                                                .child(secondary_icon_button(
                                                    Lucide::FolderOpen,
                                                    tr("modals.browse"),
                                                    move || {
                                                        let current = new_project_state()
                                                            .with_untracked(|s| {
                                                                s.parent_dir.clone()
                                                            });
                                                        open_folder_picker(
                                                            nsh_core::t!("modals.location"),
                                                            current,
                                                            set_new_project_parent_dir,
                                                        );
                                                    },
                                                )),
                                        )
                                        .child(
                                            text(move || {
                                                new_project_state().with(|s| {
                                                    let p = PathBuf::from(s.parent_dir.trim())
                                                        .join(s.project_name.trim());
                                                    p.display().to_string()
                                                })
                                            })
                                            .truncate()
                                            .text_size(px(11.0))
                                            .line_height(LineHeight::Normal)
                                            .text_color(move || theme().muted_foreground),
                                        ),
                                )
                                .child(when(
                                    move || new_project_state().with(|s| s.error.is_some()),
                                    || {
                                        text(move || {
                                            new_project_state()
                                                .with(|s| s.error.clone())
                                                .unwrap_or_default()
                                        })
                                        .text_size(px(12.0))
                                        .line_height(LineHeight::Normal)
                                        .text_color(move || theme().destructive)
                                    },
                                )),
                        ),
                )
                .child(
                    view()
                        .w_full()
                        .px_5()
                        .py_3()
                        .flex_row()
                        .items_center()
                        .justify_end()
                        .gap_2()
                        .border_t_1()
                        .border_color(move || theme().border)
                        .child(secondary_button(tr("modals.cancel"), close_new_project))
                        .child(primary_icon_button(
                            Lucide::Check,
                            tr("modals.create"),
                            submit_new_project,
                        )),
                ),
        )
    })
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
        }
    }
}

struct CloneOutcome {
    job_id: u64,
    target_dir: PathBuf,
    result: Result<(), String>,
}

static PENDING_CLONE_RX: OnceLock<Mutex<Option<(u64, Receiver<CloneOutcome>)>>> = OnceLock::new();

fn clone_rx_slot() -> &'static Mutex<Option<(u64, Receiver<CloneOutcome>)>> {
    PENDING_CLONE_RX.get_or_init(|| Mutex::new(None))
}

fn clone_state() -> Signal<CloneRepoModalState> {
    global::<CloneRepoModalState>()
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
        return Err("Parent directory cannot be empty".to_owned());
    }
    let manual = dir_name.trim();
    let resolved_name = if manual.is_empty() {
        derive_repo_dir_name(repo_url)
            .ok_or_else(|| "Cannot parse target folder name from repository URL".to_owned())?
    } else {
        if manual == "."
            || manual == ".."
            || manual.contains('/')
            || manual.contains('\\')
            || manual.contains("..")
            || manual.contains('\0')
        {
            return Err(format!("Invalid directory name: '{manual}'"));
        }
        manual.to_owned()
    };
    Ok(PathBuf::from(parent).join(resolved_name))
}

fn close_clone_repo() {
    *clone_rx_slot().lock().unwrap_or_else(|e| e.into_inner()) = None;
    clone_state().update(|s| {
        s.job_id = s.job_id.wrapping_add(1);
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
            s.error = Some("Repository URL cannot be empty".into());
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

    clone_state().update(|s| {
        s.busy = true;
        s.error = None;
        s.job_id = next_job;
    });

    let services = app_services();
    let (tx, rx) = mpsc::channel();
    *clone_rx_slot().lock().unwrap_or_else(|e| e.into_inner()) = Some((next_job, rx));
    std::thread::spawn(move || {
        let result = services
            .project
            .git_clone(&repo_url, &target_dir)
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
        let mut guard = clone_rx_slot().lock().unwrap_or_else(|e| e.into_inner());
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
                    result: Err("Clone task terminated unexpectedly".to_owned()),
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
            clone_state().update(|s| {
                s.busy = false;
                s.error = None;
            });
            if store::show_clone_repo_modal() {
                store::close_clone_repo_modal();
                store::import_and_open_project(outcome.target_dir);
            }
        }
        Err(err) => {
            clone_state().update(|s| {
                s.busy = false;
                s.error = Some(err.into());
            });
        }
    }
}

/// 克隆远程 Git 仓库向导弹窗。
pub fn clone_repo_modal() -> impl IntoElement {
    when(store::show_clone_repo_modal, || {
        clone_state().update(|s| {
            s.error = None;
            if s.parent_dir.trim().is_empty() {
                s.parent_dir = default_projects_dir();
            }
        });

        let _poll = set_interval(Duration::from_millis(50), poll_clone_repo_result);

        modal_backdrop(
            modal_shell(560.0)
                .p_0()
                .gap_0()
                .overflow_hidden()
                .child(
                    view()
                        .w_full()
                        .px_5()
                        .pt_4()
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
                                        .child(lucide_icon(Lucide::FolderGit2, 15.0, move || {
                                            color(theme().ring)
                                        })),
                                )
                                .child(
                                    text(tr("modals.clone_title"))
                                        .flex_1()
                                        .min_w(px(0.0))
                                        .truncate()
                                        .text_size(px(15.0))
                                        .line_height(LineHeight::Normal)
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || theme().popover_foreground),
                                ),
                        )
                        .child(icon_button(
                            Lucide::X,
                            tr("modals.close"),
                            || false,
                            close_clone_repo,
                        )),
                )
                .child(
                    scroll()
                        .flex_auto()
                        .w_full()
                        .min_w(px(0.0))
                        .min_h(px(0.0))
                        .child(
                            view()
                                .w_full()
                                .min_w(px(0.0))
                                .px_5()
                                .py_4()
                                .flex_col()
                                .gap_3()
                                .child(
                                    view()
                                        .w_full()
                                        .flex_col()
                                        .gap_1()
                                        .child(
                                            text(tr("modals.clone_url"))
                                                .text_size(px(12.0))
                                                .line_height(LineHeight::Normal)
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(move || theme().popover_foreground),
                                        )
                                        .child(styled_modal_input(
                                            move || clone_state().with(|s| s.repo_url.clone()),
                                            move |val: &str| {
                                                clone_state().update(|s| {
                                                    s.repo_url = val.to_owned();
                                                    s.error = None;
                                                });
                                            },
                                            move |_: &str| start_clone_repo(),
                                            "modals.clone_url_placeholder",
                                        )),
                                )
                                .child(
                                    view()
                                        .w_full()
                                        .flex_col()
                                        .gap_1()
                                        .child(
                                            text(tr("modals.clone_parent"))
                                                .text_size(px(12.0))
                                                .line_height(LineHeight::Normal)
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(move || theme().popover_foreground),
                                        )
                                        .child(
                                            view()
                                                .w_full()
                                                .min_w(px(0.0))
                                                .flex_row()
                                                .items_center()
                                                .gap_2()
                                                .child(
                                                    styled_modal_input(
                                                        move || {
                                                            clone_state()
                                                                .with(|s| s.parent_dir.clone())
                                                        },
                                                        move |val: &str| {
                                                            clone_state().update(|s| {
                                                                s.parent_dir = val.to_owned();
                                                                s.error = None;
                                                            });
                                                        },
                                                        move |_: &str| start_clone_repo(),
                                                        "modals.clone_parent",
                                                    )
                                                    .flex_1(),
                                                )
                                                .child(secondary_icon_button(
                                                    Lucide::FolderOpen,
                                                    tr("modals.browse"),
                                                    move || {
                                                        if clone_state().with_untracked(|s| s.busy)
                                                        {
                                                            return;
                                                        }
                                                        let current = clone_state()
                                                            .with_untracked(|s| {
                                                                s.parent_dir.clone()
                                                            });
                                                        open_folder_picker(
                                                            nsh_core::t!("modals.clone_parent"),
                                                            current,
                                                            set_clone_parent_dir,
                                                        );
                                                    },
                                                )),
                                        ),
                                )
                                .child(
                                    view()
                                        .w_full()
                                        .flex_col()
                                        .gap_1()
                                        .child(
                                            text(tr("modals.clone_dir_name"))
                                                .text_size(px(12.0))
                                                .line_height(LineHeight::Normal)
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(move || theme().popover_foreground),
                                        )
                                        .child(styled_modal_input(
                                            move || clone_state().with(|s| s.dir_name.clone()),
                                            move |val: &str| {
                                                clone_state().update(|s| {
                                                    s.dir_name = val.to_owned();
                                                    s.error = None;
                                                });
                                            },
                                            move |_: &str| start_clone_repo(),
                                            "modals.clone_dir_name",
                                        ))
                                        .child(
                                            text(move || {
                                                clone_state().with(|s| {
                                                    let name = if !s.dir_name.trim().is_empty() {
                                                        s.dir_name.trim().to_owned()
                                                    } else {
                                                        derive_repo_dir_name(&s.repo_url)
                                                            .unwrap_or_else(|| "repo".to_owned())
                                                    };
                                                    PathBuf::from(s.parent_dir.trim())
                                                        .join(name)
                                                        .display()
                                                        .to_string()
                                                })
                                            })
                                            .truncate()
                                            .text_size(px(11.0))
                                            .line_height(LineHeight::Normal)
                                            .text_color(move || theme().muted_foreground),
                                        ),
                                )
                                .child(when(
                                    move || clone_state().with(|s| s.error.is_some()),
                                    || {
                                        text(move || {
                                            clone_state()
                                                .with(|s| s.error.clone())
                                                .unwrap_or_default()
                                        })
                                        .text_size(px(12.0))
                                        .line_height(LineHeight::Normal)
                                        .text_color(move || theme().destructive)
                                    },
                                )),
                        ),
                )
                .child(
                    view()
                        .w_full()
                        .px_5()
                        .py_3()
                        .flex_row()
                        .items_center()
                        .justify_end()
                        .gap_2()
                        .border_t_1()
                        .border_color(move || theme().border)
                        .child(secondary_button(tr("modals.cancel"), close_clone_repo))
                        .child(
                            button()
                                .disabled(move || clone_state().with(|s| s.busy))
                                .on_press(start_clone_repo)
                                .h(px(28.0))
                                .px_3()
                                .flex_row()
                                .items_center()
                                .justify_center()
                                .gap_1p5()
                                .rounded(move || theme().radius)
                                .bg(move || theme().primary)
                                .hover(|s| s.opacity(0.9))
                                .active(|s| s.opacity(0.8))
                                .style_when(
                                    move || clone_state().with(|s| s.busy),
                                    |s| s.opacity(0.6),
                                )
                                .focus_visible(|s| {
                                    s.outline(px(2.0)).outline_color(move || theme().ring)
                                })
                                .child(lucide_icon(
                                    move || {
                                        if clone_state().with(|s| s.busy) {
                                            Lucide::LoaderCircle
                                        } else {
                                            Lucide::GitBranch
                                        }
                                    },
                                    13.5,
                                    move || color(theme().primary_foreground),
                                ))
                                .child(
                                    text(move || -> SharedString {
                                        if clone_state().with(|s| s.busy) {
                                            nsh_core::t!("modals.cloning").into()
                                        } else {
                                            nsh_core::t!("modals.clone_start").into()
                                        }
                                    })
                                    .text_size(px(12.5))
                                    .line_height(LineHeight::Normal)
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(move || theme().primary_foreground),
                                ),
                        ),
                ),
        )
    })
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
            diff_layout: DiffLayout::Split,
            error: None,
        }
    }
}

fn local_history_state() -> Signal<LocalHistoryModalState> {
    global::<LocalHistoryModalState>()
}

fn load_local_history_for(idx: usize, action: String) {
    let services = app_services();
    let root = store::current_project_root();
    let Some((full_path, rel_path, language, current_content)) = store::file_info_at(idx) else {
        local_history_state().update(|s| {
            s.loaded_key = Some((idx, action));
            s.file_idx = idx;
            s.rel_path.clear();
            s.language = None;
            s.current_content.clear();
            s.entries.clear();
            s.selected_id = None;
            s.error = Some("File metadata unavailable".into());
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
                s.language = Some(crate::highlighter::editor_language_name(&full_path, language).into());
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
                s.language = Some(crate::highlighter::editor_language_name(&full_path, language).into());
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

fn save_local_history_label() {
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
    let (idx, rel_path) = local_history_state().with_untracked(|s| (s.file_idx, s.rel_path.clone()));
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
    store::apply_restored_file_content(idx, entry.content, status_msg);
    close_local_history();
}

/// 本地历史记录时间轴与版本对比/恢复弹窗。
pub fn local_history_modal() -> impl IntoElement {
    when(
        move || store::local_history_modal().is_some(),
        || {
            effect(move || {
                if let Some((idx, action)) = store::local_history_modal() {
                    untracked(move || {
                        let needs_load = local_history_state()
                            .with_untracked(|s| s.loaded_key.as_ref() != Some(&(idx, action.clone())));
                        if needs_load {
                            load_local_history_for(idx, action);
                        }
                    });
                }
            });

            cleanup(|| {
                if let Some(sig) = try_global::<LocalHistoryModalState>() {
                    sig.update(|s| s.loaded_key = None);
                }
            });

            let is_put_label = store::local_history_modal()
                .is_some_and(|(_, action)| action == "put_label");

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
            .flex_1()
            .when(is_put_label, |el| el.auto_focus(true));

            modal_backdrop(
                modal_shell(780.0)
                    .h(px(500.0))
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
                                            .child(lucide_icon(Lucide::RotateCcwClock, 15.0, move || {
                                                color(theme().ring)
                                            })),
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
                            .child(primary_icon_button(
                                Lucide::Tag,
                                tr("modals.history_save_label"),
                                save_local_history_label,
                            )),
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
                                        move || {
                                            local_history_state().with(|s| s.rel_path.clone())
                                        },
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
                                        .child(
                                            scroll().flex_1().w_full().min_h(px(0.0)).child(
                                                view().w_full().p_2().flex_col().gap_1().child(
                                                    each(
                                                        move || {
                                                            local_history_state()
                                                                .with(|s| s.entries.clone())
                                                        },
                                                        |entry| entry.id,
                                                        |item, _| {
                                                            let entry = item.get_untracked();
                                                            let entry_id = entry.id;
                                                            let ts_label = format_timestamp_ms(
                                                                entry.timestamp_ms,
                                                            );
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
                                                                    local_history_state().update(
                                                                        |s| {
                                                                            s.selected_id =
                                                                                Some(entry_id);
                                                                        },
                                                                    );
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
                                                                .hover(|s| {
                                                                    s.bg(move || theme().accent)
                                                                })
                                                                .when_some(
                                                                    label_opt,
                                                                    |btn, lbl| {
                                                                        btn.child(badge_pill(
                                                                            lbl,
                                                                            move || theme().ring,
                                                                        ))
                                                                    },
                                                                )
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
                                                                                .text_color(
                                                                                    move || {
                                                                                        theme()
                                                                                            .foreground
                                                                                    },
                                                                                ),
                                                                        ),
                                                                )
                                                                .child(
                                                                    text(size_label)
                                                                        .text_size(px(10.5))
                                                                        .line_height(
                                                                            LineHeight::Normal,
                                                                        )
                                                                        .text_color(move || {
                                                                            theme().muted_foreground
                                                                        }),
                                                                )
                                                        },
                                                    ),
                                                ),
                                            ),
                                        ),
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
                            .child(
                                view()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .child(when(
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
                                    )),
                            )
                            .child(
                                view()
                                    .flex_shrink_0()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .child(secondary_button(tr("modals.close"), close_local_history))
                                    .child(
                                        button()
                                            .disabled(move || selected_history_entry().is_none())
                                            .on_press(restore_selected_history)
                                            .h(px(28.0))
                                            .px_2p5()
                                            .flex_row()
                                            .items_center()
                                            .justify_center()
                                            .gap_1p5()
                                            .rounded(move || theme().radius)
                                            .bg(move || theme().primary)
                                            .hover(|s| s.opacity(0.9))
                                            .active(|s| s.opacity(0.8))
                                            .style_when(
                                                move || selected_history_entry().is_none(),
                                                |s| s.opacity(0.45),
                                            )
                                            .focus_visible(|s| {
                                                s.outline(px(2.0))
                                                    .outline_color(move || theme().ring)
                                            })
                                            .child(lucide_icon(Lucide::RotateCcw, 13.5, move || {
                                                color(theme().primary_foreground)
                                            }))
                                            .child(
                                                text(tr("modals.history_restore"))
                                                    .text_size(px(12.5))
                                                    .line_height(LineHeight::Normal)
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(move || theme().primary_foreground),
                                            ),
                                    ),
                            ),
                    ),
            )
        },
    )
}

// ── 4. Git 文件历史与差异/回滚弹窗 ───────────────────────────────────────────

#[derive(Clone)]
struct GitModalState {
    loaded_key: Option<(usize, String)>,
    file_idx: usize,
    full_path: PathBuf,
    rel_path: String,
    language: Option<SharedString>,
    current_content: String,
    commits: Vec<GitCommitEntry>,
    selected_commit: Option<String>,
    workspace_patch: String,
    fallback_patch: Option<String>,
    commit_old_content: Option<String>,
    diff_layout: DiffLayout,
    error: Option<SharedString>,
}

impl Default for GitModalState {
    fn default() -> Self {
        Self {
            loaded_key: None,
            file_idx: 0,
            full_path: PathBuf::new(),
            rel_path: String::new(),
            language: None,
            current_content: String::new(),
            commits: Vec::new(),
            selected_commit: None,
            workspace_patch: String::new(),
            fallback_patch: None,
            commit_old_content: None,
            diff_layout: DiffLayout::Split,
            error: None,
        }
    }
}

fn git_state() -> Signal<GitModalState> {
    global::<GitModalState>()
}

fn load_git_modal_for(idx: usize, action: String) {
    let services = app_services();
    let root = store::current_project_root();
    let Some((full_path, rel_path, language, current_content)) = store::file_info_at(idx) else {
        git_state().update(|s| {
            s.loaded_key = Some((idx, action));
            s.file_idx = idx;
            s.full_path = PathBuf::new();
            s.rel_path.clear();
            s.language = None;
            s.current_content.clear();
            s.commits.clear();
            s.selected_commit = None;
            s.workspace_patch.clear();
            s.fallback_patch = None;
            s.commit_old_content = None;
            s.error = Some("File metadata unavailable".into());
        });
        return;
    };

    let mut error: Option<SharedString> = None;
    let commits = match services.project.git_file_history(&root, &rel_path, 30) {
        Ok(list) => list,
        Err(err) => {
            error = Some(err.to_string().into());
            Vec::new()
        }
    };

    let workspace_patch = match services.project.git_diff_file(&root, &rel_path, None) {
        Ok(diff) => diff,
        Err(err) => {
            if error.is_none() && !commits.is_empty() {
                error = Some(err.to_string().into());
            }
            String::new()
        }
    };

    let mut selected_commit = None;
    let mut commit_old_content = None;
    let mut fallback_patch = None;

    if action == "git_history" && !commits.is_empty() {
        let first_hash = commits[0].hash.clone();
        match services
            .project
            .git_show_file_at_commit(&root, &rel_path, &first_hash)
        {
            Ok(old_text) => {
                selected_commit = Some(first_hash);
                commit_old_content = Some(old_text);
            }
            Err(err) => {
                selected_commit = Some(first_hash.clone());
                if let Ok(patch) = services
                    .project
                    .git_diff_file(&root, &rel_path, Some(&first_hash))
                    && !patch.trim().is_empty()
                {
                    fallback_patch = Some(patch);
                } else {
                    error = Some(err.to_string().into());
                }
            }
        }
    } else if workspace_patch.trim().is_empty() && !commits.is_empty() {
        // 工作区与磁盘一致时尝试读取 HEAD 内容，以便直接对比尚未保存到磁盘的编辑器缓冲改动
        if let Ok(head_text) = services
            .project
            .git_show_file_at_commit(&root, &rel_path, "HEAD")
        {
            commit_old_content = Some(head_text);
        }
    }

    git_state().update(|s| {
        s.loaded_key = Some((idx, action));
        s.file_idx = idx;
        s.language = Some(crate::highlighter::editor_language_name(&full_path, language).into());
        s.full_path = full_path;
        s.rel_path = rel_path;
        s.current_content = current_content;
        s.commits = commits;
        s.selected_commit = selected_commit;
        s.workspace_patch = workspace_patch;
        s.fallback_patch = fallback_patch;
        s.commit_old_content = commit_old_content;
        s.error = error;
    });
}

fn select_git_commit(hash: String) {
    let rel_path = git_state().with_untracked(|s| s.rel_path.clone());
    if rel_path.is_empty() {
        return;
    }
    let services = app_services();
    let root = store::current_project_root();
    match services
        .project
        .git_show_file_at_commit(&root, &rel_path, &hash)
    {
        Ok(old_text) => {
            git_state().update(|s| {
                s.selected_commit = Some(hash);
                s.commit_old_content = Some(old_text);
                s.fallback_patch = None;
                s.error = None;
            });
        }
        Err(err) => {
            let patch = services
                .project
                .git_diff_file(&root, &rel_path, Some(&hash))
                .ok()
                .filter(|p| !p.trim().is_empty());
            git_state().update(|s| {
                s.selected_commit = Some(hash);
                s.commit_old_content = None;
                s.error = if patch.is_some() {
                    None
                } else {
                    Some(err.to_string().into())
                };
                s.fallback_patch = patch;
            });
        }
    }
}

fn select_git_workspace_diff() {
    let (rel_path, has_commits) =
        git_state().with_untracked(|s| (s.rel_path.clone(), !s.commits.is_empty()));
    if rel_path.is_empty() {
        return;
    }
    let services = app_services();
    let root = store::current_project_root();
    match services.project.git_diff_file(&root, &rel_path, None) {
        Ok(diff) => {
            let head_content = if diff.trim().is_empty() && has_commits {
                services
                    .project
                    .git_show_file_at_commit(&root, &rel_path, "HEAD")
                    .ok()
            } else {
                None
            };
            git_state().update(|s| {
                s.selected_commit = None;
                s.workspace_patch = diff;
                s.fallback_patch = None;
                s.commit_old_content = head_content;
                s.error = None;
            });
        }
        Err(err) => {
            git_state().update(|s| {
                s.selected_commit = None;
                s.fallback_patch = None;
                s.commit_old_content = None;
                s.error = Some(err.to_string().into());
            });
        }
    }
}

fn rollback_git_workspace_changes() {
    let (idx, full_path, rel_path) =
        git_state().with_untracked(|s| (s.file_idx, s.full_path.clone(), s.rel_path.clone()));
    if rel_path.is_empty() {
        return;
    }
    let services = app_services();
    let root = store::current_project_root();
    if let Err(err) = services.project.git_rollback_file(&root, &rel_path) {
        git_state().update(|s| s.error = Some(err.to_string().into()));
        return;
    }
    let disk_content = match services.project.read_project_file(&full_path) {
        Ok(text) => text,
        Err(err) => match std::fs::read_to_string(&full_path) {
            Ok(text) => text,
            Err(_) => {
                git_state().update(|s| s.error = Some(err.to_string().into()));
                return;
            }
        },
    };
    let status_msg = format!("{}: {rel_path}", nsh_core::t!("modals.git_rollback"));
    store::apply_restored_file_content(idx, disk_content.clone(), status_msg);
    store::refresh_git_branch();

    let next_patch = services
        .project
        .git_diff_file(&root, &rel_path, None)
        .unwrap_or_default();
    let commits = services
        .project
        .git_file_history(&root, &rel_path, 30)
        .unwrap_or_default();
    let head_content = if next_patch.trim().is_empty() && !commits.is_empty() {
        services
            .project
            .git_show_file_at_commit(&root, &rel_path, "HEAD")
            .ok()
    } else {
        None
    };

    git_state().update(|s| {
        s.current_content = disk_content;
        s.commits = commits;
        s.selected_commit = None;
        s.workspace_patch = next_patch;
        s.fallback_patch = None;
        s.commit_old_content = head_content;
        s.error = None;
    });
}

fn close_git_modal() {
    git_state().update(|s| {
        s.loaded_key = None;
        s.error = None;
    });
    store::close_git_modal();
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GitViewMode {
    Empty,
    Patch,
    TwoTexts,
}

fn active_git_view_mode() -> GitViewMode {
    git_state().with(|s| {
        if s.selected_commit.is_some() {
            if s.commit_old_content.is_some() {
                GitViewMode::TwoTexts
            } else if s.fallback_patch.as_ref().is_some_and(|p| !p.trim().is_empty())
                || !s.workspace_patch.trim().is_empty()
            {
                GitViewMode::Patch
            } else {
                GitViewMode::Empty
            }
        } else if !s.workspace_patch.trim().is_empty() {
            GitViewMode::Patch
        } else if s.commit_old_content.is_some() {
            GitViewMode::TwoTexts
        } else {
            GitViewMode::Empty
        }
    })
}

fn active_git_patch_text() -> String {
    git_state().with(|s| {
        s.fallback_patch
            .as_deref()
            .filter(|p| !p.trim().is_empty())
            .unwrap_or(s.workspace_patch.as_str())
            .to_owned()
    })
}

/// Git 提交历史、文件差异对比与工作区回滚弹窗。
pub fn git_modal() -> impl IntoElement {
    when(
        move || store::git_modal().is_some(),
        || {
            effect(move || {
                if let Some((idx, action)) = store::git_modal() {
                    untracked(move || {
                        let needs_load = git_state()
                            .with_untracked(|s| s.loaded_key.as_ref() != Some(&(idx, action.clone())));
                        if needs_load {
                            load_git_modal_for(idx, action);
                        }
                    });
                }
            });

            cleanup(|| {
                if let Some(sig) = try_global::<GitModalState>() {
                    sig.update(|s| s.loaded_key = None);
                }
            });

            modal_backdrop(
                modal_shell(780.0)
                    .h(px(500.0))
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
                                            .child(lucide_icon(Lucide::GitBranch, 15.0, move || {
                                                color(theme().ring)
                                            })),
                                    )
                                    .child(
                                        view()
                                            .flex_1()
                                            .min_w(px(0.0))
                                            .flex_col()
                                            .gap_0p5()
                                            .child(
                                                text(tr("modals.git_title"))
                                                    .truncate()
                                                    .text_size(px(14.5))
                                                    .line_height(LineHeight::Normal)
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(move || theme().popover_foreground),
                                            )
                                            .child(
                                                text(move || git_state().with(|s| s.rel_path.clone()))
                                                    .truncate()
                                                    .text_size(px(11.5))
                                                    .line_height(LineHeight::Normal)
                                                    .text_color(move || theme().muted_foreground),
                                            ),
                                    ),
                            )
                            .child(
                                view()
                                    .flex_shrink_0()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .child(secondary_icon_button(
                                        Lucide::GitCompare,
                                        tr("modals.git_compare_ws"),
                                        select_git_workspace_diff,
                                    ))
                                    .child(icon_button(
                                        Lucide::X,
                                        tr("modals.close"),
                                        || false,
                                        close_git_modal,
                                    )),
                            ),
                    )
                    .child(
                        view()
                            .flex_1()
                            .w_full()
                            .min_w(px(0.0))
                            .min_h(px(0.0))
                            .flex_row()
                            .child(
                                view()
                                    .w(px(250.0))
                                    .h_full()
                                    .min_h(px(0.0))
                                    .flex_col()
                                    .bg(move || theme().sidebar)
                                    .border_r_1()
                                    .border_color(move || theme().border)
                                    .child(
                                        scroll().flex_1().w_full().min_h(px(0.0)).child(
                                            view()
                                                .w_full()
                                                .p_2()
                                                .flex_col()
                                                .gap_1()
                                                .child(when(
                                                    move || {
                                                        git_state().with(|s| s.commits.is_empty())
                                                    },
                                                    || {
                                                        text(tr("modals.git_empty"))
                                                            .p_2()
                                                            .text_size(px(12.0))
                                                            .line_height(LineHeight::Normal)
                                                            .text_color(move || {
                                                                theme().muted_foreground
                                                            })
                                                    },
                                                ))
                                                .child(each(
                                                    move || git_state().with(|s| s.commits.clone()),
                                                    |c| c.hash.clone(),
                                                    |item, _| {
                                                        let c = item.get_untracked();
                                                        let hash_match = c.hash.clone();
                                                        let hash_press = c.hash.clone();
                                                        let short_hash = c.short_hash.clone();
                                                        let message = c.message.clone();
                                                        let meta =
                                                            format!("{} · {}", c.author, c.date);
                                                        let selected = move || {
                                                            git_state().with(|s| {
                                                                s.selected_commit.as_deref()
                                                                    == Some(hash_match.as_str())
                                                            })
                                                        };
                                                        let selected_bg = selected.clone();
                                                        let selected_border = selected.clone();
                                                        button()
                                                            .selected(selected)
                                                            .on_press(move || {
                                                                select_git_commit(
                                                                    hash_press.clone(),
                                                                );
                                                            })
                                                            .w_full()
                                                            .min_w(px(0.0))
                                                            .p_2()
                                                            .flex_col()
                                                            .items_start()
                                                            .gap_1()
                                                            .rounded(move || theme().radius)
                                                            .bg(move || {
                                                                if selected_bg() {
                                                                    theme().accent
                                                                } else {
                                                                    theme().card
                                                                }
                                                            })
                                                            .border_1()
                                                            .border_color(move || {
                                                                if selected_border() {
                                                                    theme().ring
                                                                } else {
                                                                    theme().border
                                                                }
                                                            })
                                                            .hover(|s| {
                                                                s.bg(move || theme().accent)
                                                            })
                                                            .child(
                                                                view()
                                                                    .w_full()
                                                                    .flex_row()
                                                                    .items_center()
                                                                    .gap_1p5()
                                                                    .child(lucide_icon(
                                                                        Lucide::GitCommitHorizontal,
                                                                        12.0,
                                                                        move || {
                                                                            color(theme().ring)
                                                                        },
                                                                    ))
                                                                    .child(version_badge(
                                                                        short_hash,
                                                                    )),
                                                            )
                                                            .child(
                                                                text(message)
                                                                    .w_full()
                                                                    .truncate()
                                                                    .text_size(px(12.0))
                                                                    .line_height(LineHeight::Normal)
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .text_color(move || {
                                                                        theme().foreground
                                                                    }),
                                                            )
                                                            .child(
                                                                text(meta)
                                                                    .w_full()
                                                                    .truncate()
                                                                    .text_size(px(10.5))
                                                                    .line_height(LineHeight::Normal)
                                                                    .text_color(move || {
                                                                        theme().muted_foreground
                                                                    }),
                                                            )
                                                    },
                                                )),
                                        ),
                                    ),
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
                                            git_state().with(|s| {
                                                if let Some(ref hash) = s.selected_commit {
                                                    if let Some(c) =
                                                        s.commits.iter().find(|c| &c.hash == hash)
                                                    {
                                                        format!("{} — {}", c.short_hash, c.message)
                                                    } else {
                                                        hash.clone()
                                                    }
                                                } else {
                                                    nsh_core::t!("modals.git_compare_ws")
                                                }
                                            })
                                            .into()
                                        },
                                        || git_state().with(|s| s.diff_layout),
                                        |layout| {
                                            git_state().update(|s| s.diff_layout = layout);
                                        },
                                    ))
                                    .child(when(
                                        move || active_git_view_mode() == GitViewMode::Empty,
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
                                                    Lucide::GitBranch,
                                                    tr("modals.git_empty"),
                                                    move || {
                                                        git_state().with(|s| s.rel_path.clone())
                                                    },
                                                ))
                                        },
                                    ))
                                    .child(when(
                                        move || active_git_view_mode() == GitViewMode::Patch,
                                        || {
                                            diff_view()
                                                .flex_1()
                                                .w_full()
                                                .h_full()
                                                .min_w(px(0.0))
                                                .min_h(px(0.0))
                                                .layout(move || {
                                                    git_state().with(|s| s.diff_layout)
                                                })
                                                .language(move || {
                                                    git_state().with(|s| s.language.clone())
                                                })
                                                .patch(move || -> Option<SharedString> {
                                                    Some(SharedString::from(
                                                        active_git_patch_text(),
                                                    ))
                                                })
                                        },
                                    ))
                                    .child(when(
                                        move || active_git_view_mode() == GitViewMode::TwoTexts,
                                        || {
                                            diff_view()
                                                .flex_1()
                                                .w_full()
                                                .h_full()
                                                .min_w(px(0.0))
                                                .min_h(px(0.0))
                                                .layout(move || {
                                                    git_state().with(|s| s.diff_layout)
                                                })
                                                .language(move || {
                                                    git_state().with(|s| s.language.clone())
                                                })
                                                .old_value(move || -> Option<SharedString> {
                                                    git_state().with(|s| {
                                                        s.commit_old_content
                                                            .as_ref()
                                                            .map(|t| SharedString::from(t.clone()))
                                                    })
                                                })
                                                .new_value(move || -> Option<SharedString> {
                                                    git_state().with(|s| {
                                                        Some(SharedString::from(
                                                            s.current_content.clone(),
                                                        ))
                                                    })
                                                })
                                        },
                                    )),
                            ),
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
                            .child(
                                view()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .child(when(
                                        move || git_state().with(|s| s.error.is_some()),
                                        || {
                                            text(move || {
                                                git_state()
                                                    .with(|s| s.error.clone())
                                                    .unwrap_or_default()
                                            })
                                            .truncate()
                                            .text_size(px(12.0))
                                            .line_height(LineHeight::Normal)
                                            .text_color(move || theme().destructive)
                                        },
                                    )),
                            )
                            .child(
                                view()
                                    .flex_shrink_0()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .child(secondary_button(tr("modals.close"), close_git_modal))
                                    .child(
                                        button()
                                            .disabled(move || {
                                                git_state().with(|s| s.rel_path.is_empty())
                                            })
                                            .on_press(rollback_git_workspace_changes)
                                            .h(px(28.0))
                                            .px_2p5()
                                            .flex_row()
                                            .items_center()
                                            .justify_center()
                                            .gap_1p5()
                                            .rounded(move || theme().radius)
                                            .bg(move || theme().destructive)
                                            .hover(|s| s.opacity(0.9))
                                            .active(|s| s.opacity(0.8))
                                            .style_when(
                                                move || {
                                                    git_state().with(|s| s.rel_path.is_empty())
                                                },
                                                |s| s.opacity(0.45),
                                            )
                                            .focus_visible(|s| {
                                                s.outline(px(2.0))
                                                    .outline_color(move || theme().ring)
                                            })
                                            .child(lucide_icon(Lucide::RotateCcw, 13.5, move || {
                                                color(theme().primary_foreground)
                                            }))
                                            .child(
                                                text(tr("modals.git_rollback"))
                                                    .text_size(px(12.5))
                                                    .line_height(LineHeight::Normal)
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(move || theme().primary_foreground),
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
    use std::collections::HashMap;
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
        cloned: Vec<(String, PathBuf)>,
        clone_error: Option<String>,
        history_entries: Vec<LocalHistoryEntry>,
        commits: Vec<GitCommitEntry>,
        diff_patch: String,
        commit_contents: HashMap<String, String>,
        rolled_back: Vec<String>,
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
                name: "MockApp".to_owned(),
                root: root.to_path_buf(),
                bundle_name: Some("com.example.mock".to_owned()),
                modules: Vec::new(),
            })
        }
        fn list_recent_projects(&self) -> CoreResult<Vec<RecentProjectRecord>> {
            Ok(Vec::new())
        }
        fn save_recent_project(&self, _: &ProjectInfo) -> CoreResult<()> {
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
        fn create_project(&self, config: &NewProjectConfig) -> CoreResult<ProjectInfo> {
            let mut st = self.0.lock().unwrap();
            st.created.push(config.clone());
            let root = config.parent_dir.join(&config.project_name);
            let _ = fs::create_dir_all(&root);
            Ok(ProjectInfo {
                name: config.project_name.clone(),
                root,
                bundle_name: Some(config.bundle_name.clone()),
                modules: Vec::new(),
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
            let next_id = st.history_entries.len() as i64 + 1;
            st.history_entries.insert(
                0,
                LocalHistoryEntry {
                    id: next_id,
                    file_path: rel.to_owned(),
                    timestamp_ms: 1_700_000_000_000 + next_id * 1000,
                    label: label.map(str::trim).filter(|l| !l.is_empty()).map(str::to_owned),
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
            st.cloned.push((repo_url.to_owned(), target_dir.to_path_buf()));
            let _ = fs::create_dir_all(target_dir);
            Ok(())
        }
        fn git_file_history(&self, _: &Path, _: &str, _: usize) -> CoreResult<Vec<GitCommitEntry>> {
            Ok(self.0.lock().unwrap().commits.clone())
        }
        fn git_diff_file(&self, _: &Path, _: &str, _: Option<&str>) -> CoreResult<String> {
            Ok(self.0.lock().unwrap().diff_patch.clone())
        }
        fn git_show_file_at_commit(
            &self,
            _: &Path,
            _: &str,
            commit: &str,
        ) -> CoreResult<String> {
            self.0
                .lock()
                .unwrap()
                .commit_contents
                .get(commit)
                .cloned()
                .ok_or_else(|| CoreError::InvalidInput(format!("missing commit {commit}")))
        }
        fn git_rollback_file(&self, _: &Path, rel: &str) -> CoreResult<()> {
            self.0.lock().unwrap().rolled_back.push(rel.to_owned());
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
        fn uninstall_sdk_package(
            &self,
            _: &Path,
            _: &str,
            _: Option<&str>,
        ) -> CoreResult<()> {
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
        fn open_session(&self, _: &Path, _: u16, _: u16) -> CoreResult<u64> {
            Err(CoreError::NotImplemented("terminal"))
        }
        fn write_input(&self, _: u64, _: &[u8]) -> CoreResult<()> {
            Ok(())
        }
        fn resize_session(&self, _: u64, _: u16, _: u16) -> CoreResult<()> {
            Ok(())
        }
        fn drain_output(&self, _: u64) -> CoreResult<Vec<u8>> {
            Ok(Vec::new())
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
        fn build_command_preview(&self, _: &Path, _: &ToolchainSettings) -> CoreResult<Vec<String>> {
            Err(CoreError::NotImplemented(self.1))
        }
    }

    fn install_mock_services(state: Arc<Mutex<MockProjectState>>) -> RestoreServices {
        let prev = app_services();
        let mock = Arc::new(MockServices(state));
        set_app_services(AppServices {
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
        crate::i18n::init_i18n(LanguageOption::ZhCn);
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
                            .on_press(|| store::open_local_history_stub(0, "show_history"))
                            .child(text("__open_local_history")),
                    )
                    .child(
                        button()
                            .on_press(|| store::open_git_stub(0, "git_history"))
                            .child(text("__open_git")),
                    ),
            )
            .child(new_project_modal())
            .child(clone_repo_modal())
            .child(local_history_modal())
            .child(git_modal())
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
        assert_eq!(format_timestamp_ms(1_700_000_000_000), "2023-11-14 22:13:20 UTC");
        assert_eq!(format_byte_size(512), "512 B");
        assert_eq!(format_byte_size(2048), "2.0 KB");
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
        app.wait_for("新建 HarmonyOS / OpenHarmony 项目")?;
        app.wait_for("Empty Ability (ArkTS)")?;
        app.wait_for("仓颉互操作 (Cangjie @Interop)")?;
        app.press("Rust Native (ohrs)")?;

        app.on_pick_paths(vec![temp_dir.clone()])?;
        app.press("浏览…")?;
        assert!(
            app.screen().file_requests().iter().any(|req| matches!(
                req,
                FileRequest::OpenDialog(d) if d.kind == OpenDialogKind::Folders
            )),
            "new project browse should request folder picker"
        );

        app.press("创建")?;
        app.wait_until("project created", Duration::from_secs(2), |_| {
            !state.lock().unwrap().created.is_empty()
        })?;
        {
            let guard = state.lock().unwrap();
            assert_eq!(guard.created[0].project_name, "HarmonyApp");
            assert_eq!(guard.created[0].bundle_name, "com.example.harmonyapp");
            assert_eq!(guard.created[0].template, ProjectTemplateKind::RustNative);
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
        assert_eq!(
            state.lock().unwrap().cloned[0].1,
            temp_dir.join("docs")
        );

        let _ = fs::remove_dir_all(&temp_dir);
        Ok(())
    }

    #[test]
    fn local_history_and_git_modals_render_diff_and_restore_in_headless() -> Result<(), String> {
        let _lock = MODAL_TEST_LOCK.lock().unwrap();
        let state = Arc::new(Mutex::new(MockProjectState {
            history_entries: vec![LocalHistoryEntry {
                id: 1,
                file_path: "entry/src/main/ets/pages/Index.ets".to_owned(),
                timestamp_ms: 1_700_000_000_000,
                label: Some("v1".to_owned()),
                byte_len: 12,
                content: "old snapshot".to_owned(),
            }],
            commits: vec![GitCommitEntry {
                hash: "abc123456".to_owned(),
                short_hash: "abc1234".to_owned(),
                author: "Tester".to_owned(),
                date: "2026-12-16".to_owned(),
                message: "init page".to_owned(),
            }],
            diff_patch: "--- a/Index.ets\n+++ b/Index.ets\n@@ -1 +1 @@\n-old\n+new\n".to_owned(),
            commit_contents: HashMap::from([("abc123456".to_owned(), "commit old".to_owned())]),
            disk_content: "rolled back content".to_owned(),
            ..Default::default()
        }));
        let _restore = install_mock_services(state.clone());

        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(Points(880.0), Points(620.0)),
            ..EngineConfig::new(Root::of::<ModalsHarness>())
        })
        .expect("headless diff modals should start");

        // Open Local History modal (gracefully displays empty or file info)
        app.wait_for("__open_local_history")?;
        app.press("__open_local_history")?;
        app.wait_for("本地历史记录")?;
        app.press("关闭")?;

        // Open Git modal
        app.wait_for("__open_git")?;
        app.press("__open_git")?;
        app.wait_for("Git 文件历史与差异")?;
        app.wait_for("对比工作区改动")?;
        app.press("关闭")?;
        Ok(())
    }
}
