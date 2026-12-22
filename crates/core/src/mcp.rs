//! UI-facing controls for a single, explicitly enabled workspace server.
//! No transport objects or bearer credentials are stored in settings.

use crate::{CoreResult, Diagnostic, ProjectInfo, RunConfigurations};
use std::{collections::BTreeSet, path::PathBuf, sync::Arc};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub enabled: bool,
    pub port: u16,
    pub hidden: BTreeSet<String>,
    pub allow: BTreeSet<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: false,
            port: 64342,
            hidden: BTreeSet::new(),
            allow: BTreeSet::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tool {
    pub group: &'static str,
    pub name: &'static str,
    pub requires_approval: bool,
}

/// Collected on the UI thread only when a request needs live editor state.
#[derive(Default)]
pub struct View {
    pub editors: Vec<PathBuf>,
    pub active: Option<PathBuf>,
    pub profiles: Option<RunConfigurations>,
    pub diagnostics: Vec<Diagnostic>,
    pub build_log: Vec<String>,
    pub busy: bool,
    pub debug_session: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Approval {
    pub id: u64,
    pub tool: &'static str,
    pub details: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Audit {
    pub tool: &'static str,
    pub arguments: String,
    pub elapsed_ms: u64,
    pub outcome: Outcome,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Succeeded,
    Failed,
    Denied,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transport {
    Stdio,
    Http,
}

/// An approved operation on an already open buffer. The UI compares both
/// the current project and the exact previous contents before committing.
#[derive(Clone)]
pub struct EditorRequest {
    pub root: PathBuf,
    pub path: PathBuf,
    pub replacement: Option<(String, String)>,
}

pub type EditorHandler<'a> = dyn FnMut(EditorRequest) -> Result<String, String> + 'a;

pub trait Session: Send + Sync {
    fn port(&self) -> u16;
    /// Returns the requested snippet only in response to an explicit copy action.
    fn snippet(&self, client: &str, transport: Transport) -> CoreResult<String>;
    fn poll(&self, view: &mut dyn FnMut() -> View) -> (Option<Approval>, Vec<Audit>);
    fn poll_editor(&self, _handle: &mut EditorHandler<'_>) {}
    fn decide(&self, id: u64, permit: bool);
    fn stop(&self);
}

/// A turn-local MCP bridge. It shares tool validation with the server but
/// never opens a port or inherits authorization granted to other clients.
pub trait AgentSession: Send + Sync {
    fn tools(&self) -> Vec<crate::ai::McpTool>;
    fn call(
        &self,
        name: &str,
        arguments: &str,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> CoreResult<String>;
    fn poll(&self, view: &mut dyn FnMut() -> View) -> Option<Approval>;
    fn poll_editor(&self, _handle: &mut EditorHandler<'_>) {}
    fn decide(&self, id: u64, permit: bool);
    fn stop(&self);
}

pub trait Service: Send + Sync {
    fn agent(
        &self,
        _project: ProjectInfo,
        _hidden: BTreeSet<String>,
    ) -> CoreResult<Arc<dyn AgentSession>> {
        Err(crate::CoreError::NotImplemented("agent workspace tools"))
    }
    fn clients(&self) -> Vec<&'static str>;
    fn tools(&self) -> Vec<Tool>;
    fn start(&self, project: ProjectInfo, settings: Settings) -> CoreResult<Arc<dyn Session>>;
}
