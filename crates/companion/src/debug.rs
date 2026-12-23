//! Pair-scoped debugger sessions. The wire format deliberately does not
//! contain a debug adapter, executable, arbitrary port forward or toolchain.
use crate::{Client, Connection, invalid};
use open_deveco_core::{
    CoreResult, DapService, DebugCommand, DebugExecutionControl, DebugResponse, DebugSessionConfig,
    DebugSessionHandle, DebugSessionSnapshot, DebugSessionStatus, DebugThread, DebugVariable,
    ExceptionBreakpoints, SourceBreakpoint, VariableDisplayOptions,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};

#[cfg(any(feature = "server", test))]
mod server;
#[cfg(feature = "server")]
pub(crate) use server::{NodeDebug, handle};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Launch {
    device: String,
    bundle: String,
    ability: Option<String>,
    pid: u32,
    native: bool,
    dual: bool,
    // On-device endpoint of the managed server, never the host connection.
    lldb_remote_port: Option<u16>,
    symbols: Vec<String>,
    product: Option<String>,
    globals: bool,
    exceptions: ExceptionBreakpoints,
    watches: Vec<String>,
    breakpoints: Vec<SourceBreakpoint>,
}

impl Launch {
    fn prepare(
        mut config: DebugSessionConfig,
        relative: impl Fn(&Path) -> CoreResult<String>,
    ) -> CoreResult<Self> {
        if config.local_test || config.local_debug_port.is_some() || config.core_dump.is_some() {
            return Err(invalid(
                "Companion supports debugging a running device application",
            ));
        }
        let pid = config
            .pid
            .filter(|&p| p > 1)
            .ok_or_else(|| invalid("Missing application PID"))?;
        let symbols = if config.enable_native_lldb || config.dual_mode {
            config
                .native_symbol_dirs
                .iter()
                .map(PathBuf::as_path)
                .chain(config.symbol_directories.iter().map(Path::new))
                .map(&relative)
                .collect::<CoreResult<_>>()?
        } else {
            Vec::new()
        };
        for p in &mut config.initial_breakpoints {
            p.file = relative(&p.file)?.into();
            p.verified = false;
        }
        Ok(Self {
            device: config.device_id,
            bundle: config.bundle_name,
            ability: config.ability_name.filter(|s| !s.is_empty()),
            pid,
            native: config.enable_native_lldb,
            dual: config.dual_mode,
            lldb_remote_port: config
                .lldb_remote_port
                .filter(|_| config.enable_native_lldb || config.dual_mode),
            symbols,
            product: config.product.filter(|s| !s.is_empty()),
            globals: config.show_globals,
            exceptions: config.exceptions,
            watches: config.watches,
            breakpoints: config.initial_breakpoints,
        })
    }
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "camelCase", deny_unknown_fields)]
enum Request {
    Start(Launch),
    Poll {
        id: u64,
        after: u64,
    },
    Control {
        id: u64,
        revision: u64,
        command: Control,
    },
    Stop {
        id: u64,
    },
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
enum Control {
    Resume,
    Pause,
    StepIn,
    StepOut,
    StepOver,
    Engine(bool),
    Thread(i64),
    Frame(i64),
    Threads,
    Breakpoints {
        file: String,
        points: Vec<SourceBreakpoint>,
    },
    Exceptions(ExceptionBreakpoints),
    Command {
        revision: u64,
        command: DebugCommand,
    },
    Execution(DebugExecutionControl),
    Display(VariableDisplayOptions),
    Variables(i64),
    VariableJson {
        parent: i64,
        name: String,
    },
    SetVariable {
        parent: i64,
        name: String,
        value: String,
    },
    Watches(Vec<String>),
    Inspect {
        frame: i64,
        expression: String,
    },
    SourceMap(String),
}

#[derive(Serialize, Deserialize)]
struct Frame {
    version: u64,
    snapshot: DebugSessionSnapshot,
}

impl Frame {
    fn local(mut self, root: &Path, sid: &str) -> CoreResult<Self> {
        self.snapshot.session_id = sid.to_owned();
        for frame in &mut self.snapshot.frames {
            if let Some(path) = frame.file.as_ref() {
                frame.file = Some(local_path(root, path)?);
            }
        }
        for point in &mut self.snapshot.breakpoints {
            point.file = local_path(root, &point.file)?;
        }
        Ok(self)
    }
    fn finished(&self) -> bool {
        matches!(
            self.snapshot.status,
            DebugSessionStatus::Stopped | DebugSessionStatus::Error(_)
        )
    }
}

fn local_path(root: &Path, path: &Path) -> CoreResult<PathBuf> {
    let relative = path
        .to_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| invalid("Invalid debug source"))?;
    crate::join(root, relative)
}

#[derive(Serialize, Deserialize)]
struct Opened {
    id: u64,
    frame: Frame,
}

/// Only the dispatcher and the polling thread do blocking RPCs. The IDE's
/// per-frame snapshot read only clones the latest local debugger state.
struct Remote {
    connection: Arc<Connection>,
    id: u64,
    cache: Cache,
}

impl Remote {
    fn command<T: DeserializeOwned>(&self, command: Control) -> CoreResult<T> {
        if self.cache.stop.load(Ordering::Acquire) {
            return Err(invalid("Debug session ended"));
        }
        let revision = self.cache.get().snapshot.revision;
        let reply = self.connection.call(
            "debug",
            &Request::Control {
                id: self.id,
                revision,
                command,
            },
        );
        let _ = self.cache.wake.try_send(());
        reply
    }

    fn start(connection: Arc<Connection>, sid: String, opened: Opened) -> CoreResult<Arc<Self>> {
        let id = opened.id;
        let initial = opened.frame.local(&connection.root, &sid)?;
        let poll = connection.clone();
        let shutdown = connection.clone();
        let cache = Cache::start(
            initial,
            move |after| {
                poll.call::<Option<Frame>>("debug", &Request::Poll { id, after })?
                    .map(|f| f.local(&poll.root, &sid))
                    .transpose()
            },
            move || {
                let _ = shutdown.call::<()>("debug", &Request::Stop { id });
            },
        )?;
        Ok(Arc::new(Self {
            id,
            connection,
            cache,
        }))
    }
}

struct Cache {
    frame: Arc<Mutex<Frame>>,
    stop: Arc<AtomicBool>,
    wake: mpsc::SyncSender<()>,
}

impl Cache {
    fn get(&self) -> std::sync::MutexGuard<'_, Frame> {
        self.frame.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn start(
        initial: Frame,
        poll: impl Fn(u64) -> CoreResult<Option<Frame>> + Send + 'static,
        close: impl FnOnce() + Send + 'static,
    ) -> CoreResult<Self> {
        let (wake, wait) = mpsc::sync_channel(1);
        let stop = Arc::new(AtomicBool::new(false));
        let frame = Arc::new(Mutex::new(initial));
        let cache = Self {
            frame: frame.clone(),
            stop: stop.clone(),
            wake,
        };
        std::thread::Builder::new()
            .name("companion-debug".into())
            .spawn(move || {
                // Only the client owns the sender. Disconnecting it wakes the
                // poll loop, even while the application is otherwise idle.
                while !stop.load(Ordering::Acquire) {
                    if matches!(
                        wait.recv_timeout(Duration::from_millis(120)),
                        Err(mpsc::RecvTimeoutError::Disconnected)
                    ) {
                        break;
                    }
                    let after = {
                        let current = frame.lock().unwrap_or_else(|e| e.into_inner());
                        if current.finished() || stop.load(Ordering::Acquire) {
                            break;
                        }
                        current.version
                    };
                    // Do not hold the cache lock while awaiting a potentially
                    // slow response. snapshot() runs on the UI thread.
                    let next = poll(after);
                    let mut current = frame.lock().unwrap_or_else(|e| e.into_inner());
                    match next {
                        Ok(Some(changed)) => *current = changed,
                        Ok(None) => (),
                        Err(e) => {
                            current.snapshot.status = DebugSessionStatus::Error(e.to_string());
                            break;
                        }
                    }
                }
                if !stop.swap(true, Ordering::AcqRel) {
                    close();
                }
            })
            .map_err(crate::failed)?;
        Ok(cache)
    }
}

#[derive(Default)]
struct Registry {
    next: u64,
    generation: u64,
    sessions: BTreeMap<String, Arc<Remote>>,
}
#[derive(Default)]
pub(crate) struct DebugSessions(Mutex<Registry>);
impl DebugSessions {
    fn registry(&self) -> std::sync::MutexGuard<'_, Registry> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn reset(&self) {
        let mut registry = self.registry();
        registry.generation = registry.generation.wrapping_add(1);
        registry.sessions.clear();
    }
}

impl Client {
    fn debug_session(&self, sid: &str) -> CoreResult<Arc<Remote>> {
        self.debug
            .registry()
            .sessions
            .get(sid)
            .cloned()
            .ok_or_else(|| invalid("Unknown debug session"))
    }
}

impl DapService for Client {
    fn name(&self) -> &'static str {
        "companion-dap"
    }
    fn start_session(&self, config: DebugSessionConfig) -> CoreResult<DebugSessionHandle> {
        let (generation, session_id) = {
            let mut registry = self.debug.registry();
            registry.sessions.retain(|_, s| !s.cache.get().finished());
            registry.next += 1;
            (
                registry.generation,
                format!("companion-debug-{}", registry.next),
            )
        };
        let connection = self.connection()?;
        if let Some(root) = config.workspace_root.as_deref()
            && root != connection.root
        {
            return Err(invalid("Debug target does not match the paired workspace"));
        }
        let launch = Launch::prepare(config, |path| {
            if path.is_absolute() {
                connection.relative(path)
            } else {
                connection.relative(&connection.root.join(path))
            }
        })?;
        let opened = connection.call::<Opened>("debug", &Request::Start(launch))?;
        let id = opened.id;
        let remote =
            Remote::start(connection.clone(), session_id.clone(), opened).inspect_err(|_| {
                let _ = connection.call::<()>("debug", &Request::Stop { id });
            })?;
        if !Arc::ptr_eq(&connection, &self.connection()?) {
            return Err(invalid("Debug connection changed"));
        }
        let mut registry = self.debug.registry();
        if generation != registry.generation {
            return Err(invalid("Debug session disconnected"));
        }
        registry.sessions.insert(session_id.clone(), remote);
        Ok(DebugSessionHandle { session_id })
    }
    fn stop_session(&self, handle: &DebugSessionHandle) -> CoreResult<()> {
        let session = self.debug.registry().sessions.remove(&handle.session_id);
        if let Some(s) = session
            && !s.cache.stop.swap(true, Ordering::AcqRel)
        {
            s.connection
                .call::<()>("debug", &Request::Stop { id: s.id })?;
        }
        Ok(())
    }
    fn snapshot(&self, sid: &str) -> Option<DebugSessionSnapshot> {
        Some(self.debug_session(sid).ok()?.cache.get().snapshot.clone())
    }
    fn set_breakpoints(
        &self,
        sid: &str,
        file: &Path,
        lines: &[u32],
    ) -> CoreResult<Vec<SourceBreakpoint>> {
        let points = lines
            .iter()
            .map(|&line| SourceBreakpoint {
                file: file.to_owned(),
                line,
                ..Default::default()
            })
            .collect::<Vec<_>>();
        self.set_source_breakpoints(sid, file, &points)
    }
    fn set_source_breakpoints(
        &self,
        sid: &str,
        path: &Path,
        points: &[SourceBreakpoint],
    ) -> CoreResult<Vec<SourceBreakpoint>> {
        let session = self.debug_session(sid)?;
        let file = session.connection.relative(path)?;
        let mut points = points.to_vec();
        for p in &mut points {
            if p.file != path {
                return Err(invalid("Mismatched breakpoint path"));
            }
            p.file = PathBuf::from(&file);
            p.verified = false;
        }
        let mut result: Vec<SourceBreakpoint> =
            session.command(Control::Breakpoints { file, points })?;
        for p in &mut result {
            p.file = local_path(&session.connection.root, &p.file)?;
        }
        Ok(result)
    }
    fn set_exception_breakpoints(&self, sid: &str, mode: ExceptionBreakpoints) -> CoreResult<()> {
        self.debug_session(sid)?.command(Control::Exceptions(mode))
    }
    fn continue_execution(&self, sid: &str) -> CoreResult<()> {
        self.debug_session(sid)?.command(Control::Resume)
    }
    fn pause_execution(&self, sid: &str) -> CoreResult<()> {
        self.debug_session(sid)?.command(Control::Pause)
    }
    fn step_over(&self, sid: &str) -> CoreResult<()> {
        self.debug_session(sid)?.command(Control::StepOver)
    }
    fn step_into(&self, sid: &str) -> CoreResult<()> {
        self.debug_session(sid)?.command(Control::StepIn)
    }
    fn step_out(&self, sid: &str) -> CoreResult<()> {
        self.debug_session(sid)?.command(Control::StepOut)
    }
    fn select_debug_engine(&self, sid: &str, native: bool) -> CoreResult<()> {
        self.debug_session(sid)?.command(Control::Engine(native))
    }
    fn list_threads(&self, sid: &str) -> CoreResult<Vec<DebugThread>> {
        self.debug_session(sid)?.command(Control::Threads)
    }
    fn switch_thread(&self, sid: &str, id: i64) -> CoreResult<()> {
        self.debug_session(sid)?.command(Control::Thread(id))
    }
    fn select_frame(&self, sid: &str, id: i64) -> CoreResult<()> {
        self.debug_session(sid)?.command(Control::Frame(id))
    }
    fn execution_control(&self, sid: &str, mut command: DebugExecutionControl) -> CoreResult<()> {
        let session = self.debug_session(sid)?;
        map_control(&mut command, |file| {
            session.connection.relative(file).map(PathBuf::from)
        })?;
        session.command(Control::Execution(command))
    }
    fn debug_command(
        &self,
        sid: &str,
        revision: u64,
        command: DebugCommand,
    ) -> CoreResult<DebugResponse> {
        self.debug_session(sid)?
            .command(Control::Command { revision, command })
    }
    fn variable_display(&self, sid: &str, options: VariableDisplayOptions) -> CoreResult<()> {
        self.debug_session(sid)?.command(Control::Display(options))
    }
    fn variable_json(&self, sid: &str, parent: i64, name: &str) -> CoreResult<String> {
        self.debug_session(sid)?.command(Control::VariableJson {
            parent,
            name: name.into(),
        })
    }
    fn expand_variables(&self, sid: &str, parent: i64) -> CoreResult<Vec<DebugVariable>> {
        self.debug_session(sid)?.command(Control::Variables(parent))
    }
    fn set_variable(&self, sid: &str, parent: i64, name: &str, value: &str) -> CoreResult<()> {
        self.debug_session(sid)?.command(Control::SetVariable {
            parent,
            name: name.into(),
            value: value.into(),
        })
    }
    fn set_watches(&self, sid: &str, expressions: &[String]) -> CoreResult<()> {
        self.debug_session(sid)?
            .command(Control::Watches(expressions.to_vec()))
    }
    fn hover_variable(&self, sid: &str, frame: i64, expr: &str) -> CoreResult<DebugVariable> {
        self.debug_session(sid)?.command(Control::Inspect {
            frame,
            expression: expr.into(),
        })
    }
    fn hover(&self, sid: &str, frame: i64, expr: &str) -> CoreResult<String> {
        self.hover_variable(sid, frame, expr).map(|v| v.value)
    }
    fn evaluate_variable(
        &self,
        sid: &str,
        frame: Option<i64>,
        expr: &str,
    ) -> CoreResult<DebugVariable> {
        let frame = frame
            .or_else(|| self.snapshot(sid)?.selected_frame_id)
            .ok_or_else(|| invalid("Select a suspended frame"))?;
        self.hover_variable(sid, frame, expr)
    }
    fn evaluate(&self, sid: &str, frame: Option<i64>, expr: &str) -> CoreResult<String> {
        self.evaluate_variable(sid, frame, expr).map(|v| v.value)
    }
    fn update_source_map(&self, sid: &str, map: &[u8]) -> CoreResult<()> {
        let data = std::str::from_utf8(map).map_err(|_| invalid("Expected a UTF-8 source map"))?;
        self.debug_session(sid)?
            .command(Control::SourceMap(data.into()))
    }
}

fn map_control(
    control: &mut DebugExecutionControl,
    map: impl FnOnce(&Path) -> CoreResult<PathBuf>,
) -> CoreResult<()> {
    match control {
        DebugExecutionControl::RestartFrame(_)
        | DebugExecutionControl::SetExecutionPointToAddress { .. } => (),
        DebugExecutionControl::SetExecutionPoint { file, .. }
        | DebugExecutionControl::RunToCursor { file, .. } => *file = map(file)?,
    }
    Ok(())
}

#[cfg(test)]
mod cache_tests {
    use super::*;
    const WAIT: Duration = Duration::from_secs(5);

    fn frame(version: u64) -> Frame {
        Frame {
            version,
            snapshot: DebugSessionSnapshot {
                revision: version,
                status: DebugSessionStatus::Running,
                ..Default::default()
            },
        }
    }

    #[test]
    fn snapshot_remains_available_during_a_slow_poll_and_disconnect_stops_it() {
        let (began, versions) = mpsc::channel();
        let (release, ready) = mpsc::channel();
        let (stop, closed) = mpsc::channel();
        let cache = Cache::start(
            frame(1),
            move |after| {
                began.send(after).unwrap();
                ready.recv_timeout(WAIT).unwrap();
                Ok(Some(frame(after + 1)))
            },
            move || stop.send(()).unwrap(),
        )
        .unwrap();
        assert_eq!(versions.recv_timeout(WAIT).unwrap(), 1);
        assert_eq!(cache.get().snapshot.revision, 1);
        release.send(()).unwrap();
        assert_eq!(versions.recv_timeout(WAIT).unwrap(), 2);
        assert_eq!(cache.get().snapshot.revision, 2);
        drop(cache);
        release.send(()).unwrap();
        closed.recv_timeout(WAIT).unwrap();
        assert!(versions.recv().is_err());
    }

    #[test]
    fn unavailable_node_publishes_a_final_error_instead_of_looping() {
        let (stop, closed) = mpsc::channel();
        let cache = Cache::start(
            frame(7),
            |_| Err(crate::failed("offline")),
            move || stop.send(()).unwrap(),
        )
        .unwrap();
        closed.recv_timeout(WAIT).unwrap();
        assert!(cache.stop.load(Ordering::Acquire));
        assert!(
            matches!(&cache.get().snapshot.status,DebugSessionStatus::Error(reason) if reason.contains("offline"))
        );
    }
}
