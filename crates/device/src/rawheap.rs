//! Read-only ArkVM OOM collection. The device directory also contains RSS,
//! PSS, JSVM and ArkWeb reports that must not be imported as ArkVM OOMs.
use crate::{debug, files, hdc};
use open_deveco_core::{CoreError, CoreResult, ToolchainSettings};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

const ROOT: &str = "/data/log/reliability/resource_leak/memory_leak";
const MAX_BYTES: u64 = 1024 * 1024 * 1024;

fn failed(e: impl ToString) -> CoreError {
    CoreError::ProcessFailed(e.to_string())
}

// HiView LogFileNameConverter JS_HEAP names contain two numeric fields
// before the fixed-width timestamp. RSS_JSHEAP names contain only one.
fn time(name: &str, bundle: &str) -> Option<u64> {
    let mut parts = name
        .strip_prefix("memleak-js-")?
        .strip_prefix(bundle)?
        .strip_prefix('-')?
        .strip_suffix(".rawheap")?
        .split('-');
    for _ in 0..2 {
        let field = parts.next()?;
        if field.is_empty() || !field.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
    }
    let stamp = parts.next()?;
    if parts.next().is_some() || stamp.len() != 14 || !stamp.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    stamp.parse().ok()
}

pub(super) fn pull(
    tc: &ToolchainSettings,
    device: &str,
    bundle: &str,
    local: &Path,
    cancel: &AtomicBool,
) -> CoreResult<()> {
    debug::device(device)?;
    pull_with(bundle, local, cancel, |args, timeout| {
        hdc::run_cancellable(tc, device, args, cancel, timeout)
    })
}

fn pull_with(
    bundle: &str,
    local: &Path,
    cancel: &AtomicBool,
    mut run: impl FnMut(&[&str], Duration) -> CoreResult<String>,
) -> CoreResult<()> {
    hdc::validate_bundle(bundle)?;
    if bundle.split('.').any(str::is_empty) {
        return Err(CoreError::InvalidInput("Invalid bundle name".into()));
    }
    let parent = local
        .parent()
        .filter(|_| {
            local.is_absolute()
                && local
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("rawheap"))
        })
        .ok_or_else(|| CoreError::InvalidInput("Expected an absolute .rawheap path".into()))?;
    match local.symlink_metadata() {
        Ok(_) => return Err(failed("Snapshot destination already exists")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(failed(e)),
    }
    let check = || {
        if cancel.load(Ordering::Relaxed) {
            Err(failed("Snapshot transfer cancelled"))
        } else {
            Ok(())
        }
    };
    check()?;
    // Some HDC versions report transport success for a failed shell command.
    let script = format!("ls -la {ROOT} && echo __ode_success");
    let listing = run(&["shell", &script], Duration::from_secs(15))?;
    check()?;
    let entries = listing
        .trim_end()
        .strip_suffix("__ode_success")
        .ok_or_else(|| {
            failed(format!(
                "Cannot list ArkVM OOM snapshots: {}",
                listing.trim()
            ))
        })?;
    let (_, file) = files::parse_listing(ROOT, entries)?
        .into_iter()
        .filter(|file| file.permissions.starts_with('-'))
        .filter_map(|file| Some((time(&file.name, bundle)?, file)))
        .max_by_key(|(timestamp, _)| *timestamp)
        .ok_or_else(|| failed(format!("No ArkVM OOM snapshot for {bundle}")))?;
    if !(1..=MAX_BYTES).contains(&file.size) {
        return Err(failed("ArkVM OOM snapshot is empty or exceeds 1 GiB"));
    }

    // Only publish a complete regular file. Staging on the same filesystem
    // makes the hard link atomic and prevents racing destination creation.
    let dir = tempfile::tempdir_in(parent).map_err(failed)?;
    let staged = dir.path().join("download");
    let path = staged
        .to_str()
        .filter(|s| !s.contains(char::is_control))
        .ok_or_else(|| CoreError::InvalidInput("Invalid snapshot path".into()))?;
    run(
        &["file", "recv", &file.path, path],
        Duration::from_secs(300),
    )?;
    check()?;
    let metadata = staged.symlink_metadata().map_err(failed)?;
    if !metadata.is_file() || metadata.len() != file.size {
        return Err(failed("Incomplete ArkVM OOM snapshot transfer"));
    }
    std::fs::hard_link(staged, local).map_err(failed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const BUNDLE: &str = "com.example.app";
    const LATEST: &str = "memleak-js-com.example.app-3-9-20260102131415.rawheap";

    fn listing() -> String {
        format!("-rw------- 1 root root 4 2026-01-01 00:00 memleak-js-com.example.app-99-1-20250101111111.rawheap
-rw------- 1 root root 4 2026-01-02 13:14 {LATEST}
-rw------- 1 root root 4 2026-01-03 00:00 memleak-js-com.example.app.extra-2-9-20260103131415.rawheap
-rw------- 1 root root 4 2026-01-03 00:00 memleak-js-com.example.app-7-20260103131415.rawheap
lrwxrwxrwx 1 root root 4 2026-01-04 00:00 memleak-js-com.example.app-7-9-20260104131415.rawheap -> /elsewhere
__ode_success\r\n")
    }

    #[test]
    fn latest_exact_oom_is_received_without_writing_to_device() {
        let dir = tempfile::tempdir().unwrap();
        let local = dir.path().join("latest.rawheap");
        let mut calls = 0;
        pull_with(BUNDLE, &local, &AtomicBool::new(false), |args, _| {
            calls += 1;
            match args {
                ["shell", script] => {
                    assert_eq!(*script, format!("ls -la {ROOT} && echo __ode_success"));
                    Ok(listing())
                }
                ["file", "recv", remote, path] => {
                    assert_eq!(*remote, format!("{ROOT}/{LATEST}"));
                    fs::write(path, b"data").unwrap();
                    Ok(String::new())
                }
                _ => panic!("unexpected command: {args:?}"),
            }
        })
        .unwrap();
        assert_eq!(calls, 2);
        assert_eq!(fs::read(&local).unwrap(), b"data");
        assert_eq!(dir.path().read_dir().unwrap().count(), 1);
        assert!(
            pull_with(
                BUNDLE,
                &local,
                &AtomicBool::new(false),
                |_, _| unreachable!()
            )
            .is_err()
        );
    }

    #[test]
    fn failed_cancelled_or_racing_transfers_leave_no_partial_snapshot() {
        for mode in ["short", "cancel", "exists", "missing", "denied", "large"] {
            let dir = tempfile::tempdir().unwrap();
            let local = dir.path().join("latest.rawheap");
            let cancel = AtomicBool::new(false);
            let result = pull_with(BUNDLE, &local, &cancel, |args, _| {
                if args[0] == "shell" {
                    return Ok(match mode {
                        "missing" => listing().replace(BUNDLE, "com.other.app"),
                        "denied" => "Permission denied".into(),
                        "large" => listing().replace("root 4 ", "root 1073741825 "),
                        _ => listing(),
                    });
                }
                fs::write(args[3], b"data").unwrap();
                match mode {
                    "short" => fs::write(args[3], b"x").unwrap(),
                    "cancel" => cancel.store(true, Ordering::Relaxed),
                    "exists" => fs::write(&local, b"mine").unwrap(),
                    _ => panic!("should not transfer"),
                }
                Ok(String::new())
            });
            assert!(result.is_err());
            if mode == "exists" {
                assert_eq!(fs::read(local).unwrap(), b"mine");
            } else {
                assert_eq!(dir.path().read_dir().unwrap().count(), 0);
            }
        }
    }

    #[test]
    fn rejects_unsafe_names_and_pre_cancelled_requests() {
        let dir = tempfile::tempdir().unwrap();
        let local = dir.path().join("latest.rawheap");
        for name in ["", "../file", "--bad", "sh; rm"] {
            assert!(
                pull_with(name, &local, &AtomicBool::new(false), |_, _| unreachable!()).is_err()
            );
        }
        assert!(
            pull_with(
                BUNDLE,
                &local,
                &AtomicBool::new(true),
                |_, _| unreachable!()
            )
            .is_err()
        );
        assert!(
            time(
                "memleak-js-com.example.app-1-2-20260101120000;.rawheap",
                BUNDLE
            )
            .is_none()
        );
    }
}
