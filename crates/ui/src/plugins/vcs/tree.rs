//! Group and file rows share one keyboard focus. Folding changes only the
//! visible order, never the set of changes a group checkbox represents.
use super::*;
use crate::{
    controls::{
        context_menu_action, hint_tooltip, icon_button, item_background, item_color, lucide_icon,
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

    fn list_header(&self) -> Option<u64> {
        self.file.is_none().then(|| self.list()).flatten()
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

fn mixed_paths(changes: &[VcsChange]) -> BTreeSet<&str> {
    let mut staged = BTreeSet::new();
    let mut unstaged = BTreeSet::new();
    for change in changes {
        if change.status == ChangeKind::Conflicted {
            continue;
        }
        if change.staged {
            staged.insert(change.path.as_str());
        } else {
            unstaged.insert(change.path.as_str());
        }
    }
    staged.intersection(&unstaged).copied().collect()
}

fn clean_id_path(id: &str) -> Option<(&str, bool)> {
    let (_, path) = id.split_once('/')?;
    match path.strip_suffix("#unstaged") {
        Some(clean) => Some((clean, true)),
        None => Some((path, false)),
    }
}

fn list_rows(
    changes: &[VcsChange],
    collapsed: &BTreeSet<String>,
    data: &open_deveco_core::change_lists::Snapshot,
) -> Vec<Node> {
    let mixed = mixed_paths(changes);
    let mut groups = BTreeMap::<u64, Vec<usize>>::new();
    let mut seen = BTreeSet::new();
    for (index, change) in changes.iter().enumerate() {
        let Some(owner) = data.files.get(&change.path) else {
            continue;
        };
        if seen.insert((change.path.as_str(), change.staged)) {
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
        let mut indices = groups.remove(&list.id).unwrap_or_default();
        indices.sort_by(|&a, &b| {
            changes[a]
                .path
                .cmp(&changes[b].path)
                .then_with(|| changes[b].staged.cmp(&changes[a].staged))
        });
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
            let change = &changes[index];
            let path = &change.path;
            let row_id = if mixed.contains(path.as_str()) && !change.staged {
                format!("{id}/{path}#unstaged")
            } else {
                format!("{id}/{path}")
            };
            rows.push(Node {
                id: row_id,
                title: path.clone(),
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
    mixed: Stored<BTreeSet<String>>,
}

impl Tree {
    fn is_mixed(self, path: &str) -> bool {
        self.mixed.with(|paths| paths.contains(path))
    }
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
        if writing() {
            return;
        }
        if row.list().is_some() {
            if let Some(id) = row.list_header() {
                lists::check(id);
            }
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

fn checkbox(
    tree: Tree,
    node: &Node,
    provider: &Provider,
    active: impl Fn() -> bool + Copy + 'static,
) -> Option<AnyElement> {
    if node.list().is_some() {
        let id = node.list_header()?;
        let row = node.clone();
        let selected = move || lists::checked() == Some(id);
        return Some(
            view()
                .role(AccessibilityRole::Checkbox)
                .label(tr("change_lists.check"))
                .focusable(false)
                .test_id(&format!("commit-check:{}", node.id))
                .tooltip(hint_tooltip(tr("change_lists.check")))
                .accessibility_state(move || AccessibilityState {
                    checked: Some(if selected() {
                        nsh_core::Checked::True
                    } else {
                        nsh_core::Checked::False
                    }),
                    disabled: writing(),
                    ..Default::default()
                })
                .on_press(move |_: &PressEvent| {
                    tree.select(&row);
                    tree.check(&row);
                })
                .w(px(20.))
                .h(px(20.))
                .items_center()
                .justify_center()
                .rounded(px(3.))
                .cursor_pointer()
                .hover(|s| {
                    s.bg(move || {
                        if active() {
                            theme().sidebar_primary
                        } else {
                            theme().sidebar_accent
                        }
                    })
                })
                .style_when(writing, |s| s.opacity(0.45))
                .child(lucide_icon(
                    move || {
                        if selected() {
                            Lucide::SquareCheck
                        } else {
                            Lucide::Square
                        }
                    },
                    15.,
                    move || {
                        color(if active() {
                            theme().sidebar_primary_foreground
                        } else if selected() {
                            theme().ring
                        } else {
                            theme().muted_foreground
                        })
                    },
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
                tree.check(&row);
            })
            .tooltip(hint_tooltip(tr(label)))
            .w(px(20.))
            .h(px(20.))
            .items_center()
            .justify_center()
            .rounded(px(3.))
            .cursor_pointer()
            .hover(|s| {
                s.bg(move || {
                    if active() {
                        theme().sidebar_primary
                    } else {
                        theme().sidebar_accent
                    }
                })
            })
            .style_when(writing, |s| s.opacity(0.45))
            .child(lucide_icon(icon, 15., move || {
                color(if active() {
                    theme().sidebar_primary_foreground
                } else if staged {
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
        .cursor_pointer()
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
        let header_list = node.list_header();
        row = row
            .accessibility_state(move || AccessibilityState {
                selected: active(),
                expanded: Some(!folded()),
                checked: header_list.map(|id| {
                    if lists::checked() == Some(id) {
                        nsh_core::Checked::True
                    } else {
                        nsh_core::Checked::False
                    }
                }),
                ..Default::default()
            })
            .child(
                view()
                    .w(px(16.))
                    .focusable(false)
                    .h_full()
                    .items_center()
                    .justify_center()
                    .rounded(px(3.))
                    .cursor_pointer()
                    .hover(|s| s.bg(|| theme().sidebar_accent))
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
                        move || color(item_color(active())),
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
                move || color(item_color(active())),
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
    if let Some(box_view) = checkbox(tree, &node, &provider, active) {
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
                .text_color(move || {
                    if active() {
                        theme().sidebar_primary_foreground
                    } else {
                        theme().sidebar_foreground
                    }
                }),
        );
        if let Some(n) = node.count {
            name = name.child(
                text(SharedString::from(n.to_string()))
                    .text_size(px(12.))
                    .text_color(move || item_color(active())),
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
    let in_list = node.list().is_some();
    let is_mixed = tree.is_mixed(&path);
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
    let target = c
        .previous
        .as_ref()
        .map(|old| format!("{old} → {path}"))
        .unwrap_or_else(|| path.clone());
    let hint = SharedString::from(if in_list || is_mixed {
        let side = nsh_core::t!(if c.staged {
            "plugin_tools.staged"
        } else {
            "plugin_tools.unstaged"
        });
        let mut message = format!("{side} · {} · {target}", nsh_core::t!(label));
        if is_mixed {
            message.push('\n');
            message.push_str(&nsh_core::t!("change_lists.mixed_hint"));
        }
        message
    } else {
        format!("{} · {target}", nsh_core::t!(label))
    });
    let file_path = SharedString::from(path.clone());
    let mut name_row = name
        .tooltip(hint_tooltip(hint))
        .child(crate::plugins::file_icon(
            move || file_path.clone(),
            None,
            None,
        ))
        .child(
            text(filename)
                .flex_1()
                .min_w(px(0.))
                .truncate()
                .text_size(px(13.))
                .text_color(move || change_color(kind)),
        );
    if in_list {
        let split_path = path.clone();
        name_row = name_row.child(when(
            move || {
                lists::snapshot()
                    .files
                    .get(&split_path)
                    .is_some_and(|a| !a.blocks.is_empty())
            },
            move || {
                view()
                    .px_1()
                    .flex_shrink_0()
                    .rounded(px(3.))
                    .bg(move || {
                        if active() {
                            theme().background.opacity(0.22)
                        } else {
                            theme().sidebar_accent
                        }
                    })
                    .border_1()
                    .border_color(|| theme().border)
                    .child(
                        text(tr("change_lists.split"))
                            .text_size(px(10.5))
                            .text_color(move || {
                                if active() {
                                    theme().sidebar_primary_foreground
                                } else {
                                    theme().muted_foreground
                                }
                            }),
                    )
            },
        ));
        if c.staged || is_mixed {
            let staged_row = c.staged;
            name_row = name_row.child(
                view()
                    .px_1()
                    .flex_shrink_0()
                    .rounded(px(3.))
                    .bg(move || {
                        if active() {
                            theme().background.opacity(0.22)
                        } else {
                            theme().sidebar_accent
                        }
                    })
                    .border_1()
                    .border_color(move || {
                        if staged_row {
                            theme().ring.opacity(0.55)
                        } else {
                            theme().border
                        }
                    })
                    .child(
                        text(tr(if staged_row {
                            "plugin_tools.staged"
                        } else {
                            "plugin_tools.unstaged"
                        }))
                        .text_size(px(10.5))
                        .text_color(move || {
                            if active() {
                                theme().sidebar_primary_foreground
                            } else if staged_row {
                                theme().ring
                            } else {
                                theme().muted_foreground
                            }
                        }),
                    ),
            );
        }
        if is_mixed {
            name_row = name_row.child(
                view()
                    .test_id(&format!("commit-mixed:{}", node.id))
                    .tooltip(hint_tooltip(tr("change_lists.mixed_hint")))
                    .px_1()
                    .flex_shrink_0()
                    .flex_row()
                    .items_center()
                    .gap_0p5()
                    .rounded(px(3.))
                    .bg(move || {
                        if active() {
                            theme().background.opacity(0.22)
                        } else {
                            theme().card
                        }
                    })
                    .border_1()
                    .border_color(|| crate::theme::warning().opacity(0.6))
                    .child(lucide_icon(Lucide::TriangleExclamationPoint, 10.5, || {
                        color(crate::theme::warning())
                    }))
                    .child(
                        text(tr("change_lists.mixed"))
                            .text_size(px(10.5))
                            .text_color(move || {
                                if active() {
                                    theme().sidebar_primary_foreground
                                } else {
                                    crate::theme::warning()
                                }
                            }),
                    ),
            );
        }
    }
    row = row.child(name_row);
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
                .rounded(px(3.))
                .cursor_pointer()
                .hover(|s| s.bg(|| theme().sidebar_accent))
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
                move || kind == ChangeKind::Deleted || writing(),
                move || {
                    if kind != ChangeKind::Deleted {
                        tree.open(&jump_node, true);
                    }
                },
            )
            .into_element(),
        );
        if in_list
            && ((c.staged && provider.supports("unstage"))
                || (!c.staged && provider.supports("stage")))
        {
            let stage_change = c.clone();
            let stage_root = tree.root.with(|root| root.clone());
            let action_key = if c.staged { "vcs.unstage" } else { "vcs.stage" };
            items.push(
                context_menu_action(None, tr(action_key), None, writing, move || {
                    if !writing() {
                        stage_selection(&stage_root, vec![stage_change.clone()]);
                    }
                })
                .into_element(),
            );
        }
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
        if is_mixed {
            let move_path = c.path.clone();
            items.push(
                context_menu_action(
                    None,
                    tr("change_lists.move"),
                    Some(if nsh_core::element::apple_keys() {
                        "⇧⌘M"
                    } else {
                        "Ctrl+Shift+M"
                    }),
                    writing,
                    move || lists::move_to(move_path.clone()),
                )
                .into_element(),
            );
            items.push(
                context_menu_action(None, tr("change_lists.blocks"), None, || true, || {})
                    .into_element(),
            );
        } else {
            lists::file_actions(&mut items, &c);
        }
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
    let mixed = stored(
        mixed_paths(&w.changes)
            .into_iter()
            .map(str::to_owned)
            .collect::<BTreeSet<_>>(),
    );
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
                        // A stage operation or list toggle moves the row into another group.
                        let (path, want_unstaged) = clean_id_path(id)?;
                        changes
                            .with(|files| {
                                rows.iter().position(|row| {
                                    clean_id_path(&row.id).is_some_and(|(p, _)| p == path)
                                        && row
                                            .file
                                            .is_some_and(|idx| files[idx].staged == !want_unstaged)
                                })
                            })
                            .or_else(|| {
                                rows.iter().position(|row| {
                                    clean_id_path(&row.id).is_some_and(|(p, _)| p == path)
                                })
                            })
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
        mixed,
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
    .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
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
                    .cursor_pointer()
                    .accessibility_label(tr("vcs.amend"))
                    .selected(move || draft.with(|d| d.amend))
                    .disabled(writing)
                    .disabled_style(|s| s.opacity(0.45))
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
                        move || {
                            color(if draft.with(|d| d.amend) {
                                theme().ring
                            } else {
                                theme().muted_foreground
                            })
                        },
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
            let mixed_set = mixed_paths(changes)
                .into_iter()
                .map(str::to_owned)
                .collect::<BTreeSet<_>>();
            let mixed_in_checked = computed(move || {
                let Some(checked) = lists::checked() else {
                    return Vec::new();
                };
                if mixed_set.is_empty() {
                    return Vec::new();
                }
                let snapshot = lists::snapshot();
                snapshot
                    .files
                    .iter()
                    .filter(|(path, owner)| {
                        mixed_set.contains(*path)
                            && (owner.list == checked
                                || owner.blocks.values().any(|id| *id == checked))
                    })
                    .map(|(path, _)| path.clone())
                    .collect::<Vec<_>>()
            });
            let mixed_banner = when(
                move || !mixed_in_checked.with(Vec::is_empty),
                move || {
                    let files = mixed_in_checked.get();
                    let summary = if files.len() > 2 {
                        format!("{}, {} (+{})", files[0], files[1], files.len() - 2)
                    } else {
                        files.join(", ")
                    };
                    let warning = SharedString::from(nsh_core::t!(
                        "change_lists.mixed_selection_warning",
                        files = summary.as_str()
                    ));
                    view()
                        .test_id("list-mixed-warning")
                        .w_full()
                        .min_w(px(0.))
                        .flex_row()
                        .items_start()
                        .gap_1p5()
                        .p_1p5()
                        .rounded(px(4.))
                        .bg(|| theme().card)
                        .border_1()
                        .border_color(|| crate::theme::warning().opacity(0.6))
                        .child(view().pt(px(2.)).flex_shrink_0().child(lucide_icon(
                            Lucide::TriangleExclamationPoint,
                            13.,
                            || color(crate::theme::warning()),
                        )))
                        .child(
                            text(warning)
                                .flex_1()
                                .min_w(px(0.))
                                .text_size(px(11.5))
                                .line_height(nsh_core::LineHeight::Normal)
                                .text_color(|| theme().foreground),
                        )
                },
            );
            let disabled =
                move || lists::commit_disabled() || draft.with(|d| d.message.trim().is_empty());
            commit_keys(cursor, true, disabled, lists::commit);
            return area
                .child(form.child(mixed_banner).child(lists::buttons(disabled)))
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

    #[test]
    fn list_rows_preserve_both_staged_and_unstaged_entries_for_mm_and_am() -> Result<(), String> {
        #[component]
        fn RowsHarness() -> impl IntoElement {
            untracked(|| {
                crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
                let changes = vec![
                    VcsChange {
                        path: "am.ets".into(),
                        status: ChangeKind::Added,
                        staged: true,
                        previous: None,
                        message: String::new(),
                    },
                    VcsChange {
                        path: "am.ets".into(),
                        status: ChangeKind::Modified,
                        staged: false,
                        previous: None,
                        message: String::new(),
                    },
                    VcsChange {
                        path: "mm.ets".into(),
                        status: ChangeKind::Modified,
                        staged: true,
                        previous: None,
                        message: String::new(),
                    },
                    VcsChange {
                        path: "mm.ets".into(),
                        status: ChangeKind::Modified,
                        staged: false,
                        previous: None,
                        message: String::new(),
                    },
                    VcsChange {
                        path: "single.ets".into(),
                        status: ChangeKind::Modified,
                        staged: false,
                        previous: None,
                        message: String::new(),
                    },
                ];
                let snapshot = open_deveco_core::change_lists::Snapshot {
                    lists: vec![open_deveco_core::change_lists::List::default()],
                    files: ["am.ets", "mm.ets", "single.ets"]
                        .into_iter()
                        .map(|p| (p.to_owned(), Default::default()))
                        .collect(),
                    ..Default::default()
                };
                let rows = list_rows(&changes, &BTreeSet::new(), &snapshot);
                assert_eq!(rows[0].count, Some(5));
                let ids: Vec<_> = rows.iter().map(|r| r.id.as_str()).collect();
                assert_eq!(
                    ids,
                    [
                        "list:0",
                        "list:0/am.ets",
                        "list:0/am.ets#unstaged",
                        "list:0/mm.ets",
                        "list:0/mm.ets#unstaged",
                        "list:0/single.ets",
                    ]
                );
                assert!(changes[rows[1].file.unwrap()].staged);
                assert_eq!(changes[rows[1].file.unwrap()].status, ChangeKind::Added);
                assert!(!changes[rows[2].file.unwrap()].staged);
                assert_eq!(changes[rows[2].file.unwrap()].status, ChangeKind::Modified);
                assert!(changes[rows[3].file.unwrap()].staged);
                assert!(!changes[rows[4].file.unwrap()].staged);
            });
            text("rows checked")
        }

        let mut app = nsh_testing::Headless::start(nsh_engine::EngineConfig::new(
            nsh_testing::windowed_root::<RowsHarness>(),
        ))
        .unwrap();
        app.wait_for("rows checked")
    }

    #[test]
    fn changelists_surface_mm_and_am_sides_and_guidance_without_mutating_index()
    -> Result<(), String> {
        use crate::i18n::{LanguageOption, init_i18n};
        use crate::services::set_app_services;
        use open_deveco_core::{
            AppServices, CoreError, CoreResult, LogRecordLevel, OutlineSymbol, ProjectInfo,
            ProjectService, ProjectTreeItem, RecentProjectRecord, ResourceEntry, ToolchainSettings,
        };
        use std::path::Path;
        use std::sync::Mutex;

        struct MixedTreeProject {
            changes: Vec<VcsChange>,
            recorded: Mutex<Vec<Operation>>,
        }

        impl ProjectService for MixedTreeProject {
            fn name(&self) -> &'static str {
                "mixed-tree-test"
            }
            fn detect_project(&self, root: &Path) -> CoreResult<ProjectInfo> {
                Ok(ProjectInfo {
                    arkui_x: None,
                    name: "open-deveco".into(),
                    root: root.to_path_buf(),
                    bundle_name: None,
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
                Ok(String::new())
            }
            fn write_project_file(&self, _: &Path, _: &str) -> CoreResult<()> {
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
            fn git_roots(&self, folders: &[PathBuf]) -> CoreResult<Vec<PathBuf>> {
                Ok(folders.to_vec())
            }
            fn git_change_lists(
                &self,
                _: &Path,
                req: &open_deveco_core::change_lists::Request,
            ) -> CoreResult<open_deveco_core::change_lists::Snapshot> {
                assert!(matches!(
                    req,
                    open_deveco_core::change_lists::Request::Refresh
                ));
                Ok(open_deveco_core::change_lists::Snapshot {
                    lists: vec![
                        open_deveco_core::change_lists::List::default(),
                        open_deveco_core::change_lists::List {
                            id: 1,
                            name: "Side".into(),
                            comment: String::new(),
                        },
                    ],
                    files: [("mm.ets", 0), ("am.ets", 0), ("other.ets", 1)]
                        .into_iter()
                        .map(|(p, list)| {
                            (
                                p.to_owned(),
                                open_deveco_core::change_lists::Assignment {
                                    list,
                                    ..Default::default()
                                },
                            )
                        })
                        .collect(),
                    ..Default::default()
                })
            }
            fn git_vcs(&self, _: &Path, request: &Request) -> CoreResult<Response> {
                assert!(!request.operation.writes());
                self.recorded
                    .lock()
                    .unwrap()
                    .push(request.operation.clone());
                match &request.operation {
                    Operation::Status => Ok(Response::Status {
                        branch: "main".into(),
                        changes: self.changes.clone(),
                    }),
                    Operation::Inspect { path, staged } => {
                        let patch = match (path.as_str(), *staged) {
                            ("mm.ets", true) => {
                                "diff --git a/mm.ets b/mm.ets\n--- a/mm.ets\n+++ b/mm.ets\n@@ -1 +1 @@\n-a\n+mm_staged_preview\n"
                            }
                            ("mm.ets", false) => {
                                "diff --git a/mm.ets b/mm.ets\n--- a/mm.ets\n+++ b/mm.ets\n@@ -1 +1 @@\n-mm_staged_preview\n+mm_unstaged_preview\n"
                            }
                            ("am.ets", true) => {
                                "diff --git a/am.ets b/am.ets\nnew file mode 100644\n--- /dev/null\n+++ b/am.ets\n@@ -0,0 +1 @@\n+am_staged_preview\n"
                            }
                            ("am.ets", false) => {
                                "diff --git a/am.ets b/am.ets\n--- a/am.ets\n+++ b/am.ets\n@@ -1 +1,2 @@\n am_staged_preview\n+am_unstaged_preview\n"
                            }
                            _ => "",
                        };
                        Ok(Response::Patch {
                            patch: patch.into(),
                            hunks: vec![],
                        })
                    }
                    _ => Err(CoreError::NotImplemented("unexpected test op")),
                }
            }
        }

        struct Restore(AppServices);
        impl Drop for Restore {
            fn drop(&mut self) {
                set_app_services(self.0.clone());
            }
        }

        let changes = vec![
            VcsChange {
                path: "mm.ets".into(),
                status: ChangeKind::Modified,
                staged: true,
                previous: None,
                message: String::new(),
            },
            VcsChange {
                path: "mm.ets".into(),
                status: ChangeKind::Modified,
                staged: false,
                previous: None,
                message: String::new(),
            },
            VcsChange {
                path: "am.ets".into(),
                status: ChangeKind::Added,
                staged: true,
                previous: None,
                message: String::new(),
            },
            VcsChange {
                path: "am.ets".into(),
                status: ChangeKind::Modified,
                staged: false,
                previous: None,
                message: String::new(),
            },
            VcsChange {
                path: "other.ets".into(),
                status: ChangeKind::Modified,
                staged: false,
                previous: None,
                message: String::new(),
            },
        ];

        let original = crate::services::app_services();
        let _restore = Restore(original.clone());
        let project = Arc::new(MixedTreeProject {
            changes: changes.clone(),
            recorded: Mutex::new(Vec::new()),
        });
        set_app_services(AppServices {
            project: project.clone(),
            ..original
        });

        #[component]
        fn MixedTreeHarness() -> impl IntoElement {
            untracked(|| {
                crate::projects::test_scope();
                init_i18n(LanguageOption::En);
                crate::theme::apply_ide_theme();
                crate::plugins::initialize();
                let root = PathBuf::from("/work/mixed-tree");
                crate::projects::local::<store::git::Roots>().set(store::git::Roots {
                    selected: root.clone(),
                    repos: vec![root.clone()],
                    ready: true,
                    ..Default::default()
                });
                let changes = vec![
                    VcsChange {
                        path: "mm.ets".into(),
                        status: ChangeKind::Modified,
                        staged: true,
                        previous: None,
                        message: String::new(),
                    },
                    VcsChange {
                        path: "mm.ets".into(),
                        status: ChangeKind::Modified,
                        staged: false,
                        previous: None,
                        message: String::new(),
                    },
                    VcsChange {
                        path: "am.ets".into(),
                        status: ChangeKind::Added,
                        staged: true,
                        previous: None,
                        message: String::new(),
                    },
                    VcsChange {
                        path: "am.ets".into(),
                        status: ChangeKind::Modified,
                        staged: false,
                        previous: None,
                        message: String::new(),
                    },
                    VcsChange {
                        path: "other.ets".into(),
                        status: ChangeKind::Modified,
                        staged: false,
                        previous: None,
                        message: String::new(),
                    },
                ];
                crate::projects::local::<Window>().set(Window {
                    root: Some(root),
                    provider: Some(Provider::git()),
                    generation: catalog().generation,
                    operation: Some(Operation::Status),
                    changes: Arc::new(changes.clone()),
                    sidebar: Some(Arc::new(Response::Status {
                        branch: "main".into(),
                        changes,
                    })),
                    ..Default::default()
                });
            });
            view()
                .size_full()
                .flex_row()
                .child(view().w(px(360.)).h_full().child(sidebar()))
                .child(
                    view()
                        .flex_1()
                        .h_full()
                        .flex_col()
                        .child(diff_tabs::strip(false))
                        .child(text(|| {
                            SharedString::from(format!(
                                "Tree diff: {}",
                                diff_tabs::active_patch(false)
                            ))
                        }))
                        .child(
                            view()
                                .flex_1()
                                .min_h(px(0.))
                                .child(diff_tabs::content(false)),
                        ),
                )
        }

        let mut cfg =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<MixedTreeHarness>());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.environment.idiom = nsh_core::platform::Idiom::Desktop;
        cfg.viewport = nsh_engine::Size::new(px(1100.), px(720.));
        let mut app = nsh_testing::Headless::start(cfg).unwrap();

        app.wait_for("id:commit-row:list:0/mm.ets")?;
        app.wait_for("id:commit-row:list:0/mm.ets#unstaged")?;
        app.wait_for("id:commit-row:list:0/am.ets")?;
        app.wait_for("id:commit-row:list:0/am.ets#unstaged")?;
        app.wait_for("id:commit-mixed:list:0/mm.ets")?;
        app.wait_for("id:commit-mixed:list:0/am.ets#unstaged")?;
        app.wait_for("id:list-mixed-warning")?;

        // Checking the clean changelist hides the warning without writing to index.
        app.press("id:commit-check:list:1")?;
        app.wait_for_gone("id:list-mixed-warning", std::time::Duration::from_secs(1))?;
        app.press("id:commit-check:list:0")?;
        app.wait_for("id:list-mixed-warning")?;

        // Clicking both staged and unstaged entries opens separate Inspect diffs.
        app.press("id:commit-title:list:0/mm.ets")?;
        app.wait_for("Staged: mm.ets")?;
        app.wait_for("mm_staged_preview")?;
        app.press("id:commit-title:list:0/mm.ets#unstaged")?;
        app.wait_for("Unstaged: mm.ets")?;
        app.wait_for("mm_unstaged_preview")?;

        app.press("id:commit-title:list:0/am.ets")?;
        app.wait_for("Staged: am.ets")?;
        app.wait_for("am_staged_preview")?;
        app.press("id:commit-title:list:0/am.ets#unstaged")?;
        app.wait_for("Unstaged: am.ets")?;
        app.wait_for("am_unstaged_preview")?;

        // Context menu on mixed file disables "Move Changed Lines…" proactively.
        app.right_click("id:commit-row:list:0/mm.ets#unstaged")?;
        app.wait_for("role:menuitem[Move Changed Lines…]")?;
        assert!(!app.screen().enabled("role:menuitem[Move Changed Lines…]")?);
        assert!(app.screen().enabled("role:menuitem[Stage]")?);
        app.press_key("escape")?;
        app.wait_for_gone(
            "role:menuitem[Move Changed Lines…]",
            std::time::Duration::from_secs(1),
        )?;

        // Toggling back to Changes mode and back to Changelists never writes index.
        app.press("id:list-toggle")?;
        app.wait_for("id:commit-row:vcs.status/mm.ets")?;
        app.press("id:list-toggle")?;
        app.wait_for("id:commit-row:list:0/mm.ets#unstaged")?;

        // Keyboard navigation moves from staged row to unstaged row and opens its diff.
        app.press("id:commit-title:list:0/mm.ets")?;
        app.wait_for("mm_staged_preview")?;
        app.press_key("down")?;
        app.press_key("enter")?;
        app.wait_for("Unstaged: mm.ets")?;
        app.wait_for("mm_unstaged_preview")?;

        let ops = project.recorded.lock().unwrap().clone();
        assert!(ops.iter().all(|op| !op.writes()));
        assert!(ops.contains(&Operation::Inspect {
            path: "mm.ets".into(),
            staged: true
        }));
        assert!(ops.contains(&Operation::Inspect {
            path: "mm.ets".into(),
            staged: false
        }));
        assert!(ops.contains(&Operation::Inspect {
            path: "am.ets".into(),
            staged: true
        }));
        assert!(ops.contains(&Operation::Inspect {
            path: "am.ets".into(),
            staged: false
        }));
        Ok(())
    }

    #[test]
    fn space_on_changelist_file_row_leaves_parent_list_unchecked_while_header_matches_click()
    -> Result<(), String> {
        use crate::i18n::{LanguageOption, init_i18n};
        use crate::services::set_app_services;
        use open_deveco_core::change_lists::{
            Assignment, List, Request as ListRequest, Review, Snapshot,
        };
        use open_deveco_core::{
            AppServices, CoreError, CoreResult, LogRecordLevel, OutlineSymbol, ProjectInfo,
            ProjectService, ProjectTreeItem, RecentProjectRecord, ResourceEntry, ToolchainSettings,
        };
        use std::path::Path;
        use std::sync::Mutex;

        struct ListSpaceProject {
            snapshot: Snapshot,
            requests: Mutex<Vec<ListRequest>>,
            vcs_ops: Mutex<Vec<Operation>>,
        }

        impl ProjectService for ListSpaceProject {
            fn name(&self) -> &'static str {
                "list-space-test"
            }
            fn detect_project(&self, root: &Path) -> CoreResult<ProjectInfo> {
                Ok(ProjectInfo {
                    arkui_x: None,
                    name: "open-deveco".into(),
                    root: root.to_path_buf(),
                    bundle_name: None,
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
                Ok(String::new())
            }
            fn write_project_file(&self, _: &Path, _: &str) -> CoreResult<()> {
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
            fn git_roots(&self, folders: &[PathBuf]) -> CoreResult<Vec<PathBuf>> {
                Ok(folders.to_vec())
            }
            fn git_change_lists(&self, _: &Path, req: &ListRequest) -> CoreResult<Snapshot> {
                self.requests.lock().unwrap().push(req.clone());
                let mut snap = self.snapshot.clone();
                if let ListRequest::Preview { list, action } = req {
                    let patch = if *list == 0 {
                        "diff --git a/alpha.ets b/alpha.ets\n--- a/alpha.ets\n+++ b/alpha.ets\n@@ -1 +1 @@\n-a\n+preview_list_0\n"
                    } else {
                        "diff --git a/gamma.ets b/gamma.ets\n--- a/gamma.ets\n+++ b/gamma.ets\n@@ -1 +1 @@\n-g\n+preview_list_1\n"
                    };
                    snap.review = Some(Review {
                        list: *list,
                        action: action.clone(),
                        revision: format!("rev-{list}"),
                        patch: patch.into(),
                    });
                }
                Ok(snap)
            }
            fn git_vcs(&self, _: &Path, request: &Request) -> CoreResult<Response> {
                self.vcs_ops.lock().unwrap().push(request.operation.clone());
                Err(CoreError::NotImplemented("unexpected vcs op"))
            }
        }

        struct Restore(AppServices);
        impl Drop for Restore {
            fn drop(&mut self) {
                set_app_services(self.0.clone());
            }
        }

        let snapshot = Snapshot {
            active: 0,
            lists: vec![
                List {
                    id: 0,
                    name: "Feature".into(),
                    comment: String::new(),
                },
                List {
                    id: 1,
                    name: "Other".into(),
                    comment: String::new(),
                },
            ],
            files: [("alpha.ets", 0), ("beta.ets", 0), ("gamma.ets", 1)]
                .into_iter()
                .map(|(p, list)| {
                    (
                        p.to_owned(),
                        Assignment {
                            list,
                            ..Default::default()
                        },
                    )
                })
                .collect(),
            ..Snapshot::default()
        };

        let original = crate::services::app_services();
        let _restore = Restore(original.clone());
        let project = Arc::new(ListSpaceProject {
            snapshot: snapshot.clone(),
            requests: Mutex::new(Vec::new()),
            vcs_ops: Mutex::new(Vec::new()),
        });
        set_app_services(AppServices {
            project: project.clone(),
            ..original
        });

        #[component]
        fn SpaceToggleHarness() -> impl IntoElement {
            untracked(|| {
                crate::projects::test_scope();
                init_i18n(LanguageOption::En);
                crate::theme::apply_ide_theme();
                crate::plugins::initialize();
                let root = PathBuf::from("/work/list-space");
                crate::projects::local::<store::git::Roots>().set(store::git::Roots {
                    selected: root.clone(),
                    repos: vec![root.clone()],
                    ready: true,
                    ..Default::default()
                });
                let changes: Vec<VcsChange> = ["alpha.ets", "beta.ets", "gamma.ets"]
                    .into_iter()
                    .map(|path| VcsChange {
                        path: path.into(),
                        status: ChangeKind::Modified,
                        staged: false,
                        previous: None,
                        message: String::new(),
                    })
                    .collect();
                crate::projects::local::<Window>().set(Window {
                    root: Some(root.clone()),
                    provider: Some(Provider::git()),
                    generation: catalog().generation,
                    operation: Some(Operation::Status),
                    changes: Arc::new(changes.clone()),
                    sidebar: Some(Arc::new(Response::Status {
                        branch: "main".into(),
                        changes: changes.clone(),
                    })),
                    ..Default::default()
                });
                let snap = Snapshot {
                    active: 0,
                    lists: vec![
                        List {
                            id: 0,
                            name: "Feature".into(),
                            comment: String::new(),
                        },
                        List {
                            id: 1,
                            name: "Other".into(),
                            comment: String::new(),
                        },
                    ],
                    files: [("alpha.ets", 0), ("beta.ets", 0), ("gamma.ets", 1)]
                        .into_iter()
                        .map(|(p, list)| {
                            (
                                p.to_owned(),
                                Assignment {
                                    list,
                                    ..Default::default()
                                },
                            )
                        })
                        .collect(),
                    ..Snapshot::default()
                };
                lists::seed_unchecked_lists_for_test(root, changes, snap);
            });
            view()
                .size_full()
                .child(
                    view()
                        .size_full()
                        .flex_col()
                        .child(text(|| {
                            SharedString::from(format!("Checked={:?}", lists::checked()))
                        }))
                        .child(view().w(px(360.)).flex_1().min_h(px(0.)).child(sidebar())),
                )
                .child(when(lists::visible, || {
                    crate::modals::dismiss_on_escape(lists::close);
                    dynamic(lists::dialog)
                }))
        }

        let mut cfg =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<SpaceToggleHarness>());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.environment.idiom = nsh_core::platform::Idiom::Desktop;
        cfg.viewport = nsh_engine::Size::new(px(900.), px(720.));
        let mut app = nsh_testing::Headless::start(cfg).unwrap();

        app.wait_for("Checked=None")?;
        app.wait_for("id:commit-row:list:0/alpha.ets")?;
        app.wait_for("id:commit-row:list:0/beta.ets")?;
        app.wait_for("id:commit-row:list:1/gamma.ets")?;
        assert_eq!(
            app.screen()
                .accessibility_state("id:commit-check:list:0")?
                .checked,
            Some(nsh_core::Checked::False)
        );
        assert_eq!(
            app.screen()
                .accessibility_state("id:commit-row:list:0")?
                .checked,
            Some(nsh_core::Checked::False)
        );
        assert_eq!(
            app.screen()
                .accessibility_state("id:commit-row:list:0/alpha.ets")?
                .checked,
            None
        );
        assert_eq!(app.screen().count("id:commit-check:list:0/alpha.ets")?, 0);

        app.type_text("id:commit-message", "Feature work")?;
        assert!(!app.screen().enabled("id:list-commit")?);
        assert!(!app.screen().enabled("id:list-shelve")?);

        // Focus the commit tree on list:0 (keep it expanded and unchecked), then move to alpha.ets.
        app.press("id:commit-check:list:0")?;
        app.wait_for("Checked=Some(0)")?;
        app.press("id:commit-check:list:0")?;
        app.wait_for("Checked=None")?;
        app.press_key("down")?;
        assert!(
            app.screen()
                .accessibility_state("id:commit-row:list:0/alpha.ets")?
                .selected
        );
        app.press_key("space")?;
        app.wait_for("Checked=None")?;
        assert_eq!(
            app.screen()
                .accessibility_state("id:commit-check:list:0")?
                .checked,
            Some(nsh_core::Checked::False)
        );
        assert_eq!(
            app.screen()
                .accessibility_state("id:commit-row:list:0")?
                .checked,
            Some(nsh_core::Checked::False)
        );
        assert!(!app.screen().enabled("id:list-commit")?);
        assert!(!app.screen().enabled("id:list-shelve")?);
        assert!(project.vcs_ops.lock().unwrap().is_empty());

        // Second file row in the same changelist also keeps the parent list unchecked on Space.
        app.press_key("down")?;
        assert!(
            app.screen()
                .accessibility_state("id:commit-row:list:0/beta.ets")?
                .selected
        );
        app.press_key("space")?;
        app.wait_for("Checked=None")?;
        assert_eq!(
            app.screen()
                .accessibility_state("id:commit-check:list:0")?
                .checked,
            Some(nsh_core::Checked::False)
        );

        // Navigate back up to the changelist header row: Space checks the list matching mouse click.
        app.press_key("up")?;
        app.press_key("up")?;
        assert!(
            app.screen()
                .accessibility_state("id:commit-row:list:0")?
                .selected
        );
        app.press_key("space")?;
        app.wait_for("Checked=Some(0)")?;
        assert_eq!(
            app.screen()
                .accessibility_state("id:commit-check:list:0")?
                .checked,
            Some(nsh_core::Checked::True)
        );
        assert_eq!(
            app.screen()
                .accessibility_state("id:commit-row:list:0")?
                .checked,
            Some(nsh_core::Checked::True)
        );
        assert!(app.screen().enabled("id:list-commit")?);
        assert!(app.screen().enabled("id:list-shelve")?);

        app.press("id:list-shelve")?;
        app.wait_for("text:/preview_list_0/")?;
        app.press_key("escape")?;
        app.wait_for_gone("text:/preview_list_0/", std::time::Duration::from_secs(1))?;

        // Mouse click unchecks identically, then Space re-checks identically.
        app.press("id:commit-check:list:0")?;
        app.wait_for("Checked=None")?;
        assert_eq!(
            app.screen()
                .accessibility_state("id:commit-check:list:0")?
                .checked,
            Some(nsh_core::Checked::False)
        );
        app.press_key("space")?;
        app.wait_for("Checked=Some(0)")?;

        // Checking List 1 then pressing Space on List 0's file row keeps List 1 as target.
        app.press("id:commit-check:list:1")?;
        app.wait_for("Checked=Some(1)")?;
        app.press_key("up")?;
        app.press_key("up")?;
        assert!(
            app.screen()
                .accessibility_state("id:commit-row:list:0/alpha.ets")?
                .selected
        );
        app.press_key("space")?;
        app.wait_for("Checked=Some(1)")?;
        assert_eq!(
            app.screen()
                .accessibility_state("id:commit-check:list:1")?
                .checked,
            Some(nsh_core::Checked::True)
        );
        assert_eq!(
            app.screen()
                .accessibility_state("id:commit-check:list:0")?
                .checked,
            Some(nsh_core::Checked::False)
        );
        app.press("id:list-shelve")?;
        app.wait_for("text:/preview_list_1/")?;
        assert!(!app.screen().matches("text:/preview_list_0/")?);
        app.press_key("escape")?;
        app.wait_for_gone("text:/preview_list_1/", std::time::Duration::from_secs(1))?;
        Ok(())
    }
}
