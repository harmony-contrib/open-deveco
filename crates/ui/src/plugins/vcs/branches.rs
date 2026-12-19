//! Branch chooser shared by the project header and the status bar.
//! Writes stay on the same reviewed operation path as the Git tool window.
use super::*;
use crate::{
    controls::{lucide_icon, popup, popup_selection, popup_tabs, text_field},
    i18n::tr_string,
    icons::Lucide,
};
use nsh_base::{PopoverEvent, theme};
use vcs::{GitRef, RefKind};

pub(crate) fn branch_menu(room: Memo<f32>) -> AnyElement {
    chooser(Some(room))
}
pub(crate) fn status_menu() -> AnyElement {
    chooser(None)
}

fn chooser(room: Option<Memo<f32>>) -> AnyElement {
    let shown = signal(false);
    let top = room.is_some();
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
            .flex_row()
            .items_center()
            .gap_1()
            .px_1p5()
            .h(px(if top { 28. } else { 20. }))
            .rounded(px(4.))
            .hover(|s| s.bg(|| theme().accent))
            .child(lucide_icon(Lucide::GitBranch, 15., || {
                color(theme().muted_foreground)
            }))
            .child(
                text(|| store::git_branch().unwrap_or_default())
                    .max_w(move || {
                        px(room.map_or(86., |m| ((m.get() - 640.) * 0.45).clamp(44., 112.)))
                    })
                    .truncate()
                    .text_size(px(if top { 13.5 } else { 12. }))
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
    fn title(&self) -> SharedString {
        match self {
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
                "vcs.pull",
                "vcs.fetch",
                "vcs.push",
                "vcs.create",
                "vcs.update",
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
                "vcs.status",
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
        choices(
            &query.get(),
            &store::git_branch().unwrap_or_default(),
            refs(),
            store::git::merging(),
            store::git::annotated(),
        )
    });
    let selected = popup_selection(move || rows.with(Vec::len));
    let field = element_ref();
    crate::controls::viewport::reveal_field(field);
    popup_tabs(vec![field]);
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
        .w(px(308.))
        .flex_col()
        .p_1()
        .gap_1()
        .child(
            text_field()
                .element_ref(&field)
                .test_id("branch-search")
                .h(px(28.))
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
                            || text(tr("inline.empty")).p_2().text_size(px(12.)),
                        ))
                        .child(dynamic(move || {
                            let mut prev = None;
                            let mut result = vec![];
                            for (i, row) in rows.get().into_iter().enumerate() {
                                if row.section() != prev {
                                    prev = row.section();
                                    if let Some(key) = prev {
                                        result.push(
                                            text(tr(key))
                                                .px_2()
                                                .py_1()
                                                .text_size(px(11.5))
                                                .text_color(|| theme().muted_foreground)
                                                .into_element(),
                                        )
                                    }
                                }
                                let anchor = element_ref();
                                effect(move || {
                                    if selected.get() == i {
                                        anchor.reveal(Default::default())
                                    }
                                });
                                result.push(
                                    nsh_base::button()
                                        .element_ref(&anchor)
                                        .test_id(&format!("branch-item-{i}"))
                                        .h(px(25.))
                                        .w_full()
                                        .px_2()
                                        .rounded(px(4.))
                                        .justify_start()
                                        .style_when(
                                            move || selected.get() == i,
                                            |s| s.bg(|| theme().accent),
                                        )
                                        .hover(|s| s.bg(|| theme().accent))
                                        .on_press(move || choose(i))
                                        .child(text(row.title()).truncate().text_size(px(13.)))
                                        .into_element(),
                                );
                            }
                            result
                        })),
                )
            },
        ))
        .child(
            nsh_base::button()
                .h(px(26.))
                .w_full()
                .justify_start()
                .px_2()
                .hover(|s| s.bg(|| theme().accent))
                .on_press(move || {
                    shown.set(false);
                    open()
                })
                .child(
                    text(tr("inline.open_git"))
                        .text_size(px(12.5))
                        .text_color(|| theme().ring),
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
