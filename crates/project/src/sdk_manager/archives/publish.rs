//! Replacement is a single rename for new targets and a directory exchange
//! on filesystems that support it. The portable fallback keeps the previous
//! tree in the staging directory until the whole batch has committed.
use super::*;

fn exists(path: &Path) -> CoreResult<bool> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() && !m.is_symlink() => Ok(true),
        Ok(_) => Err(invalid(format!(
            "Not a regular SDK directory: {}",
            path.display()
        ))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(io_error(e)),
    }
}

pub(super) fn directory(path: &Path) -> CoreResult<()> {
    if !exists(path)? {
        fs::create_dir(path).map_err(io_error)?;
    }
    Ok(())
}

#[cfg(any(
    target_os = "macos",
    all(target_os = "linux", any(target_env = "gnu", target_env = "musl"))
))]
fn exchange(first: &Path, second: &Path) -> CoreResult<bool> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let path = |p: &Path| {
        CString::new(p.as_os_str().as_bytes()).map_err(|_| invalid("Invalid SDK directory"))
    };
    let a = path(first)?;
    let b = path(second)?;
    // SAFETY: both C strings are NUL-terminated, owned here, and remain alive
    // for the synchronous syscall. No pointer is retained.
    let result = unsafe {
        #[cfg(target_os = "macos")]
        {
            libc::renamex_np(a.as_ptr(), b.as_ptr(), libc::RENAME_SWAP)
        }
        #[cfg(target_os = "linux")]
        {
            libc::renameat2(
                libc::AT_FDCWD,
                a.as_ptr(),
                libc::AT_FDCWD,
                b.as_ptr(),
                libc::RENAME_EXCHANGE,
            )
        }
    };
    if result == 0 {
        return Ok(true);
    }
    let error = std::io::Error::last_os_error();
    if error.raw_os_error().is_some_and(|code| {
        [libc::ENOSYS, libc::EINVAL, libc::EOPNOTSUPP, libc::ENOTSUP].contains(&code)
    }) {
        Ok(false)
    } else {
        Err(io_error(error))
    }
}

#[cfg(not(any(
    target_os = "macos",
    all(target_os = "linux", any(target_env = "gnu", target_env = "musl"))
)))]
fn exchange(_: &Path, _: &Path) -> CoreResult<bool> {
    Ok(false)
}

struct Replacement {
    dest: PathBuf,
    old: Option<PathBuf>,
    published: bool,
}

pub(super) fn commit(
    scratch: tempfile::TempDir,
    trees: Vec<(PathBuf, PathBuf)>,
    cancel: &Cancel<'_>,
) -> CoreResult<()> {
    let mut log = Vec::new();
    let mut parents = Vec::new();
    let result = (|| {
        for (i, (source, dest)) in trees.into_iter().enumerate() {
            check(cancel)?;
            let parent = dest.parent().ok_or_else(|| invalid("Invalid SDK target"))?;
            if !exists(parent)? {
                fs::create_dir(parent).map_err(io_error)?;
                parents.push(parent.to_owned());
            }
            let mut old = None;
            if exists(&dest)? {
                if exchange(&source, &dest)? {
                    log.push(Replacement {
                        dest,
                        old: Some(source),
                        published: true,
                    });
                    continue;
                }
                let backup = scratch.path().join(format!("previous-{i}"));
                fs::rename(&dest, &backup).map_err(io_error)?;
                old = Some(backup);
            }
            let mut record = Replacement {
                dest,
                old,
                published: false,
            };
            let installed = fs::rename(source, &record.dest);
            record.published = installed.is_ok();
            log.push(record);
            installed.map_err(io_error)?;
        }
        check(cancel)
    })();
    if let Err(error) = result {
        let mut failures = Vec::new();
        for (i, record) in log.into_iter().rev().enumerate() {
            if record.published
                && let Err(e) =
                    fs::rename(&record.dest, scratch.path().join(format!("discard-{i}")))
            {
                failures.push(e.to_string());
                continue;
            }
            if let Some(old) = record.old
                && let Err(e) = fs::rename(old, &record.dest)
            {
                failures.push(e.to_string());
            }
        }
        for parent in parents {
            if let Err(e) = fs::remove_dir(parent) {
                failures.push(e.to_string());
            }
        }
        if !failures.is_empty() {
            let path = scratch.keep();
            return Err(CoreError::Internal(format!(
                "{error}; restore failed: {}; backup retained in {}",
                failures.join(", "),
                path.display()
            )));
        }
        return Err(error);
    }
    Ok(())
}
