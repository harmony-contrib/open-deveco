//! Project-tree selection and file commands use tree IDs. Resolve paths
//! against the owning root again before handing the batch to the service.
use super::*;
use open_deveco_core::{CoreError, CoreResult};
use std::path::Component;
use std::path::Path;

#[derive(Clone, Default)]
struct Selection {
    chosen: Vec<SharedString>,
    anchor: Option<SharedString>,
    clipboard: Option<Transfer>,
    input: Option<(SharedString, Edit)>,
    deletion: Vec<SharedString>,
}
#[derive(Clone)]
pub(crate) struct Transfer {
    root: PathBuf,
    paths: Vec<PathBuf>,
    copy: bool,
    source: SharedString,
    has_directory: bool,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Edit {
    Rename,
    Duplicate,
    Move,
}
fn model() -> Signal<Selection> {
    crate::projects::local::<Selection>()
}
pub(crate) fn reset() {
    model().set(Selection::default());
}
pub(crate) fn follow(id: &SharedString) {
    if !model().with_untracked(|s| s.anchor.as_ref() == Some(id)) {
        select(id, false, false);
    }
}
pub(super) fn renamed(old: &SharedString, new: &SharedString) {
    model().update(|s| {
        for id in &mut s.chosen {
            if id == old {
                *id = new.clone();
            }
        }
        if s.anchor.as_ref() == Some(old) {
            s.anchor = Some(new.clone());
        }
        if s.clipboard
            .as_ref()
            .is_some_and(|batch| &batch.source == old)
        {
            s.clipboard = None;
        }
    });
}
pub(crate) fn reset_selection() {
    model().update(|s| {
        s.chosen.clear();
        s.anchor = None;
        s.input = None;
    });
}
pub(crate) fn selected(id: &SharedString, idx: Option<usize>) -> bool {
    model().with(|s| {
        if s.anchor.is_none() {
            idx.is_some() && idx == active_file_index()
        } else {
            s.chosen.contains(id)
        }
    })
}

pub(crate) fn selected_node(rows: &[ProjectTreeNode]) -> Option<&ProjectTreeNode> {
    model().with_untracked(|selection| {
        if selection.anchor.is_none() {
            let active = active_file_index()?;
            return rows.iter().find(|node| node.file_index == Some(active));
        }
        let [id] = selection.chosen.as_slice() else {
            return None;
        };
        rows.iter().find(|node| &node.id == id)
    })
}

/// Resolve the selected tree entries to filesystem paths and directory flags,
/// in selection order. Used by multi-selection compare actions.
pub(crate) fn selected_paths() -> Vec<(PathBuf, bool)> {
    model().with_untracked(|selection| {
        selection
            .chosen
            .iter()
            .filter_map(|id| {
                let is_dir = state().with_untracked(|s| {
                    s.tree_nodes
                        .iter()
                        .any(|node| &node.id == id && node.is_dir)
                });
                Some((tree_view::path(id)?, is_dir))
            })
            .collect()
    })
}
pub(crate) fn select(id: &SharedString, range: bool, toggle: bool) {
    let order = range.then(visible_tree_nodes);
    model().update(|s| {
        if let Some(nodes) = order
            && let Some(start) = nodes.iter().position(|n| Some(&n.id) == s.anchor.as_ref())
            && let Some(end) = nodes.iter().position(|n| n.id == *id)
        {
            s.chosen = nodes[start.min(end)..=start.max(end)]
                .iter()
                .map(|n| n.id.clone())
                .collect();
            return;
        }
        if toggle {
            if s.chosen.contains(id) {
                s.chosen.retain(|n| n != id);
            } else {
                s.chosen.push(id.clone());
            }
        } else {
            s.chosen = vec![id.clone()];
        }
        s.anchor = Some(id.clone());
    });
}

fn ids(id: &SharedString) -> Vec<SharedString> {
    model().with(|s| {
        if s.chosen.contains(id) {
            s.chosen.clone()
        } else {
            vec![id.clone()]
        }
    })
}

fn targets(ids: &[SharedString], copy: bool) -> Option<Transfer> {
    let mut paths = Vec::new();
    let mut base = None;
    for id in ids {
        if tree_view::external(id) {
            return None;
        }
        let (root, path) = tree_target(id)?;
        if path.as_os_str().is_empty() || base.as_ref().is_some_and(|b| *b != root) {
            return None;
        }
        base = Some(root);
        paths.push(path);
    }
    paths.sort();
    let mut unique: Vec<PathBuf> = Vec::new();
    for p in paths {
        if unique.last().is_none_or(|dir| !p.starts_with(dir)) {
            unique.push(p);
        }
    }
    let has_directory = state().with_untracked(|s| {
        s.tree_nodes
            .iter()
            .any(|node| node.is_dir && ids.contains(&node.id))
    });
    Some(Transfer {
        has_directory,
        root: base?,
        paths: unique,
        copy,
        source: ids.first()?.clone(),
    })
}
pub(crate) fn new_selection() -> Option<SharedString> {
    model().with(|s| (s.chosen.len() == 1).then(|| s.chosen[0].clone()))
}

/// Physical root and absolute paths for the chosen tree rows. This keeps the
/// batch (including media directories) aligned with the tree's logical folder
/// projections without letting external libraries into workspace operations.
pub(crate) fn selection_paths(id: &SharedString) -> Option<(PathBuf, Vec<PathBuf>)> {
    let batch = targets(&ids(id), false)?;
    let paths = batch
        .paths
        .iter()
        .map(|path| {
            if path.as_os_str().is_empty() {
                batch.root.clone()
            } else {
                batch.root.join(path)
            }
        })
        .collect();
    Some((batch.root, paths))
}

pub(crate) fn drag(id: &SharedString) -> Option<Transfer> {
    targets(&ids(id), false)
}
pub(crate) fn copy(id: &SharedString, copy: bool) {
    let batch = targets(&ids(id), copy);
    if batch.is_none() {
        set_status_custom(nsh_core::t!("tree_menu.same_root"));
    }
    model().update(|s| s.clipboard = batch);
}
pub(crate) fn ready() -> bool {
    model().with(|s| s.clipboard.is_some())
}
pub(crate) fn cut(id: &SharedString) -> bool {
    model().with(|s| {
        s.clipboard.as_ref().is_some_and(|b| {
            !b.copy
                && tree_target(id)
                    .is_some_and(|(root, path)| root == b.root && b.paths.contains(&path))
        })
    })
}
pub(crate) fn paste(parent: &SharedString) {
    let Some(batch) = model().with_untracked(|s| s.clipboard.clone()) else {
        return;
    };
    if transfer_to(&batch, parent) && !batch.copy {
        model().update(|s| s.clipboard = None);
    }
}
/// A drop must never bypass the source preview for a folder or a file
/// with refactorable references. Ordinary files retain batch transfer.
pub(crate) fn drop_into(batch: &Transfer, parent: &SharedString) {
    if tree_view::external(parent) {
        return;
    }
    let Some((root, dir)) = tree_target(parent) else {
        return;
    };
    if batch.root != root {
        set_status_custom(nsh_core::t!("tree_menu.same_root"));
        return;
    }
    let needs_preview =
        batch.has_directory || batch.paths.iter().any(|p| super::source::relocatable(p));
    if !needs_preview {
        transfer_to(batch, parent);
        return;
    }
    let [path] = batch.paths.as_slice() else {
        set_status_custom(nsh_core::t!("project_details.one_at_time"));
        return;
    };
    if root != current_project_root() {
        set_status_custom(nsh_core::t!("project_details.primary_root"));
        return;
    }
    let Some(file) = path.file_name() else {
        return;
    };
    let from = root.join(path);
    let to = root.join(dir).join(file);
    if from == to {
        return;
    }
    if to.starts_with(&from) {
        set_status_custom(nsh_core::t!("project_details.self_move"));
        return;
    }
    super::source::move_to_directory(from, Some(to));
}

pub(crate) fn transfer_to(batch: &Transfer, parent: &SharedString) -> bool {
    if tree_view::external(parent) {
        return false;
    }
    let Some((root, dir)) = tree_target(parent) else {
        return false;
    };
    if batch.root != root {
        set_status_custom(nsh_core::t!("tree_menu.same_root"));
        return false;
    }
    let entries: Vec<_> = batch
        .paths
        .iter()
        .filter_map(|p| Some((p.clone(), dir.join(p.file_name()?))))
        .collect();
    if entries.len() == 1 && entries[0].0 == entries[0].1 && batch.copy {
        begin(&batch.source, Edit::Duplicate);
        return false;
    }
    match transfer(&root, &entries, batch.copy) {
        Ok(()) => true,
        Err(error) => {
            set_status_custom(error.to_string());
            false
        }
    }
}

fn transfer(root: &Path, entries: &[(PathBuf, PathBuf)], copy: bool) -> CoreResult<()> {
    // A moved subtree may leave the indexed roots (e.g. into build/).
    // Refuse the entire operation before touching disk if a buffer would be lost.
    if !copy
        && super::project::has_dirty_path(|path| {
            entries
                .iter()
                .any(|(from, _)| path.starts_with(root.join(from)))
        })
    {
        return Err(CoreError::InvalidInput(nsh_core::t!("tree_menu.unsaved")));
    }
    let services = app_services();
    services
        .project
        .transfer_project_entries(root, entries, copy)?;
    if !copy {
        let pairs: Vec<_> = entries
            .iter()
            .map(|(a, b)| (root.join(a), root.join(b)))
            .collect();
        // Rebind open buffers before the filesystem rescan remaps by path.
        state().update(|s| {
            for (i, file) in s.files.iter_mut().enumerate() {
                let Some((to, suffix)) = pairs.iter().find_map(|(from, to)| {
                    file.full_path
                        .strip_prefix(from)
                        .ok()
                        .map(|r| (to, r.to_owned()))
                }) else {
                    continue;
                };
                let next = if suffix.as_os_str().is_empty() {
                    to.clone()
                } else {
                    to.join(suffix)
                };
                let old = std::mem::replace(&mut file.full_path, next.clone());
                s.navigation.rename(&old, &next);
                file.path = next
                    .strip_prefix(&s.project.root)
                    .unwrap_or(&next)
                    .to_string_lossy()
                    .replace('\\', "/")
                    .into();
                file.display_name = next
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
                    .into();
                file.language = super::editor::language_for_prefs(&next, &s.preferences);
                if let Some(pref) = s.formats.remove(&old) {
                    s.formats.insert(next.clone(), pref);
                }
                if let Some(pref) = s.groups.presentation.remove(&old) {
                    s.groups.presentation.insert(next.clone(), pref);
                }
                if s.open_tabs.contains(&i)
                    && let Some(text) = &file.content
                    && super::format::is_text(&next)
                {
                    if let Err(error) = services.lsp.close_document(&old) {
                        log::warn!("LSP close on move: {error}");
                    }
                    if let Err(error) = services.lsp.open_document(&next, file.language, text) {
                        log::warn!("LSP reopen on move: {error}");
                    }
                }
            }
        });
    }
    super::navigation::flush();
    model().update(|s| {
        s.chosen.clear();
        s.anchor = None;
    });
    super::project::refresh_workspace_tree_inner(&format!(
        "[fs] {}",
        nsh_core::t!("activity.transferred")
    ));
    if let Some((_, dest)) = entries.first()
        && let Some(index) = super::project::search_file_index(&root.join(dest))
    {
        select_file(index);
    }
    Ok(())
}

pub(crate) fn editing(id: &SharedString) -> bool {
    model().with(|s| s.input.as_ref().is_some_and(|(n, _)| n == id))
}
pub(crate) fn active_edit() -> Option<Edit> {
    model().with(|s| s.input.as_ref().map(|(_, op)| *op))
}
pub(crate) fn begin(id: &SharedString, op: Edit) {
    if tree_view::external(id) {
        return;
    }
    let Some((_, path)) = tree_target(id) else {
        return;
    };
    let Some(name) = path.file_name() else {
        return;
    };
    let name = name.to_string_lossy();
    let value = match op {
        Edit::Rename => name.into_owned(),
        Edit::Move => path.to_string_lossy().into_owned(),
        Edit::Duplicate => {
            let stem = path.file_stem().unwrap_or_default().to_string_lossy();
            format!("{stem} copy{}", &name[stem.len()..])
        }
    };
    state().update(|s| {
        s.rename_target = None;
        s.creating_entry = false;
        s.rename_draft = value;
        s.rename_error = None;
    });
    model().update(|s| s.input = Some((id.clone(), op)));
}
pub(crate) fn cancel() {
    model().update(|s| s.input = None);
}
pub(crate) fn submit() -> bool {
    let Some((id, op)) = model().with_untracked(|s| s.input.clone()) else {
        return false;
    };
    let Some((root, from)) = tree_target(&id) else {
        cancel();
        return true;
    };
    let draft = rename_draft();
    let next = PathBuf::from(draft.trim());
    if next.as_os_str().is_empty()
        || next
            .components()
            .any(|part| !matches!(part, Component::Normal(_)))
        || (op != Edit::Move && super::project::name_error(draft.trim()).is_some())
    {
        state().update(|s| s.rename_error = Some(nsh_core::t!("status.err_rename_failed").into()));
        return true;
    }
    let to = if op == Edit::Move {
        next
    } else {
        from.with_file_name(next)
    };
    if from == to && op != Edit::Duplicate {
        cancel_rename_tab();
        return true;
    }
    if let Err(error) = transfer(&root, &[(from, to)], op == Edit::Duplicate) {
        state().update(|s| s.rename_error = Some(error.to_string().into()));
    } else {
        cancel_rename_tab();
    }
    true
}

pub(crate) fn begin_delete(id: &SharedString) {
    let chosen = ids(id);
    if targets(&chosen, false).is_none() {
        set_status_custom(nsh_core::t!("tree_menu.same_root"));
        return;
    }
    model().update(|s| s.deletion = chosen);
    begin_delete_entry(id.to_string());
}
pub(crate) fn delete_list(rel: &str) -> String {
    model().with(|s| {
        if s.deletion.len() > 1 && s.deletion.iter().any(|id| id == rel) {
            s.deletion
                .iter()
                .map(|i| i.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        } else {
            rel.to_owned()
        }
    })
}
pub(super) fn cancel_delete() {
    model().update(|s| s.deletion.clear());
}
pub(super) fn delete(rel: &str) -> CoreResult<()> {
    let mut chosen = model().with_untracked(|s| s.deletion.clone());
    if !chosen.iter().any(|id| id == rel) {
        chosen = vec![rel.to_owned().into()];
    }
    let batch = targets(&chosen, false)
        .ok_or_else(|| CoreError::InvalidInput(nsh_core::t!("tree_menu.same_root")))?;
    if super::project::has_dirty_path(|p| {
        batch
            .paths
            .iter()
            .any(|from| p.starts_with(batch.root.join(from)))
    }) {
        return Err(CoreError::InvalidInput(nsh_core::t!("tree_menu.unsaved")));
    }
    app_services()
        .project
        .delete_project_entries(&batch.root, &batch.paths)?;
    model().update(|s| {
        s.chosen.clear();
        s.anchor = None;
        s.deletion.clear();
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_engine::{EngineConfig, Size};
    use nsh_testing::Headless;
    use std::time::Duration;

    #[component]
    fn Explorer() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        seed_sample_workspace_tree();
        crate::panels::project_tree::left_explorer_panel()
    }

    #[component]
    fn ManyRows() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        seed_sample_workspace_tree();
        state().update(|s| {
            for i in 0..3100 {
                let id: SharedString = format!("module{i:04}").into();
                s.tree_nodes.push(ProjectTreeNode {
                    id: id.clone(),
                    name: id,
                    parent_id: Some("".into()),
                    depth: 1,
                    is_dir: true,
                    root_path: None,
                    file_index: None,
                    language: None,
                    directory_role: None,
                    module_kind: None,
                    module_unloaded: false,
                    modified_ms: None,
                    member_line: None,
                    member_kind: None,
                    expandable: true,
                });
            }
            tree_view::changed(s);
        });
        crate::panels::project_tree::left_explorer_panel()
    }

    #[test]
    fn range_selection_keeps_the_editor_and_folder_rename_can_be_cancelled() -> Result<(), String> {
        let mut ui =
            Headless::start(EngineConfig::new(nsh_testing::windowed_root::<Explorer>())).unwrap();
        let index = "id:project-node:entry/src/Index.ets";
        let tools = "id:project-node:tools";
        ui.wait_for(index)?;
        ui.press(index)?;
        ui.press_key("shift+down")?;
        assert!(ui.screen().selected(index)?);
        assert!(ui.screen().selected(tools)?);
        ui.press_key("f2")?;
        ui.wait_for("id:tree-edit")?;
        ui.press_key("escape")?;
        ui.wait_for_gone("id:tree-edit", Duration::from_secs(1))?;
        ui.press("id:explorer.view")?;
        ui.wait_for("Project Files")?;
        ui.press("Open Files")?;
        ui.wait_for_gone(tools, Duration::from_secs(1))?;
        ui.wait_for(index)
    }

    #[test]
    fn tree_end_and_home_recycle_rows_and_retain_focus() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<ManyRows>());
        config.viewport = Size::new(px(440.), px(360.));
        let mut ui = Headless::start(config).unwrap();
        let first = "id:project-node:entry/src/Index.ets";
        let last = "id:project-node:README.md";
        ui.wait_for(first)?;
        ui.wait_for_gone(last, Duration::from_secs(1))?;
        ui.press(first)?;
        ui.press_key("end")?;
        ui.wait_for(last)?;
        assert!(ui.screen().selected(last)?);
        // NSH keeps cells around the old keyboard focus. Check the viewport
        // and a row between the two pages instead of assuming all cells recycle.
        let y = ui.screen().layout(last)?.unwrap().bounds.origin.y;
        assert!((px(40.)..px(360.)).contains(&y), "End at {y:?}");
        ui.wait_for_gone("id:project-node:module1500", Duration::from_secs(1))?;
        ui.press_key("up")?;
        assert!(ui.screen().selected("id:project-node:tools")?);
        ui.press_key("home")?;
        let root = "id:project-node:";
        ui.wait_for(root)?;
        assert!(ui.screen().selected(root)?);
        let y = ui.screen().layout(root)?.unwrap().bounds.origin.y;
        assert!((px(40.)..px(360.)).contains(&y), "Home at {y:?}");
        Ok(())
    }

    #[component]
    fn SafetyChecks() -> impl IntoElement {
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        seed_sample_workspace_tree();
        let entry = SharedString::from("entry");
        let index = SharedString::from("entry/src/Index.ets");
        let next = SharedString::from("entry/src/Another.ets");
        select(&index, false, false);
        let batch = drag(&index).unwrap();
        drop_into(&batch, &entry);
        assert!(source::draft().with_untracked(|d| d.to_directory && d.search_references));
        let directory = current_project_root().join("entry");
        assert_eq!(
            source::draft().with_untracked(|d| d.parameter.clone()),
            directory.display().to_string()
        );
        assert!(source::directory_options(false).contains(&directory.join("src")));
        source::edit("too".to_owned());
        assert_eq!(
            source::directory_options(false),
            [current_project_root().join("tools")]
        );
        source::update_references(false);
        assert!(source::draft().with_untracked(|d| d.preview.is_none() && !d.busy));
        source::reset();
        assert!(state().with_untracked(|s| {
            s.files
                .iter()
                .any(|f| f.full_path.ends_with(index.as_str()))
        }));
        select(&index, false, false);
        renamed(&index, &next);
        assert!(selected(&next, Some(0)));
        assert!(!selected(&index, Some(0)));
        let root = current_project_root();
        select(&entry, false, false);
        select(&index, false, true);
        assert_eq!(drag(&index).unwrap().paths, [PathBuf::from("entry")]);
        copy(&entry, false);
        assert!(cut(&entry));
        select(&"/libraries/0".into(), false, true);
        copy(&entry, true);
        assert!(!ready());
        assert!(drag(&"oh_modules/example/types.d.ets".into()).is_none());
        state().update(|s| s.files[0].dirty = true);
        let entries = [(PathBuf::from("entry"), PathBuf::from("build/entry"))];
        let error = transfer(&root, &entries, false).unwrap_err();
        assert!(matches!(error, CoreError::InvalidInput(_)));
        select(&entry, false, false);
        begin_delete(&entry);
        assert!(matches!(delete(&entry), Err(CoreError::InvalidInput(_))));
        cancel_delete_entry();
        state().update(|s| s.folders = vec![root, PathBuf::from("/samples/Other")]);
        let first = SharedString::from("0/entry");
        select(&first, false, false);
        select(&SharedString::from("1/other"), false, true);
        begin_delete(&first);
        assert!(!deleting_entry(&first));
        assert_eq!(status_message(), "Choose files in the same project root");
        text("checked")
    }
    #[test]
    fn nested_selection_and_unsaved_or_read_only_files_are_safe() -> Result<(), String> {
        let mut ui = Headless::start(EngineConfig::new(
            nsh_testing::windowed_root::<SafetyChecks>(),
        ))
        .unwrap();
        ui.wait_for("checked")
    }
}
