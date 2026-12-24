//! Keep a withdrawal or change of grant visible to every desktop window.
//! Committed registry changes are re-read and merged outside the snapshot locks.
use super::{PluginHost, Registry};
use std::sync::{Arc, Mutex, Weak};

static WINDOWS: Mutex<Vec<Weak<PluginHost>>> = Mutex::new(Vec::new());

impl PluginHost {
    /// Join the host to the desktop profile. Guest instances, workspaces and
    /// project data stay private to each host. Only committed data is shared.
    pub fn link_windows(self: &Arc<Self>) {
        {
            let mut windows = WINDOWS.lock().unwrap_or_else(|e| e.into_inner());
            windows.retain(|w| w.strong_count() != 0);
            if windows
                .iter()
                .any(|w| std::ptr::eq(w.as_ptr(), self.as_ref()))
            {
                return;
            }
            windows.push(Arc::downgrade(self));
        }
        // Catch an update committed between opening the host and linking it.
        if let Err(e) = self.read_profile() {
            log::error!("Cannot synchronize plugin profile: {e}");
        }
    }

    pub(super) fn refresh_windows(&self) {
        let peers = {
            let windows = WINDOWS.lock().unwrap_or_else(|e| e.into_inner());
            if !windows.iter().any(|w| std::ptr::eq(w.as_ptr(), self)) {
                return;
            }
            windows
                .iter()
                .filter_map(Weak::upgrade)
                .filter(|h| h.dir == self.dir && !std::ptr::eq(h.as_ref(), self))
                .collect::<Vec<_>>()
        };
        for peer in peers {
            if let Err(e) = peer.read_profile() {
                log::error!("Cannot synchronize plugin profile: {e}");
            }
        }
    }

    pub(super) fn read_profile(&self) -> Result<(), String> {
        let writer = self
            .writer
            .lock()
            .map_err(|_| "Plugin writer interrupted")?;
        let old = self.snapshot();
        let mut next = Registry::load(&self.dir)?;
        if next.index == old.index {
            return Ok(());
        }
        next.builtins = old.builtins.clone();
        next.exclude_shadowed();
        // Never lend a compiled guest or a workspace permission to another window.
        let mut active = self.current.write().unwrap_or_else(|e| e.into_inner());
        next.workspace = active.workspace.clone();
        next.project = active.project.clone();
        next.workspace_settings = active.workspace_settings.clone();
        next.catalog = active.catalog.clone();
        for (id, entry) in &mut next.entries {
            if let Some(old_entry) = old.entries.get(id)
                && old.index.records.get(id).map(|r| &r.digest)
                    == next.index.records.get(id).map(|r| &r.digest)
            {
                entry.compiled = old_entry.compiled.clone();
                entry.diagnostics = old_entry.diagnostics.clone();
            }
        }
        next.rebuild()?;
        let next = Arc::new(next);
        let generation = next.catalog.generation;
        let previous = std::mem::replace(&mut *active, next.clone());
        drop(active);
        if previous.index.marketplace != next.index.marketplace {
            *self.market.write().unwrap_or_else(|e| e.into_inner()) = Arc::default();
        }
        drop(writer);
        for (id, entry) in &previous.entries {
            if next
                .entries
                .get(id)
                .is_none_or(|new| !Arc::ptr_eq(&new.compiled, &entry.compiled))
            {
                entry.cancel();
            }
        }
        if let Some(callback) = self.on_change.get() {
            callback();
        }
        self.publish_change(generation);
        self.notify_lifecycle(&previous, &next);
        self.sync_dev_watch();
        Ok(())
    }
}
