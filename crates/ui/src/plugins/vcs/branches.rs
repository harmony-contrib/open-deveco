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
use nsh_base::{PopoverEvent, theme};
use vcs::{GitRef, RefKind};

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
    let field = element_ref();
    crate::controls::viewport::reveal_field(field);
    let (folder, sync) = (element_ref(), element_ref());
    if repositories::multi_roots() {
        popup_tabs(vec![field, folder, sync]);
    } else {
        popup_tabs(vec![field]);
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
    view()
        .w(px(375.))
        .flex_col()
        .p_1p5()
        .gap_1()
        .child(when(
            || !repositories::multi_roots() && store::git_branch().is_some(),
            || {
                let repo_name = store::git::selected()
                    .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
                    .unwrap_or_default();
                let has_repo = !repo_name.is_empty();
                view()
                    .w_full()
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
            },
        ))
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
                scroll().max_h(px(334.)).w_full().child(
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
                                            s.bg(move || item_background(selected.get() == i, true))
                                        })
                                        .on_press(move || choose(i))
                                        .child(lucide_icon(icon, 13.5, move || color(tone.color())))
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
}
