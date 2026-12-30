//! First-open project trust decisions, Safe Mode and the one-time initial sync.
//!
//! Trust grants are exact normalized workspace roots stored with host-local
//! preferences. Opening a parent or child folder keeps its own decision.
use super::*;
use open_deveco_core::{CoreError, CoreResult, path::normalize_workspace_path};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum InitialSyncStatus {
    #[default]
    Idle,
    Running,
    Failed(String),
}

/// Session-only trust used when the injected preference store cannot persist;
/// keeps multi-window decisions consistent without weakening durable writes.
#[derive(Clone, Default)]
struct SessionTrusts(BTreeSet<PathBuf>);

fn session_trusts() -> Option<Signal<SessionTrusts>> {
    nsh_core::element::try_global::<SessionTrusts>()
}

fn remember_session_trust(keys: &[PathBuf]) {
    if let Some(trusts) = session_trusts() {
        trusts.update(|set| set.0.extend(keys.iter().cloned()));
    }
}

fn forget_session_trust(key: &PathBuf) {
    if let Some(trusts) = session_trusts() {
        trusts.update(|set| {
            set.0.remove(key);
        });
    }
}

/// Canonical identity used for trust persistence and display.
pub(crate) fn normalized(root: &Path) -> PathBuf {
    normalize_workspace_path(root)
}

pub(crate) fn folders_trusted(folders: &[PathBuf]) -> bool {
    !folders.is_empty() && folders.iter().all(|root| is_workspace_trusted(root))
}

pub(crate) fn is_workspace_trusted(root: &Path) -> bool {
    let key = normalized(root);
    let persisted = state().with_untracked(|s| {
        s.preferences
            .developer_tools
            .trusted_workspaces
            .contains(&key)
    });
    persisted
        || session_trusts().is_some_and(|trusts| trusts.with_untracked(|set| set.0.contains(&key)))
}

pub(crate) fn project_trusted() -> bool {
    let root = state().with(|s| s.project.root.clone());
    if root.as_os_str().is_empty() {
        return false;
    }
    let key = normalized(&root);
    let persisted = state().with(|s| {
        s.preferences
            .developer_tools
            .trusted_workspaces
            .contains(&key)
    });
    persisted || session_trusts().is_some_and(|trusts| trusts.with(|set| set.0.contains(&key)))
}

/// Persist explicit trust for every root the user chose to open. Fails without
/// changing the in-memory grant when the preference store cannot be written.
pub(crate) fn trust_folders(folders: &[PathBuf]) -> CoreResult<()> {
    let roots: Vec<PathBuf> = folders.to_vec();
    for root in &roots {
        if root.as_os_str().is_empty() {
            return Err(CoreError::InvalidInput(
                nsh_core::t!("trust.err_empty_path").to_string(),
            ));
        }
    }
    let keys: Vec<PathBuf> = roots.iter().map(|root| normalized(root)).collect();
    let result = try_quick_preference(|prefs| {
        prefs
            .developer_tools
            .trusted_workspaces
            .extend(keys.iter().cloned());
    });
    match result {
        Ok(()) => {
            let durable = crate::services::app_services()
                .project
                .load_preferences()
                .is_ok_and(|prefs| {
                    keys.iter()
                        .all(|key| prefs.developer_tools.trusted_workspaces.contains(key))
                });
            if !durable {
                remember_session_trust(&keys);
            }
            Ok(())
        }
        // Placeholder/fallback project services have no durable preferences;
        // keep the grant in this session instead of rejecting the decision.
        Err(CoreError::NotImplemented(_)) => {
            state().update(|s| {
                for key in &keys {
                    s.preferences
                        .developer_tools
                        .trusted_workspaces
                        .insert(key.clone());
                    s.pref_draft
                        .developer_tools
                        .trusted_workspaces
                        .insert(key.clone());
                    s.pref_persisted
                        .developer_tools
                        .trusted_workspaces
                        .insert(key.clone());
                }
            });
            remember_session_trust(&keys);
            Ok(())
        }
        Err(error) => Err(error),
    }
}

pub(crate) fn safe_mode_active() -> bool {
    state().with(|s| s.safe_mode)
}

pub(crate) fn initial_sync_status() -> InitialSyncStatus {
    state().with(|s| s.initial_sync_status.clone())
}

pub(crate) fn report_blocked() {
    set_status_custom(nsh_core::t!("trust.safe_mode_blocked"));
}

/// Run the single initial sync reserved for an explicit trust grant. The
/// pending marker is consumed before starting so repeated completions or
/// duplicate clicks cannot start a second sync.
pub(crate) fn trigger_initial_sync() -> bool {
    if safe_mode_active() {
        return false;
    }
    let ready = state().with_untracked(|s| {
        s.initial_sync_root.as_ref().is_some_and(|root| {
            !s.project.root.as_os_str().is_empty() && *root == normalized(&s.project.root)
        })
    });
    if !ready {
        return false;
    }
    state().update(|s| {
        s.initial_sync_root = None;
        s.initial_sync_status = InitialSyncStatus::Running;
    });
    if !super::build::try_trigger_sync_initial() {
        state().update(|s| {
            if matches!(s.initial_sync_status, InitialSyncStatus::Running) {
                s.initial_sync_status = InitialSyncStatus::Idle;
            }
        });
        return false;
    }
    true
}

pub(crate) fn retry_initial_sync() {
    if safe_mode_active() {
        report_blocked();
        return;
    }
    let failed =
        state().with_untracked(|s| matches!(s.initial_sync_status, InitialSyncStatus::Failed(_)));
    if !failed {
        return;
    }
    state().update(|s| s.initial_sync_status = InitialSyncStatus::Running);
    if !super::build::try_trigger_sync_initial() {
        state().update(|s| {
            s.initial_sync_status =
                InitialSyncStatus::Failed(nsh_core::t!("trust.initial_sync_failed").to_string())
        });
    }
}

pub(crate) fn try_trust_current_project() -> CoreResult<()> {
    let (root, was_safe) = state().with_untracked(|s| (s.project.root.clone(), s.safe_mode));
    if root.as_os_str().is_empty() {
        return Err(CoreError::InvalidInput(
            nsh_core::t!("trust.err_no_project").to_string(),
        ));
    }
    let was_trusted = is_workspace_trusted(&root);
    trust_folders(std::slice::from_ref(&root))?;
    if was_safe || !was_trusted {
        let key = normalized(&root);
        state().update(|s| {
            s.safe_mode = false;
            s.initial_sync_root = Some(key);
        });
        trigger_initial_sync();
        super::native::queue_configure(None);
    }
    Ok(())
}

pub(crate) fn trust_current_project() {
    if let Err(error) = try_trust_current_project() {
        welcome_error(error.to_string());
    }
}

pub(crate) fn try_revoke_current_project_trust() -> CoreResult<()> {
    let root = state().with_untracked(|s| s.project.root.clone());
    if root.as_os_str().is_empty() {
        return Err(CoreError::InvalidInput(
            nsh_core::t!("trust.err_no_project").to_string(),
        ));
    }
    let key = normalized(&root);
    let result = try_quick_preference(|prefs| {
        prefs.developer_tools.revoke_workspace_trust(&root);
    });
    match result {
        Ok(()) => {}
        Err(CoreError::NotImplemented(_)) => {
            state().update(|s| {
                for prefs in [&mut s.preferences, &mut s.pref_draft, &mut s.pref_persisted] {
                    prefs.developer_tools.trusted_workspaces.remove(&key);
                }
            });
        }
        Err(error) => return Err(error),
    }
    forget_session_trust(&key);
    let current = state().with_untracked(|s| {
        !s.project.root.as_os_str().is_empty() && normalized(&s.project.root) == key
    });
    if current {
        state().update(|s| {
            s.safe_mode = true;
            s.initial_sync_root = None;
            s.initial_sync_status = InitialSyncStatus::Idle;
        });
        if build_busy() {
            cancel_active_build();
        }
    }
    Ok(())
}

pub(crate) fn revoke_current_project_trust() {
    if let Err(error) = try_revoke_current_project_trust() {
        welcome_error(error.to_string());
    }
}

#[cfg(test)]
pub(crate) fn trust_for_test(root: &Path) {
    let _ = try_quick_preference(|prefs| {
        prefs.developer_tools.trust_workspace(root);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trust_does_not_extend_to_parent_or_child_directories() {
        let parent = normalized(&std::env::temp_dir().join("open_deveco_trust_scope"));
        let child = parent.join("nested");
        let mut prefs = IdePreferences::default();
        prefs.developer_tools.trust_workspace(&child);
        assert!(prefs.developer_tools.is_workspace_trusted(&child));
        assert!(!prefs.developer_tools.is_workspace_trusted(&parent));
        prefs.developer_tools.trust_workspace(&parent);
        assert!(prefs.developer_tools.is_workspace_trusted(&parent));
        prefs.developer_tools.revoke_workspace_trust(&parent);
        assert!(!prefs.developer_tools.is_workspace_trusted(&parent));
        assert!(prefs.developer_tools.is_workspace_trusted(&child));
    }
}
