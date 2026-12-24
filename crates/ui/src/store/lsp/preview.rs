//! Unified Refactoring Preview workbench state. Workspace-edit and source-plan
//! previews share one selectable file tree and apply only accepted changes.
#![allow(dead_code)]
use super::*;
use open_deveco_core::{
    RefactorFilePreview, RefactorPreview, WorkspaceEdit, build_refactor_preview,
    build_source_plan_preview, selected_workspace_edit, source::SourcePlan,
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PreviewView {
    Diff,
    Before,
    After,
}

#[derive(Clone)]
enum PreviewAction {
    WorkspaceEdit {
        edit: WorkspaceEdit,
        expected_name: Option<String>,
        rename: Option<(String, String)>,
    },
    SourcePlan {
        plan: SourcePlan,
    },
}

#[derive(Clone)]
pub struct PreviewSession {
    pub title: String,
    pub preview: RefactorPreview,
    pub selected: BTreeSet<PathBuf>,
    pub active: usize,
    pub view: PreviewView,
    pub unified: bool,
    pub error: Option<SharedString>,
    action: PreviewAction,
}

impl PreviewSession {
    pub fn active_file(&self) -> Option<&RefactorFilePreview> {
        self.preview.files.get(self.active)
    }

    pub fn is_selected(&self, path: &Path) -> bool {
        self.selected.contains(path)
    }

    pub fn selected_count(&self) -> usize {
        self.selected.len()
    }
}

pub fn refactor_preview_visible() -> bool {
    state().with(|s| s.refactor_preview.is_some())
}

pub fn refactor_preview_session() -> Option<PreviewSession> {
    state().with(|s| s.refactor_preview.clone())
}

pub fn close_refactor_preview() {
    state().update(|s| s.refactor_preview = None);
}

fn resource_rename(edit: &WorkspaceEdit, old_name: &str) -> bool {
    !old_name.is_empty()
        && edit.file_edits.iter().any(|part| {
            part.file.parent().is_some_and(|p| p.ends_with("element"))
                && part.file.iter().any(|p| p == "resources")
        })
}

/// Resolve pre-edit document text for a workspace edit preview.
pub(crate) fn sources_for_edit(edit: &WorkspaceEdit) -> BTreeMap<PathBuf, String> {
    if let Some(snapshot) = &edit.snapshot {
        return snapshot
            .documents
            .iter()
            .map(|(path, (_, text))| (path.clone(), text.clone()))
            .collect();
    }
    let project = app_services().project;
    edit.file_edits
        .iter()
        .filter_map(|file| {
            let open = state().with_untracked(|s| {
                s.files
                    .iter()
                    .find(|entry| entry.full_path == file.file)
                    .and_then(|entry| entry.content.as_ref().map(|text| text.to_string()))
            });
            open.or_else(|| project.read_project_file(&file.file).ok())
                .map(|text| (file.file.clone(), text))
        })
        .collect()
}

fn read_only_check() -> impl Fn(&Path) -> bool {
    |path: &Path| state().with_untracked(|s| crate::store::source::blocked(s, path))
}

pub fn open_refactor_preview_workspace(
    title: String,
    old_name: String,
    new_name: String,
    edit: WorkspaceEdit,
    sources: BTreeMap<PathBuf, String>,
) {
    let read_only = read_only_check();
    let preview = build_refactor_preview(&title, &old_name, &new_name, &edit, &sources, &read_only);
    let selected: BTreeSet<PathBuf> = preview
        .files
        .iter()
        .filter(|file| !file.is_conflicted())
        .map(|file| file.path.clone())
        .collect();
    let expected_name = resource_rename(&edit, &old_name).then_some(old_name.clone());
    let rename = (old_name != new_name).then(|| (old_name.clone(), new_name.clone()));
    state().update(|s| {
        s.refactoring = None;
        s.plugin_preview = None;
        s.editing_symbol = false;
        s.rename_symbol_error = None;
        s.refactor_preview = Some(PreviewSession {
            title,
            preview,
            selected,
            active: 0,
            view: PreviewView::Diff,
            unified: false,
            error: None,
            action: PreviewAction::WorkspaceEdit {
                edit,
                expected_name,
                rename,
            },
        });
    });
}

pub fn open_refactor_preview_source(title: String, plan: SourcePlan) {
    let read_only = read_only_check();
    let preview = build_source_plan_preview(&title, &plan, &read_only);
    let selected: BTreeSet<PathBuf> = preview
        .files
        .iter()
        .filter(|file| !file.is_conflicted())
        .map(|file| file.path.clone())
        .collect();
    state().update(|s| {
        s.refactor_preview = Some(PreviewSession {
            title,
            preview,
            selected,
            active: 0,
            view: PreviewView::Diff,
            unified: false,
            error: None,
            action: PreviewAction::SourcePlan { plan },
        });
    });
}

pub fn select_refactor_preview_file(index: usize) {
    state().update(|s| {
        if let Some(session) = s.refactor_preview.as_mut()
            && index < session.preview.files.len()
        {
            session.active = index;
        }
    });
}

pub fn set_refactor_preview_file_selected(path: &Path, selected: bool) {
    state().update(|s| {
        if let Some(session) = s.refactor_preview.as_mut() {
            let conflicted = session
                .preview
                .files
                .iter()
                .find(|file| file.path == path)
                .is_none_or(|file| file.is_conflicted());
            if conflicted {
                return;
            }
            if selected {
                session.selected.insert(path.to_owned());
            } else {
                session.selected.remove(path);
            }
            session.error = None;
        }
    });
}

pub fn set_refactor_preview_view(view: PreviewView) {
    state().update(|s| {
        if let Some(session) = s.refactor_preview.as_mut() {
            session.view = view;
        }
    });
}

pub fn toggle_refactor_preview_unified() {
    state().update(|s| {
        if let Some(session) = s.refactor_preview.as_mut() {
            session.unified = !session.unified;
        }
    });
}

pub fn select_all_refactor_preview(selected: bool) {
    state().update(|s| {
        if let Some(session) = s.refactor_preview.as_mut() {
            if selected {
                session.selected = session
                    .preview
                    .files
                    .iter()
                    .filter(|file| !file.is_conflicted())
                    .map(|file| file.path.clone())
                    .collect();
            } else {
                session.selected.clear();
            }
            session.error = None;
        }
    });
}

pub fn refactor_preview_can_apply() -> bool {
    state().with(|s| {
        s.refactor_preview
            .as_ref()
            .is_some_and(|session| !session.selected.is_empty())
    })
}

pub fn apply_refactor_preview_selected() {
    let ui = state();
    let Some(session) = ui.with_untracked(|s| s.refactor_preview.clone()) else {
        return;
    };
    let conflicted: BTreeSet<PathBuf> = session
        .preview
        .files
        .iter()
        .filter(|file| file.is_conflicted())
        .map(|file| file.path.clone())
        .collect();
    let selected: BTreeSet<PathBuf> = session
        .selected
        .iter()
        .filter(|path| !conflicted.contains(*path))
        .cloned()
        .collect();
    if selected.is_empty() {
        let message: SharedString = nsh_core::t!("refactor.no_selected").into();
        ui.update(|s| {
            if let Some(session) = s.refactor_preview.as_mut() {
                session.error = Some(message);
            }
        });
        return;
    }
    let services = app_services();
    match session.action.clone() {
        PreviewAction::WorkspaceEdit {
            edit,
            expected_name,
            rename,
        } => {
            let filtered = selected_workspace_edit(&edit, &selected);
            if filtered.is_empty() {
                let message: SharedString = nsh_core::t!("refactor.no_selected").into();
                ui.update(|s| {
                    if let Some(session) = s.refactor_preview.as_mut() {
                        session.error = Some(message);
                    }
                });
                return;
            }
            match super::apply_preview_workspace_edit(
                &services,
                filtered,
                &session.title,
                expected_name.as_deref(),
            ) {
                Ok(count) => {
                    ui.update(|s| {
                        s.refactor_preview = None;
                        s.refactoring = None;
                        s.plugin_preview = None;
                        if let Some((old_name, new_name)) = &rename {
                            s.editing_symbol = false;
                            s.rename_symbol_error = None;
                            s.status_message = StatusText::Custom(
                                format!(
                                    "{}: {old_name} -> {new_name} ({count})",
                                    nsh_core::t!("status.renamed_symbol")
                                )
                                .into(),
                            );
                        } else {
                            s.status_message = StatusText::Custom(
                                format!("{} · {count}", nsh_core::t!("refactor.applied")).into(),
                            );
                        }
                    });
                    if rename.is_some() {
                        Query::References.cancel();
                        crate::projects::after_render(|| {
                            crate::plugins::EditorTarget::active().focus_source();
                        });
                    }
                }
                Err(error) => {
                    let message: SharedString = if error == nsh_core::t!("refactor.stale") {
                        error.into()
                    } else {
                        format!("{}: {error}", nsh_core::t!("refactor.apply_failed")).into()
                    };
                    ui.update(|s| {
                        if let Some(session) = s.refactor_preview.as_mut() {
                            session.error = Some(message);
                        }
                    });
                }
            }
        }
        PreviewAction::SourcePlan { plan } => {
            let filtered = SourcePlan {
                changes: plan
                    .changes
                    .iter()
                    .filter(|change| selected.contains(&change.path))
                    .cloned()
                    .collect(),
                rename: plan.rename.clone(),
                resource: None,
            };
            match crate::store::source::apply_preview_plan(filtered, &session.title) {
                Ok(count) => {
                    ui.update(|s| {
                        s.refactor_preview = None;
                        s.status_message = StatusText::Custom(
                            format!("{} · {count}", nsh_core::t!("refactor.applied")).into(),
                        );
                    });
                }
                Err(error) => {
                    let message: SharedString = if error == nsh_core::t!("refactor.stale") {
                        error.into()
                    } else {
                        format!("{}: {error}", nsh_core::t!("refactor.apply_failed")).into()
                    };
                    ui.update(|s| {
                        if let Some(session) = s.refactor_preview.as_mut() {
                            session.error = Some(message);
                        }
                    });
                }
            }
        }
    }
}

/// Approximate added/removed line counts for the file tree.
pub fn refactor_diff_counts(before: &str, after: &str) -> (usize, usize) {
    if before == after {
        return (0, 0);
    }
    let input = imara_diff::InternedInput::new(before, after);
    let mut diff = imara_diff::Diff::compute(imara_diff::Algorithm::Histogram, &input);
    diff.postprocess_lines(&input);
    let mut added = 0usize;
    let mut removed = 0usize;
    for hunk in diff.hunks() {
        removed += hunk.before.end.saturating_sub(hunk.before.start) as usize;
        added += hunk.after.end.saturating_sub(hunk.after.start) as usize;
    }
    (added, removed)
}
