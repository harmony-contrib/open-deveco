//! Resolve/save on a previously authorized, already open sidecar only.
//! Wasm providers continue using their existing opaque document protocol.
use super::*;

impl PluginLanguages {
    /// Plugin sidecars synchronize lazily on their next query. Invalidate
    /// handles immediately, even when undo restores the same text before
    /// another query, without forwarding a keystroke to an idle plugin.
    pub(crate) fn invalidate_document(&self, path: &Path) {
        for server in self
            .servers
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .values()
        {
            let conn = server.connection.lock().unwrap_or_else(|e| e.into_inner());
            if let Some((version, _)) = conn.open.get(path)
                && let Some(Ok(client)) = conn.client.get()
            {
                client.track_document(path, *version);
            }
        }
    }

    fn active_servers(&self) -> Vec<Arc<Server>> {
        let Some(service) = &self.service else {
            return vec![];
        };
        let catalog = service.catalog();
        let servers = self.servers.read().unwrap_or_else(|e| e.into_inner());
        catalog
            .languages
            .iter()
            .filter(|l| l.server)
            .filter_map(|language| {
                servers
                    .get(&language.id)
                    .filter(|s| s.plugin_id == language.plugin_id)
                    .cloned()
            })
            .collect()
    }

    pub(crate) fn open_clients(&self, path: &Path) -> Vec<Arc<LspClient>> {
        self.active_servers()
            .into_iter()
            .filter_map(|server| {
                let connection = server.connection.lock().unwrap_or_else(|e| e.into_inner());
                connection.open.get(path)?;
                connection.client.get()?.as_ref().ok().cloned()
            })
            .collect()
    }

    pub(crate) fn save_open(&self, path: &Path, content: &str, current: bool) -> CoreResult<()> {
        let mut result = Ok(());
        for server in self.active_servers() {
            let mut connection = server.connection.lock().unwrap_or_else(|e| e.into_inner());
            let Some(Ok(client)) = connection.client.get().cloned() else {
                continue;
            };
            let Some(doc) = connection.open.get_mut(path) else {
                continue;
            };
            result = result.and(client.save_lazy(path, content, current.then_some(doc)));
        }
        result
    }
}
