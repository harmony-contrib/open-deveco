//! Capture a private macOS memory graph, separate from diagnostic ZIPs.
use super::Maintenance;
use open_deveco_core::{CoreError, CoreResult, MemorySnapshot};
use std::{
    ffi::OsString,
    fs,
    io::{Read, Seek},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

pub(super) const LEAKS: &str = "/usr/bin/leaks";

impl MemorySnapshot for Maintenance {
    fn capture(&self, cancel: &AtomicBool) -> CoreResult<Option<PathBuf>> {
        capture(&self.dir, cancel, |output| {
            let mut target = OsString::from("--outputGraph=");
            target.push(output);
            let mut command = Command::new(LEAKS);
            command
                .args(["--quiet", "--noContent"])
                .arg(target)
                .arg(std::process::id().to_string());
            command
        })
    }
}

fn failed(error: impl std::fmt::Display) -> CoreError {
    CoreError::ProcessFailed(format!("leaks: {error}"))
}

fn capture(
    root: &Path,
    cancel: &AtomicBool,
    command: impl FnOnce(&Path) -> Command,
) -> CoreResult<Option<PathBuf>> {
    if cancel.load(Ordering::Acquire) {
        return Ok(None);
    }
    let dir = tempfile::Builder::new()
        .prefix("ide-snapshot-")
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(root)
        .map_err(failed)?;
    let output = dir.path().join("Open-DevEco.memgraph");
    // Keep stderr private and avoid blocking the child on a full pipe.
    let mut errors = tempfile::tempfile_in(dir.path()).map_err(failed)?;
    let mut child = command(&output)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(errors.try_clone().map_err(failed)?)
        .spawn()
        .map_err(failed)?;
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None)
                if !cancel.load(Ordering::Acquire)
                    && started.elapsed() < Duration::from_secs(120) =>
            {
                std::thread::sleep(Duration::from_millis(50));
            }
            result => {
                let killed = child.kill();
                let waited = child.wait();
                killed.map_err(failed)?;
                waited.map_err(failed)?;
                result.map_err(failed)?;
                return if cancel.load(Ordering::Acquire) {
                    Ok(None)
                } else {
                    Err(failed("timeout (120s)"))
                };
            }
        }
    };
    if cancel.load(Ordering::Acquire) {
        return Ok(None);
    }
    // leaks(1) reports 1 if it found leaks while producing a valid graph.
    if !matches!(status.code(), Some(0 | 1)) {
        errors.rewind().map_err(failed)?;
        let mut detail = Vec::new();
        errors.take(2048).read_to_end(&mut detail).map_err(failed)?;
        return Err(failed(format!(
            "{status} {}",
            String::from_utf8_lossy(&detail).trim()
        )));
    }
    let metadata = fs::symlink_metadata(&output).map_err(failed)?;
    if !metadata.is_file() || metadata.len() == 0 {
        return Err(failed("empty or invalid .memgraph"));
    }
    fs::set_permissions(&output, fs::Permissions::from_mode(0o600)).map_err(failed)?;
    let _ = dir.keep();
    Ok(Some(output))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancelled_or_invalid_captures_leave_no_files() {
        let dir = tempfile::tempdir().unwrap();
        let cancelled = AtomicBool::new(true);
        assert_eq!(
            capture(dir.path(), &cancelled, |_| panic!("started")).unwrap(),
            None
        );
        cancelled.store(false, Ordering::Release);
        let result = capture(dir.path(), &cancelled, |output| {
            let mut cmd = Command::new("/usr/bin/touch");
            cmd.arg(output);
            cmd
        });
        assert!(result.unwrap_err().to_string().contains("empty"));
        let result = capture(dir.path(), &cancelled, |_| {
            cancelled.store(true, Ordering::Release);
            let mut cmd = Command::new("/bin/sleep");
            cmd.arg("10");
            cmd
        });
        assert_eq!(result.unwrap(), None);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn only_finished_private_graphs_survive() {
        let dir = tempfile::tempdir().unwrap();
        let output = capture(dir.path(), &AtomicBool::new(false), |path| {
            let mut cmd = Command::new("/bin/sh");
            cmd.args(["-c", r#"printf graph > "$1"; exit 1"#, "test"])
                .arg(path);
            cmd
        })
        .unwrap()
        .unwrap();
        assert_eq!(fs::read(&output).unwrap(), b"graph");
        assert_eq!(
            fs::metadata(&output).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(
            fs::metadata(output.parent().unwrap())
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
    }
}
