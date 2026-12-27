//! Zed Official Extensions Registry (`api.zed.dev`) catalog client and `.tar.gz` importer.
use std::collections::BTreeMap;
use std::time::{Duration, Instant};
use ureq::http;

use open_deveco_core::plugin::HOST_API_VERSION;
use open_deveco_core::plugin::marketplace::{
    ArchiveFormat, MarketplaceDependency, MarketplaceEntry, MarketplaceRelease, MarketplaceSource,
    MarketplaceSourceError, MarketplaceSourceKind, MarketplaceTrustTier, ZedRegistrySource,
};
use serde::Deserialize;

use super::Tracked;
use super::fetch::{
    MAX_ARCHIVE_BYTES, MAX_ICON_BYTES, MAX_JSON_BYTES, RedirectPolicy, fetch_bytes,
    is_loopback_host, parse_safe_uri, validate_target_url,
};
use super::provider::{FetchedCatalog, RegistryProvider};
use crate::PluginHost;
use crate::package::{
    Package, read_optional_readme, resolve_unpacked_root, unpack_archive, valid_id,
};
use crate::registry::Registry;
use crate::source::Import;

pub(super) const ZED_SOURCE_LIMIT: usize = 8;

#[derive(Deserialize)]
#[serde(untagged)]
enum ZedApiEnvelope {
    Wrapped { data: Vec<ZedApiExtension> },
    Bare(Vec<ZedApiExtension>),
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default)]
struct ZedApiExtension {
    id: String,
    name: String,
    version: String,
    schema_version: u32,
    authors: Vec<String>,
    description: Option<String>,
    repository: Option<String>,
    download_count: Option<u64>,
    provides: Vec<String>,
    published_at: Option<serde_json::Value>,
    icon_url: Option<String>,
    download_url: Option<String>,
    readme: Option<String>,
    license: Option<String>,
    dependencies: Vec<MarketplaceDependency>,
}

impl Default for ZedApiExtension {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            version: String::new(),
            schema_version: 1,
            authors: Vec::new(),
            description: None,
            repository: None,
            download_count: None,
            provides: Vec::new(),
            published_at: None,
            icon_url: None,
            download_url: None,
            readme: None,
            license: None,
            dependencies: Vec::new(),
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct ZedCatalog {
    pub source: ZedRegistrySource,
    pub entries: BTreeMap<String, MarketplaceEntry>,
}

pub(super) struct ZedRegistryProvider<'a> {
    pub source: &'a ZedRegistrySource,
}

fn registry_policy(api_url: &str) -> Result<RedirectPolicy, String> {
    let uri = validate_zed_registry_url(api_url).map_err(|err| err.to_string())?;
    let host = uri
        .host()
        .ok_or_else(|| "Zed registry URL missing host".to_owned())?
        .to_owned();
    let registry_is_loopback = uri.scheme_str() == Some("http") && is_loopback_host(&host);
    Ok(RedirectPolicy::ZedRegistry {
        registry_host: host,
        registry_is_loopback,
    })
}

impl RegistryProvider for ZedRegistryProvider<'_> {
    fn source_id(&self) -> &str {
        &self.source.id
    }

    fn fetch_catalog(
        &self,
        _state: &Registry,
        proxy: Option<&str>,
        deadline: Instant,
    ) -> Result<FetchedCatalog, String> {
        let policy = registry_policy(&self.source.api_url)?;
        let query_url = append_schema_query(&self.source.api_url);
        let bytes = fetch_bytes(
            &query_url,
            proxy,
            deadline,
            MAX_JSON_BYTES,
            &policy,
            "application/json",
        )?;
        let parsed: ZedApiEnvelope =
            serde_json::from_slice(&bytes).map_err(|err| format!("Zed registry JSON: {err}"))?;
        let items = match parsed {
            ZedApiEnvelope::Wrapped { data } => data,
            ZedApiEnvelope::Bare(data) => data,
        };
        let mut entries = Vec::new();
        for item in items {
            if let Some(entry) =
                normalize_zed_item(&self.source.id, &self.source.api_url, &policy, item)
            {
                entries.push(entry);
            }
        }
        Ok(FetchedCatalog { entries })
    }
}

pub(super) fn validate_zed_registry_url(raw: &str) -> Result<http::Uri, MarketplaceSourceError> {
    let uri = parse_safe_uri(raw).map_err(|_| MarketplaceSourceError::InvalidUrl)?;
    let host = uri.host().ok_or(MarketplaceSourceError::InvalidUrl)?;
    let loopback = uri.scheme_str() == Some("http") && is_loopback_host(host);
    if !loopback && uri.scheme_str() != Some("https") {
        return Err(MarketplaceSourceError::InvalidUrl);
    }
    if !loopback && is_loopback_host(host) {
        return Err(MarketplaceSourceError::InvalidUrl);
    }
    if uri.path().is_empty() || uri.path() == "/" {
        return Err(MarketplaceSourceError::InvalidUrl);
    }
    Ok(uri)
}

fn append_schema_query(api_url: &str) -> String {
    let trimmed = api_url.trim_end_matches('/');
    if trimmed.contains("max_schema_version=") {
        trimmed.to_owned()
    } else if trimmed.contains('?') {
        format!("{trimmed}&max_schema_version=1")
    } else {
        format!("{trimmed}?max_schema_version=1")
    }
}

fn valid_version_segment(version: &str) -> bool {
    !version.is_empty()
        && version.len() <= 64
        && !version.contains("..")
        && version
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'+'))
}

fn build_download_url(api_url: &str, id: &str, version: &str) -> String {
    let base = api_url
        .split('?')
        .next()
        .unwrap_or(api_url)
        .trim_end_matches('/');
    format!("{base}/{id}/{version}/download")
}

fn category_from_provides(provides: &[String]) -> String {
    for item in provides {
        let lower = item.to_ascii_lowercase();
        if lower == "themes" {
            return "Themes".into();
        }
        if lower == "icon-themes" || lower == "icon_themes" {
            return "Icon Themes".into();
        }
        if lower == "languages" || lower == "grammars" {
            return "Languages".into();
        }
        if matches!(
            lower.as_str(),
            "language-servers" | "debug-adapters" | "slash-commands" | "context-servers"
        ) {
            return "Tools".into();
        }
    }
    "Extensions".into()
}

fn parse_published_timestamp(raw: Option<&serde_json::Value>) -> u64 {
    let Some(val) = raw else {
        return 0;
    };
    if let Some(secs) = val.as_u64() {
        return secs;
    }
    let Some(text) = val.as_str() else {
        return 0;
    };
    let bytes = text.as_bytes();
    if bytes.len() < 19
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || bytes[13] != b':'
        || bytes[16] != b':'
    {
        return 0;
    }
    let parse = |s: usize, e: usize| text.get(s..e)?.parse::<i64>().ok();
    let (Some(y), Some(m), Some(d), Some(hh), Some(mm), Some(ss)) = (
        parse(0, 4),
        parse(5, 7),
        parse(8, 10),
        parse(11, 13),
        parse(14, 16),
        parse(17, 19),
    ) else {
        return 0;
    };
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return 0;
    }
    let y = y - i64::from(m <= 2);
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let secs = days * 86_400 + hh * 3600 + mm * 60 + ss;
    u64::try_from(secs).unwrap_or(0)
}

fn normalize_zed_item(
    source_id: &str,
    api_url: &str,
    policy: &RedirectPolicy,
    item: ZedApiExtension,
) -> Option<MarketplaceEntry> {
    if !valid_id(&item.id) || item.name.trim().is_empty() || !valid_version_segment(&item.version) {
        return None;
    }
    let publisher = if item.authors.is_empty() {
        "Zed Community".to_owned()
    } else {
        item.authors.join(", ")
    };

    // Strict host allowlist check on catalog-supplied `download_url` and `icon_url`.
    let explicit_download = item
        .download_url
        .as_deref()
        .map(str::trim)
        .filter(|u| !u.is_empty());
    let (download_url, download_allowed) = match explicit_download {
        Some(url) => (url.to_owned(), validate_target_url(url, policy).is_ok()),
        None => (build_download_url(api_url, &item.id, &item.version), true),
    };
    let icon_url = item
        .icon_url
        .as_deref()
        .map(str::trim)
        .filter(|u| validate_target_url(u, policy).is_ok())
        .map(ToOwned::to_owned);
    let compatible = item.schema_version <= 1 && download_allowed;
    let category = category_from_provides(&item.provides);
    let released_at = parse_published_timestamp(item.published_at.as_ref());

    Some(MarketplaceEntry {
        source: source_id.to_owned(),
        source_kind: MarketplaceSourceKind::ZedRegistry,
        trust_tier: MarketplaceTrustTier::ZedCommunityRegistry,
        archive_format: ArchiveFormat::TarGz,
        release: MarketplaceRelease {
            id: item.id,
            name: item.name,
            publisher,
            version: item.version,
            api_version: format!("={HOST_API_VERSION}"),
            ide_version: None,
            category,
            description: item.description.unwrap_or_default(),
            license: item.license.unwrap_or_else(|| "See repository".into()),
            url: download_url,
            sha256: String::new(),
            key_sha256: String::new(),
            permissions: Vec::new(),
            released_at,
            ..Default::default()
        },
        compatible,
        installable: compatible,
        icon_url,
        repository_url: item.repository.filter(|u| {
            parse_safe_uri(u)
                .ok()
                .is_some_and(|uri| uri.scheme_str() == Some("https"))
        }),
        readme: item.readme,
        downloads: item.download_count,
        provides: item.provides,
        dependencies: item.dependencies,
        ..Default::default()
    })
}

pub(super) fn fetch_icon(
    registry: &ZedRegistrySource,
    icon_url: &str,
    proxy: Option<&str>,
) -> Result<Vec<u8>, String> {
    let policy = registry_policy(&registry.api_url)?;
    fetch_bytes(
        icon_url,
        proxy,
        Instant::now() + Duration::from_secs(15),
        MAX_ICON_BYTES,
        &policy,
        "image/svg+xml, image/png, image/webp, */*;q=0.8",
    )
}

pub(super) fn install(
    host: &PluginHost,
    entry: &MarketplaceEntry,
    proxy: Option<&str>,
) -> Result<(), String> {
    let settings = host.market_settings();
    if settings.offline {
        return Err("Marketplace is offline".into());
    }
    let source = settings
        .zed_registries
        .into_iter()
        .find(|s| s.enabled && s.id == entry.source)
        .ok_or_else(|| "Unknown or disabled Zed extension registry".to_owned())?;
    let cached_match = host
        .market
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .zed_registries
        .iter()
        .any(|z| {
            z.source == source
                && z.entries.get(&entry.release.id).is_some_and(|e| {
                    e.release.url == entry.release.url && e.release.version == entry.release.version
                })
        });
    if !cached_match {
        return Err("Extension catalog changed. Refresh the marketplace.".into());
    }
    let policy = registry_policy(&source.api_url)?;
    // Always enforce URL policy even if caller constructed a tampered entry.
    validate_target_url(&entry.release.url, &policy)?;
    if !entry.compatible || host.sources.reserved(&entry.release.id) {
        return Err("Extension schema version, download URL, or ID is not allowed".into());
    }

    let deadline = Instant::now() + Duration::from_secs(60);
    let archive_bytes = fetch_bytes(
        &entry.release.url,
        proxy,
        deadline,
        MAX_ARCHIVE_BYTES,
        &policy,
        "application/gzip, application/x-gzip, application/zip, application/octet-stream",
    )?;
    let unpack_dir = tempfile::tempdir().map_err(|err| err.to_string())?;
    unpack_archive(archive_bytes, unpack_dir.path(), 0)?;
    let root = resolve_unpacked_root(unpack_dir.path())?;
    let package = Package::read(&root)?;
    let _readme = read_optional_readme(&root);
    if package.manifest.id != entry.release.id {
        return Err(format!(
            "Downloaded archive manifest ID `{}` does not match `{}`",
            package.manifest.id, entry.release.id
        ));
    }
    if host.sources.reserved(&package.manifest.id) {
        return Err("Extension ID is reserved by a local trusted source".into());
    }

    let version = package.manifest.version.clone();
    let import = Import {
        source: entry.release.url.clone().into(),
        package,
        pin: None,
    };

    host.update(|state| {
        if state.builtins.contains_key(&entry.release.id) {
            return Err("Cannot replace a built-in extension".into());
        }
        if let Some(old) = state.index.records.get(&entry.release.id) {
            let tracked = old.market.as_ref().ok_or("Cannot replace a local plugin")?;
            if tracked.kind != MarketplaceSourceKind::ZedRegistry || tracked.source.id != source.id
            {
                return Err("Plugin ID is installed from a different marketplace source".into());
            }
        }
        let replace = state
            .entries
            .contains_key(&entry.release.id)
            .then_some(entry.release.id.as_str());
        host.import(state, import, replace)?;
        state
            .index
            .records
            .get_mut(&entry.release.id)
            .unwrap()
            .market = Some(Tracked {
            source: MarketplaceSource {
                id: source.id,
                index_url: source.api_url,
                public_key: String::new(),
            },
            kind: MarketplaceSourceKind::ZedRegistry,
            trust_tier: MarketplaceTrustTier::ZedCommunityRegistry,
            version: Some(version),
            yanked: false,
            previous: None,
        });
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_loopback_registry_rejects_foreign_and_loopback_catalog_urls() {
        let policy = registry_policy("https://api.zed.dev/extensions").unwrap();
        let entry_with_loopback_dl = ZedApiExtension {
            id: "zed.evil".into(),
            name: "Evil".into(),
            version: "1.0.0".into(),
            download_url: Some("http://127.0.0.1:8080/evil.tar.gz".into()),
            icon_url: Some("http://127.0.0.1:8080/icon.png".into()),
            ..Default::default()
        };
        let normalized = normalize_zed_item(
            "zed.official",
            "https://api.zed.dev/extensions",
            &policy,
            entry_with_loopback_dl,
        )
        .unwrap();
        assert!(!normalized.compatible);
        assert!(!normalized.installable);
        assert!(normalized.icon_url.is_none());

        let entry_with_foreign_dl = ZedApiExtension {
            id: "zed.foreign".into(),
            name: "Foreign".into(),
            version: "1.0.0".into(),
            download_url: Some("https://evil.example.org/p.tar.gz".into()),
            icon_url: Some("https://evil.example.org/i.png".into()),
            ..Default::default()
        };
        let foreign = normalize_zed_item(
            "zed.official",
            "https://api.zed.dev/extensions",
            &policy,
            entry_with_foreign_dl,
        )
        .unwrap();
        assert!(!foreign.compatible);
        assert!(!foreign.installable);
        assert!(foreign.icon_url.is_none());

        // Custom HTTPS registry allows same-origin and explicit Zed/GitHub CDNs, rejects arbitrary S3.
        let custom_policy = registry_policy("https://mirror.example.org/extensions").unwrap();
        let custom_cdn = ZedApiExtension {
            id: "zed.good".into(),
            name: "Good".into(),
            version: "1.0.0".into(),
            download_url: Some("https://mirror.example.org/files/zed-good.tar.gz".into()),
            icon_url: Some("https://cdn.zed.dev/icons/good.svg".into()),
            ..Default::default()
        };
        let ok = normalize_zed_item(
            "custom",
            "https://mirror.example.org/extensions",
            &custom_policy,
            custom_cdn,
        )
        .unwrap();
        assert!(ok.installable);
        assert_eq!(
            ok.icon_url.as_deref(),
            Some("https://cdn.zed.dev/icons/good.svg")
        );

        let s3_cdn = ZedApiExtension {
            id: "zed.s3".into(),
            name: "S3".into(),
            version: "1.0.0".into(),
            download_url: Some("https://evil-bucket.s3.amazonaws.com/p.tar.gz".into()),
            icon_url: Some("https://evil-bucket.s3.amazonaws.com/i.png".into()),
            ..Default::default()
        };
        let rejected_s3 = normalize_zed_item(
            "custom",
            "https://mirror.example.org/extensions",
            &custom_policy,
            s3_cdn,
        )
        .unwrap();
        assert!(!rejected_s3.installable);
        assert!(rejected_s3.icon_url.is_none());
    }
}
