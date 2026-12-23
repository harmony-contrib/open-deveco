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

mod base64_opt {
    use base64::Engine as _;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(
        value: &Option<Vec<u8>>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        match value {
            Some(bytes) => {
                serializer.serialize_some(&base64::engine::general_purpose::STANDARD.encode(bytes))
            }
            None => serializer.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<Vec<u8>>, D::Error> {
        match Option::<String>::deserialize(deserializer)? {
            Some(text) => base64::engine::general_purpose::STANDARD
                .decode(text.as_bytes())
                .map(Some)
                .map_err(serde::de::Error::custom),
            None => Ok(None),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PackageEntry {
    pub name: String,
    pub size: u64,
    /// Solid archives such as gzip-compressed HAR have no per-file packed size.
    pub compressed: Option<u64>,
    pub children: Vec<PackageEntry>,
    pub preview: Option<String>,
    /// Decoded pixels or SVG markup for an image leaf in the archive.
    pub image: Option<Box<PackageImage>>,
    /// Non-overlapping ranges of an ABC or resources.index leaf. These are
    /// parts of this file, not child entries in the enclosing archive.
    pub binary: Option<Box<PackageBinary>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PackageImage {
    pub width: u32,
    pub height: u32,
    /// Straight RGBA pixels for raster images, base64 encoded on the wire.
    #[serde(with = "base64_opt")]
    pub rgba: Option<Vec<u8>>,
    pub svg: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum PackageDiffKind {
    Added,
    Removed,
    Grown,
    Shrunk,
    Unchanged,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PackageDiffEntry {
    /// Archive path, including a nested module package prefix in an APP.
    pub path: String,
    pub old_size: Option<u64>,
    pub new_size: Option<u64>,
    pub old_compressed: Option<u64>,
    pub new_compressed: Option<u64>,
}

impl PackageDiffEntry {
    pub fn delta(&self) -> i64 {
        self.new_size.unwrap_or(0) as i64 - self.old_size.unwrap_or(0) as i64
    }

    pub fn kind(&self) -> PackageDiffKind {
        match (self.old_size, self.new_size) {
            (None, Some(_)) => PackageDiffKind::Added,
            (Some(_), None) => PackageDiffKind::Removed,
            (Some(old), Some(new)) if new > old => PackageDiffKind::Grown,
            (Some(old), Some(new)) if new < old => PackageDiffKind::Shrunk,
            _ => PackageDiffKind::Unchanged,
        }
    }

    /// Percentage change against the old file size; new files have no baseline.
    pub fn percent_change(&self) -> Option<f64> {
        let old = self.old_size?;
        (old > 0).then(|| self.delta() as f64 * 100.0 / old as f64)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PackageComparison {
    pub old_name: String,
    pub new_name: String,
    pub old_archive_bytes: u64,
    pub new_archive_bytes: u64,
    pub entries: Vec<PackageDiffEntry>,
}

impl PackageComparison {
    /// Diff every leaf by archive path, sorted by size change from largest
    /// growth to largest reduction.
    pub fn between(old: &PackageAnalysisReport, new: &PackageAnalysisReport) -> Self {
        fn collect(
            entry: &PackageEntry,
            prefix: &str,
            out: &mut std::collections::BTreeMap<String, (u64, Option<u64>)>,
        ) {
            for child in &entry.children {
                let path = if prefix.is_empty() {
                    child.name.clone()
                } else {
                    format!("{prefix}/{}", child.name)
                };
                if child.children.is_empty() {
                    out.insert(path, (child.size, child.compressed));
                } else {
                    collect(child, &path, out);
                }
            }
        }
        let mut old_files = std::collections::BTreeMap::new();
        let mut new_files = std::collections::BTreeMap::new();
        collect(&old.root, "", &mut old_files);
        collect(&new.root, "", &mut new_files);
        let mut paths = old_files
            .keys()
            .chain(new_files.keys())
            .cloned()
            .collect::<Vec<_>>();
        paths.sort();
        paths.dedup();
        let mut entries = paths
            .into_iter()
            .map(|path| {
                let old = old_files.get(&path).copied();
                let new = new_files.get(&path).copied();
                PackageDiffEntry {
                    path,
                    old_size: old.map(|(size, _)| size),
                    new_size: new.map(|(size, _)| size),
                    old_compressed: old.and_then(|(_, packed)| packed),
                    new_compressed: new.and_then(|(_, packed)| packed),
                }
            })
            .collect::<Vec<_>>();
        entries.sort_by(|a, b| b.delta().cmp(&a.delta()).then_with(|| a.path.cmp(&b.path)));
        Self {
            old_name: old.root.name.clone(),
            new_name: new.root.name.clone(),
            old_archive_bytes: old.archive_bytes,
            new_archive_bytes: new.archive_bytes,
            entries,
        }
    }

    /// The largest growing `.abc` or `.so`; falls back to any growing entry.
    pub fn largest_growth(&self) -> Option<&PackageDiffEntry> {
        fn pick(entries: &[PackageDiffEntry], code_only: bool) -> Option<&PackageDiffEntry> {
            let mut best: Option<&PackageDiffEntry> = None;
            for entry in entries {
                if entry.delta() <= 0 {
                    continue;
                }
                if code_only {
                    let path = entry.path.to_ascii_lowercase();
                    if !path.ends_with(".abc") && !path.ends_with(".so") {
                        continue;
                    }
                }
                if best.is_none_or(|current| {
                    entry.delta() > current.delta()
                        || (entry.delta() == current.delta() && entry.path < current.path)
                }) {
                    best = Some(entry);
                }
            }
            best
        }
        pick(&self.entries, true).or_else(|| pick(&self.entries, false))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PackageProfile {
    /// The embedded profile CMS signature verified.
    pub signed: bool,
    pub profile_type: String,
    pub distribution_type: String,
    pub bundle_name: String,
    pub developer_id: String,
    pub app_identifier: String,
    pub apl: String,
    pub app_feature: String,
    pub issuer: String,
    pub uuid: String,
    pub version_name: String,
    pub version_code: Option<u64>,
    pub not_before: Option<u64>,
    pub not_after: Option<u64>,
    pub certificate: Option<CertificateInfo>,
    pub allowed_acls: Vec<String>,
    pub restricted_permissions: Vec<String>,
    pub capabilities: Vec<String>,
    pub device_id_type: String,
    pub device_ids: Vec<String>,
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
        profile: Option<Box<PackageProfile>>,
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
