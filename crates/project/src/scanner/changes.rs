//! Commit only files checked against the preview. Keep backups in Local History.
use open_deveco_core::{CoreError, CoreResult, FileEncoding, ProjectService};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

pub(super) fn invalid(error: impl ToString) -> CoreError {
    CoreError::InvalidInput(error.to_string())
}
pub(super) fn io(error: impl ToString) -> CoreError {
    CoreError::ProcessFailed(error.to_string())
}

pub(super) struct Change {
    pub path: PathBuf,
    pub original: Option<String>,
    pub next: String,
}
impl Change {
    fn check(&self, root: &Path) -> CoreResult<()> {
        if !self.path.starts_with(root)
            || self
                .path
                .parent()
                .is_none_or(|p| p.canonicalize().as_deref().ok() != Some(p))
        {
            return Err(invalid("Invalid workspace path"));
        }
        let matches = match &self.original {
            None => {
                matches!(self.path.symlink_metadata(),Err(err) if err.kind()==std::io::ErrorKind::NotFound)
            }
            Some(old) => {
                let meta = self.path.symlink_metadata().map_err(io)?;
                meta.is_file()
                    && !meta.permissions().readonly()
                    && meta.len() == old.len() as u64
                    && fs::read(&self.path).map_err(io)? == old.as_bytes()
            }
        };
        if !matches {
            return Err(invalid(format!(
                "File changed or not writable: {}",
                self.path.display()
            )));
        }
        Ok(())
    }
    fn stage(&self, content: &str) -> CoreResult<NamedTempFile> {
        let mut temp = NamedTempFile::new_in(
            self.path
                .parent()
                .ok_or_else(|| invalid("Missing parent"))?,
        )
        .map_err(io)?;
        temp.write_all(content.as_bytes()).map_err(io)?;
        if self.original.is_some() {
            temp.as_file()
                .set_permissions(self.path.metadata().map_err(io)?.permissions())
                .map_err(io)?;
        }
        temp.as_file().sync_all().map_err(io)?;
        Ok(temp)
    }
    fn restore(&self) -> CoreResult<()> {
        if !self.path.symlink_metadata().map_err(io)?.is_file()
            || fs::read(&self.path).map_err(io)? != self.next.as_bytes()
        {
            return Err(invalid("File changed during rollback"));
        }
        if let Some(before) = &self.original {
            self.stage(before)?.persist(&self.path).map_err(io)?;
        } else {
            fs::remove_file(&self.path).map_err(io)?;
        }
        Ok(())
    }
}

pub(super) fn commit(
    project: &dyn ProjectService,
    root: &Path,
    changes: &[Change],
    label: &str,
) -> CoreResult<()> {
    let mut staged = Vec::new();
    for change in changes {
        change.check(root)?;
        staged.push(change.stage(&change.next)?.into_temp_path());
    }
    for change in changes {
        if let Some(before) = &change.original {
            let rel = change
                .path
                .strip_prefix(root)
                .map_err(invalid)?
                .to_string_lossy()
                .replace('\\', "/");
            project.save_local_history(root, &rel, before, Some(label))?;
        }
    }
    for (i, (change, temp)) in changes.iter().zip(staged).enumerate() {
        let result = change.check(root).and_then(|_| {
            if change.original.is_some() {
                temp.persist(&change.path).map_err(io)?;
            } else {
                temp.persist_noclobber(&change.path).map_err(io)?;
            }
            Ok(())
        });
        if let Err(error) = result {
            let mut problems = vec![error.to_string()];
            for prior in changes[..i].iter().rev() {
                if let Err(err) = prior.restore() {
                    problems.push(format!("{}: {err}", prior.path.display()))
                }
            }
            return Err(io(problems.join("\n")));
        }
    }
    Ok(())
}

/// Byte-preserving staged commit that records the pre-save bytes in Local
/// History before replacing each existing file.
pub(super) struct BytesChange {
    pub path: PathBuf,
    pub original: Option<Vec<u8>>,
    pub next: Vec<u8>,
    pub original_encoding: Option<FileEncoding>,
}
impl BytesChange {
    fn check(&self, root: &Path) -> CoreResult<()> {
        if !self.path.starts_with(root)
            || self
                .path
                .parent()
                .is_none_or(|p| p.canonicalize().as_deref().ok() != Some(p))
        {
            return Err(invalid("Invalid workspace path"));
        }
        let matches = match &self.original {
            None => {
                matches!(self.path.symlink_metadata(),Err(err) if err.kind()==std::io::ErrorKind::NotFound)
            }
            Some(old) => {
                let meta = self.path.symlink_metadata().map_err(io)?;
                meta.is_file()
                    && !meta.permissions().readonly()
                    && meta.len() == old.len() as u64
                    && fs::read(&self.path).map_err(io)? == *old
            }
        };
        if !matches {
            return Err(invalid(format!(
                "File changed or not writable: {}",
                self.path.display()
            )));
        }
        Ok(())
    }
    fn stage(&self) -> CoreResult<NamedTempFile> {
        let mut temp = NamedTempFile::new_in(
            self.path
                .parent()
                .ok_or_else(|| invalid("Missing parent"))?,
        )
        .map_err(io)?;
        temp.write_all(&self.next).map_err(io)?;
        if self.original.is_some() {
            temp.as_file()
                .set_permissions(self.path.metadata().map_err(io)?.permissions())
                .map_err(io)?;
        }
        temp.as_file().sync_all().map_err(io)?;
        Ok(temp)
    }
    fn restore(&self) -> CoreResult<()> {
        if !self.path.symlink_metadata().map_err(io)?.is_file()
            || fs::read(&self.path).map_err(io)? != self.next
        {
            return Err(invalid("File changed during rollback"));
        }
        if let Some(before) = &self.original {
            let temp = self.stage_with(before)?;
            temp.as_file()
                .set_permissions(self.path.metadata().map_err(io)?.permissions())
                .map_err(io)?;
            temp.persist(&self.path).map_err(io)?;
        } else {
            fs::remove_file(&self.path).map_err(io)?;
        }
        Ok(())
    }
    fn stage_with(&self, content: &[u8]) -> CoreResult<NamedTempFile> {
        let mut temp = NamedTempFile::new_in(
            self.path
                .parent()
                .ok_or_else(|| invalid("Missing parent"))?,
        )
        .map_err(io)?;
        temp.write_all(content).map_err(io)?;
        temp.as_file().sync_all().map_err(io)?;
        Ok(temp)
    }
}

pub(super) fn commit_bytes_with_history(
    project: &dyn ProjectService,
    root: &Path,
    changes: &[BytesChange],
    label: &str,
) -> CoreResult<()> {
    let mut staged = Vec::new();
    for change in changes {
        change.check(root)?;
        staged.push(change.stage()?.into_temp_path());
    }
    for change in changes {
        if let Some(before) = &change.original {
            let rel = change
                .path
                .strip_prefix(root)
                .map_err(invalid)?
                .to_string_lossy()
                .replace('\\', "/");
            let encoding = match change.original_encoding {
                Some(encoding) => encoding,
                None => super::history::encoding::document_encoding(before, None)?,
            };
            project.save_local_history_encoded(root, &rel, before, encoding, Some(label))?;
        }
    }
    for (i, (change, temp)) in changes.iter().zip(staged).enumerate() {
        let result = change.check(root).and_then(|_| {
            if change.original.is_some() {
                temp.persist(&change.path).map_err(io)?;
            } else {
                temp.persist_noclobber(&change.path).map_err(io)?;
            }
            Ok(())
        });
        if let Err(error) = result {
            let mut problems = vec![error.to_string()];
            for prior in changes[..i].iter().rev() {
                if let Err(err) = prior.restore() {
                    problems.push(format!("{}: {err}", prior.path.display()))
                }
            }
            return Err(io(problems.join("\n")));
        }
    }
    Ok(())
}

/// Binary-safe staged commit for generated media assets (no text history).
pub(super) struct BinaryChange {
    pub path: PathBuf,
    pub original: Option<Vec<u8>>,
    pub next: Vec<u8>,
}

pub(super) fn commit_bytes(root: &Path, changes: &[BinaryChange]) -> CoreResult<()> {
    let mut staged = Vec::new();
    for BinaryChange {
        path,
        original,
        next,
    } in changes
    {
        if !path.starts_with(root)
            || path
                .parent()
                .is_none_or(|p| p.canonicalize().as_deref().ok() != Some(p))
            || path.is_symlink()
        {
            return Err(invalid("Invalid workspace path"));
        }
        let matches = match original {
            None => {
                matches!(path.symlink_metadata(), Err(err) if err.kind() == std::io::ErrorKind::NotFound)
            }
            Some(old) => {
                let meta = path.symlink_metadata().map_err(io)?;
                meta.is_file()
                    && !meta.permissions().readonly()
                    && fs::read(path).map_err(io)? == *old
            }
        };
        if !matches {
            return Err(invalid(format!(
                "File changed or not writable: {}",
                path.display()
            )));
        }
        let mut temp =
            NamedTempFile::new_in(path.parent().ok_or_else(|| invalid("Missing parent"))?)
                .map_err(io)?;
        temp.write_all(next).map_err(io)?;
        temp.as_file().sync_all().map_err(io)?;
        staged.push(temp.into_temp_path());
    }
    for (BinaryChange { path, original, .. }, temp) in changes.iter().zip(staged) {
        if original.is_some() {
            temp.persist(path).map_err(io)?;
        } else {
            temp.persist_noclobber(path).map_err(io)?;
        }
    }
    Ok(())
}
