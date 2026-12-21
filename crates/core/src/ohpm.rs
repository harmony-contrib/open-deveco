//! Operations which require a separate, explicit package-manager confirmation.
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Pack,
    Publish,
    Audit,
    CacheClean,
    Frozen,
}

/// User-entered settings only. Never store credentials or rc contents here.
#[derive(Clone, PartialEq, Eq)]
pub struct ToolRequest {
    pub workspace: PathBuf,
    pub module: PathBuf,
    pub tool: Tool,
    /// Optional output directory for Pack, required local HAR or advisories file otherwise.
    pub file: Option<PathBuf>,
    pub registry: Option<String>,
    pub tag: String,
    pub cli: Option<PathBuf>,
    pub proxy: Option<String>,
}

/// The runner re-derives this snapshot immediately before applying the user's decision.
#[derive(Clone, PartialEq, Eq)]
pub struct Plan {
    pub request: ToolRequest,
    pub target: PathBuf,
    pub details: Vec<String>,
    pub fingerprint: [u8; 32],
}
