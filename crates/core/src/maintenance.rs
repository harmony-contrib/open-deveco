//! Desktop-wide operations are implemented by the host, independent of projects.
use crate::CoreResult;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum UpdateChannel {
    #[default]
    Stable,
    Preview,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MaintenanceSettings {
    pub automatic: bool,
    pub channel: UpdateChannel,
    pub ignored_version: Option<String>,
    pub show_memory: bool,
    pub memory_warning_mb: u32,
}
impl Default for MaintenanceSettings {
    fn default() -> Self {
        Self {
            automatic: false,
            channel: UpdateChannel::Stable,
            ignored_version: None,
            show_memory: false,
            memory_warning_mb: 2048,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppUpdateInfo {
    pub version: String,
    pub notes: String,
    pub url: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiagnosticBundle {
    pub path: PathBuf,
    pub files: usize,
    pub bytes: u64,
}

/// A host can only profile its own IDE process. The caller must ask first.
pub trait MemorySnapshot: Send + Sync {
    /// Run off the UI thread. Return the saved local file or None on cancellation.
    fn capture(&self, cancel: &std::sync::atomic::AtomicBool) -> CoreResult<Option<PathBuf>>;
}

/// Calling code schedules blocking file and network operations off the UI thread.
pub trait AppMaintenanceService: Send + Sync {
    fn check_update(
        &self,
        channel: UpdateChannel,
        http_proxy: &str,
    ) -> CoreResult<Option<AppUpdateInfo>>;
    fn recent_errors(&self, limit: usize) -> CoreResult<Vec<String>>;
    fn export_bundle(&self, enabled_plugins: &[(String, String)]) -> CoreResult<DiagnosticBundle>;
    /// Consume the previous session's notice once, keeping the report on disk.
    fn take_crash_report(&self) -> Option<PathBuf>;
    fn memory_bytes(&self) -> Option<u64>;
    fn memory_snapshot(&self) -> Option<&dyn MemorySnapshot> {
        None
    }
}
