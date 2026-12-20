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

pub(crate) fn children(dir: &str) -> Vec<Entry> {
    let mut nodes = navigation::children(Some(dir));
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

pub(crate) fn parent(dir: &str) -> Option<SharedString> {
    state().with_untracked(|s| {
        s.tree_nodes
            .iter()
            .find(|node| node.id.as_str() == dir)?
            .parent_id
            .clone()
    })
}

pub(crate) fn path(index: usize) -> Vec<Entry> {
    // Only the selected file and its ancestors are on the bar. Don't walk
    // the project index again on every cursor update.
    state().with_untracked(|s| {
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
        result.reverse();
        result
    })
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
