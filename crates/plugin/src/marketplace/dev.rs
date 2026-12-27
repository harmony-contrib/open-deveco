//! Local development extension mounting (`Install Dev Extension`) with explicit Wasm build runner.
use std::fs;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use crate::PluginHost;
use crate::package::{Package, check_resource, read_bounded};

pub(super) const DEV_BUILD_TIMEOUT: Duration = Duration::from_secs(120);
const MAX_STDERR_BYTES: u64 = 64 * 1024;

/// Install a local unpacked extension directory without copying over or mutating user sources.
/// Keeps `record.market = None` and `record.source` pointing to the developer's folder so
/// `dev_watch` and `reload()` reflect live edits automatically.
pub(super) fn install_local_dev(
    host: &PluginHost,
    dir: &Path,
    build_wasm: bool,
    cancel: Option<&AtomicBool>,
) -> Result<(), String> {
    if dir.as_os_str().is_empty() {
        return Err("Choose a local extension folder".into());
    }
    let dir = dir
        .canonicalize()
        .map_err(|err| format!("Dev extension folder error: {err}"))?;
    if !dir.is_dir() {
        return Err("Dev extension path is not a directory".into());
    }
    if build_wasm {
        maybe_build_rust_wasm(&dir, DEV_BUILD_TIMEOUT, cancel)?;
    }
    let import = host.sources.local(&dir)?;
    let id = import.package.manifest.id.clone();

    host.update(|state| {
        if state.builtins.contains_key(&id) {
            return Err("Cannot shadow a built-in extension".into());
        }
        if let Some(old) = state.index.records.get(&id)
            && old.market.is_some()
        {
            return Err(
                "Uninstall the marketplace version before mounting a local dev extension".into(),
            );
        }
        let replace = state.entries.contains_key(&id).then_some(id.as_str());
        host.import(state, import, replace)?;
        Ok(())
    })
}

fn maybe_build_rust_wasm(
    dir: &Path,
    timeout: Duration,
    cancel: Option<&AtomicBool>,
) -> Result<(), String> {
    let manifest_path = check_resource(dir, "extension.toml")?;
    let raw = read_bounded(&manifest_path, 512 * 1024)?;
    let table: toml::map::Map<String, toml::Value> =
        toml::from_slice(&raw).map_err(|err| format!("extension.toml: {err}"))?;
    let has_lib = table.get("lib").and_then(toml::Value::as_table).is_some();
    if !has_lib || fs::symlink_metadata(dir.join("extension.wasm")).is_ok() {
        return Ok(());
    }
    if fs::symlink_metadata(dir.join("Cargo.toml")).is_err() {
        return Ok(());
    }
    if let Ok(pkg) = Package::read(dir)
        && pkg.manifest.component.is_some()
    {
        return Ok(());
    }
    let mut cmd = Command::new("cargo");
    cmd.args(["build", "--target", "wasm32-wasip2", "--release"])
        .current_dir(dir);
    run_bounded_command(&mut cmd, timeout, cancel)
}

fn run_bounded_command(
    cmd: &mut Command,
    timeout: Duration,
    cancel: Option<&AtomicBool>,
) -> Result<(), String> {
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| format!("Failed to launch dev extension build: {err}"))?;

    let stderr_handle = child.stderr.take().map(|pipe| {
        thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = pipe.take(MAX_STDERR_BYTES).read_to_end(&mut buf);
            String::from_utf8_lossy(&buf).into_owned()
        })
    });

    let deadline = Instant::now() + timeout;
    loop {
        if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            let _ = child.kill();
            let _ = child.wait();
            if let Some(h) = stderr_handle {
                let _ = h.join();
            }
            return Err("Dev extension build cancelled".into());
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                let stderr = stderr_handle
                    .and_then(|h| h.join().ok())
                    .unwrap_or_default();
                if status.success() {
                    return Ok(());
                }
                let tail = stderr
                    .lines()
                    .rev()
                    .take(8)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect::<Vec<_>>()
                    .join("\n");
                return Err(format!(
                    "Failed building wasm32-wasip2 extension component:\n{tail}"
                ));
            }
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    if let Some(h) = stderr_handle {
                        let _ = h.join();
                    }
                    return Err("Dev extension build timed out".into());
                }
                thread::sleep(Duration::from_millis(25));
            }
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                if let Some(h) = stderr_handle {
                    let _ = h.join();
                }
                return Err(format!("Dev extension build monitor error: {err}"));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_runner_enforces_cancellation_and_timeout() {
        let cancel = AtomicBool::new(true);
        #[cfg(unix)]
        let mut cmd = {
            let mut c = Command::new("sleep");
            c.arg("5");
            c
        };
        #[cfg(windows)]
        let mut cmd = {
            let mut c = Command::new("cmd");
            c.args(["/C", "timeout /T 5 >nul"]);
            c
        };
        let err = run_bounded_command(&mut cmd, Duration::from_secs(5), Some(&cancel)).unwrap_err();
        assert!(err.contains("cancelled"));

        #[cfg(unix)]
        let mut slow_cmd = {
            let mut c = Command::new("sleep");
            c.arg("5");
            c
        };
        #[cfg(windows)]
        let mut slow_cmd = {
            let mut c = Command::new("cmd");
            c.args(["/C", "timeout /T 5 >nul"]);
            c
        };
        let timeout_err =
            run_bounded_command(&mut slow_cmd, Duration::from_millis(60), None).unwrap_err();
        assert!(timeout_err.contains("timed out"));
    }
}
