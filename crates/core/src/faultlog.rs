use crate::FaultLogSummary;
use std::path::PathBuf;

/// One stack entry. Locations are one-based and only verified workspace files can be opened.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CrashStackFrame {
    pub raw: String,
    pub symbol: Option<String>,
    pub module: String,
    pub file: Option<PathBuf>,
    pub line: Option<u32>,
    pub column: Option<u32>,
    pub in_project: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SymbolicatedFaultLog {
    pub summary: FaultLogSummary,
    pub process: String,
    pub reason: String,
    pub frames: Vec<CrashStackFrame>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct FaultLogOptions {
    pub file_name: String,
    pub source_map: Option<PathBuf>,
    pub name_cache: Option<PathBuf>,
    pub symbol_dir: Option<PathBuf>,
    pub cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
}
