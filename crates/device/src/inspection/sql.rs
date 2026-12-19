//! Only snapshot files created in this private directory are opened by SQLite.
use open_deveco_core::{
    CoreError, CoreResult, SandboxDatabase, SandboxDbTable, SandboxQueryResult,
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

fn display(value: ValueRef<'_>) -> String {
    match value {
        ValueRef::Null => "NULL".into(),
        ValueRef::Integer(v) => v.to_string(),
        ValueRef::Real(v) => v.to_string(),
        ValueRef::Text(v) => {
            let mut value = String::from_utf8_lossy(&v[..v.len().min(4096)]).into_owned();
            if v.len() > 4096 {
                value.push('…');
            }
            value
        }
        ValueRef::Blob(v) => format!("BLOB ({} B)", v.len()),
    }
}

impl Snapshot {
    pub(super) fn open(dir: TempDir) -> CoreResult<Self> {
        let tables = schema(dir.path()).map_err(error)?;
        Ok(Self { dir, tables })
    }
}

impl SandboxDatabase for Snapshot {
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
}

#[cfg(test)]
mod tests {
    use super::*;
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
}
