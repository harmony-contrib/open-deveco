use std::path::Path;
use std::sync::atomic::Ordering;

use open_deveco_core::{
    CoreError, CoreResult, DapService, DebugBackendKind, DebugSessionConfig, DebugSessionHandle,
    DebugSessionSnapshot, DebugSessionStatus, SourceBreakpoint,
};

use crate::dap_client::{DapClient, resolve_dap_adapter};
use crate::inspection::{Inspector, invalid, pending};
use crate::manager::{DapManager, TransportHandle};
use open_deveco_core::{DebugThread, DebugVariable, ExceptionBreakpoints};

impl TransportHandle {
    pub(super) fn inspector(&self) -> &dyn Inspector {
        match self {
            Self::Dap(c) => c.as_ref(),
            Self::ArkCdp(c) => c.as_ref(),
        }
    }
}

impl DapService for DapManager {
    fn ark_sessions(
        &self,
        id: &str,
    ) -> Vec<(open_deveco_core::ArkDebugTarget, DebugSessionHandle)> {
        DapManager::ark_sessions(self, id)
    }

    fn shutdown_device_sessions(&self) {
        DapManager::shutdown_device_sessions(self);
    }

    fn debug_command(
        &self,
        id: &str,
        revision: u64,
        command: open_deveco_core::DebugCommand,
    ) -> CoreResult<open_deveco_core::DebugResponse> {
        self.command(id, revision, command)
    }
    fn execution_control(
        &self,
        sid: &str,
        command: open_deveco_core::DebugExecutionControl,
    ) -> CoreResult<()> {
        self.control(sid, command)
    }
    fn variable_display(
        &self,
        sid: &str,
        options: open_deveco_core::VariableDisplayOptions,
    ) -> CoreResult<()> {
        self.display(sid, options)
    }
    fn variable_json(&self, sid: &str, parent: i64, name: &str) -> CoreResult<String> {
        self.copy_json(sid, parent, name)
    }
    fn variable_json_at(
        &self,
        sid: &str,
        _parent: i64,
        variable: &DebugVariable,
    ) -> CoreResult<String> {
        self.copy_json_variable(sid, variable)
    }
    fn thread_stacks(
        &self,
        sid: &str,
        revision: u64,
    ) -> CoreResult<Vec<(DebugThread, Vec<open_deveco_core::DebugStackFrame>)>> {
        let session = self.get_session(sid)?;
        let view = self
            .snapshot_for(sid)
            .filter(|s| {
                s.revision == revision && matches!(s.status, DebugSessionStatus::Paused { .. })
            })
            .ok_or_else(|| {
                open_deveco_core::CoreError::InvalidInput(
                    "The selected debug context is no longer available".into(),
                )
            })?;
        let inspector = session.transport.inspector();
        let threads = if view.threads.is_empty() {
            inspector.threads_named()?
        } else {
            view.threads.clone()
        };
        let mut result = Vec::with_capacity(threads.len());
        for thread in threads {
            let frames = match inspector.stack_for_dump(thread.id) {
                Ok(frames) => frames,
                Err(_) if Some(thread.id) == view.active_thread_id => view.frames.clone(),
                Err(_) => Vec::new(),
            };
            result.push((thread, frames));
        }
        Ok(result)
    }
    fn import_launch_json(
        &self,
        root: &Path,
    ) -> CoreResult<Vec<open_deveco_core::LaunchJsonImport>> {
        crate::launch::read(root)
    }
    fn launch_native(
        &self,
        config: &open_deveco_core::LaunchJsonImport,
        session: DebugSessionConfig,
    ) -> CoreResult<DebugSessionHandle> {
        self.launch_reviewed(config, session)
    }
    fn attach_previewer(
        &self,
        config: DebugSessionConfig,
        source_map: &Path,
    ) -> CoreResult<DebugSessionHandle> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        self.start_cdp(
            format!("preview-{id}"),
            config.local_debug_port.ok_or_else(invalid)?,
            &config,
            None,
            Some(source_map),
        )
    }
    fn subscribe_network(
        &self,
        id: &str,
        bundle: &str,
        pid: Option<u32>,
        cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> CoreResult<Box<dyn open_deveco_core::InspectorNetwork>> {
        self.ark_network(id, bundle, pid, cancel)
    }
    fn record_ark_profile(
        &self,
        target: &open_deveco_core::ProfileTarget,
    ) -> CoreResult<Box<dyn open_deveco_core::ProfileRecorder>> {
        self.ark_recording(target)
    }
    fn name(&self) -> &'static str {
        "dap-manager(dap+ark-cdp)"
    }

    fn attach_node(
        &self,
        inspector: &open_deveco_core::cloud::Inspector,
        config: DebugSessionConfig,
    ) -> CoreResult<DebugSessionHandle> {
        if inspector.target.is_empty() || inspector.port == 0 {
            return Err(CoreError::InvalidInput(
                "Missing Node Inspector target".into(),
            ));
        }
        let id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        self.start_cdp_session(
            format!("dap-{id}"),
            inspector.port,
            &config,
            Some(&inspector.target),
        )
    }
    fn start_session(&self, config: DebugSessionConfig) -> CoreResult<DebugSessionHandle> {
        if let Some(plugin_req) = config.plugin_adapter.clone() {
            return self.start_plugin_adapter(&plugin_req, config, || false);
        }
        if config.local_test {
            if !config.device_id.is_empty()
                || config.enable_native_lldb
                || config.dual_mode
                || config.core_dump.is_some()
            {
                return Err(invalid());
            }
            let id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
            return self.start_cdp_session(
                format!("dap-{id}"),
                config
                    .local_debug_port
                    .filter(|p| *p != 0)
                    .ok_or_else(invalid)?,
                &config,
                None,
            );
        }
        if config.core_dump.is_some()
            && (!config.enable_native_lldb
                || config.local_debug_port.is_some()
                || config.pid.is_some()
                || !config.device_id.is_empty()
                || config.dual_mode)
        {
            return Err(invalid());
        }
        if config.dual_mode
            || (self.device.is_some()
                && !config.device_id.is_empty()
                && config.local_debug_port.is_none())
        {
            return self.start_device(config);
        }
        self.start_engine(config)
    }
    fn select_debug_engine(&self, sid: &str, native: bool) -> CoreResult<()> {
        self.select_engine(sid, native)
    }
    fn plugin_debug_adapters(&self) -> Vec<open_deveco_core::PluginDebugAdapterSpec> {
        let Some(provider) = self.plugin_provider_opt() else {
            return Vec::new();
        };
        let catalog = self.plugin_catalog();
        provider.debug_adapters(&catalog)
    }
    fn plugin_debug_locators(&self) -> Vec<open_deveco_core::PluginDebugLocatorSpec> {
        let Some(provider) = self.plugin_provider_opt() else {
            return Vec::new();
        };
        let catalog = self.plugin_catalog();
        provider.debug_locators(&catalog)
    }
    fn validate_debug_adapter_config(
        &self,
        plugin_id: &str,
        adapter_name: &str,
        config: &str,
    ) -> CoreResult<()> {
        let provider = self
            .plugin_provider_opt()
            .ok_or(CoreError::NotImplemented("plugin debug adapter provider"))?;
        let parsed: serde_json::Value = if config.trim().is_empty() {
            serde_json::json!({})
        } else {
            serde_json::from_str(config).map_err(|e| {
                CoreError::InvalidInput(format!("Invalid debug configuration JSON: {e}"))
            })?
        };
        if !parsed.is_object() {
            return Err(CoreError::InvalidInput(
                "Debug configuration must be a JSON object".into(),
            ));
        }
        if let Some(schema) = provider
            .debug_adapter_schema(plugin_id, adapter_name)
            .map_err(CoreError::InvalidInput)?
        {
            crate::schema::validate(&schema, &parsed)?;
        }
        Ok(())
    }
    fn plugin_dap_request_kind(
        &self,
        plugin_id: &str,
        adapter_name: &str,
        config: &str,
    ) -> CoreResult<open_deveco_core::PluginDebugStartRequest> {
        let provider = self
            .plugin_provider_opt()
            .ok_or(CoreError::NotImplemented("plugin debug adapter provider"))?;
        provider
            .dap_request_kind(plugin_id, adapter_name, config)
            .map_err(CoreError::ProcessFailed)
    }
    fn plugin_dap_config_to_scenario(
        &self,
        plugin_id: &str,
        config: &open_deveco_core::PluginDebugConfig,
    ) -> CoreResult<open_deveco_core::PluginDebugScenario> {
        let provider = self
            .plugin_provider_opt()
            .ok_or(CoreError::NotImplemented("plugin debug adapter provider"))?;
        provider
            .dap_config_to_scenario(plugin_id, config)
            .map_err(CoreError::ProcessFailed)
    }
    fn plugin_dap_locator_scenario(
        &self,
        plugin_id: &str,
        locator_name: &str,
        template: &open_deveco_core::PluginTaskTemplate,
        resolved_label: &str,
        debug_adapter_name: &str,
    ) -> CoreResult<Option<open_deveco_core::PluginDebugScenario>> {
        let provider = self
            .plugin_provider_opt()
            .ok_or(CoreError::NotImplemented("plugin debug adapter provider"))?;
        provider
            .dap_locator_create_scenario(
                plugin_id,
                locator_name,
                template,
                resolved_label,
                debug_adapter_name,
            )
            .map_err(CoreError::ProcessFailed)
    }
    fn plugin_run_dap_locator(
        &self,
        plugin_id: &str,
        locator_name: &str,
        template: &open_deveco_core::PluginTaskTemplate,
    ) -> CoreResult<open_deveco_core::PluginDebugRequest> {
        let provider = self
            .plugin_provider_opt()
            .ok_or(CoreError::NotImplemented("plugin debug adapter provider"))?;
        provider
            .run_dap_locator(plugin_id, locator_name, template)
            .map_err(CoreError::ProcessFailed)
    }
    fn start_plugin_debug_session(
        &self,
        request: &open_deveco_core::PluginDebugLaunchRequest,
        config: DebugSessionConfig,
    ) -> CoreResult<DebugSessionHandle> {
        self.start_plugin_adapter(request, config, || false)
    }
    fn plugin_dap_ai_provider(
        &self,
    ) -> Option<std::sync::Arc<dyn open_deveco_core::PluginDapAiProvider>> {
        self.plugin_provider_opt()
    }
    fn stop_session(&self, handle: &DebugSessionHandle) -> CoreResult<()> {
        self.stop_group(handle)
    }
    fn set_breakpoints(
        &self,
        session_id: &str,
        file: &Path,
        lines: &[u32],
    ) -> CoreResult<Vec<SourceBreakpoint>> {
        self.set_source_breakpoints(
            session_id,
            file,
            &lines
                .iter()
                .map(|&line| SourceBreakpoint {
                    file: file.into(),
                    line,
                    ..Default::default()
                })
                .collect::<Vec<_>>(),
        )
    }
    fn set_source_breakpoints(
        &self,
        session_id: &str,
        file: &Path,
        points: &[SourceBreakpoint],
    ) -> CoreResult<Vec<SourceBreakpoint>> {
        self.replace_session_points(session_id, file, points)
    }

    fn mute_breakpoints(&self, id: &str, muted: bool) -> CoreResult<()> {
        self.set_muted(id, muted)
    }

    fn force_step_into(&self, id: &str) -> CoreResult<()> {
        self.resume_with(id, |c,thread|{
            c.request("stepIn",serde_json::json!({"threadId":thread,"granularity":"instruction","singleThread":true}))?;
            Ok(())
        }, crate::cdp_bridge::CdpClient::force_step)
    }

    fn set_native_exceptions(&self, id: &str, caught: bool, thrown: bool) -> CoreResult<()> {
        let native = self.session_for(id, Some(true))?;
        {
            let view = native.snapshot.lock().unwrap();
            if view.offline || view.backend != DebugBackendKind::LldbDap {
                return Err(invalid());
            }
        }
        let TransportHandle::Dap(c) = &native.transport else {
            return Err(invalid());
        };
        let modes = (caught, thrown);
        c.request("setExceptionBreakpoints", c.cpp_filters(modes)?)?;
        native.snapshot.lock().unwrap().native_exceptions = modes;
        Ok(())
    }

    fn continue_execution(&self, session_id: &str) -> CoreResult<()> {
        self.resume_with(
            session_id,
            DapClient::continue_thread,
            crate::cdp_bridge::CdpClient::resume,
        )
    }
    fn pause_execution(&self, session_id: &str) -> CoreResult<()> {
        let session = self.get_session(session_id)?;
        let thread_id = session
            .snapshot
            .lock()
            .unwrap()
            .active_thread_id
            .unwrap_or(1);
        match &session.transport {
            TransportHandle::Dap(c) => c.pause_thread(thread_id),
            TransportHandle::ArkCdp(c) => c.pause(),
        }
    }
    fn step_over(&self, session_id: &str) -> CoreResult<()> {
        self.resume_with(
            session_id,
            DapClient::next_step,
            crate::cdp_bridge::CdpClient::step_over,
        )
    }
    fn step_into(&self, session_id: &str) -> CoreResult<()> {
        if self.mixed_step_into(session_id)? {
            return Ok(());
        }
        self.resume_with(
            session_id,
            DapClient::step_in,
            crate::cdp_bridge::CdpClient::step_into,
        )
    }
    fn step_out(&self, session_id: &str) -> CoreResult<()> {
        if self.mixed_step_out(session_id)? {
            return Ok(());
        }
        self.resume_with(
            session_id,
            DapClient::step_out,
            crate::cdp_bridge::CdpClient::step_out,
        )
    }

    fn select_frame(&self, session_id: &str, frame_id: i64) -> CoreResult<()> {
        if self.select_mixed_source(session_id, frame_id)? {
            return Ok(());
        }
        if frame_id < 0 && self.linked_engines(session_id).len() == 2 {
            let view = self.snapshot_for(session_id).ok_or_else(invalid)?;
            if !view.frames.iter().any(|f| f.id == frame_id) {
                return Err(invalid());
            }
            let native = view.backend != DebugBackendKind::LldbDap;
            let peer = self.frame_session(session_id, Some(native))?;
            peer.transport
                .inspector()
                .select(&peer.snapshot, !frame_id)?;
            return self.select_engine(session_id, native);
        }
        let session = self.frame_session(session_id, None)?;
        session
            .transport
            .inspector()
            .select(&session.snapshot, frame_id)
    }

    fn update_source_map(&self, sid: &str, data: &[u8]) -> CoreResult<()> {
        let session = self.session_for(sid, Some(false))?;
        match &session.transport {
            TransportHandle::Dap(c) => c.maps.lock().unwrap().overlay(data)?,
            TransportHandle::ArkCdp(c) => c.maps.lock().unwrap().overlay(data)?,
        }
        let points = session.snapshot.lock().unwrap().breakpoints.clone();
        for (path, group) in crate::manager::group_breakpoints(&points) {
            self.set_source_breakpoints(sid, &path, &group)?;
        }
        Ok(())
    }
    fn set_exception_breakpoints(&self, sid: &str, mode: ExceptionBreakpoints) -> CoreResult<()> {
        let session = self.get_session(sid)?;
        {
            let snapshot = session.snapshot.lock().unwrap();
            if snapshot.exception_mode == mode {
                return Ok(());
            }
            if snapshot.offline || !snapshot.capabilities.supports_exceptions(mode) {
                return Err(open_deveco_core::CoreError::InvalidInput(format!(
                    "Debugger does not support {mode:?} exception breakpoints"
                )));
            }
        }
        match &session.transport {
            TransportHandle::Dap(c) => c.exceptions(mode)?,
            TransportHandle::ArkCdp(c) => c.exceptions(mode)?,
        }
        let mut snapshot = session.snapshot.lock().unwrap();
        if snapshot.capabilities.supports_exceptions(mode) {
            snapshot.exception_mode = mode;
        }
        Ok(())
    }
    fn list_threads(&self, sid: &str) -> CoreResult<Vec<DebugThread>> {
        let session = self.get_session(sid)?;
        let threads = session.transport.inspector().threads_named()?;
        session.snapshot.lock().unwrap().threads = threads.clone();
        Ok(threads)
    }
    fn switch_thread(&self, sid: &str, id: i64) -> CoreResult<()> {
        let session = self.get_session(sid)?;
        match &session.transport {
            TransportHandle::ArkCdp(c) => c.switch(id, &session.snapshot),
            TransportHandle::Dap(c) => {
                if !c.threads_named()?.iter().any(|t| t.id == id) {
                    return Err(invalid());
                }
                if matches!(
                    session.snapshot.lock().unwrap().status,
                    DebugSessionStatus::Paused { .. }
                ) {
                    c.pause(&session.snapshot, id, "thread".into());
                } else {
                    session.snapshot.lock().unwrap().active_thread_id = Some(id);
                }
                Ok(())
            }
        }
    }
    fn expand_variables(&self, sid: &str, parent: i64) -> CoreResult<Vec<DebugVariable>> {
        let session = self.frame_session(sid, None)?;
        let revision = {
            let s = session.snapshot.lock().unwrap();
            if s.selected_frame_id.is_none() || parent <= 0 {
                return Err(invalid());
            }
            s.revision
        };
        let vars = session.transport.inspector().children(parent)?;
        let mut s = session.snapshot.lock().unwrap();
        if revision != s.revision {
            return Err(invalid());
        }
        s.children.insert(parent, vars.clone());
        Ok(vars)
    }
    fn set_variable(&self, sid: &str, parent: i64, name: &str, value: &str) -> CoreResult<()> {
        let session = self.frame_session(sid, None)?;
        let frame = {
            let snap = session.snapshot.lock().unwrap();
            if snap.offline {
                return Err(invalid());
            }
            snap.selected_frame_id.ok_or_else(invalid)?
        };
        let inspector = session.transport.inspector();
        inspector.assign(frame, parent, name, value)?;
        inspector.select(&session.snapshot, frame)
    }
    fn set_watches(&self, sid: &str, expressions: &[String]) -> CoreResult<()> {
        let linked = self.linked_engines(sid);
        if !linked.is_empty() {
            for id in linked {
                self.set_watches(&id, expressions)?;
            }
            return Ok(());
        }
        let session = self.frame_session(sid, None)?;
        let mut values = pending(expressions);
        let (revision, frame) = {
            let mut s = session.snapshot.lock().unwrap();
            s.watches = values.clone();
            (s.revision, s.selected_frame_id.filter(|_| !s.display.mute))
        };
        if let Some(frame) = frame {
            values = session.transport.inspector().watch_values(frame, values);
            let mut s = session.snapshot.lock().unwrap();
            if revision == s.revision && s.watches.iter().map(|w| &w.name).eq(expressions.iter()) {
                s.watches = values;
            }
        }
        Ok(())
    }
    fn hover(&self, sid: &str, frame: i64, expr: &str) -> CoreResult<String> {
        Ok(self.hover_variable(sid, frame, expr)?.value)
    }
    fn hover_variable(&self, sid: &str, frame: i64, expr: &str) -> CoreResult<DebugVariable> {
        let session = self.frame_session(sid, None)?;
        let available = {
            let s = session.snapshot.lock().unwrap();
            s.selected_frame_id == Some(frame) && !s.display.mute
        };
        if !available {
            return Err(invalid());
        }
        session.transport.inspector().inspect(frame, expr, "hover")
    }

    fn evaluate(
        &self,
        session_id: &str,
        frame_id: Option<i64>,
        expression: &str,
    ) -> CoreResult<String> {
        let session = self.frame_session(session_id, None)?;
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
    fn evaluate_variable(
        &self,
        session_id: &str,
        frame_id: Option<i64>,
        expression: &str,
    ) -> CoreResult<DebugVariable> {
        let session = self.frame_session(session_id, None)?;
        let effective_frame = frame_id.or_else(|| {
            session
                .snapshot
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .selected_frame_id
        });
        let Some(frame) = effective_frame else {
            let value = self.evaluate(session_id, None, expression)?;
            return Ok(DebugVariable {
                memory_reference: None,
                name: expression.to_owned(),
                value,
                var_type: None,
                variables_reference: 0,
            });
        };
        let variable = session
            .transport
            .inspector()
            .inspect(frame, expression, "repl")?;
        session
            .snapshot
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .console_lines
            .push(format!("> {expression} => {}", variable.value));
        Ok(variable)
    }

    fn snapshot(&self, session_id: &str) -> Option<DebugSessionSnapshot> {
        self.snapshot_for(session_id)
    }
}

impl DapManager {
    pub(super) fn start_engine(
        &self,
        config: DebugSessionConfig,
    ) -> CoreResult<DebugSessionHandle> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        let session_id = format!("dap-{id}");
        let toolchain = config.toolchain.clone().unwrap_or_default();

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
            return self.start_cdp_session(session_id, port, &config, None);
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

    pub(super) fn stop_engine(&self, handle: &DebugSessionHandle) {
        let removed = self
            .sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&handle.session_id);
        let Some(session) = removed else {
            return;
        };
        match &session.transport {
            TransportHandle::Dap(client) => client.disconnect(),
            TransportHandle::ArkCdp(client) => client.close(),
        }
        let mut snap = session.snapshot.lock().unwrap_or_else(|e| e.into_inner());
        snap.status = DebugSessionStatus::Stopped;
    }
}
impl DapManager {
    pub(crate) fn resume_with(
        &self,
        sid: &str,
        dap: fn(&DapClient, i64) -> CoreResult<()>,
        cdp: fn(&crate::cdp_bridge::CdpClient) -> CoreResult<()>,
    ) -> CoreResult<()> {
        let session = self.execution_session(sid)?;
        let (revision, thread) = {
            let s = session.snapshot.lock().unwrap();
            if s.offline || !matches!(s.status, DebugSessionStatus::Paused { .. }) {
                return Err(invalid());
            }
            (s.revision, s.active_thread_id.ok_or_else(invalid)?)
        };
        match &session.transport {
            TransportHandle::Dap(c) => dap(c, thread)?,
            TransportHandle::ArkCdp(c) => cdp(c)?,
        }
        // DAP doesn't require a continued event for user-requested resumes.
        // Don't erase an early stop from an adapter that responds afterwards.
        let mut snap = session.snapshot.lock().unwrap();
        if snap.revision == revision {
            crate::inspection::clear(&mut snap);
            snap.status = DebugSessionStatus::Running;
        }
        Ok(())
    }
}
