use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use open_deveco_core::{
    CoreError, CoreResult, DebugBackendKind, DebugSessionConfig, DebugSessionHandle,
    DebugSessionSnapshot, DebugSessionStatus, SourceBreakpoint,
};
use serde_json::json;

use crate::cdp_bridge::{CdpClient, apply_cdp_event};
use crate::dap_client::{DapClient, apply_dap_event};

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
            .ok_or_else(|| CoreError::InvalidInput(format!("debug session not found: {session_id}")))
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
        let _ = client.initialize(adapter_id)?;

        let attach_args = if backend == DebugBackendKind::LldbDap {
            json!({
                "request": "attach",
                "pid": config.pid,
                "bundleName": config.bundle_name,
            })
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
        client.attach(attach_args)?;

        let mut initial_bps = Vec::new();
        let grouped = group_breakpoints(&config.initial_breakpoints);
        for (file, lines) in grouped {
            if let Ok(applied) = client.set_breakpoints(&file, &lines) {
                initial_bps.extend(applied);
            }
        }
        client.configuration_done()?;

        let snapshot = Arc::new(Mutex::new(DebugSessionSnapshot {
            session_id: session_id.clone(),
            backend,
            status: DebugSessionStatus::Running,
            active_thread_id: Some(1),
            selected_frame_id: None,
            frames: Vec::new(),
            scopes: Vec::new(),
            variables: Vec::new(),
            breakpoints: initial_bps,
            console_lines: vec![format!(
                "[dap] Attached via {adapter_id} ({})",
                config.bundle_name
            )],
        }));

        let ev_client = Arc::clone(&client);
        let ev_snapshot = Arc::clone(&snapshot);
        thread::spawn(move || {
            while let Ok(ev) = ev_rx.recv() {
                apply_dap_event(&ev_client, &ev, &ev_snapshot);
            }
        });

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
        client.enable()?;

        let mut initial_bps = Vec::new();
        for (file, lines) in group_breakpoints(&config.initial_breakpoints) {
            if let Ok(applied) = client.set_breakpoints(&file, &lines) {
                initial_bps.extend(applied);
            }
        }

        let snapshot = Arc::new(Mutex::new(DebugSessionSnapshot {
            session_id: session_id.clone(),
            backend: DebugBackendKind::ArkCdp,
            status: DebugSessionStatus::Running,
            active_thread_id: Some(1),
            selected_frame_id: None,
            frames: Vec::new(),
            scopes: Vec::new(),
            variables: Vec::new(),
            breakpoints: initial_bps,
            console_lines: vec![format!(
                "[ark-cdp] Connected to 127.0.0.1:{port} ({})",
                config.bundle_name
            )],
        }));

        let ev_client = Arc::clone(&client);
        let ev_snapshot = Arc::clone(&snapshot);
        let ws_root = config.workspace_root.clone();
        thread::spawn(move || {
            while let Ok(ev) = ev_rx.recv() {
                apply_cdp_event(&ev_client, ws_root.as_deref(), &ev, &ev_snapshot);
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

fn group_breakpoints(bps: &[SourceBreakpoint]) -> BTreeMap<PathBuf, Vec<u32>> {
    let mut map: BTreeMap<PathBuf, Vec<u32>> = BTreeMap::new();
    for bp in bps {
        map.entry(bp.file.clone()).or_default().push(bp.line);
    }
    map
}
