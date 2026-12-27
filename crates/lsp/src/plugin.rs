//! Language adapter. A plugin either handles a method in Wasm, or opts
//! into a language server whose executable is chosen by the host.
mod assets;
mod events;
mod index;
pub(crate) mod stub_index;
pub(crate) mod symbols;
#[cfg(test)]
mod tests;
mod workspace;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

use open_deveco_core::plugin::{Catalog, Language, PluginService, Request};
use open_deveco_core::{
    CodeLabel, CompletionItem, CompletionKind, CoreError, CoreResult, Diagnostic, FoldingRange,
    HoverInfo, InlayHint, LanguageId, OutlineSymbol, PluginLspCompletion, PluginLspProvider,
    PluginLspServerSpec, PluginLspSymbol, PluginLspSymbolKind, SignatureHelp, TextPosition,
    TextRange,
};
use serde_json::{Value, json};

use crate::jsonrpc::{self, LspClient};
use crate::manager::LspManager;

// Wasm providers see one opaque document URI. Never turn their URIs into host filenames.
const DOCUMENT_URI: &str = "open-deveco:current";

#[derive(Default)]
pub(super) struct PluginLanguages {
    pub(crate) service: Option<Arc<dyn PluginService>>,
    pub(crate) lsp_provider: Option<Arc<dyn PluginLspProvider>>,
    servers: RwLock<BTreeMap<String, Arc<Server>>>,
    pub(super) dynamic_servers: RwLock<BTreeMap<DynamicServerKey, Arc<DynamicServer>>>,
    pub(crate) syntax: Option<Arc<dyn open_deveco_core::SyntaxService>>,
    disk: RwLock<index::FileIndex>,
    pub(crate) stubs: Mutex<stub_index::StubIndexState>,
    completion_resolves: Mutex<PluginCompletionCache>,
    pending_actions: Mutex<PendingCodeActionCache>,
    assets: RwLock<BTreeMap<String, Arc<assets::Assets>>>,
}

static NEXT_PLUGIN_RESOLVE_ID: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(1 << 60);

struct CachedPluginCompletion {
    generation: u64,
    path: PathBuf,
    version: i64,
    lang_index: usize,
    raw: Value,
}

#[derive(Default)]
pub(super) struct PluginCompletionCache {
    items: BTreeMap<u64, CachedPluginCompletion>,
    order: std::collections::VecDeque<u64>,
}

impl PluginCompletionCache {
    pub(super) fn insert(
        &mut self,
        generation: u64,
        path: &Path,
        version: i64,
        lang_index: usize,
        raw: Value,
    ) -> u64 {
        const MAX_CACHED: usize = 2048;
        while self.order.len() >= MAX_CACHED {
            if let Some(oldest) = self.order.pop_front() {
                self.items.remove(&oldest);
            }
        }
        let id = NEXT_PLUGIN_RESOLVE_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.order.push_back(id);
        self.items.insert(
            id,
            CachedPluginCompletion {
                generation,
                path: path.to_path_buf(),
                version,
                lang_index,
                raw,
            },
        );
        id
    }

    pub(super) fn clear_generation(&mut self, generation: u64) {
        self.items.retain(|_, v| v.generation == generation);
        self.order.retain(|id| self.items.contains_key(id));
    }
}

pub(super) struct PendingPluginAction {
    pub(super) generation: u64,
    pub(super) version: i64,
    pub(super) lang_index: usize,
    pub(super) raw: Value,
    pub(super) uris: BTreeMap<String, PathBuf>,
    pub(super) snapshot: Arc<open_deveco_core::WorkspaceEditSnapshot>,
}

#[derive(Default)]
pub(super) struct PendingCodeActionCache {
    items: BTreeMap<(PathBuf, String, Option<String>), PendingPluginAction>,
    order: std::collections::VecDeque<(PathBuf, String, Option<String>)>,
}

impl PendingCodeActionCache {
    pub(super) fn insert(
        &mut self,
        path: &Path,
        title: &str,
        kind: Option<&str>,
        entry: PendingPluginAction,
    ) {
        const MAX_PENDING: usize = 256;
        let key = (
            path.to_path_buf(),
            title.to_owned(),
            kind.map(str::to_owned),
        );
        if !self.items.contains_key(&key) {
            while self.order.len() >= MAX_PENDING {
                if let Some(old) = self.order.pop_front() {
                    self.items.remove(&old);
                }
            }
            self.order.push_back(key.clone());
        }
        self.items.insert(key, entry);
    }

    pub(super) fn get(
        &self,
        path: &Path,
        title: &str,
        kind: Option<&str>,
    ) -> Option<&PendingPluginAction> {
        let key = (
            path.to_path_buf(),
            title.to_owned(),
            kind.map(str::to_owned),
        );
        self.items.get(&key)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) struct DynamicServerKey {
    pub(super) plugin_id: String,
    pub(super) server_name: String,
    pub(super) workspace_root: PathBuf,
}

pub(super) struct DynamicServer {
    pub(super) key: DynamicServerKey,
    pub(super) spec: PluginLspServerSpec,
    pub(super) provider: Arc<dyn PluginLspProvider>,
    pub(super) generation: u64,
    pub(super) cancelled: Arc<AtomicBool>,
    init_lock: Mutex<()>,
    pub(super) client: RwLock<Option<Arc<LspClient>>>,
    pub(super) open: Mutex<BTreeMap<PathBuf, (i64, String, String)>>,
    started_bg: AtomicBool,
    bg_in_flight: AtomicBool,
}

impl DynamicServer {
    pub(super) fn new(
        key: DynamicServerKey,
        spec: PluginLspServerSpec,
        provider: Arc<dyn PluginLspProvider>,
        generation: u64,
    ) -> Self {
        Self {
            key,
            spec,
            provider,
            generation,
            cancelled: Arc::new(AtomicBool::new(false)),
            init_lock: Mutex::new(()),
            client: RwLock::new(None),
            open: Mutex::new(BTreeMap::new()),
            started_bg: AtomicBool::new(false),
            bg_in_flight: AtomicBool::new(false),
        }
    }

    pub(super) fn ensure_client(&self) -> CoreResult<Arc<LspClient>> {
        if let Some(client) = self
            .client
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            return Ok(client.clone());
        }
        let _guard = self.init_lock.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(client) = self
            .client
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            return Ok(client.clone());
        }
        if self.cancelled.load(Ordering::Acquire) {
            return Err(inactive());
        }
        let cmd = self
            .provider
            .resolve_command(
                &self.key.plugin_id,
                &self.key.server_name,
                &self.key.workspace_root,
            )
            .map_err(CoreError::ProcessFailed)?;
        if self.cancelled.load(Ordering::Acquire) {
            return Err(inactive());
        }
        let init_options = self
            .provider
            .initialization_options(
                &self.key.plugin_id,
                &self.key.server_name,
                &self.key.workspace_root,
            )
            .map_err(CoreError::ProcessFailed)?
            .unwrap_or(Value::Null);
        let provider = Arc::clone(&self.provider);
        let plugin_id = self.key.plugin_id.clone();
        let server_name = self.key.server_name.clone();
        let workspace_root = self.key.workspace_root.clone();
        let config_resolver: crate::jsonrpc::ConfigResolver = Arc::new(move || {
            match provider.workspace_configuration(&plugin_id, &server_name, &workspace_root) {
                Ok(value) => value,
                Err(err) => {
                    log::warn!(
                        "Plugin LSP workspace_configuration failed for {plugin_id}/{server_name}: {err}"
                    );
                    None
                }
            }
        });
        let launch = crate::jsonrpc::ServerLaunchConfig {
            env: cmd.env,
            init_options,
            config_resolver: Some(config_resolver),
            has_workspace_configuration: true,
        };
        let client = LspClient::start_configured(
            format!("{}/{}", self.key.plugin_id, self.key.server_name),
            Path::new(&cmd.command),
            &cmd.args,
            &self.key.workspace_root,
            launch,
            Some(&self.cancelled),
        )?;
        let client = Arc::new(client);
        *self.client.write().unwrap_or_else(|e| e.into_inner()) = Some(client.clone());
        Ok(client)
    }

    pub(super) fn active_client(&self) -> Option<Arc<LspClient>> {
        self.client
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .cloned()
    }

    pub(super) fn sync_open_doc(
        &self,
        client: &LspClient,
        path: &Path,
        wire_language_id: &str,
        text: &str,
    ) -> CoreResult<()> {
        let mut open = self.open.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((version, sent, sent_lang)) = open.get_mut(path) {
            if sent_lang != wire_language_id {
                let _ = client.did_close(path);
                client.did_open_as(path, wire_language_id, text)?;
                *version = 1;
                text.clone_into(sent);
                *sent_lang = wire_language_id.to_owned();
            } else if sent.as_str() != text {
                client.change_from(path, *version + 1, sent, text)?;
                *version += 1;
                text.clone_into(sent);
            }
        } else {
            client.did_open_as(path, wire_language_id, text)?;
            open.insert(
                path.to_owned(),
                (1, text.to_owned(), wire_language_id.to_owned()),
            );
        }
        Ok(())
    }
}

pub(super) struct Server {
    plugin_id: String,
    program: PathBuf,
    args: Vec<String>,
    connection: Mutex<Connection>,
}

#[derive(Default)]
struct Connection {
    // Initialize on the requesting worker, outside the document lock. A
    // concurrent close or plugin unload must never wait on a subprocess.
    client: Arc<OnceLock<Result<Arc<LspClient>, String>>>,
    // Latest full text sent to this sidecar, so consecutive requests for
    // the same revision do not cause redundant didChange notifications.
    open: BTreeMap<PathBuf, (i64, String)>,
}

pub(crate) fn decode_outline(
    path: &Path,
    text: &str,
    data: &Value,
) -> CoreResult<Vec<open_deveco_core::OutlineSymbol>> {
    Ok(symbols::Symbols::decode(path, text, data)?.outline)
}

fn build_server(
    plugin_id: &str,
    language_id: &str,
    executable: PathBuf,
    args: Vec<String>,
) -> CoreResult<Arc<Server>> {
    if plugin_id.is_empty()
        || language_id.is_empty()
        || !executable.is_absolute()
        || !executable.is_file()
    {
        return Err(CoreError::InvalidInput(
            "language server requires plugin and language ids and an absolute path to an executable".into(),
        ));
    }
    let program = executable
        .canonicalize()
        .map_err(|e| CoreError::InvalidInput(e.to_string()))?;
    Ok(Arc::new(Server {
        plugin_id: plugin_id.to_owned(),
        program,
        args,
        connection: Mutex::default(),
    }))
}

impl LspManager {
    /// Use the same immutable catalog snapshots as the editor.
    pub fn with_plugins(service: Arc<dyn PluginService>) -> Self {
        Self {
            plugins: PluginLanguages {
                service: Some(service),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    /// Structural queries can provide folds and symbols without a server.
    pub fn with_syntax(mut self, syntax: Arc<dyn open_deveco_core::SyntaxService>) -> Self {
        self.plugins.syntax = Some(syntax);
        self
    }

    /// Attach a dynamic [`PluginLspProvider`] used for on-demand plugin and
    /// Zed extension language server resolution and `CodeLabel` rendering.
    pub fn with_lsp_provider(mut self, provider: Arc<dyn PluginLspProvider>) -> Self {
        self.plugins.lsp_provider = Some(provider);
        self
    }

    /// Host-only opt-in. Executable and arguments never come from a plugin,
    /// workspace file or Wasm message. The plugin must also hold the server grant.
    pub fn register_language_server(
        &self,
        plugin_id: &str,
        language_id: &str,
        executable: PathBuf,
        args: Vec<String>,
    ) -> CoreResult<()> {
        let server = build_server(plugin_id, language_id, executable, args)?;
        self.plugins
            .servers
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(language_id.to_owned(), server);
        self.update_routes();
        Ok(())
    }

    /// Atomically replace host-configured language servers when
    /// `language-servers.toml` changes. Removed or changed servers retire their
    /// existing sidecar processes without restarting the IDE.
    pub fn replace_language_servers(
        &self,
        servers: Vec<(String, String, PathBuf, Vec<String>)>,
    ) -> CoreResult<()> {
        let mut next = BTreeMap::new();
        for (plugin_id, language_id, executable, args) in servers {
            if next.contains_key(&language_id) {
                return Err(CoreError::InvalidInput(format!(
                    "Duplicate language server mapping for {language_id}"
                )));
            }
            let server = build_server(&plugin_id, &language_id, executable, args)?;
            next.insert(language_id, server);
        }
        let previous = {
            let mut current = self
                .plugins
                .servers
                .write()
                .unwrap_or_else(|e| e.into_inner());
            std::mem::replace(&mut *current, next)
        };
        for server in previous.values() {
            let connection =
                std::mem::take(&mut *server.connection.lock().unwrap_or_else(|e| e.into_inner()));
            if let Some(Ok(client)) = connection.client.get() {
                client.clone().retire();
            }
        }
        self.update_routes();
        Ok(())
    }

    /// Release processes after plugin lifecycle or workspace changes. Preserve
    /// the host's explicit mappings for later reactivation.
    pub fn refresh_plugins(&self) {
        self.release_plugin_connections();
        *self.registry.write().unwrap_or_else(|e| e.into_inner()) = None;
        self.update_routes();
    }

    pub(crate) fn release_plugin_connections(&self) {
        self.clear_disk_index();
        self.plugins
            .assets
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        for doc in self
            .docs
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .values_mut()
        {
            doc.plugin_symbols = None;
        }
        for server in self
            .plugins
            .servers
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .values()
        {
            let old =
                std::mem::take(&mut *server.connection.lock().unwrap_or_else(|e| e.into_inner()));
            if let Some(Ok(client)) = old.client.get() {
                client.clone().retire();
            }
        }
        let retired_dynamic = {
            let mut guard = self
                .plugins
                .dynamic_servers
                .write()
                .unwrap_or_else(|e| e.into_inner());
            std::mem::take(&mut *guard)
        };
        for server in retired_dynamic.into_values() {
            server.cancelled.store(true, Ordering::Release);
            server
                .open
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clear();
            if let Some(client) = server
                .client
                .write()
                .unwrap_or_else(|e| e.into_inner())
                .take()
            {
                client.retire();
            }
        }
    }

    #[cfg(test)]
    pub(super) fn plugin_document<'a>(
        &'a self,
        path: &'a Path,
        text: &'a str,
    ) -> CoreResult<Document<'a>> {
        let catalog = self
            .plugins
            .service
            .as_deref()
            .ok_or_else(inactive)?
            .catalog();
        let language = catalog.language_for_path(path).ok_or_else(inactive)?;
        let index = catalog
            .languages
            .iter()
            .position(|l| std::ptr::eq(l, language))
            .ok_or_else(inactive)?;
        self.provider_document(path, text, catalog, index)
    }

    pub(crate) fn provider_document<'a>(
        &'a self,
        path: &'a Path,
        text: &'a str,
        catalog: Arc<Catalog>,
        index: usize,
    ) -> CoreResult<Document<'a>> {
        let service = self.plugins.service.as_deref().ok_or_else(inactive)?;
        let language = catalog.languages.get(index).ok_or_else(inactive)?;
        let kind = LanguageId::from_path(path, &catalog);
        let (base, alias) = crate::registry::targets(path, kind, &catalog).ok_or_else(inactive)?;
        let target = if language.targets.is_empty() {
            if language.id != base {
                return Err(inactive());
            }
            base
        } else if language.targets.iter().any(|s| s == base) {
            base
        } else {
            alias
                .filter(|id| language.targets.iter().any(|s| s == id))
                .ok_or_else(inactive)?
        }
        .to_owned();
        let server = if language.server {
            self.plugins
                .servers
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .get(&language.id)
                .filter(|server| server.plugin_id == language.plugin_id)
                .cloned()
        } else {
            None
        };
        Ok(Document {
            manager: self,
            service,
            catalog,
            backend: DocumentBackend::LanguageExtension {
                index,
                target,
                server,
            },
            path,
            text,
        })
    }

    pub(crate) fn plugin_server_document<'a>(
        &'a self,
        path: &'a Path,
        text: &'a str,
        registry: &crate::registry::Registry,
        spec_idx: usize,
    ) -> CoreResult<Document<'a>> {
        let service = self.plugins.service.as_deref().ok_or_else(inactive)?;
        let root = self.workspace_root_snapshot().ok_or_else(|| {
            CoreError::InvalidInput("language server requires a workspace".into())
        })?;
        let server = self.ensure_dynamic_server(registry, spec_idx, &root)?;
        let wire_language_id = resolve_wire_language_id(path, &registry.catalog, &server.spec);
        Ok(Document {
            manager: self,
            service,
            catalog: registry.catalog.clone(),
            backend: DocumentBackend::PluginServer {
                server,
                wire_language_id,
            },
            path,
            text,
        })
    }

    pub(crate) fn ensure_dynamic_server(
        &self,
        registry: &crate::registry::Registry,
        spec_idx: usize,
        root: &Path,
    ) -> CoreResult<Arc<DynamicServer>> {
        let provider = self.plugins.lsp_provider.clone().ok_or_else(inactive)?;
        let spec = registry.servers.get(spec_idx).ok_or_else(inactive)?;
        let key = DynamicServerKey {
            plugin_id: spec.plugin_id.clone(),
            server_name: spec.server_name.clone(),
            workspace_root: root.to_path_buf(),
        };
        if let Some(existing) = self
            .plugins
            .dynamic_servers
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(&key)
            .filter(|srv| srv.generation == registry.catalog.generation)
        {
            return Ok(existing.clone());
        }
        let mut servers = self
            .plugins
            .dynamic_servers
            .write()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(existing) = servers
            .get(&key)
            .filter(|srv| srv.generation == registry.catalog.generation)
        {
            return Ok(existing.clone());
        }
        let next = Arc::new(DynamicServer::new(
            key.clone(),
            spec.clone(),
            provider,
            registry.catalog.generation,
        ));
        if let Some(previous) = servers.insert(key, next.clone()) {
            previous.cancelled.store(true, Ordering::Release);
            if let Some(client) = previous
                .client
                .write()
                .unwrap_or_else(|e| e.into_inner())
                .take()
            {
                client.retire();
            }
        }
        Ok(next)
    }

    pub(crate) fn warmup_plugin_servers(
        &self,
        path: &Path,
        language: LanguageId,
        content: &str,
        fresh_open: bool,
    ) {
        if self.in_process_only || self.plugins.lsp_provider.is_none() {
            return;
        }
        let Some(root) = self.workspace_root_snapshot() else {
            return;
        };
        let registry = self.registry();
        let mut seen_specs = std::collections::BTreeSet::new();
        for binding in registry.chain(path, language, crate::registry::Method::Completion) {
            let crate::registry::Source::PluginServer(spec_idx) = binding.source else {
                continue;
            };
            if !seen_specs.insert(spec_idx) {
                continue;
            }
            let Ok(server) = self.ensure_dynamic_server(&registry, spec_idx, &root) else {
                continue;
            };
            if server.active_client().is_some() {
                continue;
            }
            let should_launch = if fresh_open {
                server
                    .bg_in_flight
                    .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                    .is_ok()
            } else {
                !server.started_bg.swap(true, Ordering::AcqRel)
                    && server
                        .bg_in_flight
                        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                        .is_ok()
            };
            if !should_launch {
                continue;
            }
            server.started_bg.store(true, Ordering::Release);
            let wire_id =
                resolve_wire_language_id(path, &registry.catalog, &registry.servers[spec_idx]);
            let doc_path = path.to_path_buf();
            let doc_text = content.to_owned();
            let _ = std::thread::Builder::new()
                .name(format!("plugin-lsp-{}", server.key.server_name))
                .spawn(move || {
                    struct ResetInFlight<'a>(&'a AtomicBool);
                    impl Drop for ResetInFlight<'_> {
                        fn drop(&mut self) {
                            self.0.store(false, Ordering::Release);
                        }
                    }
                    let _guard = ResetInFlight(&server.bg_in_flight);
                    match server.ensure_client() {
                        Ok(client) => {
                            if !server.cancelled.load(Ordering::Acquire)
                                && let Err(err) =
                                    server.sync_open_doc(&client, &doc_path, &wire_id, &doc_text)
                            {
                                log::debug!(
                                    "Plugin LSP background didOpen failed for {}/{}: {err}",
                                    server.key.plugin_id,
                                    server.key.server_name
                                );
                            }
                        }
                        Err(err) => {
                            log::debug!(
                                "Plugin LSP lazy startup skipped/failed for {}/{}: {err}",
                                server.key.plugin_id,
                                server.key.server_name
                            );
                        }
                    }
                });
        }
    }
    pub(crate) fn resolve_plugin_completion(
        &self,
        path: &Path,
        content: &str,
        item: &CompletionItem,
    ) -> CoreResult<Option<CompletionItem>> {
        let Some(resolve_id) = item.resolve_id else {
            return Ok(None);
        };
        let Some(service) = self.plugins.service.as_ref() else {
            return Ok(None);
        };
        let expired = || CoreError::InvalidInput("Completion expired".into());
        let version = self.document_revision(path, content).ok_or_else(expired)?;
        let entry = {
            let cache = self
                .plugins
                .completion_resolves
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let Some(found) = cache.items.get(&resolve_id) else {
                return Ok(None);
            };
            if found.path != path || found.version != version {
                return Err(expired());
            }
            (found.generation, found.lang_index, found.raw.clone())
        };
        let catalog = service.catalog();
        if catalog.generation != entry.0 {
            return Err(expired());
        }
        if entry.2.get("label").and_then(Value::as_str) != Some(item.label.as_str()) {
            return Err(expired());
        }
        let Some(lang) = catalog.languages.get(entry.1) else {
            return Err(expired());
        };
        let response = service
            .invoke(Request {
                generation: catalog.generation,
                kind: "completionResolve".into(),
                language: lang.id.clone(),
                target: path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or_default()
                    .to_owned(),
                text: content.to_owned(),
                data: entry.2.clone(),
                ..Default::default()
            })
            .map_err(CoreError::ProcessFailed)?;
        if service.catalog().generation != catalog.generation
            || self.document_revision(path, content) != Some(version)
        {
            return Err(expired());
        }
        let resolved = if response.data.is_null() {
            let mut updated = item.clone();
            updated.resolve_id = None;
            updated
        } else {
            jsonrpc::resolve_completion_value(entry.2, response.data)?
        };
        Ok(Some(resolved))
    }
}

fn inactive() -> CoreError {
    CoreError::InvalidInput("plugin language is no longer active".into())
}

impl PluginLanguages {
    pub(super) fn resolve(&self, path: &Path) -> LanguageId {
        match &self.service {
            Some(service) => LanguageId::from_path(path, &service.catalog()),
            None => LanguageId::builtin(path).unwrap_or(LanguageId::PlainText),
        }
    }

    pub(super) fn close_document(&self, path: &Path) {
        for server in self
            .servers
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .values()
        {
            let mut connection = server.connection.lock().unwrap_or_else(|e| e.into_inner());
            if connection.open.remove(path).is_some()
                && let Some(Ok(client)) = connection.client.get()
                && let Err(err) = client.did_close(path)
            {
                log::warn!("Plugin LSP didClose failed: {err}");
            }
        }
        for server in self
            .dynamic_servers
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .values()
        {
            let mut open = server.open.lock().unwrap_or_else(|e| e.into_inner());
            if open.remove(path).is_some()
                && let Some(client) = server.active_client()
                && let Err(err) = client.did_close(path)
            {
                log::warn!("Dynamic plugin LSP didClose failed: {err}");
            }
        }
    }
}

pub(super) enum DocumentBackend {
    LanguageExtension {
        index: usize,
        target: String,
        server: Option<Arc<Server>>,
    },
    PluginServer {
        server: Arc<DynamicServer>,
        wire_language_id: String,
    },
}

pub(super) struct Document<'a> {
    manager: &'a LspManager,
    service: &'a dyn PluginService,
    catalog: Arc<Catalog>,
    backend: DocumentBackend,
    path: &'a Path,
    text: &'a str,
}

impl Document<'_> {
    pub(super) fn extension_server(&self) -> Option<&Arc<Server>> {
        match &self.backend {
            DocumentBackend::LanguageExtension { server, .. } => server.as_ref(),
            DocumentBackend::PluginServer { .. } => None,
        }
    }

    pub(super) fn target_name(&self) -> Option<&str> {
        match &self.backend {
            DocumentBackend::LanguageExtension { target, .. } => Some(target.as_str()),
            DocumentBackend::PluginServer { .. } => None,
        }
    }

    fn language(&self) -> CoreResult<&Language> {
        match &self.backend {
            DocumentBackend::LanguageExtension { index, .. } => {
                self.catalog.languages.get(*index).ok_or_else(inactive)
            }
            DocumentBackend::PluginServer { .. } => Err(inactive()),
        }
    }

    pub(super) fn dynamic_client(
        &self,
        server: &DynamicServer,
        wire_language_id: &str,
    ) -> CoreResult<Arc<LspClient>> {
        self.check_generation()?;
        let revision = self
            .manager
            .docs
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(self.path)
            .map(|doc| doc.version);
        let client = server.ensure_client()?;
        self.check_generation()?;
        let docs = self.manager.docs.read().unwrap_or_else(|e| e.into_inner());
        if docs.get(self.path).map(|doc| doc.version) != revision
            || docs
                .get(self.path)
                .is_some_and(|doc| doc.content != self.text)
        {
            return Err(inactive());
        }
        drop(docs);
        server.sync_open_doc(&client, self.path, wire_language_id, self.text)?;
        Ok(client)
    }

    fn check_generation(&self) -> CoreResult<()> {
        if self.service.catalog().generation != self.catalog.generation {
            return Err(inactive());
        }
        Ok(())
    }

    fn client(&self, server: &Server) -> CoreResult<Arc<LspClient>> {
        self.check_generation()?;
        let id = &self.language()?.id;
        let root = self
            .manager
            .workspace_root
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .ok_or_else(|| {
                CoreError::InvalidInput("language server requires a workspace".into())
            })?;
        let revision = self
            .manager
            .docs
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(self.path)
            .map(|doc| doc.version);
        let slot = server
            .connection
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .client
            .clone();
        let client = slot
            .get_or_init(|| {
                LspClient::start(id, &server.program, &server.args, &root)
                    .map(Arc::new)
                    .map_err(|err| err.to_string())
            })
            .as_ref()
            .map_err(|err| CoreError::ProcessFailed(err.clone()))?;
        self.check_generation()?;
        let docs = self.manager.docs.read().unwrap_or_else(|e| e.into_inner());
        if docs.get(self.path).map(|doc| doc.version) != revision
            || docs
                .get(self.path)
                .is_some_and(|doc| doc.content != self.text)
        {
            return Err(inactive());
        }
        let mut conn = server.connection.lock().unwrap_or_else(|e| e.into_inner());
        if !Arc::ptr_eq(&slot, &conn.client) {
            return Err(inactive());
        }
        if let Some((version, sent)) = conn.open.get_mut(self.path) {
            if sent.as_str() != self.text {
                client.change_from(self.path, *version + 1, sent, self.text)?;
                *version += 1;
                self.text.clone_into(sent);
            }
        } else {
            let kind = LanguageId::from_path(self.path, &self.catalog);
            let (_, wire_id) = self
                .catalog
                .language_targets(self.path, kind)
                .ok_or_else(inactive)?;
            client.did_open_as(self.path, wire_id, self.text)?;
            conn.open
                .insert(self.path.to_owned(), (1, self.text.to_owned()));
        }
        Ok(client.clone())
    }

    fn query<T: Default>(
        &self,
        kind: &str,
        pos: TextPosition,
        mut params: Value,
        decode: impl FnOnce(&Value) -> CoreResult<T>,
        native: impl FnOnce(&LspClient) -> CoreResult<T>,
    ) -> CoreResult<T> {
        self.check_generation()?;
        let result = match &self.backend {
            DocumentBackend::PluginServer {
                server,
                wire_language_id,
                ..
            } => {
                let client = self.dynamic_client(server, wire_language_id)?;
                native(&client)?
            }
            DocumentBackend::LanguageExtension { target, server, .. } => {
                let language = self.language()?;
                if language.providers.iter().any(|provider| provider == kind) {
                    params["textDocument"]["uri"] = json!(DOCUMENT_URI);
                    if !language.targets.is_empty() {
                        params["languageId"] = json!(target);
                    }
                    params["position"] = json!({ "line": pos.line, "character": pos.column });
                    let request = Request {
                        generation: self.catalog.generation,
                        kind: kind.into(),
                        language: language.id.clone(),
                        target: if params.get("workspaceDocuments").is_some()
                            || (kind == "documentSymbol" && language.index_workspace)
                        {
                            String::new()
                        } else {
                            self.path
                                .file_name()
                                .and_then(|name| name.to_str())
                                .unwrap_or_default()
                                .to_owned()
                        },
                        text: self.text.to_owned(),
                        line: pos.line,
                        column: pos.column,
                        data: params,
                        ..Default::default()
                    };
                    let response = self
                        .service
                        .invoke(request)
                        .map_err(CoreError::ProcessFailed)?;
                    if response.data.is_null() {
                        T::default()
                    } else {
                        decode(&response.data)?
                    }
                } else if let Some(server) = server
                    && (language.methods.is_empty()
                        || language.methods.iter().any(|name| name == kind))
                {
                    let client = self.client(server)?;
                    native(&client)?
                } else {
                    T::default()
                }
            }
        };
        self.check_generation()?;
        Ok(result)
    }

    /// These requests are native LSP extensions. Do not forward them as
    /// generic guest code actions or let a guest select a host command.
    pub(super) fn sidecar<T>(
        &self,
        method: &str,
        request: impl FnOnce(&LspClient) -> CoreResult<Option<T>>,
    ) -> CoreResult<Option<T>> {
        self.check_generation()?;
        match &self.backend {
            DocumentBackend::PluginServer {
                server,
                wire_language_id,
                ..
            } => {
                let client = self.dynamic_client(server, wire_language_id)?;
                let result = request(&client)?;
                self.check_generation()?;
                Ok(result)
            }
            DocumentBackend::LanguageExtension { server, .. } => {
                let language = self.language()?;
                let Some(server) = server else {
                    return Ok(None);
                };
                if !language.methods.is_empty() && !language.methods.iter().any(|m| m == method) {
                    return Ok(None);
                }
                let client = self.client(server)?;
                let result = request(&client)?;
                self.check_generation()?;
                Ok(result)
            }
        }
    }

    pub(super) fn format(&self) -> CoreResult<Option<String>> {
        let tab_size = match &self.backend {
            DocumentBackend::LanguageExtension { .. } => self.language()?.tab_size,
            DocumentBackend::PluginServer { .. } => self
                .catalog
                .language_for_path(self.path)
                .map_or(4, |l| l.tab_size),
        };
        let result: Option<String> = self.query(
            "format",
            TextPosition::default(),
            json!({}),
            |data| {
                data.as_str()
                    .map(|s| Some(s.to_owned()))
                    .ok_or_else(|| CoreError::InvalidInput("format must return a string".into()))
            },
            |client| client.format(self.path, self.text, tab_size),
        )?;
        Ok(result)
    }

    pub(super) fn diagnostics(&self) -> CoreResult<Vec<Diagnostic>> {
        self.query(
            "diagnostics",
            TextPosition::default(),
            json!({}),
            |data| {
                let mut entries = jsonrpc::parse_publish_diagnostics(&json!({
                    "uri": DOCUMENT_URI, "diagnostics": data,
                }))
                .ok_or_else(|| CoreError::InvalidInput("diagnostics must return an array".into()))?
                .1;
                for entry in &mut entries {
                    entry.file = self.path.to_owned();
                }
                Ok(entries)
            },
            |client| Ok(client.document_diagnostics(self.path).unwrap_or_default()),
        )
    }

    #[cfg(test)]
    pub(super) fn complete(&self, pos: TextPosition) -> CoreResult<Vec<CompletionItem>> {
        Ok(self
            .complete_labeled(pos)?
            .into_iter()
            .map(|(item, _)| item)
            .collect())
    }

    pub(super) fn complete_labeled(
        &self,
        pos: TextPosition,
    ) -> CoreResult<Vec<(CompletionItem, Option<CodeLabel>)>> {
        if let DocumentBackend::PluginServer {
            server,
            wire_language_id,
        } = &self.backend
        {
            let client = self.dynamic_client(server, wire_language_id)?;
            let items_with_meta = client.complete_with_meta(self.path, pos)?;
            self.check_generation()?;
            return Ok(apply_completion_code_labels(
                &server.spec,
                server.provider.as_ref(),
                &client,
                self.path,
                items_with_meta,
            ));
        }
        let mut items: Vec<(CompletionItem, Option<CodeLabel>)> = self
            .query(
                "completion",
                pos,
                json!({}),
                |data| {
                    let version = self
                        .manager
                        .document_revision(self.path, self.text)
                        .unwrap_or(0);
                    let parsed = jsonrpc::parse_completion_response_with_raw(data);
                    let lang_index = match self.backend {
                        DocumentBackend::LanguageExtension { index, .. } => index,
                        DocumentBackend::PluginServer { .. } => 0,
                    };
                    let mut cache = self
                        .manager
                        .plugins
                        .completion_resolves
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    cache.clear_generation(self.catalog.generation);
                    Ok(parsed
                        .into_iter()
                        .map(|(mut item, raw)| {
                            if raw.get("data").is_some_and(|v| !v.is_null())
                                && version > 0
                                && matches!(self.backend, DocumentBackend::LanguageExtension { .. })
                            {
                                item.resolve_id = Some(cache.insert(
                                    self.catalog.generation,
                                    self.path,
                                    version,
                                    lang_index,
                                    raw,
                                ));
                            }
                            item
                        })
                        .collect())
                },
                |client| client.complete(self.path, pos),
            )?
            .into_iter()
            .map(|item| (item, None))
            .collect();
        let language = self.language()?;
        for (label, insert_text) in &language.snippets {
            items.push((
                CompletionItem {
                    additional_text_edits: Vec::new(),
                    resolve_id: None,
                    label: label.clone(),
                    kind: CompletionKind::Snippet,
                    insert_text: Some(insert_text.clone()),
                    detail: None,
                    documentation: None,
                    range: None,
                    filter_text: None,
                    sort_text: None,
                },
                None,
            ));
        }
        if !language.snippet_source.is_empty() || !language.extra_snippet_sources.is_empty() {
            let assets = self
                .manager
                .plugins
                .assets(&language.id, self.catalog.generation);
            items.extend(
                assets
                    .snippets(language)
                    .iter()
                    .cloned()
                    .map(|item| (item, None)),
            );
        }
        items.extend(language.keywords.iter().map(|word| {
            (
                CompletionItem {
                    additional_text_edits: Vec::new(),
                    resolve_id: None,
                    label: word.clone(),
                    kind: CompletionKind::Keyword,
                    insert_text: None,
                    detail: None,
                    documentation: None,
                    range: None,
                    filter_text: None,
                    sort_text: None,
                },
                None,
            )
        }));
        Ok(items)
    }

    pub(super) fn hover(&self, pos: TextPosition) -> CoreResult<Option<HoverInfo>> {
        self.query(
            "hover",
            pos,
            json!({}),
            |data| Ok(jsonrpc::parse_hover_response(data)),
            |client| client.hover(self.path, pos),
        )
    }

    pub(super) fn signature_help(&self, pos: TextPosition) -> CoreResult<Option<SignatureHelp>> {
        self.query(
            "signatureHelp",
            pos,
            json!({}),
            |data| Ok(jsonrpc::parse_signature_help_response(data)),
            |client| client.signature_help(self.path, pos),
        )
    }

    pub(super) fn inlay_hints(&self, range: TextRange) -> CoreResult<Vec<InlayHint>> {
        self.query(
            "inlayHint",
            range.start,
            json!({"range": jsonrpc::range_to_json(range)}),
            |data| Ok(jsonrpc::parse_inlay_hints_response(data)),
            |client| client.inlay_hints(self.path, range),
        )
    }

    pub(super) fn folding_ranges(&self) -> CoreResult<Vec<FoldingRange>> {
        if let DocumentBackend::LanguageExtension { .. } = &self.backend {
            let lang = self.language()?;
            if !lang.queries.folds.is_empty()
                && !lang.providers.iter().any(|kind| kind == "foldingRange")
                && let Some(syntax) = &self.manager.plugins.syntax
            {
                self.check_generation()?;
                let tree =
                    syntax.structure(&format!("plugin:{}", lang.id), self.path, self.text)?;
                self.check_generation()?;
                return Ok(tree.folds);
            }
        }
        self.query(
            "foldingRange",
            TextPosition::default(),
            json!({}),
            |data| Ok(jsonrpc::parse_folding_ranges_response(data)),
            |client| client.folding_ranges(self.path),
        )
    }
}

fn resolve_wire_language_id(path: &Path, catalog: &Catalog, spec: &PluginLspServerSpec) -> String {
    let kind = LanguageId::from_path(path, catalog);
    let lang_name = catalog
        .language_for_path(path)
        .map(|lang| lang.name.as_str());
    let fallback_id = catalog
        .language_targets(path, kind)
        .map(|(_, specific)| specific)
        .unwrap_or("plaintext");
    let alias = lang_name.or(match fallback_id {
        "ets" => Some("ArkTS"),
        "typescript" => Some("TypeScript"),
        "typescriptreact" => Some("TSX"),
        "javascript" => Some("JavaScript"),
        "javascriptreact" => Some("JSX"),
        "cpp" => Some("C++"),
        "c" => Some("C"),
        "rust" => Some("Rust"),
        "cangjie" => Some("Cangjie"),
        "json" => Some("JSON"),
        "json5" => Some("JSON5"),
        "css" => Some("CSS"),
        "hml" => Some("HML"),
        _ => None,
    });
    spec.wire_language_id(alias, Some(fallback_id), fallback_id)
        .to_owned()
}

fn apply_completion_code_labels(
    spec: &PluginLspServerSpec,
    provider: &dyn PluginLspProvider,
    client: &LspClient,
    path: &Path,
    items_with_meta: Vec<(CompletionItem, Option<PluginLspCompletion>)>,
) -> Vec<(CompletionItem, Option<CodeLabel>)> {
    if items_with_meta.is_empty() {
        return Vec::new();
    }
    let descriptors: Vec<PluginLspCompletion> = items_with_meta
        .iter()
        .map(|(item, meta)| {
            meta.clone().unwrap_or_else(|| PluginLspCompletion {
                label: item.label.clone(),
                label_details: None,
                detail: item.detail.clone(),
                kind: Some(completion_kind_to_plugin(item.kind)),
                insert_text_format: None,
            })
        })
        .collect();
    let labels =
        match provider.labels_for_completions(&spec.plugin_id, &spec.server_name, &descriptors) {
            Ok(labels) => labels,
            Err(err) => {
                log::debug!(
                    "labels_for_completions failed for {}/{}: {err}",
                    spec.plugin_id,
                    spec.server_name
                );
                return items_with_meta
                    .into_iter()
                    .map(|(item, _)| (item, None))
                    .collect();
            }
        };
    let mut padded_labels = labels;
    if padded_labels.len() < items_with_meta.len() {
        padded_labels.resize(items_with_meta.len(), None);
    }
    items_with_meta
        .into_iter()
        .zip(padded_labels)
        .map(|((mut item, _), opt_label)| {
            let opt_label = opt_label.filter(|l| !l.text().is_empty());
            if let Some(code_label) = &opt_label {
                let original_label = item.label.clone();
                if item.insert_text.is_none() {
                    item.insert_text = Some(original_label);
                }
                if let Some(filter_text) = code_label.filter_text() {
                    item.filter_text = Some(filter_text);
                }
                let display_text = code_label.text();
                if let Some(resolve_id) = item.resolve_id {
                    client.update_labeled_resolve(path, resolve_id, display_text.clone());
                }
                item.label = display_text;
            }
            (item, opt_label)
        })
        .collect()
}

pub(super) fn completion_kind_to_plugin(
    kind: CompletionKind,
) -> open_deveco_core::PluginLspCompletionKind {
    use open_deveco_core::PluginLspCompletionKind as P;
    match kind {
        CompletionKind::Text => P::Text,
        CompletionKind::Method => P::Method,
        CompletionKind::Function => P::Function,
        CompletionKind::Property => P::Property,
        CompletionKind::Variable => P::Variable,
        CompletionKind::Class => P::Class,
        CompletionKind::Interface => P::Interface,
        CompletionKind::Struct => P::Struct,
        CompletionKind::Keyword => P::Keyword,
        CompletionKind::Snippet => P::Snippet,
    }
}

pub(super) fn completion_kind_to_plugin_symbol(kind: CompletionKind) -> PluginLspSymbolKind {
    match kind {
        CompletionKind::Text => PluginLspSymbolKind::Variable,
        CompletionKind::Method => PluginLspSymbolKind::Method,
        CompletionKind::Function => PluginLspSymbolKind::Function,
        CompletionKind::Property => PluginLspSymbolKind::Property,
        CompletionKind::Variable => PluginLspSymbolKind::Variable,
        CompletionKind::Class => PluginLspSymbolKind::Class,
        CompletionKind::Interface => PluginLspSymbolKind::Interface,
        CompletionKind::Struct => PluginLspSymbolKind::Struct,
        CompletionKind::Keyword | CompletionKind::Snippet => PluginLspSymbolKind::Constant,
    }
}

pub(super) fn outline_kind_to_plugin_symbol(kind: &str) -> PluginLspSymbolKind {
    match kind
        .split_whitespace()
        .next_back()
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "file" => PluginLspSymbolKind::File,
        "module" => PluginLspSymbolKind::Module,
        "namespace" => PluginLspSymbolKind::Namespace,
        "package" => PluginLspSymbolKind::Package,
        "class" => PluginLspSymbolKind::Class,
        "method" => PluginLspSymbolKind::Method,
        "property" => PluginLspSymbolKind::Property,
        "field" => PluginLspSymbolKind::Field,
        "constructor" => PluginLspSymbolKind::Constructor,
        "enum" => PluginLspSymbolKind::Enum,
        "interface" => PluginLspSymbolKind::Interface,
        "function" => PluginLspSymbolKind::Function,
        "variable" => PluginLspSymbolKind::Variable,
        "constant" | "const" => PluginLspSymbolKind::Constant,
        "string" => PluginLspSymbolKind::String,
        "number" => PluginLspSymbolKind::Number,
        "boolean" => PluginLspSymbolKind::Boolean,
        "array" => PluginLspSymbolKind::Array,
        "object" => PluginLspSymbolKind::Object,
        "key" => PluginLspSymbolKind::Key,
        "null" => PluginLspSymbolKind::Null,
        "enummember" => PluginLspSymbolKind::EnumMember,
        "struct" => PluginLspSymbolKind::Struct,
        "event" => PluginLspSymbolKind::Event,
        "operator" => PluginLspSymbolKind::Operator,
        "typeparameter" => PluginLspSymbolKind::TypeParameter,
        _ => PluginLspSymbolKind::Function,
    }
}

pub(super) fn apply_outline_code_labels(
    spec: &PluginLspServerSpec,
    provider: &dyn PluginLspProvider,
    outline: Vec<OutlineSymbol>,
) -> Vec<(OutlineSymbol, Option<CodeLabel>)> {
    if outline.is_empty() {
        return Vec::new();
    }
    let mut parents: Vec<(usize, String)> = Vec::new();
    let descriptors: Vec<PluginLspSymbol> = outline
        .iter()
        .map(|sym| {
            while parents.last().is_some_and(|(d, _)| *d >= sym.depth) {
                parents.pop();
            }
            let container_name = parents.last().map(|(_, n)| n.clone());
            parents.push((sym.depth, sym.name.clone()));
            PluginLspSymbol {
                kind: outline_kind_to_plugin_symbol(&sym.kind),
                name: sym.name.clone(),
                container_name,
            }
        })
        .collect();
    let labels = match provider.labels_for_symbols(&spec.plugin_id, &spec.server_name, &descriptors)
    {
        Ok(labels) => labels,
        Err(err) => {
            log::debug!(
                "labels_for_symbols (document) failed for {}/{}: {err}",
                spec.plugin_id,
                spec.server_name
            );
            return outline.into_iter().map(|s| (s, None)).collect();
        }
    };
    let mut padded = labels;
    if padded.len() < outline.len() {
        padded.resize(outline.len(), None);
    }
    outline
        .into_iter()
        .zip(padded)
        .map(|(s, opt)| (s, opt.filter(|l| !l.text().is_empty())))
        .collect()
}
