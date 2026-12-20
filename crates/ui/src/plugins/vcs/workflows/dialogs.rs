use super::*;
use crate::controls::{labeled_checkbox, menu_action, modal_backdrop, modal_shell, text_field};
use crate::i18n::tr_string;

fn input(key: &'static str, get: fn(&Fields) -> &str, set: fn(&mut Fields, String)) -> AnyElement {
    let fields = crate::projects::local::<Fields>();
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
                .flex_1()
                .h(px(28.))
                .min_w(px(0.))
                .max_length(4096)
                .placeholder(tr_string(key))
                .value(move || fields.with(|s| get(s).to_string()))
                .on_change(move |v: &str| fields.update(|s| set(s, v.into()))),
        )
        .into_element()
}

fn name(key: &'static str) -> AnyElement {
    input(key, |s| &s.name, |s, v| s.name = v)
}

fn reference() -> AnyElement {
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
                crate::projects::local::<Fields>().update(|s| s.reference = full.clone())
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
        .text_color(|| theme().foreground)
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
    close();
    run(Operation::Workflow(flow));
}

fn operations() -> View {
    let mut list = view().flex_col().w_full();
    for (key, action) in [
        ("vcs.commit_tab", open as fn()),
        ("vcs.push", push),
        ("vcs.pull", pull),
        ("vcs.fetch", fetch),
        ("vcs.log", || graph::open(None)),
        ("vcs.shelf", || saved_list(true)),
        ("vcs.unstash", || saved_list(false)),
        ("vcs.clipboard", clipboard),
    ] {
        list = list.child(menu_action(tr(key), move || {
            close();
            action();
        }));
    }
    for page in [
        Dialog::Update,
        Dialog::Rebase,
        Dialog::Reset,
        Dialog::Tag,
        Dialog::Checkout,
        Dialog::NewWorktree,
        Dialog::Worktrees,
        Dialog::Stash,
        Dialog::Shelve,
        Dialog::Export,
        Dialog::Apply,
        Dialog::Remotes,
    ] {
        list = list.child(menu_action(tr(page.key()), move || show(page)));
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
                ReplayAction::Pick => "pick",
                ReplayAction::Edit => "edit",
                ReplayAction::Drop => "drop",
                ReplayAction::Fixup => "fixup",
            };
            list = list.child(
                button_row()
                    .child(secondary_button(SharedString::from(action), move || {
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
                    .child(icon_button(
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
                    ))
                    .child(icon_button(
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
                    )),
            );
        }
        list
    })
    .into_element()
}

fn matches_selection(changes: &[VcsChange], shelf: bool) -> std::collections::BTreeSet<String> {
    changes
        .iter()
        .filter(|c| (!shelf || !c.staged) && c.status != ChangeKind::Conflicted)
        .map(|c| c.path.clone())
        .collect()
}

fn selection(changes: &[VcsChange], shelf: bool) -> View {
    let fields = crate::projects::local::<Fields>();
    let mut list = view().w_full().flex_col().gap_2();
    let paths = matches_selection(changes, shelf);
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
            form = form.child(secondary_button(tr("vcs.add_remote"), || {
                crate::projects::local::<Fields>().set(Fields::default());
                select_page(Dialog::DefineRemote);
            }));
        }
        Dialog::DefineRemote => {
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
                .child(input("vcs.branch_name", |s| &s.branch, |s, v| s.branch = v))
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
            form = form
                .child(reference())
                .child(secondary_button(tr("vcs.interactive"), move || {
                    at(Dialog::Interactive, fields.get_untracked().reference)
                }))
        }
        Dialog::Interactive => {
            if let Some(Snapshot::Replay(items)) = data {
                form = form.child(replay(items));
            }
        }
        Dialog::Tag => form = form.child(name("vcs.tag_name")).child(reference()),
        Dialog::Checkout => form = form.child(reference()),
        Dialog::Stash => {
            form = form
                .child(name("vcs.message"))
                .child(flag("vcs.keep_index"))
        }
        Dialog::Shelve => {
            form = form
                .child(name("vcs.message"))
                .child(selection(&w.changes, true))
        }
        Dialog::Export => {
            form = form
                .child(name("vcs.patch_file"))
                .child(selection(&w.changes, false))
        }
        Dialog::Apply => {
            form = form.child(name("vcs.patch_file")).child(secondary_button(
                tr("vcs.clipboard"),
                || {
                    close();
                    clipboard();
                },
            ))
        }
        Dialog::Compare => {
            for item in store::git::references() {
                let path = fields.get_untracked().reference;
                form = form.child(link(item.name.clone(), move || {
                    close();
                    run(Operation::Query(Query::Compare {
                        path: path.clone(),
                        reference: item.clone(),
                    }));
                }));
            }
        }
        Dialog::Messages => {
            if let Some(Snapshot::Messages(items)) = data {
                for message in items {
                    let value = message.clone();
                    form = form.child(link(message.clone(), move || {
                        draft.update(|d| d.message = value.clone());
                        close();
                    }));
                }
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
                ));
        }
    }
    form.into_element()
}

fn approve(page: Dialog) {
    let f = crate::projects::local::<Fields>().get_untracked();
    let paths = || {
        crate::projects::local::<Window>().with_untracked(|w| {
            matches_selection(&w.changes, page == Dialog::Shelve)
                .difference(&f.excluded)
                .cloned()
                .collect()
        })
    };
    execute(match page {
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
            branch: (!f.branch.is_empty()).then_some(f.branch),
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
            id: f.reference,
        },
        Dialog::Checkout => Workflow::Checkout { id: f.reference },
        Dialog::Stash => Workflow::Stash {
            message: f.name,
            keep_index: f.flag,
        },
        Dialog::Shelve => Workflow::Shelve {
            paths: paths(),
            message: f.name,
        },
        Dialog::Export => Workflow::Export {
            paths: paths(),
            file: f.name,
        },
        Dialog::Apply => Workflow::Apply(PatchSource::File(f.name)),
        _ => return close(),
    });
}

pub(crate) fn dialog() -> AnyElement {
    let page = crate::projects::local::<Route>().get().page;
    let w = crate::projects::local::<Window>().get();
    let mut footer = button_row().justify_end().child(secondary_button(
        tr(if page == Dialog::Checks {
            "modals.close"
        } else {
            "modals.cancel"
        }),
        close,
    ));
    let body = if w.busy {
        text(tr("vcs.busy")).into_element()
    } else if let Some(error) = &w.error {
        message(error.clone())
    } else {
        if !matches!(
            page,
            Dialog::Operations
                | Dialog::Remotes
                | Dialog::Worktrees
                | Dialog::Compare
                | Dialog::Messages
                | Dialog::Checks
        ) {
            footer = footer.child(primary_button(tr("vcs.review_action"), move || {
                approve(page)
            }));
        }
        content(page, &w)
    };
    let width = match page {
        Dialog::Operations | Dialog::Checks => 360.,
        Dialog::Update => 495.,
        _ => 620.,
    };
    modal_backdrop(
        tr(page.key()),
        modal_shell(width)
            .child(
                text(tr(page.key()))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(|| theme().foreground),
            )
            .child(scroll().w_full().max_h(px(412.)).child(body))
            .child(footer),
    )
    .into_element()
}
