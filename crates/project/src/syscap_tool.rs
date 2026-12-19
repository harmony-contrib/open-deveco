//! A workspace SDK owns the binary PCID and RPCID codecs.
use open_deveco_core::{CoreError, CoreResult};
use std::{
    io::{Read, Seek},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
fn failed(e: impl std::fmt::Display) -> CoreError {
    CoreError::ProcessFailed(format!("syscap_tool: {e}"))
}
pub(crate) fn execute(
    tool: &Path,
    kind: &str,
    mode: &str,
    input: &Path,
    output: &Path,
    cancel: &AtomicBool,
) -> CoreResult<()> {
    if cancel.load(Ordering::Acquire) {
        return Err(failed("cancelled"));
    }
    let mut log = tempfile::tempfile().map_err(failed)?;
    let mut child = Command::new(tool)
        .args([kind, mode, "-i"])
        .arg(input)
        .arg("-o")
        .arg(output)
        .current_dir(output)
        .stdin(Stdio::null())
        .stdout(log.try_clone().map_err(failed)?)
        .stderr(log.try_clone().map_err(failed)?)
        .spawn()
        .map_err(failed)?;
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait().map_err(failed)? {
            if status.success() {
                return Ok(());
            }
            log.rewind().map_err(failed)?;
            let mut bytes = Vec::new();
            log.take(4096).read_to_end(&mut bytes).map_err(failed)?;
            return Err(failed(format!(
                "{status} {}",
                String::from_utf8_lossy(&bytes).trim()
            )));
        }
        let cancelled = cancel.load(Ordering::Acquire);
        if cancelled || start.elapsed() >= Duration::from_secs(10) {
            if let Err(err) = child.kill() {
                log::warn!("Stopping syscap_tool: {err}")
            }
            child.wait().map_err(failed)?;
            return Err(failed(if cancelled { "cancelled" } else { "timeout" }));
        }
        std::thread::sleep(Duration::from_millis(15));
    }
}

pub(crate) fn sdk_tool(root: &Path, api: Option<u32>) -> Option<PathBuf> {
    let name = if cfg!(windows) {
        "syscap_tool.exe"
    } else {
        "syscap_tool"
    };
    let bases = [
        root.to_owned(),
        root.join("default/openharmony"),
        root.join("openharmony"),
        root.join("default/hms"),
    ];
    let mut dirs = Vec::new();
    if let Some(v) = api {
        for base in &bases {
            dirs.push(base.join(v.to_string()));
            dirs.push(base.join(format!("API{v}")));
        }
    }
    dirs.extend(bases);
    dirs.into_iter()
        .map(|d| d.join("toolchains").join(name))
        .find(|p| p.is_file())
}
