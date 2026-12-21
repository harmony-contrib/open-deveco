//! Validate all outputs first, then publish new artifacts before the mapping
//! and suite index. A failed publication must not leave broken imports behind.
use super::{CoreResult, Path, PathBuf, failure, fs, invalid};
use crate::reports::load;
use std::{
    io::{ErrorKind, Write},
    path::Component,
};
use tempfile::NamedTempFile;

fn inside(root: &Path, path: &Path) -> CoreResult<()> {
    let mut current = root.to_owned();
    let relative = path
        .strip_prefix(root)
        .map_err(|_| invalid("Test paths must stay inside the project"))?;
    for part in relative.components() {
        let Component::Normal(name) = part else {
            return Err(invalid("Invalid test path"));
        };
        current.push(name);
        if current.is_symlink() {
            return Err(invalid(format!(
                "Refusing symbolic link: {}",
                current.display()
            )));
        }
    }
    Ok(())
}

pub(super) fn read(root: &Path, path: &Path) -> CoreResult<Option<String>> {
    inside(root, path)?;
    match path.symlink_metadata() {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(failure(e)),
        Ok(meta) if meta.is_file() => load(path).map(Some),
        _ => Err(invalid(format!(
            "Expected a regular file: {}",
            path.display()
        ))),
    }
}

pub(super) struct Change {
    path: PathBuf,
    before: Option<String>,
    after: String,
}

impl Change {
    pub(super) fn new(path: PathBuf, before: Option<String>, after: String) -> Self {
        Self {
            path,
            before,
            after,
        }
    }

    fn publish(&self, root: &Path, rollback: bool) -> CoreResult<()> {
        let dest = &self.path;
        let (expected, content) = if rollback {
            (Some(self.after.as_str()), self.before.as_deref())
        } else {
            (self.before.as_deref(), Some(self.after.as_str()))
        };
        let verify = || {
            if read(root, dest)?.as_deref() != expected {
                return Err(invalid(format!(
                    "File already exists or changed during test generation: {}",
                    dest.display()
                )));
            }
            Ok(())
        };
        verify()?;
        let Some(content) = content else {
            return fs::remove_file(dest).map_err(failure);
        };
        let mut file = NamedTempFile::new_in(dest.parent().unwrap()).map_err(failure)?;
        file.write_all(content.as_bytes()).map_err(failure)?;
        if expected.is_some() {
            file.as_file()
                .set_permissions(dest.symlink_metadata().map_err(failure)?.permissions())
                .map_err(failure)?;
            verify()?;
            file.persist(dest).map_err(failure)?;
        } else {
            inside(root, dest)?;
            file.persist_noclobber(dest).map_err(failure)?;
        }
        Ok(())
    }
}

pub(super) fn publish(root: &Path, changes: &[Change]) -> CoreResult<()> {
    for (index, change) in changes.iter().enumerate() {
        if let Err(error) = change.publish(root, false) {
            let mut errors = Vec::new();
            for previous in changes[..index].iter().rev() {
                if let Err(rollback) = previous.publish(root, true) {
                    errors.push(rollback.to_string());
                }
            }
            if !errors.is_empty() {
                return Err(failure(format!(
                    "{error}. Unable to roll back: {}",
                    errors.join(", ")
                )));
            }
            return Err(error);
        }
    }
    Ok(())
}
