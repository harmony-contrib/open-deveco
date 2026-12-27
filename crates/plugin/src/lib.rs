//! Local package installer and isolated Wasm component host.
//! UI-independent. Privileged host tools are separate from Wasm execution.
mod annotations;
#[doc(hidden)]
pub mod cli;
mod dependency;
mod dev_watch;
mod editor;
mod events;
pub(crate) mod grammar_cache;
mod host_api;
mod lifecycle;
mod lsp_provider;
mod marketplace;
pub use api::marketplace::MarketplaceSource;
use api::marketplace::*;
mod package;
pub use open_deveco_core::plugin::point;
mod refactor;
mod registry;
mod runtime;
mod secrets;
mod service;
mod source;
mod storage;
mod tasks;
pub mod tools;
mod ui;
mod workspace_settings;
pub use workspace_settings::path as workspace_settings_path;
mod windows;
pub mod zed_runtime;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, Mutex, OnceLock, RwLock,
    atomic::{AtomicU64, Ordering},
};

use api::{Catalog, Context, PluginService, Release, Request, Response};
pub use lifecycle::{Lifecycle, LifecycleKind};
pub use open_deveco_core::plugin as api;
pub use package::PluginManifest;
use package::{Package, ValidateManifest};
use registry::{Entry, Index, Record, Registry, remove_copy, writer_lock};
use runtime::Runtime;
pub use secrets::{MemorySecretVault, SecretVault};
pub use source::package_digest;
use source::{Import, Sources};

/// Read named syntax nodes for the supplied document. The host owns parser selection.
pub type SyntaxReader =
    Arc<dyn Fn(&str, &str) -> Result<Vec<api::host::SyntaxNode>, String> + Send + Sync>;

/// One host per application profile. Management is serialized. Readers only
/// take a short lock to clone a snapshot, including during package compilation.
type ContextMap = BTreeMap<String, (u64, BTreeMap<String, api::ContextValue>)>;

pub struct PluginHost {
    dir: PathBuf,
    sources: Sources,
    source_path: Option<PathBuf>,
    source_configured: bool,
    market: RwLock<Arc<marketplace::Cache>>,
    current: Arc<RwLock<Arc<Registry>>>,
    syntax: OnceLock<SyntaxReader>,
    closes: OnceLock<std::sync::mpsc::SyncSender<Arc<Registry>>>,
    events: OnceLock<std::sync::mpsc::SyncSender<api::host::HostEvent>>,
    writer: Mutex<()>,
    engine: OnceLock<Result<Runtime, String>>,
    lifecycle: OnceLock<lifecycle::Observer>,
    on_change: OnceLock<Box<dyn Fn() + Send + Sync>>,
    watchers: RwLock<Vec<Arc<dyn Fn() + Send + Sync>>>,
    changes: AtomicU64,
    contexts: Arc<RwLock<ContextMap>>,
    tasks: Arc<tasks::TaskHub>,
    secrets: RwLock<Option<Arc<dyn SecretVault>>>,
    dev_watch: Mutex<Option<dev_watch::Handle>>,
    zed_callbacks: RwLock<zed_runtime::ZedHostCallbacks>,
    lsp_status_listeners: Arc<Mutex<Vec<open_deveco_core::PluginLspStatusListener>>>,
    lsp_task_cancels: lsp_provider::LspTaskCancels,
}

impl PluginHost {
    /// Import a user-owned directory of data-only plugins. Privileged and
    /// executable packages still require explicit installation and consent.
    pub fn discover_declarative(&self, directory: &Path) -> Result<Vec<String>, String> {
        let entries = match fs::read_dir(directory) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
            other => other.map_err(|e| e.to_string())?,
        };
        let mut paths = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|e| e.to_string())?;
            if entry.file_type().map_err(|e| e.to_string())?.is_dir() {
                paths.push(entry.path());
            }
        }
        paths.sort();
        let mut found = vec![];
        for dir in paths {
            let import = match self.sources.local(&dir) {
                Ok(import) => import,
                Err(e) => {
                    log::warn!("Skipping plugin {}: {e}", dir.display());
                    continue;
                }
            };
            let m = &import.package.manifest;
            if m.component.is_some()
                || !m.permissions.is_empty()
                || !m.languages.is_empty()
                || !m.commands.is_empty()
                || m.extensions.iter().any(|e| {
                    !matches!(
                        e.point.as_str(),
                        "project.template"
                            | "project.fileTemplate"
                            | "json5.schema"
                            | "zed.iconTheme"
                            | "zed.snippets"
                    )
                })
                || m.themes.is_empty() && m.extensions.is_empty()
            {
                continue;
            }
            let id = m.id.clone();
            if self.snapshot().index.records.get(&id).is_some_and(|r| {
                r.digest == import.package.digest && Path::new(&r.source) == import.source
            }) {
                continue;
            }
            let result = self.update(|state| {
                let replace = if let Some(record) = state.index.records.get(&id) {
                    if record.pin.is_some() || Path::new(&record.source) != import.source {
                        return Err(format!("Cannot shadow existing plugin {id}"));
                    }
                    Some(id.as_str())
                } else {
                    None
                };
                self.import(state, import, replace)
            });
            match result {
                Ok(id) => found.push(id),
                Err(e) => log::warn!("Skipping plugin {}: {e}", dir.display()),
            }
        }
        Ok(found)
    }
    pub fn open(dir: PathBuf) -> Result<Self, String> {
        Self::open_parsed(dir, Sources::default(), None, false)
    }

    /// Open a profile with an explicit, trusted TOML configuration. Each
    /// `[[sources]]` entry binds an exact plugin `id` to an absolute
    /// `directory` and a 32-byte Ed25519 `public_key` in hexadecimal.
    /// Invalid entries are reported by `source_status` and ignored per entry;
    /// valid entries and the rest of the plugin host remain available.
    /// No source directory is read until a scan, update or signed reload.
    pub fn open_with_sources(dir: PathBuf, bytes: &[u8]) -> Result<Self, String> {
        let sources = Sources::parse(bytes);
        Self::open_parsed(dir, sources, None, true)
    }

    /// Open a profile using a user configuration file. A missing file is the
    /// unconfigured state; read errors and invalid entries are reported through
    /// `source_status` without disabling installed plugins or management.
    pub fn open_with_source_file(dir: PathBuf, path: &Path) -> Result<Self, String> {
        let source_path = Some(path.to_path_buf());
        let (sources, configured) = match fs::read(path) {
            Ok(bytes) => (Sources::parse(&bytes), true),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                (Sources::default(), false)
            }
            Err(error) => (
                Sources::with_error(format!("Cannot read configuration file: {error}")),
                true,
            ),
        };
        Self::open_parsed(dir, sources, source_path, configured)
    }

    fn open_parsed(
        dir: PathBuf,
        sources: Sources,
        source_path: Option<PathBuf>,
        source_configured: bool,
    ) -> Result<Self, String> {
        fs::create_dir_all(dir.join("packages")).map_err(|e| e.to_string())?;
        let current = Registry::load(&dir)?;
        Ok(Self {
            dir,
            sources,
            source_path,
            source_configured,
            market: RwLock::default(),
            current: Arc::new(RwLock::new(Arc::new(current))),
            syntax: OnceLock::new(),
            closes: OnceLock::new(),
            events: OnceLock::new(),
            writer: Mutex::new(()),
            engine: OnceLock::new(),
            lifecycle: OnceLock::new(),
            on_change: OnceLock::new(),
            watchers: RwLock::default(),
            changes: AtomicU64::new(0),
            contexts: Arc::default(),
            tasks: Arc::default(),
            secrets: RwLock::new(None),
            dev_watch: Mutex::new(None),
            zed_callbacks: RwLock::default(),
            lsp_status_listeners: Arc::new(Mutex::new(Vec::new())),
            lsp_task_cancels: Arc::new(Mutex::new(BTreeMap::new())),
        })
    }

    /// Install trusted language manifests embedded by the application.
    /// Only the enabled state is persisted. Executable paths remain host-owned.
    pub fn with_builtin_languages(mut self, manifests: &[&str]) -> Result<Self, String> {
        let mut next = (*self.snapshot()).clone();
        for text in manifests {
            let manifest = PluginManifest::builtin(text)?;
            if next
                .builtins
                .insert(manifest.id.clone(), Arc::new(manifest))
                .is_some()
            {
                return Err("Duplicate built-in plugin ID".into());
            }
        }
        next.exclude_shadowed();
        next.rebuild()?;
        self.current = Arc::new(RwLock::new(Arc::new(next)));
        Ok(self)
    }

    /// Compare the active project and grant snapshot immediately before a tool runs.
    pub fn workspace_matches(&self, root: &Path, generation: u64) -> bool {
        let snapshot = self.snapshot();
        snapshot.workspace.as_deref() == Some(root.as_os_str())
            && snapshot.catalog.generation == generation
    }

    /// Bind an optional syntax provider. It must never reenter a guest.
    pub fn set_syntax_reader(&self, reader: SyntaxReader) -> Result<(), String> {
        self.syntax
            .set(reader)
            .map_err(|_| "Syntax reader already registered".into())
    }

    /// Replace the OS keyring backend used by `storage.secrets`. Headless hosts
    /// and tests can install an in-memory vault before invoking plugins.
    pub fn set_secret_vault(&self, vault: Arc<dyn SecretVault>) -> Result<(), String> {
        let mut slot = self.secrets.write().unwrap_or_else(|e| e.into_inner());
        if slot.is_some() {
            return Err("Plugin secret vault already set".into());
        }
        *slot = Some(vault);
        Ok(())
    }

    fn secret_vault(&self) -> Arc<dyn SecretVault> {
        self.secrets
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .unwrap_or_else(secrets::system)
    }

    fn zed_callbacks(&self) -> zed_runtime::ZedHostCallbacks {
        self.zed_callbacks
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn sync_active_zed_callbacks(&self) {
        let snapshot = self.snapshot();
        for (id, entry) in &snapshot.entries {
            if let Some(Ok(runtime::Compiled::Zed(ext))) = entry.compiled.get() {
                ext.set_callbacks(self.zed_callbacks_for(id));
            }
        }
    }

    /// Install an explicit host approval policy callback for sensitive Zed
    /// extension capabilities (downloads, HTTP, GitHub, npm installs, commands).
    pub fn set_zed_approval_callback(&self, callback: zed_runtime::ZedApprovalCallback) {
        let mut guard = self
            .zed_callbacks
            .write()
            .unwrap_or_else(|e| e.into_inner());
        guard.approval = Some(callback);
        drop(guard);
        self.sync_active_zed_callbacks();
    }

    /// Replace full host callback configuration for Zed extensions.
    pub fn set_zed_host_callbacks(&self, callbacks: zed_runtime::ZedHostCallbacks) {
        *self
            .zed_callbacks
            .write()
            .unwrap_or_else(|e| e.into_inner()) = callbacks;
        self.sync_active_zed_callbacks();
    }

    /// Access (and lazily compile) the singleton Zed extension instance for `id`.
    pub fn zed_extension(
        &self,
        id: &str,
    ) -> Result<Arc<zed_runtime::ZedExtensionInstance>, String> {
        let snapshot = self.snapshot();
        if !snapshot
            .catalog
            .plugins
            .iter()
            .any(|p| p.id == id && p.enabled)
        {
            return Err(format!(
                "Zed extension '{id}' is missing, disabled, or not approved in the current workspace"
            ));
        }
        snapshot
            .entries
            .get(id)
            .ok_or_else(|| format!("Unknown Zed extension '{id}'"))?;
        Ok(self.compiled(&snapshot, id)?.zed()?.clone())
    }

    /// Inspect runtime status, API track, and captured stdio for an installed Zed extension.
    pub fn zed_extension_status(
        &self,
        id: &str,
    ) -> Result<zed_runtime::ZedExtensionStatus, String> {
        Ok(self.zed_extension(id)?.status())
    }

    /// Invoke `init-extension` once on an active Zed extension singleton.
    pub fn zed_init_extension(&self, id: &str) -> Result<(), String> {
        self.zed_extension(id)?
            .init_extension(zed_runtime::ZedCallKind::Background)
    }

    pub fn zed_language_server_command(
        &self,
        id: &str,
        language_server_id: &str,
        worktree: &zed_runtime::ZedWorktreeSnapshot,
    ) -> Result<zed_runtime::ZedCommand, String> {
        self.zed_extension(id)?.language_server_command(
            language_server_id,
            worktree,
            zed_runtime::ZedCallKind::Background,
        )
    }

    pub fn zed_language_server_initialization_options(
        &self,
        id: &str,
        language_server_id: &str,
        worktree: &zed_runtime::ZedWorktreeSnapshot,
    ) -> Result<Option<String>, String> {
        self.zed_extension(id)?
            .language_server_initialization_options(
                language_server_id,
                worktree,
                zed_runtime::ZedCallKind::Interactive,
            )
    }

    pub fn zed_language_server_workspace_configuration(
        &self,
        id: &str,
        language_server_id: &str,
        worktree: &zed_runtime::ZedWorktreeSnapshot,
    ) -> Result<Option<String>, String> {
        self.zed_extension(id)?
            .language_server_workspace_configuration(
                language_server_id,
                worktree,
                zed_runtime::ZedCallKind::Interactive,
            )
    }

    pub fn zed_language_server_initialization_options_schema(
        &self,
        id: &str,
        language_server_id: &str,
        worktree: &zed_runtime::ZedWorktreeSnapshot,
    ) -> Result<Option<String>, String> {
        self.zed_extension(id)?
            .language_server_initialization_options_schema(
                language_server_id,
                worktree,
                zed_runtime::ZedCallKind::Interactive,
            )
    }

    pub fn zed_language_server_workspace_configuration_schema(
        &self,
        id: &str,
        language_server_id: &str,
        worktree: &zed_runtime::ZedWorktreeSnapshot,
    ) -> Result<Option<String>, String> {
        self.zed_extension(id)?
            .language_server_workspace_configuration_schema(
                language_server_id,
                worktree,
                zed_runtime::ZedCallKind::Interactive,
            )
    }

    pub fn zed_language_server_additional_initialization_options(
        &self,
        id: &str,
        language_server_id: &str,
        target_language_server_id: &str,
        worktree: &zed_runtime::ZedWorktreeSnapshot,
    ) -> Result<Option<String>, String> {
        self.zed_extension(id)?
            .language_server_additional_initialization_options(
                language_server_id,
                target_language_server_id,
                worktree,
                zed_runtime::ZedCallKind::Interactive,
            )
    }

    pub fn zed_language_server_additional_workspace_configuration(
        &self,
        id: &str,
        language_server_id: &str,
        target_language_server_id: &str,
        worktree: &zed_runtime::ZedWorktreeSnapshot,
    ) -> Result<Option<String>, String> {
        self.zed_extension(id)?
            .language_server_additional_workspace_configuration(
                language_server_id,
                target_language_server_id,
                worktree,
                zed_runtime::ZedCallKind::Interactive,
            )
    }

    pub fn zed_labels_for_completions(
        &self,
        id: &str,
        language_server_id: &str,
        completions: &[zed_runtime::ZedCompletion],
    ) -> Result<Vec<Option<zed_runtime::ZedCodeLabel>>, String> {
        self.zed_extension(id)?.labels_for_completions(
            language_server_id,
            completions,
            zed_runtime::ZedCallKind::Interactive,
        )
    }

    pub fn zed_labels_for_symbols(
        &self,
        id: &str,
        language_server_id: &str,
        symbols: &[zed_runtime::ZedSymbol],
    ) -> Result<Vec<Option<zed_runtime::ZedCodeLabel>>, String> {
        self.zed_extension(id)?.labels_for_symbols(
            language_server_id,
            symbols,
            zed_runtime::ZedCallKind::Interactive,
        )
    }

    pub fn zed_complete_slash_command_argument(
        &self,
        id: &str,
        command: &zed_runtime::ZedSlashCommand,
        args: &[String],
    ) -> Result<Vec<zed_runtime::ZedSlashCommandCompletion>, String> {
        self.zed_extension(id)?.complete_slash_command_argument(
            command,
            args,
            zed_runtime::ZedCallKind::Interactive,
        )
    }

    pub fn zed_run_slash_command(
        &self,
        id: &str,
        command: &zed_runtime::ZedSlashCommand,
        args: &[String],
        worktree: Option<&zed_runtime::ZedWorktreeSnapshot>,
    ) -> Result<zed_runtime::ZedSlashCommandOutput, String> {
        self.zed_extension(id)?.run_slash_command(
            command,
            args,
            worktree,
            zed_runtime::ZedCallKind::Background,
        )
    }

    pub fn zed_context_server_command(
        &self,
        id: &str,
        context_server_id: &str,
        project: &zed_runtime::ZedProjectSnapshot,
    ) -> Result<zed_runtime::ZedCommand, String> {
        self.zed_extension(id)?.context_server_command(
            context_server_id,
            project,
            zed_runtime::ZedCallKind::Background,
        )
    }

    pub fn zed_context_server_configuration(
        &self,
        id: &str,
        context_server_id: &str,
        project: &zed_runtime::ZedProjectSnapshot,
    ) -> Result<Option<zed_runtime::ZedContextServerConfig>, String> {
        self.zed_extension(id)?.context_server_configuration(
            context_server_id,
            project,
            zed_runtime::ZedCallKind::Interactive,
        )
    }

    pub fn zed_suggest_docs_packages(
        &self,
        id: &str,
        provider_name: &str,
    ) -> Result<Vec<String>, String> {
        self.zed_extension(id)?
            .suggest_docs_packages(provider_name, zed_runtime::ZedCallKind::Interactive)
    }

    pub fn zed_index_docs(
        &self,
        id: &str,
        provider_name: &str,
        package_name: &str,
    ) -> Result<BTreeMap<String, String>, String> {
        self.zed_extension(id)?.index_docs(
            provider_name,
            package_name,
            zed_runtime::ZedCallKind::Background,
        )
    }

    pub fn zed_get_dap_binary(
        &self,
        id: &str,
        adapter_name: &str,
        config: &zed_runtime::ZedDebugTaskDefinition,
        user_installed_path: Option<&str>,
        worktree: &zed_runtime::ZedWorktreeSnapshot,
    ) -> Result<zed_runtime::ZedDebugAdapterBinary, String> {
        self.zed_extension(id)?.get_dap_binary(
            adapter_name,
            config,
            user_installed_path,
            worktree,
            zed_runtime::ZedCallKind::Background,
        )
    }

    pub fn zed_dap_request_kind(
        &self,
        id: &str,
        adapter_name: &str,
        config: &str,
    ) -> Result<zed_runtime::ZedDebugStartRequest, String> {
        self.zed_extension(id)?.dap_request_kind(
            adapter_name,
            config,
            zed_runtime::ZedCallKind::Interactive,
        )
    }

    pub fn zed_dap_config_to_scenario(
        &self,
        id: &str,
        config: &zed_runtime::ZedDebugConfig,
    ) -> Result<zed_runtime::ZedDebugScenario, String> {
        self.zed_extension(id)?
            .dap_config_to_scenario(config, zed_runtime::ZedCallKind::Interactive)
    }

    pub fn zed_dap_locator_create_scenario(
        &self,
        id: &str,
        locator_name: &str,
        build_config_template: &zed_runtime::ZedTaskTemplate,
        resolved_label: &str,
        debug_adapter_name: &str,
    ) -> Result<Option<zed_runtime::ZedDebugScenario>, String> {
        self.zed_extension(id)?.dap_locator_create_scenario(
            locator_name,
            build_config_template,
            resolved_label,
            debug_adapter_name,
            zed_runtime::ZedCallKind::Interactive,
        )
    }

    pub fn zed_run_dap_locator(
        &self,
        id: &str,
        locator_name: &str,
        config: &zed_runtime::ZedTaskTemplate,
    ) -> Result<zed_runtime::ZedDebugRequest, String> {
        self.zed_extension(id)?.run_dap_locator(
            locator_name,
            config,
            zed_runtime::ZedCallKind::Interactive,
        )
    }

    /// Run a command on the cancellable background task channel. Background
    /// invocations queue per persistent plugin instead of failing busy.
    pub fn invoke_background(&self, request: Request) -> Result<Response, String> {
        self.dispatch_from(request, None, true)
    }

    /// Cancel one active background task by its plugin-scoped task ID.
    pub fn cancel_task(&self, plugin_id: &str, task_id: &str) -> bool {
        self.tasks.cancel(plugin_id, task_id)
    }

    /// Drain progress and notification requests for the UI thread.
    pub fn drain_ui_events(&self) -> Vec<api::host::PluginUiEvent> {
        self.tasks.drain()
    }

    /// Notify the embedding application to release services belonging to retired plugins.
    pub fn on_change(&self, callback: impl Fn() + Send + Sync + 'static) -> Result<(), String> {
        self.on_change
            .set(Box::new(callback))
            .map_err(|_| "Plugin callback already set".into())
    }

    /// Register a listener invoked after a committed catalog change. Callbacks
    /// run on the committing thread and must not re-enter the host.
    pub fn subscribe_changes(&self, listener: Arc<dyn Fn() + Send + Sync>) {
        self.watchers
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .push(listener);
    }

    /// Take the newest published catalog generation since the last call.
    pub fn take_catalog_change(&self) -> Option<u64> {
        let generation = self.changes.swap(0, Ordering::AcqRel);
        (generation != 0).then_some(generation)
    }

    fn publish_change(&self, generation: u64) {
        self.changes.fetch_max(generation, Ordering::AcqRel);
        let listeners = self
            .watchers
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        for listener in listeners {
            listener();
        }
    }

    fn snapshot(&self) -> Arc<Registry> {
        self.current
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn runtime(&self) -> Result<&Runtime, String> {
        self.engine
            .get_or_init(Runtime::new)
            .as_ref()
            .map_err(Clone::clone)
    }

    /// Merge a profile changed by another process before applying one edit.
    /// Unchanged packages keep their lazily compiled module handles.
    fn disk_snapshot(&self, previous: &Registry) -> Result<Registry, String> {
        let mut next = Registry::load(&self.dir)?;
        next.builtins = previous.builtins.clone();
        next.exclude_shadowed();
        next.workspace = previous.workspace.clone();
        next.project = previous.project.clone();
        next.workspace_settings = previous.workspace_settings.clone();
        next.catalog = previous.catalog.clone();
        for (id, entry) in &mut next.entries {
            if let Some(old) = previous.entries.get(id)
                && previous.index.records.get(id).map(|r| &r.digest)
                    == next.index.records.get(id).map(|r| &r.digest)
            {
                entry.compiled = old.compiled.clone();
                entry.diagnostics = old.diagnostics.clone();
            }
        }
        next.rebuild()?;
        Ok(next)
    }

    fn update<T>(
        &self,
        change: impl FnOnce(&mut Registry) -> Result<T, String>,
    ) -> Result<T, String> {
        let writer = self
            .writer
            .lock()
            .map_err(|_| "Plugin writer interrupted")?;
        let previous = self.snapshot();
        let file = writer_lock(&self.dir)?;
        let mut next = if Index::read(&self.dir)? == previous.index {
            (*previous).clone()
        } else {
            // Another window or process committed first. Re-read and merge on
            // top of the freshest disk snapshot instead of rejecting the edit.
            self.disk_snapshot(&previous)?
        };
        let before = next.catalog.generation;
        let result = change(&mut next)?;
        if next.catalog.generation == before {
            next.rebuild()?;
        }
        next.index.commit(&self.dir)?;
        let mut active = self.current.write().unwrap_or_else(|e| e.into_inner());
        next.project = active.project.clone();
        if active.catalog.generation != previous.catalog.generation {
            // A workspace switch during compilation invalidates any in-flight calls.
            next.workspace = active.workspace.clone();
            next.workspace_settings = active.workspace_settings.clone();
            next.catalog = active.catalog.clone();
            for entry in next.entries.values_mut() {
                entry.compiled = Arc::default();
            }
            next.rebuild()?;
        }
        let next = Arc::new(next);
        let generation = next.catalog.generation;
        let previous = std::mem::replace(&mut *active, next.clone());
        drop(active);
        self.tasks.retire_except(generation);
        let mut changed = previous.index.records != next.index.records
            || previous.index.disabled_builtins != next.index.disabled_builtins
            || previous.workspace_settings != next.workspace_settings;
        let mut cleanup = Ok(());
        for (id, old) in &previous.entries {
            if next
                .entries
                .get(id)
                .is_none_or(|new| !Arc::ptr_eq(&new.compiled, &old.compiled))
            {
                changed = true;
                old.cancel();
                let record = &previous.index.records[id];
                if !next.entries.contains_key(id) {
                    cleanup = storage::remove(&self.dir, id, record);
                    if let Err(err) = zed_runtime::remove_workdir(&self.dir, id) {
                        cleanup = cleanup.and(Err(err));
                    }
                }
                for digest in
                    std::iter::once(&record.digest).chain(record.previous().map(|p| &p.digest))
                {
                    if !next.index.records.values().any(|r| {
                        &r.digest == digest || r.previous().is_some_and(|p| &p.digest == digest)
                    }) {
                        remove_copy(&self.dir, digest);
                    }
                }
            }
        }
        let workspace_write = next
            .workspace
            .as_ref()
            .filter(|_| previous.workspace_settings != next.workspace_settings)
            .map(|root| {
                (
                    PathBuf::from(root.as_os_str()),
                    next.workspace_settings.clone(),
                )
            });
        drop(file);
        drop(writer);
        if let Some((root, settings)) = workspace_write
            && let Err(error) = workspace_settings::save(&root, &settings)
        {
            log::error!("Cannot persist workspace plugin settings: {error}");
        }
        if previous.index != next.index {
            self.refresh_windows();
        }
        if changed && let Some(callback) = self.on_change.get() {
            callback();
        }
        if previous.catalog.generation != generation || changed {
            self.publish_change(generation);
        }
        self.notify_lifecycle(&previous, &next);
        self.sync_dev_watch();
        cleanup?;
        Ok(result)
    }

    fn import(
        &self,
        state: &mut Registry,
        import: Import,
        replace: Option<&str>,
    ) -> Result<String, String> {
        let started = std::time::Instant::now();
        let Import {
            source,
            package,
            pin,
        } = import;
        let manifest = &package.manifest;
        let id = manifest.id.clone();
        state.check_reserved(manifest)?;
        let mut workspaces = std::collections::BTreeSet::new();
        let enabled = if let Some(old) = replace {
            if id != old {
                return Err("Reload cannot change the plugin ID".into());
            }
            // New capabilities always need renewed user consent.
            if state.entries[old].package.as_ref().is_ok_and(|p| {
                manifest.host == p.manifest.host
                    && manifest
                        .permissions
                        .iter()
                        .all(|perm| p.manifest.permissions.contains(perm))
            }) {
                workspaces.clone_from(&state.index.records[old].workspaces);
                state.index.records[old].enabled
            } else {
                false
            }
        } else {
            if state.entries.contains_key(&id) {
                return Err(format!("Already installed: {id}"));
            }
            manifest.permissions.is_empty()
        };
        let settings = manifest.migrate_settings(
            &state
                .index
                .records
                .get(&id)
                .map(|record| record.settings.clone())
                .unwrap_or_default(),
        );
        let compiled = package
            .component()
            .filter(|_| manifest.format != api::PackageFormat::Zed)
            .map(|b| self.runtime()?.compile(b))
            .transpose()?;
        let mut storage_id = state
            .index
            .records
            .get(&id)
            .and_then(|r| r.storage_id.clone());
        if storage_id.is_none()
            && manifest
                .permissions
                .iter()
                .any(|perm| perm == "storage.private")
        {
            storage_id = Some(storage::allocate(&self.dir)?);
        }
        let record = Record {
            market: None,
            pin,
            storage_id,
            source: source.into_os_string(),
            digest: package.digest.clone(),
            enabled,
            workspaces,
            settings,
        };
        let packages = self.dir.join("packages");
        // Check the proposed registrations before publishing a copy.
        let mut entry = Entry::new(Ok(&package));
        entry.loaded(started);
        if let Some(compiled) = compiled {
            entry.compiled = Arc::new(OnceLock::from(Ok(compiled)));
        }
        state.entries.insert(id.clone(), entry);
        state.index.records.insert(id.clone(), record);
        state.rebuild()?;
        package.persist(&packages)?;
        Ok(id)
    }

    fn compiled<'a>(
        &self,
        snapshot: &'a Registry,
        id: &str,
    ) -> Result<&'a runtime::Compiled, String> {
        snapshot.entries[id]
            .compiled
            .get_or_init(|| {
                let started = std::time::Instant::now();
                let digest = &snapshot.index.records[id].digest;
                let package = Package::read(&self.dir.join("packages").join(digest))?;
                if &package.digest != digest {
                    return Err("Package fingerprint mismatch".into());
                }
                if package.manifest.format == api::PackageFormat::Zed {
                    let instance = self.runtime()?.compile_zed(
                        &self.dir,
                        id,
                        package.component().ok_or("Missing Zed Wasm component")?,
                        self.zed_callbacks_for(id),
                    )?;
                    return Ok(runtime::Compiled::Zed(instance));
                }
                let result = self
                    .runtime()?
                    .compile(package.component().ok_or("Missing plugin component")?);
                snapshot.entries[id].loaded(started);
                result
            })
            .as_ref()
            .map_err(Clone::clone)
    }

    fn dispatch_from(
        &self,
        mut req: Request,
        event: Option<&api::host::HostEvent>,
        background: bool,
    ) -> Result<Response, String> {
        let snapshot = self.snapshot();
        let catalog = &snapshot.catalog;
        if req.generation != 0 && req.generation != catalog.generation {
            return Err("Stale plugin invocation".into());
        }
        req.generation = catalog.generation;
        let context = Context {
            filename: req.target.clone(),
            editor_view: if req.kind == "editor" {
                req.command.clone()
            } else {
                String::new()
            },
            language: req.language.clone(),
            has_selection: !req.selection.is_empty(),
            is_dir: req.data["is_dir"].as_bool().unwrap_or(false),
            read_only: req.data["read_only"].as_bool().unwrap_or(false),
            ..Context::default()
        };
        let mut annotation = false;
        let mut host_text: Option<String> = None;
        let id = match req.kind.as_str() {
            "command" => {
                let location = req.data["location"].as_str().unwrap_or("commandPalette");
                catalog
                    .actions(location, &context)
                    .into_iter()
                    .find(|action| action.command.id == req.command && action.enabled)
                    .ok_or("Command is not available in this context")?
                    .command
                    .plugin_id
            }
            "extension" | "editor" => {
                let ext = catalog
                    .extensions
                    .iter()
                    .find(|e| {
                        e.id == req.command
                            && e.executable
                            && match e.point.as_str() {
                                "plugin.service" | "refactor.provider" => false,
                                "ui.editor" => req.kind == "editor" && e.version == 1,
                                _ => req.kind == "extension",
                            }
                    })
                    .ok_or("Unknown executable contribution")?;
                if ext.point == "ide.events" {
                    events::authorize(catalog, ext, &mut req)?;
                } else if ext.point == "plugin.events" {
                    events::authorize_plugin(catalog, ext, event, &mut req)?;
                } else if ext.point == "ui.editorAnnotations" {
                    annotations::authorize(ext, &mut req)?;
                    annotation = true;
                } else if req.kind == "extension"
                    && matches!(
                        req.data["point"].as_str(),
                        Some("ide.events" | "plugin.events" | "ui.editorAnnotations")
                    )
                {
                    return Err("Reserved IDE event payload".into());
                } else if req.kind == "extension"
                    && matches!(
                        ext.point.as_str(),
                        "index.provider"
                            | "inspection.provider"
                            | "completion.weigher"
                            | "codeInsight.liveTemplate"
                            | "codeInsight.postfixTemplate"
                            | "editor.typedHandler"
                            | "editor.enterHandler"
                    )
                    && !req.text.is_empty()
                {
                    // Preserve explicit host-owned document text for host-side SyntaxService
                    // calls without exposing Request::text in generic guest extension payloads.
                    host_text = Some(std::mem::take(&mut req.text));
                }
                ext.plugin_id.clone()
            }
            "refactor" => refactor::authorize(catalog, &mut req)?,
            kind => {
                let provider = match kind {
                    "completionResolve" => "completion",
                    "codeActionResolve" => "codeAction",
                    other => other,
                };
                catalog
                    .languages
                    .iter()
                    .find(|l| l.id == req.language && l.providers.iter().any(|p| p == provider))
                    .ok_or("Unknown language provider")?
                    .plugin_id
                    .clone()
            }
        };
        let entry = &snapshot.entries[&id];
        let manifest = &entry.package.as_ref().map_err(Clone::clone)?.manifest;
        // Ignore caller-supplied settings even for trusted embedding applications.
        req.settings = catalog
            .plugins
            .iter()
            .find(|plugin| plugin.id == id && plugin.enabled)
            .ok_or("Inactive plugin")?
            .values
            .clone();
        if req.kind == "extension" {
            // Generic providers receive only an explicit payload, never ambient editor context.
            if !annotation {
                req.target.clear();
                req.text.clear();
            }
            req.language.clear();
            req.line = 0;
            req.column = 0;
            req.selection.clear();
        }
        if matches!(req.kind.as_str(), "definition" | "references" | "rename")
            && !manifest
                .languages
                .iter()
                .any(|language| language.id == req.language && language.workspace)
            && let Some(params) = req.data.as_object_mut()
        {
            params.remove("workspaceDocuments");
        }
        let is_editor = req.kind == "editor";
        let editable = is_editor && editor::authorize(manifest, &mut req)?;
        if is_editor
            && req.data["event"] == "submit"
            && !catalog.actions("commandPalette", &context).iter().any(|a| {
                a.enabled && a.command.plugin_id == id && req.data["action"] == a.command.id
            })
        {
            return Err("Editor action unavailable in this view".into());
        }
        if (req.kind == "command" || is_editor)
            && let Some(panel) = req.data.get("panel").filter(|v| !v.is_null())
        {
            let panel_id = panel
                .get("id")
                .and_then(|v| v.as_str())
                .ok_or("Missing panel ID")?;
            if !manifest.commands.iter().any(|cmd| cmd.id == panel_id)
                && !manifest.extensions.iter().any(|ext| ext.id == panel_id)
            {
                return Err("Panel does not belong to this command's plugin".into());
            }
            if let Some(tab) = panel.get("tab")
                && !tab.as_str().is_some_and(package::valid_id)
            {
                return Err("Invalid panel tab".into());
            }
            let fields = panel
                .get("values")
                .and_then(|v| v.as_object())
                .ok_or("Missing panel values")?;
            if fields.len() > 16
                || fields.iter().any(|(key, value)| {
                    key.is_empty()
                        || key.len() > 128
                        || !value.is_boolean() && value.as_str().is_none_or(|s| s.len() > 4096)
                })
            {
                return Err("Invalid panel values".into());
            }
        }
        let granted = |permission: &str| manifest.permissions.iter().any(|p| p == permission);
        if !granted("editor.read-selection") {
            req.selection.clear();
        }
        if !granted("editor.read-document") {
            req.text.clear();
        }
        let (ticket, storage) = if granted("storage.private") {
            let (ticket, values) =
                storage::Ticket::begin(&self.dir, &id, &snapshot.index.records[&id])?;
            (Some(ticket), Some(values))
        } else {
            (None, None)
        };
        let source = annotation.then(|| req.text.clone());
        let is_command = req.kind == "command";
        let call = api::storage::Call {
            request: req,
            storage,
        };
        let api::storage::Reply {
            response: reply,
            storage,
        } = self.invoke_component(&snapshot, &id, call, host_text.as_deref(), background)?;
        if let Some(text) = source {
            annotations::check_reply(manifest, &text, &reply)?;
        }
        if is_editor {
            editor::check_reply(&reply, editable)?;
        }
        if reply.replace_selection.is_some()
            && (!is_command
                || context.read_only
                || !context.has_selection
                || !granted("editor.replace-selection"))
        {
            return Err("Selection edit not permitted".into());
        }
        if let Some(values) = storage {
            ticket
                .ok_or("Missing storage.private permission")?
                .commit(self, &snapshot, values)?;
        }
        Ok(reply)
    }
}

impl PluginService for PluginHost {
    fn source_status(&self) -> api::PluginSourceStatus {
        api::PluginSourceStatus {
            available: true,
            config_path: self.source_path.clone(),
            configured: self.source_configured,
            valid_sources: self.sources.len(),
            file_error: self.sources.file_error.clone(),
            issues: self.sources.issues.clone(),
        }
    }
    fn diagnostics(&self) -> Vec<api::PluginDiagnostic> {
        let snapshot = self.snapshot();
        snapshot
            .catalog
            .plugins
            .iter()
            .map(|p| {
                let mut data = snapshot
                    .entries
                    .get(&p.id)
                    .map(|entry| {
                        entry
                            .diagnostics
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .clone()
                    })
                    .unwrap_or_default();
                data.id = p.id.clone();
                if p.error.is_some() {
                    data.recent_error.clone_from(&p.error);
                }
                data
            })
            .collect()
    }
    fn workspace_matches(&self, root: &Path, generation: u64) -> bool {
        PluginHost::workspace_matches(self, root, generation)
    }

    fn catalog(&self) -> Arc<Catalog> {
        self.snapshot().catalog.clone()
    }

    fn grammar_bytes(&self, generation: u64, language: &str) -> Result<Arc<[u8]>, String> {
        let current = self.current.read().unwrap_or_else(|e| e.into_inner());
        let catalog = &current.catalog;
        if generation != catalog.generation {
            return Err("Stale grammar request".into());
        }
        let lang = catalog
            .languages
            .iter()
            .find(|lang| lang.id == language && !lang.grammar_wasm.is_empty())
            .ok_or("No active Wasm grammar for this language")?;
        // Pure Tree-sitter Wasm parsers execute exclusively inside the isolated
        // `--syntax-worker` process and never invoke host editor APIs.
        let loaded = current.entries[&lang.plugin_id]
            .package
            .as_ref()
            .map_err(Clone::clone)?;
        loaded
            .grammars
            .get(&lang.grammar_wasm)
            .cloned()
            .ok_or_else(|| "Missing installed grammar".into())
    }

    fn set_workspace(&self, root: Option<&Path>) {
        let workspace = root
            .filter(|p| p.is_absolute())
            .map(|p| p.as_os_str().to_owned());
        let mut current = self.current.write().unwrap_or_else(|e| e.into_inner());
        if current.workspace == workspace {
            return;
        }
        let mut next = (**current).clone();
        next.workspace_settings = workspace
            .as_ref()
            .map(|root| match workspace_settings::load(Path::new(root)) {
                Ok(settings) => settings,
                Err(error) => {
                    log::error!("Cannot load workspace plugin settings: {error}");
                    BTreeMap::new()
                }
            })
            .unwrap_or_default();
        next.workspace = workspace;
        next.project = None;
        for (id, entry) in &mut next.entries {
            if !next.index.records[id].workspaces.is_empty()
                || next.workspace_settings.contains_key(id)
                || entry
                    .package
                    .as_ref()
                    .is_ok_and(|p| p.manifest.host.persistent)
            {
                entry.compiled = Arc::default();
            }
        }
        // All identifiers, even in currently inactive workspaces, were
        // checked at publication. A workspace change only filters the view.
        next.rebuild().expect("validated plugin registry");
        for (id, old) in &current.entries {
            if !Arc::ptr_eq(&next.entries[id].compiled, &old.compiled) {
                old.cancel();
            }
        }
        let next = Arc::new(next);
        let generation = next.catalog.generation;
        let previous = std::mem::replace(&mut *current, next.clone());
        drop(current);
        self.tasks.retire_except(generation);
        if let Some(callback) = self.on_change.get() {
            callback();
        }
        self.publish_change(generation);
        self.notify_closed(&previous);
        self.notify_lifecycle(&previous, &next);
    }

    fn set_project(&self, root: &Path, project: Option<api::host::Project>) {
        let mut current = self.current.write().unwrap_or_else(|e| e.into_inner());
        if current.workspace.as_deref() == Some(root.as_os_str()) && current.project != project {
            Arc::make_mut(&mut *current).project = project;
        }
    }

    fn enable_in_workspace(&self, id: &str, generation: u64) -> Result<(), String> {
        self.update(|state| {
            if generation != state.catalog.generation {
                return Err("Plugin or workspace changed before approval".into());
            }
            let workspace = state.workspace.clone().ok_or("No active workspace")?;
            state
                .entries
                .get(id)
                .ok_or("Unknown plugin")?
                .package
                .as_ref()
                .map_err(Clone::clone)?;
            let record = state.index.records.get_mut(id).ok_or("Unknown plugin")?;
            if record.withdrawn() {
                return Err("This marketplace release was withdrawn".into());
            }
            // A global grant already covers this project; never downgrade it
            // to a per-project grant or clear it implicitly.
            if record.enabled {
                return Ok(());
            }
            record.workspaces.insert(workspace);
            Ok(())
        })
    }

    fn disable_in_workspace(&self, id: &str, generation: u64) -> Result<(), String> {
        self.update(|state| {
            if generation != state.catalog.generation {
                return Err("Plugin or workspace changed before revocation".into());
            }
            let workspace = state.workspace.clone().ok_or("No active workspace")?;
            let record = state.index.records.get_mut(id).ok_or("Unknown plugin")?;
            if record.enabled {
                return Err("Plugin is authorized in all projects; disable it everywhere".into());
            }
            if !record.workspaces.remove(&workspace) {
                return Ok(());
            }
            if let Some(entry) = state.entries.get_mut(id) {
                entry.compiled = Arc::default();
            }
            Ok(())
        })
    }

    fn install(&self, dir: &Path) -> Result<String, String> {
        self.update(|state| self.import(state, self.sources.local(dir)?, None))
    }

    fn marketplace_settings(&self) -> MarketplaceSettings {
        self.market_settings()
    }
    fn validate_marketplace_source(
        &self,
        source: &MarketplaceSource,
    ) -> Result<(), MarketplaceSourceError> {
        self.check_market_source(source)
    }
    fn configure_marketplace(&self, settings: MarketplaceSettings) -> Result<(), String> {
        self.configure_market(settings)
    }
    fn marketplace(&self, query: &MarketplaceQuery) -> MarketplaceCatalog {
        self.market_query(query)
    }
    fn marketplace_installation(&self, id: &str) -> Option<MarketplaceInstall> {
        self.market_installation(id)
    }
    fn refresh_marketplace(&self, proxy: Option<&str>) -> Result<(), String> {
        self.refresh_market(proxy)
    }
    fn install_marketplace(
        &self,
        entry: &MarketplaceEntry,
        proxy: Option<&str>,
    ) -> Result<(), String> {
        self.install_market(entry, proxy)
    }
    fn rollback_marketplace(&self, id: &str, installed: &str) -> Result<(), String> {
        self.rollback_market(id, installed)
    }
    fn marketplace_image(
        &self,
        entry: &MarketplaceEntry,
        index: usize,
        proxy: Option<&str>,
    ) -> Result<Vec<u8>, String> {
        self.market_image(entry, index, proxy)
    }
    fn marketplace_icon(
        &self,
        entry: &MarketplaceEntry,
        proxy: Option<&str>,
    ) -> Result<Vec<u8>, String> {
        self.market_icon(entry, proxy)
    }
    fn install_dev_extension(&self, dir: &Path, build_wasm: bool) -> Result<(), String> {
        self.install_dev_dir(dir, build_wasm)
    }

    fn available_updates(&self) -> Result<Vec<Release>, String> {
        self.sources.updates(&self.snapshot().index.records)
    }

    fn install_release(&self, release: &Release) -> Result<(), String> {
        self.update(|state| {
            let previous = state.index.records.get(&release.id);
            if previous.is_some_and(|r| r.market.is_some()) {
                return Err("Cannot change the source of an installed plugin".into());
            }
            let (verified, import) = self.sources.signed(&release.id, previous)?;
            if verified != *release
                || verified.installed_version.as_ref() == Some(&verified.version)
            {
                return Err("Release changed. Refresh the list of available plugins.".into());
            }
            let replace = previous.map(|_| release.id.as_str());
            self.import(state, import, replace).map(|_| ())
        })
    }

    fn reload(&self, id: &str) -> Result<(), String> {
        self.update(|state| {
            let record = state.index.records.get(id).ok_or("Unknown plugin")?;
            if record.market.is_some() {
                return Err("Use the marketplace to update this plugin".into());
            }
            let import = if record.pin.is_some() {
                self.sources.signed(id, Some(record))?.1
            } else {
                self.sources.local(Path::new(&record.source))?
            };
            self.import(state, import, Some(id)).map(|_| ())
        })
    }

    fn set_enabled(&self, id: &str, enabled: bool) -> Result<(), String> {
        self.update(|state| {
            if state.builtins.contains_key(id) {
                if enabled {
                    state.index.disabled_builtins.remove(id);
                } else {
                    state.index.disabled_builtins.insert(id.to_owned());
                }
                return Ok(());
            }
            let record = state.index.records.get_mut(id).ok_or("Unknown plugin")?;
            let entry = state.entries.get_mut(id).ok_or("Unknown plugin")?;
            if enabled {
                if record.withdrawn() {
                    return Err("This marketplace release was withdrawn".into());
                }
                entry.package.as_ref().map_err(Clone::clone)?;
            }
            if !enabled {
                entry.compiled = Arc::default();
            }
            // Global grants supersede per-project grants; disabling globally
            // revokes every project's authorization.
            record.workspaces.clear();
            record.enabled = enabled;
            Ok(())
        })
    }

    fn set_settings(
        &self,
        id: &str,
        generation: u64,
        mut values: BTreeMap<String, serde_json::Value>,
    ) -> Result<(), String> {
        self.update(|state| {
            if generation != state.catalog.generation {
                return Err("Plugin settings changed. Reopen preferences and try again.".into());
            }
            let loaded = state
                .entries
                .get(id)
                .ok_or("Unknown plugin")?
                .package
                .as_ref()
                .map_err(Clone::clone)?;
            let manifest = &loaded.manifest;
            manifest.effective_settings(&values)?;
            for field in &manifest.settings {
                if values.get(&field.key) == Some(&field.default) {
                    values.remove(&field.key);
                }
            }
            state
                .index
                .records
                .get_mut(id)
                .ok_or("Unknown plugin")?
                .settings = values;
            Ok(())
        })
    }

    fn set_workspace_settings(
        &self,
        id: &str,
        generation: u64,
        values: BTreeMap<String, serde_json::Value>,
    ) -> Result<(), String> {
        self.update(|state| {
            if generation != state.catalog.generation {
                return Err("Plugin settings changed. Reopen preferences and try again.".into());
            }
            let workspace = state.workspace.clone().ok_or("No active workspace")?;
            let loaded = state
                .entries
                .get(id)
                .ok_or("Unknown plugin")?
                .package
                .as_ref()
                .map_err(Clone::clone)?;
            let manifest = &loaded.manifest;
            manifest.effective_settings(&values)?;
            let global_values = manifest.effective_settings(
                &state
                    .index
                    .records
                    .get(id)
                    .ok_or("Unknown plugin")?
                    .settings,
            )?;
            let overrides = values
                .into_iter()
                .filter(|(key, value)| global_values.get(key) != Some(value))
                .collect::<BTreeMap<_, _>>();
            let mut settings = state.workspace_settings.clone();
            if overrides.is_empty() {
                settings.remove(id);
            } else {
                settings.insert(id.to_owned(), overrides);
            }
            workspace_settings::save(Path::new(&workspace), &settings)?;
            state.workspace_settings = settings;
            Ok(())
        })
    }

    fn subscribe_changes(&self, listener: Arc<dyn Fn() + Send + Sync>) {
        PluginHost::subscribe_changes(self, listener);
    }

    fn take_catalog_change(&self) -> Option<u64> {
        PluginHost::take_catalog_change(self)
    }

    fn set_theme(&self, id: Option<&str>) -> Result<(), String> {
        self.update(|state| {
            if id.is_some_and(|id| !state.catalog.themes.iter().any(|t| t.id == id)) {
                return Err("Unknown plugin theme".into());
            }
            state.index.theme = id.map(str::to_owned);
            Ok(())
        })
    }

    fn uninstall(&self, id: &str) -> Result<(), String> {
        self.update(|state| {
            state.entries.remove(id).ok_or("Unknown plugin")?;
            state.index.records.remove(id);
            Ok(())
        })
    }

    fn invoke(&self, request: Request) -> Result<Response, String> {
        self.dispatch_from(request, None, false)
    }

    fn invoke_background(&self, request: Request) -> Result<Response, String> {
        self.dispatch_from(request, None, true)
    }

    fn drain_ui_events(&self) -> Vec<api::host::PluginUiEvent> {
        self.tasks.drain()
    }

    fn context_values(&self) -> BTreeMap<String, api::ContextValue> {
        let snapshot = self.snapshot();
        let generation = snapshot.catalog.generation;
        let active: std::collections::BTreeSet<&str> = snapshot
            .catalog
            .plugins
            .iter()
            .filter(|plugin| plugin.enabled)
            .map(|plugin| plugin.id.as_str())
            .collect();
        let contexts = self.contexts.read().unwrap_or_else(|e| e.into_inner());
        let mut values = BTreeMap::new();
        for (plugin, (stored, entries)) in contexts.iter() {
            if *stored == generation && active.contains(plugin.as_str()) {
                for (key, value) in entries {
                    values.insert(key.clone(), value.clone());
                }
            }
        }
        values
    }

    fn cancel_task(&self, plugin_id: &str, task_id: &str) -> bool {
        self.tasks.cancel(plugin_id, task_id)
    }
}
