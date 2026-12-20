//! Checked filesystem part of a source refactoring. Buffer-only edits stay in UI.
use super::{
    changes::{Change, commit, invalid, io},
    entries, resource_edit,
};
use open_deveco_core::{
    CoreResult, ProjectService, ResourceEdit,
    source::{SourceChange, SourcePlan},
};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

pub(crate) fn resource(root: &Path, edit: &ResourceEdit) -> CoreResult<SourceChange> {
    let canonical = root.canonicalize().map_err(io)?;
    let Change {
        path,
        original,
        next,
    } = if let Ok(rest) = edit.directory.strip_prefix(root) {
        let mut target = edit.clone();
        target.directory = canonical.join(rest);
        resource_edit::prepare(root, &target, false)?
    } else {
        resource_edit::prepare(root, edit, false)?
    };
    // The editor indexes buffers under the opened root. Keep that spelling
    // in the plan so dirty checks and refreshes include the resource.
    Ok(SourceChange {
        path: root.join(path.strip_prefix(canonical).map_err(invalid)?),
        before: original,
        after: next,
    })
}

fn checked(root: &Path, path: &Path) -> CoreResult<PathBuf> {
    entries::resolve(root, path.strip_prefix(root).map_err(invalid)?)
}

fn relocate(from: &Path, to: &Path) -> CoreResult<()> {
    let parent = to
        .parent()
        .ok_or_else(|| invalid("No destination parent"))?;
    fs::create_dir_all(parent).map_err(io)?;
    if to.try_exists().map_err(io)? || to.is_symlink() || from.is_symlink() {
        return Err(invalid(format!(
            "Cannot move {} to {}",
            from.display(),
            to.display()
        )));
    }
    entries::relocate(from, to)
}

pub(crate) fn apply(
    project: &dyn ProjectService,
    root: &Path,
    plan: &SourcePlan,
    undo: bool,
) -> CoreResult<()> {
    // The editor can open the project through a lexical alias such as
    // macOS /tmp. Normalize the trusted root, preserving all child segments
    // for checked() to reject traversal or symlinked entries.
    let opened = root;
    let root = root.canonicalize().map_err(io)?;
    let normalize = |p: &Path| match p.strip_prefix(opened) {
        Ok(rest) => root.join(rest),
        Err(_) => p.to_owned(),
    };
    let rename = plan
        .rename
        .as_ref()
        .map(|(from, to)| (normalize(from), normalize(to)));
    let move_pair = rename
        .as_ref()
        .map(|(a, b)| if undo { (b, a) } else { (a, b) });
    if let Some((from, to)) = move_pair {
        checked(&root, from)?;
        checked(&root, to)?;
        if to.starts_with(from) || !from.try_exists().map_err(io)? || to.try_exists().map_err(io)? {
            return Err(invalid("Source missing or destination already exists"));
        }
    }
    let mut seen = HashSet::new();
    let mut changes = vec![];
    let mut remove = vec![];
    for c in &plan.changes {
        let path = checked(&root, &normalize(&c.path))?;
        if !seen.insert(path.clone()) {
            return Err(invalid("Duplicate source change"));
        }
        let moved = rename
            .as_ref()
            .and_then(|(a, b)| {
                path.strip_prefix(a).ok().map(|rel| {
                    if rel.as_os_str().is_empty() {
                        b.clone()
                    } else {
                        b.join(rel)
                    }
                })
            })
            .unwrap_or_else(|| path.clone());
        checked(&root, &moved)?;
        let (current, destination, expected, next) = if undo {
            (&moved, &path, Some(&c.after), c.before.as_ref())
        } else {
            (&path, &moved, c.before.as_ref(), Some(&c.after))
        };
        let original = current
            .try_exists()
            .map_err(io)?
            .then(|| fs::read_to_string(current))
            .transpose()
            .map_err(io)?;
        if original.as_ref() != expected {
            return Err(invalid(format!("File changed: {}", current.display())));
        }
        if expected == next {
            continue;
        }
        if let Some(next) = next {
            changes.push(Change {
                path: destination.clone(),
                original,
                next: next.clone(),
            });
        } else {
            remove.push((destination.clone(), c.after.clone()));
        }
    }
    if let Some((from, to)) = move_pair {
        relocate(from, to)?;
    }
    let mut backups = Vec::new();
    let result = (|| {
        for (path, expected) in remove {
            if fs::read_to_string(&path).map_err(io)? != expected {
                return Err(invalid("File changed during undo"));
            }
            let backup = tempfile::tempdir_in(path.parent().unwrap()).map_err(io)?;
            relocate(&path, &backup.path().join("original"))?;
            backups.push((path, backup));
        }
        for c in &changes {
            if c.original.is_none() {
                fs::create_dir_all(c.path.parent().unwrap()).map_err(io)?;
            }
        }
        commit(
            project,
            &root,
            &changes,
            if undo { "Undo Refactor" } else { "Refactor" },
        )
    })();
    if let Err(err) = result {
        let mut errors = vec![err.to_string()];
        for (path, dir) in backups.into_iter().rev() {
            if let Err(e) = relocate(&dir.path().join("original"), &path) {
                errors.push(format!("{e}, backup {}", dir.keep().display()));
            }
        }
        if let Some((from, to)) = move_pair
            && let Err(e) = relocate(to, from)
        {
            errors.push(e.to_string());
        }
        return Err(io(errors.join("\n")));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ProjectManager;
    #[test]
    fn source_plans_cannot_move_or_rewrite_dependency_and_git_entries() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let service = ProjectManager::with_db_path(root.join("db.sqlite"));
        let src = root.join("entry/src");
        fs::create_dir_all(&src).unwrap();
        let file = src.join("Index.ets");
        fs::write(&file, "before").unwrap();
        for rel in [
            "entry/oh_modules/pkg",
            "entry/.git/hooks",
            ".GIT",
            "OH_MODULES",
        ] {
            let protected = root.join(rel);
            let plan = SourcePlan {
                rename: Some((src.clone(), protected.join("moved"))),
                ..Default::default()
            };
            assert!(service.apply_source_plan(&root, &plan, false).is_err());
            assert!(src.is_dir());
            assert!(!protected.exists());
            fs::create_dir_all(&protected).unwrap();
            let other = protected.join("other.ets");
            fs::write(&other, "before").unwrap();
            let mut plan = SourcePlan {
                rename: Some((other.clone(), root.join("new.ets"))),
                ..Default::default()
            };
            assert!(service.apply_source_plan(&root, &plan, false).is_err());
            plan.rename = None;
            plan.changes = [file.clone(), other.clone()]
                .into_iter()
                .map(|path| SourceChange {
                    path,
                    before: Some("before".into()),
                    after: "after".into(),
                })
                .collect();
            assert!(service.apply_source_plan(&root, &plan, false).is_err());
            assert_eq!(fs::read_to_string(&file).unwrap(), "before");
            assert_eq!(fs::read_to_string(&other).unwrap(), "before");
        }
    }
    #[test]
    fn resource_preview_has_no_side_effects_and_both_files_undo_together() {
        let temp = tempfile::tempdir().unwrap();
        let root = open_deveco_core::path::normalize_workspace_path(temp.path());
        let main = root.join("entry/src/main");
        let resources = main.join("resources");
        fs::create_dir_all(&main).unwrap();
        fs::write(main.join("module.json5"), "{}").unwrap();
        let source = main.join("Test.ets");
        fs::write(&source, "Text('Hi')").unwrap();
        let service = ProjectManager::with_db_path(root.join("database.sqlite"));
        let edit = ResourceEdit {
            directory: resources.clone(),
            qualifier: "base".into(),
            kind: "string".into(),
            name: "greeting".into(),
            value: "Hi".into(),
            expected: None,
        };
        let change = service.prepare_resource(&root, &edit).unwrap();
        assert!(!resources.exists());
        assert_eq!(change.path, resources.join("base/element/string.json"));
        let string = change.path.clone();
        let plan = SourcePlan {
            changes: vec![
                change,
                SourceChange {
                    path: source.clone(),
                    before: Some("Text('Hi')".into()),
                    after: "Text($r('app.string.greeting'))".into(),
                },
            ],
            ..Default::default()
        };
        service.apply_source_plan(&root, &plan, false).unwrap();
        assert!(fs::read_to_string(&string).unwrap().contains("greeting"));
        assert!(service.prepare_resource(&root, &edit).is_err());
        service.apply_source_plan(&root, &plan, true).unwrap();
        assert!(!string.exists());
        assert_eq!(fs::read_to_string(source).unwrap(), "Text('Hi')");
    }
    #[test]
    fn move_and_undo_verify_the_entire_preview() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let srv = ProjectManager::with_db_path(root.join("db.sqlite"));
        let src = root.join("Index.ets");
        let dst = root.join("pages/Detail.ets");
        let config = root.join("pages.json");
        fs::write(&src, "before").unwrap();
        let plan = SourcePlan {
            changes: vec![
                SourceChange {
                    path: src.clone(),
                    before: Some("before".into()),
                    after: "after".into(),
                },
                SourceChange {
                    path: config.clone(),
                    before: None,
                    after: "[]".into(),
                },
            ],
            rename: Some((src.clone(), dst.clone())),
            resource: None,
        };
        srv.apply_source_plan(&root, &plan, false).unwrap();
        assert_eq!(fs::read_to_string(&dst).unwrap(), "after");
        fs::write(&config, "edited").unwrap();
        assert!(srv.apply_source_plan(&root, &plan, true).is_err());
        assert!(dst.exists() && !src.exists());
        fs::write(&config, "[]").unwrap();
        srv.apply_source_plan(&root, &plan, true).unwrap();
        assert_eq!(fs::read_to_string(src).unwrap(), "before");
        assert!(!dst.exists() && !config.exists());
    }
}
