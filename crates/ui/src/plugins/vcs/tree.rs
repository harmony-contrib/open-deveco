//! Group and file rows share one keyboard focus. Folding changes only the
//! visible order, never the set of changes a group checkbox represents.
use super::*;
use crate::{
    controls::{
        context_menu_action, hint_tooltip, icon_button, item_background, lucide_icon,
        primary_button, text_field, with_context_menu,
    },
    i18n::tr_string,
    icons::Lucide,
};
use nsh_base::theme;
use nsh_core::element::{KeyOptions, after_render, list, on_key_with};
use std::collections::{BTreeMap, BTreeSet};

const CONFLICTS: &str = "plugin_tools.conflicted";
const STAGED: &str = "plugin_tools.staged";
const CHANGES: &str = "vcs.status";
const UNTRACKED: &str = "plugin_tools.untracked";

fn group(c: &VcsChange) -> &'static str {
    match c.status {
        ChangeKind::Conflicted => CONFLICTS,
        ChangeKind::Untracked => UNTRACKED,
        _ if c.staged => STAGED,
        _ => CHANGES,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Node {
    id: String,
    group: &'static str,
    depth: usize,
    title: String,
    file: Option<usize>,
    count: Option<usize>,
}

impl Node {
    fn list(&self) -> Option<u64> {
        self.id
            .strip_prefix("list:")?
            .split('/')
            .next()?
            .parse()
            .ok()
    }

    fn selection(&self, changes: &[VcsChange]) -> Vec<VcsChange> {
        if let Some(index) = self.file {
            return vec![changes[index].clone()];
        }
        let prefix = self.id.split_once('/').map(|(_, dir)| format!("{dir}/"));
        changes
            .iter()
            .filter(|c| {
                group(c) == self.group
                    && prefix.as_ref().is_none_or(|p| {
                        c.path.starts_with(p)
                            && c.previous.as_deref().is_none_or(|old| old.starts_with(p))
                    })
            })
            .cloned()
            .collect()
    }
}

#[derive(Default)]
struct Folder<'a> {
    dirs: BTreeMap<&'a str, Folder<'a>>,
    files: Vec<(usize, &'a str)>,
}

impl<'a> Folder<'a> {
    fn insert(&mut self, index: usize, path: &'a str) {
        let mut node = self;
        let mut parts = path.split('/').peekable();
        while let Some(name) = parts.next() {
            if parts.peek().is_none() {
                node.files.push((index, name));
                break;
            }
            node = node.dirs.entry(name).or_default();
        }
    }

    fn rows(&self, rows: &mut Vec<Node>, parent: &Node, collapsed: &BTreeSet<String>) {
        for (name, folder) in &self.dirs {
            let mut title = name.to_string();
            let mut node = folder;
            while node.dirs.len() == 1 && node.files.is_empty() {
                let (child, nested) = node.dirs.first_key_value().unwrap();
                title.push('/');
                title.push_str(child);
                node = nested;
            }
            let item = Node {
                id: format!("{}/{title}", parent.id),
                title,
                depth: parent.depth + 1,
                group: parent.group,
                file: None,
                count: None,
            };
            rows.push(item.clone());
            if !collapsed.contains(&item.id) {
                node.rows(rows, &item, collapsed);
            }
        }
        for &(index, name) in &self.files {
            rows.push(Node {
                id: format!("{}/{name}", parent.id),
                title: name.to_string(),
                depth: parent.depth + 1,
                group: parent.group,
                file: Some(index),
                count: None,
            });
        }
    }
}

fn list_rows(
    changes: &[VcsChange],
    collapsed: &BTreeSet<String>,
    data: &open_deveco_core::change_lists::Snapshot,
) -> Vec<Node> {
    let mut groups = BTreeMap::<u64, Vec<usize>>::new();
    let mut seen = BTreeSet::new();
    for (index, change) in changes.iter().enumerate() {
        let Some(owner) = data.files.get(&change.path) else {
            continue;
        };
        if seen.insert(&change.path) {
            for id in std::iter::once(owner.list)
                .chain(owner.blocks.values().copied())
                .collect::<BTreeSet<_>>()
            {
                groups.entry(id).or_default().push(index);
            }
        }
    }
    let mut rows = Vec::new();
    for list in &data.lists {
        let indices = groups.remove(&list.id).unwrap_or_default();
        let id = format!("list:{}", list.id);
        let mut title = lists::title(list);
        if data.active == list.id {
            title.push_str(&format!(" · {}", nsh_core::t!("change_lists.active")));
        }
        rows.push(Node {
            id: id.clone(),
            title,
            depth: 0,
            group: "change_lists.title",
            file: None,
            count: Some(indices.len()),
        });
        if collapsed.contains(&id) {
            continue;
        }
        for index in indices {
            let path = &changes[index].path;
            let title = if data.files[path].blocks.is_empty() {
                path.clone()
            } else {
                format!("{path} · {}", nsh_core::t!("change_lists.split"))
            };
            rows.push(Node {
                id: format!("{id}/{path}"),
                title,
                depth: 1,
                group: "change_lists.title",
                file: Some(index),
                count: None,
            });
        }
    }
    rows
}

fn visible(changes: &[VcsChange], collapsed: &BTreeSet<String>) -> Vec<Node> {
    let mut rows = Vec::new();
    for key in [CONFLICTS, STAGED, CHANGES, UNTRACKED] {
        let mut folder = Folder::default();
        let mut count = 0;
        for (i, c) in changes.iter().enumerate().filter(|(_, c)| group(c) == key) {
            count += 1;
            if !collapsed.contains(key) {
                folder.insert(i, &c.path);
            }
        }
        if count > 0 {
            let item = Node {
                id: key.into(),
                title: nsh_core::t!(key),
                depth: 0,
                group: key,
                file: None,
                count: Some(count),
            };
            rows.push(item.clone());
            folder.rows(&mut rows, &item, collapsed);
        }
    }
    rows
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Focus {
    Initial,
    Message,
    Tree,
    Outside,
}

#[derive(Clone, Copy)]
pub(super) struct Cursor {
    selected: Signal<String>,
    collapsed: Signal<BTreeSet<String>>,
    focus: Signal<Focus>,
}

impl Cursor {
    pub(super) fn new() -> Self {
        Self {
            selected: signal(String::new()),
            collapsed: signal(BTreeSet::new()),
            focus: signal(Focus::Initial),
        }
    }

    fn toggle(self, id: &str) {
        self.collapsed.update(|ids| {
            if !ids.remove(id) {
                ids.insert(id.to_owned());
            }
        });
    }

    fn bind(self, anchor: ElementRef, target: Focus) {
        anchor.on_focus_in(move || self.focus.set(target));
        anchor.on_focus_out(move || {
            if self.focus.get_untracked() == target {
                self.focus.set(Focus::Outside);
            }
        });
    }
}

#[derive(Clone, Copy)]
struct Tree {
    cursor: Cursor,
    rows: Memo<Vec<Node>>,
    selected: Memo<usize>,
    anchor: ElementRef,
    mounted: Stored<BTreeMap<usize, ElementRef>>,
    provider: Stored<Provider>,
    root: Stored<PathBuf>,
    changes: Stored<Arc<Vec<VcsChange>>>,
}

impl Tree {
    fn select(self, row: &Node) {
        self.anchor.focus();
        self.cursor.selected.set(row.id.clone());
        if self.provider.with(|p| p.id.is_empty())
            && preview::visible::<false>()
            && let Some(c) = self.file(row)
        {
            preview::change(&c);
        }
    }

    fn reveal(self, rank: usize) {
        if let Some(row) = self.mounted.with(|visible| visible.get(&rank).copied()) {
            row.reveal(Default::default());
        } else {
            self.anchor.scroll_to_index(
                rank as u32,
                nsh_core::geometry::percentage(0.5),
                px(0.),
                false,
            );
        }
    }

    fn file(self, row: &Node) -> Option<VcsChange> {
        row.file
            .map(|i| self.changes.with(|files| files[i].clone()))
    }

    fn open(self, row: &Node, edit: bool) {
        let Some(c) = self.file(row) else {
            self.cursor.toggle(&row.id);
            return;
        };
        if self.provider.with(|p| p.id.is_empty()) {
            if edit {
                edit_change(&c);
            } else {
                preview_change(&c);
            }
        } else if c.status == ChangeKind::Conflicted {
            run(Operation::Conflict { path: c.path });
        } else {
            run(Operation::Diff {
                path: c.path,
                staged: c.staged,
            });
        }
    }

    fn check(self, row: &Node) {
        if let Some(id) = row.list() {
            lists::check(id);
            return;
        }
        let native = self.provider.with(|p| p.id.is_empty());
        if native && row.group != CONFLICTS {
            let changes = self.changes.with(|files| row.selection(files));
            let root = self.root.with(|root| root.clone());
            stage_selection(&root, changes);
        } else if let Some(c) = self.file(row) {
            run(match (c.status, c.staged) {
                (ChangeKind::Conflicted, _) if native => Operation::MergeEditor { path: c.path },
                (ChangeKind::Conflicted, _) => Operation::Resolve { path: c.path },
                (_, true) => Operation::Unstage { path: c.path },
                _ => Operation::Stage { path: c.path },
            });
        }
    }

    fn key(self, key: &str) {
        let i = self.selected.get_untracked();
        let Some(node) = self.rows.with_untracked(|rows| rows.get(i).cloned()) else {
            return;
        };
        let folded = self
            .cursor
            .collapsed
            .with_untracked(|ids| ids.contains(&node.id));
        match key {
            "mod+n" => lists::new_list(),
            "mod+shift+m" => {
                if let Some(c) = self.file(&node)
                    && c.status != ChangeKind::Conflicted
                {
                    lists::move_to(c.path)
                }
            }
            "space" => self.check(&node),
            "mod+d" if node.file.is_some() => self.open(&node, false),
            "enter" => self.open(&node, false),
            "f4" if node.file.is_some() => self.open(&node, true),
            "left" | "right" if node.file.is_none() && folded == (key == "right") => {
                self.cursor.toggle(&node.id)
            }
            _ => {
                let next = self.rows.with_untracked(|rows| {
                    let target = match key {
                        "up" => i.checked_sub(1)?,
                        "down" => i + 1,
                        "home" => 0,
                        "end" => rows.len().checked_sub(1)?,
                        "left" => rows[..i].iter().rposition(|r| r.depth < node.depth)?,
                        "right" if rows.get(i + 1)?.depth > node.depth => i + 1,
                        _ => return None,
                    };
                    Some((target, rows.get(target)?.clone()))
                });
                if let Some((rank, row)) = next {
                    self.select(&row);
                    self.reveal(rank);
                }
            }
        }
    }
}

fn keys(focus: Signal<Focus>, tree: Tree) {
    effect(move || {
        if focus.get() == Focus::Tree {
            for key in [
                "up", "down", "left", "right", "home", "end", "space", "mod+d", "enter", "f4",
            ]
            .into_iter()
            .chain(
                ["mod+n", "mod+shift+m"]
                    .into_iter()
                    .filter(|_| tree.provider.with(|p| p.id.is_empty())),
            ) {
                on_key_with(
                    key,
                    KeyOptions {
                        for_focus: true,
                        repeat: matches!(key, "up" | "down"),
                        ..Default::default()
                    },
                    move |_| tree.key(key),
                );
            }
        }
    });
}

fn commit_keys(
    cursor: Cursor,
    native: bool,
    disabled: impl Fn() -> bool + Copy + 'static,
    submit: impl Fn(bool) + Copy + 'static,
) {
    effect(move || {
        if cursor.focus.get() != Focus::Message {
            return;
        }
        for (key, push) in [("mod+enter", false), ("mod+alt+k", true)] {
            if native || !push {
                on_key_with(
                    key,
                    KeyOptions {
                        when: nsh_core::keymap::When::Always,
                        for_focus: true,
                        ..Default::default()
                    },
                    move |_| {
                        if !disabled() {
                            submit(push);
                        }
                    },
                );
            }
        }
    });
}

fn checkbox(tree: Tree, node: &Node, provider: &Provider) -> Option<AnyElement> {
    if let Some(id) = node.list() {
        if node.file.is_some() {
            return None;
        }
        let row = node.clone();
        let selected = move || lists::checked() == Some(id);
        return Some(
            view()
                .role(AccessibilityRole::Checkbox)
                .label(tr("change_lists.check"))
                .focusable(false)
                .test_id(&format!("commit-check:{}", node.id))
                .accessibility_state(move || AccessibilityState {
                    checked: Some(if selected() {
                        nsh_core::Checked::True
                    } else {
                        nsh_core::Checked::False
                    }),
                    ..Default::default()
                })
                .on_press(move |_: &PressEvent| {
                    tree.select(&row);
                    tree.check(&row)
                })
                .w(px(20.))
                .h(px(20.))
                .items_center()
                .justify_center()
                .child(lucide_icon(
                    move || {
                        if selected() {
                            Lucide::SquareCheck
                        } else {
                            Lucide::Square
                        }
                    },
                    15.,
                    || color(theme().ring),
                ))
                .into_element(),
        );
    }
    let native = provider.id.is_empty();
    let group = node.file.is_none();
    let conflict = node.group == CONFLICTS;
    let staged = node.group == STAGED;
    if group && (!native || conflict) {
        return None;
    }
    let (icon, label, action) = match (conflict, staged) {
        (true, _) if native => (Lucide::GitMerge, "vcs.conflict", "mergeEditor"),
        (true, _) => (Lucide::CircleCheckBig, "vcs.resolve", "resolve"),
        (_, true) => (
            Lucide::SquareCheck,
            if group {
                "vcs.unstage_all"
            } else {
                "vcs.unstage"
            },
            "unstage",
        ),
        _ => (
            Lucide::Square,
            if group { "vcs.stage_all" } else { "vcs.stage" },
            "stage",
        ),
    };
    if !provider.supports(action) {
        return None;
    }
    let row = node.clone();
    Some(
        view()
            .role(if conflict {
                AccessibilityRole::Button
            } else {
                AccessibilityRole::Checkbox
            })
            .label(tr(label))
            .focusable(false)
            .test_id(&format!("commit-check:{}", node.id))
            .accessibility_state(move || AccessibilityState {
                checked: (!conflict).then_some(if staged {
                    nsh_core::Checked::True
                } else {
                    nsh_core::Checked::False
                }),
                disabled: writing(),
                ..Default::default()
            })
            .on_press(move |_: &PressEvent| {
                tree.select(&row);
                if !writing() {
                    tree.check(&row);
                }
            })
            .tooltip(hint_tooltip(tr(label)))
            .w(px(20.))
            .h(px(20.))
            .items_center()
            .justify_center()
            .rounded(px(3.))
            .hover(|s| s.bg(|| theme().sidebar_accent))
            .style_when(writing, |s| s.opacity(0.45))
            .child(lucide_icon(icon, 15., move || {
                color(if staged {
                    theme().ring
                } else {
                    theme().muted_foreground
                })
            }))
            .into_element(),
    )
}

fn row_view(tree: Tree, node: Node, rank: usize) -> AnyElement {
    let provider = tree.provider.with(|p| p.clone());
    let anchor = element_ref();
    tree.mounted.with(|visible| visible.insert(rank, anchor));
    cleanup(move || {
        tree.mounted.try_with(|visible| {
            if visible.get(&rank) == Some(&anchor) {
                visible.remove(&rank);
            }
        });
    });
    let active = move || tree.selected.get() == rank;
    let mut row = view()
        .role(AccessibilityRole::TreeItem)
        .test_id(&format!("commit-row:{}", node.id))
        .w_full()
        .h(px(20.))
        .min_w(px(0.))
        .flex_row()
        .items_center()
        .pl(px(4. + node.depth.min(8) as f32 * 14.))
        .pr_1()
        .rounded(px(4.))
        .bg(move || item_background(active(), false))
        .hover(|s| s.bg(move || item_background(active(), true)));
    let item = node.clone();
    let mut name = view()
        .test_id(&format!("commit-title:{}", node.id))
        .element_ref(&anchor)
        .focusable(false)
        .flex_1()
        .h_full()
        .min_w(px(0.))
        .flex_row()
        .items_center()
        .gap_1()
        .on_press(move |event: &PressEvent| {
            tree.select(&item);
            if item.file.is_none()
                || event.clicks > 1
                || !preview::visible::<false>()
                || !tree.provider.with(|p| p.id.is_empty())
            {
                tree.open(&item, event.clicks > 1);
            }
        });
    if node.file.is_none() {
        let id = stored(node.id.clone());
        let folded = move || {
            tree.cursor
                .collapsed
                .with(|set| id.with(|id| set.contains(id)))
        };
        let clicked = node.clone();
        row = row
            .accessibility_state(move || AccessibilityState {
                selected: active(),
                expanded: Some(!folded()),
                ..Default::default()
            })
            .child(
                view()
                    .w(px(16.))
                    .focusable(false)
                    .h_full()
                    .items_center()
                    .justify_center()
                    .on_press(move |_: &PressEvent| {
                        tree.select(&clicked);
                        tree.cursor.toggle(&clicked.id);
                    })
                    .child(lucide_icon(
                        move || {
                            if folded() {
                                Lucide::ChevronRight
                            } else {
                                Lucide::ChevronDown
                            }
                        },
                        13.,
                        || color(theme().muted_foreground),
                    )),
            );
        if node.count.is_none() {
            name = name.child(lucide_icon(
                move || {
                    if folded() {
                        Lucide::Folder
                    } else {
                        Lucide::FolderOpen
                    }
                },
                14.,
                || color(theme().muted_foreground),
            ));
        }
    } else {
        row = row
            .accessibility_state(move || AccessibilityState {
                selected: active(),
                ..Default::default()
            })
            .child(view().w(px(16.)));
    }
    if let Some(box_view) = checkbox(tree, &node, &provider) {
        row = row.child(box_view);
    }
    let filename = SharedString::from(node.title.clone());
    let Some(c) = tree.file(&node) else {
        name = name.child(
            text(filename)
                .truncate()
                .min_w(px(0.))
                .text_size(px(13.))
                .font_weight(if node.count.is_some() {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::NORMAL
                })
                .text_color(|| theme().sidebar_foreground),
        );
        if let Some(n) = node.count {
            name = name.child(
                text(SharedString::from(n.to_string()))
                    .text_size(px(12.))
                    .text_color(|| theme().muted_foreground),
            );
        }
        let row = row.child(name);
        if let Some(id) = node.list() {
            return lists::menu(row, id);
        }
        let native = provider.id.is_empty();
        let root = tree.root.with(|root| root.clone());
        let selected = tree.changes.with(|changes| node.selection(changes));
        let paths = selected
            .iter()
            .map(|change| change.path.clone())
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        let untracked = selected
            .iter()
            .filter(|change| change.status == ChangeKind::Untracked && !change.staged)
            .map(|change| change.path.clone())
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        let discardable = selected
            .iter()
            .filter(|change| {
                !change.staged
                    && matches!(change.status, ChangeKind::Modified | ChangeKind::Deleted)
            })
            .map(|change| change.path.clone())
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        let directory = node.id.split_once('/').map(|(_, dir)| dir.to_owned());
        if node.group == CONFLICTS && native {
            return with_context_menu(
                row,
                [context_menu_action(
                    Some(Lucide::GitMerge),
                    tr("vcs.conflict_list"),
                    None,
                    writing,
                    crate::plugins::vcs::merge::show_conflicts,
                )
                .into_element()],
            )
            .into_element();
        }
        let mut items = Vec::new();
        if native {
            let first = selected.first().cloned();
            let has_first = first.is_some();
            let show_first = first.clone();
            items.push(
                context_menu_action(
                    Some(Lucide::GitCompare),
                    tr("vcs.show_diff"),
                    None,
                    move || !has_first || writing(),
                    move || {
                        if let Some(change) = &show_first {
                            preview_change(change);
                        }
                    },
                )
                .into_element(),
            );
            let jump_first = first.clone();
            let jump_root = root.clone();
            let can_jump = jump_first
                .as_ref()
                .is_some_and(|change| change.status != ChangeKind::Deleted);
            items.push(
                context_menu_action(
                    Some(Lucide::FileCode),
                    tr("vcs.jump_source"),
                    Some("F4"),
                    move || !can_jump || writing(),
                    move || {
                        if let Some(change) = &jump_first
                            && change.status != ChangeKind::Deleted
                        {
                            store::open_diagnostic_location(jump_root.join(&change.path), 1, 1);
                        }
                    },
                )
                .into_element(),
            );
            items.push(crate::controls::menu_divider().into_element());
            let can_rollback = !discardable.is_empty();
            let rollback_paths = discardable.clone();
            items.push(
                context_menu_action(
                    Some(Lucide::RotateCcw),
                    tr("vcs.rollback"),
                    None,
                    move || !can_rollback || writing(),
                    move || {
                        if !writing() && can_rollback {
                            run(Operation::Workflow(vcs::Workflow::Discard {
                                paths: rollback_paths.clone(),
                            }));
                        }
                    },
                )
                .into_element(),
            );
            let ignore_paths = match &directory {
                Some(dir) => vec![dir.clone()],
                None => paths.clone(),
            };
            let can_ignore = !ignore_paths.is_empty();
            items.push(
                context_menu_action(
                    Some(Lucide::Ban),
                    tr("vcs.add_to_gitignore"),
                    None,
                    move || !can_ignore || writing(),
                    move || {
                        if !writing() && can_ignore {
                            run(Operation::Workflow(vcs::Workflow::Ignore {
                                paths: ignore_paths.clone(),
                            }));
                        }
                    },
                )
                .into_element(),
            );
            let can_selection = !paths.is_empty();
            let shelve_paths = paths.clone();
            items.push(
                context_menu_action(
                    None,
                    tr("vcs.shelve"),
                    None,
                    move || !can_selection || writing(),
                    move || {
                        if !writing() && can_selection {
                            workflows::show_paths(workflows::Dialog::Shelve, shelve_paths.clone());
                        }
                    },
                )
                .into_element(),
            );
            let stash_paths = paths.clone();
            items.push(
                context_menu_action(
                    None,
                    tr("vcs.stash_selected"),
                    None,
                    move || !can_selection || writing(),
                    move || {
                        if !writing() && can_selection {
                            workflows::show_paths(workflows::Dialog::Stash, stash_paths.clone());
                        }
                    },
                )
                .into_element(),
            );
            let patch_paths = paths.clone();
            items.push(
                context_menu_action(
                    None,
                    tr("vcs.create_patch_file"),
                    None,
                    move || !can_selection || writing(),
                    move || {
                        if !writing() && can_selection {
                            workflows::show_paths(workflows::Dialog::Export, patch_paths.clone());
                        }
                    },
                )
                .into_element(),
            );
            let can_delete = !untracked.is_empty();
            let delete_paths = untracked;
            items.push(
                context_menu_action(
                    Some(Lucide::Trash),
                    tr("vcs.delete_untracked"),
                    None,
                    move || !can_delete || writing(),
                    move || {
                        if !writing() && can_delete {
                            run(Operation::Workflow(vcs::Workflow::DeleteUntracked {
                                paths: delete_paths.clone(),
                            }));
                        }
                    },
                )
                .into_element(),
            );
            let copy = match directory {
                Some(dir) => root.join(dir),
                None => root,
            };
            items.push(
                context_menu_action(
                    Some(Lucide::Copy),
                    tr("vcs.copy_path"),
                    None,
                    || false,
                    move || store::copy_path(&copy, store::CopyPathKind::Absolute),
                )
                .into_element(),
            );
        }
        return if items.is_empty() {
            row.into_element()
        } else {
            with_context_menu(row, items).into_element()
        };
    };
    let kind = c.status;
    let path = c.path.clone();
    if let Some(id) = node.list() {
        row = lists::draggable(row, tree.root.with(|r| r.clone()), path.clone(), id);
    }
    let label = match kind {
        ChangeKind::Modified => "plugin_tools.modified",
        ChangeKind::Added => "plugin_tools.added",
        ChangeKind::Deleted => "plugin_tools.deleted",
        ChangeKind::Renamed => "plugin_tools.renamed",
        ChangeKind::Copied => "plugin_tools.copied",
        ChangeKind::Untracked => "plugin_tools.untracked",
        ChangeKind::Conflicted => "plugin_tools.conflicted",
        ChangeKind::Ignored => "plugin_tools.ignored",
    };
    let hint = SharedString::from(format!(
        "{} · {}",
        nsh_core::t!(label),
        c.previous
            .as_ref()
            .map(|old| format!("{old} → {path}"))
            .unwrap_or_else(|| path.clone())
    ));
    row = row.child(
        name.tooltip(hint_tooltip(hint))
            .child(crate::plugins::file_icon(
                move || filename.clone(),
                None,
                None,
            ))
            .child(
                text(SharedString::from(node.title.clone()))
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .text_size(px(13.))
                    .text_color(move || change_color(kind)),
            ),
    );
    if !c.staged
        && matches!(kind, ChangeKind::Modified | ChangeKind::Deleted)
        && provider.supports("discard")
    {
        let file = path.clone();
        row = row.child(
            view()
                .role(AccessibilityRole::Button)
                .label(tr("vcs.discard"))
                .focusable(false)
                .tooltip(hint_tooltip(tr("vcs.discard")))
                .w(px(20.))
                .h(px(20.))
                .items_center()
                .justify_center()
                .accessibility_state(|| AccessibilityState {
                    disabled: writing(),
                    ..Default::default()
                })
                .style_when(writing, |s| s.opacity(0.45))
                .on_press(move |_: &PressEvent| {
                    if !writing() {
                        run(Operation::Discard { path: file.clone() });
                    }
                })
                .child(lucide_icon(Lucide::RotateCcw, 14., || {
                    color(theme().muted_foreground)
                })),
        );
    }
    let native = provider.id.is_empty();
    let mut items = vec![];
    if native && kind != ChangeKind::Conflicted {
        let open_node = node.clone();
        items.push(
            context_menu_action(
                Some(Lucide::GitCompare),
                tr("vcs.show_diff"),
                None,
                writing,
                move || tree.open(&open_node, false),
            )
            .into_element(),
        );
        let jump_node = node.clone();
        items.push(
            context_menu_action(
                Some(Lucide::FileCode),
                tr("vcs.jump_source"),
                Some("F4"),
                writing,
                move || tree.open(&jump_node, true),
            )
            .into_element(),
        );
        items.push(crate::controls::menu_divider().into_element());
        let can_discard = !c.staged && matches!(kind, ChangeKind::Modified | ChangeKind::Deleted);
        let rollback_paths = vec![path.clone()];
        items.push(
            context_menu_action(
                Some(Lucide::RotateCcw),
                tr("vcs.rollback"),
                None,
                move || !can_discard || writing(),
                move || {
                    if !writing() && can_discard {
                        run(Operation::Workflow(vcs::Workflow::Discard {
                            paths: rollback_paths.clone(),
                        }));
                    }
                },
            )
            .into_element(),
        );
        let can_ignore = kind != ChangeKind::Deleted;
        let ignore_paths = vec![path.clone()];
        items.push(
            context_menu_action(
                Some(Lucide::Ban),
                tr("vcs.add_to_gitignore"),
                None,
                move || !can_ignore || writing(),
                move || {
                    if !writing() && can_ignore {
                        run(Operation::Workflow(vcs::Workflow::Ignore {
                            paths: ignore_paths.clone(),
                        }));
                    }
                },
            )
            .into_element(),
        );
        let shelve_paths = vec![path.clone()];
        items.push(
            context_menu_action(None, tr("vcs.shelve"), None, writing, move || {
                workflows::show_paths(workflows::Dialog::Shelve, shelve_paths.clone());
            })
            .into_element(),
        );
        let stash_paths = vec![path.clone()];
        items.push(
            context_menu_action(None, tr("vcs.stash_selected"), None, writing, move || {
                workflows::show_paths(workflows::Dialog::Stash, stash_paths.clone());
            })
            .into_element(),
        );
        let patch_paths = vec![path.clone()];
        items.push(
            context_menu_action(
                None,
                tr("vcs.create_patch_file"),
                None,
                writing,
                move || {
                    workflows::show_paths(workflows::Dialog::Export, patch_paths.clone());
                },
            )
            .into_element(),
        );
        if kind == ChangeKind::Untracked {
            let delete_paths = vec![path.clone()];
            items.push(
                context_menu_action(
                    Some(Lucide::Trash),
                    tr("vcs.delete_untracked"),
                    None,
                    writing,
                    move || {
                        run(Operation::Workflow(vcs::Workflow::DeleteUntracked {
                            paths: delete_paths.clone(),
                        }));
                    },
                )
                .into_element(),
            );
        }
        let copy_path = tree.root.with(|root| root.join(&path));
        items.push(
            context_menu_action(
                Some(Lucide::Copy),
                tr("vcs.copy_path"),
                None,
                || false,
                move || {
                    store::copy_path(&copy_path, store::CopyPathKind::Absolute);
                },
            )
            .into_element(),
        );
        items.push(crate::controls::menu_divider().into_element());
    } else if !native && kind != ChangeKind::Conflicted {
        let open_node = node.clone();
        items.push(
            context_menu_action(
                Some(Lucide::GitCompare),
                tr("vcs.show_diff"),
                None,
                writing,
                move || tree.open(&open_node, false),
            )
            .into_element(),
        );
    }
    if native
        && kind != ChangeKind::Conflicted
        && crate::projects::local::<Window>().with_untracked(|w| w.directory.is_none())
    {
        lists::file_actions(&mut items, &c);
    }
    for (label, op) in [
        (
            "vcs.history",
            Operation::History {
                path: Some(path.clone()),
            },
        ),
        ("vcs.blame", Operation::Blame { path: path.clone() }),
        (
            "tab_menu.git_compare",
            Operation::Compare { path, id: None },
        ),
    ] {
        if provider.supports(op.name()) {
            items.push(
                context_menu_action(None, tr(label), None, writing, move || {
                    if writing() {
                        return;
                    }
                    if native && let Operation::History { path } = &op {
                        graph::open(path.clone())
                    } else {
                        run(op.clone())
                    }
                })
                .into_element(),
            );
        }
    }
    if items.is_empty() {
        row.into_element()
    } else {
        with_context_menu(row, items).into_element()
    }
}

pub(super) fn commit_options() -> impl IntoElement {
    icon_button(
        Lucide::Settings,
        tr("vcs.options"),
        || false,
        || workflows::show(workflows::Dialog::Checks),
    )
    .test_id("git.commit.options")
    .disabled(writing)
}

fn tree_view(w: &Window, provider: &Provider, cursor: Cursor, list_mode: bool) -> AnyElement {
    if w.changes.is_empty() && !list_mode {
        return view()
            .w_full()
            .flex_1()
            .min_h(px(0.))
            .items_center()
            .justify_center()
            .child(when(
                {
                    let ready = !w.busy;
                    move || ready
                },
                || super::super::manager::note(tr("vcs.clean")),
            ))
            .into_element();
    }
    let changes = stored(w.changes.clone());
    let rows = computed(move || {
        cursor.collapsed.with(|ids| {
            changes.with(|files| {
                if list_mode {
                    list_rows(files, ids, &lists::snapshot())
                } else {
                    visible(files, ids)
                }
            })
        })
    });
    let selected = computed(move || {
        cursor.selected.with(|id| {
            rows.with(|rows| {
                rows.iter()
                    .position(|row| row.id == *id)
                    .or_else(|| {
                        // A stage operation moves the row into another group.
                        let (_, path) = id.split_once('/')?;
                        rows.iter()
                            .position(|row| row.id.split_once('/').is_some_and(|(_, p)| p == path))
                    })
                    .unwrap_or_default()
            })
        })
    });
    let anchor = element_ref();
    let tree = Tree {
        cursor,
        rows,
        selected,
        anchor,
        mounted: stored(BTreeMap::new()),
        provider: stored(provider.clone()),
        root: stored(w.root.clone().unwrap_or_default()),
        changes,
    };
    cursor.bind(anchor, Focus::Tree);
    if cursor.focus.get_untracked() == Focus::Tree {
        // A status refresh may replace the list again before this frame.
        // Only the surviving list should reclaim focus and reveal its row.
        let owner = Owner::current();
        after_render(move || {
            if owner.is_live() && cursor.focus.get_untracked() == Focus::Tree {
                anchor.focus();
                tree.reveal(selected.get_untracked());
            }
        });
    }
    keys(cursor.focus, tree);
    list(
        move || rows.with(Vec::len),
        move |position| {
            let row = computed(move || rows.with(|nodes| nodes.get(position.index()).cloned()));
            dynamic(move || row.get().map(|node| row_view(tree, node, position.index())))
        },
    )
    .keys(move || rows.with(|nodes| nodes.iter().map(|n| n.id.clone()).collect::<Vec<_>>()))
    .estimated_item_size(px(20.))
    .test_id("commit-tree")
    .focusable(true)
    .element_ref(&anchor)
    .flex_1()
    .w_full()
    .min_w(px(0.))
    .min_h(px(0.))
    .into_element()
}

pub(super) fn changes(
    w: &Window,
    provider: &Provider,
    cursor: Cursor,
    list_mode: bool,
) -> AnyElement {
    let changes = w.changes.as_ref();
    let mut area = view().flex_col().size_full().min_h(px(0.)).min_w(px(0.));
    if let Some(directory) = &w.directory {
        let label = if directory.is_empty() {
            store::git::root().display().to_string()
        } else {
            directory.clone()
        };
        area = area.child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .px_2()
                .gap_1()
                .child(lucide_icon(Lucide::FolderOpen, 14., || color(theme().ring)))
                .child(
                    text(SharedString::from(label))
                        .flex_1()
                        .truncate()
                        .text_size(px(12.))
                        .text_color(|| theme().sidebar_foreground),
                )
                .child(icon_button(Lucide::X, tr("modals.cancel"), || false, open)),
        );
    }
    let list_mode = provider.id.is_empty()
        && w.directory.is_none()
        && w.only.is_none()
        && !store::git::merging()
        && !changes.iter().any(|c| c.status == ChangeKind::Conflicted)
        && list_mode;
    area = area.child(tree_view(w, provider, cursor, list_mode));
    if provider.id.is_empty() && w.directory.is_none() {
        area = area.child(preview::pane::<false>());
    }
    // A repository-wide commit can include staged files outside this view.
    if provider.supports("commit") && w.directory.is_none() {
        let draft = crate::projects::local::<Draft>();
        let only = w.only.clone();
        let merging = provider.id.is_empty() && store::git::merging();
        let amend = provider.supports("amend") && only.is_none() && !merging;
        let mut form = view()
            .flex_col()
            .p_2()
            .w_full()
            .gap_2()
            .border_t_1()
            .border_color(|| theme().sidebar_border);
        let mut options = view()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap_1()
            .w_full();
        if amend {
            options = options.child(
                nsh_base::button()
                    .h(px(24.))
                    .px_1p5()
                    .rounded(px(4.))
                    .flex_row()
                    .gap_1p5()
                    .items_center()
                    .hover(|s| s.bg(|| theme().sidebar_accent))
                    .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                    .on_press(move || draft.update(|d| d.amend = !d.amend))
                    .child(lucide_icon(
                        move || {
                            if draft.with(|d| d.amend) {
                                Lucide::SquareCheck
                            } else {
                                Lucide::Square
                            }
                        },
                        14.,
                        || color(theme().muted_foreground),
                    ))
                    .child(
                        text(tr("vcs.amend"))
                            .text_size(px(12.))
                            .text_color(|| theme().sidebar_foreground),
                    ),
            );
        }
        let native = provider.id.is_empty();
        if native {
            options = options.child(view().flex_1()).child(
                icon_button(
                    Lucide::Clock,
                    tr("vcs.messages"),
                    || false,
                    || workflows::show(workflows::Dialog::Messages),
                )
                .test_id("git.commit.history")
                .disabled(writing),
            );
        }
        if amend || native {
            form = form.child(options);
        }
        let field = element_ref();
        cursor.bind(field, Focus::Message);
        form = form.child(
            text_field()
                .test_id("commit-message")
                .element_ref(&field)
                .auto_focus(matches!(
                    cursor.focus.get_untracked(),
                    Focus::Initial | Focus::Message
                ))
                .w_full()
                .h(px(92.))
                .multiline(true)
                .max_length(8192)
                .placeholder(tr_string("vcs.message"))
                .value(move || draft.with(|d| d.message.clone()))
                .on_change(move |v: &str| draft.update(|d| d.message = v.into())),
        );
        if let Some(file) = &only {
            form = form.child(
                view()
                    .w_full()
                    .flex_row()
                    .items_center()
                    .child(
                        text(SharedString::from(file.clone()))
                            .flex_1()
                            .truncate()
                            .text_size(px(11.5))
                            .text_color(|| theme().ring),
                    )
                    .child(icon_button(
                        Lucide::X,
                        tr("modals.cancel"),
                        || false,
                        move || crate::projects::local::<Window>().update(|w| w.only = None),
                    )),
            );
        }
        if list_mode {
            let disabled =
                move || lists::commit_disabled() || draft.with(|d| d.message.trim().is_empty());
            commit_keys(cursor, true, disabled, lists::commit);
            return area
                .child(form.child(lists::buttons(disabled)))
                .into_element();
        }
        let staged = changes.iter().any(|c| c.staged)
            || (provider.id.is_empty() && repositories::has_staged());
        let conflicts = changes.iter().any(|c| c.status == ChangeKind::Conflicted);
        let single = only.is_some();
        let file_changed = only
            .as_ref()
            .is_some_and(|path| changes.iter().any(|c| &c.path == path));
        let busy = w.busy;
        let disabled = move || {
            busy || index_busy()
                || conflicts
                || draft.with(|d| {
                    d.message.trim().is_empty()
                        || if single {
                            !file_changed
                        } else {
                            !(staged || merging || (amend && d.amend))
                        }
                })
        };
        commit_keys(cursor, native, disabled, move |push| {
            workflows::submit_commit(push, amend)
        });
        let mut buttons = view()
            .w_full()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap_1()
            .child(
                primary_button(
                    move || {
                        tr(if single {
                            "vcs.commit_only"
                        } else if merging {
                            "vcs.finish_merge"
                        } else if amend && draft.with(|d| d.amend) {
                            "vcs.amend"
                        } else if native {
                            "vcs.commit_tab"
                        } else {
                            "vcs.commit"
                        })()
                    },
                    move || workflows::submit_commit(false, amend),
                )
                .disabled(disabled),
            );
        if native {
            buttons = buttons
                .child(
                    secondary_button(tr("vcs.commit_push"), move || {
                        workflows::submit_commit(true, amend)
                    })
                    .disabled(disabled),
                )
                .child(view().flex_1())
                .child(commit_options());
        }
        form = form.child(buttons);
        area = area.child(form);
    }
    area.into_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[component]
    fn CommitShortcuts() -> impl IntoElement {
        let cursor = Cursor::new();
        let field = element_ref();
        cursor.bind(field, Focus::Message);
        let disabled = signal(true);
        let result = signal("No submission");
        commit_keys(
            cursor,
            true,
            move || disabled.get(),
            move |push| {
                result.set(if push {
                    "Commit then push"
                } else {
                    "Commit only"
                });
            },
        );
        view()
            .size_full()
            .flex_col()
            .child(
                text_field()
                    .test_id("draft")
                    .element_ref(&field)
                    .multiline(true)
                    .on_change(move |text: &str| disabled.set(text.trim().is_empty())),
            )
            .child(text(move || result.get()))
            .child(text_field().test_id("unrelated"))
    }

    #[test]
    fn submit_shortcuts_require_an_enabled_commit_and_message_focus() -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<CommitShortcuts>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("id:draft")?;
        app.type_text("id:draft", " ")?;
        app.press_key("mod+enter")?;
        app.wait_for("No submission")?;
        app.type_text("id:draft", "Message")?;
        app.press_key("mod+enter")?;
        app.wait_for("Commit only")?;
        app.press_key("mod+alt+k")?;
        app.wait_for("Commit then push")?;
        app.type_text("id:unrelated", " ")?;
        app.press_key("mod+enter")?;
        app.wait_for("Commit then push")
    }

    #[test]
    fn group_selection_includes_hidden_files_only_within_its_side_and_folder() {
        let change = |path: &str, staged| VcsChange {
            path: path.into(),
            status: ChangeKind::Modified,
            staged,
            previous: None,
            message: String::new(),
        };
        let mut changes = (0..100)
            .map(|i| change(&format!("src/{i}.ets"), false))
            .collect::<Vec<_>>();
        changes.extend([
            change("src/5.ets", true),
            change("src-other/file.ets", false),
        ]);
        let folder = Node {
            id: format!("{CHANGES}/src"),
            group: CHANGES,
            title: "src".into(),
            depth: 1,
            file: None,
            count: None,
        };
        let files = folder.selection(&changes);
        assert_eq!(files.len(), 100);
        assert!(
            files
                .iter()
                .all(|c| !c.staged && c.path.starts_with("src/"))
        );
        let whole = Node {
            id: CHANGES.into(),
            depth: 0,
            ..folder
        };
        assert_eq!(whole.selection(&changes).len(), 101);
        let single = Node {
            file: Some(100),
            ..whole
        };
        assert_eq!(single.selection(&changes), [change("src/5.ets", true)]);
    }
}
