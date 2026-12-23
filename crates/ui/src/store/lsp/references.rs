//! Find Usages workspace sessions: pinned tabs, filters, selection and preview.
//! The language service owns parsing; this module only shapes UI state.
#![allow(dead_code)]
use super::*;
use open_deveco_core::{
    CheckState, LocationLink, ReferenceFilter, ReferencePosition, ReferenceSelection,
    ReferenceTreeNode, ReferenceUsage, ReferenceViewMode, UsageKind,
    export_references as format_references, reference_group_ids, reference_group_usages,
    reference_tree,
};
use std::collections::BTreeSet;

#[derive(Clone)]
pub struct ReferenceSession {
    pub id: u64,
    pub symbol: String,
    pub path: PathBuf,
    pub position: TextPosition,
    pub include_declaration: bool,
    pub usages: Vec<ReferenceUsage>,
    pub pinned: bool,
    pub filter: ReferenceFilter,
    pub view_mode: ReferenceViewMode,
    pub collapsed: BTreeSet<String>,
    pub selected: ReferenceSelection,
    pub active_usage: Option<usize>,
    pub busy: bool,
    pub message: Option<SharedString>,
}

impl ReferenceSession {
    fn visible_indices(&self, root: &Path) -> Vec<usize> {
        reference_tree(
            &self.usages,
            root,
            self.view_mode,
            &self.filter,
            &self.collapsed,
        )
        .into_iter()
        .filter_map(|row| row.usage)
        .collect()
    }

    fn pick_active(&mut self, root: &Path) {
        let visible = self.visible_indices(root);
        if self
            .active_usage
            .is_none_or(|index| !visible.contains(&index))
        {
            self.active_usage = visible.first().copied();
        }
    }
}

#[derive(Clone, Default)]
pub struct ReferenceWorkspace {
    pub sessions: Vec<ReferenceSession>,
    pub active: usize,
    next_id: u64,
}

impl ReferenceWorkspace {
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn active_session(&self) -> Option<&ReferenceSession> {
        self.sessions.get(self.active)
    }

    pub fn active_session_mut(&mut self) -> Option<&mut ReferenceSession> {
        self.sessions.get_mut(self.active)
    }

    pub fn session_mut(&mut self, id: u64) -> Option<&mut ReferenceSession> {
        self.sessions.iter_mut().find(|session| session.id == id)
    }
}

pub fn reference_workspace() -> ReferenceWorkspace {
    state().with(|s| s.reference_workspace.clone())
}

pub fn reference_sessions() -> Vec<ReferenceSession> {
    state().with(|s| s.reference_workspace.sessions.clone())
}

pub fn active_reference_session() -> Option<ReferenceSession> {
    state().with(|s| s.reference_workspace.active_session().cloned())
}

pub fn active_reference_index() -> usize {
    state().with(|s| s.reference_workspace.active)
}

pub fn reference_symbol() -> SharedString {
    state().with(|s| {
        s.reference_workspace
            .active_session()
            .map(|session| session.symbol.clone())
            .unwrap_or_default()
            .into()
    })
}

pub fn reference_results() -> Vec<LocationLink> {
    state().with(|s| {
        s.reference_workspace
            .active_session()
            .map(|session| {
                session
                    .usages
                    .iter()
                    .map(|usage| LocationLink {
                        file: usage.file.clone(),
                        range: usage.range,
                    })
                    .collect()
            })
            .unwrap_or_default()
    })
}

pub fn reference_rows() -> Vec<ReferenceTreeNode> {
    let root = current_project_root();
    state().with(|s| {
        s.reference_workspace
            .active_session()
            .map(|session| {
                reference_tree(
                    &session.usages,
                    &root,
                    session.view_mode,
                    &session.filter,
                    &session.collapsed,
                )
            })
            .unwrap_or_default()
    })
}

pub fn reference_usage_count() -> usize {
    let root = current_project_root();
    state().with(|s| {
        s.reference_workspace
            .active_session()
            .map(|session| session.visible_indices(&root).len())
            .unwrap_or_default()
    })
}

pub fn reference_kind_counts() -> Vec<(UsageKind, usize)> {
    state().with(|s| {
        let Some(session) = s.reference_workspace.active_session() else {
            return Vec::new();
        };
        UsageKind::ALL
            .into_iter()
            .map(|kind| {
                let count = session
                    .usages
                    .iter()
                    .filter(|usage| {
                        usage.kind == kind
                            && !session.filter.excluded_files.contains(&usage.file)
                            && !session
                                .filter
                                .excluded_positions
                                .contains(&usage.position())
                    })
                    .count();
                (kind, count)
            })
            .collect()
    })
}

fn update_active<T>(f: impl FnOnce(&mut ReferenceSession) -> T) -> Option<T> {
    let mut result = None;
    state().update(|s| {
        let root = s.project.root.clone();
        if let Some(session) = s.reference_workspace.active_session_mut() {
            result = Some(f(session));
            session.pick_active(&root);
        }
    });
    result
}

pub fn select_reference_session(index: usize) {
    state().update(|s| {
        if index < s.reference_workspace.sessions.len() {
            s.reference_workspace.active = index;
            let (symbol, links) = {
                let Some(session) = s.reference_workspace.active_session() else {
                    return;
                };
                (
                    session.symbol.clone(),
                    session
                        .usages
                        .iter()
                        .map(|usage| LocationLink {
                            file: usage.file.clone(),
                            range: usage.range,
                        })
                        .collect::<Vec<_>>(),
                )
            };
            s.reference_symbol = symbol.into();
            s.reference_results = links;
        }
    });
}

pub fn close_reference_session(index: usize) {
    state().update(|s| {
        let (symbol, links, cleared) = {
            let workspace = &mut s.reference_workspace;
            if index >= workspace.sessions.len() {
                return;
            }
            workspace.sessions.remove(index);
            if workspace.sessions.is_empty() {
                workspace.active = 0;
                (String::new(), Vec::new(), true)
            } else {
                if workspace.active > index || workspace.active >= workspace.sessions.len() {
                    workspace.active = workspace
                        .active
                        .saturating_sub(1)
                        .min(workspace.sessions.len() - 1);
                }
                let Some(session) = workspace.active_session() else {
                    return;
                };
                (
                    session.symbol.clone(),
                    session
                        .usages
                        .iter()
                        .map(|usage| LocationLink {
                            file: usage.file.clone(),
                            range: usage.range,
                        })
                        .collect::<Vec<_>>(),
                    false,
                )
            }
        };
        if cleared {
            s.reference_results.clear();
            s.reference_symbol = SharedString::default();
        } else {
            s.reference_symbol = symbol.into();
            s.reference_results = links;
        }
    });
}

pub fn clear_reference_results() {
    state().update(|s| {
        s.reference_workspace.clear();
        s.reference_results.clear();
        s.reference_symbol = SharedString::default();
    });
}

pub fn pin_reference_session() {
    update_active(|session| {
        session.pinned = !session.pinned;
    });
}

pub fn toggle_reference_view_mode() {
    update_active(|session| {
        session.view_mode = match session.view_mode {
            ReferenceViewMode::Grouped => ReferenceViewMode::Flat,
            ReferenceViewMode::Flat => ReferenceViewMode::Grouped,
        };
    });
}

pub fn set_reference_view_mode(mode: ReferenceViewMode) {
    update_active(|session| session.view_mode = mode);
}

pub fn toggle_reference_kind(kind: UsageKind) {
    update_active(|session| session.filter.toggle_kind(kind));
}

pub fn toggle_reference_group(id: &str) {
    update_active(|session| {
        if !session.collapsed.remove(id) {
            session.collapsed.insert(id.to_owned());
        }
    });
}

pub fn expand_all_references() {
    update_active(|session| session.collapsed.clear());
}

pub fn collapse_all_references() {
    let root = current_project_root();
    update_active(|session| {
        session.collapsed = reference_group_ids(&session.usages, &root, &session.filter);
    });
}

pub fn select_reference_usage(index: usize) {
    update_active(|session| {
        if index < session.usages.len() {
            session.active_usage = Some(index);
        }
    });
}

pub fn open_reference_usage(index: usize) {
    let Some((file, line, column)) = state().with_untracked(|s| {
        let usage = s.reference_workspace.active_session()?.usages.get(index)?;
        Some((
            usage.file.clone(),
            usage.range.start.line + 1,
            usage.range.start.column + 1,
        ))
    }) else {
        return;
    };
    select_reference_usage(index);
    open_diagnostic_location(file, line, column);
}

pub fn set_reference_usage_selected(index: usize, selected: bool) {
    update_active(|session| session.selected.set(index, selected));
}

pub fn set_reference_group_selected(id: &str, selected: bool) {
    let root = current_project_root();
    update_active(|session| {
        let indices = reference_group_usages(&session.usages, &root, &session.filter, id);
        if !indices.is_empty() {
            session.selected.set_many(indices, selected);
        } else if let Some(index) = session
            .usages
            .iter()
            .enumerate()
            .find(|(index, usage)| {
                let row_id = format!(
                    "usage:{}:{}:{}",
                    usage.file.to_string_lossy(),
                    usage.range.start.line,
                    usage.range.start.column
                );
                row_id == id && *index < session.usages.len()
            })
            .map(|(index, _)| index)
        {
            session.selected.set(index, selected);
        }
    });
}

pub fn reference_group_state(id: &str) -> CheckState {
    let root = current_project_root();
    state().with(|s| {
        let Some(session) = s.reference_workspace.active_session() else {
            return CheckState::Unchecked;
        };
        let indices = reference_group_usages(&session.usages, &root, &session.filter, id);
        session.selected.state(indices)
    })
}

pub fn exclude_reference_file(file: PathBuf) {
    update_active(|session| {
        session.filter.exclude_file(file);
    });
}

pub fn exclude_reference_usage(index: usize) {
    update_active(|session| {
        if let Some(usage) = session.usages.get(index) {
            session.filter.exclude_position(usage.position());
        }
    });
}

pub fn exclude_active_reference() {
    let position = state().with_untracked(|s| {
        let session = s.reference_workspace.active_session()?;
        let usage = session.usages.get(session.active_usage?)?;
        Some(usage.position())
    });
    if let Some(position) = position {
        update_active(|session| {
            session.filter.exclude_position(position);
        });
    }
}

pub fn clear_reference_filters() {
    update_active(|session| {
        session.filter = ReferenceFilter::default();
    });
}

pub fn references_export_text() -> String {
    let root = current_project_root();
    state().with(|s| {
        s.reference_workspace
            .active_session()
            .map(|session| format_references(&session.usages, &root, &session.filter))
            .unwrap_or_default()
    })
}

pub fn export_references() {
    let text = references_export_text();
    if text.is_empty() {
        return;
    }
    use nsh_core::file_dialog::SaveDialog;
    let project = app_services().project;
    let title = nsh_core::t!("panels.references_export").to_string();
    crate::plugins::app_owner().run(move || {
        spawn(async move {
            match pick_save_path(
                SaveDialog::new()
                    .file_name("usages.txt")
                    .title(title.clone()),
            )
            .await
            {
                Ok(Some(file)) => match project.write_project_file(&file, &text) {
                    Ok(()) => set_status_custom(nsh_core::t!(
                        "panels.references_exported",
                        path = file.display().to_string()
                    )),
                    Err(error) => set_status_custom(error.to_string()),
                },
                Ok(None) => {}
                Err(error) => set_status_custom(error.to_string()),
            }
        });
    });
}

fn start_session(
    path: PathBuf,
    symbol: String,
    position: TextPosition,
    include_declaration: bool,
) -> u64 {
    let reuse = state().with_untracked(|s| {
        s.reference_workspace
            .active_session()
            .is_some_and(|session| !session.pinned)
    });
    let mut id = 0u64;
    state().update(|s| {
        {
            let workspace = &mut s.reference_workspace;
            workspace.next_id = workspace.next_id.wrapping_add(1).max(1);
            id = workspace.next_id;
            let session = ReferenceSession {
                id,
                symbol: symbol.clone(),
                path: path.clone(),
                position,
                include_declaration,
                usages: Vec::new(),
                pinned: false,
                filter: ReferenceFilter::default(),
                view_mode: ReferenceViewMode::Grouped,
                collapsed: BTreeSet::new(),
                selected: ReferenceSelection::default(),
                active_usage: None,
                busy: true,
                message: None,
            };
            if reuse && let Some(active) = workspace.sessions.get_mut(workspace.active) {
                *active = session;
            } else {
                workspace.sessions.push(session);
                workspace.active = workspace.sessions.len() - 1;
            }
        }
        s.reference_symbol = symbol.into();
        s.reference_results.clear();
        s.open_tool(BottomTab::References);
    });
    id
}

fn finish_session(session_id: u64, symbol: String, result: Result<Vec<ReferenceUsage>, String>) {
    let root = current_project_root();
    state().update(|s| {
        let workspace = &mut s.reference_workspace;
        let Some(index) = workspace
            .sessions
            .iter()
            .position(|session| session.id == session_id)
        else {
            return;
        };
        let active = workspace.active == index;
        let mut links = Vec::new();
        let mut count = 0usize;
        let mut failed = false;
        let mut message_out = None;
        {
            let session = &mut workspace.sessions[index];
            session.busy = false;
            match result {
                Ok(usages) => {
                    session.usages = usages;
                    session.message = None;
                    let valid: BTreeSet<usize> = (0..session.usages.len()).collect();
                    session.selected.retain(&valid);
                    session.filter.excluded_positions.clear();
                    session.pick_active(&root);
                    links = session
                        .usages
                        .iter()
                        .map(|usage| LocationLink {
                            file: usage.file.clone(),
                            range: usage.range,
                        })
                        .collect();
                    count = session.usages.len();
                }
                Err(message) => {
                    failed = true;
                    session.message = Some(message.into());
                    message_out = session.message.clone();
                }
            }
        }
        if active && !failed && count > 0 {
            s.reference_results = links;
            s.reference_symbol = symbol.clone().into();
        }
        if let Some(message) = message_out.filter(|_| failed) {
            s.status_message = StatusText::Custom(message);
        } else if active {
            s.status_message = StatusText::Custom(
                format!(
                    "{}: {count} ({symbol})",
                    nsh_core::t!("status.references_found")
                )
                .into(),
            );
            push_log(s, format!("[lsp] {}", s.status_message.resolve()));
        }
    });
}

fn schedule_session(
    session_id: u64,
    symbol: String,
    path: PathBuf,
    content: SharedString,
    position: TextPosition,
    include_declaration: bool,
    implementations: bool,
) {
    let services = app_services();
    let generation = services.plugins.catalog().generation;
    Query::Usages.schedule(
        move |_, ticket| {
            if services.plugins.catalog().generation != generation {
                return Err("registry changed".into());
            }
            if ticket.cancelled() {
                return Err("superseded query".into());
            }
            if implementations {
                services
                    .lsp
                    .implementations(&path, &content, position)
                    .map(|links| {
                        links
                            .into_iter()
                            .map(|link| {
                                let text = if link.file == path {
                                    Some(content.as_str())
                                } else {
                                    None
                                };
                                ReferenceUsage::new(
                                    link.file,
                                    link.range,
                                    UsageKind::Reference,
                                    text,
                                )
                            })
                            .collect()
                    })
                    .map_err(|error| error.to_string())
            } else {
                services
                    .lsp
                    .reference_usages(&path, &content, position, include_declaration)
                    .map_err(|error| error.to_string())
            }
        },
        move |result| finish_session(session_id, symbol.clone(), result),
    );
}

pub fn find_references_at(line: u32, column: u32) {
    let Some((path, content)) = active_file_snapshot() else {
        return;
    };
    let symbol = super::symbol_word_at(&content, line, column).unwrap_or_default();
    let position = TextPosition { line, column };
    let session_id = start_session(path.clone(), symbol.clone(), position, true);
    schedule_session(session_id, symbol, path, content, position, true, false);
}

pub fn rerun_reference_session() {
    let Some((session_id, symbol, path, position, include_declaration)) =
        state().with_untracked(|s| {
            let session = s.reference_workspace.active_session()?;
            Some((
                session.id,
                session.symbol.clone(),
                session.path.clone(),
                session.position,
                session.include_declaration,
            ))
        })
    else {
        return;
    };
    let open = state().with_untracked(|s| {
        s.files
            .iter()
            .find(|file| file.full_path == path)
            .and_then(|file| file.content.clone())
    });
    let content: Option<SharedString> = open.or_else(|| {
        app_services()
            .project
            .read_project_file(&path)
            .ok()
            .map(Into::into)
    });
    let Some(content) = content else {
        state().update(|s| {
            if let Some(session) = s.reference_workspace.session_mut(session_id) {
                session.busy = false;
                session.message = Some(nsh_core::t!("failures.workspace_root").into());
            }
        });
        return;
    };
    state().update(|s| {
        if let Some(session) = s.reference_workspace.session_mut(session_id) {
            session.busy = true;
            session.message = None;
        }
    });
    schedule_session(
        session_id,
        symbol,
        path,
        content,
        position,
        include_declaration,
        false,
    );
}

/// Code lens navigation reuses the Find Usages workspace.
pub fn open_lens_at(lens: &CodeLens, path: PathBuf, content: SharedString, position: TextPosition) {
    let symbol =
        super::symbol_word_at(&content, position.line, position.column).unwrap_or_default();
    let implementations = matches!(lens.action, LensAction::Implementations(_));
    let include_declaration = false;
    let session_id = start_session(path.clone(), symbol.clone(), position, include_declaration);
    if let Some(ranges) = lens.targets.as_ref() {
        Query::Usages.cancel();
        let usages = ranges
            .iter()
            .map(|&range| {
                ReferenceUsage::new(path.clone(), range, UsageKind::Read, Some(content.as_str()))
            })
            .collect();
        finish_session(session_id, symbol, Ok(usages));
        return;
    }
    schedule_session(
        session_id,
        symbol,
        path,
        content,
        position,
        include_declaration,
        implementations,
    );
}

/// Return the usage selected in the preview pane.
pub fn active_reference_usage() -> Option<ReferenceUsage> {
    state().with(|s| {
        let session = s.reference_workspace.active_session()?;
        session
            .active_usage
            .and_then(|index| session.usages.get(index).cloned())
    })
}

/// Build one row's checkbox state.
pub fn reference_usage_state(index: usize) -> CheckState {
    state().with(|s| {
        let Some(session) = s.reference_workspace.active_session() else {
            return CheckState::Unchecked;
        };
        if !session
            .usages
            .get(index)
            .is_some_and(|usage| session.filter.accepts(usage))
        {
            return CheckState::Unchecked;
        }
        if session.selected.is_selected(index) {
            CheckState::Checked
        } else {
            CheckState::Unchecked
        }
    })
}

pub fn reference_group_usages_for_ui(id: &str) -> Vec<usize> {
    let root = current_project_root();
    state().with(|s| {
        s.reference_workspace
            .active_session()
            .map(|session| reference_group_usages(&session.usages, &root, &session.filter, id))
            .unwrap_or_default()
    })
}

/// Select all visible usages under a group id.
pub fn set_reference_group_selected_by_id(id: &str, selected: bool) {
    set_reference_group_selected(id, selected);
}

pub fn reference_usage_by_index(index: usize) -> Option<ReferenceUsage> {
    state().with(|s| {
        s.reference_workspace
            .active_session()?
            .usages
            .get(index)
            .cloned()
    })
}

pub fn reference_usage_position(index: usize) -> Option<ReferencePosition> {
    reference_usage_by_index(index).map(|usage| usage.position())
}

pub fn reference_collapsed(id: &str) -> bool {
    state().with(|s| {
        s.reference_workspace
            .active_session()
            .is_some_and(|session| session.collapsed.contains(id))
    })
}
