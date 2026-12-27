//! Routing for notifications and lazy requests. A resolve must never start
//! a server, switch provider, or send an opaque item to a new connection.
use super::*;
use open_deveco_core::{CompletionItem, CoreError, CoreResult, WatchedFileChange};

impl LspManager {
    pub(crate) fn document_revision(&self, path: &Path, content: &str) -> Option<i64> {
        self.docs
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(path)
            .filter(|doc| doc.content == content)
            .map(|doc| doc.version)
    }
    /// Use published oxk results only for the same open snapshot. A project
    /// scan never starts a new process or mutates a sidecar's open documents.
    pub(crate) fn cached_linter_report(
        &self,
        path: &Path,
        content: &str,
    ) -> Vec<open_deveco_core::Diagnostic> {
        let Some(version) = self.document_revision(path, content) else {
            return vec![];
        };
        let backend = self
            .sidecars
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .backend(Adapter::Linter, path)
            .cloned();
        let Some(client) = backend.and_then(|backend| backend.active()) else {
            return vec![];
        };
        let rows = client.diagnostics_for(path);
        if self.document_revision(path, content) == Some(version) {
            rows
        } else {
            vec![]
        }
    }
    fn document_servers(&self, path: &Path) -> Vec<Arc<Backend>> {
        let servers = self.sidecars.lock().unwrap_or_else(|e| e.into_inner());
        let docs = self.docs.read().unwrap_or_else(|e| e.into_inner());
        let Some(doc) = docs.get(path) else {
            return Vec::new();
        };
        servers
            .registry
            .native(path, doc.language)
            .into_iter()
            .filter_map(|route| servers.backend(route, path).cloned())
            .collect()
    }
    fn live_clients(&self, path: &Path) -> Vec<Arc<LspClient>> {
        let mut clients = self.plugins.open_clients(path);
        clients.extend(
            self.document_servers(path)
                .into_iter()
                .filter_map(|backend| backend.active()),
        );
        clients
    }

    pub(crate) fn resolve_in_session(
        &self,
        path: &Path,
        content: &str,
        item: &CompletionItem,
    ) -> CoreResult<CompletionItem> {
        if item.resolve_id.is_none() {
            return Ok(item.clone());
        }
        let expired = || CoreError::InvalidInput("Completion expired".into());
        let revision = self.document_revision(path, content).ok_or_else(expired)?;
        for client in self.live_clients(path) {
            if let Some(result) = client.resolve_candidate(path, item)? {
                if self.document_revision(path, content) != Some(revision)
                    || !self
                        .live_clients(path)
                        .iter()
                        .any(|c| Arc::ptr_eq(c, &client))
                {
                    return Err(expired());
                }
                return Ok(result);
            }
        }
        if let Some(result) = self.resolve_plugin_completion(path, content, item)? {
            return Ok(result);
        }
        Err(expired())
    }

    pub(crate) fn notify_saved(&self, path: &Path, content: &str) -> CoreResult<()> {
        let mut result = Ok(());
        for backend in self.document_servers(path) {
            result = result.and(backend.save(path, content));
        }
        let docs = self.docs.read().unwrap_or_else(|e| e.into_inner());
        if let Some(document) = docs.get(path) {
            result = result.and(
                self.plugins
                    .save_open(path, content, document.content == content),
            );
        }
        drop(docs);
        if let Err(err) = self.update_stub_file(path, Some(content)) {
            log::debug!("Stub index save update skipped: {err}");
        }
        result
    }

    pub(crate) fn notify_changed(&self, changes: &[WatchedFileChange]) -> CoreResult<()> {
        if changes.is_empty() {
            return Ok(());
        }
        self.apply_stub_watched_changes(changes);
        // Workspace paths are host data. Only trusted built-in adapters see
        // the inventory, filtered again by the server's registered watchers.
        let backends = self
            .sidecars
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .backends
            .iter()
            .map(|(key, backend)| (key.root.clone(), backend.clone()))
            .collect::<Vec<_>>();
        if backends.is_empty() {
            return Ok(());
        }
        let changes: Arc<[WatchedFileChange]> = Arc::from(changes);
        let mut result = Ok(());
        for (root, backend) in backends {
            let scoped = if changes.iter().all(|change| change.path.starts_with(&root)) {
                changes.clone()
            } else {
                changes
                    .iter()
                    .filter(|change| change.path.starts_with(&root))
                    .cloned()
                    .collect::<Vec<_>>()
                    .into()
            };
            if !scoped.is_empty() {
                result = result.and(backend.changed(scoped));
            }
        }
        result
    }
}
