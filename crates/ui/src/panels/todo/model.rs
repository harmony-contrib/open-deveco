//! One project index backs all four views. Filtering a tab never replaces the
//! index used by editor decorations or initiates a new filesystem scan.
use super::*;
use crate::panels::search::Scope;
use std::{collections::BTreeSet, path::Path, rc::Rc};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Ord, PartialOrd, Default)]
pub(super) enum Tab {
    #[default]
    Project,
    Current,
    Scoped,
    Changes,
}
impl Tab {
    pub(super) fn label(self) -> SharedString {
        match self {
            Self::Project => tr("todo_tools.project")(),
            Self::Current => tr("todo_tools.current")(),
            Self::Scoped => tr("todo_tools.scoped")(),
            Self::Changes => nsh_core::t!("todo_tools.changes")
                .replace("{name}", &crate::plugins::vcs::active_search_list().0)
                .into(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Grouping {
    pub modules: bool,
    pub packages: bool,
    pub flatten: bool,
}
impl Default for Grouping {
    fn default() -> Self {
        Self {
            modules: false,
            packages: true,
            flatten: false,
        }
    }
}
#[derive(Clone, Default)]
pub(super) struct Options {
    pub root: Option<PathBuf>,
    pub tab: Tab,
    pub scope: Scope,
    pub grouping: Grouping,
    pub single_click: bool,
    pub hide_preview: bool,
}
pub(super) fn options() -> Signal<Options> {
    crate::projects::local()
}
pub(super) fn tab() -> Tab {
    options().with(|s| s.tab)
}
pub(super) fn current_path() -> Option<PathBuf> {
    store::pane_path(store::focused_group())
}

#[derive(Clone, Debug, PartialEq, Eq, Ord, PartialOrd, Default)]
pub(super) enum Key {
    #[default]
    Root,
    Module(PathBuf),
    Package(PathBuf),
    File(PathBuf),
    Hit(PathBuf, u32, u32, String),
}
impl Key {
    fn from_item(item: &TodoMatch) -> Self {
        Self::Hit(item.path.clone(), item.line, item.column, item.name.clone())
    }
    pub(super) fn id(&self) -> &'static str {
        match self {
            Self::Root => "todo.summary",
            Self::Module(_) => "todo.module",
            Self::Package(_) => "todo.package",
            Self::File(_) => "todo.file",
            Self::Hit(..) => "todo.match",
        }
    }
}
#[derive(Clone, Default)]
struct Selection(BTreeMap<Tab, Key>);
#[derive(Clone, Default)]
struct Fold(BTreeMap<Tab, BTreeSet<Key>>);

fn selections() -> Signal<Selection> {
    crate::projects::local()
}
fn folds() -> Signal<Fold> {
    crate::projects::local()
}

pub(super) fn reset(root: PathBuf) {
    options().set(Options {
        root: Some(root),
        ..Default::default()
    });
    selections().set(Selection::default());
    folds().set(Fold::default());
}
pub(super) fn selected() -> Key {
    let tab = tab();
    selections().with(|s| s.0.get(&tab).cloned().unwrap_or_default())
}
pub(super) fn select(key: Key) {
    let tab = tab();
    selections().update(|s| {
        s.0.insert(tab, key);
    });
}
pub(super) fn collapsed() -> BTreeSet<Key> {
    let tab = tab();
    folds().with(|s| s.0.get(&tab).cloned().unwrap_or_default())
}
pub(super) fn toggle(key: &Key) {
    let tab = tab();
    folds().update(|s| {
        let set = s.0.entry(tab).or_default();
        if !set.remove(key) {
            set.insert(key.clone());
        }
    });
}
pub(super) fn fold_all(tree: &Tree, collapse: bool) {
    let tab = tab();
    folds().update(|s| {
        let set = s.0.entry(tab).or_default();
        set.clear();
        if collapse {
            set.extend(
                tree.nodes
                    .iter()
                    .filter(|row| row.hit.is_none() && row.count > 0)
                    .map(|row| row.key.clone()),
            );
        }
    });
    if collapse {
        select(Key::Root)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Node {
    pub key: Key,
    pub text: String,
    pub level: usize,
    pub hit: Option<usize>,
    pub count: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Tree {
    pub nodes: Vec<Node>,
    pub items: Rc<Vec<TodoMatch>>,
}

fn short_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

#[derive(Default)]
struct Source {
    root: PathBuf,
    modules: Vec<(String, PathBuf)>,
    current: Option<PathBuf>,
    grouping: Grouping,
    allowed: Option<BTreeSet<PathBuf>>,
    filter: String,
    summary: [String; 3],
    no_file: String,
}

impl Source {
    fn accepts(&self, m: &TodoMatch) -> bool {
        if self.allowed.as_ref().is_some_and(|set| {
            m.path
                .strip_prefix(&self.root)
                .map_or(true, |p| !set.contains(p))
        }) {
            return false;
        }
        self.filter.is_empty()
            || m.text.to_lowercase().contains(&self.filter)
            || m.name.to_lowercase().contains(&self.filter)
            || m.path
                .to_string_lossy()
                .to_lowercase()
                .contains(&self.filter)
    }
    fn groups(&self, path: &Path) -> Vec<(Key, String)> {
        let mut groups = Vec::new();
        let mut root = self.root.as_path();
        if self.grouping.modules
            && let Some((name, dir)) = self
                .modules
                .iter()
                .filter(|(_, dir)| path.starts_with(dir))
                .max_by_key(|(_, dir)| dir.components().count())
        {
            groups.push((Key::Module(dir.clone()), name.clone()));
            root = dir;
        }
        let relative = path.strip_prefix(root).unwrap_or(path);
        if self.grouping.packages
            && let Some(parent) = relative.parent().filter(|p| !p.as_os_str().is_empty())
        {
            if self.grouping.flatten {
                let label = parent
                    .iter()
                    .map(|s| s.to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join(".");
                groups.push((Key::Package(root.join(parent)), label));
            } else {
                let mut group = root.to_owned();
                for part in parent.iter() {
                    group.push(part);
                    groups.push((
                        Key::Package(group.clone()),
                        part.to_string_lossy().into_owned(),
                    ));
                }
            }
        }
        let label = if self.grouping.packages {
            short_name(path)
        } else {
            relative.display().to_string()
        };
        groups.push((Key::File(path.to_owned()), label));
        groups
    }
    fn project(self, tab: Tab, items: Rc<Vec<TodoMatch>>) -> Tree {
        let mut files: BTreeMap<&Path, Vec<usize>> = BTreeMap::new();
        for (idx, m) in items.iter().enumerate() {
            if (tab != Tab::Current || self.current.as_deref() == Some(m.path.as_path()))
                && self.accepts(m)
            {
                files.entry(&m.path).or_default().push(idx);
            }
        }
        let total = files.values().map(Vec::len).sum::<usize>();
        let title = if tab == Tab::Current {
            self.current
                .as_deref()
                .map(short_name)
                .unwrap_or_else(|| self.no_file.clone())
        } else {
            self.summary[if total == 1 {
                2
            } else {
                usize::from(files.len() == 1)
            }]
            .replace("{items}", &total.to_string())
            .replace("{files}", &files.len().to_string())
        };
        let mut nodes = vec![Node {
            key: Key::Root,
            text: title,
            count: total,
            level: 0,
            hit: None,
        }];
        // Each file belongs to exactly one path in the displayed hierarchy.
        // Reuse the common prefix and count every marker once per ancestor.
        let mut groups: BTreeMap<_, _> = BTreeMap::new();
        for (path, hits) in files {
            let keys = if tab == Tab::Current {
                Vec::new()
            } else {
                self.groups(path)
            };
            groups.insert(keys, hits);
        }
        let mut stack = Vec::<usize>::new();
        for (keys, hits) in groups {
            let shared = stack
                .iter()
                .zip(&keys)
                .take_while(|(i, (key, _))| nodes[**i].key == *key)
                .count();
            stack.truncate(shared);
            for (key, text) in keys.into_iter().skip(shared) {
                stack.push(nodes.len());
                nodes.push(Node {
                    key,
                    text,
                    count: 0,
                    level: stack.len(),
                    hit: None,
                });
            }
            for &i in &stack {
                nodes[i].count += hits.len();
            }
            for i in hits {
                nodes.push(Node {
                    key: Key::from_item(&items[i]),
                    text: String::new(),
                    count: 1,
                    level: stack.len() + 1,
                    hit: Some(i),
                });
            }
        }
        Tree { nodes, items }
    }
}

impl Tree {
    pub(super) fn visible(&self, closed: &BTreeSet<Key>) -> Vec<usize> {
        let mut visible = Vec::new();
        let mut skip = None;
        for (i, item) in self.nodes.iter().enumerate() {
            if skip.is_some_and(|level| item.level > level) {
                continue;
            }
            visible.push(i);
            skip = closed.contains(&item.key).then_some(item.level);
        }
        visible
    }
    pub(super) fn at(&self, key: &Key) -> Option<&TodoMatch> {
        self.nodes
            .iter()
            .find(|row| &row.key == key)
            .and_then(|row| self.items.get(row.hit?))
    }
    pub(super) fn neighbor(&self, key: &Key, forward: bool) -> Option<usize> {
        let index = self
            .nodes
            .iter()
            .position(|node| &node.key == key)
            .unwrap_or(0);
        if forward {
            (index + 1..self.nodes.len()).find(|&i| self.nodes[i].hit.is_some())
        } else {
            (0..index).rev().find(|&i| self.nodes[i].hit.is_some())
        }
    }
    pub(super) fn reveal(&self, index: usize) {
        let tab = tab();
        let mut level = self.nodes[index].level;
        let closed = collapsed();
        if !closed.is_empty() {
            folds().update(|s| {
                let set = s.0.entry(tab).or_default();
                for node in self.nodes[..index].iter().rev() {
                    if node.level < level {
                        set.remove(&node.key);
                        level = node.level;
                    }
                }
            });
        }
        select(self.nodes[index].key.clone());
    }
}

pub(super) type Results = Memo<Rc<Tree>>;

pub(super) fn results() -> Results {
    let root = computed(store::current_project_root);
    let grouping = computed(|| options().with(|s| s.grouping));
    let tab = computed(tab);
    let filter = computed(|| draft().with(|s| s.filter.trim().to_lowercase()));
    let modules = computed(store::search_modules);
    let current = computed(current_path);
    let allowed = computed(move || match tab.get() {
        Tab::Scoped => options().with(|s| s.scope.clone()).files(&root.get()),
        Tab::Changes => Scope::Active.files(&root.get()),
        _ => None,
    });
    let items = computed(|| index().with(|s| s.items.clone()));
    computed(move || {
        let active = tab.get();
        Rc::new(
            Source {
                root: root.get(),
                summary: [
                    nsh_core::t!("todo.found"),
                    nsh_core::t!("todo.found_file"),
                    nsh_core::t!("todo.found_item"),
                ],
                no_file: nsh_core::t!("todo_tools.no_file"),
                modules: modules.get(),
                current: if active == Tab::Current {
                    current.get()
                } else {
                    None
                },
                grouping: grouping.get(),
                filter: filter.get(),
                allowed: allowed.get(),
            }
            .project(active, items.get()),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> Rc<Vec<TodoMatch>> {
        Rc::new(
            [
                "entry/src/app/A.ets",
                "entry/src/app/B.ets",
                "features/src/lib/A.ets",
            ]
            .into_iter()
            .enumerate()
            .map(|(i, name)| TodoMatch {
                path: PathBuf::from("root").join(name),
                line: i as u32 + 1,
                column: 1,
                name: "TODO".into(),
                text: format!("TODO {i}"),
            })
            .collect(),
        )
    }
    fn source() -> Source {
        Source {
            root: "root".into(),
            modules: vec![
                ("app".into(), "root/entry".into()),
                ("features".into(), "root/features".into()),
            ],
            current: Some("root/entry/src/app/B.ets".into()),
            grouping: Grouping {
                modules: true,
                packages: true,
                flatten: false,
            },
            ..Default::default()
        }
    }
    #[test]
    fn module_package_and_file_folds_preserve_marker_order_and_boundaries() {
        let tree = source().project(Tab::Project, sample());
        assert_eq!(tree.nodes[0].count, 3);
        assert_eq!(tree.nodes[1].text, "app");
        assert_eq!(tree.nodes[1].count, 2);
        let visible = tree.visible(&[Key::Module("root/entry".into())].into());
        assert_eq!(
            visible
                .iter()
                .filter_map(|i| tree.nodes[*i].hit)
                .collect::<Vec<_>>(),
            [2]
        );
        let first = tree.neighbor(&Key::Root, true).unwrap();
        let second = tree.neighbor(&tree.nodes[first].key, true).unwrap();
        assert_eq!(tree.nodes[second].hit, Some(1));
        assert_eq!(tree.neighbor(&tree.nodes[second].key, false), Some(first));
        assert_eq!(tree.neighbor(&tree.nodes[first].key, false), None);
        let mut source = source();
        source.grouping.flatten = true;
        let flat = source.project(Tab::Project, sample());
        assert_eq!(flat.nodes[2].text, "src.app");
        assert_eq!(flat.nodes[2].count, 2);
        let visible = flat.visible(&[Key::File("root/entry/src/app/B.ets".into())].into());
        assert_eq!(
            visible
                .iter()
                .filter_map(|i| flat.nodes[*i].hit)
                .collect::<Vec<_>>(),
            [0, 2]
        );
    }
    #[test]
    fn current_file_and_empty_or_restricted_scopes_never_leak_another_module() {
        let tree = source().project(Tab::Current, sample());
        assert_eq!(tree.nodes[0].text, "B.ets");
        assert_eq!(tree.nodes.len(), 2);
        assert_eq!(tree.nodes[1].hit, Some(1));
        for tab in [Tab::Scoped, Tab::Changes] {
            let mut s = source();
            s.allowed = Some(BTreeSet::new());
            assert_eq!(s.project(tab, sample()).nodes.len(), 1);
            let mut s = source();
            s.allowed = Some(["features/src/lib/A.ets".into()].into());
            let result = s.project(tab, sample());
            assert_eq!(result.nodes[0].count, 1);
            assert_eq!(result.nodes.last().unwrap().hit, Some(2));
        }
        let mut s = source();
        s.filter = "todo 1".into();
        assert_eq!(s.project(Tab::Project, sample()).nodes[0].count, 1);

        let multi = Rc::new(vec![
            TodoMatch {
                path: PathBuf::from("root/entry/src/app/Markers.ets"),
                line: 1,
                column: 4,
                name: "FIXME".into(),
                text: "FIXME first;".into(),
            },
            TodoMatch {
                path: PathBuf::from("root/entry/src/app/Markers.ets"),
                line: 1,
                column: 17,
                name: "TODO".into(),
                text: "TODO second".into(),
            },
        ]);
        let mut fixme_filter = source();
        fixme_filter.filter = "fixme".into();
        let fixme_tree = fixme_filter.project(Tab::Project, Rc::clone(&multi));
        assert_eq!(fixme_tree.nodes[0].count, 1);
        assert_eq!(fixme_tree.nodes.last().unwrap().hit, Some(0));

        let mut todo_filter = source();
        todo_filter.filter = "todo".into();
        let todo_tree = todo_filter.project(Tab::Project, multi);
        assert_eq!(todo_tree.nodes[0].count, 1);
        assert_eq!(todo_tree.nodes.last().unwrap().hit, Some(1));
    }
}
