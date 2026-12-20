//! PTY identifiers on the wire are scoped to one authenticated node.
//! The desktop's actual backend handles never cross the connection.
use super::*;
use open_deveco_core::DeviceState;
use serde_json::Value;

struct Active {
    service: Arc<dyn TerminalService>,
    backend: Option<u64>,
    sequence: u64,
}

impl Active {
    fn close(&mut self) -> CoreResult<()> {
        if let Some(id) = self.backend.take() {
            self.service.close_session(id)?;
        }
        Ok(())
    }
}

impl Drop for Active {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

#[derive(Default)]
struct Registry {
    next: u64,
    opening: usize,
    sessions: BTreeMap<u64, Arc<Mutex<Active>>>,
}

#[derive(Default)]
pub(crate) struct NodeTerminals(Mutex<Registry>);

impl NodeTerminals {
    fn registry(&self) -> std::sync::MutexGuard<'_, Registry> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(super) fn dispatch(
        &self,
        service: &Arc<dyn TerminalService>,
        request: Request,
        open: impl FnOnce(Open) -> CoreResult<u64>,
    ) -> CoreResult<Reply> {
        match request {
            Request::Shells => {
                let mut names = Vec::new();
                for path in service.shells() {
                    if let Some(name) = path.file_name().and_then(|file| file.to_str())
                        && valid_preset(name)
                        && !names.iter().any(|n| n == name)
                    {
                        names.push(name.to_owned());
                        if names.len() == MAX_PRESETS {
                            break;
                        }
                    }
                }
                Ok(Reply::Shells(names))
            }
            Request::Open(config) => {
                config.validate()?;
                {
                    let mut registry = self.registry();
                    if registry.sessions.len() + registry.opening >= MAX_SESSIONS {
                        return Err(invalid("Terminal session limit reached"));
                    }
                    registry.opening += 1;
                }
                // Discovering a device or spawning a shell must not block
                // input and close requests for existing sessions.
                let result = open(config);
                let mut registry = self.registry();
                registry.opening -= 1;
                let backend = result.map_err(|_| disconnected())?;
                registry.next += 1;
                let id = registry.next;
                registry.sessions.insert(
                    id,
                    Arc::new(Mutex::new(Active {
                        service: service.clone(),
                        backend: Some(backend),
                        sequence: 0,
                    })),
                );
                Ok(Reply::Opened(id))
            }
            Request::Pump {
                id,
                sequence,
                input,
                resize,
            } => {
                let input = decode(&input)?;
                let resize = resize.map(Size::validate).transpose()?;
                let handle = self
                    .registry()
                    .sessions
                    .get(&id)
                    .cloned()
                    .ok_or_else(disconnected)?;
                let mut active = handle.lock().unwrap_or_else(|e| e.into_inner());
                let backend = active.backend.ok_or_else(disconnected)?;
                if active.sequence.checked_add(1) != Some(sequence) {
                    return Err(invalid("Out of order terminal frame"));
                }
                active.sequence = sequence;
                if let Some(size) = resize {
                    active
                        .service
                        .resize_session(backend, size.cols, size.rows)
                        .map_err(|_| disconnected())?;
                }
                if !input.is_empty() {
                    active
                        .service
                        .write_input(backend, &input)
                        .map_err(|_| disconnected())?;
                }
                let bytes = active
                    .service
                    .drain_output(backend)
                    .map_err(|_| disconnected())?;
                if bytes.as_ref().is_some_and(|data| data.len() > MAX_BYTES) {
                    return Err(invalid("Terminal output exceeds the limit"));
                }
                Ok(Reply::Output(bytes.map(|v| BASE64_STANDARD.encode(v))))
            }
            Request::Close { id } => {
                let removed = self.registry().sessions.remove(&id);
                if let Some(handle) = removed {
                    handle
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .close()
                        .map_err(|_| disconnected())?;
                }
                Ok(Reply::Closed)
            }
        }
    }
}

fn open(node: &crate::Node, config: Open) -> CoreResult<u64> {
    let cwd = node.resolve(&config.directory)?;
    if !cwd.is_dir() {
        return Err(invalid("Terminal directory unavailable"));
    }
    let service = &node.services.terminal;
    let shell;
    let target = match config.program {
        Program::Default => TerminalTarget::Local(None),
        Program::Preset(ref preset) => {
            shell = service
                .shells()
                .into_iter()
                .find(|p| p.file_name().and_then(|n| n.to_str()) == Some(preset.as_str()))
                .ok_or_else(|| invalid("Unavailable terminal preset"))?;
            TerminalTarget::Local(Some(&shell))
        }
        Program::Hdc(ref device) => {
            if !node
                .services
                .device
                .list_devices()?
                .iter()
                .any(|d| d.id == *device && d.state == DeviceState::Online)
            {
                return Err(invalid("Unavailable terminal device"));
            }
            TerminalTarget::Hdc(device)
        }
    };
    service.open_terminal(TerminalLaunch {
        cwd: &cwd,
        target,
        cols: config.size.cols,
        rows: config.size.rows,
        environment: &config.environment,
        toolchain: &node.toolchain(),
    })
}

pub(crate) fn handle(node: &crate::Node, args: Value) -> CoreResult<Value> {
    let request =
        serde_json::from_value(args).map_err(|_| invalid("Malformed terminal request"))?;
    let reply = node
        .terminals
        .dispatch(&node.services.terminal, request, |config| {
            open(node, config)
        })?;
    serde_json::to_value(reply)
        .map_err(|_| CoreError::Internal("Cannot encode terminal result".into()))
}
