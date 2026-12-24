//! Resolve paths from the project tree (including multi-root IDs) and
//! syntax ranges from the same immutable snapshots as the two editors.
use super::{requests::Query, *};
pub(crate) use open_deveco_core::BreadcrumbPosition as Position;
use open_deveco_core::{BreadcrumbSymbol, OutlineSymbol, TextPosition, TextRange};

pub(crate) fn position() -> Position {
    editor_pref(|prefs| prefs.breadcrumbs)
}

pub(crate) fn set_position(next: Position) {
    quick_preference(|prefs| prefs.breadcrumbs = next);
}

pub(crate) fn members() -> bool {
    editor_pref(|prefs| prefs.breadcrumb_members)
}

pub(crate) fn set_members(show: bool) {
    quick_preference(|prefs| prefs.breadcrumb_members = show);
}

#[derive(Clone, Copy, Default, PartialEq)]
struct Request(Option<GroupId>);

pub(crate) fn activate() {
    crate::projects::local::<Request>().set(Request(Some(focused_group())));
}

pub(crate) fn requested(split: impl Into<GroupId>) -> bool {
    let group = split.into();
    crate::projects::local::<Request>().with(|r| r.0 == Some(group))
}

pub(crate) fn dismiss(split: impl Into<GroupId>) {
    let group = split.into();
    let request = crate::projects::local::<Request>();
    if request.with_untracked(|r| r.0 == Some(group)) {
        request.set(Request::default());
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Target {
    Directory(SharedString),
    File(usize),
    Member(TextPosition),
    Symbol { index: usize, range: TextRange },
    Collapsed(Vec<Entry>),
}

impl Target {
    pub(crate) fn position(&self) -> Option<TextPosition> {
        match self {
            Self::Member(position) => Some(*position),
            Self::Symbol { range, .. } => Some(range.start),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Entry {
    pub label: SharedString,
    pub target: Target,
}

impl Entry {
    pub(crate) fn symbol(index: usize, symbol: &BreadcrumbSymbol) -> Self {
        Self {
            label: symbol.name.clone().into(),
            target: Target::Symbol {
                index,
                range: symbol.range,
            },
        }
    }
}

fn children_in_state(s: &IdeState, dir: &str) -> Vec<Entry> {
    let mut nodes: Vec<_> = s
        .tree_nodes
        .iter()
        .filter(|n| n.parent_id.as_deref() == Some(dir) && (n.is_dir || n.file_index.is_some()))
        .cloned()
        .collect();
    nodes.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.name.cmp(&b.name)));
    nodes
        .into_iter()
        .map(|node| Entry {
            label: node.name,
            target: node
                .file_index
                .map_or(Target::Directory(node.id), Target::File),
        })
        .collect()
}

pub(crate) fn children(dir: &str) -> Vec<Entry> {
    state().with_untracked(|s| children_in_state(s, dir))
}

fn parent_in_state(s: &IdeState, dir: &str) -> Option<SharedString> {
    s.tree_nodes
        .iter()
        .find(|node| node.id.as_str() == dir)?
        .parent_id
        .clone()
}

pub(crate) fn parent(dir: &str) -> Option<SharedString> {
    state().with_untracked(|s| parent_in_state(s, dir))
}

fn path_in_state(s: &IdeState, index: usize) -> Vec<Entry> {
    let Some(file) = s.files.get(index) else {
        return Vec::new();
    };
    let mut result = vec![Entry {
        label: file.display_name.clone(),
        target: Target::File(index),
    }];
    let mut current = s
        .tree_nodes
        .iter()
        .find(|node| node.file_index == Some(index));
    while let Some(parent) = current.and_then(|node| node.parent_id.as_ref()) {
        current = s.tree_nodes.iter().find(|node| node.id == *parent);
        if let Some(node) = current {
            result.push(Entry {
                label: node.name.clone(),
                target: Target::Directory(node.id.clone()),
            });
        }
    }
    if result.len() == 1 {
        // In multi-root workspaces `file.path` can be an absolute path; map it back
        // to the owning root slot from `tree_nodes` so every crumb resolves real children.
        let matched_root = s
            .tree_nodes
            .iter()
            .filter(|node| node.parent_id.is_none() && node.root_path.is_some())
            .find_map(|root| {
                let root_path = std::path::Path::new(root.root_path.as_deref()?);
                let rel = open_deveco_core::path::to_posix_rel_path(root_path, &file.full_path)?;
                Some((root.id.clone(), root.name.clone(), rel))
            });
        if let Some((slot_id, root_name, rel)) = matched_root {
            let scoped = |p: &str| -> SharedString {
                if slot_id.is_empty() {
                    p.to_owned().into()
                } else {
                    format!("{slot_id}/{p}").into()
                }
            };
            if let Some((dirs, _)) = rel.rsplit_once('/') {
                let mut dir = dirs;
                while !dir.is_empty() {
                    let (parent, name) = dir.rsplit_once('/').unwrap_or(("", dir));
                    result.push(Entry {
                        label: name.to_owned().into(),
                        target: Target::Directory(scoped(dir)),
                    });
                    dir = parent;
                }
            }
            result.push(Entry {
                label: root_name,
                target: Target::Directory(slot_id),
            });
        } else {
            if let Some((dirs, _)) = file.path.rsplit_once('/') {
                let mut dir = dirs;
                while !dir.is_empty() {
                    let (parent, name) = dir.rsplit_once('/').unwrap_or(("", dir));
                    result.push(Entry {
                        label: name.to_owned().into(),
                        target: Target::Directory(dir.to_owned().into()),
                    });
                    dir = parent;
                }
            }
            if !s.project.name.is_empty() {
                result.push(Entry {
                    label: s.project.name.clone().into(),
                    target: Target::Directory(SharedString::default()),
                });
            }
        }
    }
    result.reverse();
    result
}

pub(crate) fn path(index: usize) -> Vec<Entry> {
    // Only the selected file and its ancestors are on the bar. Don't walk
    // the project index again on every cursor update.
    state().with_untracked(|s| path_in_state(s, index))
}

pub(crate) fn symbols(split: impl Into<GroupId>) -> Signal<Vec<BreadcrumbSymbol>> {
    let group = split.into();
    let query = if group.is_primary() {
        Query::BreadcrumbPrimary
    } else {
        Query::BreadcrumbSplit
    };
    let result = signal(Vec::new());
    let loaded_path = signal(None);
    let snapshot = computed(move || {
        if !members() || position() == Position::Hidden {
            return None;
        }
        let path = pane_path(group)?;
        if !format::is_text(&path) {
            return None;
        }
        Some((path, pane_content(group)))
    });
    nsh_core::element::cleanup(move || query.cancel());
    effect(move || {
        #[cfg(test)]
        {
            let seeded = crate::projects::local::<SeededSymbols>()
                .with(|symbols| (!symbols.0.is_empty()).then(|| symbols.0.clone()));
            if let Some(seeded) = seeded {
                result.set(seeded);
                return;
            }
        }
        let snapshot = snapshot.get();
        untracked(|| {
            query.cancel();
            let Some((path, content)) = snapshot.filter(|(_, text)| !text.is_empty()) else {
                result.set(Vec::new());
                loaded_path.set(None);
                return;
            };
            // Preserve the current trail during the debounce of same-file edits.
            if loaded_path.with_untracked(|p| p.as_ref() != Some(&path)) {
                result.set(Vec::new());
                loaded_path.set(Some(path.clone()));
            }
            let lsp = app_services().lsp;
            query.schedule(
                move |_, _| {
                    lsp.breadcrumbs(&path, &format::display(content))
                        .map_err(|e| e.to_string())
                },
                move |reply| match reply {
                    Ok(symbols) => result.set(symbols),
                    Err(error) => {
                        result.set(Vec::new());
                        log::warn!("Editor breadcrumbs: {error}");
                    }
                },
            );
        });
    });
    result
}

fn point(position: TextPosition) -> (u32, u32) {
    (position.line, position.column)
}

fn contains(outer: &TextRange, inner: &TextRange) -> bool {
    point(outer.start) <= point(inner.start) && point(inner.end) <= point(outer.end)
}

/// Parent index for each symbol in the document-ordered scope list.
pub(crate) fn symbol_parents(symbols: &[BreadcrumbSymbol]) -> Vec<Option<usize>> {
    let mut parents = vec![None; symbols.len()];
    let mut stack: Vec<usize> = Vec::new();
    for (index, symbol) in symbols.iter().enumerate() {
        while let Some(&top) = stack.last() {
            if contains(&symbols[top].range, &symbol.range) {
                break;
            }
            stack.pop();
        }
        parents[index] = stack.last().copied();
        stack.push(index);
    }
    parents
}

pub(crate) fn trail_indices(symbols: &[BreadcrumbSymbol], cursor: TextPosition) -> Vec<usize> {
    symbols
        .iter()
        .enumerate()
        .take_while(|(_, symbol)| point(symbol.range.start) <= point(cursor))
        .filter(|(_, symbol)| point(cursor) < point(symbol.range.end))
        .map(|(index, _)| index)
        .collect()
}

pub(crate) fn at_cursor(symbols: &[BreadcrumbSymbol], cursor: TextPosition) -> Vec<Entry> {
    trail_indices(symbols, cursor)
        .into_iter()
        .filter_map(|index| {
            symbols
                .get(index)
                .map(|symbol| Entry::symbol(index, symbol))
        })
        .collect()
}

pub(crate) fn root_symbols(symbols: &[BreadcrumbSymbol]) -> Vec<Entry> {
    let parents = symbol_parents(symbols);
    symbols
        .iter()
        .enumerate()
        .filter(|(index, _)| parents[*index].is_none())
        .map(|(index, symbol)| Entry::symbol(index, symbol))
        .collect()
}

pub(crate) fn symbol_siblings(symbols: &[BreadcrumbSymbol], index: usize) -> Vec<Entry> {
    let parents = symbol_parents(symbols);
    let parent = parents.get(index).copied().flatten();
    symbols
        .iter()
        .enumerate()
        .filter(|(i, _)| parents[*i] == parent)
        .map(|(i, symbol)| Entry::symbol(i, symbol))
        .collect()
}

pub(crate) fn symbol_children(symbols: &[BreadcrumbSymbol], index: usize) -> Vec<Entry> {
    let parents = symbol_parents(symbols);
    symbols
        .iter()
        .enumerate()
        .filter(|(i, _)| parents[*i] == Some(index))
        .map(|(i, symbol)| Entry::symbol(i, symbol))
        .collect()
}

pub(crate) fn parent_symbol(symbols: &[BreadcrumbSymbol], index: usize) -> Option<usize> {
    symbol_parents(symbols).get(index).copied().flatten()
}

pub(crate) fn outline_entries(outline: &[OutlineSymbol]) -> Vec<Entry> {
    outline
        .iter()
        .map(|symbol| Entry {
            label: symbol.name.clone().into(),
            target: Target::Member(TextPosition {
                line: symbol.line.saturating_sub(1),
                column: 0,
            }),
        })
        .collect()
}

#[cfg(test)]
#[derive(Clone, Default)]
struct SeededSymbols(Vec<BreadcrumbSymbol>);

#[cfg(test)]
pub(crate) fn seed_symbols(symbols: Vec<BreadcrumbSymbol>) {
    crate::projects::local::<SeededSymbols>().set(SeededSymbols(symbols));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(
        id: &'static str,
        name: &'static str,
        parent: Option<&'static str>,
        root_path: Option<&'static str>,
        is_dir: bool,
        file_index: Option<usize>,
    ) -> ProjectTreeNode {
        ProjectTreeNode {
            id: id.into(),
            name: name.into(),
            parent_id: parent.map(Into::into),
            root_path: root_path.map(Into::into),
            depth: 0,
            is_dir,
            file_index,
            language: None,
            directory_role: None,
            module_kind: None,
            module_unloaded: false,
            modified_ms: None,
            member_line: None,
            member_kind: None,
            expandable: true,
        }
    }

    #[test]
    fn symbol_tree_groups_siblings_and_nested_children() {
        use open_deveco_core::TextRange;
        let symbol = |name: &str, start: u32, end: u32| BreadcrumbSymbol {
            name: name.to_owned(),
            range: TextRange {
                start: TextPosition {
                    line: start,
                    column: 0,
                },
                end: TextPosition {
                    line: end,
                    column: 0,
                },
            },
        };
        let symbols = vec![
            symbol("Index", 0, 12),
            symbol("build()", 2, 8),
            symbol("Column", 3, 6),
            symbol("Text", 4, 5),
            symbol("load()", 8, 11),
            symbol("Helper", 12, 18),
            symbol("run()", 13, 17),
        ];
        let parents = symbol_parents(&symbols);
        assert_eq!(
            parents,
            vec![None, Some(0), Some(1), Some(2), Some(0), None, Some(5)]
        );
        let names = |entries: Vec<Entry>| {
            entries
                .into_iter()
                .map(|entry| entry.label.to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(root_symbols(&symbols)), ["Index", "Helper"]);
        assert_eq!(names(symbol_siblings(&symbols, 1)), ["build()", "load()"]);
        assert_eq!(names(symbol_children(&symbols, 0)), ["build()", "load()"]);
        assert_eq!(names(symbol_children(&symbols, 1)), ["Column"]);
        assert_eq!(names(symbol_children(&symbols, 2)), ["Text"]);
        assert_eq!(parent_symbol(&symbols, 3), Some(2));
        let trail = trail_indices(&symbols, TextPosition { line: 4, column: 2 });
        assert_eq!(trail, vec![0, 1, 2, 3]);
        assert_eq!(
            names(at_cursor(&symbols, TextPosition { line: 4, column: 2 })),
            ["Index", "build()", "Column", "Text"]
        );
    }

    #[test]
    fn single_and_multi_root_breadcrumbs_resolve_root_parent_and_unindexed_files() {
        // Single-root workspace: root id is `""`, root children have `parent_id = Some("")`.
        let mut s = IdeState {
            files: vec![FileEntry {
                full_path: PathBuf::from("/ws/app/build-profile.json5"),
                path: "build-profile.json5".into(),
                display_name: "build-profile.json5".into(),
                language: LanguageId::Json5,
                content: None,
                dirty: false,
                pinned: false,
            }],
            tree_nodes: vec![
                node("", "MyApp", None, Some("/ws/app"), true, None),
                node("entry", "entry", Some(""), None, true, None),
                node(
                    "build-profile.json5",
                    "build-profile.json5",
                    Some(""),
                    None,
                    false,
                    Some(0),
                ),
            ],
            ..Default::default()
        };
        s.project.name = "MyApp".into();
        assert_eq!(parent_in_state(&s, "entry").as_deref(), Some(""));
        assert_eq!(parent_in_state(&s, ""), None);
        assert_eq!(children_in_state(&s, "").len(), 2);
        let p = path_in_state(&s, 0);
        assert_eq!(
            p.iter().map(|e| e.label.as_ref()).collect::<Vec<_>>(),
            ["MyApp", "build-profile.json5"]
        );
        assert_eq!(p[0].target, Target::Directory("".into()));

        // Multi-root workspace: slot 1 uses `"1/..."` IDs and absolute `file.path`.
        s.files.push(FileEntry {
            full_path: PathBuf::from("/ws/shared/src/Helper.ets"),
            path: "/ws/shared/src/Helper.ets".into(),
            display_name: "Helper.ets".into(),
            language: LanguageId::ArkTs,
            content: None,
            dirty: false,
            pinned: false,
        });
        s.tree_nodes = vec![
            node("0", "MyApp", None, Some("/ws/app"), true, None),
            node("1", "shared", None, Some("/ws/shared"), true, None),
            node("1/src", "src", Some("1"), None, true, None),
        ];
        // Even before `Helper.ets` appears in `tree_nodes`, fallback maps it to slot `"1"`.
        let multi = path_in_state(&s, 1);
        assert_eq!(
            multi.iter().map(|e| e.label.as_ref()).collect::<Vec<_>>(),
            ["shared", "src", "Helper.ets"]
        );
        assert_eq!(multi[0].target, Target::Directory("1".into()));
        assert_eq!(multi[1].target, Target::Directory("1/src".into()));
        assert_eq!(parent_in_state(&s, "1/src").as_deref(), Some("1"));
        assert_eq!(children_in_state(&s, "1").len(), 1);
    }
}
