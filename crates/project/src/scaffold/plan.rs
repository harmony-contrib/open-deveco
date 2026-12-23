//! Validate every edit before publishing files. A failed write rolls back only
//! this plan's own bytes and newly created, still empty directories.
use std::fs;
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;

use open_deveco_core::{CoreError, CoreResult, ScaffoldResult};
use serde_json::Value;
use tempfile::NamedTempFile;

use super::{invalid, scanner};

struct Change {
    path: PathBuf,
    before: Option<Vec<u8>>,
    after: Vec<u8>,
    executable: bool,
}

pub(crate) struct Plan {
    root: PathBuf,
    changes: Vec<Change>,
}

fn io_error(e: io::Error) -> CoreError {
    CoreError::ProcessFailed(e.to_string())
}

pub(crate) fn check(root: &Path, path: &Path) -> CoreResult<()> {
    let relative = path
        .strip_prefix(root)
        .map_err(|_| invalid("Path outside project"))?;
    let mut current = root.to_owned();
    for part in relative.components() {
        let Component::Normal(name) = part else {
            return Err(invalid("Invalid relative path"));
        };
        if name.eq_ignore_ascii_case(".git") || name == "oh_modules" {
            return Err(invalid("Reserved project path"));
        }
        current.push(name);
        match current.symlink_metadata() {
            Ok(m) if m.is_symlink() => {
                return Err(invalid(format!("Symbolic link: {}", current.display())));
            }
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(io_error(e)),
        }
    }
    Ok(())
}

fn replace(
    path: &Path,
    expected: Option<&[u8]>,
    content: Option<&[u8]>,
    executable: bool,
) -> CoreResult<()> {
    let mut tmp = if let Some(text) = content {
        let mut file = NamedTempFile::new_in(path.parent().unwrap()).map_err(io_error)?;
        file.write_all(text).map_err(io_error)?;
        if executable {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                file.as_file()
                    .set_permissions(fs::Permissions::from_mode(0o755))
                    .map_err(io_error)?;
            }
        }
        Some(file)
    } else {
        None
    };
    if let Some(before) = expected {
        let meta = path.symlink_metadata().map_err(io_error)?;
        if !meta.is_file()
            || meta.len() != before.len() as u64
            || fs::read(path).map_err(io_error)? != before
        {
            return Err(invalid(format!("File changed: {}", path.display())));
        }
        if let Some(file) = tmp.take() {
            let permissions = path.metadata().map_err(io_error)?.permissions();
            file.as_file()
                .set_permissions(permissions)
                .map_err(io_error)?;
            file.persist(path).map_err(|e| io_error(e.error))?;
        } else {
            fs::remove_file(path).map_err(io_error)?;
        }
    } else if let Some(file) = tmp {
        file.persist_noclobber(path)
            .map_err(|e| io_error(e.error))?;
    }
    Ok(())
}

impl Plan {
    pub(crate) fn new(root: &Path) -> Self {
        Self {
            root: root.to_owned(),
            changes: Vec::new(),
        }
    }

    pub(super) fn ensure_new(&self, path: &Path) -> CoreResult<()> {
        check(&self.root, path)?;
        if path.try_exists().map_err(io_error)? || self.changes.iter().any(|c| c.path == path) {
            return Err(invalid(format!("Already exists: {}", path.display())));
        }
        Ok(())
    }

    pub(super) fn create(&mut self, path: PathBuf, content: impl Into<String>) -> CoreResult<()> {
        self.ensure_new(&path)?;
        self.changes.push(Change {
            path,
            before: None,
            after: content.into().into_bytes(),
            executable: false,
        });
        Ok(())
    }

    pub(super) fn json(&mut self, path: PathBuf, value: Value) -> CoreResult<()> {
        self.create(path, format!("{value:#}\n"))
    }

    pub(super) fn edit(
        &mut self,
        path: PathBuf,
        initial: Option<Value>,
        change: impl FnOnce(&mut Value) -> CoreResult<()>,
    ) -> CoreResult<()> {
        check(&self.root, &path)?;
        if !path.try_exists().map_err(io_error)?
            && let Some(mut value) = initial
        {
            change(&mut value)?;
            return self.json(path, value);
        }
        let text = scanner::read_project_file(&path)?;
        let strict = path.extension().is_some_and(|e| e == "json");
        let old: Value = if strict {
            serde_json::from_str(&text).ok()
        } else {
            json5::from_str(&text).ok()
        }
        .filter(Value::is_object)
        .ok_or_else(|| invalid(format!("Invalid configuration: {}", path.display())))?;
        let mut new = old.clone();
        change(&mut new)?;
        if new != old {
            let after = open_deveco_json5_edit::patch(&text, &old, &new).map_err(invalid)?;
            if strict && serde_json::from_str::<Value>(&after).ok().as_ref() != Some(&new) {
                return Err(invalid(format!("Invalid JSON: {}", path.display())));
            }
            self.changes.push(Change {
                path,
                before: Some(text.into_bytes()),
                after: after.into_bytes(),
                executable: false,
            });
        }
        Ok(())
    }

    /// Stage an isolated generator's output, including binary resources and launchers.
    pub(crate) fn stage(
        &mut self,
        path: PathBuf,
        before: Option<Vec<u8>>,
        after: Vec<u8>,
        executable: bool,
    ) -> CoreResult<()> {
        if before.is_none() {
            self.ensure_new(&path)?;
        } else {
            check(&self.root, &path)?;
        }
        self.changes.push(Change {
            path,
            before,
            after,
            executable,
        });
        Ok(())
    }

    pub(super) fn commit(self, file: PathBuf) -> CoreResult<ScaffoldResult> {
        self.commit_checked(file, || Ok(()))
    }

    pub(crate) fn commit_with_task(
        self,
        file: PathBuf,
        task: &open_deveco_core::TaskContext,
    ) -> CoreResult<ScaffoldResult> {
        task.check()?;
        self.commit_inner(file, || Ok(()), Some(task))
    }

    pub(crate) fn commit_checked(
        self,
        file: PathBuf,
        validate: impl Fn() -> CoreResult<()>,
    ) -> CoreResult<ScaffoldResult> {
        self.commit_inner(file, validate, None)
    }

    fn commit_inner(
        mut self,
        file: PathBuf,
        validate: impl Fn() -> CoreResult<()>,
        task: Option<&open_deveco_core::TaskContext>,
    ) -> CoreResult<ScaffoldResult> {
        static WRITER: Mutex<()> = Mutex::new(());
        let _guard = WRITER
            .lock()
            .map_err(|_| CoreError::Internal("Scaffold lock poisoned".into()))?;
        // Publish sources first and the root module registration last.
        self.changes.sort_by_key(|c| {
            (
                c.before.is_some(),
                c.path == self.root.join("build-profile.json5"),
            )
        });
        let mut dirs = vec![];
        let mut written = 0;
        let result = (|| {
            if let Some(task) = task {
                task.check()?;
            }
            validate()?;
            for c in &self.changes {
                if let Some(task) = task {
                    task.check()?;
                }
                validate()?;
                check(&self.root, &c.path)?;
                let missing: Vec<_> = c
                    .path
                    .parent()
                    .unwrap()
                    .ancestors()
                    .take_while(|p| !p.exists())
                    .collect();
                for dir in missing.into_iter().rev() {
                    fs::create_dir(dir).map_err(io_error)?;
                    dirs.push(dir);
                }
                replace(&c.path, c.before.as_deref(), Some(&c.after), c.executable)?;
                written += 1;
            }
            if let Some(task) = task {
                task.check()?;
            }
            validate()?;
            scanner::detect_project(&self.root)
        })();
        let project = result.inspect_err(|_| {
            for c in self.changes[..written].iter().rev() {
                if let Err(e) = check(&self.root, &c.path)
                    .and_then(|_| replace(&c.path, Some(&c.after), c.before.as_deref(), false))
                {
                    log::error!("Rollback failed for {}: {e}", c.path.display());
                }
            }
            for dir in dirs.into_iter().rev() {
                if let Err(e) = fs::remove_dir(dir) {
                    log::warn!("Cannot remove {}: {e}", dir.display());
                }
            }
        })?;
        Ok(ScaffoldResult {
            project,
            file,
            changed_files: self.changes.into_iter().map(|c| c.path).collect(),
        })
    }
}
