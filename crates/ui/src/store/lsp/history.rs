//! Workspace refactorings are single, bounded undo/redo units. Ordinary
//! edits to a participating buffer invalidate the transaction history.
use super::*;
use std::collections::VecDeque;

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
}

fn batch_size(batch: &PluginUndo) -> usize {
    batch
        .changes
        .iter()
        .map(|c| c.before.len() + c.after.len())
        .sum()
}

fn can_replay(batch: &PluginUndo, s: &IdeState, generation: u64) -> bool {
    s.screen == AppScreen::Workspace
        && s.project.root == batch.root
        && batch.generation == generation
        && batch.changes.iter().all(|b| {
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
            .is_some_and(|b| b.available(s))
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

pub fn undo_plugin_workspace_edit() -> bool {
    if !can_undo_plugin_workspace_edit() {
        return false;
    }
    let services = app_services();
    state().update(|s| {
        let batch = s.plugin_undo.as_mut().unwrap().past.pop_back().unwrap();
        batch.commit(s, true);
        batch.notify(&services, s);
        s.plugin_undo.as_mut().unwrap().future.push(batch);
    });
    crate::store::inspection::changed();
    true
}

pub fn redo_plugin_workspace_edit() -> bool {
    if !can_redo_plugin_workspace_edit() {
        return false;
    }
    let services = app_services();
    let validation = state().with(|s| {
        let batch = s.plugin_undo.as_ref().unwrap().future.last().unwrap();
        let documents = batch
            .changes
            .iter()
            .filter(|c| !s.open_tabs.contains(&c.index))
            .map(|c| {
                (
                    c.path.clone(),
                    (
                        -batch.inventory.expect("closed file revision"),
                        c.before.to_string(),
                    ),
                )
            })
            .collect();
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
    state().update(|s| {
        let batch = s.plugin_undo.as_mut().unwrap().future.pop().unwrap();
        batch.commit(s, false);
        batch.notify(&services, s);
        s.plugin_undo.as_mut().unwrap().past.push_back(batch);
    });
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
            changes: vec![PluginBuffer {
                index: 0,
                path: path.clone(),
                before: before.into(),
                after: after.into(),
                was_dirty: false,
                after_dirty: true,
                was_open: true,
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
            });
        }
        assert_eq!(history.past.front().unwrap().generation, 4);
        let last = history.past.pop_back().unwrap();
        history.future.push(last.clone());
        history.record(last);
        assert!(history.future.is_empty());
    }
}
