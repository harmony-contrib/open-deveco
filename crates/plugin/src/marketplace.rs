//! Signed, opt-in marketplace repositories. No network or package I/O while
//! holding the catalog read lock. The registry commits changes as one index.
mod transport;

use crate::{
    PluginHost,
    api::{HOST_API_VERSION, marketplace::*},
    package::{Package, valid_id},
    registry::{Record, Registry},
    source::{Import, Pin, hex},
};
use semver::{Version, VersionReq};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};
use transport::Client;

const OFFICIAL: &str = "official";
const SOURCE_LIMIT: usize = 16;

fn official() -> Option<MarketplaceSource> {
    distribution_source(
        option_env!("OPEN_DEVECO_MARKETPLACE_INDEX"),
        option_env!("OPEN_DEVECO_MARKETPLACE_KEY"),
    )
}

// A distribution may pin a public HTTPS endpoint. Loopback HTTP is strictly
// for a user's explicit test repository, never a distribution default.
fn distribution_source(url: Option<&str>, key: Option<&str>) -> Option<MarketplaceSource> {
    let source = MarketplaceSource {
        id: OFFICIAL.into(),
        index_url: url?.into(),
        public_key: key?.into(),
    };
    let index = transport::validate(&source).ok()?;
    (index.scheme_str() == Some("https")).then_some(source)
}

fn check_pin(state: &Registry, source: &MarketplaceSource) -> Result<(), MarketplaceSourceError> {
    if state
        .index
        .records
        .values()
        .filter_map(|r| r.market.as_ref())
        .any(|m| source.id == m.source.id && source != &m.source)
    {
        return Err(MarketplaceSourceError::Pinned);
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    schema_version: u32,
    revision: u64,
    releases: Vec<MarketplaceRelease>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Checkpoint {
    revision: u64,
    digest: String,
}

#[derive(Default, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Preferences {
    pub settings: MarketplaceSettings,
    seen: BTreeMap<String, Checkpoint>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Previous {
    pub digest: String,
    pin: Pin,
    yanked: bool,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Tracked {
    pub source: MarketplaceSource,
    pub yanked: bool,
    pub previous: Option<Previous>,
}

impl Record {
    pub(super) fn withdrawn(&self) -> bool {
        self.market.as_ref().is_some_and(|m| m.yanked)
    }

    pub(super) fn previous(&self) -> Option<&Previous> {
        self.market.as_ref()?.previous.as_ref()
    }

    fn installation(&self) -> Option<MarketplaceInstall> {
        let tracked = self.market.as_ref()?;
        Some(MarketplaceInstall {
            source: tracked.source.id.clone(),
            version: self.pin.as_ref()?.version().into(),
            yanked: tracked.yanked,
            rollback: self
                .previous()
                .filter(|p| !p.yanked)
                .map(|p| p.pin.version().into()),
        })
    }
}

struct Verified {
    source: MarketplaceSource,
    checkpoint: Checkpoint,
    packages: BTreeMap<String, Vec<MarketplaceRelease>>,
}

impl Verified {
    fn key(&self) -> String {
        format!("{}:{}", self.source.id, self.source.public_key)
    }
    fn check(&self, state: &Registry) -> Result<(), String> {
        if let Some(old) = state.index.marketplace.seen.get(&self.key())
            && (self.checkpoint.revision < old.revision
                || (self.checkpoint.revision == old.revision
                    && self.checkpoint.digest != old.digest))
        {
            return Err("Stale or conflicting signed marketplace revision".into());
        }
        Ok(())
    }
    fn withdrawn(&self, id: &str, version: &str) -> bool {
        self.packages
            .get(id)
            .is_some_and(|rows| rows.iter().any(|r| r.version == version && r.yanked))
    }
    fn apply(&self, state: &mut Registry) {
        state
            .index
            .marketplace
            .seen
            .insert(self.key(), self.checkpoint.clone());
        for (id, record) in &mut state.index.records {
            let Some(m) = record.market.as_mut().filter(|m| m.source == self.source) else {
                continue;
            };
            if let Some(old) = &mut m.previous {
                old.yanked |= self.withdrawn(id, old.pin.version());
            }
            if record
                .pin
                .as_ref()
                .is_some_and(|p| self.withdrawn(id, p.version()))
            {
                m.yanked = true;
                record.enabled = false;
                record.workspaces.clear();
                if let Some(entry) = state.entries.get_mut(id) {
                    entry.compiled = Arc::default();
                }
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Cache {
    repositories: Vec<Verified>,
    issues: Vec<String>,
}

fn compatible(row: &MarketplaceRelease) -> bool {
    let matches = |range: &str, host: &str| {
        VersionReq::parse(range)
            .is_ok_and(|r| r.matches(&Version::parse(host).expect("host version")))
    };
    matches(&row.api_version, HOST_API_VERSION)
        && row
            .ide_version
            .as_deref()
            .is_none_or(|v| matches(v, env!("CARGO_PKG_VERSION")))
}

fn newer(next: &str, old: &str) -> bool {
    match (Version::parse(next), Version::parse(old)) {
        (Ok(a), Ok(b)) => a.cmp_precedence(&b).is_gt(),
        _ => false,
    }
}

fn candidate(rows: &[MarketplaceRelease]) -> &MarketplaceRelease {
    rows.iter()
        .find(|r| !r.yanked && compatible(r))
        .unwrap_or(&rows[0])
}

impl PluginHost {
    pub(super) fn market_settings(&self) -> MarketplaceSettings {
        let mut options = self.snapshot().index.marketplace.settings.clone();
        if let Some(builtin) = official() {
            options.sources.insert(0, builtin);
        }
        options
    }

    pub(super) fn check_market_source(
        &self,
        source: &MarketplaceSource,
    ) -> Result<(), MarketplaceSourceError> {
        let state = self.snapshot();
        let sources = &state.index.marketplace.settings.sources;
        if sources.len() + usize::from(official().is_some()) >= SOURCE_LIMIT {
            return Err(MarketplaceSourceError::Full);
        }
        if source.id == OFFICIAL || sources.iter().any(|s| s.id == source.id) {
            return Err(MarketplaceSourceError::DuplicateId);
        }
        transport::validate(source)?;
        check_pin(&state, source)
    }

    pub(super) fn configure_market(&self, mut options: MarketplaceSettings) -> Result<(), String> {
        let builtin = official();
        if options.sources.len() > SOURCE_LIMIT
            || (options.sources.len() == SOURCE_LIMIT
                && builtin.is_some()
                && !options.sources.iter().any(|s| s.id == OFFICIAL))
        {
            return Err(MarketplaceSourceError::Full.to_string());
        }
        let mut ids = BTreeSet::new();
        for src in &options.sources {
            transport::validate(src).map_err(|err| err.to_string())?;
            if (src.id == OFFICIAL && Some(src) != builtin.as_ref()) || !ids.insert(&src.id) {
                return Err(MarketplaceSourceError::DuplicateId.to_string());
            }
        }
        options.sources.retain(|s| s.id != OFFICIAL);
        self.update(|state| {
            for source in &options.sources {
                check_pin(state, source).map_err(|err| err.to_string())?;
            }
            state.index.marketplace.settings = options;
            Ok(())
        })?;
        *self.market.write().unwrap_or_else(|e| e.into_inner()) = Arc::default();
        Ok(())
    }

    pub(super) fn refresh_market(&self, proxy: Option<&str>) -> Result<(), String> {
        let options = self.market_settings();
        if options.offline {
            return Err("Marketplace is offline".into());
        }
        let start = self.snapshot();
        let mut cache = Cache::default();
        let deadline = Instant::now() + Duration::from_secs(35);
        for source in &options.sources {
            let load = || {
                let index = Client::new(source, proxy, deadline)?.index(source)?;
                index.check(&start)?;
                Ok::<_, String>(index)
            };
            match load() {
                Ok(index) => cache.repositories.push(index),
                Err(err) => cache.issues.push(format!("{} · {err}", source.id)),
            }
        }
        if cache
            .repositories
            .iter()
            .any(|i| start.index.marketplace.seen.get(&i.key()) != Some(&i.checkpoint))
        {
            self.update(|state| {
                if state.index.marketplace.settings != start.index.marketplace.settings {
                    return Err("Marketplace settings changed".into());
                }
                for index in &cache.repositories {
                    index.check(state)?;
                    index.apply(state);
                }
                Ok(())
            })?;
        }
        let mut slot = self.market.write().unwrap_or_else(|e| e.into_inner());
        let current = self.snapshot();
        if options != self.market_settings()
            || cache
                .repositories
                .iter()
                .any(|i| i.check(&current).is_err())
        {
            return Err("Marketplace changed while refreshing".into());
        }
        *slot = Arc::new(cache);
        Ok(())
    }

    pub(super) fn market_installation(&self, id: &str) -> Option<MarketplaceInstall> {
        self.snapshot().index.records.get(id)?.installation()
    }

    pub(super) fn market_query(&self, query: &MarketplaceQuery) -> MarketplaceCatalog {
        let cache = self
            .market
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let state = self.snapshot();
        let mut result = MarketplaceCatalog {
            available: !cache.repositories.is_empty() && !state.index.marketplace.settings.offline,
            issues: cache.issues.clone(),
            ..Default::default()
        };
        let text = query.text.trim().to_lowercase();
        let mut categories = BTreeSet::new();
        for repo in &cache.repositories {
            for (id, rows) in &repo.packages {
                let r = candidate(rows);
                let supported = compatible(r);
                let existing = state.index.records.get(id);
                let remote = existing.and_then(|p| p.market.as_ref());
                let pinned = remote.is_some_and(|m| m.source == repo.source);
                let conflicting_source = remote.filter(|_| !pinned).map(|m| m.source.id.clone());
                let conflict = conflicting_source.is_some()
                    || cache.repositories.iter().any(|other| {
                        other.source.id != repo.source.id && other.packages.contains_key(id)
                    });
                let allowed = existing.is_none_or(|p| {
                    pinned
                        && p.pin
                            .as_ref()
                            .is_some_and(|pin| newer(&r.version, pin.version()))
                });
                let installable = result.available
                    && !self.sources.reserved(id)
                    && !state.builtins.contains_key(id)
                    && allowed
                    && supported
                    && !r.yanked;
                let installed = if pinned {
                    state.catalog.plugins.iter().find(|p| p.id == *id)
                } else {
                    None
                };
                if installable && let Some(old) = installed {
                    result.updates.push(UpdateAvailable {
                        source: repo.source.id.clone(),
                        id: id.clone(),
                        version: r.version.clone(),
                        installed: old.version.clone(),
                        needs_approval: r.host != old.host
                            || r.permissions.iter().any(|p| !old.permissions.contains(p)),
                    });
                }
                categories.insert(r.category.clone());
                if (!query.source.is_empty() && query.source != repo.source.id)
                    || (!query.category.is_empty() && query.category != r.category)
                    || (query.compatible_only && !supported)
                    || ![id, &r.name, &r.publisher, &r.description, &r.category]
                        .iter()
                        .any(|s| s.to_lowercase().contains(&text))
                {
                    continue;
                }
                result.entries.push(MarketplaceEntry {
                    source: repo.source.id.clone(),
                    release: r.clone(),
                    history: rows.clone(),
                    compatible: supported,
                    conflict,
                    installable,
                    installed: installed.map(|p| p.version.clone()),
                    conflicting_source,
                });
            }
        }
        result.categories = categories.into_iter().collect();
        match query.sort {
            MarketplaceSort::Name => result
                .entries
                .sort_by_cached_key(|e| e.release.name.to_lowercase()),
            MarketplaceSort::Publisher => result
                .entries
                .sort_by_cached_key(|e| e.release.publisher.to_lowercase()),
            MarketplaceSort::Updated => result
                .entries
                .sort_by_key(|e| std::cmp::Reverse(e.release.released_at)),
        }
        result
    }

    fn reviewed(&self, entry: &MarketplaceEntry) -> Result<MarketplaceSource, String> {
        let settings = self.market_settings();
        if settings.offline {
            return Err("Marketplace is offline".into());
        }
        let source = settings
            .sources
            .into_iter()
            .find(|s| s.id == entry.source)
            .ok_or("Unknown marketplace repository")?;
        let cached = self
            .market
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if !cached.repositories.iter().any(|i| {
            i.source == source
                && i.packages
                    .get(&entry.release.id)
                    .is_some_and(|rows| candidate(rows) == &entry.release)
        }) {
            return Err("Release changed. Refresh the marketplace.".into());
        }
        Ok(source)
    }

    pub(super) fn market_image(
        &self,
        entry: &MarketplaceEntry,
        index: usize,
        proxy: Option<&str>,
    ) -> Result<Vec<u8>, String> {
        let source = self.reviewed(entry)?;
        Client::new(&source, proxy, Instant::now() + Duration::from_secs(15))?.image(
            entry
                .release
                .screenshots
                .get(index)
                .ok_or("Invalid image index")?,
        )
    }

    pub(super) fn install_market(
        &self,
        entry: &MarketplaceEntry,
        proxy: Option<&str>,
    ) -> Result<(), String> {
        let source = self.reviewed(entry)?;
        let row = &entry.release;
        if row.yanked || !compatible(row) || self.sources.reserved(&row.id) {
            return Err("Release is unavailable, reserved or incompatible".into());
        }
        let client = Client::new(&source, proxy, Instant::now() + Duration::from_secs(45))?;
        let index = client.index(&source)?;
        let state = self.snapshot();
        index.check(&state)?;
        if state.index.marketplace.seen.get(&index.key()) != Some(&index.checkpoint) {
            self.refresh_market(proxy)?;
            return Err("Marketplace changed. Review the new release before installing.".into());
        }
        let import = client.package(&source, row)?;
        self.update(|state| {
            if self.reviewed(entry)? != source
                || state.index.marketplace.seen.get(&index.key()) != Some(&index.checkpoint)
            {
                return Err("Marketplace changed while downloading".into());
            }
            let id = &row.id;
            let mut previous = None;
            if let Some(old) = state.index.records.get(id) {
                let tracked = old.market.as_ref().ok_or("Cannot replace a local plugin")?;
                let pin = old.pin.clone().ok_or("Missing release signature")?;
                if tracked.source != source
                    || entry.installed.as_deref() != Some(pin.version())
                    || !newer(&row.version, pin.version())
                {
                    return Err("Plugin source or installed version changed".into());
                }
                if !tracked.yanked {
                    previous = Some(Previous {
                        pin,
                        digest: old.digest.clone(),
                        yanked: false,
                    });
                }
            } else if entry.installed.is_some() {
                return Err("Plugin was uninstalled".into());
            }
            let replace = state.entries.contains_key(id).then_some(id.as_str());
            self.import(state, import, replace)?;
            state.index.records.get_mut(id).unwrap().market = Some(Tracked {
                source,
                yanked: false,
                previous,
            });
            Ok(())
        })
    }

    pub(super) fn rollback_market(&self, id: &str, current: &str) -> Result<(), String> {
        self.update(|state| {
            let record = state.index.records.get(id).ok_or("Not installed")?;
            let origin = record
                .market
                .as_ref()
                .ok_or("Not a marketplace plugin")?
                .source
                .clone();
            let old = record
                .previous()
                .filter(|p| !p.yanked)
                .ok_or("No permitted rollback version")?;
            if record.pin.as_ref().map(Pin::version) != Some(current) {
                return Err("Plugin version changed".into());
            }
            hex::<32>(&old.digest)?;
            let package = Package::read(&self.dir.join("packages").join(&old.digest))?;
            if package.digest != old.digest {
                return Err("Rollback package SHA-256 mismatch".into());
            }
            old.pin.check_key(&origin.public_key)?;
            old.pin.verify(&package)?;
            let import = Import {
                source: origin.index_url.clone().into(),
                package,
                pin: Some(old.pin.clone()),
            };
            self.import(state, import, Some(id))?;
            state.index.records.get_mut(id).unwrap().market = Some(Tracked {
                source: origin,
                yanked: false,
                previous: None,
            });
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_complete_valid_https_pair_becomes_a_distribution_source() {
        let valid = "https://plugins.example.org/index.json";
        let key = "a3".repeat(32);
        let source = distribution_source(Some(valid), Some(&key)).unwrap();
        assert_eq!(source.id, OFFICIAL);
        assert_eq!(source.index_url, valid);
        assert_eq!(source.public_key, key);
        assert_eq!(distribution_source(None, Some(&key)), None);
        assert_eq!(distribution_source(Some(valid), None), None);
        assert_eq!(distribution_source(Some(valid), Some("bad key")), None);
        for url in [
            "",
            "http://127.0.0.1/index.json",
            "http://plugins.example.org/index.json",
            "https://plugins.example.org",
            "https://plugins.example.org/",
            "https://plugins.example.org:port/index.json",
            "https://plugins.example.org:0/index.json",
            "https://plugins.example.org/index.json?token=secret",
        ] {
            assert_eq!(distribution_source(Some(url), Some(&key)), None, "{url}");
        }
    }
}
