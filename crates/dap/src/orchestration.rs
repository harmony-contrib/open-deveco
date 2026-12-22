//! Tie adapter sessions and device resources to one public debug handle.
mod network;
pub(crate) mod stepping;
mod targets;
use crate::{DapManager, manager::ManagedDebugSession};
pub(super) use network::Recordings;
use open_deveco_core::{
    CoreError, CoreResult, DebugServer, DebugSessionConfig as Config, DebugSessionHandle as Handle,
    DebugSessionSnapshot as Snapshot, DebugSessionStatus as Status, DeviceService,
};
use std::{
    net::TcpListener,
    path::Path,
    sync::{Arc, atomic::Ordering},
};

fn invalid(s: impl ToString) -> CoreError {
    CoreError::InvalidInput(s.to_string())
}
pub(crate) fn native_point(point: &open_deveco_core::SourceBreakpoint) -> bool {
    use open_deveco_core::BreakpointTarget::*;
    match point.target {
        Source => native_file(&point.file),
        ArkSymbol { .. } => false,
        CppSymbol { .. } | Instruction { .. } => true,
    }
}

pub(super) fn native_file(path: &Path) -> bool {
    !matches!(
        path.extension()
            .and_then(|s| s.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref(),
        Some("ets" | "ts" | "js" | "mjs" | "cjs" | "jsx" | "tsx")
    )
}
// A running application needs an explicit debug-mode request. Only undo
// requests made here, never a debugger launch or a caller-owned session.
struct ArkAttach {
    device: Arc<dyn DeviceService>,
    id: String,
    bundle: String,
}
impl ArkAttach {
    fn command(device: &dyn DeviceService, id: &str, bundle: &str, verb: &str) -> CoreResult<()> {
        let out = device.exec_shell(id, &["aa", verb, "-b", bundle])?;
        if !out
            .split(|c: char| !c.is_ascii_alphabetic())
            .any(|s| s.eq_ignore_ascii_case("success") || s.eq_ignore_ascii_case("successfully"))
        {
            return Err(CoreError::ProcessFailed(format!("aa {verb}: {out}")));
        }
        Ok(())
    }
}
impl Drop for ArkAttach {
    fn drop(&mut self) {
        if let Err(e) = Self::command(&*self.device, &self.id, &self.bundle, "detach") {
            log::warn!("Failed to detach Ark runtime: {e}")
        }
    }
}
struct Forward {
    device: Arc<dyn DeviceService>,
    id: String,
    local: String,
    remote: String,
}
impl Drop for Forward {
    fn drop(&mut self) {
        if let Err(e) = self
            .device
            .remove_port_forward(&self.id, &self.local, &self.remote)
        {
            log::warn!("Failed to release {} -> {}: {e}", self.local, self.remote)
        }
    }
}

/// Some ArkTS adapters expose stackTrace for a thread stopped externally
/// by LLDB without sending a second stopped event. Never pause the runtime
/// or publish a synthetic stop into its live event stream.
struct CallerStack {
    key: (u64, u64, i64),
    session: Arc<ManagedDebugSession>,
}
impl CallerStack {
    fn load(
        key: (u64, u64, i64),
        client: &Arc<crate::dap_client::DapClient>,
        ark: &Snapshot,
    ) -> Self {
        use crate::manager::TransportHandle;
        let client = Arc::clone(client);
        let snapshot = Arc::new(std::sync::Mutex::new(ark.clone()));
        let session = Arc::new(ManagedDebugSession {
            transport: TransportHandle::Dap(Arc::clone(&client)),
            snapshot: Arc::clone(&snapshot),
        });
        let thread_id = key.2;
        std::thread::spawn(move || {
            let mut frames = match client.stack_trace(thread_id) {
                Ok(frames) if frames.is_empty() => return,
                Ok(frames) => frames,
                Err(error) => {
                    log::debug!("No ArkTS callers available on thread {thread_id}: {error}");
                    return;
                }
            };
            for f in &mut frames {
                f.origin = open_deveco_core::FrameOrigin::ArkTs;
            }
            let mut view = snapshot.lock().unwrap();
            crate::inspection::clear(&mut view);
            view.frames = frames;
            view.active_thread_id = Some(thread_id);
            view.status = Status::Paused {
                thread_id,
                reason: "native".into(),
            };
        });
        Self { key, session }
    }
    fn ready(&self) -> bool {
        matches!(
            self.session.snapshot.lock().unwrap().status,
            Status::Paused { .. }
        )
    }
}

#[derive(Default)]
pub(super) struct Group {
    targets: Option<targets::Targets>,
    callers: Option<CallerStack>,
    ark: Option<Handle>,
    native: Option<Handle>,
    active_native: bool,
    paused: [bool; 2],
    revision: u64,
    main_thread: Option<i64>,
    previous: Option<(bool, u64, u64)>,
    previous_logs: [Vec<String>; 2],
    console: Vec<String>,
    forwards: Vec<Forward>,
    server: Option<Box<dyn DebugServer>>,
    attach: Option<ArkAttach>,
}
impl Group {
    fn attach_ark(
        &mut self,
        device: &Arc<dyn DeviceService>,
        id: &str,
        bundle: String,
    ) -> CoreResult<()> {
        if bundle.is_empty()
            || bundle.starts_with('-')
            || !bundle
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        {
            return Err(invalid("Invalid bundle name"));
        }
        ArkAttach::command(&**device, id, &bundle, "attach")?;
        self.attach = Some(ArkAttach {
            device: device.clone(),
            id: id.to_string(),
            bundle,
        });
        Ok(())
    }
    fn forward(
        &mut self,
        device: &Arc<dyn DeviceService>,
        id: &str,
        remote: String,
    ) -> CoreResult<u16> {
        let port = TcpListener::bind(("127.0.0.1", 0))
            .and_then(|l| l.local_addr())
            .map_err(|e| CoreError::ProcessFailed(e.to_string()))?
            .port();
        let local = format!("tcp:{port}");
        device.port_forward(id, &local, &remote)?;
        self.forwards.push(Forward {
            device: device.clone(),
            id: id.into(),
            local,
            remote,
        });
        Ok(port)
    }
    fn engine(&self, native: bool) -> Option<&Handle> {
        if native {
            self.native.as_ref()
        } else {
            self.ark.as_ref()
        }
    }
    fn active(&self) -> &Handle {
        self.engine(self.active_native)
            .expect("published group has an active engine")
    }
    fn dual(&self) -> bool {
        self.ark.is_some() && self.native.is_some()
    }

    fn native_callers(
        &mut self,
        session: &ManagedDebugSession,
        ark: &mut Snapshot,
        native: &Snapshot,
    ) {
        use open_deveco_core::{DebugBackendKind, FrameOrigin};
        if let Status::Paused { thread_id, .. } = native.status
            && native.selected_frame_id.is_some()
            && !native.frames.iter().any(|f| f.origin == FrameOrigin::ArkTs)
            && ark.backend == DebugBackendKind::ArktsDap
            && ark.status == Status::Running
            && let crate::manager::TransportHandle::Dap(client) = &session.transport
        {
            let key = (native.revision, ark.revision, thread_id);
            if self.callers.as_ref().is_none_or(|c| c.key != key) {
                self.callers = Some(CallerStack::load(key, client, ark));
            }
            if let Some(callers) = &self.callers
                && callers.ready()
            {
                let mut sample = callers.session.snapshot.lock().unwrap();
                sample.breakpoints.clone_from(&ark.breakpoints);
                sample.exception_mode = ark.exception_mode;
                sample.capabilities.clone_from(&ark.capabilities);
                // A sampled caller is not a live stop in this adapter.
                sample.capabilities.supports_data_breakpoints = false;
                sample.capabilities.supports_step_in_targets = false;
                *ark = sample.clone();
            }
        } else if self.callers.take().is_some() && ark.status == Status::Running {
            self.active_native = true;
        }
    }
    fn merge(&mut self, id: &str, ark: Snapshot, native: Snapshot) -> Snapshot {
        let paused = [
            matches!(ark.status, Status::Paused { .. }),
            matches!(native.status, Status::Paused { .. }),
        ];
        if matches!(native.status, Status::Error(_) | Status::Stopped) {
            self.active_native = true;
        } else if matches!(ark.status, Status::Error(_) | Status::Stopped) {
            self.active_native = false;
        } else if paused[1] && !self.paused[1] {
            self.active_native = true
        } else if paused[0] && !self.paused[0] && self.callers.is_none() {
            self.active_native = false
        }
        self.paused = paused;
        // Both transports buffer their last 1000 lines. Keep one console when
        // the selected engine changes, even if a child has rotated its buffer.
        for (prev, lines) in self
            .previous_logs
            .iter_mut()
            .zip([&ark.console_lines, &native.console_lines])
        {
            if prev == lines {
                continue;
            }
            let overlap = (1..=prev.len().min(lines.len()))
                .rev()
                .find(|&n| prev.ends_with(&lines[..n]))
                .unwrap_or(0);
            self.console.extend_from_slice(&lines[overlap..]);
            prev.clone_from(lines);
        }
        self.console
            .drain(..self.console.len().saturating_sub(1000));
        // CDP's main execution context uses a logical id, while LLDB uses
        // the OS thread id. Worker contexts are not safely interchangeable.
        let same_thread = match (&ark.status, &native.status) {
            (Status::Paused { thread_id: a, .. }, Status::Paused { thread_id: n, .. }) => {
                if ark.backend == open_deveco_core::DebugBackendKind::ArkCdp {
                    *a == 1 && self.main_thread == Some(*n)
                } else {
                    a == n
                }
            }
            _ => false,
        };
        let (mut view, mut peer) = if self.active_native {
            (native, ark)
        } else {
            (ark, native)
        };
        view.session_id = id.to_owned();
        view.console_lines.clone_from(&self.console);
        view.peer_status = Some(peer.status);
        view.breakpoints.extend(peer.breakpoints);
        view.consumed_breakpoints.extend(peer.consumed_breakpoints);
        if !self.active_native {
            view.native_exceptions = peer.native_exceptions;
        }
        // Variable references and frame ids are private to each engine.
        if same_thread && view.frames.iter().chain(&peer.frames).all(|f| f.id >= 0) {
            // DAP frame ids are non-negative. Keep active ids stable for
            // evaluate/hover and reserve negative ids for the other engine.
            for f in &mut peer.frames {
                f.id = !f.id;
            }
            if self.active_native {
                view.frames.extend(peer.frames);
            } else {
                peer.frames.append(&mut view.frames);
                view.frames = peer.frames;
            }
        }
        let key = (self.active_native, view.revision, peer.revision);
        if self.previous != Some(key) {
            self.previous = Some(key);
            self.revision += 1
        }
        view.revision = self.revision;
        view
    }
    fn stop(mut self, manager: &DapManager) -> CoreResult<()> {
        let target_result = self
            .targets
            .take()
            .map(|targets| targets.stop())
            .transpose();
        for engine in [self.ark.take(), self.native.take()].into_iter().flatten() {
            manager.stop_engine(&engine);
        }
        if let Some(mut server) = self.server.take() {
            server.stop()?;
        }
        target_result.map(|_| ())
    }
}

impl DapManager {
    pub fn with_device(device: Arc<dyn DeviceService>) -> Self {
        Self {
            device: Some(device),
            ..Self::default()
        }
    }
    /// Release managed device sessions before the host shuts down its devices.
    /// Wait for any in-flight setup or teardown and reject further device starts.
    pub fn shutdown_device_sessions(&self) {
        let mut shutting_down = self.shutting_down.lock().unwrap();
        *shutting_down = true;
        self.recordings.close();
        let groups = std::mem::take(&mut *self.groups.lock().unwrap());
        for (id, group) in groups {
            if let Err(e) = group.stop(self) {
                log::warn!("Failed to release debug session {id}: {e}");
            }
        }
    }

    pub(super) fn start_device(&self, config: Config) -> CoreResult<Handle> {
        let shutting_down = self.shutting_down.lock().unwrap();
        if *shutting_down {
            return Err(invalid("Device debugger is shutting down"));
        }
        let device = self
            .device
            .as_ref()
            .ok_or_else(|| invalid("Device service required for managed debugging"))?;
        let id = &config.device_id;
        let pid = config
            .pid
            .filter(|&pid| pid > 1)
            .ok_or_else(|| invalid("No running target process"))?;
        if id.is_empty() {
            return Err(invalid("No device selected"));
        }
        if !config.enable_native_lldb || config.dual_mode {
            self.ensure_free(id, pid)?;
            if self.groups.lock().unwrap().values().any(|group| {
                group
                    .targets
                    .as_ref()
                    .is_some_and(|t| t.matches(id, &config.bundle_name))
            }) {
                return Err(invalid(
                    "An Ark debugger is already attached to this application",
                ));
            }
        }
        let mut group = Group {
            main_thread: Some(i64::from(pid)),
            active_native: config.enable_native_lldb && !config.dual_mode,
            ..Default::default()
        };
        let start = (|| -> CoreResult<()> {
            if config.enable_native_lldb || config.dual_mode {
                let tc = config
                    .toolchain
                    .as_ref()
                    .ok_or_else(|| invalid("Missing NDK settings"))?;
                if crate::dap_client::resolve_dap_adapter(tc, true).is_none() {
                    return Err(invalid("Missing LLDB adapter"));
                }
                let arch = device.exec_shell(id, &["uname", "-m"])?;
                let server = crate::native::server(tc, &arch)?;
                let port = config.lldb_remote_port.unwrap_or(1234);
                group.server = Some(device.start_app_lldb_server(
                    id,
                    &config.bundle_name,
                    &server,
                    pid,
                    port,
                )?);
                let mut child = config.clone();
                child.local_debug_port = Some(group.forward(device, id, format!("tcp:{port}"))?);
                child.enable_native_lldb = true;
                child.dual_mode = false;
                child.initial_breakpoints.retain(native_point);
                group.native = Some(self.start_engine(child)?);
            }
            if !config.enable_native_lldb || config.dual_mode {
                if config.ability_name.is_none() {
                    group.attach_ark(device, id, config.bundle_name.clone())?;
                }
                let monitor = targets::monitor(device, &config, pid)?;
                let mut child = config.clone();
                child.enable_native_lldb = false;
                child.dual_mode = false;
                child.local_debug_port =
                    Some(group.forward(device, id, format!("ark:{pid}@Debugger"))?);
                child.initial_breakpoints.retain(|p| !native_point(p));
                group.ark = Some(self.start_engine(child.clone())?);
                group.targets = Some(targets::Targets::start(
                    self,
                    monitor,
                    child,
                    group.ark.as_ref().unwrap(),
                )?);
            }
            if group.dual() {
                stepping::bind(self, &group, &config)?;
            }
            Ok(())
        })();
        if let Err(e) = start {
            if let Err(cleanup) = group.stop(self) {
                log::warn!("Debugger rollback failed: {cleanup}")
            }
            return Err(e);
        }
        let session_id = format!("debug-{}", self.next_id.fetch_add(1, Ordering::Relaxed) + 1);
        self.groups
            .lock()
            .unwrap()
            .insert(session_id.clone(), group);
        Ok(Handle { session_id })
    }
    pub(super) fn stop_group(&self, handle: &Handle) -> CoreResult<()> {
        let _lifecycle = self.shutting_down.lock().unwrap();
        if self.close_ark_target(&handle.session_id) {
            return Ok(());
        }
        let group = self.groups.lock().unwrap().remove(&handle.session_id);
        if let Some(group) = group {
            group.stop(self)
        } else {
            self.stop_engine(handle);
            Ok(())
        }
    }
    pub(super) fn select_engine(&self, id: &str, native: bool) -> CoreResult<()> {
        let mut groups = self.groups.lock().unwrap();
        let group = groups
            .get_mut(id)
            .filter(|g| g.dual())
            .ok_or_else(|| invalid("Not a dual session"))?;
        group.active_native = native;
        Ok(())
    }
    pub(super) fn session_for(
        &self,
        id: &str,
        engine: Option<bool>,
    ) -> CoreResult<Arc<ManagedDebugSession>> {
        let groups = self.groups.lock().unwrap();
        let key = if let Some(g) = groups.get(id) {
            let handle = match engine {
                Some(native) => g
                    .engine(native)
                    .ok_or_else(|| invalid("Debugger not active for this language"))?,
                None => g.active(),
            };
            &handle.session_id
        } else {
            id
        };
        self.sessions
            .lock()
            .unwrap()
            .get(key)
            .cloned()
            .ok_or_else(|| invalid(format!("Unknown debug session: {id}")))
    }
    pub(super) fn frame_session(
        &self,
        sid: &str,
        engine: Option<bool>,
    ) -> CoreResult<Arc<ManagedDebugSession>> {
        if engine.is_none() && self.mixed_source_selected(sid) {
            return Err(invalid("Sampled Ark caller is read-only"));
        }
        if let Some(group) = self.groups.lock().unwrap().get(sid)
            && !engine.unwrap_or(group.active_native)
            && let Some(callers) = &group.callers
            && callers.ready()
        {
            return Ok(Arc::clone(&callers.session));
        }
        self.session_for(sid, engine)
    }
    pub(super) fn execution_session(&self, sid: &str) -> CoreResult<Arc<ManagedDebugSession>> {
        // LLDB owns the stop even while inspecting a sampled ArkTS caller.
        let native_stop = self
            .groups
            .lock()
            .unwrap()
            .get(sid)
            .is_some_and(|g| g.callers.as_ref().is_some_and(CallerStack::ready));
        self.session_for(sid, native_stop.then_some(true))
    }
    pub(super) fn breakpoint_session(
        &self,
        id: &str,
        file: &Path,
    ) -> CoreResult<Option<Arc<ManagedDebugSession>>> {
        let native = native_file(file);
        if self
            .groups
            .lock()
            .unwrap()
            .get(id)
            .is_some_and(|g| g.engine(native).is_none())
        {
            return Ok(None);
        }
        self.session_for(id, Some(native)).map(Some)
    }
    pub(super) fn linked_engines(&self, id: &str) -> Vec<String> {
        let groups = self.groups.lock().unwrap();
        let Some(g) = groups.get(id) else {
            return Vec::new();
        };
        [g.ark.as_ref(), g.native.as_ref()]
            .into_iter()
            .flatten()
            .map(|h| h.session_id.clone())
            .collect()
    }
    pub(super) fn snapshot_for(&self, id: &str) -> Option<Snapshot> {
        let snapshot = |session: &ManagedDebugSession| {
            let mut view = session.snapshot.lock().unwrap().clone();
            if let crate::manager::TransportHandle::ArkCdp(client) = &session.transport {
                view.capabilities.supports_step_in_targets = view
                    .selected_frame_id
                    .is_some_and(|frame| client.can_query_calls(frame));
            }
            view
        };
        let read = |key: &str| {
            let session = self.sessions.lock().unwrap().get(key).cloned()?;
            Some(snapshot(&session))
        };
        let mut groups = self.groups.lock().unwrap();
        let Some(g) = groups.get_mut(id) else {
            return read(id);
        };
        if let (Some(a), Some(n)) = (&g.ark, &g.native) {
            let session = self.sessions.lock().unwrap().get(&a.session_id).cloned()?;
            let mut ark = snapshot(&session);
            let native = read(&n.session_id)?;
            g.native_callers(&session, &mut ark, &native);
            let mut view = g.merge(id, ark, native);
            stepping::append_callers(&session, g.main_thread, &mut view);
            return Some(view);
        }
        let mut view = read(&g.active().session_id)?;
        view.session_id = id.into();
        Some(view)
    }
}

struct ArkRecording {
    client: Arc<crate::cdp_bridge::CdpClient>,
    kind: open_deveco_core::ProfileSampleKind,
    _resources: network::Reservation,
    recording: bool,
}
impl ArkRecording {
    fn stop(&self) -> CoreResult<String> {
        use open_deveco_core::ProfileSampleKind as Kind;
        match self.kind {
            Kind::Heap => self.client.take_heap_snapshot(),
            Kind::Allocation => self.client.stop_allocations(),
            _ => self.client.stop_cpu(),
        }
    }
}
impl Drop for ArkRecording {
    fn drop(&mut self) {
        if self.recording
            && let Err(e) = self.stop()
        {
            log::warn!("Cannot discard Ark profile: {e}");
        }
    }
}
impl open_deveco_core::ProfileRecorder for ArkRecording {
    fn finish(mut self: Box<Self>) -> CoreResult<String> {
        self.recording = false;
        self.stop()
    }
}
impl DapManager {
    fn profile_port(&self, id: &str, pid: u32) -> CoreResult<String> {
        self.ensure_free(id, pid)?;
        let remote = format!("ark:{pid}@Debugger");
        if self.groups.lock().unwrap().values().any(|g| {
            g.forwards.iter().any(|f| f.id == id && f.remote == remote)
                || g.targets.as_ref().is_some_and(|t| t.contains(id, pid))
        }) {
            return Err(invalid(
                "Stop ArkTS debugging before profiling this process",
            ));
        }
        Ok(remote)
    }
    pub(super) fn ark_recording(
        &self,
        target: &open_deveco_core::ProfileTarget,
    ) -> CoreResult<Box<dyn open_deveco_core::ProfileRecorder>> {
        use open_deveco_core::ProfileSampleKind;
        let heap = match target.kind {
            ProfileSampleKind::Cpu | ProfileSampleKind::Allocation => false,
            ProfileSampleKind::Heap => true,
            _ => return Err(invalid("Expected ArkTS CPU or heap profile")),
        };
        let shutdown = self.shutting_down.lock().unwrap();
        if *shutdown {
            return Err(invalid("Device debugger is shutting down"));
        }
        let device = self
            .device
            .as_ref()
            .ok_or_else(|| invalid("Device service required"))?;
        let id = &target.device_id;
        let pid = target
            .pid
            .filter(|pid| *pid > 1)
            .ok_or_else(|| invalid("No running target process"))?;
        let remote = self.profile_port(id, pid)?;
        let mut resources = Group::default();
        resources.attach_ark(device, id, target.bundle_name.clone())?;
        let port = resources.forward(device, id, remote)?;
        let (client, _) = crate::cdp_bridge::CdpClient::connect(port)?;
        if target.kind == ProfileSampleKind::Allocation {
            client.start_allocations()?;
        } else if !heap {
            client.start_cpu()?;
        }
        let reservation = self
            .recordings
            .bind(id, pid, client.clone(), resources, false);
        Ok(Box::new(ArkRecording {
            client,
            kind: target.kind,
            _resources: reservation,
            recording: !heap,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_deveco_core::{DebugBackendKind, SourceBreakpoint};
    #[test]
    fn dual_tracks_new_stops_without_overriding_a_manual_switch() {
        let mut group = Group::default();
        let mut ark = Snapshot {
            console_lines: vec!["ark".into()],
            status: Status::Running,
            breakpoints: vec![SourceBreakpoint {
                file: "main.ets".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let native = Snapshot {
            console_lines: vec!["native".into()],
            backend: DebugBackendKind::LldbDap,
            status: Status::Paused {
                thread_id: 7,
                reason: "breakpoint".into(),
            },
            breakpoints: vec![SourceBreakpoint {
                file: "lib.rs".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let first = group.merge("pair", ark.clone(), native.clone());
        assert_eq!(first.backend, DebugBackendKind::LldbDap);
        assert_eq!(first.breakpoints.len(), 2);
        group.active_native = false;
        ark.console_lines.push("next".into());
        let second = group.merge("pair", ark.clone(), native.clone());
        assert_eq!(second.backend, DebugBackendKind::ArktsDap);
        assert!(second.revision > first.revision);
        assert_eq!(second.console_lines, ["ark", "native", "next"]);
        group.active_native = true;
        ark.status = native.status.clone();
        assert_eq!(
            group.merge("pair", ark, native).backend,
            DebugBackendKind::ArktsDap
        );
        for name in ["api.c", "napi_init.cpp", "lib.rs", "entry.cj"] {
            assert!(native_file(Path::new(name)))
        }
        assert!(!native_file(Path::new("index.ets")));
    }
}

#[cfg(test)]
mod mixed_stack {
    use super::*;
    use open_deveco_core::{DebugBackendKind as Backend, DebugStackFrame, FrameOrigin};
    fn stopped(native: bool, thread_id: i64) -> Snapshot {
        Snapshot {
            backend: if native {
                Backend::LldbDap
            } else {
                Backend::ArktsDap
            },
            status: Status::Paused {
                thread_id,
                reason: "breakpoint".into(),
            },
            frames: vec![DebugStackFrame {
                module: None,
                can_restart: false,
                origin: if native {
                    FrameOrigin::Native
                } else {
                    FrameOrigin::ArkTs
                },
                instruction_pointer: None,
                id: 0,
                name: "function".into(),
                file: None,
                line: 1,
                column: 1,
            }],
            ..Default::default()
        }
    }
    #[test]
    fn merged_frames_are_native_first_only_on_the_same_thread() {
        let mut group = Group::default();
        let view = group.merge("dual", stopped(false, 12), stopped(true, 12));
        assert_eq!(
            view.frames
                .iter()
                .map(|f| (f.origin, f.id))
                .collect::<Vec<_>>(),
            [(FrameOrigin::Native, 0), (FrameOrigin::ArkTs, -1)]
        );
        group.active_native = false;
        let view = group.merge("dual", stopped(false, 12), stopped(true, 12));
        assert_eq!(view.frames[1].id, 0);
        assert_eq!(view.frames[0].id, -1);
        assert_eq!(
            group
                .merge("dual", stopped(false, 14), stopped(true, 12))
                .frames
                .len(),
            1
        );
        let mut ark = stopped(false, 1);
        ark.backend = Backend::ArkCdp;
        group.main_thread = Some(12);
        assert_eq!(group.merge("dual", ark, stopped(true, 12)).frames.len(), 2);
    }

    #[test]
    fn native_stop_queries_ark_callers_and_routes_inspection_to_their_adapter() {
        use crate::dap_client::{read_dap_frame, write_dap_frame};
        use open_deveco_core::DapService;
        use serde_json::json;
        use std::{
            io::BufReader,
            thread,
            time::{Duration, Instant},
        };
        fn adapter(native: bool) -> (String, thread::JoinHandle<()>) {
            let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let address = listener.local_addr().unwrap().to_string();
            let task = thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut continued = false;
                while let Some(req) = read_dap_frame(&mut reader).unwrap() {
                    let cmd = req["command"].as_str().unwrap();
                    let reply = match cmd {
                        "initialize" | "disconnect" => json!({}),
                        "attach" => {
                            if native {
                                let event = json!({"type":"event","event":"stopped","body":{"threadId":17,"reason":"breakpoint"}});
                                write_dap_frame(&mut stream, &event).unwrap();
                            }
                            json!({})
                        }
                        "threads" => json!({"threads":[{"id":17,"name":"main"}]}),
                        "stackTrace" => {
                            assert_eq!(req["arguments"]["threadId"], 17);
                            let file = if native { "bridge.cpp" } else { "Page.ets" };
                            json!({"stackFrames":[{"id":8,"name":"call","instructionPointerReference":"0x1000","source":{"path":file},"line":2,"column":1}]})
                        }
                        "scopes" => {
                            assert_eq!(req["arguments"]["frameId"], 8);
                            json!({"scopes":[{"name":"Local","variablesReference":3}]})
                        }
                        "variables" => {
                            let value = if native { "native" } else { "ark" };
                            json!({"variables":[{"name":"lang","value":value,"variablesReference":0}]})
                        }
                        "continue" => {
                            assert!(native);
                            continued = true;
                            json!({})
                        }
                        _ => panic!("Unexpected command {cmd}"),
                    };
                    let response = json!({"type":"response","success":true,"request_seq":req["seq"],"command":cmd,"body":reply});
                    write_dap_frame(&mut stream, &response).unwrap();
                    if cmd == "disconnect" {
                        break;
                    }
                }
                assert_eq!(continued, native);
            });
            (address, task)
        }
        let (a, at) = adapter(false);
        let (n, nt) = adapter(true);
        let dap = DapManager::new();
        let ark = dap.connect_dap_tcp(&a, Config::default()).unwrap();
        let native = dap
            .connect_dap_tcp(
                &n,
                Config {
                    pid: Some(17),
                    enable_native_lldb: true,
                    ..Default::default()
                },
            )
            .unwrap();
        let id = "mixed";
        dap.groups.lock().unwrap().insert(
            id.to_owned(),
            Group {
                ark: Some(ark),
                native: Some(native),
                ..Default::default()
            },
        );
        let deadline = Instant::now() + Duration::from_secs(3);
        let view = loop {
            let view = dap.snapshot(id).unwrap();
            if view.frames.len() == 2 {
                break view;
            }
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(10));
        };
        assert_eq!(view.backend, Backend::LldbDap);
        assert_eq!(view.variables[0].value, "native");
        assert_eq!(view.frames[1].origin, FrameOrigin::ArkTs);
        dap.select_frame(id, view.frames[1].id).unwrap();
        let view = dap.snapshot(id).unwrap();
        assert_eq!(view.backend, Backend::ArktsDap);
        assert_eq!(view.variables[0].value, "ark");
        dap.continue_execution(id).unwrap();
        assert!(dap.snapshot(id).unwrap().frames.is_empty());
        dap.stop_session(&Handle {
            session_id: id.into(),
        })
        .unwrap();
        at.join().unwrap();
        nt.join().unwrap();
    }
}
