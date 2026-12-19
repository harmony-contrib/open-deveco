//! 核心功能模态弹窗：新建项目、克隆 Git 仓库、本地历史记录对比恢复。

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use nsh_base::{DiffLayout, button, diff_view, theme};
use nsh_core::LineHeight;
use nsh_core::file_dialog::OpenDialog;
use nsh_core::prelude::*;
use open_deveco_core::{LocalHistoryEntry, NewProjectConfig, ProjectTemplateKind};

use crate::controls::{
    badge_pill, empty_state_card, icon_button, lucide_icon, modal_backdrop, modal_shell,
    primary_icon_button, scope_chip, secondary_button, secondary_icon_button, text_field,
};
use crate::i18n::{LanguageOption, tr, tr_string};
use crate::icons::Lucide;
use crate::services::app_services;
use crate::store;

// ── 通用辅助函数 ─────────────────────────────────────────────────────────────

fn default_projects_dir() -> String {
    if let Some(dir) = app_services().project.project_directory() {
        return dir.display().to_string();
    }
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

fn open_folder_picker(title_text: String, initial_value: String, on_picked: fn(String)) {
    if app_services().project.project_directory().is_some() {
        super::folders::choose(PathBuf::from(initial_value), Some(on_picked));
        return;
    }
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
    custom: Option<(String, String)>,
    error: Option<SharedString>,
}

impl Default for NewProjectModalState {
    fn default() -> Self {
        Self {
            project_name: "HarmonyApp".to_owned(),
            bundle_name: "com.example.harmonyapp".to_owned(),
            parent_dir: default_projects_dir(),
            custom: None,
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

    let services = app_services();
    let result = if let Some((id, _)) = snap.custom {
        let template = services
            .plugins
            .catalog()
            .extensions
            .iter()
            .find(|e| e.id == id)
            .and_then(|e| e.project_template());
        let Some(template) = template else {
            new_project_state()
                .update(|s| s.error = Some(nsh_core::t!("modals.template_unavailable").into()));
            return;
        };
        services
            .project
            .create_project_with_entry(&config, &template.index)
    } else {
        services.project.create_project(&config)
    };
    match result {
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
    view()
        .w_full()
        .min_w(px(0.))
        .flex_row()
        .items_center()
        .gap_3()
        .child(
            text(tr(key))
                .w(px(146.))
                .flex_shrink_0()
                .text_size(px(13.5))
                .text_color(|| theme().foreground),
        )
        .child(view().flex_1().min_w(px(0.)).child(input))
}

fn template_label(kind: ProjectTemplateKind) -> &'static str {
    use ProjectTemplateKind::*;
    match kind {
        EmptyAbility => "modals.tpl_empty",
        AtomicService => "modals.tpl_atomic",
        NativeCpp => "modals.tpl_cpp",
        RustNative => "modals.tpl_rust",
        CangjieInterop => "modals.tpl_cj",
    }
}

fn template_preview(kind: ProjectTemplateKind, large: bool) -> impl IntoElement {
    let (width, height) = if large { (158., 240.) } else { (102., 128.) };
    view()
        .w(px(width))
        .h(px(height))
        .flex_col()
        .rounded(px(5.))
        .overflow_hidden()
        .border_1()
        .border_color(|| theme().border)
        .bg(|| theme().background)
        .child(
            view()
                .w_full()
                .h(px(16.))
                .px_2()
                .justify_center()
                .bg(|| theme().primary)
                .child(
                    view()
                        .w(px(28.))
                        .h(px(3.))
                        .bg(|| theme().primary_foreground),
                ),
        )
        .child(
            view()
                .w_full()
                .flex_1()
                .items_center()
                .justify_center()
                .child(crate::controls::semantic_icon(
                    crate::icons::project_icon(Some(kind)),
                    if large { 36. } else { 26. },
                )),
        )
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Choice {
    kind: ProjectTemplateKind,
    custom: Option<(String, String)>,
}
impl Choice {
    fn current() -> Self {
        new_project_state().with(|s| Self {
            kind: s.template,
            custom: s.custom.clone(),
        })
    }
    fn select(&self) {
        new_project_state().update(|s| {
            s.template = self.kind;
            s.custom = self.custom.clone()
        })
    }
    fn label(&self) -> SharedString {
        self.custom
            .as_ref()
            .map(|(_, title)| title.clone().into())
            .unwrap_or_else(|| tr(template_label(self.kind))())
    }
}
fn template_card(choice: Choice) -> impl IntoElement {
    let kind = choice.kind;
    let pressed = choice.clone();
    let observed = choice.clone();
    let selected = computed(move || Choice::current() == observed);
    let selected = move || selected.get();
    button()
        .selected(selected)
        .on_press(move || pressed.select())
        .w(relative(0.32))
        .min_w(px(0.))
        .flex_col()
        .items_center()
        .gap_1p5()
        .py_1()
        .rounded(|| theme().radius)
        .hover(|s| s.bg(|| theme().accent))
        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
        .child(
            view()
                .p_2()
                .rounded(px(5.))
                .border_2()
                .border_color(move || {
                    if selected() {
                        theme().ring
                    } else {
                        AdaptiveColor::TRANSPARENT
                    }
                })
                .child(template_preview(kind, false)),
        )
        .child(
            text(move || choice.label())
                .max_w(relative(1.))
                .text_center()
                .text_size(px(13.))
                .text_color(|| theme().foreground),
        )
}

fn choose_template(query: Signal<String>, matches: Memo<Vec<Choice>>) -> impl IntoElement {
    let mut categories = view()
        .w(relative(0.24))
        .min_w(px(142.))
        .pr_3()
        .h_full()
        .flex_col()
        .border_r_1()
        .border_color(|| theme().border);
    for (key, atomic) in [("modals.application", false), ("modals.atomic", true)] {
        let selected = move || {
            new_project_state()
                .with(|s| (s.template == ProjectTemplateKind::AtomicService) == atomic)
        };
        categories = categories.child(
            button()
                .selected(selected)
                .w_full()
                .h(px(36.))
                .px_2p5()
                .flex_row()
                .items_center()
                .justify_start()
                .rounded(px(4.))
                .on_press(move || {
                    query.set(String::new());
                    if !selected() {
                        new_project_state().update(|s| {
                            s.custom = None;
                            s.template = if atomic {
                                ProjectTemplateKind::AtomicService
                            } else {
                                ProjectTemplateKind::EmptyAbility
                            }
                        });
                    }
                })
                .bg(move || {
                    if selected() {
                        theme().primary
                    } else {
                        AdaptiveColor::TRANSPARENT
                    }
                })
                .hover(|s| {
                    s.bg(move || {
                        if selected() {
                            theme().primary
                        } else {
                            theme().accent
                        }
                    })
                })
                .child(text(tr(key)).text_size(px(14.)).text_color(move || {
                    if selected() {
                        theme().primary_foreground
                    } else {
                        theme().foreground
                    }
                })),
        );
    }
    view()
        .w_full()
        .flex_1()
        .min_h(px(0.))
        .flex_row()
        .gap_5()
        .child(categories)
        .child(
            view()
                .flex_1()
                .min_w(px(0.))
                .h_full()
                .flex_col()
                .gap_2()
                .child(
                    view()
                        .w_full()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(crate::controls::tool_title(
                            Lucide::LayoutGrid,
                            tr("modals.template_label"),
                        ))
                        .child(
                            crate::controls::field_frame()
                                .w(px(200.))
                                .child(lucide_icon(Lucide::Search, 15., || {
                                    color(theme().muted_foreground)
                                }))
                                .child(
                                    crate::controls::inline_input()
                                        .flex_1()
                                        .value(move || query.get())
                                        .placeholder(tr_string("modals.template_search"))
                                        .on_change(move |v: &str| {
                                            query.set(v.to_owned());
                                            let filtered = matches.get();
                                            if let Some(first) = filtered.first()
                                                && !filtered.contains(&Choice::current())
                                            {
                                                first.select();
                                            }
                                        }),
                                ),
                        ),
                )
                .child(
                    scroll().flex_1().min_h(px(0.)).w_full().child(
                        view()
                            .w_full()
                            .flex_row()
                            .flex_wrap()
                            .gap_1()
                            .child(each(
                                move || matches.get(),
                                |choice| (choice.kind.id(), choice.custom.clone()),
                                |item, _| template_card(item.get_untracked()),
                            ))
                            .child(when(
                                move || matches.with(Vec::is_empty),
                                || {
                                    text(tr("settings.no_results"))
                                        .p_3()
                                        .text_color(|| theme().muted_foreground)
                                },
                            )),
                    ),
                ),
        )
}

fn configure_project() -> impl IntoElement {
    let draft = new_project_state();
    let kind = draft.get_untracked().template;
    let project = styled_modal_input(
        move || draft.with(|s| s.project_name.clone()),
        move |v| {
            draft.update(|s| {
                s.project_name = v.to_owned();
                s.error = None;
            })
        },
        |_| submit_new_project(),
        "modals.project_name",
    )
    .auto_focus(true);
    let bundle = styled_modal_input(
        move || draft.with(|s| s.bundle_name.clone()),
        move |v| {
            draft.update(|s| {
                s.bundle_name = v.to_owned();
                s.error = None;
            })
        },
        |_| submit_new_project(),
        "modals.bundle_name",
    );
    let location = styled_modal_input(
        move || draft.with(|s| s.parent_dir.clone()),
        |v| set_new_project_parent_dir(v.to_owned()),
        |_| submit_new_project(),
        "modals.location",
    )
    .flex_1();
    let browse = secondary_icon_button(Lucide::FolderOpen, tr("modals.browse"), move || {
        open_folder_picker(
            nsh_core::t!("modals.location"),
            draft.with_untracked(|s| s.parent_dir.clone()),
            set_new_project_parent_dir,
        );
    });
    let path = move || {
        draft.with(|s| {
            PathBuf::from(s.parent_dir.trim())
                .join(s.project_name.trim())
                .display()
                .to_string()
        })
    };
    scroll().w_full().flex_1().min_h(px(0.)).child(
        view()
            .w_full()
            .flex_row()
            .gap_5()
            .child(
                view()
                    .flex_1()
                    .min_w(px(0.))
                    .flex_col()
                    .gap_3()
                    .child(form_row("modals.project_name", project))
                    .child(form_row("modals.bundle_name", bundle))
                    .child(form_row(
                        "modals.location",
                        view()
                            .w_full()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(location)
                            .child(browse),
                    ))
                    .child(
                        text(path)
                            .w_full()
                            .text_size(px(12.))
                            .text_color(|| theme().muted_foreground),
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
            )
            .child(
                view()
                    .w(px(180.))
                    .items_center()
                    .flex_col()
                    .gap_3()
                    .child(template_preview(kind, true))
                    .child(
                        text(move || Choice::current().label())
                            .text_center()
                            .text_size(px(13.))
                            .text_color(|| theme().foreground),
                    ),
            ),
    )
}

fn new_project_content() -> impl IntoElement {
    crate::modals::dismiss_on_escape(close_new_project);
    let configure = signal(false);
    let query = signal(String::new());
    let matches = computed(move || {
        let term = query.get().trim().to_lowercase();
        let atomic = new_project_state().with(|s| s.template == ProjectTemplateKind::AtomicService);
        let mut options = ProjectTemplateKind::ALL
            .into_iter()
            .filter(|kind| (*kind == ProjectTemplateKind::AtomicService) == atomic)
            .map(|kind| Choice { kind, custom: None })
            .collect::<Vec<_>>();
        if !atomic {
            for ext in &crate::plugins::catalog().extensions {
                if let Some(template) = ext.project_template() {
                    options.push(Choice {
                        kind: ProjectTemplateKind::EmptyAbility,
                        custom: Some((ext.id.clone(), template.title)),
                    })
                }
            }
        }
        options.retain(|item| {
            term.is_empty()
                || item.label().to_lowercase().contains(&term)
                || item
                    .custom
                    .as_ref()
                    .map(|c| c.0.as_str())
                    .unwrap_or_else(|| item.kind.id())
                    .contains(&term)
        });
        options
    });
    dialog_surface(Lucide::FolderPlus, "modals.new_project_title")
        .child(
            view()
                .flex_1()
                .min_h(px(0.))
                .w_full()
                .px_6()
                .py_4()
                .flex_col()
                .gap_3()
                .child(
                    text(move || {
                        if configure.get() {
                            tr("modals.configure_project")()
                        } else {
                            tr("modals.choose_template")()
                        }
                    })
                    .text_size(px(18.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(|| theme().foreground),
                )
                .child(
                    when(move || configure.get(), configure_project)
                        .otherwise(move || choose_template(query, matches)),
                ),
        )
        .child(
            dialog_footer()
                .child(secondary_button(tr("modals.cancel"), close_new_project).min_w(px(80.)))
                .child(
                    secondary_button(tr("modals.previous"), move || configure.set(false))
                        .min_w(px(80.))
                        .disabled(move || !configure.get())
                        .style_when(move || !configure.get(), |s| s.opacity(0.48)),
                )
                .child(
                    when(
                        move || configure.get(),
                        || {
                            crate::controls::primary_button(tr("modals.create"), submit_new_project)
                                .min_w(px(80.))
                        },
                    )
                    .otherwise(move || {
                        crate::controls::primary_button(tr("modals.next"), move || {
                            configure.set(true)
                        })
                        .min_w(px(80.))
                        .disabled(move || matches.with(Vec::is_empty))
                        .style_when(move || matches.with(Vec::is_empty), |s| s.opacity(0.48))
                    }),
                ),
        )
}

pub fn new_project_modal() -> impl IntoElement {
    crate::windows::tool_window(
        "open-deveco-new-project",
        nsh_core::desktop::WindowKind::Dialog,
        (940., 626.),
        tr_string("modals.new_project_title"),
        store::show_new_project_modal,
        |open| {
            if !open {
                close_new_project()
            }
        },
        new_project_content,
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

static PENDING_CLONE_RX: Mutex<Option<(u64, Receiver<CloneOutcome>)>> = Mutex::new(None);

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
    Ok(PathBuf::from(parent).join(resolved_name))
}

fn close_clone_repo() {
    *PENDING_CLONE_RX.lock().unwrap_or_else(|e| e.into_inner()) = None;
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

    clone_state().update(|s| {
        s.busy = true;
        s.error = None;
        s.job_id = next_job;
    });

    let services = app_services();
    let (tx, rx) = mpsc::channel();
    *PENDING_CLONE_RX.lock().unwrap_or_else(|e| e.into_inner()) = Some((next_job, rx));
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
        let mut guard = PENDING_CLONE_RX.lock().unwrap_or_else(|e| e.into_inner());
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
    .auto_focus(true);
    let parent = styled_modal_input(
        move || draft.with(|s| s.parent_dir.clone()),
        |v| set_clone_parent_dir(v.to_owned()),
        |_| start_clone_repo(),
        "modals.clone_parent",
    )
    .flex_1();
    let browse = secondary_icon_button(Lucide::FolderOpen, tr("modals.browse"), move || {
        open_folder_picker(
            nsh_core::t!("modals.clone_parent"),
            draft.with_untracked(|s| s.parent_dir.clone()),
            set_clone_parent_dir,
        );
    });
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
    );
    let path = move || {
        draft.with(|s| {
            let dir = if s.dir_name.trim().is_empty() {
                derive_repo_dir_name(&s.repo_url).unwrap_or_default()
            } else {
                s.dir_name.trim().to_owned()
            };
            PathBuf::from(s.parent_dir.trim())
                .join(dir)
                .display()
                .to_string()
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
                        text(path)
                            .w_full()
                            .text_size(px(12.))
                            .text_color(|| theme().muted_foreground),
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
                s.language =
                    Some(crate::highlighter::editor_language_name(&full_path, language).into());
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
                if let Some(sig) = try_global::<LocalHistoryModalState>() {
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
            .flex_1()
            .when(is_put_label, |el| el.auto_focus(true));

            modal_backdrop(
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
                                            .child(lucide_icon(
                                                Lucide::RotateCcw,
                                                13.5,
                                                move || color(theme().primary_foreground),
                                            ))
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
        cloned: Vec<(String, PathBuf)>,
        clone_error: Option<String>,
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
                    ),
            )
            .child(new_project_modal())
            .child(clone_repo_modal())
            .child(local_history_modal())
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
        app.press("元服务")?;
        app.wait_for("Atomic Service (元服务)")?;
        app.press("应用")?;
        app.press("Rust Native (ohpm-rs)")?;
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
        assert_eq!(state.lock().unwrap().cloned[0].1, temp_dir.join("docs"));

        let _ = fs::remove_dir_all(&temp_dir);
        Ok(())
    }

    #[test]
    fn local_history_modal_renders_in_headless() -> Result<(), String> {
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

        Ok(())
    }
}
