//! Workspace refactorings are single, bounded undo/redo units. Ordinary
//! edits to a participating buffer invalidate only that file; compatible files
//! can still be undone and conflicts are reported explicitly.
use super::*;
use std::collections::VecDeque;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UndoReport {
    pub undone: usize,
    pub conflicts: Vec<PathBuf>,
}

#[derive(Clone)]
pub struct Prompt {
    pub label: String,
    pub files: Vec<PathBuf>,
    pub conflicts: Vec<PathBuf>,
    pub result: Option<UndoReport>,
}

#[derive(Clone, Default)]
pub(in crate::store) struct History {
    past: VecDeque<PluginUndo>,
    future: Vec<PluginUndo>,
}

impl History {
    pub(super) fn record(&mut self, batch: PluginUndo) {
        self.future.clear();
        self.past.push_back(batch);
        let mut size: usize = self.past.iter().map(batch_size).sum();
        while self.past.len() > 1 && (self.past.len() > 20 || size > 16 * 1024 * 1024) {
            size -= batch_size(&self.past.pop_front().unwrap());
        }
    }

    // A save establishes a new disk baseline for both sides of *every*
    // step touching this file, including entries on the redo branch.
    pub(in crate::store) fn saved(&mut self, path: &Path, source: &SharedString) {
        for batch in self.past.iter_mut().chain(&mut self.future) {
            for change in batch.changes.iter_mut().filter(|c| c.path == path) {
                change.was_dirty = change.before != *source;
                change.after_dirty = change.after != *source;
            }
        }
    }

    pub(in crate::store) fn contains(&self, path: &Path) -> bool {
        self.past
            .iter()
            .chain(&self.future)
            .any(|batch| batch.contains(path))
    }

    pub(in crate::store) fn rebind(&mut self, files: &[FileEntry]) -> bool {
        self.past
            .iter_mut()
            .chain(&mut self.future)
            .all(|batch| batch.rebind(files))
    }

    fn pending_label(&self, s: &IdeState) -> Option<(String, Vec<PathBuf>)> {
        let batch = self.past.back()?;
        if s.screen != AppScreen::Workspace || s.project.root != batch.root {
            return None;
        }
        let mut files = Vec::new();
        for change in &batch.changes {
            if !files.contains(&change.path) {
                files.push(change.path.clone());
            }
        }
        Some((batch.label.clone(), files))
    }
}

fn batch_size(batch: &PluginUndo) -> usize {
    batch
        .changes
        .iter()
        .map(|c| c.before.len() + c.after.len())
        .sum()
}

fn buffer_compatible(s: &IdeState, b: &PluginBuffer) -> bool {
    if b.disk {
        if let Some(file) = s
            .files
            .get(b.index)
            .filter(|file| file.full_path == b.path && s.open_tabs.contains(&b.index))
        {
            return !file.dirty && file.content.as_deref() == Some(b.after.as_str());
        }
        return !s.files.iter().enumerate().any(|(index, file)| {
            file.full_path == b.path
                && (s.open_tabs.contains(&index) || file.dirty)
                && file.content.as_deref() != Some(b.after.as_str())
        });
    }
    !crate::store::source::blocked(s, &b.path)
        && s.open_tabs.contains(&b.index)
        && s.files
            .get(b.index)
            .is_some_and(|file| file.full_path == b.path && file.content.as_ref() == Some(&b.after))
}

fn can_replay(batch: &PluginUndo, s: &IdeState, generation: u64) -> bool {
    s.screen == AppScreen::Workspace
        && s.project.root == batch.root
        && batch.generation == generation
        && batch.changes.iter().all(|b| {
            if b.disk {
                if let Some(file) = s
                    .files
                    .get(b.index)
                    .filter(|file| file.full_path == b.path && s.open_tabs.contains(&b.index))
                {
                    return !file.dirty && file.content.as_deref() == Some(b.before.as_str());
                }
                return !s.files.iter().enumerate().any(|(index, file)| {
                    file.full_path == b.path
                        && (s.open_tabs.contains(&index) || file.dirty)
                        && file.content.as_deref() != Some(b.before.as_str())
                });
            }
            s.files.get(b.index).is_some_and(|f| {
                f.full_path == b.path
                    && if s.open_tabs.contains(&b.index) {
                        f.content.as_ref() == Some(&b.before)
                    } else {
                        !b.was_open && !f.dirty && f.content.is_none() && batch.inventory.is_some()
                    }
            })
        })
}

pub(super) fn editor_history_available(redo: bool) -> bool {
    state().with(|s| {
        let Some(history) = s.plugin_undo.as_ref() else {
            return false;
        };
        let batch = if redo {
            history.future.last()
        } else {
            history.past.back()
        };
        batch.is_some_and(|b| {
            !matches!(b.origin, EditOrigin::Workspace)
                && b.changes
                    .iter()
                    .any(|c| s.active_file_index == Some(c.index))
        })
    }) && (if redo {
        can_redo_plugin_workspace_edit()
    } else {
        can_undo_plugin_workspace_edit()
    })
}

pub(crate) fn can_undo_kit() -> bool {
    state().with(|s| {
        s.plugin_undo
            .as_ref()
            .and_then(|h| h.past.back())
            .is_some_and(|b| matches!(b.origin, EditOrigin::Kit) && b.available(s))
    })
}

pub fn can_undo_plugin_workspace_edit() -> bool {
    state().with(|s| {
        s.plugin_undo
            .as_ref()
            .and_then(|h| h.past.back())
            .is_some_and(|b| {
                s.screen == AppScreen::Workspace
                    && s.project.root == b.root
                    && b.changes.iter().any(|change| buffer_compatible(s, change))
            })
    })
}

pub fn can_redo_plugin_workspace_edit() -> bool {
    let generation = app_services().plugins.catalog().generation;
    state().with(|s| {
        s.plugin_undo
            .as_ref()
            .and_then(|h| h.future.last())
            .is_some_and(|b| can_replay(b, s, generation))
    })
}

pub fn undo_prompt_visible() -> bool {
    state().with(|s| s.undo_prompt.is_some())
}

pub fn undo_prompt() -> Option<Prompt> {
    state().with(|s| s.undo_prompt.clone())
}

pub fn cancel_undo_prompt() {
    state().update(|s| s.undo_prompt = None);
}

/// Show an Affected Files confirmation for multi-file workspace refactors.
/// Single-file edits keep the direct keyboard/undo path.
pub fn request_undo_plugin_workspace_edit() {
    let ui = state();
    let pending = ui.with_untracked(|s| {
        let history = s.plugin_undo.as_ref()?;
        history.pending_label(s)
    });
    let Some((label, files)) = pending else {
        return;
    };
    if files.len() <= 1 {
        undo_plugin_workspace_edit();
        return;
    }
    let label = if label.trim().is_empty() {
        nsh_core::t!("refactor.workspace_edit_label").to_string()
    } else {
        label
    };
    ui.update(|s| {
        s.undo_prompt = Some(Prompt {
            label,
            files,
            conflicts: Vec::new(),
            result: None,
        });
    });
}

pub fn confirm_undo_prompt() {
    let ui = state();
    let report = undo_plugin_workspace_edit_with_report();
    ui.update(|s| {
        let Some(prompt) = s.undo_prompt.as_mut() else {
            return;
        };
        if report.conflicts.is_empty() {
            s.undo_prompt = None;
        } else {
            prompt.conflicts = report.conflicts.clone();
            prompt.result = Some(report.clone());
        }
    });
}

fn conflict_status(conflicts: &[PathBuf]) {
    if conflicts.is_empty() {
        return;
    }
    let names = conflicts
        .iter()
        .map(|path| path.display().to_string())
        .collect::<Vec<_>>()
        .join(", ");
    set_status_custom(format!(
        "{}: {names}",
        nsh_core::t!("refactor.undo_conflicts")
    ));
}

/// Undo compatible files from the latest workspace refactoring and report
/// files whose buffers or disk contents changed since it was applied.
pub fn undo_plugin_workspace_edit_with_report() -> UndoReport {
    let services = app_services();
    let batch = state().with_untracked(|s| {
        let history = s.plugin_undo.as_ref()?;
        let batch = history.past.back()?;
        if s.screen != AppScreen::Workspace || s.project.root != batch.root {
            return None;
        }
        Some(batch.clone())
    });
    let Some(batch) = batch else {
        let conflicts = state().with_untracked(|s| {
            s.plugin_undo
                .as_ref()
                .and_then(|history| history.past.back())
                .map(|batch| batch.changes.iter().map(|c| c.path.clone()).collect())
                .unwrap_or_default()
        });
        return UndoReport {
            undone: 0,
            conflicts,
        };
    };
    let mut compatible: Vec<PluginBuffer> = Vec::new();
    let mut conflicts: Vec<PathBuf> = Vec::new();
    let mut disk_writes: Vec<(PathBuf, String)> = Vec::new();
    for change in &batch.changes {
        let ok = if change.disk {
            let open = state().with_untracked(|s| {
                s.files
                    .get(change.index)
                    .filter(|file| {
                        file.full_path == change.path && s.open_tabs.contains(&change.index)
                    })
                    .map(|file| (file.content.clone(), file.dirty))
            });
            match open {
                Some((content, dirty)) => {
                    !dirty && content.as_deref() == Some(change.after.as_str())
                }
                None => services
                    .project
                    .read_project_file(&change.path)
                    .is_ok_and(|text| text.as_str() == change.after.as_str()),
            }
        } else {
            state().with_untracked(|s| buffer_compatible(s, change))
        };
        if ok {
            if change.disk {
                disk_writes.push((change.path.clone(), change.before.to_string()));
            }
            compatible.push(change.clone());
        } else {
            conflicts.push(change.path.clone());
        }
    }
    if compatible.is_empty() {
        conflict_status(&conflicts);
        return UndoReport {
            undone: 0,
            conflicts,
        };
    }
    let mut written: Vec<(PathBuf, String)> = Vec::new();
    for (path, before) in &disk_writes {
        let original = services.project.read_project_file(path).unwrap_or_default();
        if services.project.write_project_file(path, before).is_err() {
            for (prev_path, prev_text) in written.iter().rev() {
                let _ = services.project.write_project_file(prev_path, prev_text);
            }
            let mut all_conflicts = conflicts;
            all_conflicts.push(path.clone());
            conflict_status(&all_conflicts);
            return UndoReport {
                undone: 0,
                conflicts: all_conflicts,
            };
        }
        written.push((path.clone(), original));
    }
    let undone_batch = PluginUndo {
        changes: compatible.clone(),
        ..batch.clone()
    };
    let all_undone = conflicts.is_empty();
    let mut batch_syncs = Vec::new();
    state().update(|s| {
        batch_syncs = undone_batch.commit(s, true);
        undone_batch.notify(&services, s);
        if let Some(history) = s.plugin_undo.as_mut() {
            if all_undone {
                history.past.pop_back();
                history.future.push(batch.clone());
            } else if let Some(last) = history.past.back_mut() {
                last.changes
                    .retain(|change| !compatible.iter().any(|done| done.path == change.path));
                history.future.clear();
            }
        }
    });
    crate::store::debug::apply_breakpoint_edit_syncs(batch_syncs);
    if !conflicts.is_empty() {
        conflict_status(&conflicts);
    }
    crate::store::inspection::changed();
    UndoReport {
        undone: compatible.len(),
        conflicts,
    }
}

pub fn undo_plugin_workspace_edit() -> bool {
    undo_plugin_workspace_edit_with_report().undone > 0
}

pub fn redo_plugin_workspace_edit() -> bool {
    if !can_redo_plugin_workspace_edit() {
        return false;
    }
    let services = app_services();
    let batch = state().with(|s| {
        s.plugin_undo
            .as_ref()
            .and_then(|history| history.future.last().cloned())
    });
    let Some(batch) = batch else {
        return false;
    };
    let validation = state().with(|s| {
        let mut documents = std::collections::BTreeMap::new();
        if let Some(inventory) = batch.inventory {
            for change in batch
                .changes
                .iter()
                .filter(|c| !c.disk && !s.open_tabs.contains(&c.index))
            {
                documents.insert(change.path.clone(), (-inventory, change.before.to_string()));
            }
        }
        WorkspaceEdit {
            snapshot: Some(std::sync::Arc::new(WorkspaceEditSnapshot {
                root: Some(batch.root.clone()),
                generation: batch.generation,
                inventory_revision: batch.inventory,
                documents,
            })),
            ..Default::default()
        }
    });
    if services.lsp.validate_workspace_edit(&validation).is_err()
        || !can_redo_plugin_workspace_edit()
    {
        state().update(|s| {
            if let Some(history) = s.plugin_undo.as_mut() {
                history.future.clear();
            }
            s.status_message = StatusText::Key("refactor.stale");
        });
        return false;
    }
    let mut written: Vec<(PathBuf, String)> = Vec::new();
    for change in batch.changes.iter().filter(|change| change.disk) {
        let open = state().with_untracked(|s| {
            s.files
                .get(change.index)
                .filter(|file| file.full_path == change.path && s.open_tabs.contains(&change.index))
                .map(|file| (file.content.clone(), file.dirty))
        });
        let ok = match open {
            Some((content, dirty)) => !dirty && content.as_deref() == Some(change.before.as_str()),
            None => services
                .project
                .read_project_file(&change.path)
                .is_ok_and(|text| text.as_str() == change.before.as_str()),
        };
        if !ok {
            state().update(|s| {
                if let Some(history) = s.plugin_undo.as_mut() {
                    history.future.clear();
                }
                s.status_message = StatusText::Key("refactor.stale");
            });
            return false;
        }
        let original = services
            .project
            .read_project_file(&change.path)
            .unwrap_or_default();
        if services
            .project
            .write_project_file(&change.path, &change.after)
            .is_err()
        {
            for (path, text) in written.iter().rev() {
                let _ = services.project.write_project_file(path, text);
            }
            state().update(|s| {
                if let Some(history) = s.plugin_undo.as_mut() {
                    history.future.clear();
                }
                s.status_message = StatusText::Key("refactor.stale");
            });
            return false;
        }
        written.push((change.path.clone(), original));
    }
    let mut bp_syncs = Vec::new();
    state().update(|s| {
        let Some(batch) = ({
            let Some(history) = s.plugin_undo.as_mut() else {
                return;
            };
            history.future.pop()
        }) else {
            return;
        };
        bp_syncs = batch.commit(s, false);
        batch.notify(&services, s);
        if let Some(history) = s.plugin_undo.as_mut() {
            history.past.push_back(batch);
        }
    });
    crate::store::debug::apply_breakpoint_edit_syncs(bp_syncs);
    crate::store::inspection::changed();
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn saving_any_step_rebases_both_history_stacks() {
        let path = PathBuf::from("price.ts");
        let batch = |before: &'static str, after: &'static str| PluginUndo {
            root: PathBuf::new(),
            generation: 1,
            inventory: None,
            origin: EditOrigin::Workspace,
            label: String::new(),
            changes: vec![PluginBuffer {
                index: 0,
                path: path.clone(),
                before: before.into(),
                after: after.into(),
                was_dirty: false,
                after_dirty: true,
                was_open: true,
                disk: false,
            }],
        };
        let mut history = History::default();
        history.record(batch("a", "b"));
        history.record(batch("b", "c"));
        history.saved(&path, &"c".into());
        let dirty = |b: &PluginUndo| (b.changes[0].was_dirty, b.changes[0].after_dirty);
        assert_eq!(dirty(&history.past[0]), (true, true));
        assert_eq!(dirty(&history.past[1]), (true, false));
        history.future.push(history.past.pop_back().unwrap());
        history.saved(&path, &"b".into());
        assert_eq!(dirty(&history.past[0]), (true, false));
        assert_eq!(dirty(&history.future[0]), (false, true));
    }

    #[test]
    fn new_edits_drop_the_redo_branch_and_cap_history() {
        let mut history = History::default();
        for n in 0..24 {
            history.record(PluginUndo {
                root: PathBuf::new(),
                changes: Vec::new(),
                generation: n,
                inventory: None,
                origin: EditOrigin::Workspace,
                label: String::new(),
            });
        }
        assert_eq!(history.past.front().unwrap().generation, 4);
        let last = history.past.pop_back().unwrap();
        history.future.push(last.clone());
        history.record(last);
        assert!(history.future.is_empty());
    }

    #[test]
    fn rebind_keeps_disk_only_changes_without_a_buffer_index() {
        let mut history = History::default();
        history.record(PluginUndo {
            root: PathBuf::new(),
            changes: vec![PluginBuffer {
                index: usize::MAX,
                path: PathBuf::from("closed.ets"),
                before: "a".into(),
                after: "b".into(),
                was_dirty: false,
                after_dirty: true,
                was_open: false,
                disk: true,
            }],
            generation: 1,
            inventory: None,
            origin: EditOrigin::Workspace,
            label: "Rename".into(),
        });
        assert!(history.rebind(&[FileEntry {
            full_path: PathBuf::from("other.ets"),
            path: "other.ets".into(),
            display_name: "other.ets".into(),
            language: LanguageId::ArkTs,
            content: None,
            dirty: false,
            pinned: false,
        }]));
    }

    #[test]
    fn plugin_undo_and_redo_migrate_source_breakpoints_in_open_and_closed_files() {
        let open_before = SharedString::from("a\nb\nlet target = 1;\nc\n");
        let open_after = SharedString::from("import x;\n\na\nb\nlet target = 1;\nc\n");
        let closed_before = SharedString::from("c1\nc2\nc3\n");
        let closed_after = SharedString::from("header\nc1\nc2\nc3\n");
        let open_path = PathBuf::from("src/Index.ets");
        let closed_path = PathBuf::from("src/Lib.ets");
        let mut s = IdeState {
            screen: AppScreen::Workspace,
            files: vec![
                FileEntry {
                    path: "src/Index.ets".into(),
                    full_path: open_path.clone(),
                    display_name: "Index.ets".into(),
                    content: Some(open_before.clone()),
                    language: LanguageId::ArkTs,
                    dirty: false,
                    pinned: false,
                },
                FileEntry {
                    path: "src/Lib.ets".into(),
                    full_path: closed_path.clone(),
                    display_name: "Lib.ets".into(),
                    content: None,
                    language: LanguageId::ArkTs,
                    dirty: false,
                    pinned: false,
                },
            ],
            open_tabs: vec![0],
            active_file_index: Some(0),
            breakpoints: vec![
                SourceBreakpoint {
                    file: open_path.clone(),
                    line: 3,
                    condition: Some("target > 0".into()),
                    ..Default::default()
                },
                SourceBreakpoint {
                    file: closed_path.clone(),
                    line: 2,
                    log_message: Some("lib".into()),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let batch = PluginUndo {
            origin: EditOrigin::Workspace,
            generation: 1,
            root: PathBuf::new(),
            inventory: None,
            label: "Refactor".into(),
            changes: vec![
                PluginBuffer {
                    index: 0,
                    path: open_path,
                    before: open_before,
                    after: open_after,
                    was_dirty: false,
                    after_dirty: true,
                    was_open: true,
                    disk: false,
                },
                PluginBuffer {
                    index: 1,
                    path: closed_path,
                    before: closed_before,
                    after: closed_after,
                    was_dirty: false,
                    after_dirty: true,
                    was_open: false,
                    disk: true,
                },
            ],
        };
        assert_eq!(batch.commit(&mut s, false).len(), 2);
        assert_eq!(s.breakpoints[0].line, 5);
        assert_eq!(s.breakpoints[1].line, 3);
        assert_eq!(batch.commit(&mut s, true).len(), 2);
        assert_eq!(s.breakpoints[0].line, 3);
        assert_eq!(s.breakpoints[0].condition.as_deref(), Some("target > 0"));
        assert_eq!(s.breakpoints[1].line, 2);
        assert_eq!(s.breakpoints[1].log_message.as_deref(), Some("lib"));
        assert_eq!(batch.commit(&mut s, false).len(), 2);
        assert_eq!(s.breakpoints[0].line, 5);
        assert_eq!(s.breakpoints[1].line, 3);
    }
}
