//! Tie adapter sessions and device resources to one public debug handle.
use crate::{DapManager, manager::ManagedDebugSession};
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
fn native_file(path: &Path) -> bool {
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

#[derive(Default)]
pub(super) struct Group {
    ark: Option<Handle>,
    native: Option<Handle>,
    active_native: bool,
    paused: [bool; 2],
    revision: u64,
    previous: Option<(bool, u64)>,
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
        } else if paused[0] && !self.paused[0] {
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
        let (mut view, peer) = if self.active_native {
            (native, ark)
        } else {
            (ark, native)
        };
        view.session_id = id.to_owned();
        view.console_lines.clone_from(&self.console);
        view.peer_status = Some(peer.status);
        view.breakpoints.extend(peer.breakpoints);
        // Variable references and frame ids are private to each engine.
        let key = (self.active_native, view.revision);
        if self.previous != Some(key) {
            self.previous = Some(key);
            self.revision += 1
        }
        view.revision = self.revision;
        view
    }
    fn stop(mut self, manager: &DapManager) -> CoreResult<()> {
        for engine in [self.ark.take(), self.native.take()].into_iter().flatten() {
            manager.stop_engine(&engine);
        }
        if let Some(mut server) = self.server.take() {
            server.stop()?;
        }
        Ok(())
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
        let mut group = Group {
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
                group.server = Some(device.start_lldb_server(id, &server, pid, port)?);
                let mut child = config.clone();
                child.local_debug_port = Some(group.forward(device, id, format!("tcp:{port}"))?);
                child.enable_native_lldb = true;
                child.dual_mode = false;
                child.exceptions = Default::default();
                child.initial_breakpoints.retain(|b| native_file(&b.file));
                group.native = Some(self.start_engine(child)?);
            }
            if !config.enable_native_lldb || config.dual_mode {
                if config.ability_name.is_none() {
                    group.attach_ark(device, id, config.bundle_name.clone())?;
                }
                let mut child = config.clone();
                child.enable_native_lldb = false;
                child.dual_mode = false;
                child.local_debug_port =
                    Some(group.forward(device, id, format!("ark:{pid}@Debugger"))?);
                child.initial_breakpoints.retain(|b| !native_file(&b.file));
                group.ark = Some(self.start_engine(child)?);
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
        let read = |key: &str| {
            let session = self.sessions.lock().unwrap().get(key).cloned()?;
            Some(session.snapshot.lock().unwrap().clone())
        };
        let mut groups = self.groups.lock().unwrap();
        let Some(g) = groups.get_mut(id) else {
            return read(id);
        };
        if let (Some(a), Some(n)) = (&g.ark, &g.native) {
            let (ark, native) = (read(&a.session_id)?, read(&n.session_id)?);
            return Some(g.merge(id, ark, native));
        }
        let mut view = read(&g.active().session_id)?;
        view.session_id = id.into();
        Some(view)
    }
}

struct ArkRecording {
    client: Arc<crate::cdp_bridge::CdpClient>,
    heap: bool,
    _resources: Group,
    recording: bool,
}
impl Drop for ArkRecording {
    fn drop(&mut self) {
        if self.recording
            && let Err(e) = self.client.stop_cpu()
        {
            log::warn!("Cannot discard CPU profile: {e}");
        }
        self.client.close();
    }
}
impl open_deveco_core::ProfileRecorder for ArkRecording {
    fn finish(mut self: Box<Self>) -> CoreResult<String> {
        self.recording = false;
        if self.heap {
            self.client.take_heap_snapshot()
        } else {
            self.client.stop_cpu()
        }
    }
}
impl DapManager {
    pub(super) fn ark_recording(
        &self,
        target: &open_deveco_core::ProfileTarget,
    ) -> CoreResult<Box<dyn open_deveco_core::ProfileRecorder>> {
        use open_deveco_core::ProfileSampleKind;
        let heap = match target.kind {
            ProfileSampleKind::Cpu => false,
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
        let remote = format!("ark:{pid}@Debugger");
        if self
            .groups
            .lock()
            .unwrap()
            .values()
            .any(|g| g.forwards.iter().any(|f| &f.id == id && f.remote == remote))
        {
            return Err(invalid(
                "Stop ArkTS debugging before profiling this process",
            ));
        }
        let mut resources = Group::default();
        resources.attach_ark(device, id, target.bundle_name.clone())?;
        let port = resources.forward(device, id, remote)?;
        let (client, _) = crate::cdp_bridge::CdpClient::connect(port)?;
        if !heap {
            client.start_cpu()?;
        }
        Ok(Box::new(ArkRecording {
            client,
            heap,
            _resources: resources,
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
