//! Existing databases keep their local_history table. Optional metadata is
//! stored separately, so pre-upgrade file revisions are single text changes.
use super::*;
use crate::history::Snapshot;
use open_deveco_core::history::{Kind, Revision, Timeline};
use rusqlite::types::{ToSqlOutput, ValueRef};

const RETENTION_KEY: &str = "history.retention_days";
const DAY_MS: i64 = 86_400_000;

fn db_err(e: rusqlite::Error) -> CoreError {
    CoreError::Internal(format!("Local History: {e}"))
}

fn days(conn: &Connection) -> CoreResult<u16> {
    let stored: Option<String> = conn
        .query_row(
            "SELECT value FROM settings WHERE key=?1",
            [RETENTION_KEY],
            |row| row.get(0),
        )
        .optional()
        .map_err(db_err)?;
    match stored {
        None => Ok(5),
        Some(value) => value
            .parse()
            .ok()
            .filter(|d| (1..=3650).contains(d))
            .ok_or_else(|| CoreError::InvalidInput("Invalid history retention period".into())),
    }
}

pub(super) fn prune(conn: &Connection) -> CoreResult<u16> {
    let keep = days(conn)?;
    let cutoff = current_epoch_ms() - i64::from(keep) * DAY_MS;
    conn.execute(
        "DELETE FROM local_history WHERE timestamp_ms < ?1",
        [cutoff],
    )
    .map_err(db_err)?;
    Ok(keep)
}

// SQLite's octet_length reads the record header, not the text or BLOB body.
const METADATA: &str = "SELECT h.id, h.file_path, h.timestamp_ms, h.label, octet_length(h.content),
    COALESCE(d.change_id,h.id), COALESCE(d.kind,0), COALESCE(d.deletion,0)
    FROM local_history h LEFT JOIN history_details d ON d.id=h.id
    WHERE h.workspace_root=?1";

fn revision(row: &rusqlite::Row<'_>) -> rusqlite::Result<Revision> {
    Ok(Revision {
        id: row.get(0)?,
        path: row.get(1)?,
        timestamp_ms: row.get(2)?,
        label: row.get(3)?,
        byte_len: row.get::<_, u32>(4)? as usize,
        change_id: row.get(5)?,
        kind: match row.get::<_, u8>(6)? {
            0 => Kind::Text,
            1 => Kind::Binary,
            _ => Kind::Directory,
        },
        deletion: row.get(7)?,
    })
}

impl ProjectDb {
    pub(crate) fn set_history_days(&self, value: u16) -> CoreResult<()> {
        if !(1..=3650).contains(&value) {
            return Err(CoreError::InvalidInput(
                "Local History retention must be 1–3650 days".into(),
            ));
        }
        let mut conn = self.open_conn()?;
        let tx = conn.transaction().map_err(db_err)?;
        tx.execute("INSERT INTO settings(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![RETENTION_KEY,value.to_string()]).map_err(db_err)?;
        prune(&tx)?;
        tx.commit().map_err(db_err)
    }

    pub(crate) fn record_history(
        &self,
        root: &Path,
        entries: &[Snapshot],
        label: Option<&str>,
        deletion: bool,
    ) -> CoreResult<()> {
        if entries.is_empty() {
            return Ok(());
        }
        let workspace = normalize_workspace_key(root);
        let mut conn = self.open_conn()?;
        let tx = conn.transaction().map_err(db_err)?;
        let now = current_epoch_ms();
        let mut change = None;
        for item in entries {
            let path = normalize_history_rel_path(&item.path)?;
            if path != item.path {
                return Err(CoreError::InvalidInput(format!(
                    "Ambiguous history path: {}",
                    item.path
                )));
            }
            let (kind, body) = match item.kind {
                Kind::Text => (0, ValueRef::Text(&item.bytes)),
                Kind::Binary => (1, ValueRef::Blob(&item.bytes)),
                Kind::Directory => (2, ValueRef::Blob(&[])),
            };
            tx.execute("INSERT INTO local_history(workspace_root,file_path,timestamp_ms,label,content) VALUES(?1,?2,?3,?4,?5)",
                params![workspace,path,now,label,ToSqlOutput::Borrowed(body)]).map_err(db_err)?;
            let id = tx.last_insert_rowid();
            let group = *change.get_or_insert(id);
            tx.execute(
                "INSERT INTO history_details(id,change_id,kind,deletion) VALUES(?1,?2,?3,?4)",
                params![id, group, kind, deletion],
            )
            .map_err(db_err)?;
        }
        prune(&tx)?;
        tx.commit().map_err(db_err)
    }

    pub(crate) fn history_timeline(
        &self,
        root: &Path,
        path: &str,
        directory: bool,
        query: &str,
    ) -> CoreResult<Timeline> {
        let scope = if directory && path.is_empty() {
            String::new()
        } else {
            normalize_history_rel_path(path)?
        };
        let conn = self.open_conn()?;
        let days = prune(&conn)?;
        // Compare whole components literally, including %, _ and Unicode.
        let mut stmt = conn
            .prepare(&format!(
                "{METADATA}
            AND (h.file_path=?2 OR (?3 AND (?2='' OR substr(h.file_path,1,length(?2)+1)=?2||'/')))
            AND (?4='' OR CASE WHEN ?3 THEN instr(lower(h.file_path),lower(?4))
                WHEN COALESCE(d.kind,0)=0 THEN instr(lower(h.content),lower(?4)) ELSE 0 END > 0)
            ORDER BY h.timestamp_ms DESC, h.id DESC"
            ))
            .map_err(db_err)?;
        let revisions = stmt
            .query_map(
                params![normalize_workspace_key(root), scope, directory, query],
                revision,
            )
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(Timeline { days, revisions })
    }

    pub(crate) fn history_bodies(
        &self,
        root: &Path,
        ids: &[i64],
    ) -> CoreResult<Vec<(Revision, Vec<u8>)>> {
        self.history_records(root, ids, true)
    }

    pub(crate) fn history_records(
        &self,
        root: &Path,
        ids: &[i64],
        same_change: bool,
    ) -> CoreResult<Vec<(Revision, Vec<u8>)>> {
        let workspace = normalize_workspace_key(root);
        let mut conn = self.open_conn()?;
        let tx = conn.transaction().map_err(db_err)?;
        let mut meta = tx
            .prepare(&format!("{METADATA} AND h.id=?2"))
            .map_err(db_err)?;
        let mut body = tx
            .prepare(
                "SELECT CAST(content AS BLOB) FROM local_history WHERE workspace_root=?1 AND id=?2",
            )
            .map_err(db_err)?;
        let mut result = Vec::new();
        let mut total = 0;
        let mut group = None;
        let mut paths = std::collections::HashSet::new();
        let cutoff = current_epoch_ms() - i64::from(days(&tx)?) * DAY_MS;
        for id in ids {
            let entry = meta
                .query_row(params![workspace, id], revision)
                .optional()
                .map_err(db_err)?
                .filter(|row| row.timestamp_ms >= cutoff)
                .ok_or_else(|| {
                    CoreError::InvalidInput("History revision is no longer available".into())
                })?;
            total += entry.byte_len;
            if total > crate::history::MAX_BYTES
                || (same_change && *group.get_or_insert(entry.change_id) != entry.change_id)
                || !paths.insert(entry.path.clone())
            {
                return Err(CoreError::InvalidInput("Invalid history selection".into()));
            }
            let bytes = body
                .query_row(params![workspace, id], |row| row.get(0))
                .map_err(db_err)?;
            result.push((entry, bytes));
        }
        Ok(result)
    }
}
