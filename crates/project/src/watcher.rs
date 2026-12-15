//! 基于 `notify` 的工作区磁盘文件变更监听（过滤构建缓存目录）。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use notify::{Config, Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use open_deveco_core::{CoreError, CoreResult};

struct ActiveWatcher {
    root: PathBuf,
    _watcher: RecommendedWatcher,
}

/// 线程安全的工作区文件变更监听管理器。
#[derive(Debug)]
pub struct WorkspaceWatcher {
    changed: Arc<AtomicBool>,
    active: Mutex<Option<ActiveWatcher>>,
}

impl std::fmt::Debug for ActiveWatcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ActiveWatcher")
            .field("root", &self.root)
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
            active: Mutex::new(None),
        }
    }

    pub fn watch(&self, workspace_root: &Path) -> CoreResult<()> {
        let root = workspace_root
            .canonicalize()
            .unwrap_or_else(|_| workspace_root.to_path_buf());
        if !root.is_dir() {
            return Err(CoreError::InvalidInput(format!(
                "cannot watch non-directory: {}",
                root.display()
            )));
        }

        let flag = self.changed.clone();
        flag.store(false, Ordering::SeqCst);

        let mut watcher = RecommendedWatcher::new(
            move |res: notify::Result<Event>| match res {
                Ok(ev) if is_relevant_event(&ev) => {
                    flag.store(true, Ordering::SeqCst);
                }
                Ok(_) => {}
                Err(err) => {
                    log::warn!("Workspace file watcher reported error: {err}");
                }
            },
            Config::default(),
        )
        .map_err(|err| CoreError::Internal(format!("failed to start fs watcher: {err}")))?;

        watcher
            .watch(&root, RecursiveMode::Recursive)
            .map_err(|err| {
                CoreError::Internal(format!("failed to watch {}: {err}", root.display()))
            })?;

        let mut guard = self.active.lock().unwrap_or_else(|e| e.into_inner());
        *guard = Some(ActiveWatcher {
            root,
            _watcher: watcher,
        });
        Ok(())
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
