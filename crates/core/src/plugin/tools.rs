//! Explicit user actions contributed by installed plugins and authorized by the host.
//! The UI holds IDs, never executable paths or native protocol data.
use crate::{DebugSessionSnapshot, SourceBreakpoint};
use std::path::{Path, PathBuf};
use std::sync::{Arc, atomic::AtomicBool};

#[derive(Clone, Debug)]
pub struct ToolAction {
    pub id: String,
    pub title: String,
    pub point: String,
    pub generation: u64,
    pub debugger: bool,
    pub test_cases: bool,
    pub test_coverage: bool,
    /// Native LCOV profiles always produce a coverage report.
    pub coverage_only: bool,
    pub test_debug: Option<super::TestTarget>,
    /// Authorized document.saved subscriptions of this in-process test provider.
    pub discovery_events: Vec<String>,
}

pub struct ToolRequest {
    pub id: String,
    pub generation: u64,
    pub workspace: PathBuf,
    pub operation: super::TestRequest,
    pub breakpoints: Vec<SourceBreakpoint>,
    pub cancelled: Arc<AtomicBool>,
}

pub enum ToolResult {
    Output(String),
    /// The program exited, possibly with a nonzero status. Transport errors
    /// and rejected grants remain errors of ToolService::run.
    External {
        stdout: String,
        stderr: String,
        success: bool,
        status: String,
    },
    Report(super::ToolReport),
    Debug(Box<DebugSessionSnapshot>),
}

pub trait ToolService: Send + Sync {
    /// Cheap immutable lookup. Must never start a process or read a file.
    fn actions(&self, _workspace: &Path) -> Vec<ToolAction> {
        Vec::new()
    }
    /// Execute a typed version-control operation against the current workspace.
    fn vcs(
        &self,
        _workspace: &Path,
        _request: super::vcs::Request,
    ) -> Result<super::vcs::Response, String> {
        Err("VCS unavailable".into())
    }
    /// Run on a worker. Recheck the grant and selected workspace before execution.
    fn run(&self, _request: ToolRequest) -> Result<ToolResult, String> {
        Err("Plugin tools unavailable".into())
    }
}

pub struct NoTools;
impl ToolService for NoTools {}
