//! Projections keep physical row IDs and editor indices intact. Extra directories
//! are listed one level at a time, without adding the SDK to the workspace scan.
use super::{FileEntry, IdeState, ProjectTreeNode as Node, StatusText, app_services, state};
use nsh_core::prelude::*;
use open_deveco_core::{
    ExternalLibraryRoot, IdePreferences, LanguageId, ModuleInfo, ModuleKind, ProjectDirectoryRole,
    ProjectInfo, ProjectTreeItem, TreeSortMode, TreeViewPreferences, plugin::ui::ProviderTreeNode,
};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

const LIBRARIES: &str = "/libraries";
const MODULE_LIBRARIES: &str = "/oh_modules/";
const HVIGOR_SCRIPTS: &str = "/hvigor-scripts";
const SCRATCHES: &str = "/scratches";

#[derive(Clone, Debug, Default)]
pub(crate) struct ModuleLoadDraft {
    pub(crate) loaded: std::collections::BTreeMap<String, bool>,
}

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
    plugin_virtual: HashMap<SharedString, Vec<Node>>,
    plugin_meta: HashMap<SharedString, (String, ProviderTreeNode)>,
    plugin_view: Option<String>,
    plugin_view_provider: String,
    plugin_view_nodes: Vec<ProviderTreeNode>,
}

pub(crate) fn library_roots(s: &IdeState) -> Vec<(String, PathBuf)> {
    s.tree_view
        .libraries
        .iter()
        .map(|library| (library.name.clone(), library.root.clone()))
        .collect()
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
        s.tree_view.plugin_view = None;
        s.tree_view.plugin_view_nodes.clear();
        s.tree_view.filtered_folds.clear();
        super::project::reveal_active_ancestors(s);
        changed(s);
    });
    load_expanded();
}

fn save_prefs(prefs: &IdePreferences) {
    if let Err(error) = app_services().project.save_preferences(prefs) {
        log::warn!("Failed to save tree view preferences: {error}");
    }
}

fn edit_prefs(f: impl FnOnce(&mut TreeViewPreferences)) -> IdePreferences {
    state().update(|s| {
        f(&mut s.preferences.tree_view);
        s.pref_draft.tree_view = s.preferences.tree_view.clone();
        changed(s);
    });
    let prefs = state().with_untracked(|s| s.preferences.clone());
    save_prefs(&prefs);
    prefs
}

pub(crate) fn compact() -> bool {
    state().with(|s| s.tree_view.compact)
}

pub(crate) fn toggle_compact() {
    state().update(|s| {
        s.tree_view.compact = !s.tree_view.compact;
        s.preferences.tree_view.compact = s.tree_view.compact;
        s.pref_draft.tree_view.compact = s.tree_view.compact;
        changed(s);
    });
    let prefs = state().with(|s| s.preferences.clone());
    save_prefs(&prefs);
    load_expanded();
}

pub(crate) fn show_excluded() -> bool {
    state().with(|s| s.tree_view.excluded)
}

pub(crate) fn toggle_excluded() {
    state().update(|s| {
        s.tree_view.excluded = !s.tree_view.excluded;
        s.preferences.tree_view.show_excluded = s.tree_view.excluded;
        s.pref_draft.tree_view.show_excluded = s.tree_view.excluded;
        changed(s);
    });
    let prefs = state().with(|s| s.preferences.clone());
    save_prefs(&prefs);
    load_expanded();
}

pub(crate) fn follow() -> bool {
    state().with(|s| !s.tree_view.detached)
}

pub(crate) fn toggle_follow() {
    state().update(|s| {
        s.tree_view.detached = !s.tree_view.detached;
        s.preferences.tree_view.always_select_opened = !s.tree_view.detached;
        s.pref_draft.tree_view.always_select_opened = !s.tree_view.detached;
        super::project::reveal_active_ancestors(s);
    });
    let prefs = state().with(|s| s.preferences.clone());
    save_prefs(&prefs);
}

pub(crate) fn show_members() -> bool {
    state().with(|s| s.preferences.tree_view.show_members)
}

pub(crate) fn toggle_show_members() {
    edit_prefs(|p| p.show_members = !p.show_members);
    if show_members() {
        super::project::request_tree_members();
    }
}

pub(crate) fn file_nesting() -> bool {
    state().with(|s| s.preferences.tree_view.file_nesting)
}

pub(crate) fn toggle_file_nesting() {
    edit_prefs(|p| p.file_nesting = !p.file_nesting);
}

pub(crate) fn nesting_rule(rule: NestRule) -> bool {
    state().with(|s| match rule {
        NestRule::LockFiles => s.preferences.tree_view.nest_lock_files,
        NestRule::Declarations => s.preferences.tree_view.nest_declaration_files,
        NestRule::Headers => s.preferences.tree_view.nest_headers,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NestRule {
    LockFiles,
    Declarations,
    Headers,
}

pub(crate) fn toggle_nesting_rule(rule: NestRule) {
    edit_prefs(|p| match rule {
        NestRule::LockFiles => p.nest_lock_files = !p.nest_lock_files,
        NestRule::Declarations => p.nest_declaration_files = !p.nest_declaration_files,
        NestRule::Headers => p.nest_headers = !p.nest_headers,
    });
}

pub(crate) fn single_click_open() -> bool {
    state().with(|s| s.preferences.tree_view.single_click_open)
}

pub(crate) fn toggle_single_click_open() {
    edit_prefs(|p| p.single_click_open = !p.single_click_open);
}

pub(crate) fn folders_always_on_top() -> bool {
    state().with(|s| s.preferences.tree_view.folders_always_on_top)
}

pub(crate) fn toggle_folders_always_on_top() {
    edit_prefs(|p| p.folders_always_on_top = !p.folders_always_on_top);
}

pub(crate) fn sort_mode() -> TreeSortMode {
    state().with(|s| s.preferences.tree_view.sort_mode)
}

pub(crate) fn set_sort_mode(mode: TreeSortMode) {
    edit_prefs(|p| p.sort_mode = mode);
}

pub(crate) fn refresh_revision() {
    state().update(changed);
}

pub(crate) fn apply_saved_preferences(s: &mut IdeState) {
    let prefs = s.preferences.tree_view.clone();
    s.tree_view.compact = prefs.compact;
    s.tree_view.excluded = prefs.show_excluded;
    s.tree_view.detached = !prefs.always_select_opened;
}

pub(crate) fn module_unloaded(s: &IdeState, name: &str) -> bool {
    s.preferences
        .unloaded_modules
        .get(&s.project.root)
        .is_some_and(|names| names.contains(name))
}

pub(crate) fn unloaded_roots_for(project: &ProjectInfo, prefs: &IdePreferences) -> Vec<PathBuf> {
    let Some(names) = prefs.unloaded_modules.get(&project.root) else {
        return Vec::new();
    };
    project
        .modules
        .iter()
        .filter(|module| names.contains(&module.name))
        .map(|module| module.root.clone())
        .collect()
}

pub(crate) fn module_load_dialog_open() -> bool {
    state().with(|s| s.module_load_dialog.is_some())
}

pub(crate) fn open_module_load_dialog() {
    state().update(|s| {
        let loaded = s
            .project
            .modules
            .iter()
            .map(|module| (!module_unloaded(s, &module.name), module.name.clone()))
            .map(|(loaded, name)| (name, loaded))
            .collect();
        s.module_load_dialog = Some(ModuleLoadDraft { loaded });
    });
}

pub(crate) fn close_module_load_dialog() {
    state().update(|s| s.module_load_dialog = None);
}

pub(crate) fn module_load_draft_loaded(name: &str) -> bool {
    state().with(|s| {
        s.module_load_dialog
            .as_ref()
            .and_then(|draft| draft.loaded.get(name).copied())
            .unwrap_or(true)
    })
}

pub(crate) fn set_module_load_draft(name: &str, loaded: bool) {
    state().update(|s| {
        if let Some(draft) = s.module_load_dialog.as_mut() {
            draft.loaded.insert(name.to_owned(), loaded);
        }
    });
}

pub(crate) fn apply_module_load_dialog() {
    let Some((root, loaded)) = state().with_untracked(|s| {
        s.module_load_dialog
            .as_ref()
            .map(|draft| (s.project.root.clone(), draft.loaded.clone()))
    }) else {
        return;
    };
    let unloaded: std::collections::BTreeSet<String> = loaded
        .into_iter()
        .filter(|(_, loaded)| !loaded)
        .map(|(name, _)| name)
        .collect();
    state().update(|s| {
        if unloaded.is_empty() {
            s.preferences.unloaded_modules.remove(&root);
        } else {
            s.preferences
                .unloaded_modules
                .insert(root.clone(), unloaded);
        }
        s.pref_draft.unloaded_modules = s.preferences.unloaded_modules.clone();
        s.module_load_dialog = None;
        s.member_outlines.clear();
        s.status_message = StatusText::Key("status.modules_updated");
        changed(s);
    });
    let prefs = state().with_untracked(|s| s.preferences.clone());
    save_prefs(&prefs);
    super::project::refresh_workspace_tree_inner("[modules] load state changed");
}

pub(super) fn changed(s: &mut IdeState) {
    s.tree_view.revision = s.tree_view.revision.wrapping_add(1);
}

fn diagnostic_paths(s: &IdeState, errors: bool) -> HashSet<PathBuf> {
    let mut paths = HashSet::new();
    let keep = |d: &open_deveco_core::Diagnostic| {
        !errors || d.severity == open_deveco_core::DiagnosticSeverity::Error
    };
    let group_diagnostics = s
        .groups
        .group_ids()
        .into_iter()
        .filter(|&id| id != s.groups.focused)
        .filter_map(|id| s.groups.group(id))
        .flat_map(|g| g.diagnostics.iter());
    for d in s
        .native_diagnostics
        .iter()
        .chain(&s.diagnostics)
        .chain(group_diagnostics)
        .filter(|d| keep(d))
    {
        paths.insert(s.project.root.join(&d.file));
    }
    super::inspection::report().with(|r| {
        if let Some(items) = &r.items {
            for d in items.iter().filter(|d| keep(d)) {
                paths.insert(s.project.root.join(&d.file));
            }
        }
    });
    super::inspection::linter::results().with(|r| {
        if let Some(items) = &r.items {
            for d in items.iter().filter(|d| keep(d)) {
                paths.insert(s.project.root.join(&d.file));
            }
        }
    });
    paths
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

pub(crate) fn plugin_meta(id: &str) -> Option<ProviderTreeNode> {
    state().with(|s| {
        s.tree_view
            .plugin_meta
            .get(id)
            .map(|(_, node)| node.clone())
    })
}

pub(crate) fn plugin_owner(id: &str) -> Option<String> {
    state().with(|s| {
        s.tree_view
            .plugin_meta
            .get(id)
            .map(|(owner, _)| owner.clone())
    })
}

pub(crate) fn set_plugin_virtual(
    nodes: HashMap<SharedString, Vec<Node>>,
    meta: HashMap<SharedString, (String, ProviderTreeNode)>,
) {
    state().update(|s| {
        if s.tree_view.plugin_virtual != nodes || s.tree_view.plugin_meta != meta {
            s.tree_view.plugin_virtual = nodes;
            s.tree_view.plugin_meta = meta;
            changed(s);
        }
    });
}

pub(crate) fn clear_plugin_data() {
    state().update(|s| {
        let dirty = !s.tree_view.plugin_virtual.is_empty()
            || !s.tree_view.plugin_meta.is_empty()
            || s.tree_view.plugin_view.is_some()
            || !s.tree_view.plugin_view_nodes.is_empty();
        s.tree_view.plugin_virtual.clear();
        s.tree_view.plugin_meta.clear();
        s.tree_view.plugin_view = None;
        s.tree_view.plugin_view_provider.clear();
        s.tree_view.plugin_view_nodes.clear();
        if dirty {
            changed(s);
        }
    });
}

pub(crate) fn plugin_view() -> Option<String> {
    state().with(|s| s.tree_view.plugin_view.clone())
}

pub(crate) fn plugin_view_provider() -> String {
    state().with(|s| s.tree_view.plugin_view_provider.clone())
}

pub(crate) fn set_plugin_view(view: Option<(String, String)>) {
    let (provider, id) = match view {
        Some((provider, id)) => (provider, Some(id)),
        None => (String::new(), None),
    };
    let mut changed_view = false;
    state().update(|s| {
        if s.tree_view.plugin_view == id && s.tree_view.plugin_view_provider == provider {
            return;
        }
        s.tree_view.plugin_view = id;
        s.tree_view.plugin_view_provider = provider;
        s.tree_view.plugin_view_nodes.clear();
        changed(s);
        changed_view = true;
    });
    if changed_view {
        super::tree_ops::reset_selection();
    }
}

pub(crate) fn plugin_view_nodes() -> Vec<ProviderTreeNode> {
    state().with(|s| s.tree_view.plugin_view_nodes.clone())
}

pub(crate) fn set_plugin_view_nodes(nodes: Vec<ProviderTreeNode>) {
    state().update(|s| {
        if s.tree_view.plugin_view_nodes != nodes {
            s.tree_view.plugin_view_nodes = nodes;
            changed(s);
        }
    });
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

fn lazy(id: &str) -> bool {
    id.starts_with(LIBRARIES) || id.starts_with(MODULE_LIBRARIES)
}

fn library<'a>(s: &'a IdeState, id: &'a str) -> Option<(&'a Path, &'a str)> {
    if let Some(tail) = id.strip_prefix(MODULE_LIBRARIES) {
        let name = format!("{tail}/oh_modules");
        let item = s.tree_view.libraries.iter().find(|lib| lib.name == name)?;
        return Some((&item.root, ""));
    }
    let tail = id.strip_prefix(LIBRARIES)?.strip_prefix('/')?;
    let (slot, relative) = tail.split_once('/').unwrap_or((tail, ""));
    let item = s.tree_view.libraries.get(slot.parse::<usize>().ok()?)?;
    Some((&item.root, relative))
}

pub(crate) fn path(id: &str) -> Option<PathBuf> {
    if let Some((base, _)) = id.split_once("#member:") {
        return path(base);
    }
    if let Some(name) = id.strip_prefix("/scratches/") {
        return state().with(|s| {
            s.scratches
                .iter()
                .find(|file| file.name == name)
                .map(|file| file.path.clone())
        });
    }
    if id.starts_with('/') {
        return state().with(|s| library(s, id).map(|(root, rel)| root.join(rel)));
    }
    super::project::tree_target(id).map(|(root, rel)| root.join(rel))
}

pub(super) fn readonly(s: &IdeState, path: &Path) -> bool {
    if super::scratch::is_scratch(s, path) {
        return false;
    }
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
    let scratch = super::scratch::is_scratch(s, path);
    let locked = (external && !scratch) || readonly(s, path);
    s.tree_view.extra_files.insert(path.to_owned(), locked);
}

pub(super) fn renamed_file(s: &mut IdeState, old: &Path, new: &Path) {
    for group in s.all_groups_mut() {
        if let Some(line) = group.last_lines.remove(old) {
            group.last_lines.insert(new.to_owned(), line);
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
    } else if lazy(id) {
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
        } else if lazy(&id) {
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
            s.collapsed_dirs.extend(ids.filter(|id| !lazy(id)));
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
                } else if lazy(parent) {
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
            if lazy(parent) {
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

fn empty_node(id: impl Into<SharedString>, name: impl Into<SharedString>) -> Node {
    Node {
        root_path: None,
        id: id.into(),
        name: name.into(),
        parent_id: None,
        depth: 0,
        is_dir: false,
        file_index: None,
        language: None,
        directory_role: None,
        module_kind: None,
        module_unloaded: false,
        modified_ms: None,
        member_line: None,
        member_kind: None,
        expandable: false,
    }
}

fn group(id: impl Into<SharedString>, name: impl Into<SharedString>) -> Node {
    Node {
        is_dir: true,
        expandable: true,
        ..empty_node(id, name)
    }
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

fn scoped_script(mut node: Node, scope: &str) -> Node {
    node.name = format!("{} ({scope})", node.name).into();
    node.directory_role = None;
    node.module_kind = None;
    node
}

fn file_type_key(node: &Node) -> String {
    if node.is_dir {
        return String::new();
    }
    let name = node.name.to_lowercase();
    name.rsplit_once('.')
        .map(|(_, ext)| ext.to_owned())
        .unwrap_or_default()
}

fn sort_rows(s: &IdeState, rows: &mut [Node]) {
    let prefs = &s.preferences.tree_view;
    rows.sort_by(|a, b| {
        if prefs.folders_always_on_top && a.is_dir != b.is_dir {
            return b.is_dir.cmp(&a.is_dir);
        }
        match prefs.sort_mode {
            TreeSortMode::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            TreeSortMode::Type => file_type_key(a)
                .cmp(&file_type_key(b))
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())),
            TreeSortMode::ModifiedTime => b
                .modified_ms
                .unwrap_or(0)
                .cmp(&a.modified_ms.unwrap_or(0))
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())),
        }
    });
}

fn nesting_parent(name: &str, prefs: &TreeViewPreferences) -> Option<String> {
    if prefs.nest_lock_files && name == "oh-package-lock.json5" {
        return Some("oh-package.json5".into());
    }
    if prefs.nest_declaration_files {
        if let Some(stem) = name.strip_suffix(".d.ets") {
            return Some(format!("{stem}.ets"));
        }
        if let Some(stem) = name.strip_suffix(".d.ts") {
            return Some(format!("{stem}.ts"));
        }
    }
    if prefs.nest_headers {
        for ext in [".h", ".hh", ".hpp", ".hxx"] {
            if let Some(stem) = name.strip_suffix(ext) {
                return Some(format!("{stem}.cpp"));
            }
        }
    }
    None
}

/// Reparent nested companion files (lock files, declaration files and C++
/// headers) under their primary file so they collapse with it in the tree.
fn nest_files(s: &IdeState, children: &mut Children) {
    let prefs = &s.preferences.tree_view;
    if !prefs.file_nesting {
        return;
    }
    let mut moved: Vec<(SharedString, Node)> = Vec::new();
    for rows in children.values() {
        let names: HashMap<String, SharedString> = rows
            .iter()
            .filter(|node| !node.is_dir && node.file_index.is_some())
            .map(|node| (node.name.to_string(), node.id.clone()))
            .collect();
        for row in rows {
            if row.is_dir || row.file_index.is_none() {
                continue;
            }
            let Some(parent_name) = nesting_parent(&row.name, prefs) else {
                continue;
            };
            let Some(parent_id) = names.get(&parent_name) else {
                continue;
            };
            if parent_id != &row.id {
                moved.push((parent_id.clone(), row.clone()));
            }
        }
    }
    if moved.is_empty() {
        return;
    }
    let moving: HashSet<SharedString> = moved.iter().map(|(_, node)| node.id.clone()).collect();
    for rows in children.values_mut() {
        rows.retain(|row| !moving.contains(&row.id));
    }
    for (parent, mut child) in moved {
        child.parent_id = Some(parent.clone());
        children.entry(parent).or_default().push(child);
    }
}

fn add_members(s: &IdeState, children: &mut Children) {
    if !s.preferences.tree_view.show_members {
        return;
    }
    let mut additions = Vec::new();
    for node in s.tree_nodes.iter().filter(|node| !node.is_dir) {
        let Some(index) = node.file_index else {
            continue;
        };
        let Some(symbols) = s.member_outlines.get(&index) else {
            continue;
        };
        if symbols.is_empty() {
            continue;
        }
        let rows = symbols
            .iter()
            .enumerate()
            .map(|(position, symbol)| Node {
                root_path: None,
                id: format!("{}#member:{position}:{}", node.id, symbol.line).into(),
                name: symbol.name.clone().into(),
                parent_id: Some(node.id.clone()),
                depth: node.depth + 1,
                is_dir: false,
                file_index: Some(index),
                language: node.language,
                directory_role: None,
                module_kind: None,
                module_unloaded: false,
                modified_ms: None,
                member_line: Some(symbol.line),
                member_kind: Some(symbol.kind.clone().into()),
                expandable: false,
            })
            .collect::<Vec<_>>();
        additions.push((node.id.clone(), rows));
    }
    for (parent, rows) in additions {
        children.entry(parent).or_default().extend(rows);
    }
}

fn source_dir(
    by_id: &HashMap<SharedString, Node>,
    id: &SharedString,
    name: &str,
    role: ProjectDirectoryRole,
) -> Option<Node> {
    let mut node = by_id.get(id)?.clone();
    if !node.is_dir {
        return None;
    }
    node.name = name.to_owned().into();
    node.directory_role = Some(role);
    node.module_kind = None;
    Some(node)
}

fn set_role_recursive(children: &mut Children, id: &SharedString, role: ProjectDirectoryRole) {
    let nested: Vec<(SharedString, ProjectDirectoryRole)> = match children.get_mut(id) {
        Some(rows) => {
            let mut nested = Vec::new();
            for row in rows {
                if row.is_dir {
                    let role = if row.name == "resources" {
                        ProjectDirectoryRole::Resources
                    } else {
                        role
                    };
                    row.directory_role = Some(role);
                    nested.push((row.id.clone(), role));
                }
            }
            nested
        }
        None => Vec::new(),
    };
    for (child, role) in nested {
        set_role_recursive(children, &child, role);
    }
}

fn module_children(
    s: &IdeState,
    module: &ModuleInfo,
    module_id: &SharedString,
    by_id: &HashMap<SharedString, Node>,
    children: &mut Children,
) -> Vec<Node> {
    let mut dirs = Vec::new();
    let _ = children.remove(module_id);
    // Main source set: separate ets/js/cpp/cangjie/rust/resources roots.
    for (name, role) in [
        ("ets", ProjectDirectoryRole::Source),
        ("js", ProjectDirectoryRole::Source),
        ("cpp", ProjectDirectoryRole::Source),
        ("cangjie", ProjectDirectoryRole::Source),
        ("rust", ProjectDirectoryRole::Source),
        ("resources", ProjectDirectoryRole::Resources),
    ] {
        let id: SharedString = format!("{module_id}/src/main/{name}").into();
        if let Some(node) = source_dir(by_id, &id, name, role) {
            dirs.push(node);
        }
    }
    // Test source sets stay independent from the main source set.
    for (set, display, role) in [
        ("ohosTest", "ohosTest", ProjectDirectoryRole::Test),
        ("test", "test", ProjectDirectoryRole::Test),
        ("mock", "mock", ProjectDirectoryRole::Test),
    ] {
        let id: SharedString = format!("{module_id}/src/{set}").into();
        if let Some(node) = source_dir(by_id, &id, display, role) {
            if let Some(rows) = children.get_mut(&node.id) {
                let mut kept = Vec::new();
                for mut row in rows.drain(..) {
                    if !row.is_dir && settings(&row) {
                        continue;
                    }
                    if row.is_dir {
                        row.directory_role = Some(if row.name == "resources" {
                            ProjectDirectoryRole::Resources
                        } else {
                            role
                        });
                    }
                    kept.push(row);
                }
                *rows = kept;
            }
            set_role_recursive(children, &node.id, role);
            dirs.push(node);
        }
    }
    // Module-level oh_modules group backed by the lazy library provider.
    let module_rel = module
        .root
        .strip_prefix(&s.project.root)
        .map(|rel| rel.to_string_lossy().replace('\\', "/"))
        .unwrap_or_default();
    let library_name = format!("{module_rel}/oh_modules");
    if s.tree_view
        .libraries
        .iter()
        .any(|library| library.name == library_name)
    {
        let alias = format!("{MODULE_LIBRARIES}{module_rel}");
        let mut node = group(alias, "oh_modules");
        node.directory_role = Some(ProjectDirectoryRole::Generated);
        dirs.push(node);
    }
    dirs.sort_by_key(|row| match row.name.as_str() {
        "ets" | "js" => 0,
        "cpp" => 1,
        "cangjie" => 2,
        "rust" => 3,
        "resources" => 4,
        "ohosTest" => 5,
        "test" => 6,
        "mock" => 7,
        "oh_modules" => 8,
        _ => 9,
    });
    dirs
}

fn ohos(s: &IdeState, roots: &mut Vec<Node>, children: &mut Children) {
    if s.project.modules.is_empty() || roots.is_empty() {
        return;
    }
    let root = roots[0].id.clone();
    let scoped = |relative: &str| -> SharedString {
        if root.is_empty() {
            relative.to_owned().into()
        } else {
            format!("{root}/{relative}").into()
        }
    };
    let top = children.get(&root).cloned().unwrap_or_default();
    let by_id: HashMap<SharedString, Node> = s
        .tree_nodes
        .iter()
        .map(|node| (node.id.clone(), node.clone()))
        .collect();
    let mut result = Vec::new();
    result.extend(top.iter().filter(|n| n.name == "AppScope").cloned());
    if let Some(cloud) = top
        .iter()
        .find(|n| n.name.eq_ignore_ascii_case("CloudProgram"))
    {
        let cloud = cloud.clone();
        if let Some(rows) = children.get_mut(&cloud.id) {
            for row in rows.iter_mut() {
                if row.is_dir && row.name.eq_ignore_ascii_case("arkdata") {
                    row.name = "ArkData".into();
                }
            }
        }
        result.push(cloud);
    }
    let mut scripts: Vec<Node> = top
        .iter()
        .filter(|node| settings(node))
        .cloned()
        .map(|node| scoped_script(node, "Project"))
        .collect();
    if let Some(hvigor) = children.get(&scoped("hvigor")) {
        scripts.extend(
            hvigor
                .iter()
                .filter(|node| settings(node))
                .cloned()
                .map(|node| scoped_script(node, "Project")),
        );
    }
    for module in &s.project.modules {
        let rel = module
            .root
            .strip_prefix(&s.project.root)
            .map(|rel| rel.to_string_lossy().replace('\\', "/"))
            .unwrap_or_default();
        let id = scoped(&rel);
        let Some(mut row) = s
            .tree_nodes
            .iter()
            .find(|node| node.is_dir && node.id == id)
            .cloned()
        else {
            continue;
        };
        row.name = module.name.clone().into();
        row.module_kind = Some(module.kind);
        row.module_unloaded = module_unloaded(s, &module.name);
        row.directory_role = None;
        row.expandable = true;
        let scope = format!("Module: {}", module.name);
        for file in [
            "build-profile.json5",
            "hvigorfile.ts",
            "hvigorfile.js",
            "oh-package.json5",
        ] {
            let script_id: SharedString = format!("{id}/{file}").into();
            if let Some(node) = by_id.get(&script_id).filter(|node| !node.is_dir) {
                scripts.push(scoped_script(node.clone(), &scope));
            }
        }
        for (set, suffix) in [("main", "main"), ("ohosTest", "ohosTest")] {
            for file in ["module.json5", "config.json"] {
                let manifest_id: SharedString = format!("{id}/src/{set}/{file}").into();
                if let Some(node) = by_id.get(&manifest_id).filter(|node| !node.is_dir) {
                    let mut node = node.clone();
                    node.name = format!("{} ({scope}, {suffix})", node.name).into();
                    scripts.push(node);
                }
            }
        }
        if !row.module_unloaded {
            let groups = module_children(s, module, &id, &by_id, children);
            children.insert(id.clone(), groups);
        } else {
            children.insert(id.clone(), Vec::new());
        }
        result.push(row);
    }
    if result.is_empty() {
        return;
    }
    if !scripts.is_empty() {
        scripts.sort_by_cached_key(|node| node.name.to_lowercase());
        children.insert(HVIGOR_SCRIPTS.into(), scripts);
        result.push(group(
            HVIGOR_SCRIPTS,
            nsh_core::t!("explorer.hvigor_scripts"),
        ));
    }
    roots.splice(..1, result);
}

pub(super) fn project(s: &IdeState, all: bool) -> Vec<Node> {
    let view = &s.tree_view;
    let mut children = Children::new();
    let mut roots = Vec::new();
    let physical = !all && !view.compact && matches!(view.mode, Mode::Project | Mode::ProjectFiles);
    let modules: HashMap<SharedString, (ModuleKind, bool)> = s
        .project
        .modules
        .iter()
        .filter_map(|module| {
            let rel = module.root.strip_prefix(&s.project.root).ok()?;
            let id: SharedString = rel.to_string_lossy().replace('\\', "/").into();
            Some((id, (module.kind, module_unloaded(s, &module.name))))
        })
        .collect();
    let unloaded_modules: Vec<SharedString> = modules
        .iter()
        .filter(|(_, (_, unloaded))| *unloaded)
        .map(|(id, _)| id.clone())
        .collect();
    let mut hidden_below = None;
    for source in &s.tree_nodes {
        let mut node = source.clone();
        if node.module_kind.is_none()
            && let Some((kind, unloaded)) = modules.get(&node.id)
        {
            node.module_kind = Some(*kind);
            node.module_unloaded = *unloaded;
        }
        if unloaded_modules.iter().any(|root| {
            node.id
                .strip_prefix(root.as_str())
                .is_some_and(|rest| rest.starts_with('/'))
        }) {
            continue;
        }
        let node = &node;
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
        if extra.is_empty() || !(view.excluded || lazy(parent) || filtered(s)) {
            continue;
        }
        let rows = children.entry(parent.clone()).or_default();
        rows.extend(extra.iter().cloned());
        rows.sort_by_cached_key(|n| (!n.is_dir, n.name.to_lowercase()));
    }
    // Virtual provider children attach below physical or previously inserted
    // virtual rows. Resolve in passes so nested virtual nodes find their parent
    // regardless of map iteration order.
    let mut pending: Vec<(SharedString, Vec<Node>)> = view
        .plugin_virtual
        .iter()
        .filter(|(_, nodes)| !nodes.is_empty())
        .map(|(parent, nodes)| (parent.clone(), nodes.clone()))
        .collect();
    for _ in 0..8 {
        if pending.is_empty() {
            break;
        }
        let mut progressed = false;
        let mut next = Vec::new();
        for (parent, extra) in pending {
            let exists = roots.iter().any(|node| node.id == parent)
                || children.values().flatten().any(|node| node.id == parent);
            if !exists {
                next.push((parent, extra));
                continue;
            }
            progressed = true;
            if !collapsed(s, &parent) {
                children.entry(parent).or_default().extend(extra);
            }
        }
        pending = next;
        if !progressed {
            break;
        }
    }
    if view.mode != Mode::Ohos {
        for rows in children.values_mut() {
            sort_rows(s, rows);
        }
        sort_rows(s, &mut roots);
        nest_files(s, &mut children);
    }
    add_members(s, &mut children);
    if view.mode == Mode::Ohos {
        ohos(s, &mut roots, &mut children);
        nest_files(s, &mut children);
    }
    if !view.libraries.is_empty() && view.mode != Mode::ProjectFiles {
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
    if view.mode == Mode::Ohos {
        let mut scratches: Vec<Node> = s
            .scratches
            .iter()
            .map(|file| Node {
                language: Some(file.language),
                ..empty_node(format!("{SCRATCHES}/{}", file.name), file.name.clone())
            })
            .collect();
        scratches.sort_by_cached_key(|node| node.name.to_lowercase());
        children.insert(SCRATCHES.into(), scratches);
        roots.push(group(
            SCRATCHES,
            nsh_core::t!("explorer.scratches_consoles"),
        ));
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
    let parents_with_children: HashSet<SharedString> = children
        .iter()
        .filter(|(_, rows)| !rows.is_empty())
        .map(|(id, _)| id.clone())
        .collect();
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
        row.expandable = row.is_dir || parents_with_children.contains(&row.id);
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

#[derive(Clone, Default)]
struct LibrariesDeferred(bool);

fn set_libraries_deferred(value: bool) {
    let slot = crate::projects::local::<LibrariesDeferred>();
    if slot.with_untracked(|current| current.0) != value {
        slot.set(LibrariesDeferred(value));
    }
}

pub(super) fn resume_after_power_save() {
    let pending =
        crate::projects::local::<LibrariesDeferred>().with_untracked(|deferred| deferred.0);
    if pending {
        set_libraries_deferred(false);
        refresh_libraries();
    }
}

pub(super) fn refresh_libraries() {
    if state()
        .with_untracked(|s| s.screen != super::AppScreen::Workspace || s.tree_nodes.is_empty())
    {
        return;
    }
    if super::power_save::enabled() {
        set_libraries_deferred(true);
        return;
    }
    set_libraries_deferred(false);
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
    use open_deveco_core::{
        Diagnostic, DiagnosticSeverity, ModuleInfo, OutlineSymbol, ScratchFile,
    };

    fn item(relative: &str, is_dir: bool) -> ProjectTreeItem {
        ProjectTreeItem {
            name: relative.rsplit('/').next().unwrap().into(),
            relative_path: relative.into(),
            parent_relative_path: relative.rsplit_once('/').map(|(dir, _)| dir.into()),
            depth: relative.matches('/').count(),
            is_dir,
            language: None,
            directory_role: None,
            module_kind: None,
            modified_ms: None,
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
        assert_eq!(
            labels(&rows, None),
            [
                "AppScope",
                "entry",
                "Hvigor Scripts",
                "External Libraries",
                "Scratches and Consoles"
            ]
        );
        assert_eq!(
            labels(&rows, Some("entries/sample")),
            ["ets", "cpp", "resources", "ohosTest"]
        );
        let module = rows
            .iter()
            .find(|n| n.id == "entries/sample")
            .expect("module node");
        assert_eq!(module.module_kind, Some(ModuleKind::Entry));
        assert!(!module.module_unloaded);
        assert_eq!(
            labels(&rows, Some("/hvigor-scripts")),
            [
                "build-profile.json5 (Module: entry)",
                "hvigor-config.json5 (Project)",
                "module.json5 (Module: entry, main)",
                "module.json5 (Module: entry, ohosTest)",
                "oh-package.json5 (Project)"
            ]
        );
        assert_eq!(
            labels(&rows, Some("entries/sample/src/main/ets")),
            ["pages"]
        );
        assert_eq!(labels(&rows, Some("entries/sample/src/ohosTest")), ["ets"]);
        let ets = rows
            .iter()
            .find(|n| n.id == "entries/sample/src/main/ets")
            .unwrap();
        assert_eq!(ets.directory_role, Some(ProjectDirectoryRole::Source));
        let resources = rows
            .iter()
            .find(|n| n.id == "entries/sample/src/main/resources")
            .unwrap();
        assert_eq!(
            resources.directory_role,
            Some(ProjectDirectoryRole::Resources)
        );
        let test_set = rows
            .iter()
            .find(|n| n.id == "entries/sample/src/ohosTest")
            .unwrap();
        assert_eq!(test_set.directory_role, Some(ProjectDirectoryRole::Test));
        let test = rows.iter().find(|n| n.name == "Foo.ets").unwrap();
        let index = test.file_index.unwrap();
        assert_eq!(s.files[index].path, test.id);
        s.collapsed_dirs
            .insert("entries/sample/src/ohosTest".into());
        s.active_file_index = Some(index);
        s.tree_view.detached = true;
        reveal_active(&mut s);
        assert!(!project(&s, false).contains(test));
        reveal(&mut s, index, true);
        assert!(project(&s, false).contains(test));
        view()
            .flex_col()
            .child(text(move || {
                let rows = project(&s, false);
                format!(
                    "{} | {}",
                    labels(&rows, None).join(" / "),
                    labels(&rows, Some("entries/sample")).join(" / ")
                )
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
        app.wait_for(
            "AppScope / entry / Hvigor Scripts / External Libraries / Scratches and Consoles | ets / cpp / resources / ohosTest",
        )?;
        app.press("中文")?;
        app.wait_for(
            "AppScope / entry / Hvigor 脚本 / 外部库 / 草稿与控制台 | ets / cpp / resources / ohosTest",
        )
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
        s.join_group(sdk.file_index.unwrap(), crate::store::GroupId::PRIMARY);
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
        let group = "id:project-node:/hvigor-scripts";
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
        // disk operation, even though the row appears under Hvigor Scripts.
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
    fn nested_sample() -> IdeState {
        let mut s = IdeState::default();
        s.project.root = "/Project".into();
        let items = [
            "oh-package.json5",
            "oh-package-lock.json5",
            "src/",
            "src/Bar.ets",
            "src/Bar.d.ets",
            "src/Banner.ets",
            "src/foo.cpp",
            "src/foo.h",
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

    #[test]
    fn nested_files_follow_configurable_rules_and_members_expand_under_sources() {
        let mut s = nested_sample();
        s.preferences.tree_view.file_nesting = true;
        let rows = project(&s, false);
        assert_eq!(
            labels(&rows, Some("oh-package.json5")),
            ["oh-package-lock.json5"]
        );
        let bar = rows.iter().find(|n| n.name == "Bar.ets").unwrap();
        assert_eq!(labels(&rows, Some(bar.id.as_str())), ["Bar.d.ets"]);
        let cpp = rows.iter().find(|n| n.name == "foo.cpp").unwrap();
        assert_eq!(labels(&rows, Some(cpp.id.as_str())), ["foo.h"]);
        assert!(bar.expandable);

        s.preferences.tree_view.nest_declaration_files = false;
        let rows = project(&s, false);
        assert!(labels(&rows, Some("src")).iter().any(|n| n == "Bar.d.ets"));
        assert!(labels(&rows, Some("src/Bar.ets")).is_empty());

        s.preferences.tree_view.show_members = true;
        let bar_index = s
            .files
            .iter()
            .position(|file| file.display_name == "Bar.ets")
            .unwrap();
        s.member_outlines.insert(
            bar_index,
            vec![OutlineSymbol {
                name: "Index".into(),
                kind: "@Component struct".into(),
                line: 3,
                depth: 0,
                ..Default::default()
            }],
        );
        let rows = project(&s, false);
        let member = rows.iter().find(|n| n.name == "Index").unwrap();
        assert_eq!(member.member_line, Some(3));
        assert_eq!(member.parent_id.as_deref(), Some("src/Bar.ets"));
        assert_eq!(member.file_index, Some(bar_index));
        assert_eq!(member.member_kind.as_deref(), Some("@Component struct"));
    }

    #[test]
    fn tree_sorting_respects_mode_and_folder_pinning() {
        let mut s = nested_sample();
        let node = |name: &str, is_dir: bool, modified: Option<u64>| {
            let id = name.to_owned();
            Node {
                name: id.clone().into(),
                is_dir,
                modified_ms: modified,
                ..empty_node(id.clone(), id)
            }
        };
        let mut rows = vec![
            node("Z.ets", false, Some(300)),
            node("a.cpp", false, Some(100)),
            node("folder", true, None),
        ];
        s.preferences.tree_view.folders_always_on_top = true;
        sort_rows(&s, &mut rows);
        assert_eq!(
            rows.iter().map(|n| n.name.as_str()).collect::<Vec<_>>(),
            ["folder", "a.cpp", "Z.ets"]
        );
        s.preferences.tree_view.sort_mode = TreeSortMode::Type;
        sort_rows(&s, &mut rows);
        assert_eq!(
            rows.iter().map(|n| n.name.as_str()).collect::<Vec<_>>(),
            ["folder", "a.cpp", "Z.ets"]
        );
        s.preferences.tree_view.sort_mode = TreeSortMode::ModifiedTime;
        sort_rows(&s, &mut rows);
        assert_eq!(
            rows.iter().map(|n| n.name.as_str()).collect::<Vec<_>>(),
            ["folder", "Z.ets", "a.cpp"]
        );
        s.preferences.tree_view.folders_always_on_top = false;
        sort_rows(&s, &mut rows);
        assert_eq!(
            rows.iter().map(|n| n.name.as_str()).collect::<Vec<_>>(),
            ["Z.ets", "a.cpp", "folder"]
        );
    }

    #[component]
    fn UnloadedProjectionHarness() -> impl IntoElement {
        crate::i18n::init_i18n(crate::LanguageOption::En);
        let mut s = sample();
        s.tree_view.mode = Mode::Ohos;
        s.preferences.unloaded_modules.insert(
            s.project.root.clone(),
            std::iter::once("entry".to_owned()).collect(),
        );
        s.scratches.push(ScratchFile {
            name: "notes.ets".into(),
            path: PathBuf::from("/Scratches/notes.ets"),
            language: LanguageId::ArkTs,
        });
        let rows = project(&s, false);
        let module = rows.iter().find(|n| n.id == "entries/sample").unwrap();
        assert!(module.module_unloaded);
        assert_eq!(module.module_kind, Some(ModuleKind::Entry));
        assert!(labels(&rows, Some("entries/sample")).is_empty());
        let scratch = rows
            .iter()
            .find(|n| n.id == "/scratches/notes.ets")
            .unwrap();
        assert_eq!(scratch.language, Some(LanguageId::ArkTs));
        assert!(!readonly(&s, Path::new("/Scratches/notes.ets")));
        s.tree_view.mode = Mode::Project;
        let rows = project(&s, false);
        let physical = rows.iter().find(|n| n.id == "entries/sample").unwrap();
        assert_eq!(physical.module_kind, Some(ModuleKind::Entry));
        assert!(physical.module_unloaded);
        text("projection ok")
    }

    #[test]
    fn unloaded_modules_and_scratches_are_projected_without_children() -> Result<(), String> {
        let cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            UnloadedProjectionHarness,
        >());
        nsh_testing::Headless::start(cfg)
            .unwrap()
            .wait_for("projection ok")
    }

    #[component]
    fn TreeOptionsHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        let mut s = sample();
        s.screen = crate::store::AppScreen::Workspace;
        s.tree_view.mode = Mode::Ohos;
        s.tree_view.libraries.push(ExternalLibraryRoot {
            name: "SDK".into(),
            root: "/Sdk".into(),
        });
        s.scratches = vec![ScratchFile {
            name: "notes.ets".into(),
            path: PathBuf::from("/Scratches/notes.ets"),
            language: LanguageId::ArkTs,
        }];
        state().set(s);
        view()
            .size_full()
            .flex_col()
            .child(crate::controls::text_field().test_id("before-tree"))
            .child(
                view()
                    .flex_1()
                    .min_h(px(0.))
                    .child(crate::panels::project_tree::left_explorer_panel()),
            )
            .child(crate::controls::floating_context_menu_layer())
            .child(crate::modals::scratch::dialog())
            .child(crate::modals::module_load::dialog())
    }

    fn start_tree_options() -> nsh_testing::Headless {
        let mut cfg =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<TreeOptionsHarness>());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.environment.idiom = nsh_core::platform::Idiom::Desktop;
        cfg.viewport = nsh_engine::Size::new(px(900.), px(900.));
        nsh_testing::Headless::start(cfg).unwrap()
    }

    #[test]
    fn scratch_node_menus_open_safe_dialogs_and_tree_options_toggle() -> Result<(), String> {
        let mut app = start_tree_options();
        let timeout = std::time::Duration::from_secs(1);
        app.wait_for("Scratches and Consoles")?;
        let scratch = "id:project-node:/scratches/notes.ets";
        app.wait_for(scratch)?;
        app.right_click(scratch)?;
        app.wait_for("Delete Scratch File...")?;
        app.press("Delete Scratch File...")?;
        app.wait_for("id:scratch-dialog")?;
        app.press("Cancel")?;
        app.wait_for_gone("id:scratch-dialog", timeout)?;

        app.press("label:Project View Options")?;
        app.wait_for("Show Members")?;
        app.press("File Nesting")?;
        app.wait_for_gone("File Nesting", timeout)?;
        app.press("label:Project View Options")?;
        app.wait_for("New Scratch File...")?;
        app.press("New Scratch File...")?;
        app.wait_for("id:scratch-name-input")?;
        app.clear("id:scratch-name-input")?;
        app.type_text("id:scratch-name-input", "../bad")?;
        app.press("OK")?;
        app.wait_for("Names cannot contain path separators")?;
        app.press("Cancel")?;
        app.wait_for_gone("id:scratch-dialog", timeout)?;

        app.press("label:Project View Options")?;
        app.wait_for("Load / Unload Modules...")?;
        app.press("Load / Unload Modules...")?;
        app.wait_for("id:module-load-dialog")?;
        app.press("id:module-load-entry")?;
        app.press("Cancel")?;
        app.wait_for_gone("id:module-load-dialog", timeout)
    }

    #[test]
    fn project_options_expose_checkbox_radio_and_plain_menu_roles() -> Result<(), String> {
        use nsh_core::Checked;

        let mut app = start_tree_options();
        let timeout = std::time::Duration::from_secs(1);
        app.wait_for("Scratches and Consoles")?;
        app.press("label:Project View Options")?;
        app.wait_for("role:menuitemcheckbox[Show Members]")?;
        assert_eq!(
            app.screen().count("role:menuitemcheckbox[Show Members]")?,
            1
        );
        assert_eq!(
            app.screen()
                .accessibility_state("role:menuitemcheckbox[Show Members]")?
                .checked,
            Some(Checked::False)
        );
        assert_eq!(
            app.screen()
                .accessibility_state("role:menuitemradio[Sort by Name]")?
                .checked,
            Some(Checked::True)
        );
        assert_eq!(
            app.screen()
                .accessibility_state("role:menuitemradio[Sort by Type]")?
                .checked,
            Some(Checked::False)
        );
        assert_eq!(
            app.screen()
                .accessibility_state("role:menuitem[Load / Unload Modules...]")?
                .checked,
            None
        );

        for _ in 0..4 {
            app.press_key("down")?;
        }
        app.press_key("space")?;
        app.wait_for_gone("role:menuitemcheckbox[Show Members]", timeout)?;
        app.press("label:Project View Options")?;
        app.wait_for("role:menuitemcheckbox[Show Members]")?;
        assert_eq!(
            app.screen()
                .accessibility_state("role:menuitemcheckbox[Show Members]")?
                .checked,
            Some(Checked::True)
        );
        app.press("role:menuitemradio[Sort by Type]")?;
        app.wait_for_gone("role:menuitemradio[Sort by Type]", timeout)?;
        app.press("label:Project View Options")?;
        app.wait_for("role:menuitemradio[Sort by Type]")?;
        assert_eq!(
            app.screen()
                .accessibility_state("role:menuitemradio[Sort by Type]")?
                .checked,
            Some(Checked::True)
        );
        assert_eq!(
            app.screen()
                .accessibility_state("role:menuitemradio[Sort by Name]")?
                .checked,
            Some(Checked::False)
        );
        Ok(())
    }

    #[component]
    fn UnloadedModuleHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        let mut s = sample();
        s.screen = crate::store::AppScreen::Workspace;
        s.tree_view.mode = Mode::Ohos;
        s.preferences.unloaded_modules.insert(
            s.project.root.clone(),
            std::iter::once("entry".to_owned()).collect(),
        );
        state().set(s);
        view()
            .size_full()
            .flex_col()
            .child(
                view()
                    .flex_1()
                    .min_h(px(0.))
                    .child(crate::panels::project_tree::left_explorer_panel()),
            )
            .child(crate::controls::floating_context_menu_layer())
    }

    #[test]
    fn unloaded_module_shows_gray_badge_without_source_set_children() -> Result<(), String> {
        let mut cfg =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<UnloadedModuleHarness>());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.environment.idiom = nsh_core::platform::Idiom::Desktop;
        cfg.viewport = nsh_engine::Size::new(px(900.), px(800.));
        let mut app = nsh_testing::Headless::start(cfg).unwrap();
        app.wait_for("id:project-node:entries/sample")?;
        app.wait_for("[unloaded]")?;
        app.wait_for_gone(
            "id:project-node:entries/sample/src/main/ets",
            std::time::Duration::from_secs(1),
        )?;
        app.wait_for("Hvigor Scripts")
    }
}
