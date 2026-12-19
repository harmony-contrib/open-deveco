//! Host-owned kit metadata and preview contracts. No generated SDK code.
use crate::{ProjectInfo, TextPosition, WorkspaceEdit};
use serde::Deserialize;
use std::{collections::BTreeMap, path::PathBuf};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KitCatalog {
    pub groups: Vec<KitGroup>,
    pub partners: Vec<PartnerSdk>,
    pub declaration_roots: Vec<PathBuf>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KitGroup {
    pub name: String,
    pub hms: bool,
    pub exports: Vec<String>,
    pub snippets: Vec<KitSnippet>,
}

/// A declarative template. Only explicitly marked component templates are
/// placed inside build(). Other examples are inserted as component members.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct KitSnippet {
    pub kit: String,
    pub name: String,
    pub symbol: String,
    pub member: String,
    pub code: String,
    pub component: bool,
    pub since: u32,
    pub max_api: Option<u32>,
    pub devices: Vec<String>,
    pub permissions: Vec<String>,
    /// SDK documentation may mention alternatives, not necessarily all required.
    #[serde(skip)]
    pub documented_permissions: Vec<String>,
    pub syscap: String,
    pub atomic: bool,
    pub provider: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PartnerSdk {
    pub name: String,
    pub publisher: String,
    pub category: String,
    pub package: String,
    pub version: String,
    pub description: String,
    pub guide: String,
    #[serde(default)]
    pub permissions: Vec<String>,
    #[serde(default)]
    pub compatibility: String,
    #[serde(default)]
    pub api: String,
    #[serde(default)]
    pub registry: Option<String>,
}

#[derive(Clone, Debug)]
pub struct KitTarget {
    pub project: ProjectInfo,
    pub product: String,
    pub file: PathBuf,
    pub cursor: TextPosition,
    pub open: BTreeMap<PathBuf, String>,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KitApplicability {
    OpenHarmony,
    FaModel,
    Widget,
    Atomic,
    Device(String),
    Api(u32, Option<u32>),
    Capability(String),
    ArkUi,
    AlreadyPresent,
    ImportConflict(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KitPlan {
    pub issues: Vec<KitApplicability>,
    pub originals: BTreeMap<PathBuf, String>,
    pub edit: WorkspaceEdit,
}
