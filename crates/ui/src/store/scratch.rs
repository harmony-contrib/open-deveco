//! Scratch files live outside the workspace and are managed by the project
//! service. UI keeps only the dialog draft and the displayed list.
use super::*;
use crate::services::app_services;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Create,
    Rename { path: PathBuf },
    Delete { path: PathBuf, name: String },
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ScratchDialog {
    pub(crate) action: Option<Action>,
    pub(crate) draft: String,
    pub(crate) error: Option<SharedString>,
}

pub(crate) fn dialog_open() -> bool {
    state().with(|s| s.scratch_dialog.action.is_some())
}

pub(crate) fn action() -> Option<Action> {
    state().with(|s| s.scratch_dialog.action.clone())
}

pub(crate) fn draft() -> String {
    state().with(|s| s.scratch_dialog.draft.clone())
}

pub(crate) fn error() -> Option<SharedString> {
    state().with(|s| s.scratch_dialog.error.clone())
}

pub(crate) fn set_draft(next: String) {
    state().update(|s| {
        s.scratch_dialog.draft = next;
        s.scratch_dialog.error = None;
    });
}

pub(crate) fn close() {
    state().update(|s| s.scratch_dialog = Default::default());
}

pub(crate) fn open_create() {
    state().update(|s| {
        s.scratch_dialog = ScratchDialog {
            action: Some(Action::Create),
            draft: "scratch.ets".into(),
            error: None,
        };
    });
}

pub(crate) fn open_rename(name: &str, path: PathBuf) {
    state().update(|s| {
        s.scratch_dialog = ScratchDialog {
            action: Some(Action::Rename { path }),
            draft: name.to_owned(),
            error: None,
        };
    });
}

pub(crate) fn open_delete(name: &str, path: PathBuf) {
    state().update(|s| {
        s.scratch_dialog = ScratchDialog {
            action: Some(Action::Delete {
                path,
                name: name.to_owned(),
            }),
            draft: name.to_owned(),
            error: None,
        };
    });
}

pub(crate) fn refresh() {
    let files = app_services()
        .project
        .list_scratch_files()
        .map_err(|e| e.to_string());
    apply_refresh(files);
}

/// Non-blocking scratch listing used during async project opening.
pub(crate) fn refresh_async() {
    let project = app_services().project;
    crate::plugins::background_task(
        move |_| project.list_scratch_files().map_err(|e| e.to_string()),
        apply_refresh,
    );
}

fn apply_refresh(files: Result<Vec<ScratchFile>, String>) {
    let changed = match files {
        Ok(files) => {
            if state().with_untracked(|s| s.scratches == files) {
                false
            } else {
                state().update(|s| s.scratches = files);
                true
            }
        }
        Err(error) => {
            log::warn!("Failed to list scratch files: {error}");
            false
        }
    };
    if changed {
        super::tree_view::refresh_revision();
    }
}

pub(crate) fn list_entry(name: &str) -> Option<ScratchFile> {
    state().with(|s| s.scratches.iter().find(|file| file.name == name).cloned())
}

/// Scratch files are editable even though they live outside workspace roots.
pub(crate) fn is_scratch(s: &IdeState, path: &std::path::Path) -> bool {
    s.scratches.iter().any(|file| file.path == path)
}

pub(crate) fn open(name: &str) {
    let file = state().with(|s| s.scratches.iter().find(|file| file.name == name).cloned());
    let Some(file) = file else {
        return;
    };
    super::editor::open_diagnostic_location(file.path, 1, 1);
}

fn name_error(name: &str) -> Option<SharedString> {
    let name = name.trim();
    if name.is_empty() {
        return Some(nsh_core::t!("scratch.empty_name").into());
    }
    if name == "."
        || name == ".."
        || name.contains(['/', '\\', '\0'])
        || name.chars().any(char::is_control)
    {
        return Some(nsh_core::t!("scratch.invalid_name").into());
    }
    None
}

/// Apply a Create/Rename/Delete action. Deletion refuses dirty open buffers
/// before touching disk and closes clean tabs afterwards.
pub(crate) fn confirm() -> bool {
    let action = action();
    let Some(action) = action else {
        return true;
    };
    match action {
        Action::Create => {
            let draft = draft();
            if let Some(error) = name_error(&draft) {
                state().update(|s| s.scratch_dialog.error = Some(error));
                return false;
            }
            let services = app_services();
            match services.project.create_scratch_file(draft.trim()) {
                Ok(file) => {
                    close();
                    refresh();
                    open(&file.name);
                    true
                }
                Err(error) => {
                    state().update(|s| {
                        s.scratch_dialog.error = Some(error.to_string().into());
                    });
                    false
                }
            }
        }
        Action::Rename { path, .. } => {
            let draft = draft();
            if let Some(error) = name_error(&draft) {
                state().update(|s| s.scratch_dialog.error = Some(error));
                return false;
            }
            match app_services()
                .project
                .rename_scratch_file(&path, draft.trim())
            {
                Ok(file) => {
                    close();
                    state().update(|s| {
                        for scratch in &mut s.scratches {
                            if scratch.path == path {
                                scratch.clone_from(&file);
                            }
                        }
                        for entry in &mut s.files {
                            if entry.full_path == path {
                                entry.full_path = file.path.clone();
                                entry.display_name = file.name.clone().into();
                                entry.path = file.path.display().to_string().into();
                            }
                        }
                        super::tree_view::renamed_file(s, &path, &file.path);
                        s.navigation.rename(&path, &file.path);
                        s.status_message = StatusText::Custom(
                            format!("{}{}", nsh_core::t!("scratch.renamed"), file.name).into(),
                        );
                    });
                    refresh();
                    true
                }
                Err(error) => {
                    state().update(|s| {
                        s.scratch_dialog.error = Some(error.to_string().into());
                    });
                    false
                }
            }
        }
        Action::Delete { path, name } => {
            let dirty = state().with(|s| {
                s.files.iter().enumerate().any(|(index, file)| {
                    file.full_path == path && file.dirty && s.open_tabs.contains(&index)
                })
            });
            if dirty {
                state().update(|s| {
                    s.scratch_dialog.error = Some(nsh_core::t!("tree_menu.unsaved").into());
                });
                return false;
            }
            if let Err(error) = app_services().project.delete_scratch_file(&path) {
                state().update(|s| {
                    s.scratch_dialog.error = Some(error.to_string().into());
                });
                return false;
            }
            let indices = state().with(|s| {
                s.files
                    .iter()
                    .enumerate()
                    .filter(|(_, f)| f.full_path == path)
                    .map(|(i, _)| i)
                    .collect::<Vec<_>>()
            });
            for index in indices.into_iter().rev() {
                let is_open = state().with(|s| s.open_tabs.contains(&index));
                if is_open {
                    super::editor::close_tab(index);
                }
            }
            state().update(|s| {
                for entry in &mut s.files {
                    if entry.full_path == path {
                        entry.content = None;
                        entry.dirty = false;
                    }
                }
            });
            close();
            refresh();
            state().update(|s| {
                s.status_message =
                    StatusText::Custom(format!("{}{name}", nsh_core::t!("scratch.deleted")).into());
            });
            true
        }
    }
}
