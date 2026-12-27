//! Shared RegistryProvider abstraction across marketplace catalogs and dependency planning.
use std::time::Instant;

use open_deveco_core::plugin::marketplace::MarketplaceEntry;
use semver::{Version, VersionReq};

use crate::api::HOST_API_VERSION;
use crate::registry::Registry;

/// Normalized catalog fetched from a single remote or local marketplace provider.
#[derive(Clone, Debug, Default)]
pub(super) struct FetchedCatalog {
    pub entries: Vec<MarketplaceEntry>,
}

pub(super) trait RegistryProvider {
    fn source_id(&self) -> &str;
    fn fetch_catalog(
        &self,
        state: &Registry,
        proxy: Option<&str>,
        deadline: Instant,
    ) -> Result<FetchedCatalog, String>;
}

pub(super) fn compatible_version(api_range: &str, ide_range: Option<&str>) -> bool {
    let matches = |range: &str, host: &str| {
        VersionReq::parse(range)
            .is_ok_and(|r| r.matches(&Version::parse(host).expect("host version")))
    };
    matches(api_range, HOST_API_VERSION)
        && ide_range.is_none_or(|v| matches(v, env!("CARGO_PKG_VERSION")))
}

pub(super) fn newer_semver(next: &str, old: &str) -> bool {
    match (Version::parse(next), Version::parse(old)) {
        (Ok(a), Ok(b)) => a.cmp_precedence(&b).is_gt(),
        _ => false,
    }
}
