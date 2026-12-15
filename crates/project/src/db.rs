//! SQLite 本地工程记录持久化存储（记录用户打开与导入的项目列表）。

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use open_deveco_core::{
    CoreError, CoreResult, ProjectInfo, RecentProjectRecord, ToolchainSettings,
};
use rusqlite::{Connection, params};

/// 计算默认 SQLite 数据库文件路径（跨平台位于本地应用数据目录）。
pub fn default_db_path() -> PathBuf {
    let base = dirs::data_local_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("open-deveco").join("open-deveco.db")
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
                CoreError::Internal(format!("failed to create db dir {}: {err}", parent.display()))
            })?;
        }
        let conn = Connection::open(&self.db_path).map_err(|err| {
            CoreError::Internal(format!("failed to open sqlite {}: {err}", self.db_path.display()))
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
            );",
        )
        .map_err(|err| CoreError::Internal(format!("failed to init sqlite schema: {err}")))?;
        Ok(conn)
    }

    pub fn upsert_project(&self, project: &ProjectInfo) -> CoreResult<()> {
        let conn = self.open_conn()?;
        let root_str = project.root.to_string_lossy().to_string();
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
            .map_err(|err| CoreError::Internal(format!("failed to query recent projects: {err}")))?;

        let mut out = Vec::new();
        for row in rows {
            out.push(
                row.map_err(|err| CoreError::Internal(format!("sqlite row decode error: {err}")))?,
            );
        }
        Ok(out)
    }

    pub fn load_toolchain_settings(&self) -> CoreResult<ToolchainSettings> {
        let conn = self.open_conn()?;
        let mut stmt = conn
            .prepare("SELECT key, value FROM settings WHERE key LIKE 'toolchain.%'")
            .map_err(|err| CoreError::Internal(format!("failed to prepare settings query: {err}")))?;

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
                "toolchain.sdk_path" => settings.sdk_path = clean,
                "toolchain.ohpm_path" => settings.ohpm_path = clean,
                "toolchain.hvigorw_path" => settings.hvigorw_path = clean,
                "toolchain.hdc_path" => settings.hdc_path = clean,
                "toolchain.node_path" => settings.node_path = clean,
                "toolchain.java_home" => settings.java_home = clean,
                _ => {}
            }
        }
        Ok(settings)
    }

    pub fn save_toolchain_settings(&self, settings: &ToolchainSettings) -> CoreResult<()> {
        let conn = self.open_conn()?;
        let pairs = [
            ("toolchain.sdk_path", &settings.sdk_path),
            ("toolchain.ohpm_path", &settings.ohpm_path),
            ("toolchain.hvigorw_path", &settings.hvigorw_path),
            ("toolchain.hdc_path", &settings.hdc_path),
            ("toolchain.node_path", &settings.node_path),
            ("toolchain.java_home", &settings.java_home),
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
        Ok(())
    }

    fn load_setting(&self, key: &str) -> CoreResult<Option<String>> {
        let conn = self.open_conn()?;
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
        let conn = self.open_conn()?;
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

    pub fn db_path(&self) -> &Path {
        &self.db_path
    }
}

fn current_epoch_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}
