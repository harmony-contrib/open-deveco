//! Device launch is reconstructed from the paired node's own settings.
//! An adapter handle is owned by this node and cannot be supplied over RPC.
use super::*;
#[cfg(feature = "server")]
use open_deveco_core::DeviceState;
use open_deveco_core::{CoreError, ToolchainSettings};
use serde_json::Value;

fn encode(value: impl Serialize) -> CoreResult<Value> {
    serde_json::to_value(value)
        .map_err(|_| CoreError::Internal("Cannot encode debugger response".into()))
}

fn source(path: &Path) -> CoreResult<&str> {
    path.to_str()
        .filter(|p| !p.is_empty() && p.len() <= 4096 && !p.chars().any(char::is_control))
        .ok_or_else(|| invalid("Invalid debugger source"))
}

/// Only project files are navigable. A runtime or system frame still
/// carries its name and address, without exposing a host filesystem path.
fn relative(root: &Path, path: &Path) -> Option<PathBuf> {
    let absolute = root.join(path);
    let raw = crate::relative(root, &absolute).ok()?;
    (!raw.is_empty()).then(|| PathBuf::from(raw))
}

fn export(root: &Path, mut snapshot: DebugSessionSnapshot) -> DebugSessionSnapshot {
    snapshot.session_id.clear();
    for frame in &mut snapshot.frames {
        frame.file = frame.file.as_ref().and_then(|path| relative(root, path));
    }
    snapshot.breakpoints.retain_mut(|p| {
        if let Some(path) = relative(root, &p.file) {
            p.file = path;
            true
        } else {
            false
        }
    });
    snapshot
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 256
        && !name.starts_with(['-', '.'])
        && !name.contains("..")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

// Never forward a debugger command line or an adapter-specific REPL prefix.
// Remote inspect and watches support identifier, property and array lookups.
fn lookup(name: &str) -> CoreResult<()> {
    if name.is_empty()
        || name.len() > 1024
        || !name.starts_with(|c: char| c.is_alphabetic() || c == '_' || c == '$')
        || !name
            .chars()
            .all(|c| c.is_alphanumeric() || "_.[]$".contains(c))
    {
        return Err(invalid("Expected a variable or member expression"));
    }
    Ok(())
}

fn watches(items: &[String]) -> CoreResult<()> {
    if items.len() > 256 {
        return Err(invalid("Too many watch expressions"));
    }
    items.iter().try_for_each(|s| lookup(s))
}

fn check_points(points: &[SourceBreakpoint]) -> CoreResult<()> {
    if points.len() > 4096 {
        return Err(invalid("Too many breakpoints"));
    }
    for p in points {
        let bad = |s: &str| s.len() > 2048 || s.chars().any(char::is_control);
        if p.line == 0
            || p.condition.as_deref().is_some_and(|s| {
                bad(s)
                    || !s
                        .chars()
                        .all(|c| c.is_alphanumeric() || "_.[]$ <>!=&|%+-".contains(c))
            })
            || p.hit_condition.as_deref().is_some_and(|s| {
                bad(s)
                    || !s
                        .bytes()
                        .all(|b| b.is_ascii_digit() || b" <>=%".contains(&b))
            })
            || p.log_message
                .as_deref()
                .is_some_and(|s| bad(s) || s.contains([';', '`', '(', ')']))
        {
            return Err(invalid("Invalid breakpoint"));
        }
    }
    Ok(())
}

impl Launch {
    fn validate(&self) -> CoreResult<()> {
        if self.pid < 2
            || self.device.is_empty()
            || self.device.len() > 256
            || self.device.starts_with('-')
            || self
                .device
                .chars()
                .any(|c| c.is_control() || c.is_whitespace())
            || !valid_name(&self.bundle)
            || self.ability.as_deref().is_some_and(|s| !valid_name(s))
            || self.product.as_deref().is_some_and(|s| !valid_name(s))
            || self
                .lldb_remote_port
                .is_some_and(|p| p < 1024 || !(self.dual || self.native))
            || self.symbols.len() > 128
        {
            return Err(invalid("Invalid device debug target"));
        }
        check_points(&self.breakpoints)?;
        watches(&self.watches)
    }
    fn config(
        self,
        root: &Path,
        tools: ToolchainSettings,
        resolve: &impl Fn(&str) -> CoreResult<PathBuf>,
    ) -> CoreResult<DebugSessionConfig> {
        let mut breakpoints = self.breakpoints;
        for p in &mut breakpoints {
            p.file = resolve(source(&p.file)?)?;
            p.verified = false;
        }
        Ok(DebugSessionConfig {
            device_id: self.device,
            bundle_name: self.bundle,
            ability_name: self.ability,
            pid: Some(self.pid),
            dual_mode: self.dual,
            enable_native_lldb: self.native,
            lldb_remote_port: self.lldb_remote_port,
            native_symbol_dirs: self
                .symbols
                .iter()
                .map(|p| resolve(p))
                .collect::<CoreResult<_>>()?,
            workspace_root: Some(root.to_owned()),
            toolchain: Some(tools),
            product: self.product,
            show_globals: self.globals,
            exceptions: self.exceptions,
            watches: self.watches,
            initial_breakpoints: breakpoints,
            ..Default::default()
        })
    }
}

struct Active {
    dap: Arc<dyn DapService>,
    handle: Option<DebugSessionHandle>,
    version: u64,
    previous: Option<DebugSessionSnapshot>,
}

impl Drop for Active {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

impl Active {
    fn close(&mut self) -> CoreResult<()> {
        if let Some(handle) = self.handle.take() {
            self.dap.stop_session(&handle)?;
        }
        Ok(())
    }
    fn sid(&self) -> CoreResult<&str> {
        self.handle
            .as_ref()
            .map(|h| h.session_id.as_str())
            .ok_or_else(|| invalid("Debug session closed"))
    }

    /// Revision changes on stepping, but not necessarily on console output,
    /// breakpoint verification or variable expansion. Version the full state.
    fn poll(&mut self, root: &Path, after: u64) -> CoreResult<Option<Frame>> {
        let now = self
            .dap
            .snapshot(self.sid()?)
            .ok_or_else(|| invalid("Missing debug snapshot"))?;
        if self.previous.as_ref() != Some(&now) {
            self.version += 1;
            self.previous = Some(now.clone());
        }
        if after == self.version {
            return Ok(None);
        }
        Ok(Some(Frame {
            version: self.version,
            snapshot: export(root, now),
        }))
    }

    fn control(
        &self,
        revision: u64,
        command: Control,
        resolve: &impl Fn(&str) -> CoreResult<PathBuf>,
    ) -> CoreResult<Value> {
        let sid = self.sid()?;
        let dap = &self.dap;
        if matches!(
            command,
            Control::Execution(_)
                | Control::Frame(_)
                | Control::SetVariable { .. }
                | Control::Inspect { .. }
                | Control::Variables(_)
                | Control::VariableJson { .. }
        ) && dap.snapshot(sid).is_none_or(|s| s.revision != revision)
        {
            return Err(invalid("Suspended frame changed"));
        }
        match command {
            Control::Resume => dap.continue_execution(sid)?,
            Control::Pause => dap.pause_execution(sid)?,
            Control::StepIn => dap.step_into(sid)?,
            Control::StepOut => dap.step_out(sid)?,
            Control::StepOver => dap.step_over(sid)?,
            Control::Thread(id) => dap.switch_thread(sid, id)?,
            Control::Frame(id) => dap.select_frame(sid, id)?,
            Control::Engine(native) => dap.select_debug_engine(sid, native)?,
            Control::Threads => return encode(dap.list_threads(sid)?),
            Control::Exceptions(mode) => dap.set_exception_breakpoints(sid, mode)?,
            Control::Breakpoints { file, mut points } => {
                check_points(&points)?;
                let path = resolve(source(Path::new(&file))?)?;
                for p in &mut points {
                    if p.file != Path::new(&file) {
                        return Err(invalid("Mismatched breakpoint file"));
                    }
                    p.file = path.clone();
                    p.verified = false;
                }
                let mut verified = dap.set_source_breakpoints(sid, &path, &points)?;
                for p in &mut verified {
                    if p.file != path {
                        return Err(invalid("Unexpected breakpoint file"));
                    }
                    p.file = PathBuf::from(&file);
                }
                return encode(verified);
            }
            Control::Command { revision, command } => {
                return encode(dap.debug_command(sid, revision, command)?);
            }
            Control::Execution(mut c) => {
                map_control(&mut c, |file| resolve(source(file)?))?;
                dap.execution_control(sid, c)?;
            }
            Control::Variables(parent) => return encode(dap.expand_variables(sid, parent)?),
            Control::VariableJson { parent, name } => {
                return encode(dap.variable_json(sid, parent, &name)?);
            }
            Control::Display(options) => dap.variable_display(sid, options)?,
            Control::Watches(items) => {
                watches(&items)?;
                dap.set_watches(sid, &items)?;
            }
            Control::Inspect { frame, expression } => {
                lookup(&expression)?;
                return encode(dap.hover_variable(sid, frame, &expression)?);
            }
            Control::SetVariable {
                parent,
                name,
                value,
            } => {
                let literal = serde_json::from_str::<Value>(&value)
                    .is_ok_and(|v| v.is_boolean() || v.is_number() || v.is_null() || v.is_string());
                if !literal
                    || value.len() > 4096
                    || name.len() > 1024
                    || name.chars().any(char::is_control)
                {
                    return Err(invalid("Expected a scalar debugger value"));
                }
                dap.set_variable(sid, parent, &name, &value)?;
            }
            Control::SourceMap(data) => dap.update_source_map(sid, data.as_bytes())?,
        }
        Ok(Value::Null)
    }
}

#[derive(Default)]
struct Registry {
    next: u64,
    sessions: BTreeMap<u64, Arc<Mutex<Active>>>,
}

#[derive(Default)]
pub(crate) struct NodeDebug(Mutex<Registry>);

impl NodeDebug {
    fn registry(&self) -> std::sync::MutexGuard<'_, Registry> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn dispatch(
        &self,
        root: &Path,
        service: &Arc<dyn DapService>,
        request: Request,
        resolve: impl Fn(&str) -> CoreResult<PathBuf>,
        configure: impl FnOnce(Launch) -> CoreResult<DebugSessionConfig>,
    ) -> CoreResult<Value> {
        match request {
            Request::Start(launch) => {
                launch.validate()?;
                let config = configure(launch)?;
                let mut registry = self.registry();
                if registry.sessions.len() >= 4 {
                    return Err(invalid("Debug session limit reached"));
                }
                let mut active = Active {
                    dap: service.clone(),
                    handle: Some(service.start_session(config)?),
                    version: 0,
                    previous: None,
                };
                let frame = active
                    .poll(root, 0)?
                    .ok_or_else(|| invalid("Missing initial debug snapshot"))?;
                registry.next += 1;
                let id = registry.next;
                let response = encode(Opened { id, frame })?;
                // An unreturnable open reply must not leave the debugger or
                // a forwarded device port alive until the pairing expires.
                let bytes = serde_json::to_vec(&response).map_err(crate::failed)?;
                if bytes.len() as u64 + 7 > crate::MAX_MESSAGE {
                    return Err(invalid("Initial debug state exceeds the frame limit"));
                }
                registry.sessions.insert(id, Arc::new(Mutex::new(active)));
                Ok(response)
            }
            Request::Stop { id } => {
                let session = self.registry().sessions.remove(&id);
                if let Some(active) = session {
                    active.lock().unwrap_or_else(|e| e.into_inner()).close()?;
                }
                Ok(Value::Null)
            }
            Request::Poll { id, .. } | Request::Control { id, .. } => {
                let session = self
                    .registry()
                    .sessions
                    .get(&id)
                    .cloned()
                    .ok_or_else(|| invalid("Unknown debug session"))?;
                let mut active = session.lock().unwrap_or_else(|e| e.into_inner());
                match request {
                    Request::Control {
                        revision, command, ..
                    } => active.control(revision, command, &resolve),
                    Request::Poll { after, .. } => encode(active.poll(root, after)?),
                    _ => unreachable!(),
                }
            }
        }
    }
}

#[cfg(feature = "server")]
pub(crate) fn handle(node: &crate::Node, args: Value) -> CoreResult<Value> {
    let request = serde_json::from_value(args).map_err(|_| invalid("Malformed debug request"))?;
    node.debug.dispatch(
        &node.root,
        &node.services.dap,
        request,
        |p| node.resolve(p),
        |launch| {
            let device = &node.services.device;
            if !device
                .list_devices()?
                .iter()
                .any(|d| d.id == launch.device && d.state == DeviceState::Online)
                || !device.list_processes(&launch.device)?.iter().any(|p| {
                    p.pid == launch.pid
                        && p.bundle_name.split(':').next() == Some(launch.bundle.as_str())
                })
            {
                return Err(invalid("Device or target application is no longer running"));
            }
            launch.config(&node.root, node.toolchain(), &|p| node.resolve(p))
        },
    )
}

#[cfg(test)]
mod tests;
