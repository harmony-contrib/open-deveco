use std::path::Path;
use std::sync::atomic::Ordering;

use open_deveco_core::{
    CoreError, CoreResult, DapService, DebugBackendKind, DebugSessionConfig, DebugSessionHandle,
    DebugSessionSnapshot, DebugSessionStatus, SourceBreakpoint, ToolchainSettings,
};

use crate::dap_client::{DapClient, resolve_dap_adapter};
use crate::manager::{DapManager, TransportHandle};

impl DapService for DapManager {
    fn name(&self) -> &'static str {
        "dap-manager(dap+ark-cdp)"
    }

    fn start_session(&self, config: DebugSessionConfig) -> CoreResult<DebugSessionHandle> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        let session_id = format!("dap-{id}");
        let toolchain = config
            .toolchain
            .clone()
            .unwrap_or_else(ToolchainSettings::default);

        if config.enable_native_lldb {
            let adapter = resolve_dap_adapter(&toolchain, true).ok_or_else(|| {
                CoreError::ProcessFailed(
                    "lldb-dap / lldb-vscode not found in NDK or PATH (configure SDK path in Toolchain Settings)"
                        .to_owned(),
                )
            })?;
            let (client, ev_rx) =
                DapClient::spawn_stdio(&adapter, &[], config.workspace_root.as_deref())?;
            return self.start_dap_session(
                session_id,
                DebugBackendKind::LldbDap,
                client,
                ev_rx,
                &config,
            );
        }

        if let Some(adapter) = resolve_dap_adapter(&toolchain, false) {
            let (client, ev_rx) =
                DapClient::spawn_stdio(&adapter, &[], config.workspace_root.as_deref())?;
            return self.start_dap_session(
                session_id,
                DebugBackendKind::ArktsDap,
                client,
                ev_rx,
                &config,
            );
        }

        if let Some(port) = config.local_debug_port {
            return self.start_cdp_session(session_id, port, &config);
        }

        log::warn!(
            "No arkts-dap binary or forwarded Ark CDP port available for device={}, bundle={}",
            config.device_id,
            config.bundle_name
        );
        Err(CoreError::ProcessFailed(
            "No debug target available: install 'arkts-dap' in PATH or connect an online device to forward ArkJS CDP port"
                .to_owned(),
        ))
    }

    fn stop_session(&self, handle: &DebugSessionHandle) -> CoreResult<()> {
        let removed = self
            .sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&handle.session_id);
        let Some(session) = removed else {
            return Ok(());
        };
        match &session.transport {
            TransportHandle::Dap(client) => client.disconnect(),
            TransportHandle::ArkCdp(client) => client.close(),
        }
        let mut snap = session.snapshot.lock().unwrap_or_else(|e| e.into_inner());
        snap.status = DebugSessionStatus::Stopped;
        Ok(())
    }

    fn set_breakpoints(
        &self,
        session_id: &str,
        file: &Path,
        lines: &[u32],
    ) -> CoreResult<Vec<SourceBreakpoint>> {
        let session = self.get_session(session_id)?;
        let updated = match &session.transport {
            TransportHandle::Dap(client) => client.set_breakpoints(file, lines)?,
            TransportHandle::ArkCdp(client) => client.set_breakpoints(file, lines)?,
        };
        let mut snap = session.snapshot.lock().unwrap_or_else(|e| e.into_inner());
        snap.breakpoints.retain(|bp| bp.file != file);
        snap.breakpoints.extend(updated.clone());
        Ok(updated)
    }

    fn continue_execution(&self, session_id: &str) -> CoreResult<()> {
        let session = self.get_session(session_id)?;
        let thread_id = session
            .snapshot
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .active_thread_id
            .unwrap_or(1);
        match &session.transport {
            TransportHandle::Dap(c) => c.continue_thread(thread_id)?,
            TransportHandle::ArkCdp(c) => c.resume()?,
        }
        let mut snap = session.snapshot.lock().unwrap_or_else(|e| e.into_inner());
        snap.status = DebugSessionStatus::Running;
        Ok(())
    }

    fn pause_execution(&self, session_id: &str) -> CoreResult<()> {
        let session = self.get_session(session_id)?;
        let thread_id = session
            .snapshot
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .active_thread_id
            .unwrap_or(1);
        match &session.transport {
            TransportHandle::Dap(c) => c.pause_thread(thread_id),
            TransportHandle::ArkCdp(c) => c.pause(),
        }
    }

    fn step_over(&self, session_id: &str) -> CoreResult<()> {
        let session = self.get_session(session_id)?;
        let thread_id = session
            .snapshot
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .active_thread_id
            .unwrap_or(1);
        match &session.transport {
            TransportHandle::Dap(c) => c.next_step(thread_id),
            TransportHandle::ArkCdp(c) => c.step_over(),
        }
    }

    fn step_into(&self, session_id: &str) -> CoreResult<()> {
        let session = self.get_session(session_id)?;
        let thread_id = session
            .snapshot
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .active_thread_id
            .unwrap_or(1);
        match &session.transport {
            TransportHandle::Dap(c) => c.step_in(thread_id),
            TransportHandle::ArkCdp(c) => c.step_into(),
        }
    }

    fn step_out(&self, session_id: &str) -> CoreResult<()> {
        let session = self.get_session(session_id)?;
        let thread_id = session
            .snapshot
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .active_thread_id
            .unwrap_or(1);
        match &session.transport {
            TransportHandle::Dap(c) => c.step_out(thread_id),
            TransportHandle::ArkCdp(c) => c.step_out(),
        }
    }

    fn select_frame(&self, session_id: &str, frame_id: i64) -> CoreResult<()> {
        let session = self.get_session(session_id)?;
        if let TransportHandle::Dap(c) = &session.transport {
            let scopes = c.scopes(frame_id).unwrap_or_default();
            let variables = scopes
                .first()
                .and_then(|sc| c.variables(sc.variables_reference).ok())
                .unwrap_or_default();
            let mut snap = session.snapshot.lock().unwrap_or_else(|e| e.into_inner());
            snap.selected_frame_id = Some(frame_id);
            snap.scopes = scopes;
            snap.variables = variables;
        } else {
            let mut snap = session.snapshot.lock().unwrap_or_else(|e| e.into_inner());
            snap.selected_frame_id = Some(frame_id);
        }
        Ok(())
    }

    fn evaluate(
        &self,
        session_id: &str,
        frame_id: Option<i64>,
        expression: &str,
    ) -> CoreResult<String> {
        let session = self.get_session(session_id)?;
        let effective_frame = frame_id.or_else(|| {
            session
                .snapshot
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .selected_frame_id
        });
        let result = match &session.transport {
            TransportHandle::Dap(c) => c.evaluate(effective_frame, expression)?,
            TransportHandle::ArkCdp(c) => c.evaluate(effective_frame, expression)?,
        };
        session
            .snapshot
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .console_lines
            .push(format!("> {expression} => {result}"));
        Ok(result)
    }

    fn snapshot(&self, session_id: &str) -> Option<DebugSessionSnapshot> {
        let session = self
            .sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(session_id)
            .cloned()?;
        Some(
            session
                .snapshot
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone(),
        )
    }
}
