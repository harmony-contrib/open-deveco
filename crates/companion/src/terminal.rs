//! Connection-scoped PTYs. Ghostty calls these methods from the UI thread,
//! so a remote terminal owns a blocking worker and bounded local queues.
mod pump;
#[cfg(feature = "server")]
mod server;
#[cfg(feature = "server")]
pub(crate) use server::{NodeTerminals, handle};

use base64::prelude::*;
use open_deveco_core::{
    CoreError, CoreResult, TerminalLaunch, TerminalService, TerminalTarget, ToolchainSettings,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

const MAX_SESSIONS: usize = 16;
const MAX_PRESETS: usize = 128;
const MAX_BYTES: usize = 1024 * 1024;
type Environment = BTreeMap<String, String>;

fn invalid(reason: &str) -> CoreError {
    CoreError::InvalidInput(reason.into())
}

fn disconnected() -> CoreError {
    CoreError::ProcessFailed("Companion terminal disconnected".into())
}

fn decode(encoded: &str) -> CoreResult<Vec<u8>> {
    if encoded.len() > MAX_BYTES.div_ceil(3) * 4 {
        return Err(invalid("Terminal frame exceeds the limit"));
    }
    BASE64_STANDARD
        .decode(encoded)
        .ok()
        .filter(|bytes| bytes.len() <= MAX_BYTES)
        .ok_or_else(|| invalid("Invalid terminal frame"))
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Size {
    cols: u16,
    rows: u16,
}

impl Size {
    fn validate(self) -> CoreResult<Self> {
        if (1..=4096).contains(&self.cols) && (1..=4096).contains(&self.rows) {
            Ok(self)
        } else {
            Err(invalid("Invalid terminal dimensions"))
        }
    }
}

fn valid_preset(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && !name.starts_with('-')
        && !matches!(name, "." | "..")
        && !name.contains(['/', '\\', ':'])
        && !name.chars().any(char::is_control)
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Program {
    Default,
    /// A basename from the node's installed shell list, never a client path.
    Preset(String),
    Hdc(String),
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Open {
    directory: String,
    program: Program,
    size: Size,
    environment: Environment,
}

impl Open {
    fn from_launch(directory: String, launch: TerminalLaunch<'_>) -> CoreResult<Self> {
        let program = match launch.target {
            TerminalTarget::Local(None) => Program::Default,
            TerminalTarget::Local(Some(path)) => Program::Preset(
                path.file_name()
                    .and_then(|n| n.to_str())
                    .ok_or_else(|| invalid("Invalid terminal preset"))?
                    .into(),
            ),
            TerminalTarget::Hdc(device) => Program::Hdc(device.into()),
        };
        let request = Self {
            directory,
            program,
            size: Size {
                cols: launch.cols,
                rows: launch.rows,
            },
            environment: launch.environment.clone(),
        };
        request.validate()?;
        Ok(request)
    }

    fn validate(&self) -> CoreResult<()> {
        self.size.validate()?;
        if self.directory.len() > 4096 || self.directory.chars().any(char::is_control) {
            return Err(invalid("Invalid terminal directory"));
        }
        match &self.program {
            Program::Preset(name) if !valid_preset(name) => {
                return Err(invalid("Invalid terminal preset"));
            }
            Program::Hdc(id)
                if id.is_empty()
                    || id.len() > 256
                    || id.starts_with('-')
                    || id.chars().any(|c| c.is_control() || c.is_whitespace()) =>
            {
                return Err(invalid("Invalid terminal device"));
            }
            _ => (),
        }
        // In particular, never forward the tablet's PATH, loading hooks,
        // credential environment or toolchain configuration.
        for (name, value) in &self.environment {
            if !matches!(name.as_str(), "TERM" | "COLORTERM" | "LANG" | "LC_CTYPE")
                || value.len() > 128
                || !value
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"-_.@".contains(&c))
            {
                return Err(invalid(
                    "Only terminal and locale variables may be forwarded",
                ));
            }
        }
        Ok(())
    }
}

// Deliberately no Debug implementation: the payload can contain typed secrets.
#[derive(Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "camelCase", deny_unknown_fields)]
enum Request {
    Shells,
    Open(Open),
    Pump {
        id: u64,
        sequence: u64,
        input: String,
        resize: Option<Size>,
    },
    Close {
        id: u64,
    },
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Reply {
    Shells(Vec<String>),
    Opened(u64),
    Output(Option<String>),
    Closed,
}

#[derive(Clone)]
enum Session {
    Local(Arc<dyn TerminalService>, u64),
    Remote(Arc<pump::Pipe>),
}

impl Session {
    fn close(self) -> CoreResult<()> {
        match self {
            Self::Local(service, id) => service.close_session(id),
            Self::Remote(pipe) => {
                pipe.stop();
                Ok(())
            }
        }
    }
}

#[derive(Default)]
struct Registry {
    generation: u64,
    presets: Vec<PathBuf>,
    next: u64,
    entries: BTreeMap<u64, Session>,
}

#[derive(Default)]
pub(crate) struct Terminals(Mutex<Registry>);

impl Terminals {
    fn registry(&self) -> std::sync::MutexGuard<'_, Registry> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    // Pairing runs off the UI thread. Reading the presets menu stays local
    // even when the node is slow, busy or currently opening another PTY.
    pub(crate) fn discover(&self, connection: &crate::Connection) -> CoreResult<()> {
        let generation = self.registry().generation;
        let Reply::Shells(names) = connection.call("terminal", &Request::Shells)? else {
            return Err(disconnected());
        };
        if names.len() > MAX_PRESETS || names.iter().any(|s| !valid_preset(s)) {
            return Err(invalid("Invalid terminal presets"));
        }
        let mut registry = self.registry();
        if registry.generation != generation {
            return Err(disconnected());
        }
        registry.presets = names.into_iter().map(PathBuf::from).collect();
        Ok(())
    }

    pub(crate) fn disconnect(&self) {
        let mut registry = self.registry();
        registry.presets.clear();
        registry.generation = registry.generation.wrapping_add(1);
        registry.entries.retain(|_, session| match session {
            Session::Local(..) => true,
            Session::Remote(pipe) => {
                pipe.stop();
                false
            }
        });
    }

    fn attach(&self, generation: u64, session: Session) -> CoreResult<u64> {
        let mut registry = self.registry();
        if registry.generation != generation || registry.entries.len() >= MAX_SESSIONS {
            drop(registry);
            session.close()?;
            return Err(invalid(
                "Terminal connection changed or session limit reached",
            ));
        }
        registry.next += 1;
        let id = registry.next;
        registry.entries.insert(id, session);
        Ok(id)
    }

    fn get(&self, id: u64) -> CoreResult<Session> {
        self.registry()
            .entries
            .get(&id)
            .cloned()
            .ok_or_else(disconnected)
    }
}

impl Drop for Terminals {
    fn drop(&mut self) {
        let registry = self.0.get_mut().unwrap_or_else(|e| e.into_inner());
        for (_, session) in std::mem::take(&mut registry.entries) {
            let _ = session.close();
        }
    }
}

impl TerminalService for crate::Client {
    fn name(&self) -> &'static str {
        "companion-terminal"
    }

    fn shells(&self) -> Vec<PathBuf> {
        if self.connection().is_ok() {
            return self.terminals.registry().presets.clone();
        }
        self.local_terminal
            .as_ref()
            .map(|local| local.shells())
            .unwrap_or_default()
    }

    fn open_session(
        &self,
        cwd: &Path,
        shell: Option<&Path>,
        cols: u16,
        rows: u16,
    ) -> CoreResult<u64> {
        self.open_session_with_env(cwd, shell, cols, rows, &Environment::new())
    }

    fn open_session_with_env(
        &self,
        cwd: &Path,
        shell: Option<&Path>,
        cols: u16,
        rows: u16,
        env: &Environment,
    ) -> CoreResult<u64> {
        self.open_terminal(TerminalLaunch {
            cwd,
            target: TerminalTarget::Local(shell),
            environment: env,
            cols,
            rows,
            toolchain: &ToolchainSettings::default(),
        })
    }

    fn open_terminal(&self, launch: TerminalLaunch<'_>) -> CoreResult<u64> {
        let generation = {
            let registry = self.terminals.registry();
            if registry.entries.len() >= MAX_SESSIONS {
                return Err(invalid("Terminal session limit reached"));
            }
            registry.generation
        };
        let session = match self.connection() {
            Ok(connection) => {
                let open = Open::from_launch(connection.relative(launch.cwd)?, launch)?;
                let pipe = pump::start(open, move |request| connection.call("terminal", &request))?;
                Session::Remote(pipe)
            }
            Err(error) => {
                let service = self.local_terminal.as_ref().ok_or(error)?;
                Session::Local(service.clone(), service.open_terminal(launch)?)
            }
        };
        self.terminals.attach(generation, session)
    }

    fn write_input(&self, id: u64, data: &[u8]) -> CoreResult<()> {
        match self.terminals.get(id)? {
            Session::Local(service, id) => service.write_input(id, data),
            Session::Remote(pipe) => pipe.write(data),
        }
    }

    fn resize_session(&self, id: u64, cols: u16, rows: u16) -> CoreResult<()> {
        match self.terminals.get(id)? {
            Session::Local(service, id) => service.resize_session(id, cols, rows),
            Session::Remote(pipe) => pipe.resize(Size { cols, rows }.validate()?),
        }
    }

    fn drain_output(&self, id: u64) -> CoreResult<Option<Vec<u8>>> {
        match self.terminals.get(id) {
            Ok(Session::Local(service, id)) => service.drain_output(id),
            Ok(Session::Remote(pipe)) => pipe.drain(),
            Err(_) => Ok(None),
        }
    }

    fn close_session(&self, id: u64) -> CoreResult<()> {
        let session = self.terminals.registry().entries.remove(&id);
        session.map_or(Ok(()), Session::close)
    }
}

#[cfg(test)]
mod tests;
