//! Handles are bound to one debug application and never expose host file paths.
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreferencesEntry {
    pub key: String,
    pub kind: String,
    pub value: String,
    pub editable: bool,
}

/// A single read-only snapshot, including any committed WAL frames.
pub trait SandboxDatabase: Send + Sync {
    fn tables(&self) -> &[SandboxDbTable];
    fn query(&self, sql: &str, offset: usize, limit: usize) -> CoreResult<SandboxQueryResult>;
}

pub trait AppInspection: Send + Sync {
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetworkCaptureEntry {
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
