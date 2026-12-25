//! Only snapshot files created in this private directory are opened by SQLite.
use open_deveco_core::{
    CoreError, CoreResult, DatabaseChange, SandboxDatabase, SandboxDbTable, SandboxQueryResult,
};
use rusqlite::{
    Batch, Connection, OpenFlags,
    fallible_iterator::FallibleIterator,
    hooks::{AuthAction, AuthContext, Authorization},
    limits::Limit,
    types::ValueRef,
};
use std::{
    path::Path,
    time::{Duration, Instant},
};
use tempfile::TempDir;

pub(super) struct Snapshot {
    dir: TempDir,
    remote: Option<Remote>,
    tables: Vec<SandboxDbTable>,
}

fn read_only(dir: &Path) -> rusqlite::Result<Connection> {
    let mut db =
        Connection::open_with_flags(dir.join("snapshot.db"), OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    db.busy_timeout(Duration::from_millis(300))?;
    db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA query_only=ON; PRAGMA temp_store=MEMORY;")?;
    db.set_limit(Limit::SQLITE_LIMIT_LENGTH, 8 * 1024 * 1024)?;
    db.set_limit(Limit::SQLITE_LIMIT_SQL_LENGTH, 64 * 1024)?;
    db.set_limit(Limit::SQLITE_LIMIT_COLUMN, 512)?;
    db.set_limit(Limit::SQLITE_LIMIT_VDBE_OP, 100_000)?;
    let deadline = Instant::now() + Duration::from_secs(3);
    db.progress_handler(2_000, Some(move || Instant::now() >= deadline))?;
    Ok(db)
}

fn schema(dir: &Path) -> rusqlite::Result<Vec<SandboxDbTable>> {
    let db = read_only(dir)?;
    let mut names = db.prepare("SELECT name FROM sqlite_schema WHERE type IN ('table','view') AND name NOT GLOB 'sqlite_*' ORDER BY name")?;
    let mut columns = db.prepare("SELECT name, type FROM pragma_table_info(?1) ORDER BY cid")?;
    names
        .query_map([], |row| row.get::<_, String>(0))?
        .map(|name| {
            let name = name?;
            let columns = columns
                .query_map([&name], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<_>>()?;
            Ok(SandboxDbTable { name, columns })
        })
        .collect()
}

fn error(err: rusqlite::Error) -> CoreError {
    CoreError::InvalidInput(format!("SQLite: {err}"))
}

fn authorize(ctx: AuthContext<'_>) -> Authorization {
    match ctx.action {
        AuthAction::Read { .. } | AuthAction::Select | AuthAction::Recursive => {
            Authorization::Allow
        }
        AuthAction::Function { function_name }
            if !matches!(
                function_name.to_ascii_lowercase().as_str(),
                "load_extension" | "readfile" | "writefile"
            ) =>
        {
            Authorization::Allow
        }
        _ => Authorization::Deny,
    }
}

const PREVIEW_BYTES: usize = 4096;
const MAX_DETAIL_PAGE_BYTES: usize = 262_144;

/// Advance through `bytes` up to `limit`, stopping strictly before any valid
/// UTF-8 multi-byte sequence that would be split across the `limit` boundary.
fn utf8_prefix_end(bytes: &[u8], limit: usize) -> usize {
    if bytes.len() <= limit {
        return bytes.len();
    }
    let slice = &bytes[..limit];
    let mut cursor = 0;
    while cursor < slice.len() {
        match std::str::from_utf8(&slice[cursor..]) {
            Ok(_) => return limit,
            Err(err) => {
                cursor += err.valid_up_to();
                if let Some(bad_len) = err.error_len() {
                    // Genuinely invalid bytes fully inside `slice`; skip them.
                    cursor += bad_len;
                } else {
                    // Incomplete multi-byte sequence crossing `limit`; stop before it.
                    return cursor;
                }
            }
        }
    }
    cursor
}

/// Find the largest valid UTF-8 char boundary at or before `offset`.
/// Falls back cleanly for invalid UTF-8 bytes by clamping to `bytes.len()`.
fn utf8_floor(bytes: &[u8], offset: usize) -> usize {
    let mut pos = offset.min(bytes.len());
    // Continuation bytes match 0b10xx_xxxx; walk back at most 3 bytes.
    let mut steps = 0;
    while pos > 0 && (bytes[pos] & 0xC0) == 0x80 && steps < 3 {
        pos -= 1;
        steps += 1;
    }
    pos
}

fn truncate_utf8_preview(bytes: &[u8], limit: usize) -> String {
    if bytes.len() <= limit {
        return String::from_utf8_lossy(bytes).into_owned();
    }
    let end = utf8_prefix_end(bytes, limit);
    let mut value = String::from_utf8_lossy(&bytes[..end]).into_owned();
    value.push('…');
    value
}

fn display(value: ValueRef<'_>) -> String {
    match value {
        ValueRef::Null => "NULL".into(),
        ValueRef::Integer(v) => v.to_string(),
        ValueRef::Real(v) => v.to_string(),
        ValueRef::Text(v) => truncate_utf8_preview(v, PREVIEW_BYTES),
        ValueRef::Blob(v) => format!("BLOB ({} B)", v.len()),
    }
}

impl Snapshot {
    pub(super) fn open(dir: TempDir) -> CoreResult<Self> {
        let tables = schema(dir.path()).map_err(error)?;
        Ok(Self {
            dir,
            tables,
            remote: None,
        })
    }
}

struct Remote {
    access: super::Access,
    path: String,
    main: String,
    wal: Option<String>,
}

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

fn quoted(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

fn writable(ctx: AuthContext<'_>) -> Authorization {
    if ctx.accessor.is_some() {
        return Authorization::Deny;
    }
    match ctx.action {
        AuthAction::Insert { table_name }
        | AuthAction::Update { table_name, .. }
        | AuthAction::Delete { table_name }
            if ctx.database_name == Some("main")
                && !table_name.to_ascii_lowercase().starts_with("sqlite_") =>
        {
            Authorization::Allow
        }
        AuthAction::Read { .. } | AuthAction::Select => Authorization::Allow,
        _ => Authorization::Deny,
    }
}

impl Snapshot {
    pub(super) fn bind(
        &mut self,
        access: super::Access,
        path: String,
        main: String,
        wal: Option<String>,
    ) {
        self.remote = Some(Remote {
            access,
            path,
            main,
            wal,
        });
    }
    fn prepare_write(&self, change: DatabaseChange) -> CoreResult<String> {
        let mut db = read_only(self.dir.path()).map_err(error)?;
        let sql = match change {
            DatabaseChange::Statement(sql) => sql,
            DatabaseChange::Cell {
                table,
                row,
                column,
                value,
            } => {
                let cols = &self
                    .tables
                    .iter()
                    .find(|t| t.name == table)
                    .ok_or_else(|| super::invalid("Unknown table"))?
                    .columns;
                let (name, _) = cols
                    .get(column)
                    .ok_or_else(|| super::invalid("Unknown column"))?;
                let id = ["_rowid_", "rowid", "oid"]
                    .into_iter()
                    .find(|alias| !cols.iter().any(|(n, _)| n.eq_ignore_ascii_case(alias)))
                    .ok_or_else(|| super::invalid("Row identifier unavailable"))?;
                // Derive the original values from the untruncated snapshot. The predicate
                // matches only that row, even if the live table has since been reordered.
                let fields = cols
                    .iter()
                    .map(|(c, _)| format!("quote({})", quoted(c)))
                    .collect::<Vec<_>>()
                    .join(",");
                let table = quoted(&table);
                let offset =
                    i64::try_from(row).map_err(|_| super::invalid("Row offset out of range"))?;
                let (key, values) = db
                    .query_row(
                        &format!("SELECT {id},{fields} FROM {table} LIMIT 1 OFFSET ?1"),
                        [offset],
                        |r| {
                            Ok((
                                r.get::<_, i64>(0)?,
                                (0..cols.len())
                                    .map(|i| r.get::<_, String>(i + 1))
                                    .collect::<rusqlite::Result<Vec<_>>>()?,
                            ))
                        },
                    )
                    .map_err(error)?;
                let mut sql = format!(
                    "UPDATE {table} SET {}='{}' WHERE {id}={key}",
                    quoted(name),
                    value.replace('\'', "''")
                );
                for ((c, _), v) in cols.iter().zip(values) {
                    sql.push_str(&format!(" AND {} COLLATE BINARY IS {v}", quoted(c)));
                }
                sql
            }
        };
        let invalid = || {
            super::invalid("Expected one INSERT, UPDATE or DELETE without triggers or parameters")
        };
        if sql.len() > 16384
            || sql.contains(['\0', '\n', '\r'])
            || sql.contains("--")
            || !matches!(
                sql.split_whitespace()
                    .next()
                    .unwrap_or_default()
                    .to_ascii_uppercase()
                    .as_str(),
                "INSERT" | "UPDATE" | "DELETE"
            )
        {
            return Err(invalid());
        }
        db.authorizer(Some(writable)).map_err(error)?;
        {
            let mut batch = Batch::new(&db, &sql);
            let stmt = batch.next().map_err(error)?.ok_or_else(invalid)?;
            if stmt.readonly()
                || stmt.column_count() != 0
                || stmt.parameter_count() != 0
                || batch.next().map_err(error)?.is_some()
            {
                return Err(invalid());
            }
        }
        Ok(sql)
    }
}

fn csv(value: &str) -> String {
    let escape = if value.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        "'"
    } else {
        ""
    };
    format!("\"{escape}{}\"", value.replace('"', "\"\""))
}

fn write_result(out: &str, cell: bool) -> CoreResult<usize> {
    if out.trim() == "unavailable" {
        return Err(super::invalid(
            "The device debug shell has no sqlite3 executable",
        ));
    }
    let mut lines = out.lines().rev();
    if lines.next() != Some("committed") {
        if out.contains("unable to open database") {
            return Err(super::invalid(
                "Device SQLite cannot open this application database for writing",
            ));
        }
        return Err(super::invalid(
            "Database changed, locked or unavailable. Refresh before saving.",
        ));
    }
    // HarmonyOS prints an additional timing line after the query result.
    // Only accept our own counter, followed by a successful commit.
    let count = lines
        .find_map(|line| line.trim().strip_prefix("ode_changes="))
        .and_then(|value| value.parse().ok())
        .ok_or_else(|| super::invalid("Unexpected SQLite result. Refresh the snapshot."))?;
    if cell && count != 1 {
        return Err(super::invalid(
            "The selected row has changed. Refresh the snapshot.",
        ));
    }
    Ok(count)
}

impl SandboxDatabase for Snapshot {
    fn write(&self, change: DatabaseChange) -> CoreResult<usize> {
        let remote = self
            .remote
            .as_ref()
            .ok_or_else(|| super::invalid("Only a connected RDB can be updated"))?;
        let cell = matches!(change, DatabaseChange::Cell { .. });
        let sql = self.prepare_write(change)?;
        let path = &remote.path;
        let access = &remote.access;
        // Reject indirect sidecars as well as a stale main file/WAL. Never
        // replace, truncate or push back a database belonging to a live app.
        for suffix in ["-shm", "-journal"] {
            access.stamp(&format!("{path}{suffix}"), true)?;
        }
        let wal = match &remote.wal {
            Some(stamp) => format!(
                r#"[ "$(stat -c '%s:%i:%y' {path}-wal)" = {} ]"#,
                shell_quote(stamp)
            ),
            None => format!("[ ! -e {path}-wal ]"),
        };
        let direct = super::DIRECT_PATH;
        // Keep user values out of the shell grammar, including compressed
        // quoting layers in different HDC versions. printf receives only
        // octal byte escapes. The interactive shell is never opened.
        let transaction = format!(
            "PRAGMA trusted_schema=OFF; PRAGMA foreign_keys=ON; BEGIN IMMEDIATE; {sql}; SELECT 'ode_changes=' || changes(); COMMIT;\n"
        );
        use std::fmt::Write;
        let mut command = String::with_capacity(transaction.len() * 4);
        for byte in transaction.bytes() {
            write!(command, "\\{byte:03o}").unwrap();
        }
        let out = access.file_command(&format!(
            r#"{direct} command -v sqlite3 >/dev/null || {{ echo unavailable; exit; }}
        ode_direct {path} &&
        [ ! -L {path}-wal ] && [ ! -L {path}-shm ] && [ ! -L {path}-journal ] &&
        [ "$(stat -c '%s:%i:%y' {path})" = {} ] && {wal} &&
        printf '{command}' | sqlite3 -batch -bail -init /dev/null {path} 2>&1 && echo committed || echo rejected"#,
            shell_quote(&remote.main)
        ))?;
        write_result(&out, cell)
    }

    fn export(&self, sql: &str, json: bool) -> CoreResult<String> {
        let mut db = read_only(self.dir.path()).map_err(error)?;
        db.authorizer(Some(authorize)).map_err(error)?;
        let mut stmt = db.prepare(sql).map_err(error)?;
        if !stmt.readonly() || stmt.column_count() == 0 {
            return Err(super::invalid("Expected a read-only query"));
        }
        let columns = stmt.column_names().map(str::to_owned).collect::<Vec<_>>();
        let mut out = if json {
            format!("{{\"columns\":{},\"rows\":[", serde_json::json!(columns))
        } else {
            columns.iter().map(|s| csv(s)).collect::<Vec<_>>().join(",") + "\r\n"
        };
        let mut rows = stmt.query([]).map_err(error)?;
        let mut first = true;
        while let Some(row) = rows.next().map_err(error)? {
            if json {
                if !first {
                    out.push(',');
                }
                out.push('[');
            }
            first = false;
            for i in 0..columns.len() {
                if i > 0 {
                    out.push(',');
                }
                let value = row.get_ref(i).map_err(error)?;
                let cell = match value {
                    ValueRef::Null => {
                        if json {
                            "null".to_owned()
                        } else {
                            String::new()
                        }
                    }
                    ValueRef::Integer(v) => v.to_string(),
                    ValueRef::Real(v) if v.is_finite() => v.to_string(),
                    ValueRef::Real(_) => return Err(super::invalid("Non-finite database number")),
                    data => {
                        let raw = match data {
                            ValueRef::Blob(bytes) => {
                                use base64::Engine;
                                format!(
                                    "base64:{}",
                                    base64::engine::general_purpose::STANDARD.encode(bytes)
                                )
                            }
                            ValueRef::Text(bytes) => std::str::from_utf8(bytes)
                                .map_err(|_| super::invalid("Invalid UTF-8 text"))?
                                .to_owned(),
                            _ => unreachable!(),
                        };
                        if json {
                            serde_json::Value::String(raw).to_string()
                        } else {
                            csv(&raw)
                        }
                    }
                };
                out.push_str(&cell);
                if out.len() > 16 * 1024 * 1024 {
                    return Err(super::invalid("Export exceeds 16 MiB"));
                }
            }
            out.push_str(if json { "]" } else { "\r\n" });
        }
        if json {
            out.push_str("]}");
        }
        Ok(out)
    }

    fn tables(&self) -> &[SandboxDbTable] {
        &self.tables
    }

    fn query(&self, sql: &str, offset: usize, limit: usize) -> CoreResult<SandboxQueryResult> {
        if !(1..=100).contains(&limit) || sql.len() > 65536 || sql.contains('\0') {
            return Err(CoreError::InvalidInput(
                "Invalid SQLite page size or query".into(),
            ));
        }
        let mut db = read_only(self.dir.path()).map_err(error)?;
        db.authorizer(Some(authorize)).map_err(error)?;
        let invalid = || CoreError::InvalidInput("Expected a single read-only SELECT".into());
        let mut batch = Batch::new(&db, sql);
        let mut stmt = batch.next().map_err(error)?.ok_or_else(invalid)?;
        if batch.next().map_err(error)?.is_some() || !stmt.readonly() || stmt.column_count() == 0 {
            return Err(invalid());
        }
        let columns = stmt.column_names().map(str::to_owned).collect::<Vec<_>>();
        let mut result = SandboxQueryResult {
            columns,
            ..Default::default()
        };
        let mut rows = stmt.query([]).map_err(error)?;
        let mut bytes = 0;
        while let Some(row) = rows.next().map_err(error)? {
            if result.total >= offset && result.rows.len() < limit {
                let mut cells = Vec::with_capacity(result.columns.len());
                for i in 0..result.columns.len() {
                    let value = display(row.get_ref(i).map_err(error)?);
                    bytes += value.len();
                    if bytes > 4 * 1024 * 1024 {
                        return Err(CoreError::InvalidInput("Result page exceeds 4 MiB".into()));
                    }
                    cells.push(value);
                }
                result.rows.push(cells);
            }
            result.total += 1;
        }
        Ok(result)
    }

    fn cell_text(
        &self,
        sql: &str,
        row: usize,
        column: usize,
        offset: usize,
        limit: usize,
    ) -> CoreResult<Option<open_deveco_core::SandboxCellText>> {
        if !(1..=MAX_DETAIL_PAGE_BYTES).contains(&limit) || sql.len() > 65536 || sql.contains('\0')
        {
            return Err(CoreError::InvalidInput(
                "Invalid SQLite cell page size or query".into(),
            ));
        }
        let mut db = read_only(self.dir.path()).map_err(error)?;
        db.authorizer(Some(authorize)).map_err(error)?;
        let invalid = || CoreError::InvalidInput("Expected a single read-only SELECT".into());
        let mut batch = Batch::new(&db, sql);
        let mut stmt = batch.next().map_err(error)?.ok_or_else(invalid)?;
        if batch.next().map_err(error)?.is_some()
            || !stmt.readonly()
            || column >= stmt.column_count()
        {
            return Err(invalid());
        }
        let mut rows = stmt.query([]).map_err(error)?;
        let mut index = 0usize;
        while let Some(current) = rows.next().map_err(error)? {
            if index == row {
                let value = current.get_ref(column).map_err(error)?;
                let cell = match value {
                    ValueRef::Text(bytes) => {
                        let start = if offset >= bytes.len() {
                            bytes.len()
                        } else {
                            utf8_floor(bytes, offset)
                        };
                        let end = start + utf8_prefix_end(&bytes[start..], limit);
                        open_deveco_core::SandboxCellText {
                            text: String::from_utf8_lossy(&bytes[start..end]).into_owned(),
                            offset: start,
                            total_bytes: bytes.len(),
                            truncated: end < bytes.len(),
                        }
                    }
                    other => {
                        let text = match other {
                            ValueRef::Null => "NULL".into(),
                            ValueRef::Integer(v) => v.to_string(),
                            ValueRef::Real(v) => v.to_string(),
                            ValueRef::Blob(v) => format!("BLOB ({} B)", v.len()),
                            ValueRef::Text(_) => unreachable!(),
                        };
                        let total_bytes = text.len();
                        open_deveco_core::SandboxCellText {
                            text,
                            offset: 0,
                            total_bytes,
                            truncated: false,
                        }
                    }
                };
                return Ok(Some(cell));
            }
            index += 1;
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn write_count_ignores_device_timing_but_requires_a_successful_commit() {
        assert_eq!(
            write_result("ode_changes=1\ncost: 6836 us\ncommitted\n", true).unwrap(),
            1
        );
        assert_eq!(write_result("ode_changes=0\ncommitted", false).unwrap(), 0);
        assert!(write_result("ode_changes=0\ncommitted", true).is_err());
        assert!(write_result("ode_changes=1\nrejected", false).is_err());
        assert!(write_result("1\ncost: 6836 us\ncommitted", false).is_err());
        assert!(write_result("unable to open database\nrejected", true).is_err());
    }

    #[test]
    fn prepares_guarded_writes_and_exports_all_rows_without_mutating_the_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let db = Connection::open(dir.path().join("snapshot.db")).unwrap();
        db.execute_batch("CREATE TABLE items(name TEXT,v INTEGER);INSERT INTO items VALUES('O''Brien',2),('=bad',NULL);").unwrap();
        let snapshot = Snapshot::open(dir).unwrap();
        for sql in [
            "UPDATE items SET v=2; DROP TABLE items",
            "INSERT INTO items VALUES(readfile('x'),1)",
            "DELETE FROM items\n.shell du",
            "BEGIN",
            "UPDATE items SET v=?1",
        ] {
            assert!(
                snapshot
                    .prepare_write(DatabaseChange::Statement(sql.into()))
                    .is_err(),
                "{sql}"
            );
        }
        assert!(
            snapshot
                .prepare_write(DatabaseChange::Statement(
                    "INSERT INTO items VALUES('one', 1)".into()
                ))
                .is_ok()
        );
        let csv = snapshot.export("SELECT * FROM items", false).unwrap();
        assert_eq!(csv, "\"name\",\"v\"\r\n\"O'Brien\",2\r\n\"'=bad\",\r\n");
        let json = snapshot.export("SELECT * FROM items", true).unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&json).unwrap()["rows"][1],
            serde_json::json!(["=bad", null])
        );
        let sql = snapshot
            .prepare_write(DatabaseChange::Cell {
                table: "items".into(),
                row: 0,
                column: 0,
                value: "a'b".into(),
            })
            .unwrap();
        assert_eq!(db.execute(&sql, []).unwrap(), 1);
        assert_eq!(db.execute(&sql, []).unwrap(), 0);
    }

    #[test]
    fn reads_wal_and_quoted_schema_pages_without_permitting_writes() {
        let dir = tempfile::tempdir().unwrap();
        let db = Connection::open(dir.path().join("snapshot.db")).unwrap();
        db.execute_batch(
            r#"PRAGMA journal_mode=WAL;
          CREATE TABLE "a""b"(name TEXT, n INTEGER, raw BLOB);
          INSERT INTO "a""b" VALUES('one',1,NULL),('二',2,x'0102'),('三',3,NULL);"#,
        )
        .unwrap();
        let view = Snapshot::open(dir).unwrap();
        assert_eq!(view.tables[0].columns[1], ("n".into(), "INTEGER".into()));
        let page = view
            .query(
                r#"-- items
          WITH t AS (SELECT * FROM "a""b") SELECT * FROM t ORDER BY n; -- ok"#,
                1,
                1,
            )
            .unwrap();
        assert_eq!(page.total, 3);
        assert_eq!(page.rows[0], ["二", "2", "BLOB (2 B)"]);
        for query in [
            "",
            "BEGIN",
            "UPDATE \"a\"\"b\" SET n=2",
            "PRAGMA query_only=OFF",
            "ATTACH ':memory:' AS ext",
            "SELECT 1; SELECT 2",
            "SELECT load_extension('bad')",
            "VACUUM INTO 'copy.db'",
        ] {
            assert!(view.query(query, 0, 20).is_err(), "{query}");
        }
    }

    #[test]
    fn truncates_on_utf8_boundaries_and_pages_full_cell_text() {
        let dir = tempfile::tempdir().unwrap();
        let db = Connection::open(dir.path().join("snapshot.db")).unwrap();
        let zh = format!("{}中文测试", "a".repeat(4095));
        let emoji = format!("{}😀👍", "b".repeat(4094));
        db.execute("CREATE TABLE long_text(id INTEGER, body TEXT)", [])
            .unwrap();
        db.execute("INSERT INTO long_text VALUES(1, ?1)", [&zh])
            .unwrap();
        db.execute("INSERT INTO long_text VALUES(2, ?1)", [&emoji])
            .unwrap();
        drop(db);

        let view = Snapshot::open(dir).unwrap();
        let page = view
            .query("SELECT id, body FROM long_text ORDER BY id", 0, 10)
            .unwrap();
        assert_eq!(page.rows.len(), 2);

        let zh_preview = &page.rows[0][1];
        assert!(!zh_preview.contains('\u{FFFD}'));
        assert!(zh_preview.ends_with('…'));
        assert_eq!(zh_preview.len(), 4095 + '…'.len_utf8());

        let emoji_preview = &page.rows[1][1];
        assert!(!emoji_preview.contains('\u{FFFD}'));
        assert!(emoji_preview.ends_with('…'));
        assert_eq!(emoji_preview.len(), 4094 + '…'.len_utf8());

        // Full text fetch in one page.
        let full = view
            .cell_text(
                "SELECT id, body FROM long_text ORDER BY id",
                0,
                1,
                0,
                65_536,
            )
            .unwrap()
            .unwrap();
        assert_eq!(full.text, zh);
        assert_eq!(full.offset, 0);
        assert_eq!(full.total_bytes, zh.len());
        assert!(!full.truncated);

        // Multi-page read splits strictly on UTF-8 boundaries with zero loss or replacement chars.
        let mut rebuilt = String::new();
        let mut offset = 0usize;
        let mut pages = 0usize;
        loop {
            let chunk = view
                .cell_text(
                    "SELECT id, body FROM long_text ORDER BY id",
                    1,
                    1,
                    offset,
                    2000,
                )
                .unwrap()
                .unwrap();
            assert!(!chunk.text.contains('\u{FFFD}'));
            assert_eq!(chunk.offset, offset);
            assert_eq!(chunk.total_bytes, emoji.len());
            rebuilt.push_str(&chunk.text);
            offset += chunk.text.len();
            pages += 1;
            if !chunk.truncated {
                break;
            }
        }
        assert!(pages >= 3);
        assert_eq!(rebuilt, emoji);
    }
}
