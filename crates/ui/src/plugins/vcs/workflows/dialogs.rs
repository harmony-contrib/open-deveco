use super::*;
use crate::controls::{
    labeled_checkbox, lucide_icon, menu_action, modal_backdrop, modal_shell, tab_item, text_field,
};
use crate::i18n::tr_string;
use nsh_core::LineHeight;

#[derive(Default, Clone)]
struct FocusedCheckoutPreview(u64);

fn clear_checkout_feedback() {
    let flow = crate::projects::local::<CheckoutFlow>();
    if flow.with_untracked(|c| c.error.is_some() || c.preview.is_some()) {
        flow.update(|c| {
            c.error = None;
            c.preview = None;
        });
    }
}

fn checkout_busy() -> bool {
    crate::projects::local::<CheckoutFlow>().with(|c| c.busy)
}

fn input(key: &'static str, get: fn(&Fields) -> &str, set: fn(&mut Fields, String)) -> AnyElement {
    let fields = crate::projects::local::<Fields>();
    let page = crate::projects::local::<Route>().with_untracked(|r| r.page);
    let focus = match page {
        Dialog::DefineRemote => {
            if fields.with_untracked(|f| f.name.is_empty()) {
                "vcs.remote_name"
            } else {
                "vcs.remote_url"
            }
        }
        Dialog::Tag => "vcs.tag_name",
        Dialog::NewWorktree => "vcs.tree_name",
        _ => key,
    };
    view()
        .w_full()
        .flex_row()
        .gap_2()
        .items_center()
        .child(
            text(tr(key))
                .w(px(140.))
                .text_size(px(12.))
                .text_color(|| theme().foreground),
        )
        .child(
            text_field()
                .test_id(&format!("git.form.{key}"))
                .auto_focus(key == focus)
                .label(tr(key))
                // Retain the cursor when validation blocks Enter. A successful
                // approval dismisses the form and restores the previous focus.
                .submit_behavior(SubmitBehavior::Submit)
                .on_submit(move |_: &str| approve(page))
                .flex_1()
                .h(px(28.))
                .min_w(px(0.))
                .max_length(4096)
                .placeholder(tr_string(key))
                .value(move || fields.with(|s| get(s).to_string()))
                .on_change(move |v: &str| {
                    if page == Dialog::Checkout {
                        clear_checkout_feedback();
                    }
                    fields.update(|s| set(s, v.into()));
                }),
        )
        .into_element()
}

fn name(key: &'static str) -> AnyElement {
    input(key, |s| &s.name, |s, v| s.name = v)
}

fn reference() -> AnyElement {
    let page = crate::projects::local::<Route>().with_untracked(|r| r.page);
    let mut list = view().w_full().flex_col().gap_1().child(input(
        "vcs.revision",
        |s| &s.reference,
        |s, v| s.reference = v,
    ));
    let mut items = Vec::new();
    for item in store::git::references() {
        let text = item.name;
        let full = format!(
            "refs/{}/{}",
            match item.kind {
                vcs::RefKind::Local => "heads",
                vcs::RefKind::Remote => "remotes",
                vcs::RefKind::Tag => "tags",
            },
            text
        );
        items.push(
            menu_action(SharedString::from(full.clone()), move || {
                if page == Dialog::Checkout {
                    clear_checkout_feedback();
                }
                crate::projects::local::<Fields>().update(|s| s.reference = full.clone());
            })
            .into_element(),
        );
    }
    if !items.is_empty() {
        list = list.child(crate::controls::top_menu(tr("vcs.choose_ref"), items));
    }
    list.into_element()
}

fn flag(key: &'static str) -> AnyElement {
    let fields = crate::projects::local::<Fields>();
    option_checkbox(
        key,
        move || fields.with(|s| s.flag),
        move |v| fields.update(|s| s.flag = v),
    )
    .into_element()
}

fn button_row() -> View {
    view().w_full().flex_row().gap_2().items_center()
}

fn message(value: String) -> AnyElement {
    text(SharedString::from(value))
        .w_full()
        .text_size(px(12.))
        .text_color(|| theme().destructive)
        .into_element()
}

fn link(value: String, run: impl Fn() + 'static) -> AnyElement {
    crate::controls::button()
        .w_full()
        .min_w(px(0.))
        .h(px(27.))
        .px_2()
        .rounded(px(4.))
        .hover(|s| s.bg(|| theme().accent))
        .on_press(run)
        .child(
            text(SharedString::from(value))
                .w_full()
                .text_left()
                .truncate()
                .text_size(px(12.5))
                .text_color(|| theme().foreground),
        )
        .into_element()
}

fn execute(flow: Workflow) {
    if writing() {
        return;
    }
    close();
    begin(Provider::git(), Operation::Workflow(flow));
}

fn operations() -> View {
    // Keep commands that need a current file out of the list when no
    // repository owns the editor. Every entry dispatches the real action.
    type Command = (&'static str, Option<&'static str>, Box<dyn Fn()>);
    let mut actions = Vec::<Command>::new();
    // Capture the command set at opening. Background status and editor
    // notifications share the IDE signal, but must not rebuild this menu.
    let file = untracked(menus::active_file_available);
    let mut add = |key: &'static str, keys: Option<&'static str>, action: fn()| {
        actions.push((
            key,
            keys,
            Box::new(move || {
                close();
                action();
            }),
        ));
    };
    add("vcs.commit_tab", None, open);
    if file {
        add("vcs.commit_file", None, || {
            menus::active_operation("vcs.commit_file")
        });
        add("vcs.rollback_file", Some("mod+alt+z"), || {
            menus::active_operation("vcs.discard")
        });
        add("tab_menu.git_history", None, || {
            menus::active_operation("tab_menu.git_history")
        });
        add("vcs.annotate", None, store::git::toggle_annotation);
        add("vcs.show_diff", Some("mod+d"), || {
            menus::active_operation("tab_menu.git_compare")
        });
    }
    add("vcs.branches", None, || graph::open(None));
    add("vcs.push", Some("mod+shift+k"), push);
    add("vcs.stash", None, || show(Dialog::Stash));
    add("vcs.unstash", None, || saved_list(false));
    add("vcs.worktrees", None, || show(Dialog::Worktrees));
    if file {
        add("vcs.add_to_vcs", Some("mod+alt+a"), || {
            menus::active_operation("vcs.stage")
        });
    }
    if untracked(store::git_branch).is_some_and(|name| !name.is_empty()) {
        add("vcs.copy_branch", None, || {
            if let Some(name) = store::git_branch() {
                store::copy_text_to_clipboard(&nsh_core::t!("vcs.copy_branch"), name);
            }
        });
    }
    if file {
        add("tab_menu.show_local_history", None, || {
            if let Some(index) = store::active_file_index() {
                store::open_local_history_stub(index, "show_history");
            }
        });
    }
    add("vcs.pull", None, pull);
    add("vcs.fetch", None, fetch);
    add("vcs.fetch_all", None, || {
        begin(Provider::git(), Operation::Workflow(Workflow::FetchAll))
    });
    add("vcs.submodules", None, || show(Dialog::Submodules));
    add("vcs.log", None, || graph::open(None));
    add("vcs.shelf", None, || saved_list(true));
    add("vcs.clipboard", None, clipboard);
    for page in [
        Dialog::Update,
        Dialog::Rebase,
        Dialog::Reset,
        Dialog::Tag,
        Dialog::Checkout,
        Dialog::NewWorktree,
        Dialog::Shelve,
        Dialog::Export,
        Dialog::Apply,
        Dialog::Remotes,
    ] {
        actions.push((page.key(), None, Box::new(move || show(page))));
    }
    let count = actions.len();
    let active = signal(0usize);
    let actions = stored(actions);
    let execute = move |i: usize| {
        if !writing() {
            actions.with(|items| (items[i].2)());
        }
    };
    // Focus and reveal only a single row. Revealing a menu taller than its
    // scroll viewport scrolls the first item out of reach on desktop.
    let rows = stored((0..count).map(|_| element_ref()).collect::<Vec<_>>());
    let focus = move |index: usize| {
        let row = rows.with(|rows| rows[index]);
        active.set(index);
        row.focus();
        row.reveal(Default::default());
    };
    crate::projects::after_render(move || focus(0));
    for key in ["up", "down", "home", "end"] {
        crate::controls::popup_key(key, move || {
            if let Some(index) = panel::destination(key, active.get_untracked(), count) {
                focus(index);
            }
        });
    }
    let mut list = view().flex_col().w_full().role(AccessibilityRole::Menu);
    for i in 0..count {
        let (key, keys) = actions.with(|items| (items[i].0, items[i].1));
        let hint: SharedString = if let Some(keys) = keys {
            nsh_core::element::on_key_with(
                keys,
                nsh_core::element::KeyOptions {
                    for_focus: true,
                    ..Default::default()
                },
                move |_| execute(i),
            );
            key_label(keys).into()
        } else {
            untracked(|| crate::controls::command_shortcut_label(key))
        };
        let row = rows.with(|rows| rows[i]);
        row.on_focus_in(move || active.set(i));
        let selected = move || active.get() == i;
        list = list.child(
            crate::controls::button()
                .test_id(&format!("git.operation.{key}"))
                .element_ref(&row)
                .w_full()
                .h(px(26.))
                .flex_shrink_0()
                .role(Some(AccessibilityRole::Menuitem))
                .selected(selected)
                .focusable(true)
                .disabled(writing)
                .px_2()
                .rounded(px(4.))
                .bg(move || crate::controls::item_background(selected(), false))
                .hover(move |s| s.bg(move || crate::controls::item_background(selected(), true)))
                .on_press(move || execute(i))
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    text(tr(key))
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .text_left()
                        .text_size(px(12.5))
                        .text_color(move || crate::controls::item_color(selected())),
                )
                .child(
                    text(hint)
                        .text_size(px(11.5))
                        .text_color(move || crate::controls::item_color(selected())),
                ),
        );
    }
    list
}

fn replay(commits: &[vcs::Commit]) -> AnyElement {
    let fields = crate::projects::local::<Fields>();
    if fields.with_untracked(|f| f.steps.is_empty()) {
        fields.update(|f| {
            f.steps = commits
                .iter()
                .map(|c| ReplayStep {
                    id: c.id.clone(),
                    action: ReplayAction::Pick,
                })
                .collect()
        });
    }
    let commits = commits.to_owned();
    dynamic(move || {
        let steps = fields.with(|f| f.steps.clone());
        let mut list = view().w_full().flex_col().gap_1();
        for (i, step) in steps.iter().enumerate() {
            let Some(commit) = commits.iter().find(|c| c.id == step.id) else {
                continue;
            };
            let action = match step.action {
                ReplayAction::Pick => "vcs.replay_pick",
                ReplayAction::Edit => "vcs.replay_edit",
                ReplayAction::Drop => "vcs.replay_drop",
                ReplayAction::Fixup => "vcs.replay_fixup",
            };
            list = list.child(
                button_row()
                    .child(secondary_button(tr(action), move || {
                        fields.update(|s| {
                            let action = &mut s.steps[i].action;
                            *action = match action {
                                ReplayAction::Pick => ReplayAction::Edit,
                                ReplayAction::Edit => ReplayAction::Drop,
                                ReplayAction::Drop => ReplayAction::Fixup,
                                ReplayAction::Fixup => ReplayAction::Pick,
                            };
                        })
                    }))
                    .child(
                        text(SharedString::from(format!(
                            "{}  {}",
                            commit.id.get(..8).unwrap_or_default(),
                            commit.message
                        )))
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .text_size(px(12.))
                        .text_color(|| theme().foreground),
                    )
                    .child(
                        icon_button(
                            Lucide::ArrowUp,
                            tr("vcs.move_up"),
                            || false,
                            move || {
                                fields.update(|s| {
                                    if i > 0 && i < s.steps.len() {
                                        s.steps.swap(i, i - 1);
                                    }
                                })
                            },
                        )
                        .disabled(i == 0),
                    )
                    .child(
                        icon_button(
                            Lucide::ArrowDown,
                            tr("vcs.move_down"),
                            || false,
                            move || {
                                fields.update(|s| {
                                    if i + 1 < s.steps.len() {
                                        s.steps.swap(i, i + 1);
                                    }
                                })
                            },
                        )
                        .disabled(i + 1 == steps.len()),
                    ),
            );
        }
        list
    })
    .into_element()
}

pub(super) fn path_list(
    changes: &[VcsChange],
    page: Dialog,
    keep_index: bool,
) -> std::collections::BTreeSet<String> {
    changes
        .iter()
        .filter(|change| match page {
            Dialog::Stash => {
                change.status != ChangeKind::Conflicted && (!keep_index || !change.staged)
            }
            Dialog::Shelve => change.status != ChangeKind::Conflicted && !change.staged,
            _ => change.status != ChangeKind::Conflicted,
        })
        .map(|change| change.path.clone())
        .collect()
}

fn selection(changes: &[VcsChange], page: Dialog, keep_index: bool) -> View {
    let fields = crate::projects::local::<Fields>();
    let mut list = view().w_full().flex_col().gap_2();
    let paths = path_list(changes, page, keep_index);
    if paths.is_empty() {
        return list.child(
            text(tr("vcs.clean"))
                .text_size(px(12.))
                .text_color(|| theme().muted_foreground),
        );
    }
    for path in paths {
        let name = path.clone();
        let selected = path.clone();
        list = list.child(labeled_checkbox(
            move || SharedString::from(name.clone()),
            move || fields.with(|s| !s.excluded.contains(&selected)),
            move |v| {
                fields.update(|s| {
                    if v {
                        s.excluded.remove(&path);
                    } else {
                        s.excluded.insert(path.clone());
                    }
                })
            },
        ));
    }
    list
}

fn content(page: Dialog, w: &Window) -> AnyElement {
    let fields = crate::projects::local::<Fields>();
    let draft = crate::projects::local::<Draft>();
    let data = if let Some(Response::Snapshot(data)) = w.result.as_deref() {
        Some(data)
    } else {
        None
    };
    let mut form = view().w_full().flex_col().gap_2();
    match page {
        Dialog::Operations => form = operations(),
        Dialog::Update => {
            for (v, key) in [(false, "vcs.merge_incoming"), (true, "vcs.rebase_incoming")] {
                form = form.child(option_checkbox(
                    key,
                    move || fields.with(|s| s.flag == v),
                    move |_| fields.update(|s| s.flag = v),
                ));
            }
            form = form.child(
                text(tr("vcs.autostash"))
                    .text_size(px(12.))
                    .text_color(|| theme().muted_foreground),
            );
        }
        Dialog::Push => {
            if let Some(Snapshot::PushTarget {
                target,
                remotes,
                branches,
            }) = data
            {
                if remotes.is_empty() {
                    return form
                        .child(empty())
                        .child(secondary_button(tr("vcs.manage_remotes"), || {
                            show(Dialog::Remotes)
                        }))
                        .into_element();
                }
                let sources = branches
                    .iter()
                    .map(|source| {
                        let name = source.clone();
                        menu_action(SharedString::from(source.clone()), move || {
                            at(Dialog::Push, name.clone())
                        })
                        .into_element()
                    })
                    .collect::<Vec<_>>();
                let destinations = remotes
                    .iter()
                    .map(|remote| {
                        let name = remote.name.clone();
                        menu_action(SharedString::from(name.clone()), move || {
                            fields.update(|f| f.location = name.clone())
                        })
                        .into_element()
                    })
                    .collect::<Vec<_>>();
                form = form
                    .child(
                        button_row()
                            .child(crate::controls::top_menu(
                                SharedString::from(target.source.clone()),
                                sources,
                            ))
                            .child(text("→"))
                            .child(crate::controls::top_menu(
                                move || SharedString::from(fields.with(|f| f.location.clone())),
                                destinations,
                            )),
                    )
                    .child(name("vcs.target_branch"))
                    .child(flag("vcs.set_upstream"))
                    .child(option_checkbox(
                        "vcs.force_lease",
                        move || fields.with(|f| f.lease),
                        move |v| fields.update(|f| f.lease = v),
                    ));
            }
        }
        Dialog::RenameBranch => {
            form = form
                .child(
                    text(SharedString::from(fields.get_untracked().reference)).text_size(px(13.)),
                )
                .child(name("vcs.target_branch"));
        }
        Dialog::Submodules => {
            if let Some(Snapshot::Submodules(status)) = data
                && !status.trim().is_empty()
            {
                form = form
                    .child(
                        text(SharedString::from(status.clone()))
                            .w_full()
                            .text_size(px(12.)),
                    )
                    .child(primary_button(tr("vcs.update_submodules"), || {
                        execute(Workflow::UpdateSubmodules)
                    }));
            } else {
                form = form.child(empty());
            }
        }
        Dialog::PushTag => {
            let tag = fields.get_untracked().reference;
            form = form.child(
                text(SharedString::from(tag.clone()))
                    .text_size(px(13.))
                    .truncate(),
            );
            if let Some(Snapshot::Remotes(items)) = data
                && !items.is_empty()
            {
                for item in items {
                    let tag = tag.clone();
                    let remote = item.name.clone();
                    form = form.child(link(remote.clone(), move || {
                        execute(Workflow::PushTag {
                            name: tag.clone(),
                            remote: remote.clone(),
                        })
                    }));
                }
            } else {
                form = form
                    .child(empty())
                    .child(secondary_button(tr("vcs.manage_remotes"), || {
                        show(Dialog::Remotes)
                    }));
            }
        }
        Dialog::Remotes => {
            form = form.child(
                button_row()
                    .child(text(tr("vcs.remote_name")).w(px(140.)).text_size(px(12.)))
                    .child(text(tr("vcs.remote_url")).flex_1().text_size(px(12.))),
            );
            if let Some(Snapshot::Remotes(items)) = data {
                for item in items {
                    let name = item.name.clone();
                    let remove = name.clone();
                    let url = item.url.clone();
                    form = form.child(
                        button_row()
                            .child(
                                text(SharedString::from(name.clone()))
                                    .w(px(140.))
                                    .truncate()
                                    .text_size(px(12.))
                                    .text_color(|| theme().foreground),
                            )
                            .child(
                                text(SharedString::from(
                                    url.clone().unwrap_or_else(|| "••••".into()),
                                ))
                                .flex_1()
                                .min_w(px(0.))
                                .truncate()
                                .text_size(px(12.))
                                .text_color(|| theme().muted_foreground),
                            )
                            .child(secondary_button(tr("vcs.edit_remote"), move || {
                                fields.set(Fields {
                                    name: name.clone(),
                                    previous: Some(name.clone()),
                                    location: url.clone().unwrap_or_default(),
                                    ..Default::default()
                                });
                                select_page(Dialog::DefineRemote);
                            }))
                            .child(secondary_button(tr("vcs.remove_remote"), move || {
                                execute(Workflow::RemoveRemote {
                                    name: remove.clone(),
                                })
                            })),
                    );
                }
            }
            let first = !matches!(data, Some(Snapshot::Remotes(items)) if !items.is_empty());
            if first {
                form = form.child(empty());
            }
            form = form.child(secondary_button(tr("vcs.add_remote"), move || {
                fields.set(Fields {
                    flag: true,
                    name: if first {
                        "origin".into()
                    } else {
                        String::new()
                    },
                    ..Default::default()
                });
                select_page(Dialog::DefineRemote);
            }));
        }
        Dialog::DefineRemote => {
            crate::modals::dismiss_on_escape(cancel_form);
            form = form
                .child(name("vcs.remote_name"))
                .child(input(
                    "vcs.remote_url",
                    |s| &s.location,
                    |s, v| s.location = v,
                ))
                .child(flag("vcs.fetch_remote"))
        }
        Dialog::NewWorktree => {
            form = form
                .child(reference())
                .child(flag("vcs.worktree_branch"))
                .child(when(
                    move || fields.with(|s| s.flag),
                    || input("vcs.branch_name", |s| &s.branch, |s, v| s.branch = v),
                ))
                .child(name("vcs.tree_name"))
                .child(input(
                    "vcs.tree_location",
                    |s| &s.location,
                    |s, v| s.location = v,
                ))
        }
        Dialog::Worktrees => {
            if let Some(Snapshot::Worktrees(items)) = data {
                for item in items {
                    let path = item.path.clone();
                    let title = format!("{}   {}", item.branch.as_deref().unwrap_or("HEAD"), path);
                    form = form.child(
                        button_row()
                            .child(
                                text(SharedString::from(title))
                                    .flex_1()
                                    .truncate()
                                    .text_size(px(12.))
                                    .text_color(|| theme().foreground),
                            )
                            .child(
                                secondary_button(tr("vcs.remove_worktree"), move || {
                                    execute(Workflow::RemoveWorktree { path: path.clone() })
                                })
                                .disabled(!item.removable),
                            ),
                    );
                }
            }
            if !matches!(data, Some(Snapshot::Worktrees(items)) if !items.is_empty()) {
                form = form.child(empty());
            }
            form = form.child(secondary_button(tr("vcs.new_worktree"), || {
                show(Dialog::NewWorktree)
            }));
        }
        Dialog::Reset => {
            let mut row = button_row();
            for (mode, label) in [
                (ResetMode::Soft, "Soft"),
                (ResetMode::Mixed, "Mixed"),
                (ResetMode::Hard, "Hard"),
            ] {
                row = row.child(tab_item(
                    SharedString::from(label),
                    move || fields.with(|s| s.reset == mode),
                    move || fields.update(|s| s.reset = mode),
                ));
            }
            form = form.child(reference()).child(row).child(
                text(tr("vcs.reset_help"))
                    .text_size(px(12.))
                    .text_color(|| theme().muted_foreground),
            );
        }
        Dialog::Rebase => {
            form = form.child(reference()).child(
                secondary_button(tr("vcs.interactive"), move || {
                    at(Dialog::Interactive, fields.get_untracked().reference)
                })
                .disabled(move || writing() || fields.with(|f| f.reference.trim().is_empty())),
            )
        }
        Dialog::Interactive => {
            if let Some(Snapshot::Replay(items)) = data
                && !items.is_empty()
            {
                form = form.child(replay(items));
            } else {
                form = form.child(empty());
            }
        }
        Dialog::Tag => form = form.child(name("vcs.tag_name")).child(reference()),
        Dialog::Checkout => (),
        Dialog::Stash => {
            let keep_index = fields.with(|s| s.flag);
            form = form
                .child(name("vcs.message"))
                .child(flag("vcs.keep_index"))
                .child(selection(&w.changes, Dialog::Stash, keep_index))
        }
        Dialog::Shelve => {
            form =
                form.child(name("vcs.message"))
                    .child(selection(&w.changes, Dialog::Shelve, false))
        }
        Dialog::Export => {
            form = form.child(name("vcs.patch_file")).child(selection(
                &w.changes,
                Dialog::Export,
                false,
            ))
        }
        Dialog::UnstashAs => {
            let saved = fields.get_untracked();
            let kind = if saved.shelf {
                nsh_core::t!("vcs.shelf")
            } else {
                nsh_core::t!("vcs.stashes")
            };
            let id: String = saved.id.chars().take(10).collect();
            form = form
                .child(
                    text(SharedString::from(format!("{kind} · {id}")))
                        .text_size(px(12.5))
                        .text_color(|| theme().foreground),
                )
                .child(input("vcs.branch_name", |s| &s.branch, |s, v| s.branch = v));
        }
        Dialog::Apply => {
            let owner = crate::plugins::app_owner();
            form = form.child(name("vcs.patch_file")).child(secondary_button(
                tr("vcs.clipboard"),
                move || {
                    owner.run(|| {
                        clipboard();
                        close();
                    })
                },
            ))
        }
        Dialog::Compare => {
            let references = store::git::references();
            if references.is_empty() {
                form = form.child(empty());
            }
            for item in references {
                let path = fields.get_untracked().reference;
                form = form.child(link(item.name.clone(), move || {
                    close();
                    begin(
                        Provider::git(),
                        Operation::Query(Query::Compare {
                            path: path.clone(),
                            reference: item.clone(),
                        }),
                    );
                }));
            }
        }
        Dialog::NewBranch => {
            form = form
                .child(
                    text(move || {
                        SharedString::from(nsh_core::t!(
                            "vcs.create_branch_from",
                            source = fields.with(|s| s.reference.clone())
                        ))
                    })
                    .text_size(px(12.))
                    .text_color(|| theme().muted_foreground),
                )
                .child(reference())
                .child(name("vcs.branch_name"))
                .child(flag("vcs.checkout_branch"));
        }
        Dialog::Reword => {
            form = form
                .child(
                    text(move || {
                        SharedString::from(nsh_core::t!(
                            "vcs.reword_commit_ref",
                            commit =
                                fields.with(|s| s.reference.chars().take(8).collect::<String>())
                        ))
                    })
                    .text_size(px(12.))
                    .text_color(|| theme().muted_foreground),
                )
                .child(
                    text_field()
                        .test_id("git.form.vcs.message")
                        .auto_focus(true)
                        .label(tr("vcs.message"))
                        .submit_behavior(SubmitBehavior::Submit)
                        .on_submit(move |_: &str| approve(Dialog::Reword))
                        .w_full()
                        .h(px(112.))
                        .multiline(true)
                        .max_length(8192)
                        .placeholder(tr_string("vcs.message"))
                        .value(move || fields.with(|s| s.name.clone()))
                        .on_change(move |v: &str| {
                            fields.update(|s| {
                                s.name = v.into();
                                s.loaded = true;
                            })
                        }),
                );
        }
        Dialog::CompareBranches => {
            if let Some(Snapshot::CompareBranches {
                from,
                to,
                commits,
                files,
            }) = data
            {
                form = form.child(
                    text(SharedString::from(nsh_core::t!(
                        "vcs.compare_branches_title",
                        from = from.name.clone(),
                        to = to.name.clone()
                    )))
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(|| theme().foreground),
                );
                if commits.is_empty() && files.is_empty() {
                    form = form.child(empty());
                }
                if !commits.is_empty() {
                    form = form.child(
                        text(tr("vcs.compare_commits"))
                            .text_size(px(12.))
                            .text_color(|| theme().muted_foreground),
                    );
                    for commit in commits {
                        form = form.child(
                            text(SharedString::from(format!(
                                "{}  {}",
                                commit.id.chars().take(8).collect::<String>(),
                                commit.message
                            )))
                            .w_full()
                            .truncate()
                            .text_size(px(12.))
                            .text_color(|| theme().foreground),
                        );
                    }
                }
                if !files.is_empty() {
                    form = form.child(
                        text(tr("vcs.compare_files"))
                            .text_size(px(12.))
                            .text_color(|| theme().muted_foreground),
                    );
                    for change in files {
                        let diff_from = from.clone();
                        let diff_to = to.clone();
                        let diff_path = change.path.clone();
                        form = form.child(link(change.path.clone(), move || {
                            close();
                            if let Some(root) = store::git::selected() {
                                super::super::diff_tabs::history_detail(
                                    root,
                                    Operation::CompareBranches {
                                        from: diff_from.clone(),
                                        to: diff_to.clone(),
                                        path: Some(diff_path.clone()),
                                    },
                                    false,
                                );
                            }
                        }));
                    }
                }
            } else {
                form = form.child(empty());
            }
        }
        Dialog::BrowseRevision => {
            if let Some(Snapshot::BrowseRevision { id, files }) = data {
                form = form.child(
                    text(SharedString::from(nsh_core::t!(
                        "vcs.browse_revision_title",
                        revision = id.chars().take(8).collect::<String>()
                    )))
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(|| theme().foreground),
                );
                if files.is_empty() {
                    form = form.child(empty());
                }
                for file in files {
                    form = form.child(
                        text(SharedString::from(file.clone()))
                            .w_full()
                            .truncate()
                            .text_size(px(12.))
                            .text_color(|| theme().foreground),
                    );
                }
            } else {
                form = form.child(empty());
            }
        }
        Dialog::ExportCommit => {
            form = form
                .child(
                    text(move || {
                        SharedString::from(nsh_core::t!(
                            "vcs.export_commit_title",
                            commit =
                                fields.with(|s| s.reference.chars().take(8).collect::<String>())
                        ))
                    })
                    .text_size(px(12.))
                    .text_color(|| theme().muted_foreground),
                )
                .child(name("vcs.patch_file"));
        }
        Dialog::PushUpTo => {
            if let Some(Snapshot::PushTarget {
                target, remotes, ..
            }) = data
            {
                if remotes.is_empty() {
                    return form
                        .child(empty())
                        .child(secondary_button(tr("vcs.manage_remotes"), || {
                            show(Dialog::Remotes)
                        }))
                        .into_element();
                }
                let destinations = remotes
                    .iter()
                    .map(|remote| {
                        let name = remote.name.clone();
                        menu_action(SharedString::from(name.clone()), move || {
                            fields.update(|f| f.location = name.clone())
                        })
                        .into_element()
                    })
                    .collect::<Vec<_>>();
                form = form
                    .child(
                        text(SharedString::from(nsh_core::t!(
                            "vcs.push_up_to_here_title",
                            commit = target.source.chars().take(8).collect::<String>()
                        )))
                        .text_size(px(12.))
                        .text_color(|| theme().muted_foreground),
                    )
                    .child(button_row().child(crate::controls::top_menu(
                        move || SharedString::from(fields.with(|f| f.location.clone())),
                        destinations,
                    )))
                    .child(name("vcs.target_branch"));
            } else {
                form = form.child(empty());
            }
        }
        Dialog::Messages => {
            if let Some(Snapshot::Messages(items)) = data
                && !items.is_empty()
            {
                for message in items {
                    let value = message.clone();
                    form = form.child(link(message.clone(), move || {
                        draft.update(|d| d.message = value.clone());
                        close();
                    }));
                }
            } else {
                form = form.child(empty());
            }
        }
        Dialog::Checks => {
            form = form
                .child(
                    text(tr("vcs.checks"))
                        .text_size(px(13.))
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(option_checkbox(
                    "vcs.reformat",
                    move || draft.with(|d| d.reformat),
                    move |v| draft.update(|d| d.reformat = v),
                ))
                .child(option_checkbox(
                    "vcs.analyze",
                    move || draft.with(|d| d.analyze),
                    move |v| draft.update(|d| d.analyze = v),
                ))
                .child(option_checkbox(
                    "vcs.code_linter",
                    move || draft.with(|d| d.linter),
                    move |v| draft.update(|d| d.linter = v),
                ))
                .child(option_checkbox(
                    "vcs.check_todo",
                    move || draft.with(|d| d.todo),
                    move |v| draft.update(|d| d.todo = v),
                ))
                .child(option_checkbox(
                    "vcs.optimize_imports",
                    move || draft.with(|d| d.optimize),
                    move |v| draft.update(|d| d.optimize = v),
                ))
                .child(
                    text("Git")
                        .text_size(px(13.))
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(option_checkbox(
                    "vcs.sign_off",
                    move || draft.with(|d| d.options.sign_off),
                    move |v| draft.update(|d| d.options.sign_off = v),
                ))
                .child(option_checkbox(
                    "vcs.run_hooks",
                    move || draft.with(|d| !d.options.no_verify),
                    move |v| draft.update(|d| d.options.no_verify = !v),
                ))
                .child(
                    button_row()
                        .child(text(tr("vcs.commit_author")).text_size(px(12.)))
                        .child(
                            text_field()
                                .test_id("git.commit.author")
                                .label(tr("vcs.commit_author"))
                                .flex_1()
                                .min_w(px(0.))
                                .h(px(28.))
                                .max_length(512)
                                .placeholder(tr_string("vcs.author_placeholder"))
                                .value(move || draft.with(|d| d.options.author.clone()))
                                .on_change(move |v: &str| {
                                    draft.update(|d| d.options.author = v.to_owned())
                                }),
                        ),
                );
        }
    }
    form.into_element()
}

fn empty() -> impl IntoElement {
    text(tr("vcs.empty"))
        .w_full()
        .py_2()
        .text_size(px(12.))
        .text_color(|| theme().muted_foreground)
}

fn cancel_form() {
    if crate::projects::local::<Route>().with_untracked(|r| r.page == Dialog::DefineRemote) {
        select_page(Dialog::Remotes);
    } else {
        close();
    }
}

fn validation(page: Dialog, f: &Fields, changes: &[VcsChange]) -> Option<&'static str> {
    let missing = match page {
        Dialog::Push => f.name.trim().is_empty() || f.location.is_empty() || f.branch.is_empty(),
        Dialog::RenameBranch => f.name.trim().is_empty() || f.name.trim() == f.reference,
        Dialog::DefineRemote => f.name.trim().is_empty() || f.location.trim().is_empty(),
        Dialog::NewWorktree => {
            if !f.name.trim().is_empty()
                && (!vcs::valid_path(&f.name) || f.name.contains(['/', '\\']))
            {
                return Some("vcs.worktree_name_error");
            }
            if !f.flag
                && (f.reference == "HEAD"
                    || f.reference.starts_with("refs/remotes/")
                    || f.reference.starts_with("refs/tags/"))
            {
                return Some("vcs.worktree_branch_error");
            }
            f.reference.trim().is_empty()
                || (f.flag && f.branch.trim().is_empty())
                || f.name.trim().is_empty()
                || f.location.trim().is_empty()
        }
        Dialog::Rebase | Dialog::Checkout | Dialog::Reset => f.reference.trim().is_empty(),
        Dialog::NewBranch => f.reference.trim().is_empty() || f.name.trim().is_empty(),
        Dialog::Reword => f.name.trim().is_empty(),
        Dialog::ExportCommit => f.name.trim().is_empty(),
        Dialog::PushUpTo => f.location.is_empty() || f.name.trim().is_empty(),
        Dialog::Tag | Dialog::Apply | Dialog::Export => f.name.trim().is_empty(),
        Dialog::UnstashAs => f.id.is_empty() || f.branch.trim().is_empty(),
        Dialog::Interactive => {
            if f.steps.is_empty() {
                return Some("vcs.empty");
            }
            if !matches!(
                f.steps
                    .iter()
                    .find(|s| s.action != ReplayAction::Drop)
                    .map(|s| s.action),
                Some(ReplayAction::Pick | ReplayAction::Edit)
            ) {
                return Some("vcs.replay_first");
            }
            f.reference.trim().is_empty()
        }
        _ => false,
    };
    if missing {
        return Some("vcs.required_fields");
    }
    if matches!(page, Dialog::Stash | Dialog::Shelve | Dialog::Export) {
        if changes.iter().any(|c| c.status == ChangeKind::Conflicted) {
            return Some("vcs.resolve_first");
        }
        let eligible = path_list(changes, page, f.flag)
            .iter()
            .any(|path| !f.excluded.contains(path));
        if !eligible {
            return Some("vcs.select_changes");
        }
    }
    None
}

fn approve(page: Dialog) {
    let f = crate::projects::local::<Fields>().get_untracked();
    if writing()
        || crate::projects::local::<Route>().with_untracked(|r| {
            r.page != page || r.root.is_none() || r.root != store::git::selected()
        })
        || crate::projects::local::<Window>()
            .with_untracked(|w| validation(page, &f, &w.changes).is_some())
    {
        return;
    }
    let paths = |page: Dialog, keep_index: bool| {
        crate::projects::local::<Window>().with_untracked(|w| {
            path_list(&w.changes, page, keep_index)
                .difference(&f.excluded)
                .cloned()
                .collect::<Vec<String>>()
        })
    };
    if page == Dialog::Checkout {
        review_checkout();
        return;
    }
    execute(match page {
        Dialog::Push => Workflow::Push(vcs::PushTarget {
            source: f.branch,
            remote: f.location,
            branch: f.name.trim().into(),
            set_upstream: f.flag,
            force_with_lease: f.lease,
        }),
        Dialog::NewBranch => Workflow::CreateBranchFrom {
            id: f.reference,
            name: f.name.trim().into(),
            checkout: f.flag,
        },
        Dialog::Reword => Workflow::RewordCommit {
            id: f.reference,
            message: f.name,
        },
        Dialog::ExportCommit => Workflow::ExportCommit {
            id: f.reference,
            file: f.name,
        },
        Dialog::PushUpTo => Workflow::PushUpTo {
            id: f.reference,
            remote: f.location,
            branch: f.name.trim().into(),
        },
        Dialog::RenameBranch => Workflow::RenameBranch {
            name: f.reference,
            new_name: f.name.trim().into(),
        },
        Dialog::Update => Workflow::Update {
            strategy: if f.flag {
                PullStrategy::Rebase
            } else {
                PullStrategy::Merge
            },
        },
        Dialog::DefineRemote => Workflow::SetRemote {
            previous: f.previous,
            name: f.name,
            url: f.location,
            fetch: f.flag,
        },
        Dialog::NewWorktree => Workflow::AddWorktree {
            path: PathBuf::from(f.location).join(f.name).display().to_string(),
            from: f
                .reference
                .strip_prefix("refs/heads/")
                .map(str::to_owned)
                .unwrap_or(f.reference),
            branch: f.flag.then_some(f.branch),
        },
        Dialog::Reset => Workflow::Reset {
            id: f.reference,
            mode: f.reset,
        },
        Dialog::Rebase => Workflow::Rebase {
            base: f.reference,
            steps: None,
        },
        Dialog::Interactive => Workflow::Rebase {
            base: f.reference,
            steps: Some(f.steps),
        },
        Dialog::Tag => Workflow::Tag {
            name: f.name,
            id: if f.reference.trim().is_empty() {
                "HEAD".into()
            } else {
                f.reference
            },
        },
        Dialog::Stash => {
            let selected = paths(Dialog::Stash, f.flag);
            let eligible = crate::projects::local::<Window>()
                .with_untracked(|window| path_list(&window.changes, Dialog::Stash, f.flag));
            if selected.len() == eligible.len() {
                Workflow::Stash {
                    message: f.name,
                    keep_index: f.flag,
                }
            } else {
                Workflow::StashFiles {
                    paths: selected,
                    message: f.name,
                    keep_index: f.flag,
                }
            }
        }
        Dialog::Shelve => Workflow::Shelve {
            paths: paths(Dialog::Shelve, false),
            message: f.name,
        },
        Dialog::Export => Workflow::Export {
            paths: paths(Dialog::Export, false),
            file: f.name,
        },
        Dialog::UnstashAs => Workflow::UnstashBranch {
            shelf: f.shelf,
            id: f.id,
            branch: f.branch.trim().to_owned(),
        },
        Dialog::Apply => Workflow::Apply(PatchSource::File(f.name)),
        _ => return close(),
    });
}

fn error_message(value: String) -> AnyElement {
    text(SharedString::from(value))
        .test_id("git.form.error")
        .w_full()
        .text_size(px(12.))
        .text_color(|| theme().destructive)
        .into_element()
}

fn detached_head_notice() -> AnyElement {
    view()
        .test_id("git.checkout.detached_warning")
        .w_full()
        .p_2()
        .flex_row()
        .items_start()
        .gap_2()
        .rounded(px(6.))
        .bg(|| theme().secondary)
        .border_1()
        .border_color(|| theme().border)
        .child(lucide_icon(Lucide::Info, 14., || {
            color(crate::theme::warning())
        }))
        .child(
            view()
                .flex_1()
                .min_w(px(0.))
                .flex_col()
                .gap_0p5()
                .child(
                    text(tr("vcs.checkout_detached_title"))
                        .text_size(px(12.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(|| theme().foreground),
                )
                .child(
                    text(tr("vcs.checkout_detached_body"))
                        .w_full()
                        .text_size(px(11.5))
                        .line_height(LineHeight::Normal)
                        .text_color(|| theme().muted_foreground),
                ),
        )
        .into_element()
}

fn finish_checkout(root: &std::path::Path, operation: &Operation, previous_branch: Option<&str>) {
    store::git::apply_branch_operation(root, operation, previous_branch);
    store::refresh_after_branch_switch();
    store::git::refresh();
    super::super::diff_tabs::refresh_for_status(root, &[]);
    store::notices::post(
        store::notices::Level::Success,
        nsh_core::t!("vcs.applied"),
        Some(store::notices::Action::Git),
    );
}

fn back_to_checkout_edit() {
    if checkout_busy() {
        return;
    }
    crate::projects::local::<CheckoutFlow>().update(|c| {
        c.error = None;
        c.preview = None;
    });
}

fn review_checkout() {
    let f = crate::projects::local::<Fields>().get_untracked();
    let route = crate::projects::local::<Route>().get_untracked();
    let Some(root) = route.root else {
        return;
    };
    if super::super::writing()
        || checkout_busy()
        || route.page != Dialog::Checkout
        || Some(&root) != store::git::selected().as_ref()
        || validation(Dialog::Checkout, &f, &[]).is_some()
    {
        return;
    }
    let id = f.reference.trim().to_owned();
    let operation = Operation::Workflow(Workflow::Checkout { id });
    if super::super::dirty_editor_buffers(&root, None, &Provider::git(), &operation) {
        crate::projects::local::<CheckoutFlow>().update(|c| {
            c.busy = false;
            c.error = Some(nsh_core::t!("vcs.save_first"));
        });
        return;
    }
    let serial =
        crate::projects::local::<CheckoutFlow>().with_untracked(|c| c.serial.wrapping_add(1));
    crate::projects::local::<CheckoutFlow>().set(CheckoutFlow {
        serial,
        busy: true,
        error: None,
        preview: None,
    });
    let generation = super::super::catalog().generation;
    let services = super::super::app_services();
    let worker_root = root.clone();
    let worker_op = operation.clone();
    let previous_branch = store::git::current_branch_for(&root);
    super::super::background_task(
        move |_| {
            services
                .project
                .git_vcs(
                    &worker_root,
                    &Request {
                        provider: String::new(),
                        generation,
                        operation: worker_op,
                        git: None,
                        confirmation: None,
                    },
                )
                .map_err(|e| e.to_string())
        },
        move |result| {
            let current_route = crate::projects::local::<Route>().get_untracked();
            let current_serial =
                crate::projects::local::<CheckoutFlow>().with_untracked(|c| c.serial);
            if current_serial != serial
                || current_route.page != Dialog::Checkout
                || current_route.root.as_ref() != Some(&root)
                || store::git::selected().as_ref() != Some(&root)
            {
                return;
            }
            match result {
                Ok(Response::Preview(plan)) => {
                    crate::projects::local::<CheckoutFlow>().update(|c| {
                        c.busy = false;
                        c.error = None;
                        c.preview = Some(plan);
                    });
                }
                Ok(Response::Applied { .. }) => {
                    finish_checkout(&root, &operation, previous_branch.as_deref());
                    close();
                }
                Ok(_) => {
                    crate::projects::local::<CheckoutFlow>().update(|c| {
                        c.busy = false;
                        c.error = Some(nsh_core::t!("failures.git_expired"));
                    });
                }
                Err(error) => {
                    crate::projects::local::<CheckoutFlow>().update(|c| {
                        c.busy = false;
                        c.error = Some(error);
                    });
                }
            }
        },
    );
}

fn confirm_checkout() {
    let route = crate::projects::local::<Route>().get_untracked();
    let Some(root) = route.root else {
        return;
    };
    let Some(plan) = crate::projects::local::<CheckoutFlow>().with_untracked(|c| c.preview.clone())
    else {
        return;
    };
    if super::super::writing()
        || checkout_busy()
        || route.page != Dialog::Checkout
        || Some(&root) != store::git::selected().as_ref()
    {
        return;
    }
    if super::super::dirty_editor_buffers(&root, None, &Provider::git(), &plan.operation) {
        crate::projects::local::<CheckoutFlow>().update(|c| {
            c.busy = false;
            c.error = Some(nsh_core::t!("vcs.save_first"));
        });
        return;
    }
    let serial =
        crate::projects::local::<CheckoutFlow>().with_untracked(|c| c.serial.wrapping_add(1));
    crate::projects::local::<CheckoutFlow>().update(|c| {
        c.serial = serial;
        c.busy = true;
        c.error = None;
    });
    crate::projects::local::<super::super::IndexWrite>().set(super::super::IndexWrite(true));
    let services = super::super::app_services();
    let worker_root = root.clone();
    let operation = plan.operation.clone();
    let previous_branch = store::git::current_branch_for(&root);
    super::super::background_task(
        move |_| {
            services
                .project
                .git_vcs(
                    &worker_root,
                    &Request {
                        provider: String::new(),
                        generation: plan.generation,
                        operation: plan.operation.clone(),
                        git: None,
                        confirmation: Some(plan),
                    },
                )
                .map_err(|e| e.to_string())
        },
        move |result| {
            crate::projects::local::<super::super::IndexWrite>()
                .set(super::super::IndexWrite(false));
            let current_route = crate::projects::local::<Route>().get_untracked();
            let current_serial =
                crate::projects::local::<CheckoutFlow>().with_untracked(|c| c.serial);
            let active_same = current_serial == serial
                && current_route.page == Dialog::Checkout
                && current_route.root.as_ref() == Some(&root)
                && store::git::selected().as_ref() == Some(&root);
            match result {
                Ok(Response::Applied { .. }) => {
                    if store::git::selected().as_ref() == Some(&root) {
                        finish_checkout(&root, &operation, previous_branch.as_deref());
                    }
                    if active_same {
                        close();
                    }
                }
                Ok(_) if active_same => {
                    crate::projects::local::<CheckoutFlow>().update(|c| {
                        c.busy = false;
                        c.error = Some(nsh_core::t!("failures.git_expired"));
                    });
                }
                Err(error) if active_same => {
                    crate::projects::local::<CheckoutFlow>().update(|c| {
                        c.busy = false;
                        c.error = Some(error);
                    });
                }
                _ => {}
            }
        },
    );
}

fn checkout_dialog_parts() -> (AnyElement, AnyElement) {
    let checkout = crate::projects::local::<CheckoutFlow>().get();
    if let Some(plan) = checkout.preview {
        let mut details = plan.detail.clone();
        if let Some(patch) = plan.patch.as_deref().filter(|text| !text.trim().is_empty()) {
            details.push('\n');
            details.push_str(patch.trim_end());
        }
        let mut form = view()
            .w_full()
            .flex_col()
            .gap_2()
            .child(
                text(tr("vcs.checkout_confirm_summary"))
                    .w_full()
                    .text_size(px(12.5))
                    .text_color(|| theme().foreground),
            )
            .child(detached_head_notice())
            .child(
                view()
                    .test_id("git.checkout.preview_detail")
                    .w_full()
                    .p_2()
                    .rounded(px(6.))
                    .bg(|| theme().card)
                    .border_1()
                    .border_color(|| theme().border)
                    .child(
                        scroll().w_full().max_h(px(170.)).child(
                            text(SharedString::from(details))
                                .w_full()
                                .text_size(px(12.))
                                .line_height(LineHeight::Normal)
                                .text_color(|| theme().foreground),
                        ),
                    ),
            );
        if checkout.busy {
            form = form.child(
                text(tr("vcs.busy"))
                    .w_full()
                    .text_size(px(12.))
                    .text_color(|| theme().muted_foreground),
            );
        } else if let Some(err) = &checkout.error {
            form = form.child(error_message(err.clone()));
        }
        let confirm_btn = element_ref();
        let focused = crate::projects::local::<FocusedCheckoutPreview>();
        if !checkout.busy
            && checkout.error.is_none()
            && focused.with_untracked(|f| f.0 != checkout.serial)
        {
            focused.set(FocusedCheckoutPreview(checkout.serial));
            nsh_core::element::after_render(move || confirm_btn.focus());
        }
        let footer = button_row()
            .justify_end()
            .child(
                secondary_button(tr("vcs.checkout_back"), back_to_checkout_edit)
                    .test_id("git.form.back")
                    .disabled(move || super::super::writing() || checkout_busy()),
            )
            .child(
                secondary_button(tr("modals.cancel"), cancel_form)
                    .test_id("git.form.cancel")
                    .disabled(checkout_busy),
            )
            .child(
                primary_button(tr("vcs.confirm"), confirm_checkout)
                    .element_ref(&confirm_btn)
                    .test_id("git.form.confirm")
                    .disabled(move || super::super::writing() || checkout_busy()),
            )
            .into_element();
        return (form.into_element(), footer);
    }

    let mut form = view()
        .w_full()
        .flex_col()
        .gap_2()
        .child(reference())
        .child(detached_head_notice());
    if checkout.busy {
        form = form.child(
            text(tr("vcs.busy"))
                .w_full()
                .text_size(px(12.))
                .text_color(|| theme().muted_foreground),
        );
    } else if let Some(err) = &checkout.error {
        form = form.child(error_message(err.clone()));
    }
    let invalid = computed(move || {
        crate::projects::local::<Fields>().with(|f| validation(Dialog::Checkout, f, &[]))
    });
    let buttons = button_row()
        .justify_end()
        .child(secondary_button(tr("modals.cancel"), cancel_form).test_id("git.form.cancel"))
        .child(
            primary_button(tr("vcs.review_action"), || approve(Dialog::Checkout))
                .test_id("git.form.submit")
                .disabled(move || {
                    super::super::writing() || checkout_busy() || invalid.get().is_some()
                }),
        );
    let footer = view()
        .w_full()
        .flex_col()
        .gap_1()
        .child(dynamic(move || {
            invalid.get().filter(|key| *key != "vcs.empty").map(|key| {
                text(tr(key))
                    .test_id("git.form.validation")
                    .text_size(px(12.))
                    .text_color(|| theme().destructive)
            })
        }))
        .child(buttons)
        .into_element();
    (form.into_element(), footer)
}

pub(crate) fn dialog() -> AnyElement {
    let page = crate::projects::local::<Route>().get().page;
    let heading_key = if page == Dialog::Checkout {
        "vcs.checkout_tag_or_revision"
    } else {
        page.key()
    };
    let (body, footer) = if page == Dialog::Checkout {
        checkout_dialog_parts()
    } else {
        let w = match page {
            Dialog::Remotes
            | Dialog::Push
            | Dialog::PushUpTo
            | Dialog::Submodules
            | Dialog::PushTag
            | Dialog::Worktrees
            | Dialog::Messages
            | Dialog::Interactive
            | Dialog::Stash
            | Dialog::Export
            | Dialog::Shelve
            | Dialog::Reword
            | Dialog::CompareBranches
            | Dialog::BrowseRevision => crate::projects::local::<Window>().get(),
            _ => Window::default(),
        };
        let mut footer = button_row().justify_end().child(secondary_button(
            tr(if page == Dialog::Checks {
                "modals.close"
            } else {
                "modals.cancel"
            }),
            cancel_form,
        ));
        let body = if w.busy {
            text(tr("vcs.busy")).into_element()
        } else if let Some(error) = &w.error {
            message(error.clone())
        } else {
            if !matches!(
                page,
                Dialog::Operations
                    | Dialog::Submodules
                    | Dialog::PushTag
                    | Dialog::Remotes
                    | Dialog::Worktrees
                    | Dialog::Compare
                    | Dialog::CompareBranches
                    | Dialog::BrowseRevision
                    | Dialog::Messages
                    | Dialog::Checks
            ) {
                let changes = w.changes.clone();
                let invalid = computed(move || {
                    crate::projects::local::<Fields>().with(|f| validation(page, f, &changes))
                });
                footer = footer.child(
                    primary_button(tr("vcs.review_action"), move || approve(page))
                        .test_id("git.form.submit")
                        .disabled(move || writing() || invalid.get().is_some()),
                );
                footer = view()
                    .w_full()
                    .flex_col()
                    .gap_1()
                    .child(dynamic(move || {
                        invalid.get().filter(|key| *key != "vcs.empty").map(|key| {
                            text(tr(key))
                                .test_id("git.form.validation")
                                .text_size(px(12.))
                                .text_color(|| theme().destructive)
                        })
                    }))
                    .child(footer);
            }
            content(page, &w)
        };
        (body, footer.into_element())
    };
    let width = match page {
        Dialog::Operations | Dialog::Checks => 360.,
        Dialog::Update => 495.,
        _ => 620.,
    };
    modal_backdrop(
        tr(heading_key),
        modal_shell(width)
            .text_color(|| theme().foreground)
            .child(
                text(tr(heading_key))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(|| theme().foreground),
            )
            .child(scroll().w_full().max_h(px(412.)).child(body))
            .child(footer),
    )
    .into_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(staged: bool) -> VcsChange {
        VcsChange {
            path: "src/a.ets".into(),
            previous: None,
            message: String::new(),
            status: ChangeKind::Modified,
            staged,
        }
    }

    #[test]
    fn forms_check_required_fields_and_actual_eligible_changes() {
        let mut f = Fields::default();
        for page in [
            Dialog::NewWorktree,
            Dialog::DefineRemote,
            Dialog::Reset,
            Dialog::Checkout,
            Dialog::Rebase,
            Dialog::Interactive,
            Dialog::Apply,
            Dialog::Shelve,
            Dialog::Stash,
            Dialog::Export,
            Dialog::Tag,
        ] {
            assert!(validation(page, &f, &[]).is_some(), "{}", page.key());
        }
        f.name = "v1".into();
        // An empty tag revision uses HEAD, unlike a checkout or a rebase.
        assert!(validation(Dialog::Tag, &f, &[]).is_none());
        f.location = "/projects".into();
        assert!(validation(Dialog::DefineRemote, &f, &[]).is_none());
        f.reference = "main".into();
        assert!(validation(Dialog::NewWorktree, &f, &[]).is_none());
        f.reference = "refs/remotes/upstream/main".into();
        assert_eq!(
            validation(Dialog::NewWorktree, &f, &[]),
            Some("vcs.worktree_branch_error")
        );
        f.flag = true;
        assert!(validation(Dialog::NewWorktree, &f, &[]).is_some());
        f.branch = "topic".into();
        assert!(validation(Dialog::NewWorktree, &f, &[]).is_none());
        f.name = "../escape".into();
        assert!(validation(Dialog::NewWorktree, &f, &[]).is_some());
        f.name = "file.patch".into();
        for page in [Dialog::Shelve, Dialog::Export] {
            assert!(validation(page, &f, &[file(false)]).is_none());
            f.excluded.insert("src/a.ets".into());
            assert!(validation(page, &f, &[file(false)]).is_some());
            f.excluded.clear();
        }
        assert!(validation(Dialog::Shelve, &f, &[file(true)]).is_some());
        f.flag = true;
        assert!(validation(Dialog::Stash, &f, &[file(true)]).is_some());
        assert!(validation(Dialog::Stash, &f, &[file(false)]).is_none());
        f.steps.push(ReplayStep {
            id: "one".into(),
            action: ReplayAction::Fixup,
        });
        assert!(validation(Dialog::Interactive, &f, &[]).is_some());
        f.steps[0].action = ReplayAction::Pick;
        assert!(validation(Dialog::Interactive, &f, &[]).is_none());
        let mut branch = Fields::default();
        for page in [
            Dialog::NewBranch,
            Dialog::Reword,
            Dialog::ExportCommit,
            Dialog::PushUpTo,
        ] {
            assert!(validation(page, &branch, &[]).is_some(), "{}", page.key());
        }
        branch.name = "topic".into();
        branch.reference = "main".into();
        branch.location = "origin".into();
        assert!(validation(Dialog::NewBranch, &branch, &[]).is_none());
        assert!(validation(Dialog::Reword, &branch, &[]).is_none());
        assert!(validation(Dialog::ExportCommit, &branch, &[]).is_none());
        assert!(validation(Dialog::PushUpTo, &branch, &[]).is_none());
        branch.name.clear();
        branch.reference.clear();
        assert!(validation(Dialog::NewBranch, &branch, &[]).is_some());
    }
}
