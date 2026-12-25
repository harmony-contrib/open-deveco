//! Device inspection, application sandbox and local download handles.
use crate::{CoreResult, HiLogEntry};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SandboxFile {
    pub path: String,
    pub preferences: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SandboxDbTable {
    pub name: String,
    pub columns: Vec<(String, String)>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SandboxQueryResult {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<String>>,
    pub total: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SandboxCellText {
    pub text: String,
    pub offset: usize,
    pub total_bytes: usize,
    pub truncated: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreferencesEntry {
    pub key: String,
    pub kind: String,
    pub value: String,
    pub editable: bool,
}

/// One explicit decision for all colliding paths in the inspected selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DownloadChoice {
    Skip,
    KeepBoth,
    Replace,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DownloadResult {
    pub saved: usize,
    pub skipped: usize,
    pub renamed: Vec<std::path::PathBuf>,
    pub failures: Vec<String>,
}

/// Opaque, immutable plan bound to the selected target, application and folder.
pub trait DeviceDownload: Send + Sync {
    fn conflicts(&self) -> &[std::path::PathBuf];
    fn can_replace(&self) -> bool;
    fn save(&self, choice: DownloadChoice) -> CoreResult<DownloadResult>;
}

/// Device File Browser for one debuggable application on one device.
/// Paths are absolute within the debug mount and must remain under this base.
pub const DEBUG_FILES_ROOT: &str = "/data/storage/el2/base";

pub trait DebugFiles: Send + Sync {
    fn list(&self, dir: &str) -> CoreResult<Vec<crate::DeviceFileEntry>>;
    fn mkdir(&self, path: &str) -> CoreResult<()>;
    fn preview(&self, path: &str) -> CoreResult<crate::DeviceFilePreview>;
    fn download(&self, path: &str, local: &std::path::Path, directory: bool) -> CoreResult<()>;
    /// A version for one regular file. None means the name was free.
    fn version(&self, path: &str) -> CoreResult<Option<String>>;
    /// Replace only the version the user confirmed. Directories must be new.
    fn upload(&self, local: &std::path::Path, path: &str, replace: Option<&str>) -> CoreResult<()>;
    fn save(&self, path: &str, original: &str, text: &str) -> CoreResult<()>;
    fn rename(&self, path: &str, name: &str) -> CoreResult<()>;
    fn chmod(&self, path: &str, mode: u16) -> CoreResult<()>;
    /// Requires explicit user confirmation for recursive deletion.
    fn delete(&self, path: &str, recursive: bool) -> CoreResult<()>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PreferenceChange {
    Insert(PreferencesEntry),
    Delete(PreferencesEntry),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DatabaseChange {
    Statement(String),
    Cell {
        table: String,
        row: usize,
        column: usize,
        value: String,
    },
}

/// Queries always run on an isolated snapshot, including committed WAL frames.
/// Explicit writes require a live debugger connection and invalidate the snapshot.
pub trait SandboxDatabase: Send + Sync {
    fn write(&self, _change: DatabaseChange) -> CoreResult<usize> {
        Err(crate::CoreError::NotImplemented("Database write"))
    }
    fn export(&self, _sql: &str, _json: bool) -> CoreResult<String> {
        Err(crate::CoreError::NotImplemented("Database export"))
    }
    fn tables(&self) -> &[SandboxDbTable];
    fn query(&self, sql: &str, offset: usize, limit: usize) -> CoreResult<SandboxQueryResult>;
    /// Read a bounded UTF-8 page of a single cell value without splitting multi-byte characters.
    fn cell_text(
        &self,
        _sql: &str,
        _row: usize,
        _column: usize,
        _offset: usize,
        _limit: usize,
    ) -> CoreResult<Option<SandboxCellText>> {
        Ok(None)
    }
}

pub trait AppInspection: Send + Sync {
    fn change_preference(
        &self,
        _path: &str,
        _change: PreferenceChange,
    ) -> CoreResult<Vec<PreferencesEntry>> {
        Err(crate::CoreError::NotImplemented("Preferences write"))
    }
    fn files(&self) -> &[SandboxFile];
    fn database(&self, path: &str) -> CoreResult<Arc<dyn SandboxDatabase>>;
    fn preferences(&self, path: &str) -> CoreResult<Vec<PreferencesEntry>>;
    fn set_preference(
        &self,
        path: &str,
        original: &PreferencesEntry,
        value: &str,
    ) -> CoreResult<Vec<PreferencesEntry>>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NetworkPhaseKind {
    Queue,
    Dns,
    Connect,
    Tls,
    Send,
    Wait,
    Download,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetworkPhase {
    pub kind: NetworkPhaseKind,
    /// Relative to the start of this request, not the recording origin.
    pub offset_ms: u64,
    pub duration_ms: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NetworkCaptureEntry {
    /// A later item with the same ID replaces this row within one capture.
    /// Standalone HiLog records have no ID.
    pub request_id: Option<u64>,
    pub complete: bool,
    pub phases: Vec<NetworkPhase>,
    pub error: String,
    pub start_ms: u64,
    pub duration_ms: u64,
    pub method: String,
    pub url: String,
    pub status: u16,
    pub request_headers: String,
    pub response_headers: String,
    pub request_body: String,
    pub response_body: String,
}

/// Dedicated reader. Dropping it must not interrupt the ordinary HiLog panel.
pub trait NetworkLog: Send + Sync {
    fn drain(&self) -> CoreResult<Vec<HiLogEntry>>;
}

pub trait NetworkCapture: Send + Sync {
    fn drain(&self) -> CoreResult<Vec<NetworkCaptureEntry>>;
}

/// Internal protocol stream between the debug transport and the profiler.
/// Payloads here are unsanitized. Never log these or expose them to a view.
pub enum InspectorPacket {
    Event(serde_json::Value),
    Body {
        request_id: u64,
        response: bool,
        content: String,
    },
}

/// One explicitly selected app. Drop releases the Inspector and port forward.
pub trait InspectorNetwork: Send {
    /// Wait briefly for one event, returning None on idle.
    fn poll(&mut self) -> CoreResult<Option<InspectorPacket>>;
    /// Queue a bounded, asynchronous body read. The local ID distinguishes
    /// individual redirect hops even if the backend reuses its request ID.
    fn fetch_body(&mut self, id: &str, request_id: u64, response: bool) -> CoreResult<()>;
}
