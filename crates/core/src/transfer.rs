//! Cross-project asset exchange. Review contains paths and conflict previews only.
//! The project service re-reads inputs and destinations when applying a review.
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProjectTransfer {
    ExportModule {
        module: String,
        destination: PathBuf,
    },
    ExportAppScope {
        destination: PathBuf,
    },
    ImportModule {
        source: PathBuf,
        name: String,
    },
    ImportAppScope {
        source: PathBuf,
    },
    ImportPcid {
        sources: Vec<PathBuf>,
        modules: Vec<String>,
    },
    MigrateToOhpm,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransferConflict {
    pub file: PathBuf,
    pub key: String,
    pub current: String,
    pub incoming: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransferChoice {
    Current,
    Incoming,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransferReview {
    pub request: ProjectTransfer,
    pub revision: String,
    pub files: Vec<PathBuf>,
    pub conflicts: Vec<TransferConflict>,
    pub capabilities: Vec<(String, Vec<String>)>,
    /// Generated directories to move alongside the backup (original, destination).
    pub archived_outputs: Vec<(PathBuf, PathBuf)>,
    pub backup: Option<PathBuf>,
    pub install_dependencies: bool,
    pub module_name: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransferReport {
    pub files: Vec<PathBuf>,
    pub backup: Option<PathBuf>,
    pub install_dependencies: bool,
}
