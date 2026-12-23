//! Publish reviewed bytes with no-clobber creation and reverse-order rollback.
use super::{CoreResult, canonicalize_clean, check_cancel, invalid, io};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{Mutex, atomic::AtomicBool},
};
use tempfile::NamedTempFile;

pub(crate) static WRITER: Mutex<()> = Mutex::new(());

pub(crate) struct Edit {
    pub path: PathBuf,
    pub old: Option<Vec<u8>>,
    pub next: Option<Vec<u8>>,
}

pub(crate) fn read(root: &Path, path: &Path) -> CoreResult<Option<Vec<u8>>> {
    let suffix = path
        .strip_prefix(root)
        .map_err(|_| invalid("Path outside transfer root"))?;
    let mut current = root.to_owned();
    for part in suffix.components() {
        let std::path::Component::Normal(name) = part else {
            return Err(invalid("Invalid project path"));
        };
        current.push(name);
        match current.symlink_metadata() {
            Ok(m) if m.is_symlink() => {
                return Err(invalid(format!("Symbolic link: {}", current.display())));
            }
            Ok(m) if current == path => {
                if !m.is_file() || m.len() > 128 << 20 {
                    return Err(invalid(format!(
                        "Expected a regular file: {}",
                        current.display()
                    )));
                }
                return fs::read(path).map(Some).map_err(io);
            }
            Ok(m) if m.is_dir() => (),
            Ok(_) => return Err(invalid("Expected directory")),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(io(e)),
        }
    }
    Err(invalid("Expected file below transfer root"))
}

fn ensure_directory(root: &Path, parent: &Path, created: &mut Vec<PathBuf>) -> CoreResult<()> {
    let mut dir = root.to_owned();
    for part in parent.strip_prefix(root).map_err(invalid)? {
        if part == ".." || part == "." {
            return Err(invalid("Invalid directory"));
        }
        dir.push(part);
        if !dir.try_exists().map_err(io)? {
            fs::create_dir(&dir).map_err(io)?;
            created.push(dir.clone());
        }
        if !dir.symlink_metadata().map_err(io)?.is_dir() {
            return Err(invalid("Destination folder changed"));
        }
    }
    Ok(())
}
fn publish(
    root: &Path,
    path: &Path,
    before: Option<&[u8]>,
    after: Option<&[u8]>,
    created: &mut Vec<PathBuf>,
) -> CoreResult<()> {
    if read(root, path)?.as_deref() != before {
        return Err(invalid(format!(
            "Changed during transfer: {}",
            path.display()
        )));
    }
    let Some(bytes) = after else {
        return fs::remove_file(path).map_err(io);
    };
    let parent = path
        .parent()
        .ok_or_else(|| invalid("No destination folder"))?;
    ensure_directory(root, parent, created)?;
    let mut file = NamedTempFile::new_in(parent).map_err(io)?;
    file.write_all(bytes).map_err(io)?;
    if before.is_some() {
        let perm = path.metadata().map_err(io)?.permissions();
        file.as_file().set_permissions(perm).map_err(io)?;
        if read(root, path)?.as_deref() != before {
            return Err(invalid("Destination changed"));
        }
        file.persist(path).map_err(|e| io(e.error))?;
    } else {
        file.persist_noclobber(path).map_err(|e| io(e.error))?;
    }
    Ok(())
}

fn move_output(
    root: &Path,
    source: &Path,
    destination: &Path,
    created: &mut Vec<PathBuf>,
) -> CoreResult<()> {
    if !source.symlink_metadata().map_err(io)?.is_dir()
        || canonicalize_clean(source).map_err(io)? != source
        || !source.starts_with(root)
    {
        return Err(invalid("Build directory changed during migration"));
    }
    let parent = destination
        .parent()
        .ok_or_else(|| invalid("Invalid backup directory"))?;
    ensure_directory(root, parent, created)?;
    if destination.symlink_metadata().is_ok() {
        return Err(invalid("Build directory destination already exists"));
    }
    fs::rename(source, destination).map_err(io)
}

pub(crate) fn commit(
    root: &Path,
    edits: &[Edit],
    outputs: &[(PathBuf, PathBuf)],
    empty_dirs: &[PathBuf],
    cancel: &AtomicBool,
) -> CoreResult<()> {
    let mut created = Vec::new();
    for n in 0..edits.len() + outputs.len() + empty_dirs.len() {
        let result = check_cancel(cancel).and_then(|_| {
            if let Some(e) = edits.get(n) {
                publish(
                    root,
                    &e.path,
                    e.old.as_deref(),
                    e.next.as_deref(),
                    &mut created,
                )
            } else if let Some((source, destination)) = outputs.get(n - edits.len()) {
                move_output(root, source, destination, &mut created)
            } else {
                ensure_directory(
                    root,
                    &empty_dirs[n - edits.len() - outputs.len()],
                    &mut created,
                )
            }
        });
        if let Err(err) = result {
            let mut errors = Vec::new();
            for (original, backup) in outputs[..n.saturating_sub(edits.len()).min(outputs.len())]
                .iter()
                .rev()
            {
                if let Err(e) = move_output(root, backup, original, &mut Vec::new()) {
                    errors.push(format!("{}: {e}", original.display()));
                }
            }
            let n = n.min(edits.len());
            for done in edits[..n].iter().rev() {
                if let Err(e) = publish(
                    root,
                    &done.path,
                    done.next.as_deref(),
                    done.old.as_deref(),
                    &mut Vec::new(),
                ) {
                    errors.push(format!("{}: {e}", done.path.display()));
                }
            }
            for dir in created.iter().rev() {
                if let Err(e) = fs::remove_dir(dir) {
                    errors.push(format!("{}: {e}", dir.display()));
                }
            }
            if !errors.is_empty() {
                return Err(io(format!("{err}. Rollback: {}", errors.join(", "))));
            }
            return Err(err);
        }
    }
    Ok(())
}
