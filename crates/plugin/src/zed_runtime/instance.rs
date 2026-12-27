//! Stateful singleton Zed component lifecycle, ABI negotiation, and typed exports.

use std::{
    collections::BTreeMap,
    net::Ipv4Addr,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, RwLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};
use wasmtime::{
    Engine, Store, StoreLimitsBuilder, UpdateDeadline,
    component::{
        Component, ComponentNamedList, Instance, Lift, Linker, Lower, Resource, ResourceTable,
        types::ComponentItem,
    },
};

use super::{
    host::{ZedHostCallbacks, ZedStoreState, populate_linker},
    sandbox::{build_wasi_ctx, ensure_workdir},
    types::{
        ZedApiVersion, ZedBuildTaskDefinition, ZedCallBudget, ZedCallKind, ZedCapturedOutput,
        ZedCodeLabel, ZedCodeLabelSpan, ZedCommand, ZedCompletion, ZedCompletionKind,
        ZedContextServerConfig, ZedDebugAdapterBinary, ZedDebugConfig, ZedDebugRequest,
        ZedDebugScenario, ZedDebugStartRequest, ZedDebugTaskDefinition, ZedExtensionStatus,
        ZedInsertTextFormat, ZedIpAddress, ZedLsInstallationStatus, ZedProjectSnapshot, ZedRange,
        ZedSlashCommand, ZedSlashCommandCompletion, ZedSlashCommandOutput, ZedSlashCommandSection,
        ZedStartDebuggingArguments, ZedSymbol, ZedSymbolKind, ZedTaskTemplate, ZedTcpArguments,
        ZedTcpArgumentsTemplate, ZedWorktreeSnapshot,
    },
    wit_bindings::{
        ZedKeyValueResource, ZedProjectResource, ZedWorktreeResource, v0_0_4, v0_1_0, v0_6_0,
        v0_8_0,
    },
};
use crate::runtime::Clock;

const ZED_MAX_MEMORY_BYTES: usize = 256 << 20;

const ALLOWED_ZED_ROOT_IMPORTS: &[&str] = &[
    "get-settings",
    "download-file",
    "make-file-executable",
    "set-language-server-installation-status",
    "worktree",
    "[method]worktree.id",
    "[method]worktree.root-path",
    "[method]worktree.read-text-file",
    "[method]worktree.which",
    "[method]worktree.shell-env",
    "project",
    "[method]project.worktree-ids",
    "key-value-store",
    "[method]key-value-store.insert",
    // World named types emitted by wit-component for root imports/exports
    "downloaded-file-type",
    "language-server-installation-status",
    "settings-location",
    "language-server-config",
    "command",
    "env-vars",
    "range",
    // Legacy v0.0.1 / v0.0.4 root imports
    "current-platform",
    "node-binary-path",
    "npm-package-latest-version",
    "npm-package-installed-version",
    "npm-install-package",
    "latest-github-release",
];

const ALLOWED_ZED_INTERFACES: &[&str] = &[
    "common",
    "context-server",
    "dap",
    "github",
    "http-client",
    "lsp",
    "nodejs",
    "platform",
    "process",
    "slash-command",
];

/// Parse the 6-byte big-endian `zed:api-version` custom Wasm section (if present)
/// while validating the full Wasm binary upfront with `wasmparser`.
pub fn parse_zed_api_version(wasm_bytes: &[u8]) -> Result<Option<semver::Version>, String> {
    let mut found: Option<semver::Version> = None;
    for payload in wasmparser::Parser::new(0).parse_all(wasm_bytes) {
        let payload = payload.map_err(|e| format!("Invalid Wasm component bytes: {e}"))?;
        if let wasmparser::Payload::CustomSection(section) = payload
            && section.name() == "zed:api-version"
        {
            let data = section.data();
            if data.len() != 6 {
                return Err(format!(
                    "Invalid zed:api-version section length ({} bytes, expected 6)",
                    data.len()
                ));
            }
            let major = u16::from_be_bytes([data[0], data[1]]) as u64;
            let minor = u16::from_be_bytes([data[2], data[3]]) as u64;
            let patch = u16::from_be_bytes([data[4], data[5]]) as u64;
            found = Some(semver::Version::new(major, minor, patch));
        }
    }
    Ok(found)
}

fn validate_imports_and_detect_version(
    engine: &Engine,
    component: &Component,
    custom_section_version: Option<semver::Version>,
) -> Result<ZedApiVersion, String> {
    let ty = component.component_type();
    let mut saw_zed_symbol = false;
    let mut inferred_min: Option<ZedApiVersion> = None;

    for (name, import) in ty.imports(engine) {
        if matches!(import.ty, ComponentItem::Type(_)) && ALLOWED_ZED_ROOT_IMPORTS.contains(&name) {
            saw_zed_symbol = true;
            continue;
        }
        if let Some(rest) = name.strip_prefix("zed:extension/") {
            let (iface, ver) = match rest.split_once('@') {
                Some((iface, ver)) => (iface, Some(ver)),
                None => (rest, None),
            };
            if !ALLOWED_ZED_INTERFACES.contains(&iface) {
                return Err(format!("Unsupported Zed plugin import: {name}"));
            }
            saw_zed_symbol = true;
            if let Some(ver_str) = ver {
                let parsed = semver::Version::parse(ver_str)
                    .map_err(|_| format!("Invalid version in Zed import '{name}'"))?;
                let track = ZedApiVersion::from_semver(&parsed)?;
                inferred_min = Some(inferred_min.map_or(track, |cur| cur.max(track)));
            }
            let iface_min = match iface {
                "dap" => ZedApiVersion::V0_6_0,
                "context-server" => ZedApiVersion::V0_5_0,
                "process" => ZedApiVersion::V0_3_0,
                "http-client" | "slash-command" | "common" => ZedApiVersion::V0_1_0,
                "nodejs" | "lsp" => ZedApiVersion::V0_0_6,
                _ => ZedApiVersion::V0_0_1,
            };
            inferred_min = Some(inferred_min.map_or(iface_min, |cur| cur.max(iface_min)));
            continue;
        }
        if ALLOWED_ZED_ROOT_IMPORTS.contains(&name) {
            saw_zed_symbol = true;
            let root_min = match name {
                "project" => ZedApiVersion::V0_2_0,
                "key-value-store" => ZedApiVersion::V0_1_0,
                "get-settings" => ZedApiVersion::V0_0_6,
                "make-file-executable" => ZedApiVersion::V0_0_4,
                _ => ZedApiVersion::V0_0_1,
            };
            inferred_min = Some(inferred_min.map_or(root_min, |cur| cur.max(root_min)));
            continue;
        }
        if name.starts_with("wasi:") && name.contains("@0.2.") {
            continue;
        }
        return Err(format!("Unsupported Zed plugin import: {name}"));
    }

    let mut export_min: Option<ZedApiVersion> = None;
    for (name, _) in ty.exports(engine) {
        if matches!(
            name,
            "init-extension"
                | "language-server-command"
                | "language-server-initialization-options"
                | "language-server-workspace-configuration"
                | "language-server-initialization-options-schema"
                | "language-server-workspace-configuration-schema"
                | "language-server-additional-initialization-options"
                | "language-server-additional-workspace-configuration"
                | "labels-for-completions"
                | "labels-for-symbols"
                | "complete-slash-command-argument"
                | "run-slash-command"
                | "context-server-command"
                | "context-server-configuration"
                | "suggest-docs-packages"
                | "index-docs"
                | "get-dap-binary"
                | "dap-request-kind"
                | "dap-config-to-scenario"
                | "dap-locator-create-scenario"
                | "run-dap-locator"
        ) {
            saw_zed_symbol = true;
            let min = match name {
                "language-server-initialization-options-schema"
                | "language-server-workspace-configuration-schema" => ZedApiVersion::V0_8_0,
                "get-dap-binary"
                | "dap-request-kind"
                | "dap-config-to-scenario"
                | "dap-locator-create-scenario"
                | "run-dap-locator" => ZedApiVersion::V0_6_0,
                "context-server-configuration" => ZedApiVersion::V0_5_0,
                "language-server-additional-initialization-options"
                | "language-server-additional-workspace-configuration" => ZedApiVersion::V0_4_0,
                "context-server-command" => ZedApiVersion::V0_2_0,
                "complete-slash-command-argument"
                | "run-slash-command"
                | "suggest-docs-packages"
                | "index-docs" => ZedApiVersion::V0_1_0,
                "language-server-workspace-configuration"
                | "labels-for-completions"
                | "labels-for-symbols" => ZedApiVersion::V0_0_6,
                _ => ZedApiVersion::V0_0_1,
            };
            export_min = Some(export_min.map_or(min, |cur| cur.max(min)));
        }
    }

    if let Some(version) = custom_section_version {
        return ZedApiVersion::from_semver(&version);
    }
    if !saw_zed_symbol {
        return Err("Missing zed:api-version section and zed:extension imports/exports".into());
    }
    Ok(match (inferred_min, export_min) {
        (Some(a), Some(b)) => a.max(b),
        (Some(a), None) | (None, Some(a)) => a,
        (None, None) => ZedApiVersion::V0_8_0,
    })
}

struct LiveGuest {
    store: Store<ZedStoreState>,
    instance: Instance,
    initialized: bool,
}

/// Compiled Zed Wasm extension owning a lazy singleton guest instance cleanly
/// scoped to `<plugin_dir>/zed-work/<ext-id>/` and a shared revocation handle.
pub struct ZedExtensionInstance {
    extension_id: String,
    api_version: ZedApiVersion,
    workdir: PathBuf,
    engine: Engine,
    clock: Clock,
    component: Component,
    callbacks: RwLock<ZedHostCallbacks>,
    ls_statuses: Arc<Mutex<BTreeMap<String, ZedLsInstallationStatus>>>,
    cancelled: Arc<AtomicBool>,
    last_stdout: Mutex<String>,
    last_stderr: Mutex<String>,
    singleton: Mutex<Option<LiveGuest>>,
}

impl ZedExtensionInstance {
    /// Validate, negotiate ABI version, and compile a Zed `.wasm` component.
    pub(crate) fn compile(
        engine: Engine,
        clock: Clock,
        plugin_dir: &Path,
        extension_id: &str,
        wasm_bytes: &[u8],
        callbacks: ZedHostCallbacks,
    ) -> Result<Self, String> {
        let custom_ver = parse_zed_api_version(wasm_bytes)?;
        let component = Component::from_binary(&engine, wasm_bytes)
            .map_err(|e| format!("Failed compiling Zed Wasm component: {e:#}"))?;
        let api_version = validate_imports_and_detect_version(&engine, &component, custom_ver)?;
        let workdir = ensure_workdir(plugin_dir, extension_id)?;
        Ok(Self {
            extension_id: extension_id.to_owned(),
            api_version,
            workdir,
            engine,
            clock,
            component,
            callbacks: RwLock::new(callbacks),
            ls_statuses: Arc::new(Mutex::new(BTreeMap::new())),
            cancelled: Arc::new(AtomicBool::new(false)),
            last_stdout: Mutex::new(String::new()),
            last_stderr: Mutex::new(String::new()),
            singleton: Mutex::new(None),
        })
    }

    pub fn extension_id(&self) -> &str {
        &self.extension_id
    }

    pub fn api_version(&self) -> ZedApiVersion {
        self.api_version
    }

    pub fn workdir(&self) -> &Path {
        &self.workdir
    }

    /// Whether the compiled component exports the named root guest function.
    pub fn has_export(&self, name: &str) -> bool {
        self.component
            .component_type()
            .get_export(&self.engine, name)
            .is_some()
    }

    /// Replace host callbacks dynamically (takes effect immediately before the next call).
    pub fn set_callbacks(&self, callbacks: ZedHostCallbacks) {
        *self.callbacks.write().unwrap_or_else(|e| e.into_inner()) = callbacks;
    }

    /// Cancel active execution and drop any cached singleton guest state.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
        self.engine.increment_epoch();
        if let Ok(mut guard) = self.singleton.try_lock()
            && let Some(live) = guard.take()
        {
            self.snapshot_stdio(&live.store);
        }
    }

    /// Explicitly shut down an idle singleton instance without marking it
    /// permanently cancelled (next invocation may lazily re-initialize if active).
    pub fn shutdown_instance(&self) {
        let mut guard = self.singleton.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(live) = guard.take() {
            self.snapshot_stdio(&live.store);
        }
    }

    pub fn status(&self) -> ZedExtensionStatus {
        let initialized = self
            .singleton
            .try_lock()
            .is_ok_and(|g| g.as_ref().is_some_and(|live| live.initialized));
        let ls_statuses = self
            .ls_statuses
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        ZedExtensionStatus {
            extension_id: self.extension_id.clone(),
            api_version: self.api_version,
            initialized,
            cancelled: self.cancelled.load(Ordering::Acquire),
            workdir: self.workdir.clone(),
            ls_statuses,
            captured_output: self.captured_output(),
        }
    }

    pub fn captured_output(&self) -> ZedCapturedOutput {
        if let Ok(guard) = self.singleton.try_lock()
            && let Some(live) = guard.as_ref()
        {
            return ZedCapturedOutput {
                stdout: String::from_utf8_lossy(&live.store.data().stdout_pipe.contents())
                    .into_owned(),
                stderr: String::from_utf8_lossy(&live.store.data().stderr_pipe.contents())
                    .into_owned(),
            };
        }
        ZedCapturedOutput {
            stdout: self
                .last_stdout
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone(),
            stderr: self
                .last_stderr
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone(),
        }
    }

    fn snapshot_stdio(&self, store: &Store<ZedStoreState>) {
        *self.last_stdout.lock().unwrap_or_else(|e| e.into_inner()) =
            String::from_utf8_lossy(&store.data().stdout_pipe.contents()).into_owned();
        *self.last_stderr.lock().unwrap_or_else(|e| e.into_inner()) =
            String::from_utf8_lossy(&store.data().stderr_pipe.contents()).into_owned();
    }

    fn instantiate_fresh(&self, budget: ZedCallBudget) -> Result<LiveGuest, String> {
        if self.cancelled.load(Ordering::Acquire) {
            return Err(format!("Zed extension '{}' cancelled", self.extension_id));
        }
        let (wasi, stdout_pipe, stderr_pipe) = build_wasi_ctx(&self.workdir)?;
        let callbacks = self
            .callbacks
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let deadline = Instant::now() + budget.timeout;
        let limits = StoreLimitsBuilder::new()
            .memories(16)
            .memory_size(ZED_MAX_MEMORY_BYTES)
            .tables(32)
            .table_elements(65_536)
            .instances(64)
            .trap_on_grow_failure(true)
            .build();
        let state = ZedStoreState {
            extension_id: self.extension_id.clone(),
            workdir: self.workdir.clone(),
            wasi,
            table: ResourceTable::new(),
            limits,
            callbacks,
            ls_statuses: self.ls_statuses.clone(),
            cancelled: self.cancelled.clone(),
            deadline,
            stdout_pipe,
            stderr_pipe,
        };
        let mut store = Store::new(&self.engine, state);
        store.limiter(|s| &mut s.limits);
        store
            .set_fuel(budget.fuel)
            .map_err(|e| format!("Failed setting fuel: {e}"))?;
        store.set_epoch_deadline(1);
        store.epoch_deadline_callback(|ctx| {
            let data = ctx.data();
            if data.cancelled.load(Ordering::Acquire) {
                Err(wasmtime::Error::msg("Zed extension cancelled"))
            } else if Instant::now() >= data.deadline {
                Err(wasmtime::Error::msg("Zed extension execution timed out"))
            } else {
                Ok(UpdateDeadline::Continue(1))
            }
        });

        let mut linker = Linker::new(&self.engine);
        populate_linker(&mut linker, self.api_version, &self.component)?;

        let instance = linker
            .instantiate(&mut store, &self.component)
            .map_err(|e| {
                format!(
                    "Failed instantiating Zed extension '{}': {e:#}",
                    self.extension_id
                )
            })?;

        Ok(LiveGuest {
            store,
            instance,
            initialized: false,
        })
    }

    fn call_singleton<T>(
        &self,
        budget: impl Into<ZedCallBudget>,
        f: impl FnOnce(&mut Store<ZedStoreState>, &Instance) -> wasmtime::Result<Result<T, String>>,
    ) -> Result<T, String> {
        let budget = budget.into();
        let mut guard = self.singleton.lock().unwrap_or_else(|e| e.into_inner());
        if self.cancelled.load(Ordering::Acquire) {
            return Err(format!("Zed extension '{}' cancelled", self.extension_id));
        }

        let _clock = self.clock.start()?;
        if guard.is_none() {
            let mut live = self.instantiate_fresh(ZedCallBudget::custom(
                ZedCallKind::Background,
                budget.timeout.max(ZedCallBudget::background().timeout),
                budget.fuel.max(ZedCallBudget::background().fuel),
            ))?;
            let init_func = live
                .instance
                .get_typed_func::<(), ()>(&mut live.store, "init-extension")
                .map_err(|e| {
                    format!(
                        "Zed extension '{}' missing init-extension: {e:#}",
                        self.extension_id
                    )
                })?;
            init_func.call(&mut live.store, ()).map_err(|e| {
                self.snapshot_stdio(&live.store);
                format!("Zed init-extension trapped: {e:#}")
            })?;
            live.initialized = true;
            *guard = Some(live);
        }

        let live = guard.as_mut().expect("singleton initialized above");
        live.store.data_mut().callbacks = self
            .callbacks
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        live.store.data_mut().deadline = Instant::now() + budget.timeout;
        live.store
            .set_fuel(budget.fuel)
            .map_err(|e| format!("Failed setting fuel: {e}"))?;
        live.store.set_epoch_deadline(1);

        let result = f(&mut live.store, &live.instance);
        self.snapshot_stdio(&live.store);
        if self.cancelled.load(Ordering::Acquire) {
            guard.take();
            return Err(format!("Zed extension '{}' cancelled", self.extension_id));
        }
        match result {
            Ok(inner) => inner,
            Err(trap) => {
                // Retire singleton on trap/fuel/timeout so corrupt memory cannot survive.
                guard.take();
                Err(format!("Zed extension execution failed: {trap:#}"))
            }
        }
    }

    /// Initialize (or verify initialization of) the stateful singleton instance.
    pub fn init_extension(&self, budget: impl Into<ZedCallBudget>) -> Result<(), String> {
        self.call_singleton(budget, |_, _| Ok(Ok(())))
    }

    pub fn language_server_command(
        &self,
        language_server_id: &str,
        worktree: &ZedWorktreeSnapshot,
        budget: impl Into<ZedCallBudget>,
    ) -> Result<ZedCommand, String> {
        let ver = self.api_version;
        self.call_singleton(budget, |store, inst| {
            with_worktree(store, worktree, |store, res| {
                const NAME: &str = "language-server-command";
                if ver >= ZedApiVersion::V0_2_0 {
                    call_res::<_, v0_8_0::zed::extension::process::Command>(
                        store,
                        inst,
                        NAME,
                        (language_server_id, res),
                    )
                    .map(|r| r.map(Into::into))
                } else if ver >= ZedApiVersion::V0_0_6 {
                    call_res::<_, v0_1_0::Command>(store, inst, NAME, (language_server_id, res))
                        .map(|r| r.map(Into::into))
                } else {
                    let cfg = v0_0_4::LanguageServerConfig {
                        name: language_server_id.to_owned(),
                        language_name: language_server_id.to_owned(),
                    };
                    call_res::<_, v0_0_4::Command>(store, inst, NAME, (&cfg, res))
                        .map(|r| r.map(Into::into))
                }
            })
        })
    }

    pub fn language_server_initialization_options(
        &self,
        language_server_id: &str,
        worktree: &ZedWorktreeSnapshot,
        budget: impl Into<ZedCallBudget>,
    ) -> Result<Option<String>, String> {
        let ver = self.api_version;
        self.call_singleton(budget, |store, inst| {
            with_worktree(store, worktree, |store, res| {
                const NAME: &str = "language-server-initialization-options";
                if ver >= ZedApiVersion::V0_0_6 {
                    call_res::<_, Option<String>>(store, inst, NAME, (language_server_id, res))
                } else {
                    let cfg = v0_0_4::LanguageServerConfig {
                        name: language_server_id.to_owned(),
                        language_name: language_server_id.to_owned(),
                    };
                    call_res::<_, Option<String>>(store, inst, NAME, (&cfg, res))
                }
            })
        })
    }

    pub fn language_server_workspace_configuration(
        &self,
        language_server_id: &str,
        worktree: &ZedWorktreeSnapshot,
        budget: impl Into<ZedCallBudget>,
    ) -> Result<Option<String>, String> {
        if self.api_version < ZedApiVersion::V0_0_6 {
            return Ok(None);
        }
        self.call_singleton(budget, |store, inst| {
            with_worktree(store, worktree, |store, res| {
                call_res::<_, Option<String>>(
                    store,
                    inst,
                    "language-server-workspace-configuration",
                    (language_server_id, res),
                )
            })
        })
    }

    pub fn language_server_initialization_options_schema(
        &self,
        language_server_id: &str,
        worktree: &ZedWorktreeSnapshot,
        budget: impl Into<ZedCallBudget>,
    ) -> Result<Option<String>, String> {
        if self.api_version < ZedApiVersion::V0_8_0 {
            return Ok(None);
        }
        self.call_singleton(budget, |store, inst| {
            with_worktree(store, worktree, |store, res| {
                call_opt::<_, Option<String>>(
                    store,
                    inst,
                    "language-server-initialization-options-schema",
                    (language_server_id, res),
                )
                .map(|opt| Ok(opt.flatten()))
            })
        })
    }

    pub fn language_server_workspace_configuration_schema(
        &self,
        language_server_id: &str,
        worktree: &ZedWorktreeSnapshot,
        budget: impl Into<ZedCallBudget>,
    ) -> Result<Option<String>, String> {
        if self.api_version < ZedApiVersion::V0_8_0 {
            return Ok(None);
        }
        self.call_singleton(budget, |store, inst| {
            with_worktree(store, worktree, |store, res| {
                call_opt::<_, Option<String>>(
                    store,
                    inst,
                    "language-server-workspace-configuration-schema",
                    (language_server_id, res),
                )
                .map(|opt| Ok(opt.flatten()))
            })
        })
    }

    pub fn language_server_additional_initialization_options(
        &self,
        language_server_id: &str,
        target_language_server_id: &str,
        worktree: &ZedWorktreeSnapshot,
        budget: impl Into<ZedCallBudget>,
    ) -> Result<Option<String>, String> {
        if self.api_version < ZedApiVersion::V0_4_0 {
            return Ok(None);
        }
        self.call_singleton(budget, |store, inst| {
            with_worktree(store, worktree, |store, res| {
                call_res::<_, Option<String>>(
                    store,
                    inst,
                    "language-server-additional-initialization-options",
                    (language_server_id, target_language_server_id, res),
                )
            })
        })
    }

    pub fn language_server_additional_workspace_configuration(
        &self,
        language_server_id: &str,
        target_language_server_id: &str,
        worktree: &ZedWorktreeSnapshot,
        budget: impl Into<ZedCallBudget>,
    ) -> Result<Option<String>, String> {
        if self.api_version < ZedApiVersion::V0_4_0 {
            return Ok(None);
        }
        self.call_singleton(budget, |store, inst| {
            with_worktree(store, worktree, |store, res| {
                call_res::<_, Option<String>>(
                    store,
                    inst,
                    "language-server-additional-workspace-configuration",
                    (language_server_id, target_language_server_id, res),
                )
            })
        })
    }

    pub fn labels_for_completions(
        &self,
        language_server_id: &str,
        completions: &[ZedCompletion],
        budget: impl Into<ZedCallBudget>,
    ) -> Result<Vec<Option<ZedCodeLabel>>, String> {
        let ver = self.api_version;
        if ver < ZedApiVersion::V0_0_6 {
            return Err("labels-for-completions requires Zed API >= 0.0.6".into());
        }
        self.call_singleton(budget, |store, inst| {
            const NAME: &str = "labels-for-completions";
            if ver >= ZedApiVersion::V0_2_0 {
                let items: Vec<_> = completions.iter().map(to_v0_6_completion).collect();
                call_res::<_, Vec<Option<v0_8_0::CodeLabel>>>(
                    store,
                    inst,
                    NAME,
                    (language_server_id, items.as_slice()),
                )
                .map(|r| r.map(|list| list.into_iter().map(|opt| opt.map(Into::into)).collect()))
            } else {
                let items: Vec<_> = completions.iter().map(to_v0_1_completion).collect();
                call_res::<_, Vec<Option<v0_1_0::CodeLabel>>>(
                    store,
                    inst,
                    NAME,
                    (language_server_id, items.as_slice()),
                )
                .map(|r| r.map(|list| list.into_iter().map(|opt| opt.map(Into::into)).collect()))
            }
        })
    }

    pub fn labels_for_symbols(
        &self,
        language_server_id: &str,
        symbols: &[ZedSymbol],
        budget: impl Into<ZedCallBudget>,
    ) -> Result<Vec<Option<ZedCodeLabel>>, String> {
        let ver = self.api_version;
        if ver < ZedApiVersion::V0_0_6 {
            return Err("labels-for-symbols requires Zed API >= 0.0.6".into());
        }
        self.call_singleton(budget, |store, inst| {
            const NAME: &str = "labels-for-symbols";
            if ver >= ZedApiVersion::V0_8_0 {
                let items: Vec<_> = symbols.iter().map(to_v0_8_symbol).collect();
                call_res::<_, Vec<Option<v0_8_0::CodeLabel>>>(
                    store,
                    inst,
                    NAME,
                    (language_server_id, items.as_slice()),
                )
                .map(|r| r.map(|list| list.into_iter().map(|opt| opt.map(Into::into)).collect()))
            } else if ver >= ZedApiVersion::V0_2_0 {
                let items: Vec<_> = symbols.iter().map(to_v0_6_symbol).collect();
                call_res::<_, Vec<Option<v0_8_0::CodeLabel>>>(
                    store,
                    inst,
                    NAME,
                    (language_server_id, items.as_slice()),
                )
                .map(|r| r.map(|list| list.into_iter().map(|opt| opt.map(Into::into)).collect()))
            } else {
                let items: Vec<_> = symbols.iter().map(to_v0_1_symbol).collect();
                call_res::<_, Vec<Option<v0_1_0::CodeLabel>>>(
                    store,
                    inst,
                    NAME,
                    (language_server_id, items.as_slice()),
                )
                .map(|r| r.map(|list| list.into_iter().map(|opt| opt.map(Into::into)).collect()))
            }
        })
    }

    pub fn complete_slash_command_argument(
        &self,
        command: &ZedSlashCommand,
        args: &[String],
        budget: impl Into<ZedCallBudget>,
    ) -> Result<Vec<ZedSlashCommandCompletion>, String> {
        if self.api_version < ZedApiVersion::V0_1_0 {
            return Err("complete-slash-command-argument requires Zed API >= 0.1.0".into());
        }
        let cmd = to_wit_slash_command(command);
        self.call_singleton(budget, |store, inst| {
            call_res::<_, Vec<v0_8_0::zed::extension::slash_command::SlashCommandArgumentCompletion>>(
                store,
                inst,
                "complete-slash-command-argument",
                (&cmd, args),
            )
            .map(|r| r.map(|list| list.into_iter().map(Into::into).collect()))
        })
    }

    pub fn run_slash_command(
        &self,
        command: &ZedSlashCommand,
        args: &[String],
        worktree: Option<&ZedWorktreeSnapshot>,
        budget: impl Into<ZedCallBudget>,
    ) -> Result<ZedSlashCommandOutput, String> {
        if self.api_version < ZedApiVersion::V0_1_0 {
            return Err("run-slash-command requires Zed API >= 0.1.0".into());
        }
        let cmd = to_wit_slash_command(command);
        self.call_singleton(budget, |store, inst| {
            let owned = worktree.map(|wt| push_worktree(store, wt)).transpose()?;
            let borrow = owned
                .as_ref()
                .map(|r| Resource::<ZedWorktreeResource>::new_borrow(r.rep()));
            let out = call_res::<_, v0_8_0::zed::extension::slash_command::SlashCommandOutput>(
                store,
                inst,
                "run-slash-command",
                (&cmd, args, borrow),
            );
            if let Some(owned) = owned {
                let _ = store.data_mut().table.delete(owned);
            }
            out.map(|r| r.map(Into::into))
        })
    }

    pub fn context_server_command(
        &self,
        context_server_id: &str,
        project: &ZedProjectSnapshot,
        budget: impl Into<ZedCallBudget>,
    ) -> Result<ZedCommand, String> {
        if self.api_version < ZedApiVersion::V0_2_0 {
            return Err("context-server-command requires Zed API >= 0.2.0".into());
        }
        self.call_singleton(budget, |store, inst| {
            with_project(store, project, |store, res| {
                call_res::<_, v0_8_0::zed::extension::process::Command>(
                    store,
                    inst,
                    "context-server-command",
                    (context_server_id, res),
                )
                .map(|r| r.map(Into::into))
            })
        })
    }

    pub fn context_server_configuration(
        &self,
        context_server_id: &str,
        project: &ZedProjectSnapshot,
        budget: impl Into<ZedCallBudget>,
    ) -> Result<Option<ZedContextServerConfig>, String> {
        if self.api_version < ZedApiVersion::V0_5_0 {
            return Ok(None);
        }
        self.call_singleton(budget, |store, inst| {
            with_project(store, project, |store, res| {
                call_res::<
                    _,
                    Option<v0_8_0::zed::extension::context_server::ContextServerConfiguration>,
                >(
                    store,
                    inst,
                    "context-server-configuration",
                    (context_server_id, res),
                )
                .map(|r| r.map(|opt| opt.map(Into::into)))
            })
        })
    }

    pub fn suggest_docs_packages(
        &self,
        provider_name: &str,
        budget: impl Into<ZedCallBudget>,
    ) -> Result<Vec<String>, String> {
        if self.api_version < ZedApiVersion::V0_1_0 {
            return Err("suggest-docs-packages requires Zed API >= 0.1.0".into());
        }
        self.call_singleton(budget, |store, inst| {
            call_res::<_, Vec<String>>(store, inst, "suggest-docs-packages", (provider_name,))
        })
    }

    pub fn index_docs(
        &self,
        provider_name: &str,
        package_name: &str,
        budget: impl Into<ZedCallBudget>,
    ) -> Result<BTreeMap<String, String>, String> {
        if self.api_version < ZedApiVersion::V0_1_0 {
            return Err("index-docs requires Zed API >= 0.1.0".into());
        }
        let entries = Arc::new(Mutex::new(BTreeMap::new()));
        self.call_singleton(budget, |store, inst| {
            let owned = store
                .data_mut()
                .table
                .push(ZedKeyValueResource {
                    entries: entries.clone(),
                })
                .map_err(|e| wasmtime::Error::msg(e.to_string()))?;
            let borrow = Resource::<ZedKeyValueResource>::new_borrow(owned.rep());
            let out = call_res::<_, ()>(
                store,
                inst,
                "index-docs",
                (provider_name, package_name, borrow),
            );
            let _ = store.data_mut().table.delete(owned);
            out
        })?;
        let map = entries.lock().unwrap_or_else(|e| e.into_inner()).clone();
        Ok(map)
    }

    pub fn get_dap_binary(
        &self,
        adapter_name: &str,
        config: &ZedDebugTaskDefinition,
        user_installed_path: Option<&str>,
        worktree: &ZedWorktreeSnapshot,
        budget: impl Into<ZedCallBudget>,
    ) -> Result<ZedDebugAdapterBinary, String> {
        let ver = self.api_version;
        if ver < ZedApiVersion::V0_6_0 {
            return Err("get-dap-binary requires Zed API >= 0.6.0".into());
        }
        self.call_singleton(budget, |store, inst| {
            with_worktree(store, worktree, |store, res| {
                const NAME: &str = "get-dap-binary";
                if ver >= ZedApiVersion::V0_8_0 {
                    let wit_cfg = to_v0_8_debug_task(config);
                    call_res::<_, v0_8_0::zed::extension::dap::DebugAdapterBinary>(
                        store,
                        inst,
                        NAME,
                        (adapter_name, &wit_cfg, user_installed_path, res),
                    )
                    .map(|r| r.map(Into::into))
                } else {
                    let wit_cfg = match to_v0_6_debug_task(config) {
                        Ok(v) => v,
                        Err(err) => return Ok(Err(err)),
                    };
                    call_res::<_, v0_6_0::zed::extension::dap::DebugAdapterBinary>(
                        store,
                        inst,
                        NAME,
                        (adapter_name, &wit_cfg, user_installed_path, res),
                    )
                    .map(|r| r.map(Into::into))
                }
            })
        })
    }

    pub fn dap_request_kind(
        &self,
        adapter_name: &str,
        config: &str,
        budget: impl Into<ZedCallBudget>,
    ) -> Result<ZedDebugStartRequest, String> {
        let ver = self.api_version;
        if ver < ZedApiVersion::V0_6_0 {
            return Err("dap-request-kind requires Zed API >= 0.6.0".into());
        }
        self.call_singleton(budget, |store, inst| {
            const NAME: &str = "dap-request-kind";
            if ver >= ZedApiVersion::V0_8_0 {
                call_res::<_, v0_8_0::zed::extension::dap::StartDebuggingRequestArgumentsRequest>(
                    store,
                    inst,
                    NAME,
                    (adapter_name, config),
                )
                .map(|r| r.map(Into::into))
            } else {
                call_res::<_, v0_6_0::zed::extension::dap::StartDebuggingRequestArgumentsRequest>(
                    store,
                    inst,
                    NAME,
                    (adapter_name, config),
                )
                .map(|r| r.map(Into::into))
            }
        })
    }

    pub fn dap_config_to_scenario(
        &self,
        config: &ZedDebugConfig,
        budget: impl Into<ZedCallBudget>,
    ) -> Result<ZedDebugScenario, String> {
        let ver = self.api_version;
        if ver < ZedApiVersion::V0_6_0 {
            return Err("dap-config-to-scenario requires Zed API >= 0.6.0".into());
        }
        self.call_singleton(budget, |store, inst| {
            const NAME: &str = "dap-config-to-scenario";
            if ver >= ZedApiVersion::V0_8_0 {
                let wit_cfg = to_v0_8_debug_config(config);
                call_res::<_, v0_8_0::zed::extension::dap::DebugScenario>(
                    store,
                    inst,
                    NAME,
                    (&wit_cfg,),
                )
                .map(|r| r.map(Into::into))
            } else {
                let wit_cfg = to_v0_6_debug_config(config);
                call_res::<_, v0_6_0::zed::extension::dap::DebugScenario>(
                    store,
                    inst,
                    NAME,
                    (&wit_cfg,),
                )
                .map(|r| r.map(Into::into))
            }
        })
    }

    pub fn dap_locator_create_scenario(
        &self,
        locator_name: &str,
        build_config_template: &ZedTaskTemplate,
        resolved_label: &str,
        debug_adapter_name: &str,
        budget: impl Into<ZedCallBudget>,
    ) -> Result<Option<ZedDebugScenario>, String> {
        let ver = self.api_version;
        if ver < ZedApiVersion::V0_6_0 {
            return Err("dap-locator-create-scenario requires Zed API >= 0.6.0".into());
        }
        self.call_singleton(budget, |store, inst| {
            const NAME: &str = "dap-locator-create-scenario";
            if ver >= ZedApiVersion::V0_8_0 {
                let wit_tpl = to_v0_8_task_template(build_config_template);
                call_opt::<_, Option<v0_8_0::zed::extension::dap::DebugScenario>>(
                    store,
                    inst,
                    NAME,
                    (locator_name, &wit_tpl, resolved_label, debug_adapter_name),
                )
                .map(|opt| Ok(opt.flatten().map(Into::into)))
            } else {
                let wit_tpl = to_v0_6_task_template(build_config_template);
                call_opt::<_, Option<v0_6_0::zed::extension::dap::DebugScenario>>(
                    store,
                    inst,
                    NAME,
                    (locator_name, &wit_tpl, resolved_label, debug_adapter_name),
                )
                .map(|opt| Ok(opt.flatten().map(Into::into)))
            }
        })
    }

    pub fn run_dap_locator(
        &self,
        locator_name: &str,
        config: &ZedTaskTemplate,
        budget: impl Into<ZedCallBudget>,
    ) -> Result<ZedDebugRequest, String> {
        let ver = self.api_version;
        if ver < ZedApiVersion::V0_6_0 {
            return Err("run-dap-locator requires Zed API >= 0.6.0".into());
        }
        self.call_singleton(budget, |store, inst| {
            const NAME: &str = "run-dap-locator";
            if ver >= ZedApiVersion::V0_8_0 {
                let wit_cfg = to_v0_8_task_template(config);
                call_res::<_, v0_8_0::zed::extension::dap::DebugRequest>(
                    store,
                    inst,
                    NAME,
                    (locator_name, &wit_cfg),
                )
                .map(|r| r.map(Into::into))
            } else {
                let wit_cfg = to_v0_6_task_template(config);
                call_res::<_, v0_6_0::zed::extension::dap::DebugRequest>(
                    store,
                    inst,
                    NAME,
                    (locator_name, &wit_cfg),
                )
                .map(|r| r.map(Into::into))
            }
        })
    }
}

fn call_res<Params, T>(
    store: &mut Store<ZedStoreState>,
    instance: &Instance,
    name: &str,
    params: Params,
) -> wasmtime::Result<Result<T, String>>
where
    Params: ComponentNamedList + Lower,
    T: wasmtime::component::ComponentType + Lift + 'static,
{
    if instance.get_func(&mut *store, name).is_none() {
        return Ok(Err(format!("Zed extension does not export '{name}'")));
    }
    let func = instance.get_typed_func::<Params, (Result<T, String>,)>(&mut *store, name)?;
    let (res,) = func.call(&mut *store, params)?;
    Ok(res)
}

fn call_opt<Params, T>(
    store: &mut Store<ZedStoreState>,
    instance: &Instance,
    name: &str,
    params: Params,
) -> wasmtime::Result<Option<T>>
where
    Params: ComponentNamedList + Lower,
    T: wasmtime::component::ComponentType + Lift + 'static,
{
    if instance.get_func(&mut *store, name).is_none() {
        return Ok(None);
    }
    let func = instance.get_typed_func::<Params, (T,)>(&mut *store, name)?;
    let (val,) = func.call(&mut *store, params)?;
    Ok(Some(val))
}

fn push_worktree(
    store: &mut Store<ZedStoreState>,
    worktree: &ZedWorktreeSnapshot,
) -> wasmtime::Result<Resource<ZedWorktreeResource>> {
    store
        .data_mut()
        .table
        .push(ZedWorktreeResource {
            id: worktree.id,
            root_path: worktree.root_path.clone(),
            shell_env: worktree.shell_env.clone(),
        })
        .map_err(|e| wasmtime::Error::msg(e.to_string()))
}

fn with_worktree<R>(
    store: &mut Store<ZedStoreState>,
    worktree: &ZedWorktreeSnapshot,
    f: impl FnOnce(
        &mut Store<ZedStoreState>,
        Resource<ZedWorktreeResource>,
    ) -> wasmtime::Result<Result<R, String>>,
) -> wasmtime::Result<Result<R, String>> {
    let owned = push_worktree(store, worktree)?;
    let borrow = Resource::new_borrow(owned.rep());
    let out = f(store, borrow);
    let _ = store.data_mut().table.delete(owned);
    out
}

fn with_project<R>(
    store: &mut Store<ZedStoreState>,
    project: &ZedProjectSnapshot,
    f: impl FnOnce(
        &mut Store<ZedStoreState>,
        Resource<ZedProjectResource>,
    ) -> wasmtime::Result<Result<R, String>>,
) -> wasmtime::Result<Result<R, String>> {
    let owned = store
        .data_mut()
        .table
        .push(ZedProjectResource {
            worktree_ids: project.worktree_ids.clone(),
        })
        .map_err(|e| wasmtime::Error::msg(e.to_string()))?;
    let borrow = Resource::new_borrow(owned.rep());
    let out = f(store, borrow);
    let _ = store.data_mut().table.delete(owned);
    out
}

// ---------------------------------------------------------------------------
// WIT <-> Public DTO conversions
// ---------------------------------------------------------------------------

impl From<v0_8_0::zed::extension::process::Command> for ZedCommand {
    fn from(c: v0_8_0::zed::extension::process::Command) -> Self {
        Self {
            command: c.command,
            args: c.args,
            env: c.env,
        }
    }
}

impl From<v0_1_0::Command> for ZedCommand {
    fn from(c: v0_1_0::Command) -> Self {
        Self {
            command: c.command,
            args: c.args,
            env: c.env,
        }
    }
}

impl From<v0_0_4::Command> for ZedCommand {
    fn from(c: v0_0_4::Command) -> Self {
        Self {
            command: c.command,
            args: c.args,
            env: c.env,
        }
    }
}

macro_rules! impl_code_label_from {
    ($mod_path:ident) => {
        impl From<$mod_path::CodeLabel> for ZedCodeLabel {
            fn from(label: $mod_path::CodeLabel) -> Self {
                Self {
                    code: label.code,
                    spans: label
                        .spans
                        .into_iter()
                        .map(|s| match s {
                            $mod_path::CodeLabelSpan::CodeRange(r) => {
                                ZedCodeLabelSpan::CodeRange(ZedRange {
                                    start: r.start,
                                    end: r.end,
                                })
                            }
                            $mod_path::CodeLabelSpan::Literal(lit) => ZedCodeLabelSpan::Literal {
                                text: lit.text,
                                highlight_name: lit.highlight_name,
                            },
                        })
                        .collect(),
                    filter_range: ZedRange {
                        start: label.filter_range.start,
                        end: label.filter_range.end,
                    },
                }
            }
        }
    };
}

impl_code_label_from!(v0_8_0);
impl_code_label_from!(v0_1_0);

fn to_v0_6_completion(c: &ZedCompletion) -> v0_6_0::zed::extension::lsp::Completion {
    use v0_6_0::zed::extension::lsp as w;
    w::Completion {
        label: c.label.clone(),
        label_details: c.label_details.as_ref().map(|d| w::CompletionLabelDetails {
            detail: d.detail.clone(),
            description: d.description.clone(),
        }),
        detail: c.detail.clone(),
        kind: c.kind.map(|k| match k {
            ZedCompletionKind::Text => w::CompletionKind::Text,
            ZedCompletionKind::Method => w::CompletionKind::Method,
            ZedCompletionKind::Function => w::CompletionKind::Function,
            ZedCompletionKind::Constructor => w::CompletionKind::Constructor,
            ZedCompletionKind::Field => w::CompletionKind::Field,
            ZedCompletionKind::Variable => w::CompletionKind::Variable,
            ZedCompletionKind::Class => w::CompletionKind::Class,
            ZedCompletionKind::Interface => w::CompletionKind::Interface,
            ZedCompletionKind::Module => w::CompletionKind::Module,
            ZedCompletionKind::Property => w::CompletionKind::Property,
            ZedCompletionKind::Unit => w::CompletionKind::Unit,
            ZedCompletionKind::Value => w::CompletionKind::Value,
            ZedCompletionKind::Enum => w::CompletionKind::Enum,
            ZedCompletionKind::Keyword => w::CompletionKind::Keyword,
            ZedCompletionKind::Snippet => w::CompletionKind::Snippet,
            ZedCompletionKind::Color => w::CompletionKind::Color,
            ZedCompletionKind::File => w::CompletionKind::File,
            ZedCompletionKind::Reference => w::CompletionKind::Reference,
            ZedCompletionKind::Folder => w::CompletionKind::Folder,
            ZedCompletionKind::EnumMember => w::CompletionKind::EnumMember,
            ZedCompletionKind::Constant => w::CompletionKind::Constant,
            ZedCompletionKind::Struct => w::CompletionKind::Struct,
            ZedCompletionKind::Event => w::CompletionKind::Event,
            ZedCompletionKind::Operator => w::CompletionKind::Operator,
            ZedCompletionKind::TypeParameter => w::CompletionKind::TypeParameter,
            ZedCompletionKind::Other(v) => w::CompletionKind::Other(v),
        }),
        insert_text_format: c.insert_text_format.map(|f| match f {
            ZedInsertTextFormat::PlainText => w::InsertTextFormat::PlainText,
            ZedInsertTextFormat::Snippet => w::InsertTextFormat::Snippet,
            ZedInsertTextFormat::Other(v) => w::InsertTextFormat::Other(v),
        }),
    }
}

fn to_v0_1_completion(c: &ZedCompletion) -> v0_1_0::zed::extension::lsp::Completion {
    use v0_1_0::zed::extension::lsp as w;
    w::Completion {
        label: c.label.clone(),
        detail: c.detail.clone(),
        kind: c.kind.map(|k| match k {
            ZedCompletionKind::Text => w::CompletionKind::Text,
            ZedCompletionKind::Method => w::CompletionKind::Method,
            ZedCompletionKind::Function => w::CompletionKind::Function,
            ZedCompletionKind::Constructor => w::CompletionKind::Constructor,
            ZedCompletionKind::Field => w::CompletionKind::Field,
            ZedCompletionKind::Variable => w::CompletionKind::Variable,
            ZedCompletionKind::Class => w::CompletionKind::Class,
            ZedCompletionKind::Interface => w::CompletionKind::Interface,
            ZedCompletionKind::Module => w::CompletionKind::Module,
            ZedCompletionKind::Property => w::CompletionKind::Property,
            ZedCompletionKind::Unit => w::CompletionKind::Unit,
            ZedCompletionKind::Value => w::CompletionKind::Value,
            ZedCompletionKind::Enum => w::CompletionKind::Enum,
            ZedCompletionKind::Keyword => w::CompletionKind::Keyword,
            ZedCompletionKind::Snippet => w::CompletionKind::Snippet,
            ZedCompletionKind::Color => w::CompletionKind::Color,
            ZedCompletionKind::File => w::CompletionKind::File,
            ZedCompletionKind::Reference => w::CompletionKind::Reference,
            ZedCompletionKind::Folder => w::CompletionKind::Folder,
            ZedCompletionKind::EnumMember => w::CompletionKind::EnumMember,
            ZedCompletionKind::Constant => w::CompletionKind::Constant,
            ZedCompletionKind::Struct => w::CompletionKind::Struct,
            ZedCompletionKind::Event => w::CompletionKind::Event,
            ZedCompletionKind::Operator => w::CompletionKind::Operator,
            ZedCompletionKind::TypeParameter => w::CompletionKind::TypeParameter,
            ZedCompletionKind::Other(v) => w::CompletionKind::Other(v),
        }),
        insert_text_format: c.insert_text_format.map(|f| match f {
            ZedInsertTextFormat::PlainText => w::InsertTextFormat::PlainText,
            ZedInsertTextFormat::Snippet => w::InsertTextFormat::Snippet,
            ZedInsertTextFormat::Other(v) => w::InsertTextFormat::Other(v),
        }),
    }
}

macro_rules! map_symbol_kind {
    ($kind:expr, $target:ident) => {
        match $kind {
            ZedSymbolKind::File => $target::SymbolKind::File,
            ZedSymbolKind::Module => $target::SymbolKind::Module,
            ZedSymbolKind::Namespace => $target::SymbolKind::Namespace,
            ZedSymbolKind::Package => $target::SymbolKind::Package,
            ZedSymbolKind::Class => $target::SymbolKind::Class,
            ZedSymbolKind::Method => $target::SymbolKind::Method,
            ZedSymbolKind::Property => $target::SymbolKind::Property,
            ZedSymbolKind::Field => $target::SymbolKind::Field,
            ZedSymbolKind::Constructor => $target::SymbolKind::Constructor,
            ZedSymbolKind::Enum => $target::SymbolKind::Enum,
            ZedSymbolKind::Interface => $target::SymbolKind::Interface,
            ZedSymbolKind::Function => $target::SymbolKind::Function,
            ZedSymbolKind::Variable => $target::SymbolKind::Variable,
            ZedSymbolKind::Constant => $target::SymbolKind::Constant,
            ZedSymbolKind::String => $target::SymbolKind::String,
            ZedSymbolKind::Number => $target::SymbolKind::Number,
            ZedSymbolKind::Boolean => $target::SymbolKind::Boolean,
            ZedSymbolKind::Array => $target::SymbolKind::Array,
            ZedSymbolKind::Object => $target::SymbolKind::Object,
            ZedSymbolKind::Key => $target::SymbolKind::Key,
            ZedSymbolKind::Null => $target::SymbolKind::Null,
            ZedSymbolKind::EnumMember => $target::SymbolKind::EnumMember,
            ZedSymbolKind::Struct => $target::SymbolKind::Struct,
            ZedSymbolKind::Event => $target::SymbolKind::Event,
            ZedSymbolKind::Operator => $target::SymbolKind::Operator,
            ZedSymbolKind::TypeParameter => $target::SymbolKind::TypeParameter,
            ZedSymbolKind::Other(v) => $target::SymbolKind::Other(v),
        }
    };
}

fn to_v0_8_symbol(s: &ZedSymbol) -> v0_8_0::zed::extension::lsp::Symbol {
    use v0_8_0::zed::extension::lsp as w;
    w::Symbol {
        kind: map_symbol_kind!(s.kind, w),
        name: s.name.clone(),
        container_name: s.container_name.clone(),
    }
}

fn to_v0_6_symbol(s: &ZedSymbol) -> v0_6_0::zed::extension::lsp::Symbol {
    use v0_6_0::zed::extension::lsp as w;
    w::Symbol {
        kind: map_symbol_kind!(s.kind, w),
        name: s.name.clone(),
    }
}

fn to_v0_1_symbol(s: &ZedSymbol) -> v0_1_0::zed::extension::lsp::Symbol {
    use v0_1_0::zed::extension::lsp as w;
    w::Symbol {
        kind: map_symbol_kind!(s.kind, w),
        name: s.name.clone(),
    }
}

fn to_wit_slash_command(
    cmd: &ZedSlashCommand,
) -> v0_8_0::zed::extension::slash_command::SlashCommand {
    v0_8_0::zed::extension::slash_command::SlashCommand {
        name: cmd.name.clone(),
        description: cmd.description.clone(),
        tooltip_text: cmd.tooltip_text.clone(),
        requires_argument: cmd.requires_argument,
    }
}

impl From<v0_8_0::zed::extension::slash_command::SlashCommandArgumentCompletion>
    for ZedSlashCommandCompletion
{
    fn from(c: v0_8_0::zed::extension::slash_command::SlashCommandArgumentCompletion) -> Self {
        Self {
            label: c.label,
            new_text: c.new_text,
            run_command: c.run_command,
        }
    }
}

impl From<v0_8_0::zed::extension::slash_command::SlashCommandOutput> for ZedSlashCommandOutput {
    fn from(out: v0_8_0::zed::extension::slash_command::SlashCommandOutput) -> Self {
        Self {
            text: out.text,
            sections: out
                .sections
                .into_iter()
                .map(|s| ZedSlashCommandSection {
                    range: ZedRange {
                        start: s.range.start,
                        end: s.range.end,
                    },
                    label: s.label,
                })
                .collect(),
        }
    }
}

impl From<v0_8_0::zed::extension::context_server::ContextServerConfiguration>
    for ZedContextServerConfig
{
    fn from(c: v0_8_0::zed::extension::context_server::ContextServerConfiguration) -> Self {
        Self {
            installation_instructions: c.installation_instructions,
            settings_schema: c.settings_schema,
            default_settings: c.default_settings,
        }
    }
}

fn to_v0_8_task_template(t: &ZedTaskTemplate) -> v0_8_0::zed::extension::dap::TaskTemplate {
    v0_8_0::zed::extension::dap::TaskTemplate {
        label: t.label.clone(),
        command: t.command.clone(),
        args: t.args.clone(),
        env: t.env.clone(),
        cwd: t.cwd.clone(),
    }
}

fn to_v0_6_task_template(t: &ZedTaskTemplate) -> v0_6_0::zed::extension::dap::TaskTemplate {
    v0_6_0::zed::extension::dap::TaskTemplate {
        label: t.label.clone(),
        command: t.command.clone(),
        args: t.args.clone(),
        env: t.env.clone(),
        cwd: t.cwd.clone(),
    }
}

fn to_v0_8_tcp_template(
    t: &ZedTcpArgumentsTemplate,
) -> v0_8_0::zed::extension::dap::TcpArgumentsTemplate {
    v0_8_0::zed::extension::dap::TcpArgumentsTemplate {
        port: t.port,
        host: t.host.map(|ip| match ip {
            ZedIpAddress::V4(o) => {
                v0_8_0::zed::extension::dap::IpAddress::Ipv4((o[0], o[1], o[2], o[3]))
            }
            ZedIpAddress::V6(s) => v0_8_0::zed::extension::dap::IpAddress::Ipv6((
                s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7],
            )),
        }),
        timeout: t.timeout,
    }
}

fn to_v0_6_tcp_template(
    t: &ZedTcpArgumentsTemplate,
) -> Result<v0_6_0::zed::extension::dap::TcpArgumentsTemplate, String> {
    let host = match t.host {
        Some(ZedIpAddress::V4(o)) => Some(Ipv4Addr::new(o[0], o[1], o[2], o[3]).to_bits()),
        Some(ZedIpAddress::V6(_)) => {
            return Err("Zed DAP v0.6.0 ABI only supports IPv4 TCP addresses".into());
        }
        None => None,
    };
    Ok(v0_6_0::zed::extension::dap::TcpArgumentsTemplate {
        port: t.port,
        host,
        timeout: t.timeout,
    })
}

fn to_v0_8_debug_task(
    d: &ZedDebugTaskDefinition,
) -> v0_8_0::zed::extension::dap::DebugTaskDefinition {
    v0_8_0::zed::extension::dap::DebugTaskDefinition {
        label: d.label.clone(),
        adapter: d.adapter.clone(),
        config: d.config.clone(),
        tcp_connection: d.tcp_connection.as_ref().map(to_v0_8_tcp_template),
    }
}

fn to_v0_6_debug_task(
    d: &ZedDebugTaskDefinition,
) -> Result<v0_6_0::zed::extension::dap::DebugTaskDefinition, String> {
    Ok(v0_6_0::zed::extension::dap::DebugTaskDefinition {
        label: d.label.clone(),
        adapter: d.adapter.clone(),
        config: d.config.clone(),
        tcp_connection: d
            .tcp_connection
            .as_ref()
            .map(to_v0_6_tcp_template)
            .transpose()?,
    })
}

fn to_v0_8_debug_config(c: &ZedDebugConfig) -> v0_8_0::zed::extension::dap::DebugConfig {
    use v0_8_0::zed::extension::dap as w;
    w::DebugConfig {
        label: c.label.clone(),
        adapter: c.adapter.clone(),
        request: match &c.request {
            ZedDebugRequest::Launch {
                program,
                cwd,
                args,
                envs,
            } => w::DebugRequest::Launch(w::LaunchRequest {
                program: program.clone(),
                cwd: cwd.clone(),
                args: args.clone(),
                envs: envs.clone(),
            }),
            ZedDebugRequest::Attach { process_id } => w::DebugRequest::Attach(w::AttachRequest {
                process_id: *process_id,
            }),
        },
        stop_on_entry: c.stop_on_entry,
    }
}

fn to_v0_6_debug_config(c: &ZedDebugConfig) -> v0_6_0::zed::extension::dap::DebugConfig {
    use v0_6_0::zed::extension::dap as w;
    w::DebugConfig {
        label: c.label.clone(),
        adapter: c.adapter.clone(),
        request: match &c.request {
            ZedDebugRequest::Launch {
                program,
                cwd,
                args,
                envs,
            } => w::DebugRequest::Launch(w::LaunchRequest {
                program: program.clone(),
                cwd: cwd.clone(),
                args: args.clone(),
                envs: envs.clone(),
            }),
            ZedDebugRequest::Attach { process_id } => w::DebugRequest::Attach(w::AttachRequest {
                process_id: *process_id,
            }),
        },
        stop_on_entry: c.stop_on_entry,
    }
}

impl From<v0_8_0::zed::extension::dap::StartDebuggingRequestArgumentsRequest>
    for ZedDebugStartRequest
{
    fn from(r: v0_8_0::zed::extension::dap::StartDebuggingRequestArgumentsRequest) -> Self {
        match r {
            v0_8_0::zed::extension::dap::StartDebuggingRequestArgumentsRequest::Launch => {
                Self::Launch
            }
            v0_8_0::zed::extension::dap::StartDebuggingRequestArgumentsRequest::Attach => {
                Self::Attach
            }
        }
    }
}

impl From<v0_6_0::zed::extension::dap::StartDebuggingRequestArgumentsRequest>
    for ZedDebugStartRequest
{
    fn from(r: v0_6_0::zed::extension::dap::StartDebuggingRequestArgumentsRequest) -> Self {
        match r {
            v0_6_0::zed::extension::dap::StartDebuggingRequestArgumentsRequest::Launch => {
                Self::Launch
            }
            v0_6_0::zed::extension::dap::StartDebuggingRequestArgumentsRequest::Attach => {
                Self::Attach
            }
        }
    }
}

impl From<v0_8_0::zed::extension::dap::DebugRequest> for ZedDebugRequest {
    fn from(r: v0_8_0::zed::extension::dap::DebugRequest) -> Self {
        match r {
            v0_8_0::zed::extension::dap::DebugRequest::Launch(l) => Self::Launch {
                program: l.program,
                cwd: l.cwd,
                args: l.args,
                envs: l.envs,
            },
            v0_8_0::zed::extension::dap::DebugRequest::Attach(a) => Self::Attach {
                process_id: a.process_id,
            },
        }
    }
}

impl From<v0_6_0::zed::extension::dap::DebugRequest> for ZedDebugRequest {
    fn from(r: v0_6_0::zed::extension::dap::DebugRequest) -> Self {
        match r {
            v0_6_0::zed::extension::dap::DebugRequest::Launch(l) => Self::Launch {
                program: l.program,
                cwd: l.cwd,
                args: l.args,
                envs: l.envs,
            },
            v0_6_0::zed::extension::dap::DebugRequest::Attach(a) => Self::Attach {
                process_id: a.process_id,
            },
        }
    }
}

impl From<v0_8_0::zed::extension::dap::DebugAdapterBinary> for ZedDebugAdapterBinary {
    fn from(b: v0_8_0::zed::extension::dap::DebugAdapterBinary) -> Self {
        Self {
            command: b.command,
            arguments: b.arguments,
            envs: b.envs,
            cwd: b.cwd,
            connection: b.connection.map(|c| ZedTcpArguments {
                port: c.port,
                host: match c.host {
                    v0_8_0::zed::extension::dap::IpAddress::Ipv4((a, b, c, d)) => {
                        ZedIpAddress::V4([a, b, c, d])
                    }
                    v0_8_0::zed::extension::dap::IpAddress::Ipv6((a, b, c, d, e, f, g, h)) => {
                        ZedIpAddress::V6([a, b, c, d, e, f, g, h])
                    }
                },
                timeout: c.timeout,
            }),
            request_args: ZedStartDebuggingArguments {
                configuration: b.request_args.configuration,
                request: b.request_args.request.into(),
            },
        }
    }
}

impl From<v0_6_0::zed::extension::dap::DebugAdapterBinary> for ZedDebugAdapterBinary {
    fn from(b: v0_6_0::zed::extension::dap::DebugAdapterBinary) -> Self {
        Self {
            command: b.command,
            arguments: b.arguments,
            envs: b.envs,
            cwd: b.cwd,
            connection: b.connection.map(|c| ZedTcpArguments {
                port: c.port,
                host: ZedIpAddress::V4(Ipv4Addr::from_bits(c.host).octets()),
                timeout: c.timeout,
            }),
            request_args: ZedStartDebuggingArguments {
                configuration: b.request_args.configuration,
                request: b.request_args.request.into(),
            },
        }
    }
}

impl From<v0_8_0::zed::extension::dap::DebugScenario> for ZedDebugScenario {
    fn from(s: v0_8_0::zed::extension::dap::DebugScenario) -> Self {
        Self {
            label: s.label,
            adapter: s.adapter,
            build: s.build.map(|b| match b {
                v0_8_0::zed::extension::dap::BuildTaskDefinition::ByName(n) => {
                    ZedBuildTaskDefinition::ByName(n)
                }
                v0_8_0::zed::extension::dap::BuildTaskDefinition::Template(p) => {
                    ZedBuildTaskDefinition::Template {
                        locator_name: p.locator_name,
                        template: ZedTaskTemplate {
                            label: p.template.label,
                            command: p.template.command,
                            args: p.template.args,
                            env: p.template.env,
                            cwd: p.template.cwd,
                        },
                    }
                }
            }),
            config: s.config,
            tcp_connection: s.tcp_connection.map(|t| ZedTcpArgumentsTemplate {
                port: t.port,
                host: t.host.map(|h| match h {
                    v0_8_0::zed::extension::dap::IpAddress::Ipv4((a, b, c, d)) => {
                        ZedIpAddress::V4([a, b, c, d])
                    }
                    v0_8_0::zed::extension::dap::IpAddress::Ipv6((a, b, c, d, e, f, g, h)) => {
                        ZedIpAddress::V6([a, b, c, d, e, f, g, h])
                    }
                }),
                timeout: t.timeout,
            }),
        }
    }
}

impl From<v0_6_0::zed::extension::dap::DebugScenario> for ZedDebugScenario {
    fn from(s: v0_6_0::zed::extension::dap::DebugScenario) -> Self {
        Self {
            label: s.label,
            adapter: s.adapter,
            build: s.build.map(|b| match b {
                v0_6_0::zed::extension::dap::BuildTaskDefinition::ByName(n) => {
                    ZedBuildTaskDefinition::ByName(n)
                }
                v0_6_0::zed::extension::dap::BuildTaskDefinition::Template(p) => {
                    ZedBuildTaskDefinition::Template {
                        locator_name: p.locator_name,
                        template: ZedTaskTemplate {
                            label: p.template.label,
                            command: p.template.command,
                            args: p.template.args,
                            env: p.template.env,
                            cwd: p.template.cwd,
                        },
                    }
                }
            }),
            config: s.config,
            tcp_connection: s.tcp_connection.map(|t| ZedTcpArgumentsTemplate {
                port: t.port,
                host: t
                    .host
                    .map(|h| ZedIpAddress::V4(Ipv4Addr::from_bits(h).octets())),
                timeout: t.timeout,
            }),
        }
    }
}
