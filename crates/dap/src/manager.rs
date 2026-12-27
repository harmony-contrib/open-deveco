use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::thread;

use open_deveco_core::{
    CoreError, CoreResult, DebugBackendKind, DebugSessionConfig, DebugSessionHandle,
    DebugSessionSnapshot, DebugSessionStatus, PluginDapAiProvider, SourceBreakpoint,
    plugin::{Catalog, PluginService},
    validate_loopback_socket_str,
};
use serde_json::{Value, json};

use crate::cdp_bridge::{CdpClient, apply_cdp_event};
use crate::dap_client::{DapClient, apply_dap_event};
use crate::inspection::{Inspector, pending};

pub(super) enum TransportHandle {
    Dap(Arc<DapClient>),
    ArkCdp(Arc<CdpClient>),
}

pub(super) struct ManagedDebugSession {
    pub(super) transport: TransportHandle,
    pub(super) snapshot: Arc<Mutex<DebugSessionSnapshot>>,
}

/// 调试适配器会话管理器。
#[derive(Default)]
pub struct DapManager {
    pub(super) next_id: Arc<AtomicU64>,
    pub(super) sessions: Arc<Mutex<HashMap<String, Arc<ManagedDebugSession>>>>,
    // Serialize device setup and teardown with host shutdown, without blocking snapshots.
    pub(super) shutting_down: Mutex<bool>,
    pub(super) groups: Mutex<HashMap<String, crate::orchestration::Group>>,
    pub(super) device: Option<Arc<dyn open_deveco_core::DeviceService>>,
    pub(super) recordings: crate::orchestration::Recordings,
    pub(super) plugins: RwLock<Option<Arc<dyn PluginService>>>,
    pub(super) plugin_provider: RwLock<Option<Arc<dyn PluginDapAiProvider>>>,
    pub(super) plugin_change_listener: RwLock<Option<Arc<dyn Fn() + Send + Sync>>>,
}

impl std::fmt::Debug for DapManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DapManager").finish_non_exhaustive()
    }
}

impl DapManager {
    pub fn new() -> Self {
        Self::default()
    }

    /// Attach plugin catalog + `PluginDapAiProvider` for Zed/plugin DAP adapter
    /// resolution, schema validation, and debug locator scenario conversion.
    pub fn set_plugin_bridge(
        &self,
        plugins: Arc<dyn PluginService>,
        provider: Arc<dyn PluginDapAiProvider>,
    ) {
        *self.plugins.write().unwrap_or_else(|e| e.into_inner()) = Some(plugins);
        *self
            .plugin_provider
            .write()
            .unwrap_or_else(|e| e.into_inner()) = Some(provider);
    }

    /// Attach a `PluginDapAiProvider` (tests without a `PluginService` fall back to empty catalog).
    pub fn set_plugin_provider(&self, provider: Arc<dyn PluginDapAiProvider>) {
        *self
            .plugin_provider
            .write()
            .unwrap_or_else(|e| e.into_inner()) = Some(provider);
    }

    /// Register a callback invoked whenever the host reloads plugin enablement/catalog state.
    pub fn set_plugin_change_listener(&self, listener: Arc<dyn Fn() + Send + Sync>) {
        *self
            .plugin_change_listener
            .write()
            .unwrap_or_else(|e| e.into_inner()) = Some(listener);
    }

    /// Notify registered listeners (for example AI context server eviction) on plugin catalog change.
    pub fn notify_plugin_changed(&self) {
        let listener = self
            .plugin_change_listener
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if let Some(listener) = listener {
            listener();
        }
    }

    pub(super) fn plugin_catalog(&self) -> Arc<Catalog> {
        self.plugins
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(|p| p.catalog())
            .unwrap_or_default()
    }

    pub(super) fn plugin_provider_opt(&self) -> Option<Arc<dyn PluginDapAiProvider>> {
        self.plugin_provider
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub(super) fn get_session(&self, session_id: &str) -> CoreResult<Arc<ManagedDebugSession>> {
        self.session_for(session_id, None)
    }

    pub(super) fn start_dap_session(
        &self,
        session_id: String,
        backend: DebugBackendKind,
        client: Arc<DapClient>,
        ev_rx: std::sync::mpsc::Receiver<serde_json::Value>,
        config: &DebugSessionConfig,
    ) -> CoreResult<DebugSessionHandle> {
        let adapter_id = match backend {
            DebugBackendKind::LldbDap => "lldb",
            _ => "arkts",
        };
        let caps = client.initialize(adapter_id)?;

        let mut attach_args = if backend == DebugBackendKind::LldbDap {
            crate::native::attach(config)?
        } else {
            json!({
                "request": "attach",
                "bundleName": config.bundle_name,
                "abilityName": config.ability_name,
                "deviceId": config.device_id,
                "pid": config.pid,
                "port": config.local_debug_port,
                "sourceRoots": config
                    .workspace_root
                    .as_ref()
                    .map(|p| vec![p.to_string_lossy().to_string()])
                    .unwrap_or_default(),
            })
        };
        if backend != DebugBackendKind::LldbDap {
            if config.skip_sdk_scripts {
                attach_args["skipFiles"] =
                    json!(["**/ets/api/**", "**/ets/kits/**", "**/oh_modules/**"]);
            }
            client.configure_maps(config.workspace_root.as_deref(), config.product.as_deref());
        }
        let (mut buffered, initial_bps, exception_mode) = crate::adapter::Startup::attach()
            .configure(
                &client,
                &ev_rx,
                "attach",
                attach_args,
                caps["supportsConfigurationDoneRequest"] == true,
                config,
            )?;
        if config.core_dump.is_some() && !buffered.iter().any(|event| event["event"] == "stopped") {
            let list = client.threads_named()?;
            let first = list
                .first()
                .ok_or_else(|| CoreError::ProcessFailed("No threads found in core dump".into()))?;
            buffered.push(json!({"event":"stopped","body":{"threadId":first.id,"reason":"core"}}));
        }
        self.publish_dap(
            client,
            ev_rx,
            buffered,
            DebugSessionSnapshot {
                session_id,
                backend,
                offline: config.core_dump.is_some(),
                native_exceptions: if backend == DebugBackendKind::LldbDap
                    && config.core_dump.is_none()
                {
                    config.native_exceptions
                } else {
                    (false, false)
                },
                exception_mode,
                status: DebugSessionStatus::Running,
                active_thread_id: Some(1),
                breakpoints: initial_bps,
                watches: pending(&config.watches),
                console_lines: vec![format!(
                    "[dap] Attached via {adapter_id} ({})",
                    config.bundle_name
                )],
                ..Default::default()
            },
        )
    }

    pub(super) fn publish_dap(
        &self,
        client: Arc<DapClient>,
        ev_rx: std::sync::mpsc::Receiver<Value>,
        buffered: Vec<Value>,
        initial: DebugSessionSnapshot,
    ) -> CoreResult<DebugSessionHandle> {
        let mut initial = initial;
        if !initial.offline {
            initial.capabilities = client.capabilities.lock().unwrap().clone();
        }
        let session_id = initial.session_id.clone();
        let snapshot = Arc::new(Mutex::new(initial));
        // The event pump cannot own the adapter indefinitely. Dropping the
        // registry must close its pipes even when the adapter has gone idle.
        let ev_client = Arc::downgrade(&client);
        let ev_snapshot = Arc::clone(&snapshot);
        thread::Builder::new()
            .name(format!("{session_id}-events"))
            .spawn(move || {
                for ev in buffered.into_iter().chain(ev_rx) {
                    let Some(client) = ev_client.upgrade() else {
                        return;
                    };
                    apply_dap_event(&client, &ev, &ev_snapshot);
                    if ev["event"] == "terminated" {
                        client.shutdown();
                        return;
                    }
                }
                if let Some(client) = ev_client.upgrade() {
                    client.shutdown();
                    let mut snapshot = ev_snapshot.lock().unwrap_or_else(|e| e.into_inner());
                    if snapshot.status != DebugSessionStatus::Stopped {
                        snapshot.status = DebugSessionStatus::Error("DAP transport closed".into());
                    }
                }
            })
            .map_err(|e| {
                CoreError::ProcessFailed(format!("Failed to start DAP event pump: {e}"))
            })?;
        let session = Arc::new(ManagedDebugSession {
            transport: TransportHandle::Dap(client),
            snapshot,
        });
        self.sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(session_id.clone(), session);
        Ok(DebugSessionHandle { session_id })
    }

    pub fn connect_dap_tcp(
        &self,
        addr: &str,
        config: DebugSessionConfig,
    ) -> CoreResult<DebugSessionHandle> {
        let _ = validate_loopback_socket_str(addr).map_err(CoreError::InvalidInput)?;
        let id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        let session_id = format!("dap-{id}");
        let backend = if config.enable_native_lldb {
            DebugBackendKind::LldbDap
        } else {
            DebugBackendKind::ArktsDap
        };
        let (client, ev_rx) = DapClient::connect_tcp(addr)?;
        self.start_dap_session(session_id, backend, client, ev_rx, &config)
    }

    pub(super) fn start_cdp_session(
        &self,
        session_id: String,
        port: u16,
        config: &DebugSessionConfig,
        target: Option<&str>,
    ) -> CoreResult<DebugSessionHandle> {
        self.start_cdp(session_id, port, config, target, None)
    }

    pub(super) fn start_cdp(
        &self,
        session_id: String,
        port: u16,
        config: &DebugSessionConfig,
        target: Option<&str>,
        source_map: Option<&std::path::Path>,
    ) -> CoreResult<DebugSessionHandle> {
        let (client, ev_rx) = CdpClient::connect_target(port, target, source_map.is_some())?;
        if let Some(map) = source_map {
            let root = config
                .workspace_root
                .as_deref()
                .ok_or_else(crate::inspection::invalid)?;
            client.prepare_preview(root, map)?;
        } else {
            client.prepare(
                config.workspace_root.as_deref(),
                config.product.as_deref(),
                config.local_test,
                config.skip_sdk_scripts,
            )?;
        }

        let mut initial_bps = Vec::new();
        for (file, lines) in group_breakpoints(&config.initial_breakpoints) {
            initial_bps.extend(client.set_points(&file, &lines)?);
        }

        if config.exceptions != Default::default() {
            client.exceptions(config.exceptions)?
        }
        client.run(1)?;
        let snapshot = Arc::new(Mutex::new(DebugSessionSnapshot {
            session_id: session_id.clone(),
            backend: DebugBackendKind::ArkCdp,
            capabilities: open_deveco_core::DebugCapabilities {
                restart_frame: true,
                supported_exception_filters: vec!["all".into(), "uncaught".into()],
                ..Default::default()
            },
            exception_mode: config.exceptions,
            status: DebugSessionStatus::Running,
            active_thread_id: Some(1),
            threads: client.threads_named()?,
            watches: pending(&config.watches),
            breakpoints: initial_bps,
            console_lines: vec![format!(
                "[ark-cdp] Connected to 127.0.0.1:{port} ({})",
                config.bundle_name
            )],
            ..Default::default()
        }));

        let ev_client = Arc::downgrade(&client);
        let ev_snapshot = Arc::clone(&snapshot);
        let ws_root = config.workspace_root.clone();
        thread::spawn(move || {
            while let Ok(ev) = ev_rx.recv() {
                let Some(client) = ev_client.upgrade() else {
                    break;
                };
                apply_cdp_event(&client, ws_root.as_deref(), &ev, &ev_snapshot);
            }
        });

        let session = Arc::new(ManagedDebugSession {
            transport: TransportHandle::ArkCdp(client),
            snapshot,
        });
        self.sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(session_id.clone(), session);
        Ok(DebugSessionHandle { session_id })
    }
}

pub(super) fn group_breakpoints(
    bps: &[SourceBreakpoint],
) -> BTreeMap<PathBuf, Vec<SourceBreakpoint>> {
    let mut map: BTreeMap<PathBuf, Vec<SourceBreakpoint>> = BTreeMap::new();
    for bp in bps {
        map.entry(bp.file.clone()).or_default().push(bp.clone());
    }
    map
}
