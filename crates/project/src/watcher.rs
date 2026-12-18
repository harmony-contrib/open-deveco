//! 基于 `notify` 的工作区磁盘文件变更监听（过滤构建缓存目录）。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use notify::{Config, Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use open_deveco_core::{CoreError, CoreResult};

struct ActiveWatcher {
    roots: Vec<PathBuf>,
    _watcher: RecommendedWatcher,
}

/// 线程安全的工作区文件变更监听管理器。
#[derive(Debug)]
pub struct WorkspaceWatcher {
    changed: Arc<AtomicBool>,
    git_changed: Arc<AtomicBool>,
    active: Mutex<Option<ActiveWatcher>>,
}

impl std::fmt::Debug for ActiveWatcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ActiveWatcher")
            .field("roots", &self.roots)
            .finish()
    }
}

impl Default for WorkspaceWatcher {
    fn default() -> Self {
        Self::new()
    }
}

impl WorkspaceWatcher {
    pub fn new() -> Self {
        Self {
            changed: Arc::new(AtomicBool::new(false)),
            git_changed: Arc::new(AtomicBool::new(false)),
            active: Mutex::new(None),
        }
    }

    pub fn watch(&self, workspace_root: &Path) -> CoreResult<()> {
        self.watch_folders(&[workspace_root.to_owned()])
    }

    pub fn watch_folders(&self, folders: &[PathBuf]) -> CoreResult<()> {
        let roots = folders.to_vec();
        let flag = self.changed.clone();
        let git_flag = self.git_changed.clone();
        git_flag.store(false, Ordering::SeqCst);
        flag.store(false, Ordering::SeqCst);

        let mut watcher = RecommendedWatcher::new(
            move |res: notify::Result<Event>| match res {
                Ok(ev) => {
                    if is_relevant_event(&ev) {
                        flag.store(true, Ordering::SeqCst);
                    }
                    if matches!(
                        ev.kind,
                        EventKind::Create(_) | EventKind::Remove(_) | EventKind::Modify(_)
                    ) && ev.paths.iter().any(|path| is_git_change(path))
                    {
                        git_flag.store(true, Ordering::SeqCst);
                    }
                }
                Err(err) => {
                    log::warn!("Workspace file watcher reported error: {err}");
                }
            },
            Config::default(),
        )
        .map_err(|err| CoreError::Internal(format!("failed to start fs watcher: {err}")))?;

        for root in &roots {
            watcher
                .watch(root, RecursiveMode::Recursive)
                .map_err(|err| {
                    CoreError::Internal(format!("failed to watch {}: {err}", root.display()))
                })?;
        }
        let mut guard = self.active.lock().unwrap_or_else(|e| e.into_inner());
        *guard = Some(ActiveWatcher {
            roots,
            _watcher: watcher,
        });
        Ok(())
    }

    pub fn take_git_changed(&self) -> bool {
        self.git_changed.swap(false, Ordering::SeqCst)
    }

    pub fn take_changed(&self) -> bool {
        self.changed.swap(false, Ordering::SeqCst)
    }
}

fn is_relevant_event(event: &Event) -> bool {
    let interesting_kind = matches!(
        event.kind,
        EventKind::Create(_) | EventKind::Remove(_) | EventKind::Modify(_)
    );
    if !interesting_kind {
        return false;
    }
    event.paths.iter().any(|path| {
        !path.components().any(|c| {
            let name = c.as_os_str().to_string_lossy();
            matches!(
                name.as_ref(),
                ".git"
                    | ".hvigor"
                    | ".idea"
                    | ".cxx"
                    | ".preview"
                    | "oh_modules"
                    | "node_modules"
                    | "build"
                    | "target"
            )
        })
    })
}

fn is_git_change(path: &Path) -> bool {
    let mut parts = path.components();
    if !parts.any(|part| part.as_os_str() == ".git") {
        return false;
    }
    let rel = parts.as_path();
    rel.starts_with("refs")
        || matches!(
            rel.to_str(),
            Some("" | "HEAD" | "index" | "packed-refs" | "config" | "MERGE_HEAD")
        )
}

#[test]
fn nested_git_metadata_invalidates_status_but_not_git_lock_files() {
    assert!(is_git_change(Path::new(
        "workspace/module/.git/refs/heads/feature/a"
    )));
    assert!(is_git_change(Path::new("workspace/module/.git")));
    assert!(!is_git_change(Path::new(
        "workspace/module/.git/index.lock"
    )));
}
