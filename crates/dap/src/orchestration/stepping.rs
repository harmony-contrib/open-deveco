//! Dual stepping uses only Ark's advertised mixed-debug extensions. A mixed
//! stack is a read-only source sample. It is never a live pause in the VM.
use super::{Config, DapManager, Group, ManagedDebugSession, Snapshot, Status, invalid};
use crate::{
    cdp_bridge::CdpClient, dap_client::DapClient, manager::TransportHandle,
    native_inspection::address,
};
use open_deveco_core::{
    BreakpointTarget, CoreError, CoreResult, DebugBackendKind, DebugStackFrame, FrameOrigin,
    SourceBreakpoint,
};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock, Weak,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

type Range = (u64, u64);
const TIMEOUT: Duration = Duration::from_millis(1500);
const STEP_TIMEOUT: Duration = Duration::from_secs(10);

fn dap(c: &DapClient, method: &str, args: Value) -> CoreResult<Value> {
    c.begin(method, args)?
        .response
        .recv_timeout(TIMEOUT)
        .map_err(|_| CoreError::ProcessFailed(format!("Mixed debug: {method} timed out")))?
}

fn cdp(c: &CdpClient, method: &str, args: Value) -> CoreResult<Value> {
    let (id, response) = c.dispatch(1, method, args)?;
    response.recv_timeout(TIMEOUT).map_err(|_| {
        c.discard(id);
        CoreError::ProcessFailed(format!("Mixed debug: {method} timed out"))
    })?
}

fn ranges(reply: &Value, bundle: &str, root: Option<&Path>) -> Vec<Range> {
    let installed = Path::new("/data/app/el1/bundle/public").join(bundle);
    reply["modules"]
        .as_array()
        .into_iter()
        .flatten()
        .take(1024)
        .filter_map(|module| {
            let path = Path::new(module["path"].as_str()?);
            if path.extension()? != "so"
                || path
                    .components()
                    .any(|part| matches!(part, std::path::Component::ParentDir))
                || !(path.starts_with("/data/storage/el1/bundle")
                    || path.starts_with(&installed)
                    || root.is_some_and(|p| {
                        p.is_absolute() && p.parent().is_some() && path.starts_with(p)
                    }))
            {
                return None;
            }
            let mut pair = module["addressRange"]
                .as_str()?
                .split(['[', ']', '(', ')', ' ', ',', '-'])
                .filter(|s| !s.is_empty());
            let start = address(pair.next()?).ok()?;
            let end = address(pair.next()?).ok()?;
            if pair.next().is_some() || start == 0 || start >= end || end > 1 << 53 {
                return None;
            }
            Some((start, end))
        })
        .collect()
}

fn owned(ranges: &[Range], pc: u64) -> bool {
    ranges.iter().any(|&(lo, hi)| (lo..hi).contains(&pc))
}

fn symbols(snapshot: &Snapshot) -> Vec<SourceBreakpoint> {
    if snapshot.breakpoints_muted {
        return Vec::new();
    }
    snapshot
        .breakpoints
        .iter()
        .filter(|p| {
            matches!(
                p.target,
                BreakpointTarget::CppSymbol { .. } | BreakpointTarget::Instruction { .. }
            ) && !snapshot
                .consumed_breakpoints
                .iter()
                .any(|old| old.same_location(p))
        })
        .cloned()
        .collect()
}

fn points(c: &DapClient, items: &[SourceBreakpoint]) -> CoreResult<Vec<SourceBreakpoint>> {
    c.replace_points(Path::new(""), items, |method, args| dap(c, method, args))
}

fn clear_entry(c: &DapClient, snapshot: &Mutex<Snapshot>, ticket: u64) {
    if ticket == 0 {
        return;
    }
    let _guard = c.symbols_lock.lock().unwrap();
    if c.mixed_entry.load(Ordering::Acquire) != ticket {
        return;
    }
    let users = symbols(&snapshot.lock().unwrap());
    match points(c, &users) {
        Ok(_) => c.mixed_entry.store(0, Ordering::Release),
        Err(e) => snapshot.lock().unwrap().console_lines.push(format!(
            "[dual] Cannot restore instruction breakpoints: {e}"
        )),
    }
}

pub(crate) fn restore(c: &DapClient, snapshot: &Mutex<Snapshot>) {
    clear_entry(c, snapshot, c.mixed_entry.load(Ordering::Acquire));
}

fn arm(native: &Arc<ManagedDebugSession>, pc: u64) -> CoreResult<bool> {
    let TransportHandle::Dap(c) = &native.transport else {
        return Ok(false);
    };
    let Ok(lock) = c.symbols_lock.try_lock() else {
        return Ok(false);
    };
    if c.mixed_entry.load(Ordering::Acquire) != 0 || c.cursor.lock().unwrap().is_some() {
        return Ok(false);
    }
    let mut users = {
        let view = native.snapshot.lock().unwrap();
        if !view.capabilities.supports_instruction_breakpoints
            || view.breakpoints_muted
            || view.status != Status::Running
            || view.offline
        {
            return Ok(false);
        }
        symbols(&view)
    };
    // Never replace a user's conditional breakpoint or logpoint at the same PC.
    if users.iter().any(|p| matches!(&p.target, BreakpointTarget::Instruction {address:a} if address(a).ok()==Some(pc))) {
        return Ok(false);
    }
    users.push(SourceBreakpoint {
        target: BreakpointTarget::Instruction {
            address: format!("0x{pc:x}"),
        },
        line: 0,
        ..Default::default()
    });
    // Not a user temporary breakpoint. Do not publish this to the user's
    // snapshot, consumed list or project-level breakpoint store.
    static SERIAL: AtomicU64 = AtomicU64::new(1);
    let ticket = SERIAL.fetch_add(1, Ordering::Relaxed);
    c.mixed_entry.store(ticket, Ordering::Release);
    let reply = points(c, &users);
    // A timeout is ambiguous: the adapter may have armed the instruction
    // even though its reply never reached our installed-breakpoint registry.
    if reply.is_err()
        && !users[..users.len() - 1]
            .iter()
            .any(|p| p.enabled && matches!(p.target, BreakpointTarget::Instruction { .. }))
        && let Err(e) = dap(c, "setInstructionBreakpoints", json!({"breakpoints":[]}))
    {
        native
            .snapshot
            .lock()
            .unwrap()
            .console_lines
            .push(format!("[dual] Cannot clear pending instruction: {e}"));
    }
    drop(lock);
    if !reply
        .as_ref()
        .is_ok_and(|list| list.last().is_some_and(|p| p.verified))
    {
        clear_entry(c, &native.snapshot, ticket);
        return reply.map(|_| false);
    }
    let weak = Arc::downgrade(native);
    if let Err(e) = std::thread::Builder::new()
        .name("dual-entry-expiry".into())
        .spawn(move || {
            std::thread::sleep(STEP_TIMEOUT);
            if let Some(native) = weak.upgrade()
                && let TransportHandle::Dap(c) = &native.transport
            {
                clear_entry(c, &native.snapshot, ticket);
            }
        })
    {
        clear_entry(c, &native.snapshot, ticket);
        return Err(CoreError::ProcessFailed(e.to_string()));
    }
    Ok(true)
}

struct Link {
    native: Weak<ManagedDebugSession>,
    main_thread: i64,
    bundle: String,
    root: Option<PathBuf>,
}

#[derive(Default)]
struct State {
    ranges: Vec<Range>,
    into: Option<Instant>,
    returning: bool,
    callers: Vec<DebugStackFrame>,
    selected: Option<(u64, i64)>,
}

#[derive(Default)]
pub(crate) struct Mixed {
    supported: OnceLock<bool>,
    link: OnceLock<Link>,
    state: Mutex<State>,
}

pub(super) fn bind(manager: &DapManager, group: &Group, config: &Config) -> CoreResult<()> {
    let (Some(a), Some(n), Some(main_thread)) = (&group.ark, &group.native, group.main_thread)
    else {
        return Ok(());
    };
    let ark = manager.get_session(&a.session_id)?;
    let native = manager.get_session(&n.session_id)?;
    if let (TransportHandle::ArkCdp(c), TransportHandle::Dap(d)) =
        (&ark.transport, &native.transport)
        && c.mixed.supported.get() == Some(&true)
        && d.supports_modules.get() == Some(&true)
    {
        c.mixed
            .link
            .set(Link {
                native: Arc::downgrade(&native),
                main_thread,
                bundle: config.bundle_name.clone(),
                root: config.workspace_root.clone(),
            })
            .map_err(|_| invalid("Dual session already bound"))?;
        if let Err(e) = c.mixed.configure(c, d) {
            ark.snapshot
                .lock()
                .unwrap()
                .console_lines
                .push(format!("[dual] Mixed stacks unavailable: {e}"));
        }
    }
    Ok(())
}

impl Mixed {
    pub(crate) fn advertise(&self, reply: &Value) {
        let protocols = reply["protocols"].as_array();
        let available = [
            "setMixedDebugEnabled",
            "setNativeRange",
            "replyNativeCalling",
        ]
        .iter()
        .all(|&p| protocols.is_some_and(|list| list.iter().any(|s| s == p)));
        let _ = self.supported.set(available);
    }

    fn configure(&self, c: &CdpClient, native: &DapClient) -> CoreResult<bool> {
        let Some(link) = self.link.get() else {
            return Ok(false);
        };
        let modules = dap(
            native,
            "modules",
            json!({"startModule":0,"moduleCount":1024}),
        )?;
        let ranges = ranges(&modules, &link.bundle, link.root.as_deref());
        if ranges.is_empty() {
            self.state.lock().unwrap().ranges.clear();
            return Ok(false);
        }
        if self.state.lock().unwrap().ranges != ranges {
            let entries: Vec<_> = ranges
                .iter()
                .map(|&(start, end)| json!({"start":start,"end":end-1}))
                .collect();
            cdp(c, "Debugger.setNativeRange", json!({"nativeRange":entries}))?;
            cdp(
                c,
                "Debugger.setMixedDebugEnabled",
                json!({"enabled":true,"mixedStackEnabled":true}),
            )?;
            self.state.lock().unwrap().ranges = ranges;
        }
        Ok(true)
    }

    // Called only for the main Ark context, never a Worker or TaskPool VM.
    pub(crate) fn event(
        &self,
        c: &CdpClient,
        method: &str,
        params: &Value,
        root: Option<&Path>,
        snapshot: &Mutex<Snapshot>,
    ) -> CoreResult<bool> {
        let Some(link) = self.link.get() else {
            return Ok(false);
        };
        match method {
            "Debugger.nativeCalling" => {
                let native = link.native.upgrade();
                let entry = self.state.lock().unwrap().requested_pc(params);
                let armed = match (native.as_ref(), entry) {
                    (Some(native), Some(pc)) => arm(native, pc),
                    _ => Ok(false),
                };
                // A negative acknowledgement keeps Ark's own step active.
                // NativeCalling waits for this response even on invalid payloads.
                let accepted = matches!(armed, Ok(true));
                let ack = cdp(
                    c,
                    "Debugger.replyNativeCalling",
                    json!({"userCode":accepted}),
                );
                if let Err(e) = armed {
                    snapshot
                        .lock()
                        .unwrap()
                        .console_lines
                        .push(format!("[dual] Cannot arm native entry: {e}"));
                }
                if let Err(e) = ack {
                    if accepted
                        && let Some(n) = native
                        && let TransportHandle::Dap(d) = &n.transport
                    {
                        restore(d, &n.snapshot);
                    }
                    c.close();
                    let mut view = snapshot.lock().unwrap();
                    view.status = Status::Error(e.to_string());
                    view.revision += 1;
                    return Err(e);
                }
            }
            "Debugger.mixedStack" => {
                let frames = mapped_frames(c, params, root);
                let mut state = self.state.lock().unwrap();
                state.callers = frames;
                state.selected = None;
                drop(state);
                snapshot.lock().unwrap().revision += 1;
            }
            "Debugger.paused" => {
                let skip = self.state.lock().unwrap().paused(params);
                if skip {
                    // Only the protocol's extra Native out notification.
                    // A breakpoint, exception or unknown payload always stops.
                    match cdp(c, "Debugger.resume", json!({})) {
                        Ok(_) => return Ok(true),
                        Err(e) => snapshot.lock().unwrap().console_lines.push(e.to_string()),
                    }
                }
            }
            "Debugger.closed" => *self.state.lock().unwrap() = State::default(),
            _ => {}
        }
        Ok(false)
    }
}

impl State {
    fn requested_pc(&mut self, event: &Value) -> Option<u64> {
        let request = self.into?;
        let pc = event["nativeAddress"].as_u64()?;
        if request.elapsed() < STEP_TIMEOUT
            && event["isStepInto"] == true
            && owned(&self.ranges, pc)
        {
            self.into = None;
            return Some(pc);
        }
        None
    }

    fn paused(&mut self, params: &Value) -> bool {
        self.into = None;
        self.callers.clear();
        self.selected = None;
        // This is user intent, not a pending request. A slow native method
        // still owes the caller its next real pause, regardless of duration.
        let wanted = std::mem::take(&mut self.returning);
        !wanted
            && !self.ranges.is_empty()
            && params["reason"] == "Native out"
            && params
                .get("hitBreakpoints")
                .is_none_or(|v| v.as_array().is_some_and(Vec::is_empty))
            && params["data"].is_null()
            && params["exception"].is_null()
    }

    fn returning_to_ark(&self, native: &Snapshot, main_thread: i64) -> bool {
        let address_of = |f: &DebugStackFrame| {
            f.instruction_pointer
                .as_deref()
                .and_then(|a| address(a).ok())
        };
        !self.callers.is_empty()
            && !native.offline
            && native.active_thread_id == Some(main_thread)
            && matches!(native.status, Status::Paused{thread_id,..} if thread_id==main_thread)
            && native
                .frames
                .first()
                .and_then(address_of)
                .is_some_and(|pc| owned(&self.ranges, pc))
            && native
                .frames
                .get(1)
                .and_then(address_of)
                .is_some_and(|pc| !owned(&self.ranges, pc))
    }
}

// Keep samples outside the live CDP frame/variable tables. No command should
// ever evaluate an expression against these stale VM references.
fn mapped_frames(c: &CdpClient, params: &Value, root: Option<&Path>) -> Vec<DebugStackFrame> {
    if params["nativePointer"]
        .as_array()
        .is_none_or(|a| a.is_empty() || !a.iter().all(Value::is_u64))
    {
        return Vec::new();
    }
    static ID: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(i64::MIN + 1);
    let maps = c.maps.lock().unwrap();
    params["callFrames"]
        .as_array()
        .into_iter()
        .flatten()
        .take(1024)
        .filter_map(|frame| {
            let url = frame["url"].as_str().unwrap_or("");
            let line = u32::try_from(frame["location"]["lineNumber"].as_u64()?).ok()?;
            let column =
                u32::try_from(frame["location"]["columnNumber"].as_u64().unwrap_or(0)).ok()?;
            let (file, (line, column)) = if let Some((file, p)) = maps.original(url, (line, column))
            {
                (Some(file), p)
            } else {
                (crate::source_map::frame_path(root, url), (line, column))
            };
            Some(DebugStackFrame {
                origin: FrameOrigin::ArkTs,
                instruction_pointer: None,
                module: url.split_once('|').map(|(module, _)| module.to_string()),
                can_restart: false,
                id: ID.fetch_add(1, Ordering::Relaxed),
                name: frame["functionName"]
                    .as_str()
                    .filter(|n| !n.is_empty())
                    .unwrap_or("(anonymous)")
                    .into(),
                file,
                line: line.checked_add(1)?,
                column: column.checked_add(1)?,
            })
        })
        .collect()
}

pub(super) fn append_callers(ark: &ManagedDebugSession, main: Option<i64>, view: &mut Snapshot) {
    if view.backend != DebugBackendKind::LldbDap
        || view.peer_status != Some(Status::Running)
        || !matches!(view.status,Status::Paused{thread_id,..} if main==Some(thread_id))
        || view.active_thread_id != main
        || view.frames.is_empty()
        || view.frames.iter().any(|f| f.origin == FrameOrigin::ArkTs)
    {
        return;
    }
    let TransportHandle::ArkCdp(c) = &ark.transport else {
        return;
    };
    let state = c.mixed.state.lock().unwrap();
    if state.callers.is_empty()
        || !view.frames.iter().any(|f| {
            f.instruction_pointer
                .as_deref()
                .and_then(|a| address(a).ok())
                .is_some_and(|pc| owned(&state.ranges, pc))
        })
    {
        return;
    }
    view.frames.extend_from_slice(&state.callers);
    if let Some((revision, id)) = state.selected
        && revision == view.revision
        && state.callers.iter().any(|f| f.id == id)
    {
        view.selected_frame_id = Some(id);
        view.scopes.clear();
        view.variables.clear();
        view.children.clear();
        view.watches.clear();
        view.capabilities = Default::default();
    }
}

impl DapManager {
    fn mixed_client(&self, sid: &str) -> Option<Arc<CdpClient>> {
        let ark = self.session_for(sid, Some(false)).ok()?;
        match &ark.transport {
            TransportHandle::ArkCdp(c) if c.mixed.link.get().is_some() => Some(c.clone()),
            _ => None,
        }
    }

    pub(crate) fn mixed_step_into(&self, sid: &str) -> CoreResult<bool> {
        let Some(c) = self.mixed_client(sid) else {
            return Ok(false);
        };
        let session = self.execution_session(sid)?;
        if !matches!(&session.transport, TransportHandle::ArkCdp(active) if Arc::ptr_eq(active,&c))
        {
            return Ok(false);
        }
        let revision = {
            let view = session.snapshot.lock().unwrap();
            if view.active_thread_id != Some(1)
                || !matches!(view.status, Status::Paused { thread_id: 1, .. })
            {
                return Ok(false);
            }
            view.revision
        };
        let Some(native) = c.mixed.link.get().and_then(|l| l.native.upgrade()) else {
            return Ok(false);
        };
        let TransportHandle::Dap(d) = &native.transport else {
            return Ok(false);
        };
        if native.snapshot.lock().unwrap().status != Status::Running {
            return Ok(false);
        }
        // The shared library may have loaded since the initial attachment.
        match c.mixed.configure(&c, d) {
            Ok(true) => {}
            Err(e) => {
                session
                    .snapshot
                    .lock()
                    .unwrap()
                    .console_lines
                    .push(format!("[dual] Native step unavailable: {e}"));
                return Ok(false);
            }
            Ok(false) => return Ok(false),
        }
        if session.snapshot.lock().unwrap().revision != revision
            || !Arc::ptr_eq(&self.execution_session(sid)?, &session)
        {
            return Err(invalid("Ark pause changed before step"));
        }
        c.mixed.state.lock().unwrap().into = Some(Instant::now());
        if let Err(e) = self.resume_with(sid, DapClient::step_in, CdpClient::step_into) {
            c.mixed.state.lock().unwrap().into = None;
            return Err(e);
        }
        Ok(true)
    }

    pub(crate) fn mixed_step_out(&self, sid: &str) -> CoreResult<bool> {
        let Some(c) = self.mixed_client(sid) else {
            return Ok(false);
        };
        let Some(link) = c.mixed.link.get() else {
            return Ok(false);
        };
        let Some(native) = link.native.upgrade() else {
            return Ok(false);
        };
        if !Arc::ptr_eq(&self.execution_session(sid)?, &native)
            || self
                .session_for(sid, Some(false))?
                .snapshot
                .lock()
                .unwrap()
                .status
                != Status::Running
        {
            return Ok(false);
        }
        {
            let view = native.snapshot.lock().unwrap();
            let mut mixed = c.mixed.state.lock().unwrap();
            if !mixed.returning_to_ark(&view, link.main_thread) {
                return Ok(false);
            }
            mixed.returning = true;
        }
        // The VM has explicitly negotiated Native out stops for these ranges.
        // Continue this boundary frame until that notification or a genuine
        // LLDB stop. Nested C++ calls use the ordinary DAP stepOut path.
        if let Err(e) = self.resume_with(sid, DapClient::continue_thread, CdpClient::resume) {
            c.mixed.state.lock().unwrap().returning = false;
            return Err(e);
        }
        Ok(true)
    }

    pub(crate) fn select_mixed_source(&self, sid: &str, id: i64) -> CoreResult<bool> {
        let Some(c) = self.mixed_client(sid) else {
            return Ok(false);
        };
        if id >= 0 {
            c.mixed.state.lock().unwrap().selected = None;
            return Ok(false);
        }
        let Some(view) = self.snapshot_for(sid) else {
            return Ok(false);
        };
        let mut groups = self.groups.lock().unwrap();
        let group = groups
            .get_mut(sid)
            .ok_or_else(|| invalid("Dual session ended"))?;
        let mut state = c.mixed.state.lock().unwrap();
        if !state.callers.iter().any(|frame| frame.id == id) {
            return Ok(false);
        }
        if view.revision != group.revision || !view.frames.iter().any(|frame| frame.id == id) {
            return Err(invalid("Mixed stack changed"));
        }
        group.revision += 1;
        state.selected = Some((group.revision, id));
        Ok(true)
    }

    pub(crate) fn mixed_source_selected(&self, sid: &str) -> bool {
        let Some(c) = self.mixed_client(sid) else {
            return false;
        };
        let Some((revision, id)) = c.mixed.state.lock().unwrap().selected else {
            return false;
        };
        self.snapshot_for(sid)
            .is_some_and(|v| v.revision == revision && v.selected_frame_id == Some(id))
    }
}

#[cfg(test)]
mod tests {
    use super::super::Handle;
    use super::*;
    use crate::dap_client::{read_dap_frame, write_dap_frame};
    use open_deveco_core::DapService;
    use std::{
        io::{BufRead, BufReader, Write},
        net::{TcpListener, TcpStream},
        sync::mpsc::{Receiver, Sender, channel},
        thread,
    };

    #[test]
    fn modules_are_scoped_and_only_requested_steps_arm_an_entry() {
        let mixed = Mixed::default();
        mixed.advertise(&json!({"protocols":["setNativeRange","setMixedDebugEnabled"]}));
        assert_eq!(mixed.supported.get(), Some(&false));
        let modules = json!({"modules":[
            {"path":"/system/lib/libark.so","addressRange":"0x20 - 0x50"},
            {"path":"/data/app/el1/bundle/public/org.demo/lib.so","addressRange":"[0x100,0x200)"},
            {"path":"/data/app/el1/bundle/public/org.demo.other/lib.so","addressRange":"0x200-0x400"},
            {"path":"/data/storage/el1/bundle/../other/lib.so","addressRange":"0x300-0x500"},
            {"path":"/data/storage/el1/bundle/other/lib.so","addressRange":"0x600-invalid"},
        ]});
        let mut state = State {
            ranges: ranges(&modules, "org.demo", None),
            ..Default::default()
        };
        assert_eq!(state.ranges, [(0x100, 0x200)]);
        let step = json!({"isStepInto":true,"nativeAddress":256});
        assert_eq!(state.requested_pc(&step), None);
        state.into = Some(Instant::now());
        assert_eq!(
            state.requested_pc(&json!({"isStepInto":true,"nativeAddress":512})),
            None
        );
        assert_eq!(state.requested_pc(&step), Some(256));
        assert_eq!(state.requested_pc(&step), None);
        assert!(!state.paused(&json!({"reason":"Native out","hitBreakpoints":["line"]})));
        assert!(!state.paused(&json!({"reason":"exception"})));
        assert!(state.paused(&json!({"reason":"Native out","hitBreakpoints":[]})));
        state.returning = true;
        assert!(!state.paused(&json!({"reason":"Native out","hitBreakpoints":[]})));
        assert!(!state.returning);
    }

    fn instruction(a: &str) -> SourceBreakpoint {
        SourceBreakpoint {
            target: BreakpointTarget::Instruction {
                address: a.to_string(),
            },
            line: 0,
            ..Default::default()
        }
    }

    #[test]
    fn restoring_current_user_points_never_resurrects_consumed_or_muted_ones() {
        let mut view = Snapshot {
            breakpoints: vec![
                SourceBreakpoint::default(),
                instruction("0x18"),
                instruction("0x90"),
            ],
            consumed_breakpoints: vec![instruction("0x18")],
            ..Default::default()
        };
        assert_eq!(symbols(&view), [instruction("0x90")]);
        view.breakpoints_muted = true;
        assert!(symbols(&view).is_empty());
    }

    fn adapter(listener: TcpListener, incoming: Receiver<()>, returning: Sender<()>) {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(6)))
            .unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut instructions = 0;
        while let Some(request) = read_dap_frame(&mut reader).unwrap() {
            let cmd = request["command"].as_str().unwrap();
            let result = match cmd {
                "initialize" => {
                    json!({"supportsModulesRequest":true,"supportsInstructionBreakpoints":true})
                }
                "modules" => {
                    json!({"modules":[{"path":"/data/storage/el1/bundle/libs/arm64/libentry.so","addressRange":"0x1000 - 0x1800"}]})
                }
                "setInstructionBreakpoints" => {
                    instructions += 1;
                    let points = &request["arguments"]["breakpoints"];
                    assert_eq!(points[0]["instructionReference"], "0x1010");
                    if instructions == 1 {
                        assert_eq!(points[1]["instructionReference"], "0x1120");
                        json!({"breakpoints":[{"id":1,"verified":true},{"id":2,"verified":true}]})
                    } else {
                        assert_eq!(points.as_array().unwrap().len(), 1);
                        json!({"breakpoints":[{"id":1,"verified":true}]})
                    }
                }
                "threads" => json!({"threads":[{"id":17,"name":"main"}]}),
                "stackTrace" => json!({"stackFrames":[
                    {"id":11,"name":"entry","source":{"path":"entry.cpp"},"line":8,"instructionPointerReference":"0x1120"},
                    {"id":12,"name":"runtime","instructionPointerReference":"0x9000"}
                ]}),
                "scopes" => json!({"scopes":[]}),
                _ => json!({}),
            };
            write_dap_frame(&mut stream,&json!({"type":"response","success":true,"command":cmd,"request_seq":request["seq"],"body":result})).unwrap();
            match cmd {
                "setInstructionBreakpoints" if instructions == 1 => {
                    incoming.recv_timeout(Duration::from_secs(4)).unwrap();
                    write_dap_frame(
                        &mut stream,
                        &json!({"type":"event","event":"stopped","body":{
                            "threadId":17,"reason":"instruction breakpoint","hitBreakpointIds":[2]
                        }}),
                    )
                    .unwrap();
                }
                "continue" => returning.send(()).unwrap(),
                "disconnect" => break,
                _ => {}
            }
        }
        assert_eq!(instructions, 2);
    }

    fn emit(stream: &mut TcpStream, value: Value) {
        let data = serde_json::to_vec(&value).unwrap();
        let mut frame = vec![0x81];
        if data.len() < 126 {
            frame.push(data.len() as u8);
        } else {
            frame.push(126);
            frame.extend_from_slice(&(data.len() as u16).to_be_bytes());
        }
        frame.extend(data);
        stream.write_all(&frame).unwrap();
    }

    fn runtime(listener: TcpListener, incoming: Sender<()>, returning: Receiver<()>) {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(6)))
            .unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                break;
            }
        }
        stream.write_all(b"HTTP/1.1 101 Switching Protocols\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\r\n").unwrap();
        let call = json!({"functionName":"onClick","callFrameId":"cf","url":"Page.ets","location":{"scriptId":"1","lineNumber":8,"columnNumber":1},"scopeChain":[]});
        while let Ok(Some((1, data))) = crate::cdp_bridge::read_ws_frame(&mut reader) {
            let req: Value = serde_json::from_slice(&data).unwrap();
            let method = req["method"].as_str().unwrap();
            let result = if method == "Debugger.enable" {
                json!({"protocols":["replyNativeCalling","setMixedDebugEnabled","setNativeRange"]})
            } else {
                json!({})
            };
            emit(&mut stream, json!({"id":req["id"],"result":result}));
            match method {
                "Debugger.setNativeRange" => assert_eq!(
                    req["params"]["nativeRange"],
                    json!([{"start":4096,"end":6143}])
                ),
                "Debugger.setMixedDebugEnabled" => emit(
                    &mut stream,
                    json!({"method":"Debugger.paused","params":{"reason":"breakpoint","callFrames":[call]}}),
                ),
                "Debugger.stepInto" => {
                    emit(&mut stream, json!({"method":"Debugger.resumed"}));
                    emit(
                        &mut stream,
                        json!({"method":"Debugger.nativeCalling","params":{"isStepInto":true,"nativeAddress":4384}}),
                    );
                }
                "Debugger.replyNativeCalling" => {
                    assert_eq!(req["params"]["userCode"], true);
                    emit(
                        &mut stream,
                        json!({"method":"Debugger.mixedStack","params":{"nativePointer":[4384],"callFrames":[call]}}),
                    );
                    incoming.send(()).unwrap();
                    returning.recv_timeout(Duration::from_secs(4)).unwrap();
                    emit(
                        &mut stream,
                        json!({"method":"Debugger.paused","params":{"reason":"Native out","hitBreakpoints":[],"callFrames":[call]}}),
                    );
                }
                _ => {}
            }
        }
    }

    fn wait(manager: &DapManager, wanted: impl Fn(&Snapshot) -> bool) -> Snapshot {
        let end = Instant::now() + Duration::from_secs(5);
        loop {
            let view = manager.snapshot("dual").unwrap();
            if wanted(&view) {
                return view;
            }
            assert!(
                Instant::now() < end,
                "Timed out waiting for Dual event: {view:?}"
            );
            thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn negotiated_entry_uses_real_lldb_stop_mixed_callers_and_ark_return() {
        let dap = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = dap.local_addr().unwrap().to_string();
        let cdp = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = cdp.local_addr().unwrap().port();
        let (to_native, native_rx) = channel();
        let (to_ark, ark_rx) = channel();
        let a = thread::spawn(move || adapter(dap, native_rx, to_ark));
        let b = thread::spawn(move || runtime(cdp, to_native, ark_rx));
        let manager = DapManager::new();
        let config = Config {
            pid: Some(17),
            bundle_name: "org.demo".into(),
            ..Default::default()
        };
        let native = manager
            .connect_dap_tcp(
                &address,
                Config {
                    enable_native_lldb: true,
                    ..config.clone()
                },
            )
            .unwrap();
        let ark = manager
            .start_cdp_session("main".into(), port, &config, None)
            .unwrap();
        manager
            .get_session(&native.session_id)
            .unwrap()
            .snapshot
            .lock()
            .unwrap()
            .breakpoints
            .push(instruction("0x1010"));
        let group = Group {
            ark: Some(ark),
            native: Some(native),
            main_thread: Some(17),
            ..Default::default()
        };
        bind(&manager, &group, &config).unwrap();
        manager.groups.lock().unwrap().insert("dual".into(), group);
        wait(&manager, |s| {
            s.backend == DebugBackendKind::ArkCdp && s.selected_frame_id.is_some()
        });
        manager.step_into("dual").unwrap();
        let native = wait(&manager, |s| {
            s.backend == DebugBackendKind::LldbDap
                && s.frames.len() == 3
                && s.selected_frame_id == Some(11)
        });
        assert_eq!(native.peer_status, Some(Status::Running));
        assert_eq!(native.breakpoints, [instruction("0x1010")]);
        assert_eq!(native.frames[2].origin, FrameOrigin::ArkTs);
        assert_eq!(native.frames[2].line, 9);
        let source = native.frames[2].id;
        manager.select_frame("dual", source).unwrap();
        assert_eq!(
            manager.snapshot("dual").unwrap().selected_frame_id,
            Some(source)
        );
        assert!(manager.frame_session("dual", None).is_err());
        manager.select_frame("dual", 11).unwrap();
        manager.step_out("dual").unwrap();
        let ark = wait(&manager, |s| {
            s.backend == DebugBackendKind::ArkCdp && s.selected_frame_id.is_some()
        });
        assert!(matches!(ark.status,Status::Paused{reason,..} if reason=="Native out"));
        manager
            .stop_session(&Handle {
                session_id: "dual".into(),
            })
            .unwrap();
        a.join().unwrap();
        b.join().unwrap();
    }
}
