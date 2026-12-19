//! Marketplace contracts for the trusted application, separate from guest calls.
use super::host::HostOptions;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MarketplaceSource {
    pub id: String,
    pub index_url: String,
    /// Trusted Ed25519 key in hex. Never taken from the remote index.
    pub public_key: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MarketplaceSettings {
    pub sources: Vec<MarketplaceSource>,
    pub automatic: bool,
    pub offline: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MarketplaceImage {
    pub url: String,
    pub sha256: String,
}

/// Signed metadata for a single release. API and IDE requirements are SemVer ranges.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MarketplaceRelease {
    pub id: String,
    pub name: String,
    pub publisher: String,
    pub version: String,
    pub api_version: String,
    #[serde(default)]
    pub ide_version: Option<String>,
    pub category: String,
    pub description: String,
    pub license: String,
    pub url: String,
    pub sha256: String,
    pub key_sha256: String,
    pub permissions: Vec<String>,
    #[serde(default)]
    pub host: HostOptions,
    pub yanked: bool,
    #[serde(default)]
    pub released_at: u64,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub screenshots: Vec<MarketplaceImage>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MarketplaceEntry {
    pub source: String,
    pub release: MarketplaceRelease,
    pub history: Vec<MarketplaceRelease>,
    pub compatible: bool,
    pub conflict: bool,
    pub installable: bool,
    pub installed: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateAvailable {
    pub id: String,
    pub version: String,
    pub installed: String,
    pub needs_approval: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MarketplaceSort {
    #[default]
    Name,
    Publisher,
    Updated,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MarketplaceQuery {
    pub text: String,
    pub category: String,
    pub source: String,
    pub sort: MarketplaceSort,
    pub compatible_only: bool,
}

#[derive(Clone, Debug, Default)]
pub struct MarketplaceCatalog {
    pub entries: Vec<MarketplaceEntry>,
    pub updates: Vec<UpdateAvailable>,
    pub categories: Vec<String>,
    pub issues: Vec<String>,
    pub available: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MarketplaceInstall {
    pub source: String,
    pub version: String,
    pub yanked: bool,
    pub rollback: Option<String>,
}
