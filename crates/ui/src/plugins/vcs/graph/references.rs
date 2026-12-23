//! Folder identities include their namespace and entire prefix. A leaf
//! displays the final component but always sends the full ref to Project.
use super::*;
use crate::controls::{icon_menu, icon_menu_action, menu_divider, with_context_menu};
use std::collections::BTreeSet;
use vcs::{GitRef, RefKind};

#[derive(Clone, Default)]
pub(super) struct Folders(BTreeSet<GitRef>);

#[derive(Debug, PartialEq)]
enum Row {
    Folder(GitRef, usize),
    Leaf(GitRef, usize),
}

fn rows(mut refs: Vec<GitRef>, collapsed: &Folders) -> Vec<Row> {
    refs.sort_by(|a, b| {
        a.kind
            .cmp(&b.kind)
            .then_with(|| a.name.split('/').cmp(b.name.split('/')))
    });
    let mut result = Vec::new();
    let mut emitted = BTreeSet::new();
    'next: for item in refs {
        let mut depth = 0;
        for end in std::iter::once(0).chain(item.name.match_indices('/').map(|(n, _)| n)) {
            let folder = GitRef {
                kind: item.kind,
                name: item.name[..end].into(),
            };
            if emitted.insert(folder.clone()) {
                result.push(Row::Folder(folder.clone(), depth));
            }
            if collapsed.0.contains(&folder) {
                continue 'next;
            }
            depth += 1;
        }
        result.push(Row::Leaf(item, depth));
    }
    result
}

fn folder(id: GitRef, depth: usize, closed: bool, current: &str) -> AnyElement {
    let kind = id.kind;
    let name = id.name.rsplit('/').next().unwrap_or_default().to_owned();
    let label = {
        let name = name.clone();
        move || -> SharedString {
            if depth == 0 {
                tr(match kind {
                    RefKind::Local => "vcs.local",
                    RefKind::Remote => "vcs.remotes",
                    RefKind::Tag => "vcs.tags",
                })()
            } else {
                name.clone().into()
            }
        }
    };
    let toggle_id = id.clone();
    let row = button()
        .w_full()
        .h(px(24.))
        .flex_row()
        .items_center()
        .pl(px(4. + 12. * depth.min(6) as f32))
        .gap_1()
        .rounded(px(4.))
        .hover(|s| s.bg(|| theme().accent))
        .on_press(move || {
            crate::projects::local::<Folders>().update(|f| {
                if !f.0.remove(&toggle_id) {
                    f.0.insert(toggle_id.clone());
                }
            })
        })
        .child(lucide_icon(
            if closed {
                Lucide::ChevronRight
            } else {
                Lucide::ChevronDown
            },
            11.,
            || color(theme().muted_foreground),
        ))
        .child(lucide_icon(
            if closed {
                Lucide::Folder
            } else {
                Lucide::FolderOpen
            },
            13.,
            || color(theme().ring),
        ))
        .child(
            text(label)
                .truncate()
                .text_size(px(12.))
                .text_color(|| theme().foreground),
        );
    let mut items = Vec::new();
    let toggle = id.clone();
    let closed_text = if closed {
        "vcs.expand_group"
    } else {
        "vcs.collapse_group"
    };
    items.push(
        icon_menu_action(Some(Lucide::Folder), tr(closed_text), None, move || {
            crate::projects::local::<Folders>().update(|f| {
                if !f.0.remove(&toggle) {
                    f.0.insert(toggle.clone());
                }
            })
        })
        .into_element(),
    );
    if !current.is_empty() {
        let branch = current.to_owned();
        items.push(
            icon_menu_action(
                Some(Lucide::GitBranch),
                SharedString::from(nsh_core::t!("vcs.new_branch_from", branch = current)),
                None,
                move || workflows::at(workflows::Dialog::NewBranch, branch.clone()),
            )
            .disabled(writing)
            .into_element(),
        );
        let source = current.to_owned();
        items.push(
            icon_menu_action(
                Some(Lucide::ArrowUpFromLine),
                tr("vcs.update_action"),
                None,
                move || workflows::at(workflows::Dialog::Update, source.clone()),
            )
            .disabled(writing)
            .into_element(),
        );
    }
    if kind == RefKind::Remote {
        items.push(
            icon_menu_action(
                Some(Lucide::CloudDownload),
                tr("vcs.fetch_all"),
                None,
                move || {
                    begin(
                        Provider::git(),
                        Operation::Workflow(vcs::Workflow::FetchAll),
                    )
                },
            )
            .disabled(writing)
            .into_element(),
        );
    }
    with_context_menu(row, items).into_element()
}

fn show_diff_with_working_tree(reference: String) {
    if writing() {
        return;
    }
    let Some(root) = store::git::selected() else {
        return;
    };
    super::super::diff_tabs::history_detail(
        root,
        Operation::CompareWorkingTree { reference },
        false,
    );
}

// The hover button and secondary click offer exactly the same operations.
// begin() keeps writes on the existing review and confirmation path.
fn actions(reference: &GitRef, current: &str) -> Vec<AnyElement> {
    let item = |icon: Lucide, key: &'static str, op: Operation| {
        icon_menu_action(Some(icon), tr(key), None, move || {
            begin(Provider::git(), op.clone())
        })
        .disabled(writing)
        .into_element()
    };
    let workflow = |icon: Lucide, key: &'static str, flow: vcs::Workflow| {
        icon_menu_action(Some(icon), tr(key), None, move || {
            begin(Provider::git(), Operation::Workflow(flow.clone()))
        })
        .disabled(writing)
        .into_element()
    };
    let name = reference.name.clone();
    let source_ref = match reference.kind {
        RefKind::Local => name.clone(),
        RefKind::Remote => format!("refs/remotes/{name}"),
        RefKind::Tag => format!("refs/tags/{name}"),
    };
    let working_ref = source_ref.clone();
    let new_branch_from = {
        let name = name.clone();
        let source = source_ref.clone();
        move || -> AnyElement {
            icon_menu_action(
                Some(Lucide::GitBranch),
                SharedString::from(nsh_core::t!("vcs.new_branch_from", branch = name.clone())),
                None,
                move || workflows::at(workflows::Dialog::NewBranch, source.clone()),
            )
            .disabled(writing)
            .into_element()
        }
    };
    let new_worktree_from = {
        let name = name.clone();
        let source = source_ref.clone();
        move || -> AnyElement {
            icon_menu_action(
                Some(Lucide::FolderPlus),
                SharedString::from(nsh_core::t!("vcs.new_worktree_from", branch = name.clone())),
                None,
                move || workflows::at(workflows::Dialog::NewWorktree, source.clone()),
            )
            .disabled(writing)
            .into_element()
        }
    };
    let show_diff = {
        let reference = working_ref.clone();
        let label = tr("vcs.show_diff_with_working_tree");
        move || -> AnyElement {
            let value = reference.clone();
            icon_menu_action(Some(Lucide::GitCompare), label, None, move || {
                show_diff_with_working_tree(value.clone())
            })
            .into_element()
        }
    };
    let compare_with_current = {
        let from = reference.clone();
        let current = current.to_owned();
        move || -> AnyElement {
            let label = SharedString::from(nsh_core::t!(
                "vcs.compare_with_branch",
                branch = current.clone()
            ));
            let from = from.clone();
            let to = GitRef {
                kind: RefKind::Local,
                name: current.clone(),
            };
            icon_menu_action(Some(Lucide::GitCompare), label, None, move || {
                workflows::compare_branches(from.clone(), to.clone())
            })
            .into_element()
        }
    };
    match reference.kind {
        RefKind::Local if name == current => vec![
            new_branch_from(),
            icon_menu_action(
                Some(Lucide::ArrowUpFromLine),
                tr("vcs.update_action"),
                None,
                {
                    let source = name.clone();
                    move || workflows::at(workflows::Dialog::Update, source.clone())
                },
            )
            .disabled(writing)
            .into_element(),
            show_diff(),
            icon_menu_action(
                Some(Lucide::ArrowUpFromLine),
                tr("vcs.push_branch"),
                None,
                {
                    let source = name.clone();
                    move || workflows::at(workflows::Dialog::Push, source.clone())
                },
            )
            .disabled(writing)
            .into_element(),
            icon_menu_action(
                Some(Lucide::Pencil),
                tr("vcs.rename_branch_action"),
                None,
                {
                    let branch = name.clone();
                    move || workflows::at(workflows::Dialog::RenameBranch, branch.clone())
                },
            )
            .disabled(writing)
            .into_element(),
            new_worktree_from(),
        ],
        RefKind::Local => {
            let checkout_rebase = SharedString::from(nsh_core::t!(
                "vcs.checkout_rebase_onto",
                onto = current.to_owned()
            ));
            let merge_into = SharedString::from(nsh_core::t!(
                "vcs.merge_branch_into",
                branch = name.clone(),
                into = current.to_owned()
            ));
            let rebase_onto = SharedString::from(nsh_core::t!(
                "vcs.rebase_onto",
                branch = current.to_owned(),
                onto = name.clone()
            ));
            vec![
                item(
                    Lucide::ArrowRight,
                    "vcs.checkout_branch",
                    Operation::SwitchBranch { name: name.clone() },
                ),
                new_branch_from(),
                {
                    let branch = name.clone();
                    let onto = current.to_owned();
                    icon_menu_action(Some(Lucide::GitBranch), checkout_rebase, None, move || {
                        begin(
                            Provider::git(),
                            Operation::Workflow(vcs::Workflow::CheckoutRebase {
                                branch: branch.clone(),
                                onto: onto.clone(),
                            }),
                        )
                    })
                    .disabled(writing)
                    .into_element()
                },
                {
                    let branch = name.clone();
                    icon_menu_action(Some(Lucide::GitMerge), merge_into, None, move || {
                        begin(
                            Provider::git(),
                            Operation::Merge {
                                name: branch.clone(),
                            },
                        );
                    })
                    .disabled(writing)
                    .into_element()
                },
                {
                    let base = name.clone();
                    icon_menu_action(Some(Lucide::GitBranch), rebase_onto, None, move || {
                        begin(
                            Provider::git(),
                            Operation::Workflow(vcs::Workflow::Rebase {
                                base: base.clone(),
                                steps: None,
                            }),
                        );
                    })
                    .disabled(writing)
                    .into_element()
                },
                workflow(
                    Lucide::ArrowDownToLine,
                    "vcs.update_action",
                    vcs::Workflow::UpdateBranch {
                        branch: name.clone(),
                    },
                ),
                compare_with_current(),
                show_diff(),
                icon_menu_action(
                    Some(Lucide::ArrowUpFromLine),
                    tr("vcs.push_branch"),
                    None,
                    {
                        let source = name.clone();
                        move || workflows::at(workflows::Dialog::Push, source.clone())
                    },
                )
                .disabled(writing)
                .into_element(),
                icon_menu_action(
                    Some(Lucide::Pencil),
                    tr("vcs.rename_branch_action"),
                    None,
                    {
                        let branch = name.clone();
                        move || workflows::at(workflows::Dialog::RenameBranch, branch.clone())
                    },
                )
                .disabled(writing)
                .into_element(),
                new_worktree_from(),
                menu_divider().into_element(),
                item(
                    Lucide::Trash,
                    "vcs.delete_branch_action",
                    Operation::DeleteBranch { name: name.clone() },
                ),
                item(
                    Lucide::Trash,
                    "vcs.force_delete",
                    Operation::Workflow(vcs::Workflow::ForceDeleteBranch { name }),
                ),
            ]
        }
        RefKind::Remote => {
            let rebase_label = SharedString::from(nsh_core::t!(
                "vcs.rebase_onto",
                branch = current.to_owned(),
                onto = name.clone()
            ));
            let merge_label = SharedString::from(nsh_core::t!(
                "vcs.merge_branch_into",
                branch = name.clone(),
                into = current.to_owned()
            ));
            let rebase_online = SharedString::from(nsh_core::t!(
                "vcs.checkout_rebase_onto",
                onto = current.to_owned()
            ));
            let mut actions = vec![
                item(
                    Lucide::ArrowRight,
                    "vcs.checkout_branch",
                    Operation::Track { name: name.clone() },
                ),
                new_branch_from(),
                {
                    let branch = name.clone();
                    let onto = current.to_owned();
                    icon_menu_action(Some(Lucide::GitBranch), rebase_online, None, move || {
                        begin(
                            Provider::git(),
                            Operation::Workflow(vcs::Workflow::CheckoutRebase {
                                branch: branch.clone(),
                                onto: onto.clone(),
                            }),
                        )
                    })
                    .disabled(writing)
                    .into_element()
                },
                {
                    let source = name.clone();
                    let target = current.to_owned();
                    icon_menu_action(Some(Lucide::GitMerge), merge_label, None, move || {
                        begin(
                            Provider::git(),
                            Operation::Workflow(vcs::Workflow::MergeRef {
                                source: source.clone(),
                                target: target.clone(),
                            }),
                        )
                    })
                    .disabled(writing)
                    .into_element()
                },
                {
                    let base = name.clone();
                    icon_menu_action(Some(Lucide::GitBranch), rebase_label, None, move || {
                        begin(
                            Provider::git(),
                            Operation::Workflow(vcs::Workflow::Rebase {
                                base: base.clone(),
                                steps: None,
                            }),
                        )
                    })
                    .disabled(writing)
                    .into_element()
                },
            ];
            if let Some((remote, _)) = name.split_once('/') {
                actions.push(workflow(
                    Lucide::CloudDownload,
                    "vcs.update_action",
                    vcs::Workflow::FetchRemote {
                        remote: remote.to_owned(),
                    },
                ));
            }
            actions.push(compare_with_current());
            actions.push(show_diff());
            actions.push(new_worktree_from());
            actions.push(menu_divider().into_element());
            if let Some((remote, branch)) = name.split_once('/') {
                actions.push(item(
                    Lucide::Trash,
                    "vcs.delete_remote",
                    Operation::Workflow(vcs::Workflow::DeleteRemoteBranch {
                        remote: remote.into(),
                        branch: branch.into(),
                    }),
                ));
            }
            actions
        }
        RefKind::Tag => vec![
            item(
                Lucide::ArrowRight,
                "vcs.checkout",
                Operation::Workflow(vcs::Workflow::Checkout {
                    id: format!("refs/tags/{name}"),
                }),
            ),
            icon_menu_action(Some(Lucide::ArrowUpFromLine), tr("vcs.push_tag"), None, {
                let tag = name.clone();
                move || {
                    workflows::at(workflows::Dialog::PushTag, tag.clone());
                }
            })
            .disabled(writing)
            .into_element(),
            menu_divider().into_element(),
            item(
                Lucide::Trash,
                "vcs.delete_tag",
                Operation::Workflow(vcs::Workflow::DeleteTag { name }),
            ),
        ],
    }
}

fn leaf(
    reference: Option<GitRef>,
    depth: usize,
    selected: &Option<GitRef>,
    current: &str,
) -> AnyElement {
    let active = &reference == selected;
    let other = reference.clone();
    let checked = reference
        .as_ref()
        .is_some_and(|r| r.kind == RefKind::Local && r.name == current);
    let kind = reference.as_ref().map(|r| r.kind);
    let name = reference.as_ref().map(|r| r.name.clone());
    let full = move || {
        name.clone()
            .map(SharedString::from)
            .unwrap_or_else(|| tr("vcs.all_branches")())
    };
    let label = reference
        .as_ref()
        .map(|r| r.name.rsplit('/').next().unwrap_or_default().to_owned());
    let label = move || {
        label
            .clone()
            .map(SharedString::from)
            .unwrap_or_else(|| tr("vcs.all_branches")())
    };
    let row = view()
        .group()
        .w_full()
        .min_w(px(0.))
        .flex_row()
        .h(px(26.))
        .items_center()
        .rounded(px(4.))
        .bg(move || item_background(active, false))
        .hover(move |s| s.bg(move || item_background(active, true)))
        .child(
            button()
                .flex_1()
                .min_w(px(0.))
                .h_full()
                .pl(px(6. + 12. * depth.min(6) as f32))
                .gap_1()
                .flex_row()
                .items_center()
                .tooltip(crate::controls::hint_tooltip(full))
                .on_press(move || {
                    crate::projects::local::<Log>().update(|s| s.filter_by(other.clone()));
                    load(false);
                })
                .child(lucide_icon(
                    match kind {
                        Some(RefKind::Tag) => Lucide::Tag,
                        Some(RefKind::Remote) => Lucide::Globe,
                        _ if checked => Lucide::Check,
                        _ => Lucide::GitBranch,
                    },
                    13.,
                    || color(theme().ring),
                ))
                .child(
                    text(label)
                        .flex_1()
                        .text_left()
                        .truncate()
                        .text_size(px(12.))
                        .text_color(|| theme().foreground),
                ),
        );
    let Some(reference) = reference else {
        return row.into_element();
    };
    let more = icon_menu(Lucide::Ellipsis, "vcs.branch_actions", 24.)
        .children(actions(&reference, current));
    with_context_menu(
        row.child(
            view()
                .opacity(0.)
                .group_hover(|s| s.opacity(1.))
                .group_focus_within(|s| s.opacity(1.))
                .child(more),
        ),
        actions(&reference, current),
    )
    .into_element()
}

#[derive(Default, Clone)]
pub(super) struct Search(String);
pub(super) fn search() -> AnyElement {
    let search = crate::projects::local::<Search>();
    text_field()
        .flex_1()
        .min_w(px(0.))
        .h(px(26.))
        .placeholder(tr_string("vcs.ref_search"))
        .value(move || search.with(|s| s.0.clone()))
        .on_change(move |s: &str| search.set(Search(s.into())))
        .into_element()
}

pub(super) fn branches() -> AnyElement {
    let current = store::git_branch().unwrap_or_default();
    let selected = crate::projects::local::<Log>().with(|s| s.branch.clone());
    let query = crate::projects::local::<Search>().with(|s| s.0.trim().to_lowercase());
    let mut refs = store::git::references();
    let head = refs
        .iter()
        .find(|r| r.kind == RefKind::Local && r.name == current)
        .cloned();
    let collapsed = if query.is_empty() {
        crate::projects::local::<Folders>().get()
    } else {
        refs.retain(|r| r.name.to_lowercase().contains(&query));
        Folders::default()
    };
    let mut list = view()
        .w_full()
        .flex_col()
        .p_1()
        .child(leaf(None, 0, &selected, &current));
    if query.is_empty() || "head".contains(&query) || current.to_lowercase().contains(&query) {
        list = list.child(
            button()
                .w_full()
                .h(px(24.))
                .pl(px(6.))
                .flex_row()
                .items_center()
                .gap_1()
                .hover(|s| s.bg(|| theme().accent))
                .on_press(move || {
                    if let Some(head) = &head {
                        crate::projects::local::<Log>().update(|s| s.filter_by(Some(head.clone())));
                        load(false);
                    } else {
                        edit_search(
                            |search| {
                                search.jump = true;
                                search.text = "HEAD".into();
                            },
                            true,
                        );
                    }
                })
                .child(lucide_icon(Lucide::GitCommitHorizontal, 13., || {
                    color(theme().ring)
                }))
                .child(
                    text(tr("vcs.head"))
                        .text_size(px(12.))
                        .text_color(|| theme().foreground),
                ),
        );
    }
    for row in rows(refs, &collapsed) {
        list = list.child(match row {
            Row::Folder(id, depth) => {
                let closed = collapsed.0.contains(&id);
                folder(id, depth, closed, &current)
            }
            Row::Leaf(item, depth) => leaf(Some(item), depth, &selected, &current),
        });
    }
    scroll().size_full().child(list).into_element()
}

#[test]
fn slash_folders_keep_nested_names_distinct_and_collapse_independently() {
    let local = |name: &str| GitRef {
        kind: RefKind::Local,
        name: name.into(),
    };
    let remote = GitRef {
        kind: RefKind::Remote,
        name: "origin/feature/ui/log".into(),
    };
    let refs = vec![
        local("feature/ui/log"),
        local("feature/ui/tree"),
        local("hotfix/ui/log"),
        local("main"),
        remote.clone(),
    ];
    let visible = rows(refs.clone(), &Folders::default());
    assert_eq!(
        visible
            .iter()
            .filter(|row| **row == Row::Folder(local("feature/ui"), 2))
            .count(),
        1
    );
    assert!(visible.contains(&Row::Leaf(local("feature/ui/log"), 3)));
    let hidden = rows(refs, &Folders(BTreeSet::from([local("feature/ui")])));
    assert!(!hidden.contains(&Row::Leaf(local("feature/ui/tree"), 3)));
    assert!(hidden.contains(&Row::Leaf(local("hotfix/ui/log"), 3)));
    assert!(hidden.contains(&Row::Leaf(remote, 4)));
    assert!(hidden.contains(&Row::Leaf(local("main"), 1)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[component]
    fn ReferenceRows() -> impl IntoElement {
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::theme::apply_ide_theme();
        let local = |name: &str| {
            Some(GitRef {
                kind: RefKind::Local,
                name: name.into(),
            })
        };
        view()
            .size_full()
            .flex_col()
            .child(leaf(local("main"), 1, &None, "main"))
            .child(leaf(local("topic/feature"), 2, &None, "main"))
            .child(leaf(
                Some(GitRef {
                    kind: RefKind::Remote,
                    name: "origin/upstream".into(),
                }),
                1,
                &None,
                "main",
            ))
            .child(folder(
                GitRef {
                    kind: RefKind::Local,
                    name: String::new(),
                },
                0,
                false,
                "main",
            ))
    }

    #[test]
    fn destructive_branch_operations_stay_in_the_menu() -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<ReferenceRows>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("feature")?;
        assert!(!app.shows("Force Delete Branch"));
        app.right_click("feature")?;
        app.wait_for("Checkout")?;
        app.wait_for("Force Delete Branch")?;
        app.wait_for("Merge 'topic/feature' into 'main'")?;
        app.press_key("escape")?;
        app.wait_for_gone("Force Delete Branch", std::time::Duration::from_secs(1))?;
        app.wait_for("main")
    }

    #[test]
    fn current_remote_and_group_menus_expose_dev_eco_actions() -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<ReferenceRows>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = nsh_engine::Size::new(px(1100.), px(820.));
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("upstream")?;
        app.right_click("main")?;
        app.wait_for("Rename…")?;
        app.wait_for("Push…")?;
        app.wait_for("New Worktree from 'main'…")?;
        app.press_key("escape")?;
        app.wait_for_gone("Rename…", std::time::Duration::from_secs(1))?;
        app.right_click("upstream")?;
        app.wait_for("Compare with 'main'")?;
        app.wait_for("Rebase 'main' onto 'origin/upstream'")?;
        app.wait_for("Show Diff with Working Tree")?;
        app.press_key("escape")?;
        app.wait_for_gone("Compare with 'main'", std::time::Duration::from_secs(1))?;
        app.right_click("Local")?;
        app.wait_for("New Branch from 'main'…")?;
        app.wait_for("Collapse")?;
        Ok(())
    }
}
