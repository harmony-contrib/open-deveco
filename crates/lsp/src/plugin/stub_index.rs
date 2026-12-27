//! SQLite-backed persistent stub index for `index.provider` plugins.
//!
//! Stores extracted stub keys on disk (or configurable DB path) keyed by
//! `(provider_id, rel_path)` with content-hash + plugin-version incremental
//! invalidation so key lookups never re-serialize full documents to Wasm.
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use open_deveco_core::plugin::point::ExtensionPoint;
use open_deveco_core::plugin::point::code_insight::{
    IndexFileInput, IndexProvider, IndexProviderConfig, IndexStubEntry,
};
use open_deveco_core::{
    CompletionKind, CoreError, CoreResult, LanguageId, TaskContext, TextPosition, TextRange,
    WatchedFileChange, WatchedFileKind, WorkspaceSymbol,
};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value;

use crate::LspManager;
use crate::plugin::inactive;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginStubRecord {
    pub provider_id: String,
    pub path: PathBuf,
    pub key: String,
    pub kind: String,
    pub name: String,
    pub container: Option<String>,
    pub range: TextRange,
    pub payload: Value,
}

#[derive(Default)]
pub(crate) struct StubIndexState {
    db_override: Option<PathBuf>,
    open: Mutex<Option<(PathBuf, Connection)>>,
    dirty_paths: Mutex<BTreeSet<PathBuf>>,
    inventory_root: Mutex<Option<PathBuf>>,
    inventory_files: Mutex<BTreeSet<PathBuf>>,
}

fn db_err(err: rusqlite::Error) -> CoreError {
    CoreError::ProcessFailed(format!("plugin stub index sqlite error: {err}"))
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// Deterministic 128-bit FNV-1a + length fingerprint (stable across runs).
pub(crate) fn content_hash(text: &str) -> String {
    let mut h1: u64 = 0xcbf2_9ce4_8422_2325;
    let mut h2: u64 = 0xaf63_bd4c_8601_b7df;
    for &b in text.as_bytes() {
        h1 ^= u64::from(b);
        h1 = h1.wrapping_mul(0x0100_0000_01b3);
        h2 = h2.rotate_left(7) ^ u64::from(b);
        h2 = h2.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    }
    format!("{}:{h1:016x}{h2:016x}", text.len())
}

fn workspace_hash(root: &Path) -> String {
    let canonical = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    content_hash(&canonical.to_string_lossy())
}

fn init_schema(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         CREATE TABLE IF NOT EXISTS indexed_files (
             provider_id TEXT NOT NULL,
             plugin_id TEXT NOT NULL,
             plugin_version TEXT NOT NULL,
             stub_version INTEGER NOT NULL,
             path TEXT NOT NULL,
             content_hash TEXT NOT NULL,
             updated_at INTEGER NOT NULL,
             PRIMARY KEY (provider_id, path)
         );
         CREATE TABLE IF NOT EXISTS stub_entries (
             provider_id TEXT NOT NULL,
             path TEXT NOT NULL,
             key TEXT NOT NULL,
             kind TEXT NOT NULL,
             name TEXT NOT NULL,
             container TEXT,
             start_line INTEGER NOT NULL,
             start_col INTEGER NOT NULL,
             end_line INTEGER NOT NULL,
             end_col INTEGER NOT NULL,
             payload_json TEXT NOT NULL
         );
         CREATE INDEX IF NOT EXISTS idx_stub_entries_key ON stub_entries (key, provider_id);
         CREATE INDEX IF NOT EXISTS idx_stub_entries_path ON stub_entries (provider_id, path);",
    )
}

fn default_db_path(root: &Path) -> PathBuf {
    let dir = open_deveco_core::AppPaths::discover()
        .data_dir
        .join("plugin-index");
    let tag = workspace_hash(root);
    let hex = tag.split(':').nth(1).unwrap_or("default");
    dir.join(format!("{hex}.sqlite"))
}

fn stub_kind_to_completion(kind: &str) -> CompletionKind {
    match kind.to_ascii_lowercase().as_str() {
        "class" => CompletionKind::Class,
        "struct" => CompletionKind::Struct,
        "interface" | "trait" => CompletionKind::Interface,
        "function" => CompletionKind::Function,
        "method" => CompletionKind::Method,
        "property" | "field" => CompletionKind::Property,
        "variable" | "const" | "constant" => CompletionKind::Variable,
        "keyword" => CompletionKind::Keyword,
        "snippet" => CompletionKind::Snippet,
        _ => CompletionKind::Text,
    }
}

fn normalize_rel_path(root: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(root).ok()?;
    let mut parts = Vec::new();
    for comp in rel.components() {
        let std::path::Component::Normal(seg) = comp else {
            return None;
        };
        parts.push(seg.to_string_lossy().into_owned());
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

fn matches_provider(path: &Path, lang_id: &str, cfg: &IndexProviderConfig) -> bool {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(str::to_ascii_lowercase);
    let ext_match = ext.as_deref().is_some_and(|e| {
        cfg.extensions.iter().any(|candidate| {
            let trimmed = candidate.trim_start_matches('.').to_ascii_lowercase();
            trimmed == e
        })
    });
    let lang_match = cfg
        .languages
        .iter()
        .any(|l| l == "*" || l.eq_ignore_ascii_case(lang_id));
    match (cfg.languages.is_empty(), cfg.extensions.is_empty()) {
        (true, true) => true,
        (false, true) => lang_match,
        (true, false) => ext_match,
        (false, false) => lang_match || ext_match,
    }
}

fn resolved_lang_name(path: &Path, catalog: &open_deveco_core::plugin::Catalog) -> String {
    if let Some(plugin_lang) = catalog.language_for_path(path) {
        return format!("plugin:{}", plugin_lang.id);
    }
    match LanguageId::from_path(path, catalog) {
        LanguageId::ArkTs => "arkts",
        LanguageId::TypeScript => "typescript",
        LanguageId::Cpp => "cpp",
        LanguageId::Rust => "rust",
        LanguageId::Cangjie => "cangjie",
        LanguageId::Json5 => "json5",
        LanguageId::Css => "css",
        LanguageId::Hml => "hml",
        LanguageId::Idl => "idl",
        LanguageId::Taihe => "taihe",
        LanguageId::CMake => "cmake",
        LanguageId::PlainText => "plaintext",
        LanguageId::Plugin => "plugin",
    }
    .to_owned()
}

impl StubIndexState {
    pub(crate) fn set_db_path(&mut self, path: PathBuf) {
        self.db_override = Some(path);
        *self.open.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    fn with_conn<T>(
        &self,
        root: Option<&Path>,
        action: impl FnOnce(&mut Connection) -> CoreResult<T>,
    ) -> CoreResult<T> {
        let target = self
            .db_override
            .clone()
            .or_else(|| root.map(default_db_path))
            .ok_or_else(|| CoreError::InvalidInput("No plugin stub index workspace".into()))?;
        let mut guard = self.open.lock().unwrap_or_else(|e| e.into_inner());
        let needs_open = guard.as_ref().is_none_or(|(p, _)| p != &target);
        if needs_open {
            if let Some(parent) = target.parent()
                && !parent.as_os_str().is_empty()
            {
                std::fs::create_dir_all(parent)
                    .map_err(|e| CoreError::ProcessFailed(format!("{}: {e}", parent.display())))?;
            }
            let conn = Connection::open(&target).map_err(db_err)?;
            init_schema(&conn).map_err(db_err)?;
            *guard = Some((target.clone(), conn));
        }
        let (_, conn) = guard.as_mut().expect("opened above");
        action(conn)
    }
}

impl LspManager {
    /// Pin the on-disk SQLite file path for `index.provider` stub persistence.
    pub fn with_plugin_index_db_path(self, path: impl Into<PathBuf>) -> Self {
        let mut state = StubIndexState::default();
        state.set_db_path(path.into());
        *self.plugins.stubs.lock().unwrap_or_else(|e| e.into_inner()) = state;
        self
    }

    pub(crate) fn set_stub_workspace_files(&self, root: &Path, paths: &[PathBuf]) {
        let filtered: BTreeSet<PathBuf> = paths
            .iter()
            .filter(|p| {
                let Ok(rel) = p.strip_prefix(root) else {
                    return false;
                };
                rel.components().all(|c| {
                    let std::path::Component::Normal(s) = c else {
                        return false;
                    };
                    let s = s.to_string_lossy();
                    !s.starts_with('.')
                        && !matches!(
                            s.as_ref(),
                            "node_modules" | "oh_modules" | "target" | "build"
                        )
                })
            })
            .cloned()
            .collect();
        let state = self.plugins.stubs.lock().unwrap_or_else(|e| e.into_inner());
        *state
            .inventory_root
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(root.to_path_buf());
        *state
            .inventory_files
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = filtered;
    }

    /// Incrementally synchronize all enabled `index.provider` plugins against
    /// workspace files, skipping files whose `(content_hash, plugin_version,
    /// stub_version)` already matches the persisted SQLite index.
    pub fn sync_plugin_stub_index(&self) -> CoreResult<usize> {
        self.sync_plugin_stub_index_with_progress(&TaskContext::default())
    }

    pub(crate) fn sync_plugin_stub_index_with_progress(
        &self,
        task: &TaskContext,
    ) -> CoreResult<usize> {
        task.check()?;
        let Some(service) = self.plugins.service.as_ref() else {
            return Ok(0);
        };
        let Some(root) = self.workspace_root_snapshot() else {
            return Ok(0);
        };
        let binding = IndexProvider::bind(service.as_ref());
        let providers = binding.providers();
        let catalog = service.catalog();
        let plugin_versions: BTreeMap<&str, &str> = catalog
            .plugins
            .iter()
            .map(|p| (p.id.as_str(), p.version.as_str()))
            .collect();

        let mut files_to_index = Vec::<(PathBuf, String, String, String)>::new();
        if !providers.is_empty() {
            // Collect unique eligible workspace candidate files (inventory + stub inventory + open docs).
            let mut candidates = BTreeSet::<PathBuf>::new();
            {
                let disk = self.plugins.disk.read().unwrap_or_else(|e| e.into_inner());
                for path in disk.files.iter() {
                    if path.starts_with(&root) {
                        candidates.insert(path.clone());
                    }
                }
            }
            {
                let state = self.plugins.stubs.lock().unwrap_or_else(|e| e.into_inner());
                let inv_root = state
                    .inventory_root
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                if inv_root.as_deref() == Some(root.as_path()) {
                    for path in state
                        .inventory_files
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .iter()
                    {
                        candidates.insert(path.clone());
                    }
                }
            }
            {
                let docs = self.docs.read().unwrap_or_else(|e| e.into_inner());
                for path in docs.keys() {
                    if path.starts_with(&root) {
                        candidates.insert(path.clone());
                    }
                }
            }

            for path in candidates {
                let Some(rel) = normalize_rel_path(&root, &path) else {
                    continue;
                };
                let text = if let Some(content) = self
                    .docs
                    .read()
                    .unwrap_or_else(|e| e.into_inner())
                    .get(&path)
                    .map(|d| d.content.clone())
                {
                    content
                } else {
                    let Ok(Some(text)) = super::index::read(&root, &path) else {
                        continue;
                    };
                    text
                };
                let lang_id = resolved_lang_name(&path, &catalog);
                files_to_index.push((path, rel, lang_id, text));
            }
        }

        // Snapshot existing SQLite state quickly so no DB lock is held during Wasm execution.
        let stub_state = self.plugins.stubs.lock().unwrap_or_else(|e| e.into_inner());
        let existing: BTreeMap<(String, String), (String, u32, String)> =
            stub_state.with_conn(Some(&root), |conn| {
                let mut stmt = conn
                    .prepare(
                        "SELECT provider_id, path, plugin_version, stub_version, content_hash
                         FROM indexed_files",
                    )
                    .map_err(db_err)?;
                let mut rows = stmt.query([]).map_err(db_err)?;
                let mut map = BTreeMap::new();
                while let Some(row) = rows.next().map_err(db_err)? {
                    let pid: String = row.get(0).map_err(db_err)?;
                    let path: String = row.get(1).map_err(db_err)?;
                    let pver: String = row.get(2).map_err(db_err)?;
                    let sver: u32 = row.get::<_, i64>(3).map_err(db_err)? as u32;
                    let hash: String = row.get(4).map_err(db_err)?;
                    map.insert((pid, path), (pver, sver, hash));
                }
                Ok(map)
            })?;
        drop(stub_state);

        let mut active_pairs = BTreeSet::<(String, String)>::new();
        struct IndexedBatch {
            provider_id: String,
            plugin_id: String,
            plugin_version: String,
            stub_version: u32,
            rel_path: String,
            hash: String,
            stubs: Vec<IndexStubEntry>,
        }
        let mut updates = Vec::<IndexedBatch>::new();
        let total_work = files_to_index.len().max(1);
        for (idx, (abs_path, rel, lang_id, text)) in files_to_index.iter().enumerate() {
            task.report(idx, total_work)?;
            let hash = content_hash(text);
            for provider in providers {
                let Ok(cfg) = &provider.config else {
                    continue;
                };
                if !provider.executable || !matches_provider(abs_path, lang_id, cfg) {
                    continue;
                }
                let pver = plugin_versions
                    .get(provider.plugin_id.as_str())
                    .copied()
                    .unwrap_or("0");
                let key = (provider.id.clone(), rel.clone());
                active_pairs.insert(key.clone());
                if let Some((prev_pver, prev_sver, prev_hash)) = existing.get(&key)
                    && prev_pver == pver
                    && *prev_sver == cfg.stub_version
                    && *prev_hash == hash
                {
                    continue;
                }
                let output = binding
                    .invoke_with_text(
                        &provider.id,
                        text.clone(),
                        &IndexFileInput {
                            uri: rel.clone(),
                            language: lang_id.clone(),
                            text: text.clone(),
                        },
                    )
                    .map_err(|e| CoreError::ProcessFailed(e.to_string()))?;
                if service.catalog().generation != catalog.generation {
                    return Err(inactive());
                }
                updates.push(IndexedBatch {
                    provider_id: provider.id.clone(),
                    plugin_id: provider.plugin_id.clone(),
                    plugin_version: pver.to_owned(),
                    stub_version: cfg.stub_version,
                    rel_path: rel.clone(),
                    hash: hash.clone(),
                    stubs: output.stubs,
                });
            }
        }

        let stub_state = self.plugins.stubs.lock().unwrap_or_else(|e| e.into_inner());
        let written = stub_state.with_conn(Some(&root), |conn| {
            let tx = conn
                .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                .map_err(db_err)?;
            let ts = now_secs();
            if active_pairs.is_empty() {
                tx.execute("DELETE FROM stub_entries", []).map_err(db_err)?;
                tx.execute("DELETE FROM indexed_files", [])
                    .map_err(db_err)?;
            } else {
                for stale_key in existing.keys().filter(|k| !active_pairs.contains(*k)) {
                    tx.execute(
                        "DELETE FROM stub_entries WHERE provider_id = ?1 AND path = ?2",
                        params![stale_key.0, stale_key.1],
                    )
                    .map_err(db_err)?;
                    tx.execute(
                        "DELETE FROM indexed_files WHERE provider_id = ?1 AND path = ?2",
                        params![stale_key.0, stale_key.1],
                    )
                    .map_err(db_err)?;
                }
            }
            for batch in updates {
                tx.execute(
                    "DELETE FROM stub_entries WHERE provider_id = ?1 AND path = ?2",
                    params![batch.provider_id, batch.rel_path],
                )
                .map_err(db_err)?;
                {
                    let mut insert_stub = tx
                        .prepare_cached(
                            "INSERT INTO stub_entries
                             (provider_id, path, key, kind, name, container, start_line, start_col, end_line, end_col, payload_json)
                             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                        )
                        .map_err(db_err)?;
                    for stub in &batch.stubs {
                        let payload_json =
                            serde_json::to_string(&stub.payload).unwrap_or_else(|_| "null".into());
                        insert_stub
                            .execute(params![
                                batch.provider_id,
                                batch.rel_path,
                                stub.key,
                                stub.kind,
                                stub.name,
                                stub.container,
                                i64::from(stub.start_line),
                                i64::from(stub.start_col),
                                i64::from(stub.end_line),
                                i64::from(stub.end_col),
                                payload_json,
                            ])
                            .map_err(db_err)?;
                    }
                }
                tx.execute(
                    "INSERT INTO indexed_files
                     (provider_id, plugin_id, plugin_version, stub_version, path, content_hash, updated_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                     ON CONFLICT(provider_id, path) DO UPDATE SET
                        plugin_id = excluded.plugin_id,
                        plugin_version = excluded.plugin_version,
                        stub_version = excluded.stub_version,
                        content_hash = excluded.content_hash,
                        updated_at = excluded.updated_at",
                    params![
                        batch.provider_id,
                        batch.plugin_id,
                        batch.plugin_version,
                        i64::from(batch.stub_version),
                        batch.rel_path,
                        batch.hash,
                        ts,
                    ],
                )
                .map_err(db_err)?;
            }
            let total_stubs: i64 = tx
                .query_row("SELECT COUNT(*) FROM stub_entries", [], |r| r.get(0))
                .map_err(db_err)?;
            tx.commit().map_err(db_err)?;
            Ok(total_stubs as usize)
        })?;
        task.report(total_work, total_work)?;
        Ok(written)
    }

    /// Incrementally re-index or invalidate stub entries after open/change/save/watch events.
    pub(crate) fn update_stub_file(&self, path: &Path, text: Option<&str>) -> CoreResult<()> {
        let Some(root) = self.workspace_root_snapshot() else {
            return Ok(());
        };
        let Some(rel) = normalize_rel_path(&root, path) else {
            return Ok(());
        };
        let Some(text) = text else {
            let stub_state = self.plugins.stubs.lock().unwrap_or_else(|e| e.into_inner());
            return stub_state.with_conn(Some(&root), |conn| {
                let tx = conn
                    .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                    .map_err(db_err)?;
                tx.execute("DELETE FROM stub_entries WHERE path = ?1", params![rel])
                    .map_err(db_err)?;
                tx.execute("DELETE FROM indexed_files WHERE path = ?1", params![rel])
                    .map_err(db_err)?;
                tx.commit().map_err(db_err)
            });
        };
        let Some(service) = self.plugins.service.as_ref() else {
            return Ok(());
        };
        let binding = IndexProvider::bind(service.as_ref());
        let providers = binding.providers();
        if providers.is_empty() {
            return Ok(());
        }

        let catalog = service.catalog();
        let lang_id = resolved_lang_name(path, &catalog);
        let hash = content_hash(text);
        let mut updates = Vec::new();
        for provider in providers {
            let Ok(cfg) = &provider.config else {
                continue;
            };
            if !provider.executable || !matches_provider(path, &lang_id, cfg) {
                continue;
            }
            let pver = catalog
                .plugins
                .iter()
                .find(|p| p.id == provider.plugin_id)
                .map_or("0", |p| p.version.as_str())
                .to_owned();
            let skip = self
                .plugins
                .stubs
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .with_conn(Some(&root), |conn| {
                    conn.query_row(
                        "SELECT plugin_version, stub_version, content_hash
                         FROM indexed_files WHERE provider_id = ?1 AND path = ?2",
                        params![provider.id, rel],
                        |r| {
                            Ok((
                                r.get::<_, String>(0)?,
                                r.get::<_, i64>(1)? as u32,
                                r.get::<_, String>(2)?,
                            ))
                        },
                    )
                    .optional()
                    .map_err(db_err)
                })?
                .is_some_and(|(pv, sv, ch)| pv == pver && sv == cfg.stub_version && ch == hash);
            if skip {
                continue;
            }
            let output = binding
                .invoke_with_text(
                    &provider.id,
                    text.to_owned(),
                    &IndexFileInput {
                        uri: rel.clone(),
                        language: lang_id.clone(),
                        text: text.to_owned(),
                    },
                )
                .map_err(|e| CoreError::ProcessFailed(e.to_string()))?;
            if service.catalog().generation != catalog.generation {
                return Err(inactive());
            }
            updates.push((
                provider.id.clone(),
                provider.plugin_id.clone(),
                pver,
                cfg.stub_version,
                output.stubs,
            ));
        }

        if updates.is_empty() {
            return Ok(());
        }
        let stub_state = self.plugins.stubs.lock().unwrap_or_else(|e| e.into_inner());
        stub_state.with_conn(Some(&root), |conn| {
            let tx = conn
                .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                .map_err(db_err)?;
            let ts = now_secs();
            for (provider_id, plugin_id, pver, sver, stubs) in updates {
                tx.execute(
                    "DELETE FROM stub_entries WHERE provider_id = ?1 AND path = ?2",
                    params![provider_id, rel],
                )
                .map_err(db_err)?;
                {
                    let mut stmt = tx
                        .prepare_cached(
                            "INSERT INTO stub_entries
                             (provider_id, path, key, kind, name, container, start_line, start_col, end_line, end_col, payload_json)
                             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                        )
                        .map_err(db_err)?;
                    for stub in stubs {
                        let payload_json =
                            serde_json::to_string(&stub.payload).unwrap_or_else(|_| "null".into());
                        stmt.execute(params![
                            provider_id,
                            rel,
                            stub.key,
                            stub.kind,
                            stub.name,
                            stub.container,
                            i64::from(stub.start_line),
                            i64::from(stub.start_col),
                            i64::from(stub.end_line),
                            i64::from(stub.end_col),
                            payload_json,
                        ])
                        .map_err(db_err)?;
                    }
                }
                tx.execute(
                    "INSERT INTO indexed_files
                     (provider_id, plugin_id, plugin_version, stub_version, path, content_hash, updated_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                     ON CONFLICT(provider_id, path) DO UPDATE SET
                        plugin_id = excluded.plugin_id,
                        plugin_version = excluded.plugin_version,
                        stub_version = excluded.stub_version,
                        content_hash = excluded.content_hash,
                        updated_at = excluded.updated_at",
                    params![provider_id, plugin_id, pver, i64::from(sver), rel, hash, ts],
                )
                .map_err(db_err)?;
            }
            tx.commit().map_err(db_err)
        })
    }

    pub(crate) fn apply_stub_watched_changes(&self, changes: &[WatchedFileChange]) {
        let root = self.workspace_root_snapshot();
        for change in changes {
            let result = match change.kind {
                WatchedFileKind::Deleted => {
                    if let Some(root) = &root {
                        let state = self.plugins.stubs.lock().unwrap_or_else(|e| e.into_inner());
                        if state
                            .inventory_root
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .as_deref()
                            == Some(root.as_path())
                        {
                            state
                                .inventory_files
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .remove(&change.path);
                        }
                    }
                    self.update_stub_file(&change.path, None)
                }
                WatchedFileKind::Created | WatchedFileKind::Changed => {
                    if change.kind == WatchedFileKind::Created
                        && let Some(root) = &root
                        && change.path.starts_with(root)
                    {
                        let state = self.plugins.stubs.lock().unwrap_or_else(|e| e.into_inner());
                        if state
                            .inventory_root
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .as_deref()
                            == Some(root.as_path())
                        {
                            state
                                .inventory_files
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .insert(change.path.clone());
                        }
                    }
                    let text = root
                        .as_deref()
                        .and_then(|r| super::index::read(r, &change.path).ok().flatten());
                    match text {
                        Some(text) => self.update_stub_file(&change.path, Some(&text)),
                        None => self.update_stub_file(&change.path, None),
                    }
                }
            };
            if let Err(err) = result {
                log::debug!("Stub index watched update skipped: {err}");
            }
        }
    }

    /// On document close or closed-dirty flush, sync against disk instead of wiping persisted stubs.
    pub(crate) fn reload_or_drop_stub_file(&self, path: &Path) {
        {
            let state = self.plugins.stubs.lock().unwrap_or_else(|e| e.into_inner());
            state
                .dirty_paths
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(path);
        }
        let Some(root) = self.workspace_root_snapshot() else {
            return;
        };
        match super::index::read(&root, path) {
            Ok(Some(text)) => {
                let _ = self.update_stub_file(path, Some(&text));
            }
            Ok(None) => {
                let _ = self.update_stub_file(path, None);
            }
            Err(err) => {
                if !path.exists() {
                    let _ = self.update_stub_file(path, None);
                } else {
                    log::debug!(
                        "Keeping persisted stubs after disk read error for {}: {err}",
                        path.display()
                    );
                }
            }
        }
    }

    pub(crate) fn mark_stub_dirty(&self, path: &Path) {
        let state = self.plugins.stubs.lock().unwrap_or_else(|e| e.into_inner());
        state
            .dirty_paths
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(path.to_path_buf());
    }

    pub(crate) fn flush_dirty_stubs(&self) {
        let dirty = {
            let state = self.plugins.stubs.lock().unwrap_or_else(|e| e.into_inner());
            let mut set = state.dirty_paths.lock().unwrap_or_else(|e| e.into_inner());
            if set.is_empty() {
                return;
            }
            std::mem::take(&mut *set)
        };
        let docs = self.docs.read().unwrap_or_else(|e| e.into_inner());
        let snapshot: Vec<(PathBuf, Option<String>)> = dirty
            .into_iter()
            .map(|p| {
                let text = docs.get(&p).map(|d| d.content.clone());
                (p, text)
            })
            .collect();
        drop(docs);
        for (path, text) in snapshot {
            if let Some(text) = text {
                let _ = self.update_stub_file(&path, Some(&text));
            } else {
                self.reload_or_drop_stub_file(&path);
            }
        }
    }

    /// Query persisted SQLite `index.provider` stub records without waking Wasm.
    pub fn query_plugin_stubs(&self, key: &str, exact: bool) -> CoreResult<Vec<PluginStubRecord>> {
        self.flush_dirty_stubs();
        let root = self.workspace_root_snapshot();
        let active_ids: Option<BTreeSet<String>> = self.plugins.service.as_ref().map(|svc| {
            IndexProvider::bind(svc.as_ref())
                .providers()
                .iter()
                .filter(|p| p.executable && p.config.is_ok())
                .map(|p| p.id.clone())
                .collect()
        });
        if active_ids.as_ref().is_some_and(BTreeSet::is_empty) {
            return Ok(Vec::new());
        }
        let stub_state = self.plugins.stubs.lock().unwrap_or_else(|e| e.into_inner());
        let rows = stub_state.with_conn(root.as_deref(), |conn| {
            let mut out = Vec::new();
            let mut sql = String::from(
                "SELECT provider_id, path, key, kind, name, container, start_line, start_col, end_line, end_col, payload_json
                 FROM stub_entries",
            );
            let mut clauses = Vec::<String>::new();
            let mut bind = Vec::<rusqlite::types::Value>::new();
            if exact {
                bind.push(rusqlite::types::Value::Text(key.to_owned()));
                clauses.push(format!("key = ?{}", bind.len()));
            } else if !key.is_empty() {
                bind.push(rusqlite::types::Value::Text(key.to_owned()));
                clauses.push(format!("key >= ?{}", bind.len()));
                bind.push(rusqlite::types::Value::Text(format!("{key}\u{10ffff}")));
                clauses.push(format!("key < ?{}", bind.len()));
            }
            if let Some(ref set) = active_ids {
                let mut placeholders = Vec::with_capacity(set.len());
                for id in set {
                    bind.push(rusqlite::types::Value::Text(id.clone()));
                    placeholders.push(format!("?{}", bind.len()));
                }
                clauses.push(format!("provider_id IN ({})", placeholders.join(", ")));
            }
            if !clauses.is_empty() {
                sql.push_str(" WHERE ");
                sql.push_str(&clauses.join(" AND "));
            }
            sql.push_str(" LIMIT 512");

            let mut stmt = conn.prepare(&sql).map_err(db_err)?;
            let mut mapped = stmt
                .query(rusqlite::params_from_iter(bind))
                .map_err(db_err)?;
            while let Some(row) = mapped.next().map_err(db_err)? {
                let provider_id: String = row.get(0).map_err(db_err)?;
                let rel_path: String = row.get(1).map_err(db_err)?;
                let full_path = root
                    .as_deref()
                    .map_or_else(|| PathBuf::from(&rel_path), |r| r.join(&rel_path));
                let payload_json: String = row.get(10).map_err(db_err)?;
                let payload = serde_json::from_str(&payload_json).unwrap_or(Value::Null);
                out.push(PluginStubRecord {
                    provider_id,
                    path: full_path,
                    key: row.get(2).map_err(db_err)?,
                    kind: row.get(3).map_err(db_err)?,
                    name: row.get(4).map_err(db_err)?,
                    container: row.get(5).map_err(db_err)?,
                    range: TextRange {
                        start: TextPosition {
                            line: row.get::<_, i64>(6).map_err(db_err)? as u32,
                            column: row.get::<_, i64>(7).map_err(db_err)? as u32,
                        },
                        end: TextPosition {
                            line: row.get::<_, i64>(8).map_err(db_err)? as u32,
                            column: row.get::<_, i64>(9).map_err(db_err)? as u32,
                        },
                    },
                    payload,
                });
            }
            Ok(out)
        });
        match rows {
            Ok(list) => Ok(list),
            Err(CoreError::InvalidInput(_)) => Ok(Vec::new()),
            Err(other) => Err(other),
        }
    }

    pub(crate) fn stub_workspace_symbols(&self, query: &str) -> Vec<WorkspaceSymbol> {
        let Ok(records) = self.query_plugin_stubs(query, false) else {
            return Vec::new();
        };
        records
            .into_iter()
            .map(|r| WorkspaceSymbol {
                name: r.name,
                kind: stub_kind_to_completion(&r.kind),
                container: r.container,
                file: r.path,
                range: r.range,
            })
            .collect()
    }
}
