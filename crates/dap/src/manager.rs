use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use open_deveco_core::{
    CoreError, CoreResult, DebugBackendKind, DebugSessionConfig, DebugSessionHandle,
    DebugSessionSnapshot, DebugSessionStatus, SourceBreakpoint,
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
    pub(super) next_id: AtomicU64,
    pub(super) sessions: Mutex<HashMap<String, Arc<ManagedDebugSession>>>,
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

    pub(super) fn get_session(&self, session_id: &str) -> CoreResult<Arc<ManagedDebugSession>> {
        self.sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(session_id)
            .cloned()
            .ok_or_else(|| {
                CoreError::InvalidInput(format!("debug session not found: {session_id}"))
            })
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

        let attach_args = if backend == DebugBackendKind::LldbDap {
            let mut commands = Vec::new();
            for dir in &config.symbol_directories {
                if dir.contains(['\n', '\r', '\0', '`']) {
                    return Err(CoreError::InvalidInput("Invalid symbol directory".into()));
                }
                commands.push(format!(
                    "settings append target.debug-file-search-paths {}",
                    serde_json::to_string(dir).expect("string")
                ));
            }
            if config.lldb_log_packets {
                commands.push("log enable gdb-remote packets".into());
            }
            let mut attach = json!({"request":"attach","initCommands":commands,
                "displayGlobals":config.show_globals,"bundleName":config.bundle_name});
            if let Some(port) = config.local_debug_port {
                attach["attachCommands"] = json!([format!("gdb-remote 127.0.0.1:{port}")]);
            } else if config.device_id.is_empty() {
                attach["pid"] = json!(config.pid);
            } else {
                return Err(CoreError::InvalidInput("Missing LLDB remote port".into()));
            }
            attach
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
        client.configure_maps(config.workspace_root.as_deref(), config.product.as_deref());
        let (buffered, initial_bps) = crate::adapter::Startup::attach().configure(
            &client,
            &ev_rx,
            "attach",
            attach_args,
            caps["supportsConfigurationDoneRequest"] == true,
            config,
        )?;
        self.publish_dap(
            client,
            ev_rx,
            buffered,
            DebugSessionSnapshot {
                session_id,
                backend,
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
    ) -> CoreResult<DebugSessionHandle> {
        let (client, ev_rx) = CdpClient::connect(port)?;
        client.prepare(config.workspace_root.as_deref(), config.product.as_deref())?;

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
