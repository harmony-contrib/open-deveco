//! The registry owns immutable package descriptors. Readers never wait for disk I/O.
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;
use std::sync::{Arc, OnceLock};

use open_deveco_core::plugin::marketplace::{MarketplaceSourceKind, ZedRegistrySource};
use open_deveco_core::plugin::{Catalog, IconTheme, PluginInfo, Theme};
use serde::{Deserialize, Serialize};

use crate::package::{Package, PluginManifest, read_bounded};
use crate::runtime::Compiled;

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Record {
    pub source: OsString,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub market: Option<crate::marketplace::Tracked>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pin: Option<crate::source::Pin>,
    pub digest: String,
    /// Global authorization for every project. Persisted as `enabled` for
    /// compatibility with existing profiles.
    pub enabled: bool,
    /// Explicit per-project grants keyed by absolute project root. Global
    /// authorization supersedes and clears this set.
    #[serde(default)]
    pub workspaces: BTreeSet<OsString>,
    /// Store only explicit overrides so new defaults apply on reload.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub settings: BTreeMap<String, serde_json::Value>,
    /// Host-only installation identity, preserved on reload, retired on uninstall.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storage_id: Option<String>,
}

impl Record {
    // Never derive a removal path from an arbitrary registry string.
    pub fn valid_digest(&self) -> bool {
        self.digest.len() == 64 && self.digest.bytes().all(|c| c.is_ascii_hexdigit())
    }

    /// Global grants cover every project and never keep redundant project entries.
    pub fn normalize_authorization(&mut self) {
        if self.enabled {
            self.workspaces.clear();
        }
    }

    pub fn global_authorized(&self) -> bool {
        self.enabled
    }

    pub fn workspace_authorized(&self, workspace: Option<&OsString>) -> bool {
        !self.enabled && workspace.is_some_and(|root| self.workspaces.contains(root))
    }

    pub fn workspace_grants(&self) -> usize {
        if self.enabled {
            0
        } else {
            self.workspaces.len()
        }
    }
}

#[derive(Default, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Index {
    pub records: BTreeMap<String, Record>,
    #[serde(default)]
    pub marketplace: crate::marketplace::Preferences,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub disabled_builtins: BTreeSet<String>,
    pub theme: Option<String>,
}

impl Index {
    pub(super) fn read(dir: &Path) -> Result<Self, String> {
        let path = dir.join("registry.json");
        if !path.try_exists().map_err(|e| e.to_string())? {
            let mut index = Self::default();
            index.marketplace.settings.zed_registries = vec![ZedRegistrySource::official()];
            return Ok(index);
        }
        serde_json::from_slice(&read_bounded(&path, 4 << 20)?)
            .map_err(|e| format!("registry.json: {e}"))
    }

    pub fn commit(&self, dir: &Path) -> Result<(), String> {
        let data = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        if data.len() > 4 << 20 {
            return Err("Plugin registry too large".into());
        }
        let mut file = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
        file.write_all(&data).map_err(|e| e.to_string())?;
        file.as_file().sync_all().map_err(|e| e.to_string())?;
        file.persist(dir.join("registry.json"))
            .map_err(|e| e.to_string())?;
        Ok(())
    }
}

pub(super) struct Loaded {
    pub grammars: BTreeMap<String, Arc<[u8]>>,
    pub manifest: PluginManifest,
    pub themes: Vec<Theme>,
    pub icon_themes: Vec<IconTheme>,
}

#[derive(Clone)]
pub(super) struct Entry {
    pub diagnostics: Arc<std::sync::Mutex<crate::api::PluginDiagnostic>>,
    pub package: Result<Arc<Loaded>, String>,
    pub compiled: Arc<OnceLock<Result<Compiled, String>>>,
}

impl Entry {
    pub fn new(package: Result<&Package, String>) -> Self {
        Self {
            diagnostics: Default::default(),
            package: package.map(|p| {
                Arc::new(Loaded {
                    grammars: p.grammars.clone(),
                    manifest: p.manifest.clone(),
                    themes: p.themes.clone(),
                    icon_themes: p.icon_themes.clone(),
                })
            }),
            compiled: Arc::default(),
        }
    }
    pub fn loaded(&self, started: std::time::Instant) {
        let mut d = self.diagnostics.lock().unwrap_or_else(|e| e.into_inner());
        d.load_micros = d
            .load_micros
            .saturating_add(started.elapsed().as_micros() as u64);
    }
    pub fn runtime_failure(&self, failure: crate::runtime::RuntimeFailure) {
        use crate::runtime::RuntimeFailure;
        let mut d = self.diagnostics.lock().unwrap_or_else(|e| e.into_inner());
        match failure {
            RuntimeFailure::Timeout => d.timeouts = d.timeouts.saturating_add(1),
            RuntimeFailure::Trap => d.traps = d.traps.saturating_add(1),
        }
    }
    pub fn failure(&self, error: &str) {
        let mut d = self.diagnostics.lock().unwrap_or_else(|e| e.into_inner());
        d.recent_error = Some(error.chars().take(1024).collect());
    }
    pub fn cancel(&self) {
        if let Some(Ok(compiled)) = self.compiled.get() {
            compiled.cancel();
        }
    }
}

#[derive(Clone, Default)]
pub(super) struct Registry {
    pub project: Option<crate::api::host::Project>,
    pub workspace: Option<OsString>,
    /// Explicit workspace overrides loaded from `.open-deveco/plugin-settings.json`.
    pub workspace_settings: BTreeMap<String, BTreeMap<String, serde_json::Value>>,
    pub index: Index,
    pub entries: BTreeMap<String, Entry>,
    pub builtins: BTreeMap<String, Arc<PluginManifest>>,
    pub catalog: Arc<Catalog>,
}

impl Registry {
    pub fn load(dir: &Path) -> Result<Self, String> {
        let index = Index::read(dir)?;
        let mut entries = BTreeMap::new();
        for (id, record) in &index.records {
            let started = std::time::Instant::now();
            let result = if record.valid_digest() {
                Package::read(&dir.join("packages").join(&record.digest)).and_then(|package| {
                    if package.digest != record.digest || package.manifest.id != *id {
                        return Err("Package fingerprint mismatch".into());
                    }
                    if let Some(market) = &record.market
                        && market.kind == MarketplaceSourceKind::OpenDevEcoSigned
                    {
                        let pin = record.pin.as_ref().ok_or("Missing marketplace signature")?;
                        pin.check_key(&market.source.public_key)?;
                    }
                    if let Some(pin) = &record.pin {
                        pin.verify(&package)?;
                    }
                    Ok(package)
                })
            } else {
                Err("Invalid package digest".into())
            };
            let entry = Entry::new(result.as_ref().map_err(Clone::clone));
            entry.loaded(started);
            entries.insert(id.clone(), entry);
        }
        let mut registry = Self {
            index,
            entries,
            builtins: BTreeMap::new(),
            project: None,
            workspace: None,
            workspace_settings: BTreeMap::new(),
            catalog: Arc::default(),
        };
        let saved = registry.index.theme.clone();
        registry.rebuild()?;
        registry.index.theme = saved;
        Ok(registry)
    }

    pub(super) fn exclude_shadowed(&mut self) {
        // Ignore only the colliding package for this host. Preserve the
        // installation and approvals on disk for unrelated embedding hosts.
        let conflicts: Vec<_> = self
            .entries
            .iter()
            .filter_map(|(id, entry)| {
                let package = entry.package.as_ref().ok()?;
                self.check_reserved(&package.manifest)
                    .err()
                    .map(|reason| (id.clone(), reason))
            })
            .collect();
        for (id, reason) in conflicts {
            log::warn!("Ignoring installed plugin {id}: {reason}");
            self.entries.insert(id, Entry::new(Err(reason)));
        }
    }

    pub fn check_reserved(&self, manifest: &PluginManifest) -> Result<(), String> {
        if self.builtins.contains_key(&manifest.id) {
            return Err(format!("Cannot replace built-in plugin: {}", manifest.id));
        }
        for language in &manifest.languages {
            if self.builtins.values().any(|builtin| {
                builtin
                    .languages
                    .iter()
                    .any(|reserved| reserved.id == language.id)
            }) {
                return Err(format!("Reserved built-in language ID: {}", language.id));
            }
        }
        Ok(())
    }

    /// Migrate saved overrides against the current schemas and drop workspace
    /// values that are now equal to the global layer or no longer declared.
    fn migrate_settings(&mut self) {
        let mut records = Vec::new();
        let mut workspaces = Vec::new();
        for (id, entry) in &self.entries {
            let Ok(loaded) = &entry.package else {
                continue;
            };
            let manifest = &loaded.manifest;
            let Some(record) = self.index.records.get(id) else {
                continue;
            };
            let global = manifest.migrate_settings(&record.settings);
            if global != record.settings {
                records.push((id.clone(), global.clone()));
            }
            if let Some(saved) = self.workspace_settings.get(id) {
                let migrated = manifest.migrate_settings(saved);
                let defaults = manifest.effective_settings(&global).unwrap_or_default();
                let normalized = migrated
                    .into_iter()
                    .filter(|(key, value)| defaults.get(key) != Some(value))
                    .collect::<BTreeMap<_, _>>();
                if &normalized != saved {
                    workspaces.push((id.clone(), normalized));
                }
            }
        }
        for (id, settings) in records {
            if let Some(record) = self.index.records.get_mut(&id) {
                record.settings = settings;
            }
        }
        for (id, settings) in workspaces {
            self.workspace_settings.insert(id, settings);
        }
    }

    /// Migrate legacy profiles which stored project entries next to a global
    /// grant. Global authorization wins and the redundant entries are dropped.
    fn migrate_authorizations(&mut self) {
        for record in self.index.records.values_mut() {
            record.normalize_authorization();
        }
    }

    /// Detect conflicts before publishing anything. Refresh cannot leave partial registrations.
    pub fn rebuild(&mut self) -> Result<(), String> {
        self.migrate_authorizations();
        self.migrate_settings();
        let mut catalog = Catalog {
            workspace_active: self.workspace.is_some(),
            builtin_languages: !self.builtins.is_empty(),
            generation: self.catalog.generation + 1,
            ..Default::default()
        };
        let mut seen = BTreeSet::new();
        let mut reserve = |kind: &str, key: &str| {
            if seen.insert((kind.to_owned(), key.to_owned())) {
                Ok(())
            } else {
                Err(format!("Conflicting {kind}: {key}"))
            }
        };
        for (id, manifest) in &self.builtins {
            let enabled = !self.index.disabled_builtins.contains(id);
            for language in &manifest.languages {
                reserve("language", &language.id)?;
            }
            catalog.plugins.push(PluginInfo {
                id: id.clone(),
                name: manifest.name.clone(),
                names: manifest.names.clone(),
                descriptions: manifest.descriptions.clone(),
                version: manifest.version.clone(),
                description: manifest.description.clone(),
                builtin: true,
                enabled,
                authorized: enabled,
                global_authorized: enabled,
                ..Default::default()
            });
            if enabled {
                catalog.languages.extend_from_slice(&manifest.languages);
            }
        }
        let active_workspace = self.workspace.clone();
        for (id, entry) in &self.entries {
            // Old profiles may contain an ID which the embedding application
            // subsequently bundled. Never publish two identities for it.
            if self.builtins.contains_key(id) {
                continue;
            }
            let record = &self.index.records[id];
            let global_authorized = record.global_authorized() && !record.withdrawn();
            let workspace_authorized =
                record.workspace_authorized(active_workspace.as_ref()) && !record.withdrawn();
            let workspace_grants = record.workspace_grants();
            let workspace_only =
                workspace_authorized && !global_authorized && workspace_grants == 1;
            let loaded = match &entry.package {
                Ok(p) => p,
                Err(err) => {
                    catalog.plugins.push(PluginInfo {
                        id: id.clone(),
                        name: id.clone(),
                        signed: record.pin.is_some(),
                        error: Some(err.clone()),
                        ..Default::default()
                    });
                    continue;
                }
            };
            let m = &loaded.manifest;
            let authorized = !record.withdrawn() && (global_authorized || workspace_authorized);
            let global_values = m.effective_settings(&record.settings);
            let error = global_values.as_ref().err().cloned();
            let workspace_overrides = self.workspace_settings.get(id).cloned().unwrap_or_default();
            let values = m
                .effective_scoped_settings(&record.settings, &workspace_overrides)
                .or_else(|_| global_values.clone());
            let enabled = authorized && error.is_none();
            catalog.plugins.push(PluginInfo {
                id: id.clone(),
                name: m.name.clone(),
                names: m.names.clone(),
                descriptions: m.descriptions.clone(),
                signed: record.pin.is_some(),
                builtin: false,
                host: m.host.clone(),
                version: m.version.clone(),
                description: m.description.clone(),
                enabled,
                authorized,
                global_authorized,
                workspace_authorized,
                workspace_grants,
                dependencies: m.dependencies.clone(),
                workspace_only,
                permissions: m.permissions.clone(),
                settings: m.settings.clone(),
                values: values.unwrap_or_default(),
                global_values: global_values.unwrap_or_default(),
                workspace_values: workspace_overrides,
                error: error.clone(),
            });
        }
        crate::dependency::resolve(&mut catalog.plugins);
        for plugin in &catalog.plugins {
            if plugin.builtin {
                continue;
            }
            let id = &plugin.id;
            let record = &self.index.records[id];
            let entry = &self.entries[id];
            let Ok(loaded) = &entry.package else { continue };
            let m = &loaded.manifest;
            // Reserve identifiers across authorized scopes before publishing.
            // A later workspace switch cannot introduce new conflicts.
            if record.withdrawn() || (!record.enabled && record.workspaces.is_empty()) {
                continue;
            }
            for cmd in &m.commands {
                reserve("command", &cmd.id)?;
                if !cmd.keybinding.is_empty() {
                    reserve("keybinding", &cmd.keybinding.to_ascii_lowercase())?;
                }
            }
            for lang in &m.languages {
                reserve("language", &lang.id)?;
                for ext in &lang.extensions {
                    reserve("extension", &ext.to_ascii_lowercase())?;
                }
                for file in &lang.filenames {
                    reserve("filename", file)?;
                }
            }
            for theme in &loaded.themes {
                reserve("theme", &theme.id)?;
            }
            for icon_theme in &loaded.icon_themes {
                reserve("icon_theme", &icon_theme.id)?;
            }
            for ext in &m.extensions {
                reserve("contribution", &ext.id)?;
            }
            if !plugin.enabled {
                continue;
            }
            catalog.themes.extend_from_slice(&loaded.themes);
            catalog.icon_themes.extend_from_slice(&loaded.icon_themes);
            catalog.commands.extend_from_slice(&m.commands);
            catalog.menus.extend_from_slice(&m.menus);
            catalog.action_groups.extend_from_slice(&m.action_groups);
            catalog.languages.extend_from_slice(&m.languages);
            catalog.extensions.extend_from_slice(&m.extensions);
        }
        catalog.menus.sort_by(|a, b| {
            (&a.location, &a.group, a.order, &a.command).cmp(&(
                &b.location,
                &b.group,
                b.order,
                &b.command,
            ))
        });
        catalog.action_groups.sort_by(|a, b| {
            (&a.location, &a.group, a.order, &a.id).cmp(&(&b.location, &b.group, b.order, &b.id))
        });
        catalog.active_theme = self
            .index
            .theme
            .clone()
            .filter(|id| catalog.themes.iter().any(|t| t.id == *id));
        if self
            .index
            .theme
            .as_ref()
            .is_some_and(|id| !seen.contains(&("theme".to_string(), id.to_owned())))
        {
            self.index.theme = None;
        }
        // Drop cached instances when a required provider disappears. The
        // publishing host cancels the old handle only after a successful swap.
        let active: BTreeSet<_> = catalog
            .plugins
            .iter()
            .filter(|p| p.enabled)
            .map(|p| &p.id)
            .collect();
        for old in &self.catalog.plugins {
            if old.enabled
                && !active.contains(&old.id)
                && let Some(entry) = self.entries.get_mut(&old.id)
            {
                entry.compiled = Arc::default();
            }
        }
        self.catalog = Arc::new(catalog);
        Ok(())
    }
}

/// Coordinate multiple IDE windows/processes without locking the UI or losing updates.
pub(super) fn writer_lock(dir: &Path) -> Result<File, String> {
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("registry.lock"))
        .map_err(|e| e.to_string())?;
    file.try_lock()
        .map_err(|e| format!("Plugin registry is in use: {e}"))?;
    Ok(file)
}

pub(super) fn remove_copy(dir: &Path, digest: &str) {
    if crate::source::hex::<32>(digest).is_ok() {
        let path = dir.join("packages").join(digest);
        if let Err(e) = fs::remove_dir_all(&path)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            log::warn!("Could not retire plugin {digest}: {e}");
        }
    }
}

#[test]
fn diagnostics_are_per_package_and_track_runtime_failures() {
    let entry = Entry::new(Err("unavailable".into()));
    let live = entry.clone();
    entry.runtime_failure(crate::runtime::RuntimeFailure::Timeout);
    live.runtime_failure(crate::runtime::RuntimeFailure::Trap);
    live.failure("Plugin timed out"); // A guest-supplied message cannot increment host counters.
    live.failure("Invalid plugin response");
    let data = entry.diagnostics.lock().unwrap();
    assert_eq!((data.timeouts, data.traps), (1, 1));
    assert_eq!(
        data.recent_error.as_deref(),
        Some("Invalid plugin response")
    );
    let replacement = Entry::new(Err("unavailable".into()));
    assert_eq!(replacement.diagnostics.lock().unwrap().traps, 0);
}
