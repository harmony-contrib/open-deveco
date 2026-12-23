//! Workspace bookmarks persisted in SQLite. Saving replaces one workspace's
//! collection atomically; mnemonics stay unique inside that workspace.
use super::*;
use open_deveco_core::{Bookmark, bookmark_mnemonic};
use std::collections::HashSet;

fn workspace_key(root: &Path) -> CoreResult<String> {
    if root.as_os_str().is_empty() {
        return Err(CoreError::InvalidInput("Missing bookmark workspace".into()));
    }
    Ok(normalize_workspace_key(root))
}

fn invalid(message: impl Into<String>) -> CoreError {
    CoreError::InvalidInput(message.into())
}

impl ProjectDb {
    pub(crate) fn load_bookmarks(&self, root: &Path) -> CoreResult<Vec<Bookmark>> {
        let key = workspace_key(root)?;
        let conn = self.open_conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT path, line, col, description, mnemonic, list
                 FROM bookmarks WHERE workspace_root = ?1
                 ORDER BY path ASC, line ASC",
            )
            .map_err(|e| CoreError::Internal(format!("load bookmarks: {e}")))?;
        let mut rows = stmt
            .query([key])
            .map_err(|e| CoreError::Internal(format!("query bookmarks: {e}")))?;
        let mut out = Vec::new();
        let mut mnemonics = HashSet::new();
        while let Some(row) = rows
            .next()
            .map_err(|e| CoreError::Internal(format!("bookmark row: {e}")))?
        {
            let path: String = row
                .get(0)
                .map_err(|e| CoreError::Internal(format!("bookmark path: {e}")))?;
            let line: i64 = row
                .get(1)
                .map_err(|e| CoreError::Internal(format!("bookmark line: {e}")))?;
            let column: i64 = row
                .get(2)
                .map_err(|e| CoreError::Internal(format!("bookmark column: {e}")))?;
            let description: String = row
                .get(3)
                .map_err(|e| CoreError::Internal(format!("bookmark description: {e}")))?;
            let mnemonic: Option<String> = row
                .get(4)
                .map_err(|e| CoreError::Internal(format!("bookmark mnemonic: {e}")))?;
            let list: String = row
                .get(5)
                .map_err(|e| CoreError::Internal(format!("bookmark list: {e}")))?;
            let Ok(line) = u32::try_from(line) else {
                continue;
            };
            if line == 0 || path.is_empty() {
                continue;
            }
            let mnemonic = mnemonic
                .and_then(|raw| {
                    let mut chars = raw.chars();
                    match (chars.next(), chars.next()) {
                        (Some(ch), None) => bookmark_mnemonic(ch),
                        _ => None,
                    }
                })
                .filter(|ch| mnemonics.insert(*ch));
            out.push(Bookmark {
                path: PathBuf::from(path),
                line,
                column: u32::try_from(column).unwrap_or(1).max(1),
                description,
                mnemonic,
                list,
            });
        }
        Ok(out)
    }

    pub(crate) fn save_bookmarks(&self, root: &Path, bookmarks: &[Bookmark]) -> CoreResult<()> {
        let key = workspace_key(root)?;
        let mut locations = HashSet::new();
        let mut mnemonics = HashSet::new();
        let mut rows = Vec::with_capacity(bookmarks.len());
        for bookmark in bookmarks {
            if bookmark.path.as_os_str().is_empty() {
                return Err(invalid("Bookmark requires a file path"));
            }
            if bookmark.line == 0 {
                return Err(invalid("Bookmark line must be one-based"));
            }
            let path = bookmark
                .path
                .to_str()
                .ok_or_else(|| invalid("Bookmark path must be valid UTF-8"))?
                .to_owned();
            if !locations.insert((path.clone(), bookmark.line)) {
                return Err(invalid(format!(
                    "Duplicate bookmark at {path}:{}",
                    bookmark.line
                )));
            }
            let mnemonic = bookmark
                .mnemonic
                .map(|ch| bookmark_mnemonic(ch).ok_or_else(|| invalid("Invalid bookmark mnemonic")))
                .transpose()?;
            if let Some(ch) = mnemonic
                && !mnemonics.insert(ch)
            {
                return Err(invalid(format!("Duplicate bookmark mnemonic {ch}")));
            }
            let mnemonic = mnemonic.map(String::from);
            rows.push((
                path,
                i64::from(bookmark.line),
                i64::from(bookmark.column.max(1)),
                bookmark.description.clone(),
                mnemonic,
                bookmark.list.trim().to_owned(),
            ));
        }
        let mut conn = self.open_conn()?;
        let tx = conn
            .transaction()
            .map_err(|e| CoreError::Internal(format!("bookmark transaction: {e}")))?;
        tx.execute(
            "DELETE FROM bookmarks WHERE workspace_root = ?1",
            params![key],
        )
        .map_err(|e| CoreError::Internal(format!("clear bookmarks: {e}")))?;
        for (path, line, column, description, mnemonic, list) in rows {
            tx.execute(
                "INSERT INTO bookmarks
                    (workspace_root, path, line, col, description, mnemonic, list)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![key, path, line, column, description, mnemonic, list],
            )
            .map_err(|e| CoreError::Internal(format!("save bookmark: {e}")))?;
        }
        tx.commit()
            .map_err(|e| CoreError::Internal(format!("commit bookmarks: {e}")))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bookmark(path: &str, line: u32, description: &str, mnemonic: Option<char>) -> Bookmark {
        Bookmark {
            path: PathBuf::from(path),
            line,
            column: 3,
            description: description.into(),
            mnemonic,
            list: "Review".into(),
        }
    }

    #[test]
    fn bookmarks_persist_descriptions_mnemonics_and_lists_per_workspace() {
        let temp = tempfile::tempdir().unwrap();
        let db_path = temp.path().join("bookmarks.db");
        let root = temp.path().join("project");
        fs::create_dir(&root).unwrap();
        let other = temp.path().join("other");
        fs::create_dir(&other).unwrap();
        let one = bookmark("src/A.ets", 8, "Entry point", Some('1'));
        let two = bookmark("src/B.ets", 14, "Second", Some('A'));
        {
            let db = ProjectDb::new(db_path.clone());
            db.save_bookmarks(&root, &[one.clone(), two.clone()])
                .unwrap();
            db.save_bookmarks(&other, &[bookmark("x.ets", 1, "", None)])
                .unwrap();
        }
        let reopened = ProjectDb::new(db_path);
        assert_eq!(reopened.load_bookmarks(&root).unwrap(), vec![one, two]);
        assert_eq!(reopened.load_bookmarks(&other).unwrap().len(), 1);
        reopened.save_bookmarks(&root, &[]).unwrap();
        assert!(reopened.load_bookmarks(&root).unwrap().is_empty());
        assert_eq!(reopened.load_bookmarks(&other).unwrap().len(), 1);
    }

    #[test]
    fn bookmark_saves_reject_duplicate_locations_and_mnemonics() {
        let temp = tempfile::tempdir().unwrap();
        let db = ProjectDb::new(temp.path().join("bookmarks.db"));
        let root = temp.path();
        assert!(
            db.save_bookmarks(
                root,
                &[
                    bookmark("a.ets", 1, "", Some('1')),
                    bookmark("b.ets", 2, "", Some('1')),
                ]
            )
            .is_err()
        );
        assert!(
            db.save_bookmarks(
                root,
                &[
                    bookmark("a.ets", 1, "", None),
                    bookmark("a.ets", 1, "", None)
                ]
            )
            .is_err()
        );
        assert!(
            db.save_bookmarks(root, &[bookmark("a.ets", 0, "", None)])
                .is_err()
        );
        assert!(db.save_bookmarks(Path::new(""), &[]).is_err());
    }
}
