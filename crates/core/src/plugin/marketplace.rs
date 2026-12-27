//! Marketplace contracts for the trusted application, separate from guest calls.
use super::host::HostOptions;
use serde::{Deserialize, Serialize};

pub const ZED_OFFICIAL_REGISTRY_ID: &str = "zed.official";
pub const ZED_OFFICIAL_REGISTRY_URL: &str = "https://api.zed.dev/extensions";
pub const GITHUB_SOURCE_ID: &str = "github.archive";
pub const LOCAL_DEV_SOURCE_ID: &str = "local.dev";

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum MarketplaceSourceKind {
    #[default]
    OpenDevEcoSigned,
    ZedRegistry,
    GitHubArchive,
    LocalDev,
}

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum MarketplaceTrustTier {
    #[default]
    OfficialSigned,
    ZedCommunityRegistry,
    GitHubArchive,
    LocalDev,
}

impl MarketplaceTrustTier {
    pub const fn for_source(kind: MarketplaceSourceKind) -> Self {
        match kind {
            MarketplaceSourceKind::OpenDevEcoSigned => Self::OfficialSigned,
            MarketplaceSourceKind::ZedRegistry => Self::ZedCommunityRegistry,
            MarketplaceSourceKind::GitHubArchive => Self::GitHubArchive,
            MarketplaceSourceKind::LocalDev => Self::LocalDev,
        }
    }

    pub const fn is_signed_verified(self) -> bool {
        matches!(self, Self::OfficialSigned)
    }
}

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum ArchiveFormat {
    #[default]
    Zip,
    TarGz,
    Directory,
}

/// Public HTTP JSON registry endpoint speaking the Zed extensions registry schema.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ZedRegistrySource {
    pub id: String,
    pub api_url: String,
    pub enabled: bool,
}

impl ZedRegistrySource {
    pub fn official() -> Self {
        Self {
            id: ZED_OFFICIAL_REGISTRY_ID.into(),
            api_url: ZED_OFFICIAL_REGISTRY_URL.into(),
            enabled: true,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MarketplaceDependency {
    pub id: String,
    pub version: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MarketplaceSource {
    pub id: String,
    pub index_url: String,
    /// Trusted Ed25519 key in hex. Never taken from the remote index.
    pub public_key: String,
}

/// Non-network checks for a proposed repository. A valid format does not
/// establish trust or verify the index signature.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarketplaceSourceError {
    InvalidId,
    DuplicateId,
    InvalidUrl,
    InvalidKey,
    Full,
    Pinned,
    Unavailable,
}

impl std::fmt::Display for MarketplaceSourceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::InvalidId => "Invalid marketplace repository ID",
            Self::DuplicateId => "Reserved or duplicate marketplace repository ID",
            Self::InvalidUrl => {
                "Invalid marketplace index URL. Use HTTPS or a loopback test server"
            }
            Self::InvalidKey => "Expected a 64-digit hexadecimal Ed25519 public key",
            Self::Full => "Up to 16 marketplace repositories are supported",
            Self::Pinned => "An installed plugin pins this repository and its key",
            Self::Unavailable => "Plugin host is unavailable",
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MarketplaceSettings {
    pub sources: Vec<MarketplaceSource>,
    pub zed_registries: Vec<ZedRegistrySource>,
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
    pub source_kind: MarketplaceSourceKind,
    pub trust_tier: MarketplaceTrustTier,
    pub archive_format: ArchiveFormat,
    pub release: MarketplaceRelease,
    pub history: Vec<MarketplaceRelease>,
    pub compatible: bool,
    pub conflict: bool,
    pub installable: bool,
    /// Only set for the repository matching the complete pinned identity.
    pub installed: Option<String>,
    /// The repository that owns the installed ID when this entry cannot replace it.
    pub conflicting_source: Option<String>,
    pub icon_url: Option<String>,
    pub repository_url: Option<String>,
    pub readme: Option<String>,
    pub downloads: Option<u64>,
    pub provides: Vec<String>,
    pub dependencies: Vec<MarketplaceDependency>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateAvailable {
    pub source: String,
    pub id: String,
    pub version: String,
    pub installed: String,
    pub needs_approval: bool,
}

impl UpdateAvailable {
    /// Match the verified candidate and the installation it would replace.
    pub fn applies_to(&self, entry: &MarketplaceEntry) -> bool {
        entry.installable
            && self.source == entry.source
            && self.id == entry.release.id
            && self.version == entry.release.version
            && entry.installed.as_deref() == Some(self.installed.as_str())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MarketplaceSort {
    #[default]
    Name,
    Publisher,
    Updated,
    Downloads,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MarketplaceQuery {
    pub text: String,
    pub category: String,
    pub source: String,
    pub kind: Option<MarketplaceSourceKind>,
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
    pub source_kind: MarketplaceSourceKind,
    pub trust_tier: MarketplaceTrustTier,
    pub version: String,
    pub yanked: bool,
    pub rollback: Option<String>,
}
