use crate::failure;
use open_deveco_core::{CoreResult, LanguageBuildRequest};
use std::{
    io::{BufRead, BufReader, Read, Seek, Write},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

fn launch(command: &mut Command) -> CoreResult<Child> {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    command
        .spawn()
        .map_err(|e| failure(format!("{}: {e}", command.get_program().to_string_lossy())))
}

fn terminate(child: &mut Child) {
    #[cfg(unix)]
    // SAFETY: launch created a dedicated process group for this still-unreaped child.
    unsafe {
        libc::kill(-(child.id() as i32), libc::SIGKILL);
    }
    #[cfg(windows)]
    if let Some(system) = std::env::var_os("SystemRoot") {
        let _ = Command::new(std::path::PathBuf::from(system).join("System32/taskkill.exe"))
            .args(["/T", "/F", "/PID", &child.id().to_string()])
            .output();
    }
    let _ = child.kill();
    let _ = child.wait();
}

fn check(
    child: &mut Child,
    start: Instant,
    timeout: Duration,
    cancel: &AtomicBool,
) -> CoreResult<Option<std::process::ExitStatus>> {
    if cancel.load(Ordering::Acquire) || start.elapsed() >= timeout {
        terminate(child);
        return Err(failure(if cancel.load(Ordering::Acquire) {
            "cancelled"
        } else {
            "tool timed out"
        }));
    }
    child.try_wait().map_err(|e| {
        terminate(child);
        failure(e)
    })
}

fn pump(pipe: impl Read + Send + 'static, tx: mpsc::SyncSender<std::io::Result<String>>) {
    std::thread::spawn(move || {
        let mut reader = BufReader::new(pipe);
        loop {
            let mut buf = Vec::new();
            match reader
                .by_ref()
                .take(1024 * 1024)
                .read_until(b'\n', &mut buf)
            {
                Ok(0) => break,
                Ok(_) => {
                    let line = String::from_utf8_lossy(&buf);
                    let mut chars = line.trim_end_matches(['\n', '\r']).chars().peekable();
                    let mut text = String::new();
                    while let Some(ch) = chars.next() {
                        if ch == '\x1b' && chars.next_if_eq(&'[').is_some() {
                            chars.by_ref().find(|c| ('@'..='~').contains(c));
                        } else {
                            text.push(ch);
                        }
                    }
                    if tx.send(Ok(text)).is_err() {
                        break;
                    }
                }
                Err(e) => {
                    let _ = tx.send(Err(e));
                    break;
                }
            }
        }
    });
}

/// Drain both pipes concurrently, delivering each line on the calling worker.
/// A compiler failure is a normal result so its diagnostics remain available.
pub fn stream(
    command: &mut Command,
    job: &mut LanguageBuildRequest<'_>,
    mut parse: impl FnMut(&str),
) -> CoreResult<bool> {
    if job.cancel.load(Ordering::Acquire) {
        return Err(failure("cancelled"));
    }
    let line = std::iter::once(command.get_program())
        .chain(command.get_args())
        .map(|arg| {
            let text = arg.to_string_lossy();
            if text.contains(char::is_whitespace) {
                format!("{text:?}")
            } else {
                text.into_owned()
            }
        })
        .collect::<Vec<_>>()
        .join(" ");
    (job.output)(format!("$ {line}"));
    let mut child = launch(
        command
            .current_dir(job.root)
            .env("NO_COLOR", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped()),
    )?;
    let start = Instant::now();
    let (tx, rx) = mpsc::sync_channel(256);
    pump(child.stdout.take().unwrap(), tx.clone());
    pump(child.stderr.take().unwrap(), tx);
    let mut done = None;
    loop {
        if done.is_none() {
            done = check(&mut child, start, Duration::from_secs(1800), job.cancel)?
                .map(|s| (s, Instant::now()));
        }
        match rx.recv_timeout(Duration::from_millis(25)) {
            Ok(Ok(line)) => {
                parse(&line);
                (job.output)(line);
            }
            Ok(Err(err)) => {
                if done.is_none() {
                    terminate(&mut child);
                }
                return Err(failure(err));
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                if let Some((status, _)) = done {
                    (job.output)(status.to_string());
                    return Ok(status.success());
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if done.is_some_and(|(_, when)| when.elapsed() > Duration::from_secs(2)) {
                    return Err(failure("tool exited with open output pipes"));
                }
            }
        }
    }
}

/// Use private seekable handles to avoid stdin/stdout pipe deadlocks, preserving
/// the formatter's exact newlines and keeping stderr separate from source text.
pub fn format(command: &mut Command, input: &str) -> CoreResult<String> {
    let mut stdin = tempfile::tempfile().map_err(failure)?;
    stdin.write_all(input.as_bytes()).map_err(failure)?;
    stdin.rewind().map_err(failure)?;
    let mut stdout = tempfile::tempfile().map_err(failure)?;
    let mut stderr = tempfile::tempfile().map_err(failure)?;
    let mut child = launch(
        command
            .stdin(stdin)
            .stdout(stdout.try_clone().map_err(failure)?)
            .stderr(stderr.try_clone().map_err(failure)?),
    )?;
    let start = Instant::now();
    let status = loop {
        if let Some(status) = check(
            &mut child,
            start,
            Duration::from_secs(15),
            &AtomicBool::new(false),
        )? {
            break status;
        }
        std::thread::sleep(Duration::from_millis(15));
    };
    let file = if status.success() {
        &mut stdout
    } else {
        &mut stderr
    };
    file.rewind().map_err(failure)?;
    let mut result = String::new();
    file.read_to_string(&mut result).map_err(failure)?;
    if !status.success() {
        return Err(failure(format!("{status}: {result}")));
    }
    if result.trim().is_empty() && !input.trim().is_empty() {
        return Err(failure("formatter returned empty output"));
    }
    Ok(result)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    #[test]
    fn cancellation_from_live_output_stops_process_group() {
        let cancel = AtomicBool::new(false);
        let start = Instant::now();
        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-c", "echo ready >&2; sleep 20"]);
        let mut job = LanguageBuildRequest {
            root: std::path::Path::new("/"),
            toolchain: &Default::default(),
            cancel: &cancel,
            output: &mut |line| {
                if line == "ready" {
                    cancel.store(true, Ordering::Release)
                }
            },
        };
        assert!(
            stream(&mut cmd, &mut job, |_| {})
                .unwrap_err()
                .to_string()
                .contains("cancelled")
        );
        assert!(start.elapsed() < Duration::from_secs(5));
    }
}
