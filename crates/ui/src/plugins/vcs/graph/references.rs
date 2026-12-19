//! Folder identities include their namespace and entire prefix. A leaf
//! displays the final component but always sends the full ref to Project.
use super::*;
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
    let label = if depth == 0 {
        nsh_core::t!(match id.kind {
            RefKind::Local => "vcs.local",
            RefKind::Remote => "vcs.remotes",
            RefKind::Tag => "vcs.tags",
        })
    } else {
        id.name.rsplit('/').next().unwrap_or_default().into()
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
            text(SharedString::from(label))
                .truncate()
                .text_size(px(12.))
                .text_color(|| theme().foreground),
        )
        .into_element()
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
    let full = reference
        .as_ref()
        .map(|r| r.name.clone())
        .unwrap_or_else(|| nsh_core::t!("vcs.all_branches"));
    let label = full.rsplit('/').next().unwrap_or_default().to_owned();
    let mut row = view()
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
                .tooltip(
                    nsh_base::tooltip()
                        .child(crate::plugins::vcs::panel::hint(SharedString::from(full))),
                )
                .on_press(move || {
                    crate::projects::local::<Log>().update(|s| s.filter_by(other.clone()));
                    load(false);
                })
                .child(lucide_icon(
                    if checked {
                        Lucide::Check
                    } else {
                        Lucide::GitBranch
                    },
                    13.,
                    || color(theme().ring),
                ))
                .child(
                    text(SharedString::from(label))
                        .flex_1()
                        .text_left()
                        .truncate()
                        .text_size(px(12.))
                        .text_color(|| theme().foreground),
                ),
        );
    if let Some(GitRef { kind, name }) = reference
        && !checked
    {
        row = match kind {
            RefKind::Local => row
                .child(branch_action(
                    Lucide::ArrowRight,
                    "vcs.switch",
                    Operation::SwitchBranch { name: name.clone() },
                ))
                .child(branch_action(
                    Lucide::GitMerge,
                    "vcs.merge_into",
                    Operation::Merge { name: name.clone() },
                ))
                .child(branch_action(
                    Lucide::Trash,
                    "vcs.delete_branch",
                    Operation::DeleteBranch { name },
                )),
            RefKind::Remote => row.child(branch_action(
                Lucide::ArrowDownToLine,
                "vcs.track",
                Operation::Track { name },
            )),
            RefKind::Tag => row
                .child(branch_action(
                    Lucide::ArrowRight,
                    "vcs.checkout",
                    Operation::Workflow(vcs::Workflow::Checkout {
                        id: format!("refs/tags/{name}"),
                    }),
                ))
                .child(branch_action(
                    Lucide::ArrowUpFromLine,
                    "vcs.push_tag",
                    Operation::Workflow(vcs::Workflow::PushTag {
                        name: name.clone(),
                        remote: "origin".into(),
                    }),
                ))
                .child(branch_action(
                    Lucide::Trash,
                    "vcs.delete_tag",
                    Operation::Workflow(vcs::Workflow::DeleteTag { name }),
                )),
        };
    }
    row.into_element()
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
    if let Some(head) = refs
        .iter()
        .find(|r| r.kind == RefKind::Local && r.name == current)
        .cloned()
    {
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
                    crate::projects::local::<Log>().update(|s| s.filter_by(Some(head.clone())));
                    load(false);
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
