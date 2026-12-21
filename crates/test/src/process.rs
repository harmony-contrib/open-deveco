//! Run the selected tool with argv, never a user-composed shell command.
use crate::{failure, invalid, output};
use open_deveco_core::{CoreResult, TestRunRequest};
use std::{
    env,
    io::{self, BufRead, BufReader, Read},
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError},
    },
    thread,
    time::{Duration, Instant},
};

fn terminate(child: &mut Child) {
    #[cfg(unix)]
    {
        // SAFETY: a live, unreaped child is the leader of the isolated group created below.
        unsafe {
            libc::killpg(child.id() as libc::pid_t, libc::SIGKILL);
        }
    }
    #[cfg(windows)]
    let _ = Command::new("taskkill.exe")
        .args(["/F", "/T", "/PID", &child.id().to_string()])
        .output();
    let _ = child.kill();
    let _ = child.wait();
}

fn pipe(input: impl Read + Send + 'static, tx: mpsc::SyncSender<io::Result<String>>) {
    thread::spawn(move || {
        let mut reader = BufReader::new(input);
        let mut bytes = vec![];
        loop {
            bytes.clear();
            match reader
                .by_ref()
                .take(64 * 1024)
                .read_until(b'\n', &mut bytes)
            {
                Ok(0) => break,
                Err(e) => {
                    let _ = tx.send(Err(e));
                    break;
                }
                Ok(_) => {
                    let line = output::clean(String::from_utf8_lossy(&bytes).trim_end());
                    if tx.send(Ok(line)).is_err() {
                        break;
                    }
                }
            }
        }
    });
}

pub(super) fn hvigor(req: &TestRunRequest) -> PathBuf {
    if let Some(path) = &req.toolchain.hvigorw_path
        && !path.is_empty()
    {
        return path.into();
    }
    let name = if cfg!(windows) {
        "hvigorw.bat"
    } else {
        "hvigorw"
    };
    let wrapper = req.project.root.join(name);
    if wrapper.is_file() {
        wrapper
    } else {
        name.into()
    }
}

pub(super) fn run(
    req: &TestRunRequest,
    program: &Path,
    args: &[String],
    cancel: &AtomicBool,
    mut output: impl FnMut(String),
) -> CoreResult<ExitStatus> {
    stream(req, program, args, cancel, None, |event| {
        if let Event::Line(line) = event {
            output(line);
        }
        Ok(())
    })
}

pub(super) enum Event {
    Spawned,
    Idle,
    Line(String),
}

pub(super) fn stream(
    req: &TestRunRequest,
    program: &Path,
    args: &[String],
    cancel: &AtomicBool,
    debug_port: Option<u16>,
    mut emit: impl FnMut(Event) -> CoreResult<()>,
) -> CoreResult<ExitStatus> {
    if cancel.load(Ordering::Acquire) {
        return Err(failure("Test cancelled"));
    }
    if args.iter().any(|s| s.chars().any(char::is_control)) {
        return Err(invalid("Invalid test argument"));
    }
    let mut cmd = Command::new(program);
    // Keep the adapter private to this process tree. No SDK or project file is modified.
    let _local = debug_port
        .map(|port| -> CoreResult<_> {
            let dir = tempfile::tempdir().map_err(failure)?;
            let script = dir.path().join("local-test.cjs");
            std::fs::write(&script, include_str!("local_test.cjs")).map_err(failure)?;
            let path = script
                .to_str()
                .filter(|s| !s.contains(['"', '\r', '\n']))
                .ok_or_else(|| invalid("Invalid local debugger path"))?
                .replace('\\', "/");
            let mut options = env::var_os("NODE_OPTIONS").unwrap_or_default();
            options.push(format!(" --require=\"{path}\""));
            cmd.env("NODE_OPTIONS", options)
                .env("OPEN_DEVECO_HYPIUM_PORT", port.to_string());
            Ok(dir)
        })
        .transpose()?;
    let tc = &req.toolchain;
    if let Some(sdk) = &tc.sdk_path {
        cmd.env("DEVECO_SDK_HOME", sdk);
    }
    if let Some(home) = &tc.java_home {
        cmd.env("JAVA_HOME", home);
    }
    if let Some(node) = &tc.node_path {
        let path = Path::new(node);
        let dir = if path.is_dir() {
            path
        } else {
            path.parent().ok_or_else(|| invalid("Invalid Node path"))?
        };
        let existing = env::var_os("PATH").unwrap_or_default();
        cmd.env(
            "PATH",
            env::join_paths(std::iter::once(dir.into()).chain(env::split_paths(&existing)))
                .map_err(failure)?,
        );
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let mut child = cmd
        .current_dir(&req.project.root)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| failure(format!("{}: {e}", program.display())))?;
    let start = Instant::now();
    let (tx, rx) = mpsc::sync_channel(256);
    pipe(child.stdout.take().unwrap(), tx.clone());
    pipe(child.stderr.take().unwrap(), tx);
    if let Err(e) = emit(Event::Spawned) {
        terminate(&mut child);
        return Err(e);
    }
    let timeout = if args.windows(3).any(|a| a == ["shell", "aa", "test"]) {
        req.options
            .timeout_ms
            .map(|ms| Duration::from_millis(ms.saturating_add(30_000)))
    } else {
        None
    }
    .unwrap_or(Duration::from_secs(600));
    let mut closed = false;
    loop {
        if cancel.load(Ordering::Acquire) || start.elapsed() > timeout {
            terminate(&mut child);
            return Err(failure(if cancel.load(Ordering::Acquire) {
                "Test cancelled"
            } else {
                "Test timed out"
            }));
        }
        if !closed {
            match rx.recv_timeout(Duration::from_millis(30)) {
                Ok(Ok(line)) => {
                    if let Err(e) = emit(Event::Line(line)) {
                        terminate(&mut child);
                        return Err(e);
                    }
                    continue;
                }
                Ok(Err(e)) => {
                    terminate(&mut child);
                    return Err(failure(e));
                }
                Err(RecvTimeoutError::Disconnected) => closed = true,
                Err(RecvTimeoutError::Timeout) => {
                    if let Err(e) = emit(Event::Idle) {
                        terminate(&mut child);
                        return Err(e);
                    }
                }
            }
        } else {
            thread::sleep(Duration::from_millis(20));
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                // A tool may have left a background helper holding the pipe open.
                let drain = Instant::now();
                while let Ok(line) = rx.recv_timeout(Duration::from_millis(100)) {
                    emit(Event::Line(line.map_err(failure)?))?;
                    if drain.elapsed() > Duration::from_secs(2) {
                        return Err(failure("Test output pipe did not close"));
                    }
                }
                return Ok(status);
            }
            Err(e) => {
                terminate(&mut child);
                return Err(failure(e));
            }
            Ok(None) => {}
        }
    }
}
