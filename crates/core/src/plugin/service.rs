use super::host::PluginUiEvent;
use super::marketplace::*;
use super::source::PluginSourceStatus;
use super::{Catalog, ContextValue, Release, Request, Response};
use serde_json::Value;
use std::{collections::BTreeMap, path::Path, sync::Arc};

/// Blocking operations must be scheduled off the UI thread. Catalog access is I/O-free.
pub trait PluginService: Send + Sync {
    /// Runtime data for the currently installed package generations.
    fn diagnostics(&self) -> Vec<PluginDiagnostic> {
        Vec::new()
    }
    fn catalog(&self) -> Arc<Catalog> {
        Arc::default()
    }
    /// Return the installed grammar for this language in the active catalog.
    /// Lookup is by language ID. Never resolve a path supplied by the caller.
    fn grammar_bytes(&self, _generation: u64, _language: &str) -> Result<Arc<[u8]>, String> {
        unavailable()
    }
    /// Select the trusted host's current workspace. Does no disk I/O.
    fn set_workspace(&self, _root: Option<&Path>) {}
    /// Confirm the authorized workspace and plugin generation before transferring documents.
    fn workspace_matches(&self, _root: &Path, _generation: u64) -> bool {
        false
    }
    /// Publish only the model belonging to the selected workspace.
    fn set_project(&self, _root: &Path, _project: Option<super::host::Project>) {}
    /// Authorize this plugin for the active project only. A global grant is
    /// never downgraded and other projects' grants are left unchanged.
    fn enable_in_workspace(&self, _id: &str, _generation: u64) -> Result<(), String> {
        unavailable()
    }
    /// Revoke only the active project's grant. Other projects keep their
    /// grants and global authorization must be revoked with `set_enabled`.
    fn disable_in_workspace(&self, _id: &str, _generation: u64) -> Result<(), String> {
        unavailable()
    }
    fn install(&self, _dir: &Path) -> Result<String, String> {
        unavailable()
    }
    /// Blocking I/O. Scan configured offline sources on a background worker.
    fn available_updates(&self) -> Result<Vec<Release>, String> {
        Ok(Vec::new())
    }
    /// Blocking I/O. Only a verified release can update a pinned installation.
    fn install_release(&self, _release: &Release) -> Result<(), String> {
        unavailable()
    }
    /// Host-only marketplace management. Settings and queries are in-memory reads.
    fn marketplace_settings(&self) -> MarketplaceSettings {
        MarketplaceSettings::default()
    }
    /// Offline plugin source configuration state and host availability.
    /// In-memory read; safe to call on the UI thread.
    fn source_status(&self) -> PluginSourceStatus {
        PluginSourceStatus::default()
    }
    /// Check a new repository against the current settings without I/O or changes.
    /// The host must repeat validation when saving the entire settings object.
    fn validate_marketplace_source(
        &self,
        _source: &MarketplaceSource,
    ) -> Result<(), MarketplaceSourceError> {
        Err(MarketplaceSourceError::Unavailable)
    }
    fn configure_marketplace(&self, _settings: MarketplaceSettings) -> Result<(), String> {
        unavailable()
    }
    fn marketplace(&self, _query: &MarketplaceQuery) -> MarketplaceCatalog {
        MarketplaceCatalog::default()
    }
    fn marketplace_installation(&self, _id: &str) -> Option<MarketplaceInstall> {
        None
    }
    /// Blocking, cancellable at the transport timeout. Never installs an update.
    fn refresh_marketplace(&self, _proxy: Option<&str>) -> Result<(), String> {
        unavailable()
    }
    fn install_marketplace(
        &self,
        _entry: &MarketplaceEntry,
        _proxy: Option<&str>,
    ) -> Result<(), String> {
        unavailable()
    }
    fn rollback_marketplace(&self, _id: &str, _installed: &str) -> Result<(), String> {
        unavailable()
    }
    fn marketplace_image(
        &self,
        _entry: &MarketplaceEntry,
        _index: usize,
        _proxy: Option<&str>,
    ) -> Result<Vec<u8>, String> {
        unavailable()
    }
    /// Fetch the icon bytes declared on a marketplace catalog entry (`entry.icon_url`).
    fn marketplace_icon(
        &self,
        _entry: &MarketplaceEntry,
        _proxy: Option<&str>,
    ) -> Result<Vec<u8>, String> {
        unavailable()
    }
    /// Mount a local unpacked extension directory for development without altering user sources.
    /// Runs `cargo build --target wasm32-wasip2 --release` only when `build_wasm` is explicitly true.
    fn install_dev_extension(&self, _dir: &Path, _build_wasm: bool) -> Result<(), String> {
        unavailable()
    }
    /// Enabling explicitly authorizes the permissions displayed in PluginInfo
    /// for every project and clears per-project grants. Disabling revokes the
    /// global grant and every per-project grant; use `disable_in_workspace`
    /// to revoke only the active project.
    fn set_enabled(&self, _id: &str, _enabled: bool) -> Result<(), String> {
        unavailable()
    }
    fn reload(&self, _id: &str) -> Result<(), String> {
        unavailable()
    }
    fn uninstall(&self, _id: &str) -> Result<(), String> {
        unavailable()
    }
    /// Replace this plugin's global preferences atomically. Omitted keys reset to their defaults.
    fn set_settings(
        &self,
        _id: &str,
        _generation: u64,
        _values: BTreeMap<String, Value>,
    ) -> Result<(), String> {
        unavailable()
    }
    /// Replace the active workspace's overrides for this plugin atomically.
    /// Values equal to the global layer (or defaults) are stored as inherited
    /// rather than as explicit overrides. Requires an active workspace.
    fn set_workspace_settings(
        &self,
        _id: &str,
        _generation: u64,
        _values: BTreeMap<String, Value>,
    ) -> Result<(), String> {
        unavailable()
    }
    /// Register a listener invoked when installed catalog data changes. The
    /// callback runs off the UI thread; reactive hosts should marshal it.
    fn subscribe_changes(&self, _listener: Arc<dyn Fn() + Send + Sync>) {}
    /// Return the newest catalog generation published since the last call.
    /// Embedding hosts drain this on their event loop instead of polling.
    fn take_catalog_change(&self) -> Option<u64> {
        None
    }
    fn set_theme(&self, _id: Option<&str>) -> Result<(), String> {
        unavailable()
    }
    fn invoke(&self, _request: Request) -> Result<Response, String> {
        unavailable()
    }
    /// Run a long-running command on the cancellable background task channel.
    /// Hosts that do not support background execution fall back to `invoke`.
    fn invoke_background(&self, request: Request) -> Result<Response, String> {
        self.invoke(request)
    }
    /// Return UI progress and notification requests queued since the last call.
    /// The embedding application drains these from its UI thread.
    fn drain_ui_events(&self) -> Vec<PluginUiEvent> {
        Vec::new()
    }
    /// Current plugin-published context values from `host::set_context` for
    /// the active catalog generation. I/O-free; safe to read for menu checks.
    fn context_values(&self) -> BTreeMap<String, ContextValue> {
        BTreeMap::new()
    }
    /// Request cooperative cancellation of a plugin background task.
    fn cancel_task(&self, _plugin_id: &str, _task_id: &str) -> bool {
        false
    }
}

fn unavailable<T>() -> Result<T, String> {
    Err("Plugin host is unavailable".into())
}

/// For headless consumers with no configured plugin host.
pub struct NoPlugins;
impl PluginService for NoPlugins {}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PluginDiagnostic {
    pub id: String,
    pub load_micros: u64,
    pub timeouts: u64,
    pub traps: u64,
    pub recent_error: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_service_reports_unavailable_host_and_sources() {
        let service = NoPlugins;
        let status = service.source_status();
        assert!(!status.available);
        assert!(!status.configured);
        assert_eq!(status.valid_sources, 0);
        assert!(!status.has_errors());
        assert!(status.config_path.is_none());
        assert_eq!(
            service.marketplace_settings(),
            MarketplaceSettings::default()
        );
        assert!(!service.marketplace(&MarketplaceQuery::default()).available);
    }
}
