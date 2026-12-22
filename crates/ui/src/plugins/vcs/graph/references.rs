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

fn folder(id: GitRef, depth: usize, closed: bool) -> AnyElement {
    let kind = id.kind;
    let name = id.name.rsplit('/').next().unwrap_or_default().to_owned();
    let label = move || -> SharedString {
        if depth == 0 {
            tr(match kind {
                RefKind::Local => "vcs.local",
                RefKind::Remote => "vcs.remotes",
                RefKind::Tag => "vcs.tags",
            })()
        } else {
            name.clone().into()
        }
    };
    button()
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
                if !f.0.remove(&id) {
                    f.0.insert(id.clone());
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
        )
        .into_element()
}

// The hover button and secondary click offer exactly the same operations.
// begin() keeps writes on the existing review and confirmation path.
fn actions(reference: &GitRef) -> Vec<AnyElement> {
    let item = |icon, key, op: Operation| {
        icon_menu_action(Some(icon), tr(key), None, move || {
            begin(Provider::git(), op.clone())
        })
        .disabled(writing)
        .into_element()
    };
    let name = reference.name.clone();
    let tag = name.clone();
    let rename = name.clone();
    let source = name.clone();
    match reference.kind {
        RefKind::Local => vec![
            item(
                Lucide::ArrowRight,
                "vcs.switch",
                Operation::SwitchBranch { name: name.clone() },
            ),
            item(
                Lucide::GitMerge,
                "vcs.merge_into",
                Operation::Merge { name: name.clone() },
            ),
            icon_menu_action(
                Some(Lucide::ArrowUpFromLine),
                tr("vcs.push"),
                None,
                move || workflows::at(workflows::Dialog::Push, source.clone()),
            )
            .disabled(writing)
            .into_element(),
            icon_menu_action(None, tr("vcs.rename_branch"), None, move || {
                workflows::at(workflows::Dialog::RenameBranch, rename.clone())
            })
            .disabled(writing)
            .into_element(),
            menu_divider().into_element(),
            item(
                Lucide::Trash,
                "vcs.delete_branch",
                Operation::DeleteBranch { name: name.clone() },
            ),
            item(
                Lucide::Trash,
                "vcs.force_delete",
                Operation::Workflow(vcs::Workflow::ForceDeleteBranch { name }),
            ),
        ],
        RefKind::Remote => {
            let mut actions = vec![item(
                Lucide::ArrowDownToLine,
                "vcs.track",
                Operation::Track { name: name.clone() },
            )];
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
            icon_menu_action(
                Some(Lucide::ArrowUpFromLine),
                tr("vcs.push_tag"),
                None,
                move || {
                    workflows::at(workflows::Dialog::PushTag, tag.clone());
                },
            )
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
    let Some(reference) = reference.filter(|_| !checked) else {
        return row.into_element();
    };
    let more = icon_menu(Lucide::Ellipsis, "vcs.branch_actions", 24.).children(actions(&reference));
    with_context_menu(
        row.child(
            view()
                .opacity(0.)
                .group_hover(|s| s.opacity(1.))
                .group_focus_within(|s| s.opacity(1.))
                .child(more),
        ),
        actions(&reference),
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
                folder(id, depth, closed)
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
    }

    #[test]
    fn destructive_branch_operations_stay_in_the_menu() -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<ReferenceRows>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("feature")?;
        assert!(!app.shows("Delete merged branch"));
        app.right_click("feature")?;
        app.wait_for("Switch branch")?;
        app.wait_for("Delete merged branch")?;
        app.press_key("escape")?;
        app.wait_for_gone("Delete merged branch", std::time::Duration::from_secs(1))?;
        app.wait_for("main")
    }
}
