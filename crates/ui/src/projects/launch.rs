//! Desktop requests use the same project owners and document navigation as
//! picker opens. A running workspace is never replaced by a forwarded path.
use super::*;
use std::{path::Path, sync::Mutex, time::Duration};

type Paths = Vec<(PathBuf, u32)>;
struct Requests {
    initial: Paths,
    next: Arc<dyn Fn() -> Option<Paths> + Send + Sync>,
}

static REQUESTS: Mutex<Option<Requests>> = Mutex::new(None);

/// Install the profile-scoped desktop launch and forwarding source once.
pub fn set_desktop_requests(
    initial: Vec<(PathBuf, u32)>,
    next: impl Fn() -> Option<Vec<(PathBuf, u32)>> + Send + Sync + 'static,
) {
    *REQUESTS.lock().unwrap_or_else(|e| e.into_inner()) = Some(Requests {
        initial,
        next: Arc::new(next),
    });
}

fn root(path: &Path) -> PathBuf {
    if path.is_dir() {
        return path.to_owned();
    }
    let parent = path.parent().unwrap_or(path);
    parent
        .ancestors()
        .find(|p| {
            p.join("AppScope").is_dir() || p.join("hvigorw").is_file() || p.join(".git").exists()
        })
        .unwrap_or(parent)
        .to_owned()
}

fn group(paths: Paths) -> Vec<(PathBuf, Paths)> {
    let mut groups: Vec<(PathBuf, Paths)> = Vec::new();
    for (file, line) in paths {
        let folder = root(&file);
        let target = match groups.iter().position(|(r, _)| *r == folder) {
            Some(i) => i,
            None => {
                groups.push((folder, Vec::new()));
                groups.len() - 1
            }
        };
        if file.is_file() {
            groups[target].1.push((file, line));
        }
    }
    groups
}

pub(super) fn documents(files: Paths) {
    if store::current_screen() == AppScreen::Workspace {
        for (file, line) in files {
            store::open_diagnostic_location(file, line, 1);
        }
    }
}

fn deliver(paths: Paths) {
    if paths.is_empty() {
        let active = global::<Focused>().get_untracked().0;
        visit(|id, w| {
            if id == active {
                w.focus();
            }
        });
        return;
    }
    for (root, files) in group(paths) {
        let mut found = false;
        visit(|_, w| {
            if !found
                && store::current_screen() == AppScreen::Workspace
                && (store::current_project_root() == root
                    || (!files.is_empty()
                        && store::workspace_folders()
                            .iter()
                            .any(|folder| root.starts_with(folder))))
            {
                documents(files.clone());
                w.focus();
                found = true;
            }
        });
        if !found {
            visit(|_, w| {
                if !found && store::current_screen() == AppScreen::Welcome {
                    store::open_here(vec![root.clone()]);
                    documents(files.clone());
                    w.focus();
                    found = true;
                }
            });
        }
        if !found {
            add_window(vec![root], files);
        }
    }
}

pub(super) fn install() {
    let Some(requests) = REQUESTS.lock().unwrap_or_else(|e| e.into_inner()).take() else {
        return;
    };
    let mut windows = Vec::new();
    if requests.initial.is_empty() {
        let prefs = settings();
        if prefs.reopen_last_projects {
            for mut folders in prefs.last_projects {
                folders.retain(|p| p.is_absolute() && p.is_dir());
                if !folders.is_empty() {
                    windows.push((folders, Vec::new()));
                }
            }
        }
    } else {
        windows.extend(
            group(requests.initial)
                .into_iter()
                .map(|(root, files)| (vec![root], files)),
        );
    }
    if !windows.is_empty() {
        global::<Windows>().update(|s| {
            s.next = windows.len() as u64;
            s.windows = windows
                .into_iter()
                .enumerate()
                .map(|(i, (folders, files))| ProjectWindow {
                    id: WorkspaceId(i as u64),
                    folders,
                    files,
                    detached_from: None,
                })
                .collect();
        });
    }
    let _timer = set_interval(Duration::from_millis(500), move || {
        if let Some(paths) = (requests.next)() {
            deliver(paths);
        }
    });
    spawn(async {
        loop {
            let files = next_open_files().await;
            if files.is_empty() {
                break;
            }
            deliver(files.into_iter().map(|path| (path, 1)).collect());
        }
    });
}

pub(super) fn remember() {
    if !settings().reopen_last_projects {
        return;
    }
    let mut previous = Vec::new();
    visit(|id, _| {
        if !crate::projects::is_detached_window() && store::current_screen() == AppScreen::Workspace
        {
            previous.push((id.0, store::workspace_folders()));
        }
    });
    previous.sort_by_key(|(id, _)| *id);
    if !previous.is_empty()
        && let Err(error) = try_edit_settings(|prefs| {
            prefs.last_projects = previous.into_iter().map(|(_, folders)| folders).collect()
        })
    {
        log::warn!("Could not save project windows: {error}");
    }
}
