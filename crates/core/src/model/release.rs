use super::ModuleKind;
use std::{collections::BTreeMap, path::PathBuf};

/// An editable release rule file and the module options that reference it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Obfuscation {
    pub module: String,
    pub build_mode: String,
    pub enabled: bool,
    pub files: Vec<String>,
    /// Library rules applied by consumers, separate from this module's rules.
    pub consumer_files: Vec<String>,
    /// Index in files followed by consumer_files.
    pub selected: usize,
    pub rules: String,
    pub revision: String,
}

/// A module and target whose release rules were checked in the project service.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ReleaseModule {
    pub name: String,
    pub kind: ModuleKind,
    pub obfuscated: bool,
    pub directory: PathBuf,
    pub target: String,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ReleasePlan {
    pub product: String,
    pub build_mode: String,
    pub modules: Vec<ReleaseModule>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct ReleaseArchive {
    pub directory: PathBuf,
    pub product: String,
    pub bundle: String,
    pub permissions: Vec<String>,
    pub modules: Vec<String>,
    /// Only mapping files actually emitted by the selected build variant.
    pub mappings: BTreeMap<String, Vec<String>>,
    /// Signed `.app`, `.hap`, `.hsp` and `.har` files archived for this product.
    pub packages: Vec<PathBuf>,
    /// Unstripped native `.so` debug symbols archived for this product.
    pub symbols: Option<PathBuf>,
}

/// One archived release mapping set under `build/releases`, ready to bind in FaultLog.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct ArchivedRelease {
    pub batch: String,
    pub product: String,
    pub module: String,
    pub directory: PathBuf,
    pub source_map: Option<PathBuf>,
    pub name_cache: Option<PathBuf>,
    pub symbols: Option<PathBuf>,
    pub modified: u64,
}
