//! Restart-free developer hot reload.
//! The profile directory is watched for registry commits from other windows or
//! processes, and installed local dev extensions are watched for rebuilt files.
use super::{PluginHost, Registry};
use crate::api::PluginService;
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::Duration,
};

#[derive(Default)]
pub(super) struct Handle {
    profile: Option<RecommendedWatcher>,
    dev: Option<DevWatcher>,
}

struct DevWatcher {
    watcher: RecommendedWatcher,
    state: Arc<DevState>,
    watched: BTreeSet<PathBuf>,
}

struct DevState {
    roots: Mutex<BTreeMap<PathBuf, String>>,
    pending: mpsc::Sender<String>,
}

fn interesting(event: &Event) -> bool {
    matches!(
        event.kind,
        EventKind::Create(_) | EventKind::Modify(_) | EventKind::Remove(_) | EventKind::Any
    ) && !event.paths.is_empty()
}

fn ignored(path: &Path) -> bool {
    path.components().any(|component| {
        matches!(
            component.as_os_str().to_str(),
            Some(
                "target"
                    | ".git"
                    | ".svn"
                    | "node_modules"
                    | "oh_modules"
                    | ".open-deveco"
                    | ".DS_Store"
            )
        )
    })
}

fn is_registry_event(event: &Event) -> bool {
    interesting(event)
        && event.paths.iter().any(|path| {
            path.file_name()
                .is_some_and(|name| name.to_str() == Some("registry.json"))
        })
}

fn local_sources(snapshot: &Registry) -> BTreeMap<PathBuf, String> {
    snapshot
        .index
        .records
        .iter()
        .filter(|(_, record)| record.pin.is_none() && record.market.is_none())
        .filter_map(|(id, record)| {
            let root = PathBuf::from(record.source.as_os_str());
            root.is_dir().then(|| (root, id.clone()))
        })
        .collect()
}

impl PluginHost {
    /// Watch the profile directory and merge registry commits made by another
    /// window/process. Safe to call more than once.
    pub fn watch_profile(self: &Arc<Self>) -> Result<(), String> {
        let mut slot = self.dev_watch.lock().unwrap_or_else(|e| e.into_inner());
        if slot.as_ref().is_some_and(|handle| handle.profile.is_some()) {
            return Ok(());
        }
        fs::create_dir_all(&self.dir).map_err(|e| e.to_string())?;
        let weak = Arc::downgrade(self);
        let (tx, rx) = mpsc::channel::<()>();
        let watcher = notify::recommended_watcher(move |result: notify::Result<Event>| {
            if result.is_ok_and(|event| is_registry_event(&event)) {
                let _ = tx.send(());
            }
        })
        .map_err(|e| format!("Cannot watch plugin profile: {e}"))?;
        let mut watcher = watcher;
        watcher
            .watch(&self.dir, RecursiveMode::NonRecursive)
            .map_err(|e| format!("Cannot watch plugin profile: {e}"))?;
        thread::Builder::new()
            .name("open-deveco-plugin-profile".into())
            .spawn(move || {
                while rx.recv().is_ok() {
                    thread::sleep(Duration::from_millis(120));
                    while rx.try_recv().is_ok() {}
                    let Some(host) = weak.upgrade() else {
                        break;
                    };
                    if let Err(error) = host.read_profile() {
                        log::warn!("Cannot synchronize plugin profile: {error}");
                    }
                }
            })
            .map_err(|e| format!("Cannot start plugin profile watcher: {e}"))?;
        slot.get_or_insert_with(Handle::default).profile = Some(watcher);
        Ok(())
    }

    /// Watch installed local (unsigned, non-marketplace) plugin source
    /// directories. When a rebuilt manifest, component or resource changes,
    /// the package is reloaded automatically without restarting the IDE.
    pub fn watch_dev_sources(self: &Arc<Self>) -> Result<(), String> {
        let mut slot = self.dev_watch.lock().unwrap_or_else(|e| e.into_inner());
        if slot.as_ref().is_some_and(|handle| handle.dev.is_some()) {
            drop(slot);
            self.sync_dev_watch();
            return Ok(());
        }
        let (tx, rx) = mpsc::channel::<String>();
        let state = Arc::new(DevState {
            roots: Mutex::default(),
            pending: tx,
        });
        let callback_state = state.clone();
        let mut watcher = notify::recommended_watcher(move |result: notify::Result<Event>| {
            let Ok(event) = result else {
                return;
            };
            if !interesting(&event) {
                return;
            }
            let roots = callback_state
                .roots
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            let mut matched = BTreeSet::new();
            for path in &event.paths {
                if ignored(path) {
                    continue;
                }
                let path = path.canonicalize().unwrap_or_else(|_| path.clone());
                if let Some((_, id)) = roots.iter().find(|(root, _)| path.starts_with(root))
                    && matched.insert(id.clone())
                {
                    let _ = callback_state.pending.send(id.clone());
                }
            }
        })
        .map_err(|e| format!("Cannot watch dev extensions: {e}"))?;
        watcher.watch(&self.dir, RecursiveMode::NonRecursive).ok();
        let weak = Arc::downgrade(self);
        let mut pending = BTreeSet::new();
        thread::Builder::new()
            .name("open-deveco-plugin-dev".into())
            .spawn(move || {
                while let Ok(first) = rx.recv() {
                    pending.clear();
                    pending.insert(first);
                    thread::sleep(Duration::from_millis(240));
                    while let Ok(id) = rx.try_recv() {
                        pending.insert(id);
                    }
                    let Some(host) = weak.upgrade() else {
                        break;
                    };
                    for id in std::mem::take(&mut pending) {
                        if let Err(error) = PluginService::reload(host.as_ref(), &id) {
                            log::warn!("Dev extension {id} reload failed: {error}");
                        }
                    }
                }
            })
            .map_err(|e| format!("Cannot start dev extension watcher: {e}"))?;
        slot.get_or_insert_with(Handle::default).dev = Some(DevWatcher {
            watcher,
            state,
            watched: BTreeSet::new(),
        });
        drop(slot);
        self.sync_dev_watch();
        Ok(())
    }

    pub(super) fn sync_dev_watch(&self) {
        let roots = local_sources(&self.snapshot());
        let mut slot = self.dev_watch.lock().unwrap_or_else(|e| e.into_inner());
        let Some(dev) = slot.as_mut().and_then(|handle| handle.dev.as_mut()) else {
            return;
        };
        let wanted: BTreeSet<PathBuf> = roots.keys().cloned().collect();
        let stale: Vec<PathBuf> = dev.watched.difference(&wanted).cloned().collect();
        for removed in stale {
            if let Err(error) = dev.watcher.unwatch(&removed) {
                log::warn!("Cannot unwatch {}: {error}", removed.display());
            }
        }
        let mut active = BTreeMap::new();
        for (root, id) in roots {
            if !dev.watched.contains(&root) {
                match dev.watcher.watch(&root, RecursiveMode::Recursive) {
                    Ok(()) => {
                        dev.watched.insert(root.clone());
                    }
                    Err(error) => {
                        log::warn!("Cannot watch dev extension {}: {error}", root.display());
                        continue;
                    }
                }
            }
            active.insert(root, id);
        }
        dev.watched.retain(|root| active.contains_key(root));
        *dev.state.roots.lock().unwrap_or_else(|e| e.into_inner()) = active;
    }
}
