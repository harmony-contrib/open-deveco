//! Symbolize module-relative PCs in batches. Never pass a path from a log to LLVM.
use super::*;
use std::{
    io::{Read, Seek},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

fn tool(tc: &ToolchainSettings) -> Option<PathBuf> {
    let mut dirs = Vec::new();
    for root in [tc.ndk_path.as_deref(), tc.sdk_path.as_deref()]
        .into_iter()
        .flatten()
        .map(Path::new)
        .filter(|p| p.is_absolute())
    {
        dirs.extend(
            [
                "",
                "native",
                "openharmony/native",
                "default/openharmony/native",
            ]
            .map(|s| root.join(s).join("llvm/bin")),
        );
    }
    if let Some(value) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&value).filter(|p| p.is_absolute()))
    }
    dirs.into_iter()
        .flat_map(|p| {
            ["llvm-addr2line", "llvm-symbolizer"]
                .map(|name| p.join(format!("{name}{}", std::env::consts::EXE_SUFFIX)))
        })
        .find(|p| p.is_file())
}
fn failed(msg: impl ToString) -> CoreError {
    CoreError::ProcessFailed(msg.to_string())
}

fn run(
    binary: &Path,
    library: &Path,
    batch: &[(usize, u64)],
    options: &FaultLogOptions,
    deadline: Instant,
) -> CoreResult<String> {
    let mut out = tempfile::tempfile().map_err(failed)?;
    let mut err = tempfile::tempfile().map_err(failed)?;
    let mut cmd = Command::new(binary);
    if binary.file_stem().is_some_and(|v| v == "llvm-symbolizer") {
        cmd.arg("--no-inlines");
    }
    let mut child = cmd
        .args(["-f", "-C", "-e"])
        .arg(library)
        .args(batch.iter().map(|(_, pc)| format!("0x{pc:x}")))
        .stdin(Stdio::null())
        .stdout(out.try_clone().map_err(failed)?)
        .stderr(err.try_clone().map_err(failed)?)
        .spawn()
        .map_err(failed)?;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline && !options.cancel.load(Ordering::Relaxed) => {
                std::thread::sleep(Duration::from_millis(12))
            }
            result => {
                let _ = child.kill();
                let _ = child.wait();
                check(options)?;
                result.map_err(failed)?;
                return Err(failed("LLVM symbolication timed out"));
            }
        }
    };
    let stream = if status.success() { &mut out } else { &mut err };
    stream.rewind().map_err(failed)?;
    let mut bytes = Vec::new();
    stream
        .take(8 * 1024 * 1024)
        .read_to_end(&mut bytes)
        .map_err(failed)?;
    let text = String::from_utf8_lossy(&bytes).into_owned();
    if status.success() {
        Ok(text)
    } else {
        Err(failed(format!("{} ({status}): {text}", library.display())))
    }
}

fn location(s: &str) -> Option<(&str, u32, u32)> {
    let (head, last) = s.split(" (discriminator ").next()?.rsplit_once(':')?;
    let last = last.parse::<u32>().ok()?;
    let (file, line, column) = if let Some((file, line)) = head.rsplit_once(':')
        && let Ok(line) = line.parse::<u32>()
    {
        (file, line, last.max(1))
    } else {
        (head, last, 1)
    };
    (line > 0 && file != "??").then_some((file, line, column))
}

pub(super) fn resolve(
    files: &Files,
    tc: &ToolchainSettings,
    options: &FaultLogOptions,
    groups: BTreeMap<String, Vec<(usize, u64)>>,
    report: &mut SymbolicatedFaultLog,
) -> CoreResult<()> {
    let Some(binary) = tool(tc) else {
        report
            .warnings
            .push("Missing llvm-addr2line / llvm-symbolizer".into());
        return Ok(());
    };
    let deadline = Instant::now() + Duration::from_secs(15);
    for (module, mut pending) in groups {
        let Some(libraries) = files.libraries.get(&module) else {
            continue;
        };
        let mut candidates = libraries.iter().collect::<Vec<_>>();
        candidates.sort_by_key(|path| {
            let debug = path.extension().is_some_and(|ext| ext == "debug")
                || path
                    .iter()
                    .any(|s| matches!(s.to_str(), Some("unstripped" | "obj" | "debug" | ".cxx")));
            !debug
        });
        for lib in candidates {
            if pending.is_empty() {
                break;
            }
            for batch in pending.chunks(256) {
                check(options)?;
                if Instant::now() >= deadline {
                    report.warnings.push("LLVM symbolication timed out".into());
                    return Ok(());
                }
                let output = match run(&binary, lib, batch, options, deadline) {
                    Ok(s) => s,
                    Err(e) => {
                        check(options)?;
                        report.warnings.push(e.to_string());
                        break;
                    }
                };
                let mut lines = output.lines().filter(|s| !s.trim().is_empty());
                for &(idx, _) in batch {
                    let (Some(symbol), Some(loc)) = (lines.next(), lines.next()) else {
                        break;
                    };
                    let frame = &mut report.frames[idx];
                    if symbol != "??" {
                        frame.symbol = Some(symbol.to_owned());
                    }
                    if let Some((file, line, column)) = location(loc) {
                        frame.file = Some(file.replace('\\', "/").into());
                        frame.line = Some(line);
                        frame.column = Some(column);
                    }
                }
            }
            pending.retain(|(idx, _)| report.frames[*idx].file.is_none());
        }
    }
    Ok(())
}
