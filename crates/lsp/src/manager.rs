use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};

use open_deveco_core::{LanguageId, ResourceEntry, ToolchainSettings};

use crate::jsonrpc::{self, LspClient};

pub(super) struct OpenDoc {
    pub(super) language: LanguageId,
    pub(super) content: String,
    pub(super) version: i64,
    pub(super) plugin_symbols: Option<(u64, Vec<open_deveco_core::WorkspaceSymbol>)>,
}

mod backend;
mod events;
mod packages;
use crate::registry::{Adapter, Registry};
use backend::Backend;
use packages::ServerKey;

#[derive(Default)]
pub(super) struct Sidecars {
    backends: BTreeMap<ServerKey, Arc<Backend>>,
    /// Keep affinity stable between didOpen and didClose. A document edit
    /// must not query the filesystem or drift to another active server.
    affinity: HashMap<PathBuf, PathBuf>,
    registry: Arc<Registry>,
    oxk: bool,
    pub(super) settings: ToolchainSettings,
    root: Option<PathBuf>,
    product: String,
}

impl Sidecars {
    fn close(&mut self, path: &Path, language: LanguageId) {
        for route in self.registry.native(path, language) {
            if let Some(server) = self.backend(route, path) {
                server.close(path);
            }
        }
        self.affinity.remove(path);
    }

    fn send(&mut self, manager: &LspManager, path: &Path, doc: &OpenDoc, previous: Option<&str>) {
        for route in self.registry.native(path, doc.language) {
            self.sync_route(manager, route, path, doc, previous);
        }
    }

    fn sync_route(
        &mut self,
        manager: &LspManager,
        route: Adapter,
        path: &Path,
        doc: &OpenDoc,
        previous: Option<&str>,
    ) {
        if let Some(server) = self.ensure(manager, route, doc.language, Some(path)) {
            server.send(path, doc, previous);
        }
    }

    fn ensure(
        &mut self,
        manager: &LspManager,
        route: Adapter,
        language: LanguageId,
        document: Option<&Path>,
    ) -> Option<&Arc<Backend>> {
        if manager.in_process_only || !route.enabled(self.oxk) {
            return None;
        }
        let key = self.route_key(route, document)?;
        let root = key.root.clone();
        Some(self.backends.entry(key).or_insert_with(|| {
            Backend::start(
                route,
                root,
                self.settings.clone(),
                manager.arkts_override.clone(),
                manager.toolchains.get(&language).cloned(),
            )
        }))
    }
}

/// 多语言 LSP 管理器。
#[derive(Default)]
pub struct LspManager {
    pub(super) api_catalog: crate::migration::catalog::Catalog,
    pub(crate) in_process_only: bool,
    pub(super) api_index: Mutex<crate::source::ApiIndex>,
    pub(super) api_index_dirty: std::sync::atomic::AtomicBool,
    pub(super) workspace_index: Mutex<crate::oxc_engine::index::WorkspaceIndex>,
    pub(super) offline_revision: std::sync::atomic::AtomicU64,
    pub(super) i18n: crate::i18n::Cache,
    pub(super) lint_policy: crate::oxc_engine::policy::PolicyCache,
    pub(super) toolchains: HashMap<LanguageId, Arc<dyn open_deveco_core::LanguageToolchainService>>,
    pub(super) workspace_root: RwLock<Option<PathBuf>>,
    pub(super) arkts_override: Option<(PathBuf, Option<PathBuf>)>,
    pub(super) system_oxk: bool,
    pub(super) docs: RwLock<HashMap<PathBuf, OpenDoc>>,
    pub(super) document_clock: std::sync::atomic::AtomicI64,
    pub(super) sidecars: Mutex<Sidecars>,
    pub(super) registry: RwLock<Option<Arc<Registry>>>,
    pub(super) plugins: crate::plugin::PluginLanguages,
    pub(super) resources: RwLock<Vec<ResourceEntry>>,
    pub(crate) system_resources: crate::oxc_engine::resources::system::SystemResources,
}

impl std::fmt::Debug for LspManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LspManager").finish()
    }
}

impl LspManager {
    pub fn new() -> Self {
        Self::default()
    }

    /// Use local parsers and semantic checks without discovering or starting sidecars.
    pub fn in_process() -> Self {
        Self {
            in_process_only: true,
            ..Self::default()
        }
    }

    pub fn with_toolchains(
        mut self,
        tools: impl IntoIterator<Item = Arc<dyn open_deveco_core::LanguageToolchainService>>,
    ) -> Self {
        self.toolchains = tools
            .into_iter()
            .map(|tool| (tool.language(), tool))
            .collect();
        self
    }

    pub(super) fn prepare_backends(&self, root: &Path, languages: &[LanguageId], reload_cpp: bool) {
        let mut servers = self.sidecars.lock().unwrap_or_else(|e| e.into_inner());
        if servers.root.as_deref() != Some(root) {
            return;
        }
        let mut retired = vec![];
        if reload_cpp {
            servers.backends.retain(|key, backend| {
                if key.route == Adapter::Clangd {
                    retired.push(backend.clone());
                    return false;
                }
                true
            });
        }
        for &(language, route, target) in &[
            (LanguageId::Rust, Adapter::Rust, "rust"),
            (LanguageId::Cangjie, Adapter::Cangjie, "cangjie"),
            (LanguageId::Cpp, Adapter::Clangd, "cpp"),
        ] {
            let replay = route == Adapter::Clangd && reload_cpp;
            if (!replay && !languages.contains(&language))
                || !servers
                    .registry
                    .adapters
                    .get(target)
                    .is_some_and(|set| set.contains(&route))
            {
                continue;
            }
            if replay {
                for (path, doc) in self.docs.read().unwrap_or_else(|e| e.into_inner()).iter() {
                    if doc.language == language {
                        servers.affinity.remove(path);
                        servers.sync_route(self, route, path, doc, None);
                    }
                }
            }
            // The workspace root isn't an arbitrary Cangjie package. Each
            // package is started lazily when its first document is opened.
            if route != Adapter::Cangjie && !servers.backends.keys().any(|k| k.route == route) {
                let _ = servers.ensure(self, route, language, None);
            }
        }
        drop(servers);
        for backend in retired {
            backend.stop();
        }
    }

    pub(super) fn infer_language(&self, path: &Path) -> LanguageId {
        if let Some(doc) = self
            .docs
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(path)
            && !matches!(doc.language, LanguageId::PlainText | LanguageId::Plugin)
        {
            return doc.language;
        }
        self.plugins.resolve(path)
    }

    pub(super) fn open_docs_snapshot(&self) -> Vec<(PathBuf, String)> {
        self.docs
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .filter(|(_, doc)| matches!(doc.language, LanguageId::ArkTs | LanguageId::TypeScript))
            .map(|(p, doc)| (p.clone(), doc.content.clone()))
            .collect()
    }

    pub(super) fn sdk_ets_dirs(&self) -> Vec<PathBuf> {
        let settings = self
            .sidecars
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .settings
            .clone();
        let Some(raw) = settings
            .sdk_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return Vec::new();
        };
        let path = PathBuf::from(raw);
        if !path.is_absolute() || !path.is_dir() {
            return Vec::new();
        }
        let sdk = [
            path.clone(),
            path.join("default").join("openharmony"),
            path.join("openharmony"),
        ]
        .into_iter()
        .find(|candidate| {
            candidate.join("ets").is_dir() || candidate.file_name().is_some_and(|n| n == "ets")
        })
        .unwrap_or(path);
        let mut dirs = Vec::new();
        for root in [Some(sdk.clone()), sdk.parent().map(|p| p.join("hms"))]
            .into_iter()
            .flatten()
        {
            let ets = if root.file_name().is_some_and(|n| n == "ets") {
                root
            } else {
                root.join("ets")
            };
            if ets.is_dir() {
                dirs.push(ets);
            }
        }
        dirs.sort();
        dirs.dedup();
        dirs
    }

    pub(super) fn workspace_root_snapshot(&self) -> Option<PathBuf> {
        self.workspace_root
            .read()
            .ok()
            .and_then(|guard| guard.clone())
    }

    pub(super) fn sdk_root_snapshot(&self) -> Option<PathBuf> {
        let settings = self
            .sidecars
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .settings
            .clone();
        settings
            .sdk_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .filter(|p| p.is_dir())
    }

    pub(super) fn select_product(&self, root: &Path, product: &str) {
        let mut servers = self.sidecars.lock().unwrap_or_else(|e| e.into_inner());
        if servers.root.as_deref() == Some(root) && servers.product != product {
            product.clone_into(&mut servers.product);
            self.invalidate_offline_index();
        }
    }

    /// Take all compatibility inputs together. A concurrent switch must never
    /// pair the previous root with the next workspace's product or SDK.
    pub(super) fn compatibility_context(&self) -> Option<(PathBuf, String, PathBuf)> {
        let servers = self.sidecars.lock().unwrap_or_else(|e| e.into_inner());
        let root = servers.root.clone()?;
        let product = servers.product.clone();
        let sdk = PathBuf::from(servers.settings.sdk_path.as_deref()?.trim());
        drop(servers);
        sdk.is_dir().then_some((root, product, sdk))
    }

    pub(super) fn resources_snapshot(&self) -> Vec<ResourceEntry> {
        self.resources
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Pin a native arkts-lsp executable and, optionally, the HMS SDK.
    /// Only absolute paths are accepted. An invalid explicit setting never
    /// silently launches another binary from PATH.
    pub fn with_arkts_lsp(mut self, executable: PathBuf, hms_path: Option<PathBuf>) -> Self {
        self.arkts_override = Some((executable, hms_path));
        self
    }

    /// Allow this host to discover the optional system oxk installation.
    /// Other embedders must supply an explicit OXK_PATH to start oxk.
    pub fn with_system_oxk(mut self) -> Self {
        self.system_oxk = true;
        self
    }

    pub(crate) fn update_routes(&self) {
        let registry = self.registry();
        let mut servers = self.sidecars.lock().unwrap_or_else(|e| e.into_inner());
        let old = std::mem::replace(&mut servers.registry, registry.clone());
        if old.adapters == registry.adapters {
            return;
        }
        let mut retired = Vec::new();
        servers.backends.retain(|key, backend| {
            let keep = registry
                .adapters
                .values()
                .any(|set| set.contains(&key.route));
            if !keep {
                retired.push(backend.clone());
            }
            keep
        });
        // Preserve processes and document versions unrelated to this change.
        for (path, doc) in self.docs.read().unwrap_or_else(|e| e.into_inner()).iter() {
            let before = old.native(path, doc.language);
            let after = registry.native(path, doc.language);
            for route in before.difference(&after) {
                if let Some(backend) = servers.backend(*route, path) {
                    backend.close(path);
                }
                if matches!(route, Adapter::Cangjie | Adapter::Clangd) {
                    servers.affinity.remove(path);
                }
            }
            for route in after.difference(&before) {
                servers.sync_route(self, *route, path, doc, None);
            }
        }
        drop(servers);
        for backend in retired {
            backend.stop();
        }
    }

    pub(crate) fn client(
        &self,
        route: Adapter,
        document: Option<(&Path, LanguageId)>,
    ) -> Option<Arc<LspClient>> {
        // Select the document and its server in the same workspace. An analysis
        // queued before a project switch must not send an old URI to a new process.
        let servers = self.sidecars.lock().unwrap_or_else(|e| e.into_inner());
        let server = match document {
            Some((path, _)) => servers.backend(route, path)?,
            None => servers.backends.get(&ServerKey {
                route,
                root: servers.root.clone()?,
            })?,
        }
        .clone();
        if let Some((path, language)) = document {
            let docs = self.docs.read().unwrap_or_else(|e| e.into_inner());
            if docs.get(path)?.language != language {
                return None;
            }
        }
        drop(servers);
        // Never hold the routing lock while waiting for initialize or an RPC.
        server.client()
    }

    pub(crate) fn active_client(&self, route: Adapter, path: &Path) -> Option<Arc<LspClient>> {
        let servers = self.sidecars.lock().unwrap_or_else(|e| e.into_inner());
        servers.backend(route, path)?.active()
    }

    pub(crate) fn toolchain_settings(&self) -> ToolchainSettings {
        self.sidecars
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .settings
            .clone()
    }

    pub(super) fn configure_backends(&self, root: Option<&Path>, settings: &ToolchainSettings) {
        let registry = self.registry();
        let mut servers = self.sidecars.lock().unwrap_or_else(|e| e.into_inner());
        let switch = root.is_none() || servers.root.as_deref() != root;
        let sdk_changed = servers.settings.sdk_path != settings.sdk_path;
        let node_changed = servers.settings.node_path != settings.node_path;
        let cj_changed = servers.settings.cangjie_home != settings.cangjie_home;
        let rust_changed = servers.settings.cargo_home != settings.cargo_home;
        let cpp_changed = servers.settings.clangd != settings.clangd
            || servers.settings.ndk_path != settings.ndk_path;
        let adapters_changed = servers.registry.adapters != registry.adapters;
        servers.registry = registry;
        if !switch
            && !sdk_changed
            && !node_changed
            && !adapters_changed
            && !cj_changed
            && !rust_changed
            && !cpp_changed
        {
            return;
        }
        let restart = |route: Adapter| {
            switch
                || sdk_changed
                || adapters_changed
                || match route {
                    Adapter::Cangjie => cj_changed,
                    Adapter::Rust => rust_changed,
                    Adapter::Clangd => cpp_changed,
                    _ => node_changed,
                }
        };
        let mut retired = Vec::new();
        servers.backends.retain(|key, backend| {
            if restart(key.route) {
                retired.push(backend.clone());
                return false;
            }
            true
        });
        servers.oxk =
            self.system_oxk || std::env::var_os("OXK_PATH").is_some_and(|path| !path.is_empty());
        servers.root = root.map(Path::to_owned);
        servers.settings = settings.clone();
        if switch || sdk_changed {
            self.invalidate_offline_index();
        }
        if switch {
            servers.product.clear();
            servers.affinity.clear();
            *self
                .workspace_root
                .write()
                .unwrap_or_else(|e| e.into_inner()) = servers.root.clone();
            self.docs.write().unwrap_or_else(|e| e.into_inner()).clear();
            self.i18n.reset();
            self.resources
                .write()
                .unwrap_or_else(|e| e.into_inner())
                .clear();
            self.release_plugin_connections();
        } else {
            // Restart only affected backends, preserving unsaved changes.
            let docs = self.docs.read().unwrap_or_else(|e| e.into_inner());
            for (path, doc) in docs.iter() {
                for route in servers.registry.native(path, doc.language) {
                    if restart(route) {
                        servers.sync_route(self, route, path, doc, None);
                    }
                }
            }
        }
        drop(servers);
        for backend in retired {
            backend.stop();
        }
    }

    pub(super) fn sync_document(&self, path: &Path, language: LanguageId, content: &str) {
        let mut servers = self.sidecars.lock().unwrap_or_else(|e| e.into_inner());
        let mut docs = self.docs.write().unwrap_or_else(|e| e.into_inner());
        if docs
            .get(path)
            .is_some_and(|old| old.language == language && old.content == content)
        {
            return;
        }
        let old = docs.insert(
            path.to_owned(),
            OpenDoc {
                language,
                content: content.to_owned(),
                version: self.next_document_revision(),
                plugin_symbols: None,
            },
        );
        let previous = old.as_ref().and_then(|old| {
            if old.language != language {
                servers.close(path, old.language);
                self.plugins.close_document(path);
                None
            } else {
                self.plugins.invalidate_document(path);
                Some(old.content.as_str())
            }
        });
        let fresh_open = previous.is_none();
        servers.send(self, path, &docs[path], previous);
        drop(docs);
        drop(servers);
        self.mark_stub_dirty(path);
        self.warmup_plugin_servers(path, language, content, fresh_open);
    }

    pub(super) fn remove_document(&self, path: &Path) {
        let mut servers = self.sidecars.lock().unwrap_or_else(|e| e.into_inner());
        let removed = self
            .docs
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .remove(path);
        if let Some(doc) = removed {
            self.plugins.close_document(path);
            servers.close(path, doc.language);
            drop(servers);
            self.reload_or_drop_stub_file(path);
        }
    }
}
