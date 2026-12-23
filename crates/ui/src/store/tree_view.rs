//! Projections keep physical row IDs and editor indices intact. Extra directories
//! are listed one level at a time, without adding the SDK to the workspace scan.
use super::{FileEntry, IdeState, ProjectTreeNode as Node, StatusText, app_services, state};
use nsh_core::prelude::*;
use open_deveco_core::{ExternalLibraryRoot, LanguageId, ProjectTreeItem};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

const LIBRARIES: &str = "/libraries";
const CONFIG: &str = "/configuration";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Mode {
    #[default]
    Project,
    ProjectFiles,
    OpenFiles,
    Problems,
    Ohos,
}

#[derive(Clone, Default)]
pub(super) struct ViewState {
    mode: Mode,
    compact: bool,
    excluded: bool,
    detached: bool,
    revision: u64,
    generation: u64,
    libraries: Vec<ExternalLibraryRoot>,
    discovering: bool,
    extra: HashMap<SharedString, Vec<Node>>,
    // A tab keeps its library lock even after changing the configured SDK.
    extra_files: HashMap<PathBuf, bool>,
    filtered_folds: HashSet<SharedString>,
    expanded_extra: HashSet<SharedString>,
}

pub(crate) fn mode() -> Mode {
    state().with(|s| s.tree_view.mode)
}

pub(crate) fn set_mode(mode: Mode) {
    // Keyboard commands may switch the projection without a focus-out event.
    if super::creation_parent().is_some() {
        super::cancel_new_entry();
    }
    if super::rename_target().is_some() || super::tree_ops::active_edit().is_some() {
        super::cancel_rename_tab();
    }
    super::tree_ops::reset_selection();
    state().update(|s| {
        s.tree_view.mode = mode;
        s.tree_view.filtered_folds.clear();
        super::project::reveal_active_ancestors(s);
        changed(s);
    });
    load_expanded();
}

pub(crate) fn compact() -> bool {
    state().with(|s| s.tree_view.compact)
}

pub(crate) fn toggle_compact() {
    state().update(|s| {
        s.tree_view.compact = !s.tree_view.compact;
        changed(s);
    });
    load_expanded();
}

pub(crate) fn show_excluded() -> bool {
    state().with(|s| s.tree_view.excluded)
}

pub(crate) fn toggle_excluded() {
    state().update(|s| {
        s.tree_view.excluded = !s.tree_view.excluded;
        changed(s);
    });
    load_expanded();
}

pub(crate) fn follow() -> bool {
    state().with(|s| !s.tree_view.detached)
}

pub(crate) fn toggle_follow() {
    state().update(|s| {
        s.tree_view.detached = !s.tree_view.detached;
        super::project::reveal_active_ancestors(s);
    });
}

pub(super) fn changed(s: &mut IdeState) {
    s.tree_view.revision = s.tree_view.revision.wrapping_add(1);
}

fn diagnostic_paths(s: &IdeState, errors: bool) -> HashSet<PathBuf> {
    let report = super::inspection::report().with(|r| r.items.clone());
    let linter = super::inspection::linter::results().with(|r| r.items.clone());
    s.native_diagnostics
        .iter()
        .chain(&s.diagnostics)
        .chain(&s.groups.other_diagnostics)
        .chain(report.iter().chain(&linter).flat_map(|r| r.iter()))
        .filter(|d| !errors || d.severity == open_deveco_core::DiagnosticSeverity::Error)
        .map(|d| s.project.root.join(&d.file))
        .collect()
}

pub(crate) fn error_paths() -> HashSet<PathBuf> {
    state().with(|s| {
        let mut paths = HashSet::new();
        for path in diagnostic_paths(s, true) {
            for ancestor in path.ancestors() {
                if !paths.insert(ancestor.to_path_buf()) {
                    break;
                }
            }
        }
        paths
    })
}

/// Observe membership separately from the projection. Caret motion, edits and
/// unrelated tool windows must not clone or walk the workspace tree.
pub(crate) fn revision() -> impl Clone + PartialEq {
    state().with(|s| {
        (
            s.tree_view.revision,
            s.tree_nodes.len(),
            s.collapsed_dirs.len(),
            nsh_core::element::locale(),
            (s.tree_view.mode == Mode::OpenFiles).then(|| s.open_tabs.clone()),
            (s.tree_view.mode == Mode::Problems).then(|| diagnostic_paths(s, false)),
        )
    })
}

// All scanner IDs are relative. Reserve the leading slash for virtual groups.
pub(crate) fn external(id: &str) -> bool {
    id.starts_with('/')
        || id
            .split('/')
            .any(|part| part.eq_ignore_ascii_case("oh_modules"))
}

fn library<'a>(s: &'a IdeState, id: &'a str) -> Option<(&'a Path, &'a str)> {
    let tail = id.strip_prefix(LIBRARIES)?.strip_prefix('/')?;
    let (slot, relative) = tail.split_once('/').unwrap_or((tail, ""));
    let item = s.tree_view.libraries.get(slot.parse::<usize>().ok()?)?;
    Some((&item.root, relative))
}

pub(crate) fn path(id: &str) -> Option<PathBuf> {
    if id.starts_with('/') {
        return state().with(|s| library(s, id).map(|(root, rel)| root.join(rel)));
    }
    super::project::tree_target(id).map(|(root, rel)| root.join(rel))
}

pub(super) fn readonly(s: &IdeState, path: &Path) -> bool {
    path.iter()
        .any(|name| name.eq_ignore_ascii_case("oh_modules"))
        || [
            s.toolchain.sdk_path.as_deref(),
            s.toolchain.ndk_path.as_deref(),
        ]
        .into_iter()
        .flatten()
        .filter(|root| !root.trim().is_empty())
        .any(|root| path.starts_with(root))
        || s.tree_view.extra_files.get(path) == Some(&true)
        || s.tree_view
            .libraries
            .iter()
            .any(|lib| path.starts_with(&lib.root))
}

// Go to Definition can open an SDK declaration before the corresponding
// external library node has ever been expanded. Keep it through rescans.
pub(super) fn register_extra_file(s: &mut IdeState, path: &Path) {
    let external = if s.folders.is_empty() {
        !path.starts_with(&s.project.root)
    } else {
        !s.folders.iter().any(|root| path.starts_with(root))
    };
    let locked = external || readonly(s, path);
    s.tree_view.extra_files.insert(path.to_owned(), locked);
}

pub(super) fn renamed_file(s: &mut IdeState, old: &Path, new: &Path) {
    for lines in &mut s.groups.last_lines {
        if let Some(line) = lines.remove(old) {
            lines.insert(new.to_owned(), line);
        }
    }
    if let Some(locked) = s.tree_view.extra_files.remove(old) {
        s.tree_view.extra_files.insert(new.to_owned(), locked);
    }
}

pub(super) fn supplemental(s: &IdeState, path: &Path) -> bool {
    s.tree_view.extra_files.contains_key(path)
}

fn filtered(s: &IdeState) -> bool {
    matches!(s.tree_view.mode, Mode::OpenFiles | Mode::Problems)
}

pub(super) fn collapsed(s: &IdeState, id: &SharedString) -> bool {
    if filtered(s) {
        s.tree_view.filtered_folds.contains(id)
    } else if id.starts_with(LIBRARIES) {
        !s.tree_view.expanded_extra.contains(id)
    } else {
        s.collapsed_dirs.contains(id)
    }
}

pub(super) fn toggle(id: SharedString) {
    let opened = state().with_untracked(|s| collapsed(s, &id));
    state().update(|s| {
        let folds = if filtered(s) {
            &mut s.tree_view.filtered_folds
        } else if id.starts_with(LIBRARIES) {
            &mut s.tree_view.expanded_extra
        } else {
            &mut s.collapsed_dirs
        };
        if !folds.remove(&id) {
            folds.insert(id);
        }
        changed(s);
    });
    if opened {
        load_expanded();
    }
}

pub(super) fn fold_all(collapse: bool) {
    state().update(|s| {
        let dirs = collapse.then(|| {
            project(s, true)
                .into_iter()
                .filter(|n| n.is_dir)
                .map(|n| n.id)
        });
        if filtered(s) {
            s.tree_view.filtered_folds = dirs.into_iter().flatten().collect();
        } else if let Some(ids) = dirs {
            s.tree_view.expanded_extra.clear();
            s.collapsed_dirs
                .extend(ids.filter(|id| !id.starts_with(LIBRARIES)));
        } else {
            // Do not recursively enumerate SDK headers on Expand All.
            s.collapsed_dirs.clear();
        }
        if collapse {
            s.status_message = StatusText::Key("status.collapsed_all");
        }
        changed(s);
    });
    if !collapse {
        load_expanded();
    }
}

pub(super) fn reveal_active(s: &mut IdeState) {
    if !s.tree_view.detached
        && let Some(idx) = s.active_file_index
    {
        reveal(s, idx, false);
    }
}

pub(super) fn reveal(s: &mut IdeState, index: usize, manual: bool) {
    let Some(file) = s.files.get(index) else {
        return;
    };
    // Logical views can merge test roots into the main source directory or
    // put manifests under a virtual configuration group. Follow displayed
    // parents rather than guessing their positions from the disk path.
    if manual || s.tree_view.mode == Mode::Ohos {
        let rows = project(s, true);
        if let Some(mut pos) = rows.iter().position(|n| n.file_index == Some(index)) {
            let mut dirty = false;
            while let Some(parent) = rows[pos].parent_id.as_ref() {
                if filtered(s) {
                    dirty |= s.tree_view.filtered_folds.remove(parent);
                } else if parent.starts_with(LIBRARIES) {
                    dirty |= s.tree_view.expanded_extra.insert(parent.clone());
                } else {
                    dirty |= s.collapsed_dirs.remove(parent);
                }
                let Some(next) = rows[..pos].iter().rposition(|n| &n.id == parent) else {
                    break;
                };
                pos = next;
            }
            if dirty {
                changed(s);
            }
            return;
        }
        if !manual {
            return;
        }

        s.tree_view.mode = Mode::Project;
        if supplemental(s, &file.full_path) && !readonly(s, &file.full_path) {
            s.tree_view.excluded = true;
        }
        changed(s);
    }
    let mut dirty = false;
    let row = s
        .tree_nodes
        .iter()
        .chain(s.tree_view.extra.values().flatten())
        .find(|n| n.file_index == Some(index));
    if let Some(row) = row {
        let mut current = row.id.as_str();
        while let Some((parent, _)) = current.rsplit_once('/') {
            if parent.is_empty() {
                break;
            }
            let id = SharedString::from(parent.to_owned());
            dirty |= s.collapsed_dirs.remove(&id);
            dirty |= s.tree_view.filtered_folds.remove(&id);
            if parent.starts_with(LIBRARIES) {
                dirty |= s.tree_view.expanded_extra.insert(id);
            }
            current = parent;
        }
        dirty |= s.collapsed_dirs.remove(&SharedString::default());
        dirty |= s.tree_view.filtered_folds.remove(&SharedString::default());
    }
    if dirty {
        changed(s);
    }
}

// Grouping by parent lets the physical and logical views share subtrees without
// changing the scanner order used by search, breadcrumbs and code navigation.
type Children = HashMap<SharedString, Vec<Node>>;

fn group(id: impl Into<SharedString>, name: impl Into<SharedString>) -> Node {
    Node {
        root_path: None,
        id: id.into(),
        name: name.into(),
        parent_id: None,
        depth: 0,
        is_dir: true,
        file_index: None,
        language: None,
    }
}

fn configuration(
    id: SharedString,
    mut entries: Vec<Node>,
    children: &mut Children,
) -> Option<Node> {
    if entries.is_empty() {
        return None;
    }
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    let folder = group(id, nsh_core::t!("explorer.configuration"));
    children.insert(folder.id.clone(), entries);
    Some(folder)
}

fn settings(node: &Node) -> bool {
    !node.is_dir
        && matches!(
            node.name.as_str(),
            "build-profile.json5"
                | "hvigor-config.json5"
                | "hvigorfile.ts"
                | "hvigorfile.js"
                | "oh-package.json5"
                | "module.json5"
                | "config.json"
        )
}

fn module_children(module: &Node, children: &mut Children) -> Vec<Node> {
    let mut entries = children.remove(&module.id).unwrap_or_default();
    entries.retain(settings);
    let mut dirs = Vec::new();
    let mut tests = Vec::new();
    for target in ["main", "ohosTest", "test"] {
        let source = SharedString::from(format!("{}/src/{target}", module.id));
        for mut row in children.remove(&source).unwrap_or_default() {
            if settings(&row) {
                if target != "main" {
                    row.name = format!("{} ({target})", row.name).into();
                }
                entries.push(row);
            } else if row.is_dir {
                if target == "main" {
                    dirs.push(row);
                } else {
                    tests.push((target, row));
                }
            }
        }
    }
    for (target, mut row) in tests {
        if let Some(main) = dirs.iter().find(|d| d.name == row.name) {
            let mut nested = children.remove(&row.id).unwrap_or_default();
            for entry in &mut nested {
                entry.name = format!("{} ({target})", entry.name).into();
            }
            children.entry(main.id.clone()).or_default().extend(nested);
        } else {
            row.name = format!("{} ({target})", row.name).into();
            dirs.push(row);
        }
    }
    dirs.extend(configuration(
        format!("{CONFIG}/{}", module.id).into(),
        entries,
        children,
    ));
    dirs.sort_by_key(|row| match row.name.as_str() {
        "ets" | "js" => 0,
        "cpp" => 1,
        _ if row.id.starts_with(CONFIG) => 2,
        "resources" => 3,
        _ => 4,
    });
    dirs
}

fn ohos(s: &IdeState, roots: &mut Vec<Node>, children: &mut Children) {
    if s.project.modules.is_empty() || roots.is_empty() {
        return;
    }
    let root = &roots[0].id;
    let scoped = |relative: &str| -> SharedString {
        if root.is_empty() {
            relative.to_owned().into()
        } else {
            format!("{root}/{relative}").into()
        }
    };
    let modules: HashMap<_, _> = s
        .project
        .modules
        .iter()
        .filter_map(|m| {
            let rel = m.root.strip_prefix(&s.project.root).ok()?;
            Some((
                scoped(&rel.to_string_lossy().replace('\\', "/")),
                m.name.as_str(),
            ))
        })
        .collect();
    let mut result = Vec::new();
    let top = children.get(root).cloned().unwrap_or_default();
    result.extend(
        top.iter()
            .filter(|n| n.name.as_str() == "AppScope")
            .cloned(),
    );
    for mut row in s
        .tree_nodes
        .iter()
        .filter(|n| n.is_dir && modules.contains_key(&n.id))
        .cloned()
    {
        row.name = modules[&row.id].to_owned().into();
        let groups = module_children(&row, children);
        children.insert(row.id.clone(), groups);
        result.push(row);
    }
    if result.is_empty() {
        return;
    }
    let mut entries: Vec<_> = top.into_iter().filter(settings).collect();
    if let Some(hvigor) = children.get(&scoped("hvigor")) {
        entries.extend(hvigor.iter().filter(|n| settings(n)).cloned());
    }
    result.extend(configuration(CONFIG.into(), entries, children));
    roots.splice(..1, result);
}

pub(super) fn project(s: &IdeState, all: bool) -> Vec<Node> {
    let view = &s.tree_view;
    let mut children = Children::new();
    let mut roots = Vec::new();
    let physical = !all && !view.compact && matches!(view.mode, Mode::Project | Mode::ProjectFiles);
    let mut hidden_below = None;
    for node in &s.tree_nodes {
        if physical {
            if hidden_below.is_some_and(|depth| node.depth > depth) {
                continue;
            }
            hidden_below = (node.is_dir && collapsed(s, &node.id)).then_some(node.depth);
        }
        if let Some(parent) = &node.parent_id {
            children
                .entry(parent.clone())
                .or_default()
                .push(node.clone());
        } else {
            roots.push(node.clone());
        }
    }
    for (parent, extra) in &view.extra {
        if extra.is_empty() || !(view.excluded || parent.starts_with(LIBRARIES) || filtered(s)) {
            continue;
        }
        let rows = children.entry(parent.clone()).or_default();
        rows.extend(extra.iter().cloned());
        rows.sort_by_cached_key(|n| (!n.is_dir, n.name.to_lowercase()));
    }
    if view.mode == Mode::Ohos {
        ohos(s, &mut roots, &mut children);
    }
    if !view.libraries.is_empty() && !matches!(view.mode, Mode::ProjectFiles | Mode::Ohos) {
        roots.push(group(
            LIBRARIES,
            nsh_core::t!("explorer.external_libraries").to_string(),
        ));
        let libs = view
            .libraries
            .iter()
            .enumerate()
            .map(|(i, lib)| group(format!("{LIBRARIES}/{i}"), lib.name.clone()))
            .collect();
        children.insert(LIBRARIES.into(), libs);
    }
    if filtered(s) {
        let problems = (view.mode == Mode::Problems).then(|| diagnostic_paths(s, false));
        let open: HashSet<_> = s.open_tabs.iter().copied().collect();
        // A package can also be shown under an excluded oh_modules folder.
        // In filtered views, show each editor only once, under its library.
        let aliases: HashSet<_> = view
            .extra
            .iter()
            .filter(|(id, _)| id.starts_with(LIBRARIES))
            .flat_map(|(_, rows)| rows.iter().filter_map(|n| n.file_index))
            .collect();
        let mut keep = HashSet::new();
        for node in children.values().flatten() {
            if let Some(index) = node.file_index
                && (node.id.starts_with(LIBRARIES) || !aliases.contains(&index))
                && problems.as_ref().map_or_else(
                    || open.contains(&index),
                    |paths| {
                        s.files
                            .get(index)
                            .is_some_and(|f| paths.contains(&f.full_path))
                    },
                )
            {
                let mut id = node.id.as_str();
                loop {
                    if !keep.insert(id.to_owned()) {
                        break;
                    }
                    let Some((parent, _)) = id.rsplit_once('/') else {
                        break;
                    };
                    // "/libraries" is a virtual root, not a child of the
                    // physical root whose single-project ID is empty.
                    if parent.is_empty() {
                        break;
                    }
                    id = parent;
                }
                if !node.id.starts_with('/') && s.folders.len() <= 1 {
                    keep.insert(String::new());
                }
            }
        }
        roots.retain(|n| keep.contains(n.id.as_str()));
        for rows in children.values_mut() {
            rows.retain(|n| keep.contains(n.id.as_str()));
        }
    }
    let mut output = Vec::new();
    let mut pending: Vec<_> = roots
        .into_iter()
        .rev()
        .map(|node| (node, None, 0))
        .collect();
    while let Some((mut row, parent, depth)) = pending.pop() {
        let mut nested = children.remove(&row.id).unwrap_or_default();
        if view.compact && depth > 0 && !external(&row.id) {
            while nested.len() == 1 && nested[0].is_dir && !external(&nested[0].id) {
                let mut child = nested.pop().unwrap();
                child.name = format!("{}/{}", row.name, child.name).into();
                row = child;
                nested = children.remove(&row.id).unwrap_or_default();
            }
        }
        row.depth = depth;
        row.parent_id = parent;
        if all || !collapsed(s, &row.id) {
            pending.extend(
                nested
                    .into_iter()
                    .rev()
                    .map(|child| (child, Some(row.id.clone()), depth + 1)),
            );
        }
        output.push(row);
    }
    output
}

pub(super) fn invalidate(s: &mut IdeState, reset: bool) {
    if reset {
        s.tree_view = ViewState {
            revision: s.tree_view.revision,
            generation: s.tree_view.generation,
            ..Default::default()
        };
    } else {
        s.tree_view.extra.clear();
        s.tree_view.extra_files.retain(|p, _| {
            s.open_tabs
                .iter()
                .any(|&i| s.files.get(i).is_some_and(|f| &f.full_path == p))
        });
    }
    changed(s);
}

pub(super) fn refresh_libraries() {
    if state()
        .with_untracked(|s| s.screen != super::AppScreen::Workspace || s.tree_nodes.is_empty())
    {
        return;
    }
    // Library IDs contain the index in this roots snapshot. Ignore obsolete
    // directory listings after moving between projects or switching SDKs.
    state().update(|s| {
        s.tree_view.generation = s.tree_view.generation.wrapping_add(1);
        s.tree_view.discovering = true;
        s.tree_view.extra.clear();
        changed(s);
    });
    let project = app_services().project;
    let (generation, root, tools) = state().with_untracked(|s| {
        (
            s.tree_view.generation,
            s.project.root.clone(),
            s.toolchain.clone(),
        )
    });
    crate::plugins::background_task(
        move |_| {
            project
                .external_library_roots(&root, &tools)
                .map_err(|e| e.to_string())
        },
        move |result| {
            if state().with_untracked(|s| s.tree_view.generation != generation) {
                return;
            }
            state().update(|s| {
                s.tree_view.discovering = false;
                match result {
                    Ok(libraries) => {
                        if libraries != s.tree_view.libraries {
                            s.tree_view.expanded_extra.clear();
                            s.tree_view.libraries = libraries;
                            changed(s);
                        }
                    }
                    Err(e) => s.status_message = StatusText::Custom(e.into()),
                }
            });
            load_expanded();
        },
    );
}

struct Directory {
    id: String,
    root: PathBuf,
    relative: PathBuf,
    library: bool,
}

fn directory(s: &IdeState, id: &str) -> Option<Directory> {
    if id.starts_with('/') {
        let (root, rel) = library(s, id)?;
        return Some(Directory {
            id: id.into(),
            root: root.into(),
            relative: rel.into(),
            library: true,
        });
    }
    let (root, rel) = if s.folders.len() > 1 {
        let (slot, rel) = id.split_once('/').unwrap_or((id, ""));
        (s.folders.get(slot.parse::<usize>().ok()?)?, rel)
    } else {
        (&s.project.root, id)
    };
    let mut root = root.clone();
    let mut parts = Path::new(rel).iter();
    let library = external(id);
    if library {
        for part in parts.by_ref() {
            root.push(part);
            if part.eq_ignore_ascii_case("oh_modules") {
                break;
            }
        }
    }
    let relative = parts.as_path().to_owned();
    Some(Directory {
        id: id.into(),
        root,
        relative,
        library,
    })
}

fn load_expanded() {
    let (generation, dirs) = state().with_untracked(|s| {
        let view = &s.tree_view;
        if view.discovering {
            return (view.generation, Vec::new());
        }
        let mut dirs: Vec<_> = view
            .expanded_extra
            .iter()
            .filter(|id| !view.extra.contains_key(*id))
            .filter_map(|id| directory(s, id))
            .collect();
        if view.excluded && !filtered(s) {
            dirs.extend(
                project(s, false)
                    .into_iter()
                    .filter(|n| {
                        n.is_dir
                            && !n.id.starts_with('/')
                            && !collapsed(s, &n.id)
                            && !view.extra.contains_key(&n.id)
                    })
                    .filter_map(|n| directory(s, &n.id)),
            );
        }
        (view.generation, dirs)
    });
    if dirs.is_empty() {
        return;
    }
    let service = app_services().project;
    state().update(|s| {
        for dir in &dirs {
            s.tree_view.extra.insert(dir.id.clone().into(), Vec::new());
        }
    });
    crate::plugins::background_task(
        move |_| {
            Ok(dirs
                .into_iter()
                .map(|dir| {
                    let items = if dir.library {
                        service.list_library_children(&dir.root, &dir.relative)
                    } else {
                        service.list_project_children(&dir.root, &dir.relative, true)
                    };
                    (dir.id, items.map_err(|e| e.to_string()))
                })
                .collect::<Vec<_>>())
        },
        move |result| {
            if state().with_untracked(|s| s.tree_view.generation != generation) {
                return;
            }
            let rows = match result {
                Ok(rows) => rows,
                Err(e) => {
                    super::set_status_custom(e);
                    return;
                }
            };
            state().update(|s| {
                let mut by_path: HashMap<_, _> = s
                    .files
                    .iter()
                    .enumerate()
                    .map(|(idx, f)| (f.full_path.clone(), idx))
                    .collect();
                let physical: HashSet<_> = s.tree_nodes.iter().map(|n| n.id.clone()).collect();
                for (id, result) in rows {
                    let id = SharedString::from(id);
                    match result {
                        Ok(items) => {
                            let nodes = append(s, &id, items, &physical, &mut by_path);
                            s.tree_view.extra.insert(id, nodes);
                        }
                        Err(e) => {
                            s.status_message = StatusText::Custom(e.into());
                            s.tree_view.extra.remove(&id);
                        }
                    }
                }
                changed(s);
            });
        },
    );
}

fn append(
    s: &mut IdeState,
    parent: &SharedString,
    items: Vec<ProjectTreeItem>,
    physical: &HashSet<SharedString>,
    by_path: &mut HashMap<PathBuf, usize>,
) -> Vec<Node> {
    let Some(dir) = directory(s, parent) else {
        return Vec::new();
    };
    let mut nodes = Vec::new();
    for item in items {
        let id: SharedString = if parent.is_empty() {
            item.name.clone().into()
        } else {
            format!("{parent}/{}", item.name).into()
        };
        if physical.contains(&id) {
            continue;
        }
        let mut node = group(id, item.name);
        node.parent_id = Some(parent.clone());
        if item.is_dir {
            if !parent.starts_with(LIBRARIES) {
                s.collapsed_dirs.insert(node.id.clone());
            }
        } else {
            let full_path = dir.root.join(&item.relative_path);
            let idx = *by_path.entry(full_path.clone()).or_insert_with(|| {
                let language = super::editor::language_for_prefs(&full_path, &s.preferences);
                let path = full_path
                    .strip_prefix(&s.project.root)
                    .unwrap_or(&full_path)
                    .to_string_lossy()
                    .replace('\\', "/")
                    .into();
                s.tree_view
                    .extra_files
                    .insert(full_path.clone(), dir.library);
                let index = s.files.len();
                s.files.push(FileEntry {
                    full_path,
                    path,
                    display_name: node.name.clone(),
                    language,
                    content: None,
                    dirty: false,
                    pinned: false,
                });
                index
            });
            let lang = s.files[idx].language;
            node.file_index = Some(idx);
            node.language = (lang != LanguageId::PlainText).then_some(lang);
            node.is_dir = false;
        }
        nodes.push(node);
    }
    nodes
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_deveco_core::{Diagnostic, DiagnosticSeverity, ModuleInfo, ModuleKind};

    fn item(relative: &str, is_dir: bool) -> ProjectTreeItem {
        ProjectTreeItem {
            name: relative.rsplit('/').next().unwrap().into(),
            relative_path: relative.into(),
            parent_relative_path: relative.rsplit_once('/').map(|(dir, _)| dir.into()),
            depth: relative.matches('/').count(),
            is_dir,
            language: None,
        }
    }

    fn sample() -> IdeState {
        let mut s = IdeState::default();
        s.project.root = "/Project".into();
        s.project.modules = vec![ModuleInfo {
            name: "entry".into(),
            kind: ModuleKind::Entry,
            root: s.project.root.join("entries/sample"),
            targets: Vec::new(),
            abilities: Vec::new(),
            device_types: Vec::new(),
        }];
        let items = [
            "AppScope/",
            "AppScope/app.json5",
            "entries/",
            "entries/sample/",
            "entries/sample/src/",
            "entries/sample/src/main/",
            "entries/sample/src/main/ets/",
            "entries/sample/src/main/ets/pages/",
            "entries/sample/src/main/ets/pages/Index.ets",
            "entries/sample/src/main/cpp/",
            "entries/sample/src/main/resources/",
            "entries/sample/src/main/resources/base/",
            "entries/sample/src/main/resources/base/media/",
            "entries/sample/src/main/module.json5",
            "entries/sample/src/ohosTest/",
            "entries/sample/src/ohosTest/ets/",
            "entries/sample/src/ohosTest/ets/test/",
            "entries/sample/src/ohosTest/ets/test/Foo.ets",
            "entries/sample/src/ohosTest/module.json5",
            "entries/sample/build-profile.json5",
            "hvigor/",
            "hvigor/hvigor-config.json5",
            "README.md",
            "oh-package.json5",
        ]
        .into_iter()
        .map(|name| item(name.trim_end_matches('/'), name.ends_with('/')))
        .collect();
        let (mut nodes, files, _) =
            super::super::project::build_tree_and_files(&s.project.root, items, &s.preferences);
        for node in &mut nodes {
            node.depth += 1;
            node.parent_id.get_or_insert_with(Default::default);
        }
        nodes.insert(0, group("", "Project"));
        s.files = files;
        s.tree_nodes = nodes;
        s
    }
    fn labels(rows: &[Node], parent: Option<&str>) -> Vec<String> {
        rows.iter()
            .filter(|r| r.parent_id.as_deref() == parent)
            .map(|r| r.name.to_string())
            .collect()
    }

    #[component]
    fn LogicalGroups() -> impl IntoElement {
        crate::i18n::init_i18n(crate::LanguageOption::En);
        let mut s = sample();
        s.tree_view.libraries.push(ExternalLibraryRoot {
            name: "SDK".into(),
            root: "/Sdk".into(),
        });
        s.tree_view.mode = Mode::Ohos;
        let rows = project(&s, false);
        assert_eq!(labels(&rows, None), ["AppScope", "entry", "configuration"]);
        assert_eq!(
            labels(&rows, Some("entries/sample")),
            ["ets", "cpp", "configuration", "resources"]
        );
        assert_eq!(
            labels(&rows, Some("/configuration/entries/sample")),
            [
                "build-profile.json5",
                "module.json5",
                "module.json5 (ohosTest)"
            ]
        );
        assert_eq!(
            labels(&rows, Some(CONFIG)),
            ["hvigor-config.json5", "oh-package.json5"]
        );
        assert_eq!(
            labels(&rows, Some("entries/sample/src/main/ets")),
            ["pages", "test (ohosTest)"]
        );
        let test = rows.iter().find(|n| n.name == "Foo.ets").unwrap();
        let index = test.file_index.unwrap();
        assert_eq!(s.files[index].path, test.id);
        s.collapsed_dirs
            .insert("entries/sample/src/main/ets".into());
        s.active_file_index = Some(index);
        s.tree_view.detached = true;
        reveal_active(&mut s);
        assert!(!project(&s, false).contains(test));
        reveal(&mut s, index, true);
        assert!(project(&s, false).contains(test));
        view()
            .flex_col()
            .child(text(move || {
                labels(&project(&s, false), Some("entries/sample")).join(" / ")
            }))
            .child(
                nsh_base::button()
                    .on_press(|| crate::i18n::apply_locale(crate::LanguageOption::ZhCn))
                    .child(text("中文")),
            )
    }

    #[test]
    fn ohos_groups_manifest_and_tests_without_changing_file_ids() -> Result<(), String> {
        let cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<LogicalGroups>());
        let mut app = nsh_testing::Headless::start(cfg).unwrap();
        app.wait_for("ets / cpp / configuration / resources")?;
        app.press("中文")?;
        app.wait_for("ets / cpp / 配置 / resources")
    }

    #[test]
    fn open_files_retains_ancestors_and_compaction_targets_the_deepest_directory() {
        let mut s = sample();
        s.tree_view.mode = Mode::OpenFiles;
        s.open_tabs.push(
            s.files
                .iter()
                .position(|f| f.display_name == "Index.ets")
                .unwrap(),
        );
        s.collapsed_dirs.insert("entries".into());
        let rows = project(&s, false);
        assert_eq!(rows.iter().filter(|r| !r.is_dir).count(), 1);
        assert_eq!(rows.last().unwrap().depth, 7);
        s.tree_view.compact = true;
        let rows = project(&s, false);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[1].id, "entries/sample/src/main/ets/pages");
        assert_eq!(rows[2].parent_id.as_ref(), Some(&rows[1].id));
        s.tree_view.mode = Mode::ProjectFiles;
        assert!(project(&s, false).iter().any(|n| n.name == "README.md"));
    }

    #[test]
    fn sdk_and_ohpm_rows_share_file_indices_and_remain_read_only() {
        let mut s = sample();
        s.tree_view.excluded = true;
        s.tree_view.libraries = vec![
            ExternalLibraryRoot {
                name: "oh_modules".into(),
                root: s.project.root.join("oh_modules"),
            },
            ExternalLibraryRoot {
                name: "SDK".into(),
                root: "/Sdk/ets".into(),
            },
        ];
        let mut index = HashMap::new();
        let mut add = |id: &str, rel: &str| {
            append(
                &mut s,
                &id.to_owned().into(),
                vec![item(rel, false)],
                &HashSet::new(),
                &mut index,
            )
            .remove(0)
        };
        let package = add("/libraries/0/pkg", "pkg/index.ets");
        let mirror = add("oh_modules/pkg", "pkg/index.ets");
        let sdk = add("/libraries/1/api", "api/Test.d.ets");
        assert_eq!(package.file_index, mirror.file_index);
        assert!(external(&package.id) && external(&mirror.id));
        assert!(external("entry/OH_MODULES/lib/index.ets"));
        assert!(!external("entry/oh_modules_old/index.ets"));
        assert!(readonly(&s, &s.files[sdk.file_index.unwrap()].full_path));
        assert!(readonly(&s, &s.files[mirror.file_index.unwrap()].full_path));
        assert!(!readonly(
            &s,
            &s.project
                .root
                .join("entries/sample/src/main/ets/pages/Index.ets")
        ));
        assert!(collapsed(&s, &LIBRARIES.into()));
        s.join_group(sdk.file_index.unwrap(), true);
        let declaration = s.files[sdk.file_index.unwrap()].full_path.clone();
        invalidate(&mut s, false);
        assert!(supplemental(&s, &declaration));
        assert!(!supplemental(
            &s,
            &s.files[mirror.file_index.unwrap()].full_path
        ));
        let mut extra = directory(&s, "/libraries/1/api").unwrap();
        assert_eq!(extra.root, Path::new("/Sdk/ets"));
        assert_eq!(extra.relative, Path::new("api"));
        extra = directory(&s, "oh_modules/pkg").unwrap();
        assert_eq!(extra.root, s.project.root.join("oh_modules"));
        assert_eq!(extra.relative, Path::new("pkg"));
        s.tree_view.libraries.clear();
        assert!(readonly(&s, &declaration));
    }

    #[component]
    fn Explorer() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        let mut s = sample();
        s.screen = crate::store::AppScreen::Workspace;
        s.tree_view.mode = Mode::Ohos;
        s.tree_view.compact = true;
        state().set(s);
        view()
            .size_full()
            .flex_col()
            .child(crate::controls::text_field().test_id("before-tree"))
            .child(crate::panels::search::window())
            .child(
                view()
                    .flex_1()
                    .min_h(px(0.))
                    .child(crate::panels::project_tree::left_explorer_panel()),
            )
            .child(crate::controls::floating_context_menu_layer())
    }

    fn start_explorer() -> nsh_testing::Headless {
        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Explorer>());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.environment.idiom = nsh_core::platform::Idiom::Desktop;
        cfg.viewport = nsh_engine::Size::new(px(850.), px(880.));
        nsh_testing::Headless::start(cfg).unwrap()
    }

    #[test]
    fn logical_tree_targets_physical_manifest_directories_and_ignores_virtual_context_clicks()
    -> Result<(), String> {
        let mut app = start_explorer();
        let timeout = std::time::Duration::from_secs(1);
        let group = "id:project-node:/configuration/entries/sample";
        let file = "id:project-node:entries/sample/src/main/module.json5";
        let directory = Path::new("/Project").join("entries/sample/src/main");
        app.wait_for(group)?;
        app.right_click(group)?;
        assert!(app.screen().selected(group)?);
        assert_eq!(app.screen().count("role:menu")?, 0);
        app.right_click("id:project-node:entries/sample/src/main/resources/base/media")?;
        app.wait_for("Layered Icon Wizard")?;
        app.wait_for("Convert to WebP…")?;
        app.wait_for("Convert to PNG…")?;
        app.press_key("escape")?;
        app.wait_for_gone("Layered Icon Wizard", timeout)?;

        app.press(file)?;
        app.press("label:New File or Folder")?;
        app.press("New Directory")?;
        app.wait_for(&format!("Directory: {}", directory.display()))?;
        app.press_key("escape")?;
        app.wait_for_gone("id:tree-edit", timeout)?;

        app.right_click(file)?;
        app.wait_for("New")?;
        app.hover("New")?;
        app.wait_for("New File...")?;
        app.press("New File...")?;
        app.wait_for_gone("New File...", timeout)?;
        app.wait_for("id:tree-edit")
            .map_err(|e| format!("New File: {e}"))?;
        app.wait_for(&format!("Directory: {}", directory.display()))?;
        app.press_key("escape")?;
        app.wait_for_gone("id:tree-edit", timeout)?;

        // Pasting into the same directory must start Duplicate without a
        // disk operation, even though the row appears under configuration.
        app.right_click(file)?;
        app.press("text:Copy")?;
        app.wait_for_gone("text:Copy", timeout)?;
        app.right_click(file)?;
        app.press("text:Paste")?;
        app.wait_for("id:tree-edit")
            .map_err(|e| format!("Duplicate: {e}"))?;
        assert_eq!(
            app.screen().input_text("id:tree-edit")?,
            Some("module copy.json5")
        );
        app.press_key("escape")?;
        app.wait_for_gone("id:tree-edit", timeout)?;
        app.right_click(file)?;
        app.press("Find in Files…")?;
        app.wait_for("id:search.directory")?;
        app.wait_for(&directory.display().to_string())
    }

    #[test]
    fn hidden_parents_still_show_new_entry_and_invalid_rename_exits_on_blur() -> Result<(), String>
    {
        let mut app = start_explorer();
        let timeout = std::time::Duration::from_secs(1);
        app.wait_for("label:New File or Folder")?;
        app.press("label:New File or Folder")?;
        app.press("New Directory")?;
        app.wait_for("label:e.g. components")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:tree-edit", timeout)?;

        app.right_click("id:project-node:entries/sample/src/main/module.json5")?;
        app.press("Rename...")?;
        app.wait_for("label:Enter new file name")?;
        app.clear("id:tree-edit")?;
        app.type_text("id:tree-edit", "bad/name")?;
        app.submit("id:tree-edit")?;
        app.wait_for("Names cannot contain path separators")?;
        app.type_text("id:before-tree", "x")?;
        app.wait_for_gone("id:tree-edit", timeout)?;

        for (mode, empty) in [
            ("Open Files", "No open files"),
            ("Problems", "No problems found"),
        ] {
            app.type_text("id:before-tree", "x")?;
            app.press_key("tab")?;
            app.press_key("space")?;
            app.wait_for("role:menuitemradio[Open Files]")?;
            app.press(mode)?;
            app.wait_for(empty)?;
            if mode == "Open Files" {
                app.right_click("id:project-tree-scroll")?;
                app.press("New Directory...")?;
            } else {
                app.press("label:New File or Folder")?;
                app.press("New File")?;
            }
            app.wait_for("id:tree-edit")?;
            app.type_text("id:tree-edit", "../bad")?;
            app.wait_for("Names cannot contain path separators")?;
            app.type_text("id:before-tree", "x")?;
            app.wait_for_gone("id:tree-edit", timeout)?;
            app.wait_for(empty)?;
        }
        Ok(())
    }

    #[component]
    fn LibraryFilter() -> impl IntoElement {
        crate::i18n::init_i18n(crate::LanguageOption::En);
        let mut s = sample();
        s.tree_view.libraries.push(ExternalLibraryRoot {
            name: "SDK".into(),
            root: "/Sdk".into(),
        });
        let key = SharedString::from("/libraries/0");
        let rows = append(
            &mut s,
            &key,
            vec![item("Test.d.ets", false)],
            &HashSet::new(),
            &mut HashMap::new(),
        );
        s.open_tabs.push(rows[0].file_index.unwrap());
        s.tree_view.extra.insert(key, rows);
        s.diagnostics.push(Diagnostic {
            file: "/Sdk/Test.d.ets".into(),
            severity: DiagnosticSeverity::Warning,
            line: 1,
            column: 1,
            code: None,
            message: String::new(),
            range: None,
        });
        for mode in [Mode::OpenFiles, Mode::Problems] {
            s.tree_view.mode = mode;
            let rows = project(&s, false);
            assert_eq!(labels(&rows, None), ["External Libraries"]);
            assert_eq!(rows.last().unwrap().name, "Test.d.ets");
        }
        text("Filtered libraries")
    }

    #[test]
    fn external_files_and_problems_do_not_leave_an_empty_project_root() -> Result<(), String> {
        let cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<LibraryFilter>());
        nsh_testing::Headless::start(cfg)
            .unwrap()
            .wait_for("Filtered libraries")
    }

    #[component]
    fn ProblemTree() -> impl IntoElement {
        let mut s = sample();
        s.tree_view.mode = Mode::Problems;
        let issue = |file: &str, severity| Diagnostic {
            file: file.into(),
            severity,
            line: 1,
            column: 1,
            code: None,
            message: String::new(),
            range: None,
        };
        s.diagnostics.push(issue(
            "entries/sample/src/main/ets/pages/Index.ets",
            DiagnosticSeverity::Error,
        ));
        s.native_diagnostics
            .push(issue("README.md", DiagnosticSeverity::Warning));
        state().set(s);
        let rows = super::super::visible_tree_nodes();
        assert_eq!(rows.iter().filter(|r| !r.is_dir).count(), 2);
        let errors = error_paths();
        let root = Path::new("/Project");
        assert!(errors.contains(&root.join("entries/sample/src/main")));
        assert!(!errors.contains(&root.join("README.md")));
        text("Tree ready")
    }

    #[test]
    fn problems_keeps_warnings_but_only_errors_mark_ancestors() -> Result<(), String> {
        let config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<ProblemTree>());
        nsh_testing::Headless::start(config)
            .unwrap()
            .wait_for("Tree ready")
    }
}
