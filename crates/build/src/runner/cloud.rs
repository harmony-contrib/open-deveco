//! Cloud adapters receive a single JSON request over stdin. Never put request
//! bodies in process arguments or pass adapter output to the build log.
use open_deveco_core::{CoreError, CoreResult, cloud::Inspector};
use serde_json::Value;
use std::{
    io::{BufRead, BufReader, Read, Write},
    path::Path,
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

fn failed(msg: &str) -> CoreError {
    CoreError::ProcessFailed(msg.into())
}

pub(crate) fn inspector(line: &str) -> Option<Inspector> {
    let (port, target) = line
        .trim()
        .strip_prefix("Debugger listening on ws://127.0.0.1:")?
        .split_once('/')?;
    let port = port.parse::<u16>().ok()?;
    (port > 0 && target.len() == 36 && target.chars().all(|c| c.is_ascii_hexdigit() || c == '-'))
        .then(|| Inspector {
            port,
            target: target.into(),
        })
}
pub(crate) struct Process<'a> {
    pub program: &'a Path,
    pub cwd: &'a Path,
    pub args: &'a [&'a str],
    pub timeout: Duration,
}

enum Event {
    Ready(Inspector),
    Result(CoreResult<Value>),
    InputFailed,
}

impl Process<'_> {
    pub fn run(
        &self,
        request: Value,
        cancel: &AtomicBool,
        mut debug: Option<&mut dyn FnMut(Inspector) -> CoreResult<()>>,
    ) -> CoreResult<Value> {
        if cancel.load(Ordering::Acquire) {
            return Err(failed("Cloud operation cancelled"));
        }
        let mut command = Command::new(self.program);
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
        let mut child = command
            .current_dir(self.cwd)
            .args(self.args)
            .env_remove("NODE_OPTIONS")
            .env_remove("NODE_PATH")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| failed(&format!("Cannot launch cloud runtime: {}", e.kind())))?;
        let (tx, rx) = mpsc::channel();
        let mut input = child.stdin.take().unwrap();
        let stdout = child.stdout.take().unwrap();
        let stderr = child.stderr.take().unwrap();
        let to = tx.clone();
        thread::spawn(move || {
            if input.write_all(request.to_string().as_bytes()).is_err() {
                let _ = to.send(Event::InputFailed);
            }
        });
        let to = tx.clone();
        thread::spawn(move || {
            let mut reader = BufReader::new(stdout.take(4 * 1024 * 1024 + 1));
            let mut line = Vec::new();
            let result = match reader.read_until(b'\n', &mut line) {
                Ok(0) | Err(_) => Err(failed("Cloud runtime returned no response")),
                Ok(n) if n > 4 * 1024 * 1024 => Err(failed("Cloud response exceeds 4 MiB")),
                _ => serde_json::from_slice(&line).map_err(|_| failed("Invalid cloud response")),
            };
            let _ = to.send(Event::Result(result));
        });
        thread::spawn(move || {
            // Only Node's initial inspector announcement is actionable.
            // Discard stderr, which may contain credentials and user data.
            let mut lines = BufReader::new(stderr);
            let mut first = String::new();
            if lines.by_ref().take(512).read_line(&mut first).is_ok()
                && let Some(addr) = inspector(&first)
            {
                let _ = tx.send(Event::Ready(addr));
            }
            let _ = std::io::copy(&mut lines, &mut std::io::sink());
        });
        let started = Instant::now();
        let is_debug = debug.is_some();
        let result = (|| {
            let mut answer = None;
            loop {
                if cancel.load(Ordering::Acquire) {
                    return Err(failed("Cloud operation cancelled"));
                }
                if started.elapsed() > self.timeout {
                    return Err(failed("Cloud operation timed out"));
                }
                if answer.is_none() {
                    match rx.recv_timeout(Duration::from_millis(25)) {
                        Ok(Event::Ready(addr)) => {
                            if let Some(attach) = debug.take() {
                                attach(addr)?;
                            }
                        }
                        Ok(Event::InputFailed) => {
                            return Err(failed("Cloud runtime rejected input"));
                        }
                        Ok(Event::Result(reply)) => answer = Some(reply?),
                        Err(mpsc::RecvTimeoutError::Disconnected) => {
                            return Err(failed("Cloud runtime disconnected"));
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => (),
                    }
                } else {
                    thread::sleep(Duration::from_millis(20))
                }
                // Node waits for the inspector to disconnect after producing its
                // result. Let the caller close the DAP session on completion.
                if is_debug && let Some(v) = answer.take() {
                    return Ok(v);
                }
                if let Some(status) = child
                    .try_wait()
                    .map_err(|_| failed("Cloud runtime status unavailable"))?
                {
                    if !status.success() {
                        return Err(failed("Cloud runtime failed"));
                    }
                    if let Some(v) = answer.take() {
                        return Ok(v);
                    }
                }
            }
        })();
        if child.try_wait().ok().flatten().is_none() {
            super::terminate(&mut child);
        }
        result
    }
}
