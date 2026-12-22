//! Branch chooser shared by the project header and the status bar.
//! Writes stay on the same reviewed operation path as the Git tool window.
use super::*;
use crate::{
    controls::{
        command_menu_action, field_frame, hint_tooltip, icon_menu_action, inline_input,
        item_background, lucide_icon, menu_divider, popup, popup_menu, popup_selection, popup_tabs,
    },
    i18n::tr_string,
    icons::{Lucide, Tone},
};
use nsh_base::{HandleEdge, PopoverEvent, resize_handle, theme};
use nsh_core::geometry::{Axis, Points};
use vcs::{GitRef, RefKind};

const POPUP_WIDTH: f32 = 375.;
const POPUP_MIN_WIDTH: f32 = 240.;
const POPUP_MIN_HEIGHT: f32 = 140.;
const POPUP_LIST_HEIGHT: f32 = 334.;
const POPUP_SCREEN_MARGIN: f32 = 16.;

#[derive(Clone, Copy, Debug, PartialEq)]
struct PopupSize {
    width: f32,
    height: f32,
}

#[derive(Clone, Copy, Default)]
struct PopupSizeState(Option<PopupSize>);

fn popup_size_state() -> Signal<PopupSizeState> {
    crate::projects::local::<PopupSizeState>()
}

fn popup_max_width() -> f32 {
    (nsh_core::element::window().width.0 - POPUP_SCREEN_MARGIN).max(120.)
}

fn popup_max_height() -> f32 {
    (nsh_core::element::window().height.0 - POPUP_SCREEN_MARGIN).max(120.)
}

fn popup_width(custom: Option<PopupSize>) -> f32 {
    let max = popup_max_width();
    custom
        .map_or(POPUP_WIDTH, |size| size.width)
        .clamp(POPUP_MIN_WIDTH.min(max), max)
}

fn popup_height(size: PopupSize) -> f32 {
    let max = popup_max_height();
    size.height.clamp(POPUP_MIN_HEIGHT.min(max), max)
}

fn current_popup_size(state: Signal<PopupSizeState>, measured: Signal<(f32, f32)>) -> PopupSize {
    if let Some(size) = state.with(|s| s.0) {
        return size;
    }
    let (width, height) = measured.get_untracked();
    PopupSize {
        width: if width > 0. { width } else { POPUP_WIDTH },
        height: if height > 0. { height } else { 260. },
    }
}

pub(crate) fn branch_menu(room: Memo<f32>) -> AnyElement {
    let active_repo =
        computed(|| store::git::selected().is_some() || store::git_branch().is_some());
    when(move || active_repo.get(), move || chooser(Some(room)))
        .otherwise(move || vcs_setup_menu(room))
        .into_element()
}
pub(crate) fn status_menu() -> AnyElement {
    chooser(None)
}

fn vcs_setup_menu(room: Memo<f32>) -> AnyElement {
    popup_menu()
        .trigger(
            view()
                .test_id("toolbar.vcs")
                .accessible(true)
                .focusable(true)
                .cursor_pointer()
                .label(tr("vcs.toolbar_label"))
                .min_w(px(0.))
                .overflow_hidden()
                .max_w(move || px(((room.get() - 640.) * 0.45).clamp(64., 168.)))
                .h(px(30.))
                .px_2()
                .flex_row()
                .items_center()
                .gap_1p5()
                .rounded(|| theme().radius)
                .hover(|s| s.bg(|| theme().accent))
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                .tooltip(hint_tooltip(tr("vcs.enable_hint")))
                .child(lucide_icon(Lucide::GitBranch, 15., || {
                    color(theme().muted_foreground)
                }))
                .child(
                    text(tr("vcs.toolbar_label"))
                        .min_w(px(0.))
                        .flex_shrink(1.)
                        .truncate()
                        .text_size(px(13.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(|| theme().foreground),
                )
                .child(lucide_icon(Lucide::ChevronDown, 11., || {
                    color(theme().muted_foreground)
                })),
        )
        .child(icon_menu_action(
            Some(Lucide::FolderGit2),
            tr("vcs.init"),
            None,
            crate::plugins::vcs::open,
        ))
        .child(command_menu_action(
            Some(Lucide::GitGraph),
            "vcs.open",
            || crate::plugins::vcs::graph::open(None),
        ))
        .child(icon_menu_action(
            Some(Lucide::FolderPlus),
            tr("vcs.attach"),
            None,
            store::attach_folders,
        ))
        .child(icon_menu_action(
            Some(Lucide::RefreshCw),
            tr("vcs.refresh_roots"),
            None,
            store::git::rescan,
        ))
        .child(menu_divider())
        .child(command_menu_action(
            Some(Lucide::Settings),
            "menu.settings",
            store::open_preferences,
        ))
        .into_element()
}

fn chooser(room: Option<Memo<f32>>) -> AnyElement {
    let shown = signal(false);
    let top = room.is_some();
    let label = move || store::git_branch().unwrap_or_else(|| "HEAD".into());
    popup(if top {
        Placement::Bottom
    } else {
        Placement::Top
    })
    .open(move || Some(shown.get()))
    .on_open_change(move |event: &PopoverEvent| {
        if let PopoverEvent::OpenChange(v, _) = event {
            if *v {
                store::hide_signature();
                store::git::refresh()
            }
            shown.set(*v);
        }
    })
    .trigger(
        view()
            .test_id(if top {
                "toolbar.branch"
            } else {
                "status-branch"
            })
            .accessible(true)
            .focusable(true)
            .cursor_pointer()
            .flex_row()
            .items_center()
            .gap_1p5()
            .px(px(if top { 8. } else { 6. }))
            .h(px(if top { 30. } else { 20. }))
            .rounded(move || if top { theme().radius } else { px(4.) })
            .hover(|s| s.bg(|| theme().accent))
            .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
            .tooltip(hint_tooltip(move || {
                let branch = label();
                if let Some(root) = store::git::selected() {
                    SharedString::from(format!(
                        "{branch}  ·  {}",
                        open_deveco_core::path::display_path(&root)
                    ))
                } else {
                    SharedString::from(branch)
                }
            }))
            .child(lucide_icon(
                Lucide::GitBranch,
                if top { 15. } else { 13.5 },
                || {
                    color(if store::git::merging() {
                        crate::theme::warning()
                    } else {
                        theme().muted_foreground
                    })
                },
            ))
            .child(
                text(label)
                    .max_w(move || {
                        px(room.map_or(86., |m| ((m.get() - 640.) * 0.45).clamp(64., 160.)))
                    })
                    .truncate()
                    .text_size(px(if top { 13.5 } else { 12. }))
                    .font_weight(if top {
                        FontWeight::MEDIUM
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(|| theme().foreground),
            )
            .child(lucide_icon(
                if top {
                    Lucide::ChevronDown
                } else {
                    Lucide::ChevronUp
                },
                11.,
                || color(theme().muted_foreground),
            )),
    )
    .child(when(
        move || shown.get(),
        move || {
            list(shown, store::git::references, |op| {
                begin(Provider::git(), op)
            })
        },
    ))
    .into_element()
}

#[derive(Clone, PartialEq, Eq)]
enum Choice {
    Branch(GitRef),
    Action(&'static str),
}
impl Choice {
    fn icon(&self) -> (Lucide, Tone) {
        match self {
            Self::Branch(r) if r.kind == RefKind::Remote => (Lucide::Globe, Tone::Neutral),
            Self::Branch(_) => (Lucide::GitBranch, Tone::Accent),
            Self::Action("vcs.conflict_list") => (Lucide::GitMerge, Tone::Warning),
            Self::Action("vcs.abort") => (Lucide::OctagonX, Tone::Error),
            Self::Action("vcs.pull") => (Lucide::ArrowDownToLine, Tone::Neutral),
            Self::Action("vcs.fetch") => (Lucide::Download, Tone::Neutral),
            Self::Action("vcs.push") => (Lucide::ArrowUpFromLine, Tone::Neutral),
            Self::Action("vcs.create") => (Lucide::Plus, Tone::Accent),
            Self::Action("vcs.update") => (Lucide::RefreshCw, Tone::Neutral),
            Self::Action("vcs.manage_remotes") => (Lucide::Globe, Tone::Neutral),
            Self::Action("vcs.operations") => (Lucide::SlidersHorizontal, Tone::Neutral),
            Self::Action("vcs.annotate" | "vcs.hide_annotations") => (Lucide::Eye, Tone::Neutral),
            Self::Action("vcs.status") => (Lucide::GitCommitHorizontal, Tone::Neutral),
            Self::Action(_) => (Lucide::GitGraph, Tone::Neutral),
        }
    }
    fn title(&self) -> SharedString {
        match self {
            Self::Action("vcs.status") => tr("vcs.commit_tab")(),
            Self::Action(k) => tr(k)(),
            Self::Branch(r) => r.name.clone().into(),
        }
    }
    fn section(&self) -> Option<&'static str> {
        match self {
            Self::Branch(r) if r.kind == RefKind::Local => Some("vcs.local"),
            Self::Branch(_) => Some("vcs.remotes"),
            _ => None,
        }
    }
    fn run(&self, dispatch: impl Fn(Operation)) {
        let op = match self {
            Self::Branch(r) if r.kind == RefKind::Remote => Operation::Track {
                name: r.name.clone(),
            },
            Self::Branch(r) => Operation::SwitchBranch {
                name: r.name.clone(),
            },
            Self::Action("vcs.update" | "vcs.manage_remotes" | "vcs.operations") => {
                let page = match self {
                    Self::Action("vcs.update") => workflows::Dialog::Update,
                    Self::Action("vcs.manage_remotes") => workflows::Dialog::Remotes,
                    _ => workflows::Dialog::Operations,
                };
                workflows::show(page);
                return;
            }
            Self::Action("vcs.fetch") => Operation::Fetch,
            Self::Action("vcs.pull") => Operation::Pull,
            Self::Action("vcs.push") => Operation::Push,
            Self::Action("vcs.abort") => Operation::AbortMerge,
            Self::Action("vcs.conflict_list") => {
                open();
                merge::show_conflicts();
                return;
            }
            Self::Action("vcs.branches") => Operation::Branches,
            Self::Action("vcs.status") => Operation::Status,
            Self::Action(_) => {
                store::git::toggle_annotation();
                return;
            }
        };
        dispatch(op);
    }
}

fn choices(
    query: &str,
    current: &str,
    refs: Vec<GitRef>,
    merging: bool,
    annotated: bool,
) -> Vec<Choice> {
    let q = query.trim().to_lowercase();
    let mut rows = Vec::new();
    if q.is_empty() {
        if merging {
            rows.extend(["vcs.conflict_list", "vcs.abort"].map(Choice::Action))
        }
        rows.extend(
            [
                "vcs.update",
                "vcs.status",
                "vcs.push",
                "vcs.create",
                "vcs.pull",
                "vcs.fetch",
                "vcs.manage_remotes",
                "vcs.operations",
            ]
            .map(Choice::Action),
        );
    }
    for kind in [RefKind::Local, RefKind::Remote] {
        rows.extend(
            refs.iter()
                .filter(|r| {
                    r.kind == kind
                        && (kind != RefKind::Local || r.name != current)
                        && r.name.to_lowercase().contains(&q)
                })
                .cloned()
                .map(Choice::Branch),
        );
    }
    if q.is_empty() {
        rows.extend(
            [
                if annotated {
                    "vcs.hide_annotations"
                } else {
                    "vcs.annotate"
                },
                "vcs.branches",
            ]
            .map(Choice::Action),
        );
    }
    rows
}

fn list(
    shown: Signal<bool>,
    refs: impl Fn() -> Vec<GitRef> + Copy + 'static,
    dispatch: impl Fn(Operation) + Copy + 'static,
) -> impl IntoElement {
    let query = signal(String::new());
    let creating = signal(false);
    let rows = computed(move || {
        // The selected branch may still need to be checked out in other roots.
        let current = if repositories::enabled() {
            String::new()
        } else {
            store::git_branch().unwrap_or_default()
        };
        choices(
            &query.get(),
            &current,
            refs(),
            store::git::merging(),
            store::git::annotated(),
        )
    });
    let selected = popup_selection(move || rows.with(Vec::len));
    let size = popup_size_state();
    let measured = signal((0.0_f32, 0.0_f32));
    let resized_from = stored(PopupSize {
        width: POPUP_WIDTH,
        height: 0.,
    });
    let field = element_ref();
    crate::controls::viewport::reveal_field(field);
    let (folder, sync, settings) = (element_ref(), element_ref(), element_ref());
    if repositories::multi_roots() {
        popup_tabs(vec![field, folder, sync, settings]);
    } else {
        popup_tabs(vec![field, settings]);
    }
    let choose = move |index: usize| {
        let Some(choice) = rows.with(|v| v.get(index).cloned()) else {
            return;
        };
        if choice == Choice::Action("vcs.create") {
            creating.set(true);
            field.focus();
        } else {
            shown.set(false);
            choice.run(dispatch);
        }
    };
    let branch_card = move || !repositories::multi_roots() && store::git_branch().is_some();
    let settings_menu = popup_menu()
        .trigger(
            view()
                .element_ref(&settings)
                .test_id("branch.settings")
                .accessible(true)
                .label(tr("vcs.branch_settings"))
                .focusable(true)
                .cursor_pointer()
                .w(px(24.))
                .h(px(24.))
                .flex_row()
                .items_center()
                .justify_center()
                .rounded(px(4.))
                .hover(|s| s.bg(|| theme().accent))
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                .tooltip(hint_tooltip(tr("vcs.branch_settings")))
                .child(lucide_icon(Lucide::Settings, 14., || {
                    color(theme().muted_foreground)
                })),
        )
        .child(
            icon_menu_action(
                Some(Lucide::Scan),
                tr("vcs.restore_popup_size"),
                None,
                move || size.set(PopupSizeState(None)),
            )
            .test_id("branch.restore_popup_size")
            .disabled(move || size.with(|s| s.0.is_none())),
        );
    let width_handle = resize_handle()
        .axis(Axis::Horizontal)
        .edge(HandleEdge::Trailing)
        .accessibility_label(tr("vcs.resize_popup_width"))
        .on_drag_start(move || {
            resized_from.replace(current_popup_size(size, measured));
        })
        .on_drag_move(move |offset: &Points| {
            let from = resized_from.get();
            let max = popup_max_width();
            let width = (from.width + offset.0).clamp(POPUP_MIN_WIDTH.min(max), max);
            let height = popup_height(PopupSize {
                width: from.width,
                height: from.height,
            });
            size.set(PopupSizeState(Some(PopupSize { width, height })));
        })
        .child(
            view()
                .w(px(1.))
                .h_full()
                .app_class("bg-transparent group-hover:bg-border group-active:bg-primary"),
        );
    let height_handle = resize_handle()
        .axis(Axis::Vertical)
        .edge(HandleEdge::Trailing)
        .accessibility_label(tr("vcs.resize_popup_height"))
        .on_drag_start(move || {
            resized_from.replace(current_popup_size(size, measured));
        })
        .on_drag_move(move |offset: &Points| {
            let from = resized_from.get();
            let max = popup_max_height();
            let height = (from.height + offset.0).clamp(POPUP_MIN_HEIGHT.min(max), max);
            let width = popup_width(Some(PopupSize {
                width: from.width,
                height: from.height,
            }));
            size.set(PopupSizeState(Some(PopupSize { width, height })));
        })
        .child(
            view()
                .w_full()
                .h(px(1.))
                .app_class("bg-transparent group-hover:bg-border group-active:bg-primary"),
        );
    view()
        .relative()
        .test_id("branch.popup")
        .w(move || px(popup_width(size.with(|s| s.0))))
        .h(move || match size.with(|s| s.0) {
            Some(size) => Length::from(px(popup_height(size))),
            None => Length::Auto,
        })
        .max_h(move || Length::from(px(popup_max_height())))
        .on_layout(move |bounds: &Bounds<Points>| {
            let next = (bounds.size.width.0, bounds.size.height.0);
            if measured.get_untracked() != next {
                measured.set(next);
            }
        })
        .flex_col()
        .p_1p5()
        .gap_1()
        .overflow_hidden()
        .child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .gap_1()
                .child(when(branch_card, || {
                    let repo_name = store::git::selected()
                        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
                        .unwrap_or_default();
                    let has_repo = !repo_name.is_empty();
                    view()
                        .flex_1()
                        .min_w(px(0.))
                        .px_2()
                        .py_1()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .rounded(px(4.))
                        .bg(|| theme().card)
                        .child(
                            view()
                                .flex_1()
                                .min_w(px(0.))
                                .flex_row()
                                .items_center()
                                .gap_1p5()
                                .child(lucide_icon(Lucide::GitBranch, 13.5, || color(theme().ring)))
                                .child(
                                    text(|| store::git_branch().unwrap_or_default())
                                        .min_w(px(0.))
                                        .truncate()
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(|| theme().foreground),
                                ),
                        )
                        .child(when(
                            move || has_repo,
                            move || {
                                text(SharedString::from(repo_name.clone()))
                                    .max_w(px(110.))
                                    .truncate()
                                    .text_size(px(11.))
                                    .text_color(|| theme().muted_foreground)
                            },
                        ))
                }))
                .child(when(move || !branch_card(), || view().flex_1()))
                .child(settings_menu),
        )
        .child(when(repositories::multi_roots, move || {
            repositories::controls(folder, sync)
        }))
        .child(when(
            move || creating.get() && repositories::enabled(),
            || {
                text(tr("sync_repos.create"))
                    .px_2()
                    .text_size(px(12.))
                    .text_color(|| theme().muted_foreground)
            },
        ))
        .child(
            field_frame()
                .h(px(28.))
                .child(lucide_icon(Lucide::Search, 13.5, || {
                    color(theme().muted_foreground)
                }))
                .child(
                    inline_input()
                        .element_ref(&field)
                        .test_id("branch-search")
                        .flex_1()
                        .h_full()
                        .auto_focus(true)
                        .placeholder(move || {
                            tr_string(if creating.get() {
                                "vcs.branch_name"
                            } else {
                                "inline.branches"
                            })()
                        })
                        .on_change(move |s: &str| {
                            query.set(s.to_owned());
                            selected.set(0)
                        })
                        .on_submit(move |value: &str| {
                            if creating.get_untracked() {
                                if !value.trim().is_empty() {
                                    shown.set(false);
                                    dispatch(Operation::CreateBranch {
                                        name: value.trim().to_owned(),
                                    })
                                }
                            } else {
                                choose(selected.get_untracked())
                            }
                        }),
                ),
        )
        .child(when(
            move || !creating.get(),
            move || {
                scroll()
                    .style_when(
                        move || size.with(|s| s.0.is_some()),
                        |s| s.flex_1().min_h(px(0.)),
                    )
                    .max_h(move || {
                        let max = popup_max_height();
                        let height = match size.with(|s| s.0) {
                            Some(size) => popup_height(size),
                            None => POPUP_LIST_HEIGHT.min((max - 110.).max(60.)),
                        };
                        px(height)
                    })
                    .w_full()
                    .child(
                        view()
                            .flex_col()
                            .w_full()
                            .child(when(
                                move || rows.with(Vec::is_empty),
                                || {
                                    text(tr("inline.empty"))
                                        .p_2()
                                        .text_size(px(12.))
                                        .text_color(|| theme().muted_foreground)
                                },
                            ))
                            .child(dynamic(move || {
                                let mut prev = None;
                                let mut result = vec![];
                                for (i, row) in rows.get().into_iter().enumerate() {
                                    if row.section() != prev {
                                        if i > 0 {
                                            result.push(
                                                view()
                                                    .h(px(1.))
                                                    .my_1()
                                                    .bg(|| theme().border)
                                                    .into_element(),
                                            );
                                        }
                                        prev = row.section();
                                        if let Some(key) = prev {
                                            result.push(
                                                text(tr(key))
                                                    .px_2()
                                                    .py_1()
                                                    .text_size(px(11.5))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(|| theme().muted_foreground)
                                                    .into_element(),
                                            )
                                        }
                                    }
                                    let (icon, tone) = row.icon();
                                    let anchor = element_ref();
                                    effect(move || {
                                        if selected.get() == i {
                                            anchor.reveal(Default::default())
                                        }
                                    });
                                    result.push(
                                        crate::controls::button()
                                            .element_ref(&anchor)
                                            .test_id(&format!("branch-item-{i}"))
                                            .h(px(27.))
                                            .w_full()
                                            .px_2()
                                            .flex_row()
                                            .items_center()
                                            .gap_2()
                                            .rounded(px(4.))
                                            .cursor_pointer()
                                            .justify_start()
                                            .bg(move || item_background(selected.get() == i, false))
                                            .hover(move |s| {
                                                s.bg(move || {
                                                    item_background(selected.get() == i, true)
                                                })
                                            })
                                            .on_press(move || choose(i))
                                            .child(lucide_icon(icon, 13.5, move || {
                                                color(tone.color())
                                            }))
                                            .child(
                                                text(row.title())
                                                    .min_w(px(0.))
                                                    .flex_1()
                                                    .truncate()
                                                    .text_size(px(12.5))
                                                    .text_color(|| theme().popover_foreground),
                                            )
                                            .into_element(),
                                    );
                                }
                                result
                            })),
                    )
            },
        ))
        .child(
            view()
                .w_full()
                .pt_1()
                .border_t_1()
                .border_color(|| theme().border)
                .child(
                    crate::controls::button()
                        .h(px(27.))
                        .w_full()
                        .flex_row()
                        .items_center()
                        .justify_start()
                        .gap_2()
                        .px_2()
                        .rounded(px(4.))
                        .cursor_pointer()
                        .hover(|s| s.bg(|| theme().accent))
                        .on_press(move || {
                            shown.set(false);
                            crate::plugins::vcs::graph::open(None);
                        })
                        .child(lucide_icon(Lucide::GitGraph, 13.5, || color(theme().ring)))
                        .child(
                            text(tr("inline.open_git"))
                                .text_size(px(12.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(|| theme().ring),
                        ),
                ),
        )
        .child(width_handle)
        .child(height_handle)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[component]
    fn Picker() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        let op = signal(String::new());
        let shown = signal(true);
        view()
            .child(list(
                shown,
                || {
                    vec![
                        GitRef {
                            kind: RefKind::Local,
                            name: "review/ui".into(),
                        },
                        GitRef {
                            kind: RefKind::Remote,
                            name: "origin/review/ui".into(),
                        },
                    ]
                },
                move |operation| {
                    op.set(match operation {
                        Operation::SwitchBranch { name } => format!("Local {name}"),
                        Operation::Track { name } => format!("Track {name}"),
                        _ => "Unexpected action".to_owned(),
                    })
                },
            ))
            .child(text(move || op.get()))
    }

    #[test]
    fn keyboard_selects_the_matching_branch_and_operation() -> Result<(), String> {
        for (key, result) in [
            ("down", "Track origin/review/ui"),
            ("up", "Local review/ui"),
        ] {
            let mut app = nsh_testing::Headless::start(nsh_engine::EngineConfig::new(
                nsh_testing::windowed_root::<Picker>(),
            ))
            .unwrap();
            app.wait_for("id:branch-search")?;
            app.type_text("id:branch-search", "REVIEW")?;
            app.wait_for("origin/review/ui")?;
            app.press_key("down")?;
            if key == "up" {
                app.press_key("up")?;
            }
            app.press_key("enter")?;
            app.wait_for(result)?;
        }
        Ok(())
    }

    #[test]
    fn search_separates_local_and_tracking_refs() {
        let make = |name: &str, kind| GitRef {
            name: name.into(),
            kind,
        };
        let local = make("topic/Upper", RefKind::Local);
        let remote = make("origin/topic/Upper", RefKind::Remote);
        let found = choices(
            "UPPER",
            "upper",
            vec![
                remote.clone(),
                make("upper", RefKind::Local),
                make("upper", RefKind::Tag),
                local.clone(),
            ],
            false,
            false,
        );
        assert!(found == vec![Choice::Branch(local), Choice::Branch(remote)]);
    }

    use nsh_core::geometry::point;
    use std::time::Duration;

    fn popup_test() -> nsh_testing::Headless {
        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Picker>());
        config.viewport = nsh_engine::Size::new(px(1000.), px(700.));
        nsh_testing::Headless::start(config).expect("branch popup")
    }

    fn popup_bounds(app: &nsh_testing::Headless) -> Result<Bounds<Points>, String> {
        app.screen()
            .layout("id:branch.popup")?
            .map(|view| view.bounds)
            .ok_or_else(|| "branch popup is not laid out".to_owned())
    }

    fn open_settings(app: &mut nsh_testing::Headless) -> Result<(), String> {
        app.press("Settings")?;
        app.wait_for("Restore Popup Size")?;
        Ok(())
    }

    #[test]
    fn resize_restores_default_size_without_losing_search_or_selection() -> Result<(), String> {
        let mut app = popup_test();
        app.wait_for("id:branch.popup")?;
        let initial = popup_bounds(&app)?;
        assert_eq!(initial.size.width, px(375.));

        app.type_text("id:branch-search", "REVIEW")?;
        app.wait_for("origin/review/ui")?;
        app.press_key("down")?;
        let baseline = popup_bounds(&app)?;

        open_settings(&mut app)?;
        assert!(!app.screen().enabled("branch.restore_popup_size")?);
        app.press_key("escape")?;
        app.wait_for_gone("Restore Popup Size", Duration::from_secs(1))?;

        app.drag(
            "label:Resize Branch Popup Width",
            point(px(64.), px(0.)),
            Default::default(),
        )?;
        app.drag(
            "label:Resize Branch Popup Height",
            point(px(0.), px(48.)),
            Default::default(),
        )?;
        let resized = popup_bounds(&app)?;
        assert!(resized.size.width > baseline.size.width + px(50.));
        assert!(resized.size.height > baseline.size.height + px(30.));

        open_settings(&mut app)?;
        assert!(app.screen().enabled("branch.restore_popup_size")?);
        app.press("branch.restore_popup_size")?;
        app.wait_for_gone("Restore Popup Size", Duration::from_secs(1))?;
        let restored = popup_bounds(&app)?;
        assert_eq!(restored.size.width, baseline.size.width);
        assert_eq!(restored.size.height, baseline.size.height);
        assert_eq!(app.screen().input_text("id:branch-search")?, Some("REVIEW"));

        app.type_text("id:branch-search", "")?;
        app.press_key("enter")?;
        app.wait_for("Track origin/review/ui")?;
        Ok(())
    }

    #[test]
    fn settings_restore_is_keyboard_accessible_and_escape_keeps_the_popup() -> Result<(), String> {
        let mut app = popup_test();
        app.wait_for("id:branch.popup")?;
        let initial = popup_bounds(&app)?;
        app.type_text("id:branch-search", "REVIEW")?;
        app.press_key("shift+tab")?;
        app.press_key("enter")?;
        app.wait_for("Restore Popup Size")?;
        assert!(!app.screen().enabled("branch.restore_popup_size")?);
        app.press_key("escape")?;
        app.wait_for_gone("Restore Popup Size", Duration::from_secs(1))?;
        assert!(app.screen().layout("id:branch.popup")?.is_some());

        app.drag(
            "label:Resize Branch Popup Width",
            point(px(40.), px(0.)),
            Default::default(),
        )?;
        assert!(popup_bounds(&app)?.size.width > initial.size.width);
        app.press_key("enter")?;
        app.wait_for("Restore Popup Size")?;
        assert!(app.screen().enabled("branch.restore_popup_size")?);
        app.press_key("enter")?;
        app.wait_for_gone("Restore Popup Size", Duration::from_secs(1))?;
        assert_eq!(popup_bounds(&app)?.size.width, initial.size.width);
        assert_eq!(app.screen().input_text("id:branch-search")?, Some("REVIEW"));
        Ok(())
    }

    #[test]
    fn resized_popup_stays_reachable_when_the_window_shrinks() -> Result<(), String> {
        let mut app = popup_test();
        app.wait_for("id:branch.popup")?;
        app.drag(
            "label:Resize Branch Popup Width",
            point(px(500.), px(0.)),
            Default::default(),
        )?;
        app.drag(
            "label:Resize Branch Popup Height",
            point(px(0.), px(400.)),
            Default::default(),
        )?;
        let viewport = (480_f32, 360_f32);
        app.set_viewport(nsh_engine::Size::new(px(viewport.0), px(viewport.1)))?;
        let fitted = popup_bounds(&app)?;
        assert!(fitted.size.width <= px(viewport.0 - POPUP_SCREEN_MARGIN));
        assert!(fitted.size.height <= px(viewport.1 - POPUP_SCREEN_MARGIN));
        assert!(fitted.origin.x.0 + fitted.size.width.0 <= viewport.0);
        assert!(fitted.origin.y.0 + fitted.size.height.0 <= viewport.1);

        open_settings(&mut app)?;
        assert!(app.screen().enabled("branch.restore_popup_size")?);
        app.press("branch.restore_popup_size")?;
        app.wait_for_gone("Restore Popup Size", Duration::from_secs(1))?;
        let restored = popup_bounds(&app)?;
        assert_eq!(restored.size.width, px(375.));
        assert!(restored.origin.x.0 + restored.size.width.0 <= viewport.0);
        assert!(restored.origin.y.0 + restored.size.height.0 <= viewport.1);
        Ok(())
    }
}
