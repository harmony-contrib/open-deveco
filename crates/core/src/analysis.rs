//! Read-only build and archive data shared with the workbench.
use crate::CertificateInfo;
use std::path::PathBuf;

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BuildTaskTiming {
    pub module: String,
    pub task: String,
    pub category: String,
    pub elapsed_ms: u64,
    pub cached: bool,
    /// Absent for output which only reports a duration.
    pub start_ms: Option<u64>,
    pub thread: String,
    /// Worker spans are visible on the timeline but excluded from task totals.
    pub nested: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BuildAnalysis {
    pub name: String,
    pub finished: String,
    pub command: String,
    pub versions: Vec<(String, String)>,
    pub success: bool,
    pub elapsed_ms: u64,
    pub tasks: Vec<BuildTaskTiming>,
    pub logs: Vec<(String, String)>,
    pub artifact: Option<PathBuf>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PackageEntry {
    pub name: String,
    pub size: u64,
    /// Solid archives such as gzip-compressed HAR have no per-file packed size.
    pub compressed: Option<u64>,
    pub children: Vec<PackageEntry>,
    pub preview: Option<String>,
    /// Non-overlapping ranges of an ABC or resources.index leaf. These are
    /// parts of this file, not child entries in the enclosing archive.
    pub binary: Option<Box<PackageBinary>>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum PackageBinary {
    Layout {
        version: String,
        sections: Vec<PackageSection>,
    },
    UnsupportedOrMalformed,
    InspectionLimit,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PackageSection {
    pub kind: PackageSectionKind,
    pub bytes: u64,
    pub records: Option<u64>,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub enum PackageSectionKind {
    Header,
    ClassIndex,
    LineNumberIndex,
    LiteralIndex,
    RegionHeaders,
    SymbolIndexes,
    Foreign,
    BytecodeAndData,
    Qualifiers,
    ResourceIds,
    ResourceOffsets,
    ResourceValues,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ModuleSummary {
    pub name: String,
    pub bundle: String,
    pub devices: Vec<String>,
    pub abilities: Vec<String>,
    pub permissions: Vec<String>,
    pub min_api: Option<u64>,
    pub patch_version: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum PackageSignature {
    Unsigned,
    Invalid(String),
    Verified {
        version: u32,
        algorithm: String,
        certificates: Vec<CertificateInfo>,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PackageAnalysisReport {
    pub archive_bytes: u64,
    pub root: PackageEntry,
    /// Uncompressed leaf bytes grouped across modules.
    pub categories: std::collections::BTreeMap<String, u64>,
    pub modules: Vec<ModuleSummary>,
    pub signatures: Vec<(String, PackageSignature)>,
    pub warnings: Vec<String>,
}
