//! Workspace breakpoints and exception preferences persisted in SQLite.
//! Saving replaces one workspace's snapshot atomically; workspace-local
//! paths stay portable across symlink aliases of the same repository root.
use super::*;
use open_deveco_core::{
    BreakpointTarget, DebugBreakpoints, ExceptionBreakpoints, SourceBreakpoint,
    path::from_posix_rel_path,
};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

fn workspace_key(root: &Path) -> CoreResult<String> {
    if root.as_os_str().is_empty() {
        return Err(CoreError::InvalidInput(
            "Missing breakpoint workspace".into(),
        ));
    }
    Ok(normalize_workspace_key(root))
}

fn invalid(message: impl Into<String>) -> CoreError {
    CoreError::InvalidInput(message.into())
}

fn clean_opt(value: &Option<String>) -> Option<String> {
    value.as_ref().filter(|s| !s.trim().is_empty()).cloned()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredPath {
    #[serde(default)]
    workspace_rel: bool,
    path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredAfter {
    file: StoredPath,
    line: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredBreakpoint {
    #[serde(default)]
    target: BreakpointTarget,
    file: Option<StoredPath>,
    #[serde(default)]
    line: u32,
    #[serde(default)]
    column: Option<u32>,
    #[serde(default)]
    condition: Option<String>,
    #[serde(default)]
    hit_condition: Option<String>,
    #[serde(default)]
    log_message: Option<String>,
    #[serde(default = "default_enabled")]
    enabled: bool,
    #[serde(default)]
    suspend: Option<bool>,
    #[serde(default)]
    temporary: bool,
    #[serde(default)]
    after: Option<StoredAfter>,
}

fn default_enabled() -> bool {
    true
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct StoredDebugBreakpoints {
    breakpoints: Vec<StoredBreakpoint>,
    exceptions: ExceptionBreakpoints,
    native_exceptions: (bool, bool),
}

fn encode_path(root: &Path, norm_root: &Path, path: &Path) -> CoreResult<StoredPath> {
    let rel = to_posix_rel_path(root, path).or_else(|| {
        let norm_path = normalize_workspace_path(path);
        to_posix_rel_path(norm_root, &norm_path)
    });
    if let Some(rel) = rel.filter(|r| !r.is_empty()) {
        return Ok(StoredPath {
            workspace_rel: true,
            path: rel,
        });
    }
    let raw = path
        .to_str()
        .ok_or_else(|| invalid("Breakpoint path must be valid UTF-8"))?
        .to_owned();
    Ok(StoredPath {
        workspace_rel: false,
        path: raw,
    })
}

fn decode_path(root: &Path, stored: &StoredPath) -> Option<PathBuf> {
    if stored.workspace_rel {
        from_posix_rel_path(root, &stored.path)
    } else {
        (!stored.path.is_empty()).then(|| PathBuf::from(&stored.path))
    }
}

impl ProjectDb {
    pub(crate) fn load_breakpoints(&self, root: &Path) -> CoreResult<DebugBreakpoints> {
        let key = workspace_key(root)?;
        let conn = self.open_conn()?;
        let raw = conn
            .query_row(
                "SELECT snapshot FROM debug_breakpoints WHERE workspace_root = ?1",
                params![key],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .map_err(|e| CoreError::Internal(format!("load breakpoints: {e}")))?;
        let Some(json) = raw else {
            return Ok(DebugBreakpoints::default());
        };
        let stored: StoredDebugBreakpoints = serde_json::from_str(&json)
            .map_err(|e| CoreError::InvalidInput(format!("invalid debug breakpoints: {e}")))?;
        let mut out = Vec::with_capacity(stored.breakpoints.len());
        for entry in stored.breakpoints {
            let is_source = matches!(entry.target, BreakpointTarget::Source);
            let file = if is_source {
                let Some(path) = entry.file.as_ref().and_then(|p| decode_path(root, p)) else {
                    continue;
                };
                if entry.line == 0 {
                    continue;
                }
                path
            } else {
                PathBuf::new()
            };
            let line = if is_source { entry.line } else { 0 };
            let column = if is_source {
                entry.column.filter(|&c| c > 0)
            } else {
                None
            };
            let after = entry
                .after
                .filter(|a| a.line > 0)
                .and_then(|a| decode_path(root, &a.file).map(|p| (p, a.line)));
            let point = SourceBreakpoint {
                target: entry.target,
                column,
                suspend: entry.suspend,
                temporary: entry.temporary,
                after,
                file,
                line,
                condition: clean_opt(&entry.condition),
                hit_condition: clean_opt(&entry.hit_condition),
                log_message: clean_opt(&entry.log_message),
                enabled: entry.enabled,
                verified: false,
                verification_message: None,
            };
            if !out
                .iter()
                .any(|existing: &SourceBreakpoint| existing.same_location(&point))
            {
                out.push(point);
            }
        }
        let valid_targets: HashSet<(PathBuf, u32)> = out
            .iter()
            .filter(|bp| matches!(bp.target, BreakpointTarget::Source) && bp.column.is_none())
            .map(|bp| (bp.file.clone(), bp.line))
            .collect();
        for bp in &mut out {
            if let Some(target) = &bp.after
                && !valid_targets.contains(target)
            {
                bp.after = None;
            }
        }
        Ok(DebugBreakpoints {
            breakpoints: out,
            exceptions: stored.exceptions,
            native_exceptions: stored.native_exceptions,
        })
    }

    pub(crate) fn save_breakpoints(&self, root: &Path, state: &DebugBreakpoints) -> CoreResult<()> {
        let key = workspace_key(root)?;
        let norm_root = normalize_workspace_path(root);
        let mut stored_points = Vec::with_capacity(state.breakpoints.len());
        let mut deduped = Vec::<SourceBreakpoint>::with_capacity(state.breakpoints.len());
        for bp in &state.breakpoints {
            let is_source = matches!(bp.target, BreakpointTarget::Source);
            if is_source {
                if bp.file.as_os_str().is_empty() {
                    return Err(invalid("Breakpoint requires a file path"));
                }
                if bp.line == 0 {
                    return Err(invalid("Breakpoint line must be one-based"));
                }
            }
            if deduped.iter().any(|existing| existing.same_location(bp)) {
                continue;
            }
            deduped.push(bp.clone());
            let file = if is_source {
                Some(encode_path(root, &norm_root, &bp.file)?)
            } else {
                None
            };
            let after = match &bp.after {
                Some((after_path, after_line))
                    if *after_line > 0 && !after_path.as_os_str().is_empty() =>
                {
                    Some(StoredAfter {
                        file: encode_path(root, &norm_root, after_path)?,
                        line: *after_line,
                    })
                }
                _ => None,
            };
            stored_points.push(StoredBreakpoint {
                target: bp.target.clone(),
                file,
                line: if is_source { bp.line } else { 0 },
                column: if is_source {
                    bp.column.filter(|&c| c > 0)
                } else {
                    None
                },
                condition: clean_opt(&bp.condition),
                hit_condition: clean_opt(&bp.hit_condition),
                log_message: clean_opt(&bp.log_message),
                enabled: bp.enabled,
                suspend: bp.suspend,
                temporary: bp.temporary,
                after,
            });
        }

        let mut conn = self.open_conn()?;
        let tx = conn
            .transaction()
            .map_err(|e| CoreError::Internal(format!("breakpoint transaction: {e}")))?;
        if stored_points.is_empty()
            && state.exceptions == ExceptionBreakpoints::None
            && state.native_exceptions == (false, false)
        {
            tx.execute(
                "DELETE FROM debug_breakpoints WHERE workspace_root = ?1",
                params![key],
            )
            .map_err(|e| CoreError::Internal(format!("clear breakpoints: {e}")))?;
        } else {
            let payload = StoredDebugBreakpoints {
                breakpoints: stored_points,
                exceptions: state.exceptions,
                native_exceptions: state.native_exceptions,
            };
            let json = serde_json::to_string(&payload)
                .map_err(|e| CoreError::Internal(format!("serialize breakpoints: {e}")))?;
            tx.execute(
                "INSERT INTO debug_breakpoints (workspace_root, snapshot)
                 VALUES (?1, ?2)
                 ON CONFLICT(workspace_root) DO UPDATE SET snapshot = excluded.snapshot",
                params![key, json],
            )
            .map_err(|e| CoreError::Internal(format!("save breakpoints: {e}")))?;
        }
        tx.commit()
            .map_err(|e| CoreError::Internal(format!("commit breakpoints: {e}")))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line_bp(file: PathBuf, line: u32) -> SourceBreakpoint {
        SourceBreakpoint {
            file,
            line,
            ..Default::default()
        }
    }

    #[test]
    fn breakpoints_and_exceptions_persist_per_workspace_and_reset_verified() {
        let temp = tempfile::tempdir().unwrap();
        let db_path = temp.path().join("ide.db");
        let root_a = temp.path().join("project_a");
        let root_b = temp.path().join("project_b");
        fs::create_dir(&root_a).unwrap();
        fs::create_dir(&root_b).unwrap();

        let file_a1 = root_a.join("entry/src/main/ets/pages/Index.ets");
        let file_a2 = root_a.join("entry/src/main/ets/pages/Detail.ets");
        let mut bp1 = line_bp(file_a1.clone(), 12);
        bp1.column = Some(7);
        bp1.condition = Some("count > 3".into());
        bp1.hit_condition = Some(">= 2".into());
        bp1.log_message = Some("value={count}".into());
        bp1.enabled = false;
        bp1.suspend = Some(false);
        bp1.temporary = true;
        bp1.verified = true;
        bp1.after = Some((file_a2.clone(), 20));

        let mut bp2 = line_bp(file_a2.clone(), 20);
        bp2.verified = true;

        let ark_sym = SourceBreakpoint {
            target: BreakpointTarget::ArkSymbol {
                method: "App.onCreate".into(),
            },
            line: 0,
            condition: Some("ready".into()),
            enabled: true,
            ..Default::default()
        };

        let state_a = DebugBreakpoints {
            breakpoints: vec![bp1.clone(), bp2.clone(), ark_sym.clone()],
            exceptions: ExceptionBreakpoints::All,
            native_exceptions: (true, false),
        };
        let state_b = DebugBreakpoints {
            breakpoints: vec![line_bp(root_b.join("Main.ets"), 4)],
            exceptions: ExceptionBreakpoints::Uncaught,
            native_exceptions: (false, true),
        };

        {
            let db = ProjectDb::new(db_path.clone());
            db.save_breakpoints(&root_a, &state_a).unwrap();
            db.save_breakpoints(&root_b, &state_b).unwrap();
        }

        let reopened = ProjectDb::new(db_path);
        let loaded_a = reopened.load_breakpoints(&root_a).unwrap();
        assert_eq!(loaded_a.exceptions, ExceptionBreakpoints::All);
        assert_eq!(loaded_a.native_exceptions, (true, false));
        assert_eq!(loaded_a.breakpoints.len(), 3);
        assert_eq!(loaded_a.breakpoints[0].file, file_a1);
        assert_eq!(loaded_a.breakpoints[0].line, 12);
        assert_eq!(loaded_a.breakpoints[0].column, Some(7));
        assert_eq!(
            loaded_a.breakpoints[0].condition.as_deref(),
            Some("count > 3")
        );
        assert_eq!(
            loaded_a.breakpoints[0].hit_condition.as_deref(),
            Some(">= 2")
        );
        assert_eq!(
            loaded_a.breakpoints[0].log_message.as_deref(),
            Some("value={count}")
        );
        assert!(!loaded_a.breakpoints[0].enabled);
        assert_eq!(loaded_a.breakpoints[0].suspend, Some(false));
        assert!(loaded_a.breakpoints[0].temporary);
        assert!(!loaded_a.breakpoints[0].verified);
        assert_eq!(loaded_a.breakpoints[0].after, Some((file_a2, 20)));
        assert!(!loaded_a.breakpoints[1].verified);
        assert_eq!(loaded_a.breakpoints[2], ark_sym);

        let loaded_b = reopened.load_breakpoints(&root_b).unwrap();
        assert_eq!(loaded_b.exceptions, ExceptionBreakpoints::Uncaught);
        assert_eq!(loaded_b.native_exceptions, (false, true));
        assert_eq!(loaded_b.breakpoints.len(), 1);
        assert_eq!(loaded_b.breakpoints[0].file, root_b.join("Main.ets"));

        // Deleting breakpoints & resetting exceptions in A must not resurrect or affect B.
        reopened
            .save_breakpoints(&root_a, &DebugBreakpoints::default())
            .unwrap();
        assert_eq!(
            reopened.load_breakpoints(&root_a).unwrap(),
            DebugBreakpoints::default()
        );
        assert_eq!(
            reopened
                .load_breakpoints(&root_b)
                .unwrap()
                .breakpoints
                .len(),
            1
        );
    }

    #[test]
    fn breakpoint_saves_reject_invalid_workspaces_and_source_locations() {
        let temp = tempfile::tempdir().unwrap();
        let db = ProjectDb::new(temp.path().join("bp.db"));
        let root = temp.path();

        assert!(
            db.save_breakpoints(Path::new(""), &DebugBreakpoints::default())
                .is_err()
        );
        assert!(
            db.save_breakpoints(
                root,
                &DebugBreakpoints {
                    breakpoints: vec![line_bp(PathBuf::new(), 1)],
                    ..Default::default()
                }
            )
            .is_err()
        );
        assert!(
            db.save_breakpoints(
                root,
                &DebugBreakpoints {
                    breakpoints: vec![line_bp(root.join("a.ets"), 0)],
                    ..Default::default()
                }
            )
            .is_err()
        );
    }

    #[cfg(unix)]
    #[test]
    fn workspace_relative_breakpoints_follow_symlink_aliases() {
        let temp = tempfile::tempdir().unwrap();
        let real = temp.path().join("real");
        let link = temp.path().join("link");
        fs::create_dir(&real).unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();

        let db = ProjectDb::new(temp.path().join("bp.db"));
        let mut bp = line_bp(real.join("src/App.ets"), 9);
        bp.after = Some((real.join("src/Boot.ets"), 3));
        let boot = line_bp(real.join("src/Boot.ets"), 3);
        db.save_breakpoints(
            &real,
            &DebugBreakpoints {
                breakpoints: vec![bp, boot],
                exceptions: ExceptionBreakpoints::Uncaught,
                native_exceptions: (false, false),
            },
        )
        .unwrap();

        let via_link = db.load_breakpoints(&link).unwrap();
        assert_eq!(via_link.breakpoints[0].file, link.join("src/App.ets"));
        assert_eq!(
            via_link.breakpoints[0].after,
            Some((link.join("src/Boot.ets"), 3))
        );
    }
}
