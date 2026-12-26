//! Per-repository Git favorite branch references persisted in SQLite.
//! Entries are keyed by normalized repository root and canonical full ref
//! (`refs/heads/...`, `refs/remotes/...`) and replaced atomically per repository.
use super::*;
use open_deveco_core::plugin::vcs::GitRef;
use std::collections::BTreeSet;

fn repo_key(root: &Path) -> CoreResult<String> {
    if root.as_os_str().is_empty() {
        return Err(CoreError::InvalidInput(
            "Missing Git repository root".into(),
        ));
    }
    Ok(normalize_workspace_key(root))
}

fn validate_canonical_branch_ref(raw: &str) -> CoreResult<String> {
    GitRef::branch_from_canonical_name(raw)
        .map(|parsed| parsed.canonical_name())
        .ok_or_else(|| {
            CoreError::InvalidInput(format!("Invalid canonical branch reference: '{raw}'"))
        })
}

impl ProjectDb {
    pub(crate) fn load_git_favorite_branches(&self, root: &Path) -> CoreResult<Vec<String>> {
        let key = repo_key(root)?;
        let conn = self.open_conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT canonical_ref
                 FROM git_favorite_branches
                 WHERE repo_root = ?1
                 ORDER BY canonical_ref ASC",
            )
            .map_err(|e| CoreError::Internal(format!("load favorite branches: {e}")))?;
        let mut rows = stmt
            .query([key])
            .map_err(|e| CoreError::Internal(format!("query favorite branches: {e}")))?;
        let mut out = BTreeSet::new();
        while let Some(row) = rows
            .next()
            .map_err(|e| CoreError::Internal(format!("favorite branch row: {e}")))?
        {
            let canonical: String = row
                .get(0)
                .map_err(|e| CoreError::Internal(format!("favorite branch ref: {e}")))?;
            if let Some(parsed) = GitRef::branch_from_canonical_name(&canonical) {
                out.insert(parsed.canonical_name());
            }
        }
        Ok(out.into_iter().collect())
    }

    pub(crate) fn save_git_favorite_branches(
        &self,
        root: &Path,
        refs: &[String],
    ) -> CoreResult<()> {
        let key = repo_key(root)?;
        let mut validated = BTreeSet::new();
        for item in refs {
            validated.insert(validate_canonical_branch_ref(item)?);
        }
        let mut conn = self.open_conn()?;
        let tx = conn
            .transaction()
            .map_err(|e| CoreError::Internal(format!("favorite branches transaction: {e}")))?;
        tx.execute(
            "DELETE FROM git_favorite_branches WHERE repo_root = ?1",
            params![key],
        )
        .map_err(|e| CoreError::Internal(format!("clear favorite branches: {e}")))?;
        for canonical in validated {
            tx.execute(
                "INSERT INTO git_favorite_branches (repo_root, canonical_ref)
                 VALUES (?1, ?2)",
                params![key, canonical],
            )
            .map_err(|e| CoreError::Internal(format!("save favorite branch: {e}")))?;
        }
        tx.commit()
            .map_err(|e| CoreError::Internal(format!("commit favorite branches: {e}")))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn favorite_branches_persist_by_repo_and_canonical_ref() {
        let tmp = tempfile::tempdir().unwrap();
        let repo_a = tmp.path().join("app");
        let repo_b = tmp.path().join("lib");
        fs::create_dir_all(&repo_a).unwrap();
        fs::create_dir_all(&repo_b).unwrap();
        let db_path = tmp.path().join("favorites.db");

        let db = ProjectDb::new(db_path.clone());
        db.save_git_favorite_branches(
            &repo_a,
            &[
                "refs/remotes/origin/main".into(),
                "refs/heads/origin/main".into(),
                "refs/heads/feature/star".into(),
                "refs/heads/origin/main".into(),
            ],
        )
        .unwrap();
        db.save_git_favorite_branches(&repo_b, &["refs/heads/release".into()])
            .unwrap();

        // Validation errors preserve previously committed favorites.
        assert!(
            db.save_git_favorite_branches(Path::new(""), &["refs/heads/main".into()])
                .is_err()
        );
        assert!(
            db.save_git_favorite_branches(&repo_a, &["main".into()])
                .is_err()
        );
        assert!(
            db.save_git_favorite_branches(&repo_a, &["refs/tags/v1.0".into()])
                .is_err()
        );

        let reopened = ProjectDb::new(db_path);
        assert_eq!(
            reopened.load_git_favorite_branches(&repo_a).unwrap(),
            vec![
                "refs/heads/feature/star",
                "refs/heads/origin/main",
                "refs/remotes/origin/main",
            ]
        );
        assert_eq!(
            reopened.load_git_favorite_branches(&repo_b).unwrap(),
            vec!["refs/heads/release"]
        );

        // Clearing one repo preserves the other repository's favorites.
        reopened.save_git_favorite_branches(&repo_a, &[]).unwrap();
        assert!(
            reopened
                .load_git_favorite_branches(&repo_a)
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            reopened.load_git_favorite_branches(&repo_b).unwrap(),
            vec!["refs/heads/release"]
        );
    }

    #[cfg(unix)]
    #[test]
    fn favorite_branches_resolve_through_symlink_repo_aliases() {
        let tmp = tempfile::tempdir().unwrap();
        let real = tmp.path().canonicalize().unwrap().join("real-repo");
        fs::create_dir_all(&real).unwrap();
        let alias = tmp.path().join("alias-repo");
        std::os::unix::fs::symlink(&real, &alias).unwrap();

        let db = ProjectDb::new(tmp.path().join("alias-favorites.db"));
        db.save_git_favorite_branches(&alias, &["refs/heads/main".into()])
            .unwrap();
        assert_eq!(
            db.load_git_favorite_branches(&real).unwrap(),
            vec!["refs/heads/main"]
        );
    }
}
