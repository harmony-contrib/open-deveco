//! Host notifications for transitions of active plugin registrations.
//! Events refer to catalog generations, not individual Wasm instances.
use crate::{PluginHost, registry::Registry};
use std::{collections::BTreeMap, sync::Arc};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LifecycleKind {
    Activated,
    Deactivated,
    Reloaded,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lifecycle {
    pub generation: u64,
    pub plugin_id: String,
    pub version: String,
    pub kind: LifecycleKind,
}

pub(super) type Observer = Box<dyn Fn(Vec<Lifecycle>) + Send + Sync>;

impl PluginHost {
    /// Receive transitions after a committed change, outside the registry
    /// locks. Read the initial catalog separately. Concurrent writers may
    /// deliver batches out of order, so use generation to identify stale events.
    pub fn on_lifecycle(
        &self,
        callback: impl Fn(Vec<Lifecycle>) + Send + Sync + 'static,
    ) -> Result<(), String> {
        self.lifecycle
            .set(Box::new(callback))
            .map_err(|_| "Plugin lifecycle callback already set".into())
    }

    pub(super) fn notify_lifecycle(&self, before: &Registry, after: &Registry) {
        let Some(observer) = self.lifecycle.get() else {
            return;
        };
        let mut active: BTreeMap<_, _> = before
            .catalog
            .plugins
            .iter()
            .filter(|p| p.enabled)
            .map(|p| (&p.id, p))
            .collect();
        let mut changes = Vec::new();
        let mut notify = |info: &crate::api::PluginInfo, kind| {
            changes.push(Lifecycle {
                generation: after.catalog.generation,
                plugin_id: info.id.clone(),
                version: info.version.clone(),
                kind,
            })
        };
        for plugin in after.catalog.plugins.iter().filter(|p| p.enabled) {
            if active.remove(&plugin.id).is_none() {
                notify(plugin, LifecycleKind::Activated);
            } else if !plugin.builtin
                && !Arc::ptr_eq(
                    &before.entries[&plugin.id].compiled,
                    &after.entries[&plugin.id].compiled,
                )
            {
                notify(plugin, LifecycleKind::Reloaded);
            }
        }
        for plugin in active.into_values() {
            notify(plugin, LifecycleKind::Deactivated);
        }
        if !changes.is_empty() {
            observer(changes);
        }
    }
}
