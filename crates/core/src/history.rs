//! Local History is scoped to a physical project root, independent of Git.
use crate::FileEncoding;

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Kind {
    Text,
    Binary,
    Directory,
}

/// Metadata only. Revisions of a single directory change share a change ID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Revision {
    pub id: i64,
    pub change_id: i64,
    pub path: String,
    pub kind: Kind,
    /// Encoding used to decode text revision bytes. `None` means legacy
    /// UTF-8 history rows.
    pub encoding: Option<FileEncoding>,
    pub timestamp_ms: i64,
    pub byte_len: usize,
    pub label: Option<String>,
    pub deletion: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Timeline {
    pub days: u16,
    pub revisions: Vec<Revision>,
}

/// Text is supplied only for the selected text revision. A missing file and
/// an existing empty file must never be conflated when confirming a revert.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preview {
    pub revision: Revision,
    pub exists: bool,
    pub text: Option<String>,
    pub current: Option<String>,
}

/// A patch compares the selected change to disk. A rollback also considers
/// later changes in this history scope, once per affected path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReviewMode {
    Rollback,
    Patch,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Review {
    pub root: std::path::PathBuf,
    pub scope: String,
    pub directory: bool,
    pub selected: i64,
    pub mode: ReviewMode,
    pub changes: Vec<i64>,
    /// Only actual differences. Bodies are loaded on explicit review only.
    pub files: Vec<Preview>,
}
