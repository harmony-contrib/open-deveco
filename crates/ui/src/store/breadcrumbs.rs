//! Resolve paths from the project tree (including multi-root IDs) and
//! syntax ranges from the same immutable snapshots as the two editors.
use super::{requests::Query, *};
pub(crate) use open_deveco_core::BreadcrumbPosition as Position;
use open_deveco_core::{BreadcrumbSymbol, TextPosition};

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
struct Request(Option<bool>);

pub(crate) fn activate() {
    crate::projects::local::<Request>().set(Request(Some(split_focused())));
}

pub(crate) fn requested(split: bool) -> bool {
    crate::projects::local::<Request>().with(|r| r.0 == Some(split))
}

pub(crate) fn dismiss(split: bool) {
    let request = crate::projects::local::<Request>();
    if request.with_untracked(|r| r.0 == Some(split)) {
        request.set(Request::default());
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Target {
    Directory(SharedString),
    File(usize),
    Member(TextPosition),
    Collapsed(Vec<Entry>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Entry {
    pub label: SharedString,
    pub target: Target,
}

impl Entry {
    pub(crate) fn member(symbol: &BreadcrumbSymbol) -> Self {
        Self {
            label: symbol.name.clone().into(),
            target: Target::Member(symbol.range.start),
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

pub(crate) fn symbols(split: bool) -> Signal<Vec<BreadcrumbSymbol>> {
    let query = if split {
        Query::BreadcrumbSplit
    } else {
        Query::BreadcrumbPrimary
    };
    let result = signal(Vec::new());
    let loaded_path = signal(None);
    let snapshot = computed(move || {
        if !members() || position() == Position::Hidden {
            return None;
        }
        let path = pane_path(split)?;
        if !format::is_text(&path) {
            return None;
        }
        Some((path, pane_content(split)))
    });
    nsh_core::element::cleanup(move || query.cancel());
    effect(move || {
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

pub(crate) fn at_cursor(symbols: &[BreadcrumbSymbol], cursor: TextPosition) -> Vec<Entry> {
    let point = |p: TextPosition| (p.line, p.column);
    symbols
        .iter()
        .take_while(|s| point(s.range.start) <= point(cursor))
        .filter(|s| point(cursor) < point(s.range.end))
        .map(Entry::member)
        .collect()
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
