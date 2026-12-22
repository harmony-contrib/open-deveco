//! Each invocation owns a client process, never the shared adb or simulator server.
//! Drain both pipes concurrently, including when no log line ends in a newline.
use super::{CoreResult, failed};
use std::{
    io::{self, BufRead, BufReader, Read},
    process::{Child, Command, ExitStatus, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

pub(super) const QUERY: Duration = Duration::from_secs(12);
pub(super) const INSTALL: Duration = Duration::from_secs(180);
const POLL: Duration = Duration::from_millis(30);
const MAX_BYTES: u64 = 4 * 1024 * 1024;
const MAX_LOG_LINE: u64 = 64 * 1024;

struct Client(Child);

impl Drop for Client {
    fn drop(&mut self) {
        if !matches!(self.0.try_wait(), Ok(Some(_))) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

pub(super) fn check(cancel: &AtomicBool) -> CoreResult<()> {
    if cancel.load(Ordering::Acquire) {
        return Err(failed("ArkUI-X operation cancelled"));
    }
    Ok(())
}

type Line = (bool, io::Result<Vec<u8>>);

fn drain(
    pipe: impl Read + Send + 'static,
    err: bool,
    limit: u64,
    tx: mpsc::SyncSender<Line>,
) -> io::Result<()> {
    thread::Builder::new()
        .name("arkui-x-output".into())
        .spawn(move || {
            let mut reader = BufReader::new(pipe);
            loop {
                let mut line = Vec::new();
                match reader.by_ref().take(limit + 1).read_until(b'\n', &mut line) {
                    Ok(0) => return,
                    Ok(n) if n as u64 > limit => {
                        let _ =
                            tx.send((err, Err(io::Error::other("output line exceeded the limit"))));
                        return;
                    }
                    Err(e) => {
                        let _ = tx.send((err, Err(e)));
                        return;
                    }
                    Ok(_) => {
                        if tx.send((err, Ok(line))).is_err() {
                            return;
                        }
                    }
                }
            }
        })?;
    Ok(())
}

struct Process {
    child: Client,
    lines: mpsc::Receiver<Line>,
    label: String,
}

impl Process {
    fn start(cmd: &mut Command, cancel: &AtomicBool, limit: u64) -> CoreResult<Self> {
        check(cancel)?;
        let label = cmd.get_program().to_string_lossy().into_owned();
        let io_error = |e| failed(format!("{label}: {e}"));
        let child = cmd
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(io_error)?;
        let mut child = Client(child);
        let (tx, lines) = mpsc::sync_channel(8);
        drain(
            child.0.stdout.take().expect("piped stdout"),
            false,
            limit,
            tx.clone(),
        )
        .map_err(io_error)?;
        drain(
            child.0.stderr.take().expect("piped stderr"),
            true,
            limit,
            tx,
        )
        .map_err(io_error)?;
        Ok(Self {
            child,
            lines,
            label,
        })
    }

    fn pump(
        &mut self,
        cancel: &AtomicBool,
        mut consume: impl FnMut(bool, &[u8]) -> CoreResult<()>,
        mut done: impl FnMut() -> CoreResult<bool>,
    ) -> CoreResult<Option<ExitStatus>> {
        let mut drained = false;
        let mut exited = None;
        loop {
            check(cancel)?;
            if done()? {
                return Ok(None);
            }
            let io_error = |e| failed(format!("{}: {e}", self.label));
            if !drained {
                match self.lines.recv_timeout(POLL) {
                    Ok((err, line)) => consume(err, &line.map_err(io_error)?)?,
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => drained = true,
                }
            } else {
                thread::sleep(POLL);
            }
            if let Some(status) = self.child.0.try_wait().map_err(io_error)? {
                if drained {
                    return Ok(Some(status));
                }
                // A grandchild can inherit a pipe. Never wait indefinitely on it.
                if exited.get_or_insert_with(Instant::now).elapsed() > Duration::from_secs(3) {
                    return Err(failed(format!(
                        "{} left output open after exit",
                        self.label
                    )));
                }
            }
        }
    }
}

pub(super) struct Response {
    pub status: ExitStatus,
    pub stdout: String,
    pub stderr: String,
}

impl Response {
    pub fn checked(self, operation: &str) -> CoreResult<String> {
        if !self.status.success() {
            let message = if self.stderr.trim().is_empty() {
                &self.stdout
            } else {
                &self.stderr
            };
            return Err(failed(format!(
                "{operation} ({}): {}",
                self.status,
                message.trim().chars().take(2048).collect::<String>()
            )));
        }
        Ok(self.stdout)
    }
}

pub(super) fn capture(
    cmd: &mut Command,
    cancel: &AtomicBool,
    timeout: Duration,
) -> CoreResult<Response> {
    let started = Instant::now();
    let mut process = Process::start(cmd, cancel, MAX_BYTES)?;
    let label = process.label.clone();
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let status = process
        .pump(
            cancel,
            |err, line| {
                if (stdout.len() + stderr.len() + line.len()) as u64 > MAX_BYTES {
                    return Err(failed(format!("{label} output exceeded 4 MiB")));
                }
                if err { &mut stderr } else { &mut stdout }.extend_from_slice(line);
                Ok(())
            },
            || {
                if started.elapsed() >= timeout {
                    return Err(failed(format!(
                        "{label} timed out after {}s",
                        timeout.as_secs()
                    )));
                }
                Ok(false)
            },
        )?
        .expect("capture only stops on exit");
    Ok(Response {
        status,
        stdout: String::from_utf8_lossy(&stdout).into_owned(),
        stderr: String::from_utf8_lossy(&stderr).into_owned(),
    })
}

/// A live app is allowed to be quiet. The probe watches the app, not log volume.
pub(super) fn stream(
    cmd: &mut Command,
    cancel: &AtomicBool,
    output: &mut dyn FnMut(String),
    done: impl FnMut() -> CoreResult<bool>,
) -> CoreResult<()> {
    let mut process = Process::start(cmd, cancel, MAX_LOG_LINE)?;
    let status = process.pump(
        cancel,
        |_, line| {
            output(
                String::from_utf8_lossy(line)
                    .trim_end_matches(['\r', '\n'])
                    .to_owned(),
            );
            Ok(())
        },
        done,
    );
    // devicectl forwards catchable signals to its attached app. SIGKILL
    // alone would only detach the log stream, leaving the app running.
    #[cfg(target_os = "macos")]
    if cancel.load(Ordering::Acquire)
        && cmd.get_args().next().is_some_and(|v| v == "devicectl")
        && matches!(process.child.0.try_wait(), Ok(None))
    {
        let sent = Command::new("/bin/kill")
            .arg("-TERM")
            .arg(process.child.0.id().to_string())
            .status()
            .map_err(failed)?;
        if !sent.success() {
            return Err(failed("Cannot interrupt devicectl"));
        }
        for _ in 0..50 {
            if process.child.0.try_wait().map_err(failed)?.is_some() {
                break;
            }
            thread::sleep(POLL);
        }
    }
    if let Some(status) = status?
        && !status.success()
    {
        return Err(failed(format!(
            "{} log stream exited ({status})",
            process.label
        )));
    }
    Ok(())
}
