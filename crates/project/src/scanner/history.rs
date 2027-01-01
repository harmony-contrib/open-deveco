//! Snapshot and restore only workspace-relative entries. Deletions are
//! grouped by operation rather than reconstructed from unrelated saves.
pub(crate) mod encoding;
pub(crate) mod review;
mod tracker;
pub(crate) use tracker::Tracker;

use super::{
    changes::{BytesChange, commit_bytes_with_history, invalid, io},
    entries, files,
};
use crate::ProjectManager;
use open_deveco_core::{
    CoreResult, FileEncoding,
    history::{Kind, Preview, Revision},
};
use std::{
    collections::BTreeSet,
    fs,
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

pub(crate) const MAX_BYTES: usize = 128 * 1024 * 1024;
const MAX_ENTRIES: usize = 50_000;

#[derive(Debug)]
pub(crate) struct Snapshot {
    pub path: String,
    pub kind: Kind,
    pub encoding: Option<open_deveco_core::FileEncoding>,
    pub bytes: Vec<u8>,
}

// Automatic collection and directory labels never include generated paths,
// local credential stores or editor-private working directories.
fn excluded(path: &Path) -> bool {
    path.iter().any(|part| {
        let name = part.to_string_lossy().to_ascii_lowercase();
        files::should_skip_entry(&name, true)
            || name.starts_with(".ode-")
            || name.starts_with(".env")
            || matches!(
                name.as_str(),
                ".ssh"
                    | ".npmrc"
                    | ".ohpmrc"
                    | "local.properties"
                    | "id_rsa"
                    | "id_ed25519"
                    | "credentials"
                    | "secrets"
                    | ".ds_store"
            )
            || matches!(
                name.rsplit_once('.').map(|p| p.1),
                Some(
                    "key"
                        | "p12"
                        | "pfx"
                        | "jks"
                        | "pem"
                        | "keystore"
                        | "p7b"
                        | "cer"
                        | "db"
                        | "sqlite"
                        | "sqlite3"
                )
            )
    })
}

fn snapshot(path: &Path, rel: &Path, remaining: usize) -> CoreResult<Snapshot> {
    let meta = path.symlink_metadata().map_err(io)?;
    let name = entries::relative(rel)?;
    if meta.is_dir() {
        return Ok(Snapshot {
            path: name,
            kind: Kind::Directory,
            encoding: None,
            bytes: vec![],
        });
    }
    if !meta.is_file() || meta.len() > remaining as u64 {
        return Err(invalid(format!("Cannot archive project entry: {name}")));
    }
    let mut bytes = Vec::new();
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    options
        .open(path)
        .map_err(io)?
        .take(remaining as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(io)?;
    if bytes.len() != meta.len() as usize {
        return Err(invalid(format!("File changed during backup: {name}")));
    }
    let detected = if bytes.len() <= 4 * 1024 * 1024 {
        encoding::detect_encoding(&bytes, None)
    } else {
        None
    };
    let (kind, encoding) = match detected {
        Some(encoding) => (Kind::Text, Some(encoding)),
        None => (Kind::Binary, None),
    };
    Ok(Snapshot {
        path: name,
        kind,
        encoding,
        bytes,
    })
}

fn collect(mut pending: Vec<(PathBuf, PathBuf)>, deleting: bool) -> CoreResult<Vec<Snapshot>> {
    let mut result = vec![];
    let mut remaining = MAX_BYTES;
    while let Some((physical, relative)) = pending.pop() {
        if !deleting && (excluded(&relative) || physical.is_symlink()) {
            continue;
        }
        if result.len() >= MAX_ENTRIES {
            return Err(invalid("Too many entries in this history change"));
        }
        let record = snapshot(&physical, &relative, remaining)?;
        remaining -= record.bytes.len();
        if record.kind == Kind::Directory {
            for child in fs::read_dir(&physical).map_err(io)? {
                let child = child.map_err(io)?;
                pending.push((child.path(), relative.join(child.file_name())));
            }
        }
        if !relative.as_os_str().is_empty() {
            result.push(record);
        }
    }
    Ok(result)
}

pub(crate) fn delete(project: &ProjectManager, root: &Path, paths: &[PathBuf]) -> CoreResult<()> {
    entries::delete_with_history(root, paths, |base, pairs| {
        let pending = pairs
            .iter()
            .map(|(original, staged)| {
                Ok((
                    staged.clone(),
                    original.strip_prefix(base).map_err(invalid)?.to_path_buf(),
                ))
            })
            .collect::<CoreResult<Vec<_>>>()?;
        let batch = collect(pending, true)?;
        for entry in &batch {
            entries::resolve(base, Path::new(&entry.path))?;
        }
        project.db.record_history(base, &batch, None, true)?;
        project
            .history
            .forget(pairs.iter().map(|p| p.0.clone()).collect());
        Ok(())
    })
}

pub(crate) fn label(
    project: &ProjectManager,
    root: &Path,
    path: &str,
    label: &str,
) -> CoreResult<()> {
    let root = entries::directory(root)?;
    let dir = if path.is_empty() {
        root.clone()
    } else {
        entries::resolve(&root, Path::new(path))?
    };
    if label.trim().is_empty() {
        return Err(invalid("Enter a label name"));
    }
    let batch = collect(vec![(dir, path.into())], false)?;
    if batch.is_empty() {
        return Err(invalid("No project entries to label"));
    }
    project
        .db
        .record_history(&root, &batch, Some(label.trim()), false)
}

pub(crate) fn preview(project: &ProjectManager, root: &Path, id: i64) -> CoreResult<Preview> {
    let root = entries::directory(root)?;
    let (mut revision, body) = project.db.history_bodies(&root, &[id])?.remove(0);
    let target = entries::resolve(&root, Path::new(&revision.path))?;
    let exists = target.try_exists().map_err(io)?;
    let (text, current) = if revision.kind == Kind::Text {
        let revision_encoding = revision
            .encoding
            .or_else(|| encoding::detect_encoding(&body, Some(FileEncoding::Utf8)));
        if let Some(encoding) = revision_encoding {
            revision.encoding = Some(encoding);
        }
        let current = if exists {
            let current_bytes = fs::read(&target).map_err(io)?;
            let current_encoding = encoding::detect_encoding(&current_bytes, revision_encoding)
                .ok_or_else(|| invalid(format!("Not a text document: {}", revision.path)))?;
            Some(encoding::decode_text(
                &current_bytes,
                Some(current_encoding),
            ))
        } else {
            None
        };
        (
            Some(encoding::decode_text(&body, revision_encoding)),
            current,
        )
    } else {
        (None, None)
    };
    Ok(Preview {
        revision,
        text,
        current,
        exists,
    })
}

pub(crate) fn restore(
    project: &ProjectManager,
    root: &Path,
    ids: &[i64],
    expected: Option<&str>,
) -> CoreResult<Vec<PathBuf>> {
    let root = entries::directory(root)?;
    if ids.is_empty() || ids.len() > MAX_ENTRIES {
        return Err(invalid("Invalid history selection"));
    }
    let mut records = project.db.history_bodies(&root, ids)?;
    if let Some(current) = expected {
        if records.len() != 1 || records[0].0.kind != Kind::Text {
            return Err(invalid("Only a single text file can be reverted"));
        }
        let (entry, bytes) = records.remove(0);
        let target = entries::resolve(&root, Path::new(&entry.path))?;
        let revision_encoding = entry
            .encoding
            .or_else(|| encoding::detect_encoding(&bytes, Some(FileEncoding::Utf8)));
        let current_bytes = fs::read(&target).map_err(io)?;
        let current_encoding = encoding::detect_encoding(&current_bytes, revision_encoding)
            .ok_or_else(|| invalid(format!("Not a text document: {}", entry.path)))?;
        if encoding::decode_text(&current_bytes, Some(current_encoding)) != current {
            return Err(invalid(format!(
                "File changed or not writable: {}",
                target.display()
            )));
        }
        let change = BytesChange {
            path: target.clone(),
            original: Some(current_bytes),
            next: bytes,
            original_encoding: Some(current_encoding),
        };
        commit_bytes_with_history(project, &root, &[change], "Before restoring local history")?;
        return Ok(vec![target]);
    }
    publish_missing(&root, &records, || Ok(()))
}

/// Stage missing entries and roll them back if the final guarded update
/// to existing documents fails.
fn publish_missing(
    root: &Path,
    records: &[(Revision, Vec<u8>)],
    finish: impl FnOnce() -> CoreResult<()>,
) -> CoreResult<Vec<PathBuf>> {
    // Preflight all destinations before creating even the first directory.
    let mut dirs = BTreeSet::new();
    let mut targets = vec![];
    for (item, _) in records {
        let path = entries::resolve(root, Path::new(&item.path))?;
        if path.try_exists().map_err(io)? {
            return Err(invalid(format!("Target already exists: {}", item.path)));
        }
        for parent in path.ancestors().skip(1) {
            if parent == root {
                break;
            }
            match parent.symlink_metadata() {
                Ok(meta) if meta.is_dir() => break,
                Ok(_) => {
                    return Err(invalid(format!(
                        "Expected a directory: {}",
                        parent.display()
                    )));
                }
                Err(e) if e.kind() == ErrorKind::NotFound => {
                    dirs.insert(parent.to_owned());
                }
                Err(e) => return Err(io(e)),
            }
        }
        if item.kind == Kind::Directory {
            dirs.insert(path.clone());
        }
        targets.push(path);
    }

    let mut created = Vec::new();
    let mut written = Vec::new();
    let publish = || -> CoreResult<()> {
        for dir in dirs {
            entries::resolve(root, dir.strip_prefix(root).map_err(invalid)?)?;
            fs::create_dir(&dir).map_err(io)?;
            created.push(dir);
        }
        for (i, (item, bytes)) in records.iter().enumerate() {
            if item.kind == Kind::Directory {
                continue;
            }
            let path = entries::resolve(root, Path::new(&item.path))?;
            let mut temp =
                NamedTempFile::new_in(path.parent().ok_or_else(|| invalid("Missing parent"))?)
                    .map_err(io)?;
            temp.write_all(bytes).map_err(io)?;
            temp.as_file().sync_all().map_err(io)?;
            temp.persist_noclobber(&path).map_err(io)?;
            written.push(i);
        }
        finish()
    };
    if let Err(e) = publish() {
        let mut errors = vec![e.to_string()];
        for i in written.into_iter().rev() {
            let (item, bytes) = &records[i];
            let path = &targets[i];
            // Do not delete files changed by another writer during rollback.
            if entries::resolve(root, Path::new(&item.path)).is_ok()
                && fs::read(path).as_ref().is_ok_and(|actual| actual == bytes)
            {
                if let Err(err) = fs::remove_file(path) {
                    errors.push(err.to_string());
                }
            } else {
                errors.push(format!("Could not roll back {}", item.path));
            }
        }
        for dir in created.into_iter().rev() {
            if let Err(err) = fs::remove_dir(&dir) {
                errors.push(err.to_string());
            }
        }
        return Err(io(errors.join("\n")));
    }
    Ok(targets)
}

#[cfg(test)]
mod tests;
