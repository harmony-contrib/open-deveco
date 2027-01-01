//! SQLite 本地工程记录持久化存储（记录用户打开与导入的项目列表）。

mod bookmarks;
mod breakpoints;
mod chats;
mod git_favorites;
mod history;

use open_deveco_core::path::{normalize_workspace_path, to_posix_rel_path};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use open_deveco_core::{
    CoreError, CoreResult, KeymapSettings, LayoutSettings, LocalHistoryEntry, ProjectInfo,
    RecentProjectRecord, RunConfigurations, ToolchainSettings, WorkspaceSession,
};
use rusqlite::{Connection, OptionalExtension, params};

/// 计算默认 SQLite 数据库文件路径（跨平台位于本地应用数据目录）。
pub fn default_db_path() -> PathBuf {
    open_deveco_core::AppPaths::discover()
        .data_dir
        .join("open-deveco.db")
}

/// 封装项目历史记录 SQLite 数据库连接与初始化。
#[derive(Debug, Clone)]
pub struct ProjectDb {
    db_path: PathBuf,
}

impl ProjectDb {
    pub fn new(db_path: PathBuf) -> Self {
        Self { db_path }
    }

    fn open_conn(&self) -> CoreResult<Connection> {
        if let Some(parent) = self.db_path.parent() {
            fs::create_dir_all(parent).map_err(|err| {
                CoreError::Internal(format!(
                    "failed to create db dir {}: {err}",
                    parent.display()
                ))
            })?;
        }
        let conn = Connection::open(&self.db_path).map_err(|err| {
            CoreError::Internal(format!(
                "failed to open sqlite {}: {err}",
                self.db_path.display()
            ))
        })?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS recent_projects (
                root_path TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                bundle_name TEXT,
                last_opened_ms INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS workspace_sessions (
                workspace_root TEXT PRIMARY KEY,
                snapshot TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS ai_chats (
                workspace_root TEXT NOT NULL,
                id INTEGER NOT NULL,
                revision INTEGER NOT NULL,
                title TEXT NOT NULL,
                exchanges TEXT NOT NULL,
                PRIMARY KEY(workspace_root, id)
            );
            CREATE INDEX IF NOT EXISTS idx_ai_chats_workspace_revision
                ON ai_chats (workspace_root, revision DESC);
            CREATE TABLE IF NOT EXISTS local_history (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                workspace_root TEXT NOT NULL,
                file_path TEXT NOT NULL,
                timestamp_ms INTEGER NOT NULL,
                label TEXT,
                content TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_local_history_ws_file_ts
                ON local_history (workspace_root, file_path, timestamp_ms DESC, id DESC);
            CREATE INDEX IF NOT EXISTS idx_local_history_time ON local_history(timestamp_ms);
            CREATE TABLE IF NOT EXISTS history_details (
                id INTEGER PRIMARY KEY,
                change_id INTEGER NOT NULL,
                kind INTEGER NOT NULL,
                deletion INTEGER NOT NULL
            );
            CREATE TRIGGER IF NOT EXISTS history_remove_details AFTER DELETE ON local_history
            BEGIN DELETE FROM history_details WHERE id = OLD.id; END;
            CREATE TABLE IF NOT EXISTS bookmarks (
                workspace_root TEXT NOT NULL,
                path TEXT NOT NULL,
                line INTEGER NOT NULL,
                col INTEGER NOT NULL,
                description TEXT NOT NULL,
                mnemonic TEXT,
                list TEXT NOT NULL,
                PRIMARY KEY(workspace_root, path, line)
            );
            CREATE INDEX IF NOT EXISTS idx_bookmarks_workspace
                ON bookmarks (workspace_root, path, line);
            CREATE TABLE IF NOT EXISTS bookmark_lists (
                workspace_root TEXT NOT NULL,
                name TEXT NOT NULL,
                position INTEGER NOT NULL DEFAULT 0,
                collapsed INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY(workspace_root, name)
            );
            CREATE INDEX IF NOT EXISTS idx_bookmark_lists_workspace
                ON bookmark_lists (workspace_root, position, name);
            CREATE TABLE IF NOT EXISTS bookmark_workspace_prefs (
                workspace_root TEXT PRIMARY KEY,
                active_list TEXT NOT NULL DEFAULT '',
                default_collapsed INTEGER NOT NULL DEFAULT 0,
                breakpoints_collapsed INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE IF NOT EXISTS debug_breakpoints (
                workspace_root TEXT PRIMARY KEY,
                snapshot TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS git_favorite_branches (
                repo_root TEXT NOT NULL,
                canonical_ref TEXT NOT NULL,
                PRIMARY KEY(repo_root, canonical_ref)
            );
            CREATE INDEX IF NOT EXISTS idx_git_favorite_branches_repo
                ON git_favorite_branches (repo_root, canonical_ref);",
        )
        .map_err(|err| CoreError::Internal(format!("failed to init sqlite schema: {err}")))?;
        migrate_workspace_keys(&conn).map_err(|err| {
            CoreError::Internal(format!("failed to migrate workspace paths: {err}"))
        })?;
        Ok(conn)
    }

    pub fn upsert_project(&self, project: &ProjectInfo) -> CoreResult<()> {
        let conn = self.open_conn()?;
        let root_str = normalize_workspace_key(&project.root);
        let now_ms = current_epoch_ms();
        conn.execute(
            "INSERT INTO recent_projects (root_path, name, bundle_name, last_opened_ms)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(root_path) DO UPDATE SET
               name = excluded.name,
               bundle_name = excluded.bundle_name,
               last_opened_ms = excluded.last_opened_ms",
            params![root_str, project.name, project.bundle_name, now_ms],
        )
        .map_err(|err| CoreError::Internal(format!("failed to save recent project: {err}")))?;
        Ok(())
    }

    pub fn list_recent(&self) -> CoreResult<Vec<RecentProjectRecord>> {
        let conn = self.open_conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT root_path, name, bundle_name, last_opened_ms
                 FROM recent_projects
                 ORDER BY last_opened_ms DESC",
            )
            .map_err(|err| CoreError::Internal(format!("failed to prepare sqlite query: {err}")))?;

        let rows = stmt
            .query_map([], |row| {
                let root_path: String = row.get(0)?;
                let name: String = row.get(1)?;
                let bundle_name: Option<String> = row.get(2)?;
                let last_opened_ms: i64 = row.get(3)?;
                Ok(RecentProjectRecord {
                    name,
                    root: PathBuf::from(root_path),
                    bundle_name,
                    last_opened_ms,
                })
            })
            .map_err(|err| {
                CoreError::Internal(format!("failed to query recent projects: {err}"))
            })?;

        let mut out = Vec::new();
        for row in rows {
            out.push(
                row.map_err(|err| CoreError::Internal(format!("sqlite row decode error: {err}")))?,
            );
        }
        Ok(out)
    }

    pub fn remove_recent_project(&self, root: &Path) -> CoreResult<()> {
        let conn = self.open_conn()?;
        conn.execute(
            "DELETE FROM recent_projects WHERE root_path = ?1 OR root_path = ?2",
            params![root.to_string_lossy(), normalize_workspace_key(root)],
        )
        .map_err(|err| CoreError::Internal(format!("failed to remove recent project: {err}")))?;
        Ok(())
    }

    pub(crate) fn remove_missing_recent_projects(
        &self,
        paths: &[PathBuf],
    ) -> CoreResult<Vec<PathBuf>> {
        use std::io::ErrorKind;
        // Permission errors and transient I/O failures do not establish that
        // a directory has disappeared. Check before acquiring the write lock.
        let missing: Vec<_> = paths
            .iter()
            .filter(|path| path.is_absolute())
            .filter(|path| match fs::metadata(path) {
                Err(e) => matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory),
                Ok(_) => false,
            })
            .collect();
        let mut conn = self.open_conn()?;
        let tx = conn
            .transaction()
            .map_err(|e| CoreError::Internal(e.to_string()))?;
        let mut removed = Vec::new();
        for root in missing {
            // Use the exact keys presented for confirmation. Never resolve an
            // alias onto another, possibly live, entry in the meantime.
            let count = tx
                .execute(
                    "DELETE FROM recent_projects WHERE root_path = ?1",
                    [root.to_string_lossy().as_ref()],
                )
                .map_err(|e| {
                    CoreError::Internal(format!("failed to clean recent projects: {e}"))
                })?;
            if count != 0 {
                removed.push(root.clone());
            }
        }
        tx.commit()
            .map_err(|e| CoreError::Internal(e.to_string()))?;
        Ok(removed)
    }

    pub fn load_toolchain_settings(&self) -> CoreResult<ToolchainSettings> {
        let conn = self.open_conn()?;
        let mut stmt = conn
            .prepare("SELECT key, value FROM settings WHERE key LIKE 'toolchain.%'")
            .map_err(|err| {
                CoreError::Internal(format!("failed to prepare settings query: {err}"))
            })?;

        let rows = stmt
            .query_map([], |row| {
                let key: String = row.get(0)?;
                let value: String = row.get(1)?;
                Ok((key, value))
            })
            .map_err(|err| CoreError::Internal(format!("failed to query settings: {err}")))?;

        let mut settings = ToolchainSettings::default();
        for row in rows {
            let (key, value) =
                row.map_err(|err| CoreError::Internal(format!("sqlite setting decode: {err}")))?;
            let clean = (!value.trim().is_empty()).then_some(value);
            match key.as_str() {
                "toolchain.arkui_x.sdk_path" => settings.arkui_x.sdk_path = clean,
                "toolchain.arkui_x.ace_path" => settings.arkui_x.ace_path = clean,
                "toolchain.arkui_x.android_sdk_path" => settings.arkui_x.android_sdk_path = clean,
                "toolchain.arkui_x.adb_path" => settings.arkui_x.adb_path = clean,
                "toolchain.arkui_x.xcode_path" => settings.arkui_x.xcode_path = clean,
                "toolchain.arkui_x.xcrun_path" => settings.arkui_x.xcrun_path = clean,
                "toolchain.sdk_path" => settings.sdk_path = clean,
                "toolchain.arkdown_path" => settings.arkdown_path = clean,
                "toolchain.ohpm_path" => settings.ohpm_path = clean,
                "toolchain.hvigorw_path" => settings.hvigorw_path = clean,
                "toolchain.build_backend" if clean.as_deref() == Some("hvigor") => {
                    settings.build_backend = open_deveco_core::BuildBackend::Hvigor
                }
                "toolchain.disable_hvigor_daemon" => {
                    settings.disable_hvigor_daemon = clean.as_deref() == Some("true")
                }
                "toolchain.disable_build_cache" => {
                    settings.disable_build_cache = clean.as_deref() == Some("true")
                }
                "toolchain.build_jobs" => {
                    settings.build_jobs = clean.map(|s| s.parse()).transpose().map_err(|err| {
                        CoreError::InvalidInput(format!("invalid build parallelism: {err}"))
                    })?
                }
                "toolchain.hdc_path" => settings.hdc_path = clean,
                "toolchain.node_path" => settings.node_path = clean,
                "toolchain.java_home" => settings.java_home = clean,
                "toolchain.cargo_home" => settings.cargo_home = clean,
                "toolchain.cangjie_home" => settings.cangjie_home = clean,
                "toolchain.cmake" => settings.cmake = clean,
                "toolchain.clangd" => settings.clangd = clean,
                "toolchain.ndk_path" => settings.ndk_path = clean,
                "toolchain.previewer_path" => settings.previewer_path = clean,
                _ => {}
            }
        }
        Ok(settings)
    }

    pub fn save_toolchain_settings(&self, settings: &ToolchainSettings) -> CoreResult<()> {
        let mut database = self.open_conn()?;
        let conn = database
            .transaction()
            .map_err(|err| CoreError::Internal(err.to_string()))?;
        let jobs = settings.build_jobs.map(|n| n.to_string());
        let backend = (settings.build_backend == open_deveco_core::BuildBackend::Hvigor)
            .then(|| "hvigor".to_owned());
        let disable_daemon = settings.disable_hvigor_daemon.then(|| "true".to_owned());
        let disable_cache = settings.disable_build_cache.then(|| "true".to_owned());
        let pairs = [
            ("toolchain.build_backend", &backend),
            ("toolchain.disable_hvigor_daemon", &disable_daemon),
            ("toolchain.disable_build_cache", &disable_cache),
            ("toolchain.build_jobs", &jobs),
            ("toolchain.arkui_x.sdk_path", &settings.arkui_x.sdk_path),
            ("toolchain.arkui_x.ace_path", &settings.arkui_x.ace_path),
            (
                "toolchain.arkui_x.android_sdk_path",
                &settings.arkui_x.android_sdk_path,
            ),
            ("toolchain.arkui_x.adb_path", &settings.arkui_x.adb_path),
            ("toolchain.arkui_x.xcode_path", &settings.arkui_x.xcode_path),
            ("toolchain.arkui_x.xcrun_path", &settings.arkui_x.xcrun_path),
            ("toolchain.sdk_path", &settings.sdk_path),
            ("toolchain.arkdown_path", &settings.arkdown_path),
            ("toolchain.ohpm_path", &settings.ohpm_path),
            ("toolchain.hvigorw_path", &settings.hvigorw_path),
            ("toolchain.hdc_path", &settings.hdc_path),
            ("toolchain.node_path", &settings.node_path),
            ("toolchain.java_home", &settings.java_home),
            ("toolchain.cargo_home", &settings.cargo_home),
            ("toolchain.cangjie_home", &settings.cangjie_home),
            ("toolchain.cmake", &settings.cmake),
            ("toolchain.clangd", &settings.clangd),
            ("toolchain.ndk_path", &settings.ndk_path),
            ("toolchain.previewer_path", &settings.previewer_path),
        ];
        for (key, value) in pairs {
            match value.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
                Some(v) => {
                    conn.execute(
                        "INSERT INTO settings (key, value)
                         VALUES (?1, ?2)
                         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                        params![key, v],
                    )
                    .map_err(|err| {
                        CoreError::Internal(format!("failed to persist setting {key}: {err}"))
                    })?;
                }
                None => {
                    conn.execute("DELETE FROM settings WHERE key = ?1", params![key])
                        .map_err(|err| {
                            CoreError::Internal(format!("failed to clear setting {key}: {err}"))
                        })?;
                }
            }
        }
        conn.commit()
            .map_err(|err| CoreError::Internal(format!("failed to save toolchain settings: {err}")))
    }

    pub fn load_setting_pub(&self, key: &str) -> CoreResult<Option<String>> {
        self.load_setting(key)
    }

    pub fn save_setting_pub(&self, key: &str, value: Option<&str>) -> CoreResult<()> {
        self.save_setting(key, value)
    }

    /// Persist multiple settings rows within a single SQLite transaction.
    pub fn save_settings_pub(&self, entries: &[(&str, Option<&str>)]) -> CoreResult<()> {
        if entries.is_empty() {
            return Ok(());
        }
        let mut conn = self.open_conn()?;
        let tx = conn
            .transaction()
            .map_err(|err| CoreError::Internal(format!("begin settings transaction: {err}")))?;
        for &(key, value) in entries {
            Self::write_setting(&tx, key, value)?;
        }
        tx.commit()
            .map_err(|err| CoreError::Internal(format!("commit settings transaction: {err}")))
    }

    fn load_setting(&self, key: &str) -> CoreResult<Option<String>> {
        Self::read_setting(&self.open_conn()?, key)
    }

    fn read_setting(conn: &Connection, key: &str) -> CoreResult<Option<String>> {
        let mut stmt = conn
            .prepare("SELECT value FROM settings WHERE key = ?1")
            .map_err(|err| CoreError::Internal(format!("failed to prepare {key} query: {err}")))?;
        let mut rows = stmt
            .query(params![key])
            .map_err(|err| CoreError::Internal(format!("failed to query {key}: {err}")))?;
        if let Some(row) = rows
            .next()
            .map_err(|err| CoreError::Internal(format!("sqlite {key} decode: {err}")))?
        {
            let value: String = row
                .get(0)
                .map_err(|err| CoreError::Internal(format!("sqlite {key} get: {err}")))?;
            let clean = value.trim();
            return Ok((!clean.is_empty()).then(|| clean.to_string()));
        }
        Ok(None)
    }

    fn save_setting(&self, key: &str, value: Option<&str>) -> CoreResult<()> {
        Self::write_setting(&self.open_conn()?, key, value)
    }

    fn write_setting(conn: &Connection, key: &str, value: Option<&str>) -> CoreResult<()> {
        match value.map(str::trim).filter(|v| !v.is_empty()) {
            Some(v) => {
                conn.execute(
                    "INSERT INTO settings (key, value)
                     VALUES (?1, ?2)
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                    params![key, v],
                )
                .map_err(|err| CoreError::Internal(format!("failed to persist {key}: {err}")))?;
            }
            None => {
                conn.execute("DELETE FROM settings WHERE key = ?1", params![key])
                    .map_err(|err| CoreError::Internal(format!("failed to clear {key}: {err}")))?;
            }
        }
        Ok(())
    }

    pub fn load_run_configurations(&self, root: &Path) -> CoreResult<Option<RunConfigurations>> {
        let key = format!("run.configurations:{}", normalize_workspace_key(root));
        let Some(raw) = self.load_setting(&key)? else {
            let file = root.join(".run/open-deveco.json");
            if !file.is_file() {
                return Ok(None);
            }
            let mut shared: RunConfigurations =
                serde_json::from_slice(&fs::read(&file).map_err(profile_io)?)
                    .map_err(|e| CoreError::InvalidInput(format!("{}: {e}", file.display())))?;
            shared.validate()?;
            for profile in &mut shared.items {
                // Never import host paths, environment overrides or executable
                // plug-in options from a cloned project.
                profile.environment.clear();
                profile.symbol_directories.clear();
                profile.extra_args.clear();
                profile.store_as_file = true;
            }
            return Ok(Some(shared));
        };
        let profiles: RunConfigurations = serde_json::from_str(&raw)
            .map_err(|e| CoreError::InvalidInput(format!("invalid run configurations: {e}")))?;
        profiles.validate()?;
        Ok(Some(profiles))
    }

    pub fn save_run_configurations(
        &self,
        root: &Path,
        profiles: &RunConfigurations,
    ) -> CoreResult<()> {
        profiles.validate()?;
        let data =
            serde_json::to_string(profiles).map_err(|e| CoreError::Internal(e.to_string()))?;
        let key = format!("run.configurations:{}", normalize_workspace_key(root));
        let previous = self
            .load_setting(&key)?
            .map(|raw| serde_json::from_str::<RunConfigurations>(&raw))
            .transpose()
            .map_err(|e| CoreError::InvalidInput(e.to_string()))?;
        save_shared(root, profiles, previous.as_ref())?;
        self.save_setting(&key, Some(&data))
    }

    pub(crate) fn load_preferences(&self) -> CoreResult<open_deveco_core::IdePreferences> {
        let Some(text) = self.load_setting("ide.preferences")? else {
            return Ok(Default::default());
        };
        let prefs = serde_json::from_str(&text)
            .map_err(|e| CoreError::InvalidInput(format!("Invalid IDE preferences: {e}")))?;
        validate_preferences(&prefs)?;
        Ok(prefs)
    }
    pub(crate) fn save_preferences(
        &self,
        prefs: &open_deveco_core::IdePreferences,
    ) -> CoreResult<()> {
        validate_preferences(prefs)?;
        // Keep the database portable and readable if an installed tool is
        // removed. Executability and workspace checks belong to the host.
        if !prefs.agc_cli.is_empty()
            && (!Path::new(&prefs.agc_cli).is_absolute()
                || prefs.agc_cli.chars().any(char::is_control))
        {
            return Err(CoreError::InvalidInput(
                "Expected an absolute AGC executable path".into(),
            ));
        }
        let json = serde_json::to_string(prefs).map_err(|e| CoreError::Internal(e.to_string()))?;
        self.save_setting("ide.preferences", Some(&json))
    }

    pub(crate) fn load_keymap(&self) -> CoreResult<KeymapSettings> {
        self.load_setting("workbench.keymap")?
            .map(|json| {
                serde_json::from_str(&json)
                    .map_err(|e| CoreError::InvalidInput(format!("invalid keymap: {e}")))
            })
            .transpose()
            .map(Option::unwrap_or_default)
    }

    pub(crate) fn save_keymap(&self, settings: &KeymapSettings) -> CoreResult<()> {
        let json =
            serde_json::to_string(settings).map_err(|e| CoreError::Internal(e.to_string()))?;
        self.save_setting("workbench.keymap", Some(&json))
    }

    pub(crate) fn load_layouts(&self) -> CoreResult<Option<LayoutSettings>> {
        Self::read_layouts(&self.open_conn()?)
    }

    fn read_layouts(conn: &Connection) -> CoreResult<Option<LayoutSettings>> {
        let Some(json) = Self::read_setting(conn, "workbench.layouts")? else {
            return Ok(None);
        };
        let settings: LayoutSettings = serde_json::from_str(&json)
            .map_err(|e| CoreError::InvalidInput(format!("invalid layouts: {e}")))?;
        settings.validate()?;
        Ok(Some(settings))
    }

    pub(crate) fn save_layouts(
        &self,
        settings: &LayoutSettings,
    ) -> CoreResult<Option<LayoutSettings>> {
        settings.validate()?;
        let mut conn = self.open_conn()?;
        // Acquire the write lock before comparing revisions so a second IDE
        // process cannot publish a different layout between the read and write.
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|e| CoreError::Internal(format!("begin layout update: {e}")))?;
        let revision = Self::read_layouts(&tx)?.map_or(0, |current| current.revision);
        if revision != settings.revision {
            return Ok(None);
        }
        let mut saved = settings.clone();
        saved.revision = revision
            .checked_add(1)
            .ok_or_else(|| CoreError::InvalidInput("layout revision exhausted".into()))?;
        let json = serde_json::to_string(&saved).map_err(|e| CoreError::Internal(e.to_string()))?;
        Self::write_setting(&tx, "workbench.layouts", Some(&json))?;
        tx.commit()
            .map_err(|e| CoreError::Internal(format!("commit layout update: {e}")))?;
        Ok(Some(saved))
    }

    pub(crate) fn load_workspace_session(
        &self,
        root: &Path,
    ) -> CoreResult<Option<WorkspaceSession>> {
        self.open_conn()?
            .query_row(
                "SELECT snapshot FROM workspace_sessions WHERE workspace_root = ?1",
                params![normalize_workspace_key(root)],
                |r| r.get::<_, String>(0),
            )
            .optional()
            .map_err(|e| CoreError::Internal(format!("load workspace session: {e}")))?
            .map(|json| {
                serde_json::from_str(&json)
                    .map_err(|e| CoreError::InvalidInput(format!("invalid workspace session: {e}")))
            })
            .transpose()
    }

    pub(crate) fn save_workspace_session(
        &self,
        root: &Path,
        session: &WorkspaceSession,
    ) -> CoreResult<()> {
        let json =
            serde_json::to_string(session).map_err(|e| CoreError::Internal(e.to_string()))?;
        self.open_conn()?
            .execute(
                "INSERT INTO workspace_sessions (workspace_root,snapshot) VALUES (?1,?2)
             ON CONFLICT(workspace_root) DO UPDATE SET snapshot=excluded.snapshot",
                params![normalize_workspace_key(root), json],
            )
            .map_err(|e| CoreError::Internal(format!("save workspace session: {e}")))?;
        Ok(())
    }

    pub fn load_ui_locale(&self) -> CoreResult<Option<String>> {
        self.load_setting("ui.locale")
    }

    pub fn save_ui_locale(&self, locale: Option<&str>) -> CoreResult<()> {
        self.save_setting("ui.locale", locale)
    }

    pub fn load_log_level(&self) -> CoreResult<Option<String>> {
        self.load_setting("log.level")
    }

    pub fn save_log_level(&self, level: &str) -> CoreResult<()> {
        self.save_setting("log.level", Some(level))
    }

    pub fn load_ohpm_custom_host(&self) -> CoreResult<Option<String>> {
        self.load_setting("ohpm.custom_host")
    }

    pub fn save_ohpm_custom_host(&self, host: Option<&str>) -> CoreResult<()> {
        self.save_setting("ohpm.custom_host", host)
    }

    pub fn save_local_history(
        &self,
        workspace_root: &Path,
        relative_path: &str,
        content: &str,
        label: Option<&str>,
    ) -> CoreResult<()> {
        let file_key = normalize_history_rel_path(relative_path)?;
        let ws_key = normalize_workspace_key(workspace_root);
        let clean_label = label
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let now_ms = current_epoch_ms();

        let mut conn = self.open_conn()?;
        let tx = conn.transaction().map_err(|err| {
            CoreError::Internal(format!("failed to begin local history tx: {err}"))
        })?;
        tx.execute(
            "INSERT INTO local_history (workspace_root, file_path, timestamp_ms, label, content)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![ws_key, file_key, now_ms, clean_label, content],
        )
        .map_err(|err| CoreError::Internal(format!("failed to insert local history: {err}")))?;

        history::prune(&tx)?;
        tx.commit()
            .map_err(|err| CoreError::Internal(format!("failed to commit local history: {err}")))?;
        Ok(())
    }

    pub fn list_local_history(
        &self,
        workspace_root: &Path,
        relative_path: &str,
    ) -> CoreResult<Vec<LocalHistoryEntry>> {
        let trimmed = relative_path.trim();
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }
        let file_key = normalize_history_rel_path(trimmed)?;
        let ws_key = normalize_workspace_key(workspace_root);
        let conn = self.open_conn()?;
        history::prune(&conn)?;
        let mut stmt = conn
            .prepare(
                "SELECT h.id, h.file_path, h.timestamp_ms, h.label,
                        CAST(h.content AS BLOB), COALESCE(d.kind, 0)
                 FROM local_history h LEFT JOIN history_details d ON d.id = h.id
                 WHERE h.workspace_root = ?1 AND h.file_path = ?2
                   AND (COALESCE(d.kind, 0) = 0 OR COALESCE(d.kind, 0) BETWEEN 3 AND 9)
                 ORDER BY h.timestamp_ms DESC, h.id DESC",
            )
            .map_err(|err| {
                CoreError::Internal(format!("failed to prepare local history query: {err}"))
            })?;

        let rows = stmt
            .query_map(params![ws_key, file_key], |row| {
                let id: i64 = row.get(0)?;
                let file_path: String = row.get(1)?;
                let timestamp_ms: i64 = row.get(2)?;
                let label: Option<String> = row.get(3)?;
                let bytes: Vec<u8> = row.get(4)?;
                let (_, encoding) = crate::history::encoding::parse_kind(row.get(5)?);
                let byte_len = bytes.len();
                let content = crate::history::encoding::decode_text(&bytes, encoding);
                Ok(LocalHistoryEntry {
                    id,
                    file_path,
                    timestamp_ms,
                    label,
                    byte_len,
                    content,
                })
            })
            .map_err(|err| CoreError::Internal(format!("failed to query local history: {err}")))?;

        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|err| {
                CoreError::Internal(format!("sqlite local history decode: {err}"))
            })?);
        }
        Ok(out)
    }

    pub fn db_path(&self) -> &Path {
        &self.db_path
    }
}

fn normalize_workspace_key(root: &Path) -> String {
    normalize_workspace_path(root).display().to_string()
}

fn normalize_history_rel_path(relative_path: &str) -> CoreResult<String> {
    to_posix_rel_path(Path::new(""), Path::new(relative_path.trim()))
        .filter(|path| !path.is_empty())
        .ok_or_else(|| {
            CoreError::InvalidInput(format!(
                "invalid relative history file path: '{relative_path}'"
            ))
        })
}

// Migrate before the first lookup. A canonical row can already exist: retain
// the most recent project metadata and all snapshots, including their IDs.
fn migrate_workspace_keys(conn: &Connection) -> rusqlite::Result<()> {
    if conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? >= 1 {
        return Ok(());
    }
    let tx = conn.unchecked_transaction()?;
    let roots = tx
        .prepare(
            "SELECT root_path FROM recent_projects
        UNION SELECT workspace_root FROM workspace_sessions
        UNION SELECT workspace_root FROM local_history
        UNION SELECT substr(key, length('run.configurations:')+1) FROM settings
            WHERE key GLOB 'run.configurations:*'",
        )?
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    for old in roots {
        let key = normalize_workspace_key(Path::new(&old));
        if old == key {
            continue;
        }
        tx.execute(
            "INSERT INTO recent_projects
            SELECT ?2, name, bundle_name, last_opened_ms FROM recent_projects WHERE root_path=?1
            ON CONFLICT(root_path) DO UPDATE SET name=excluded.name,
                bundle_name=excluded.bundle_name,last_opened_ms=excluded.last_opened_ms
            WHERE excluded.last_opened_ms > recent_projects.last_opened_ms",
            params![old, key],
        )?;
        tx.execute(
            "DELETE FROM recent_projects WHERE root_path=?1",
            params![old],
        )?;
        tx.execute(
            "UPDATE local_history SET workspace_root=?2 WHERE workspace_root=?1",
            params![old, key],
        )?;
        tx.execute(
            "UPDATE OR IGNORE workspace_sessions SET workspace_root=?2 WHERE workspace_root=?1",
            params![old, key],
        )?;
        tx.execute("UPDATE OR IGNORE settings SET key='run.configurations:'||?2 WHERE key='run.configurations:'||?1",params![old,key])?;
    }
    tx.pragma_update(None, "user_version", 1)?;
    tx.commit()
}

fn current_epoch_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn profile_io(e: std::io::Error) -> CoreError {
    CoreError::Internal(format!(".run/open-deveco.json: {e}"))
}

fn validate_preferences(p: &open_deveco_core::IdePreferences) -> CoreResult<()> {
    if !(6..=96).contains(&p.font_size)
        || !(80..=300).contains(&p.line_height_percent)
        || !(1..=16).contains(&p.tab_width)
    {
        return Err(CoreError::InvalidInput("Invalid editor dimensions".into()));
    }
    if p.terminal_env.iter().any(|(k, v)| {
        k.is_empty()
            || k.starts_with(|c: char| c.is_ascii_digit())
            || !k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            || v.contains(['\0', '\n', '\r'])
    }) {
        return Err(CoreError::InvalidInput(
            "Invalid terminal environment".into(),
        ));
    }
    if !p.git.is_empty() && p.git != "git" && !Path::new(&p.git).is_absolute() {
        return Err(CoreError::InvalidInput(
            "Expected an absolute Git executable path".into(),
        ));
    }
    if [&p.http_proxy, &p.developer_tools.ohpm.proxy]
        .into_iter()
        .any(|value| !value.is_empty() && ureq::Proxy::new(value).is_err())
    {
        return Err(CoreError::InvalidInput("Invalid proxy URL".into()));
    }
    Ok(())
}

fn save_shared(
    root: &Path,
    all: &RunConfigurations,
    old: Option<&RunConfigurations>,
) -> CoreResult<()> {
    use std::io::Write;
    let items = all
        .items
        .iter()
        .filter(|c| c.store_as_file)
        .cloned()
        .map(|mut c| {
            c.environment.clear();
            c.symbol_directories.clear();
            c.extra_args.clear();
            c
        })
        .collect::<Vec<_>>();
    let previously_shared = old.is_some_and(|p| p.items.iter().any(|c| c.store_as_file));
    if items.is_empty() && !previously_shared {
        return Ok(());
    }
    let dir = root.join(".run");
    let file = dir.join("open-deveco.json");
    if dir.is_symlink() || file.is_symlink() {
        return Err(CoreError::InvalidInput(
            "Cannot store profiles through a symbolic link".into(),
        ));
    }
    if items.is_empty() {
        if file.exists() {
            fs::remove_file(file).map_err(profile_io)?;
        }
        return Ok(());
    }
    let active = items
        .iter()
        .position(|c| c.name == all.items[all.active].name)
        .unwrap_or(0);
    let data = serde_json::to_vec_pretty(&RunConfigurations { items, active })
        .map_err(|e| CoreError::Internal(e.to_string()))?;
    fs::create_dir_all(&dir).map_err(profile_io)?;
    let mut temp = tempfile::NamedTempFile::new_in(dir).map_err(profile_io)?;
    temp.write_all(&data).map_err(profile_io)?;
    temp.persist(file).map_err(|e| profile_io(e.error))?;
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn migrate_aliases_without_losing_snapshots() {
        let tmp = tempfile::tempdir().unwrap();
        let real = tmp.path().canonicalize().unwrap();
        let link = tmp.path().join("另一个入口");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let db = ProjectDb::new(real.join("legacy.db"));
        let conn = db.open_conn().unwrap();
        for (root, name, time) in [(&real, "old", 1), (&link, "new", 2)] {
            conn.execute(
                "INSERT INTO recent_projects VALUES (?1,?2,NULL,?3)",
                params![root.to_str(), name, time],
            )
            .unwrap();
            conn.execute("INSERT INTO local_history (workspace_root,file_path,timestamp_ms,content) VALUES (?1,'src/a.ets',?2,?3)",params![root.to_str(),current_epoch_ms() - 10 + time,name]).unwrap();
        }
        conn.pragma_update(None, "user_version", 0).unwrap();
        drop(conn);
        let items = db.list_recent().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].name, "new");
        assert_eq!(items[0].root, real);
        db.save_local_history(&link, r"src\a.ets", "latest", None)
            .unwrap();
        let history = db.list_local_history(&real, "src/a.ets").unwrap();
        assert_eq!(
            history
                .iter()
                .map(|v| v.content.as_str())
                .collect::<Vec<_>>(),
            ["latest", "new", "old"]
        );
        db.remove_recent_project(&link).unwrap();
        assert!(db.list_recent().unwrap().is_empty());
        assert_eq!(db.list_local_history(&link, "src/a.ets").unwrap().len(), 3);
    }
}

#[cfg(test)]
mod recent_tests {
    use super::*;

    #[test]
    fn clean_rechecks_only_confirmed_paths_and_keeps_history() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let db = ProjectDb::new(base.join("welcome.db"));
        let names = ["missing", "restored", "skipped"];
        for name in names {
            let root = base.join(name);
            db.upsert_project(&ProjectInfo {
                root: root.clone(),
                name: name.into(),
                arkui_x: None,
                bundle_name: None,
                products: Vec::new(),
                modules: Vec::new(),
                build_modes: Vec::new(),
            })
            .unwrap();
        }
        // Confirm the exact keys shown by Welcome. A canonical temporary
        // path on Windows may still have a verbatim prefix at insertion.
        let recent = db.list_recent().unwrap();
        let [missing, restored, skipped] =
            names.map(|name| recent.iter().find(|p| p.name == name).unwrap().root.clone());
        db.save_local_history(&missing, "README.md", "saved", None)
            .unwrap();
        fs::create_dir(&restored).unwrap();
        fs::write(restored.join("README.md"), "keep").unwrap();
        let removed = db
            .remove_missing_recent_projects(&[
                missing.clone(),
                restored.clone(),
                missing.clone(),
                base.join("never-opened"),
            ])
            .unwrap();
        assert_eq!(removed.as_slice(), std::slice::from_ref(&missing));
        let remaining = db.list_recent().unwrap();
        assert_eq!(remaining.len(), 2);
        assert!(remaining.iter().any(|r| r.root == skipped));
        assert!(remaining.iter().any(|r| r.root == restored));
        assert_eq!(
            fs::read_to_string(restored.join("README.md")).unwrap(),
            "keep"
        );
        assert_eq!(
            db.list_local_history(&missing, "README.md").unwrap().len(),
            1
        );
    }
}
