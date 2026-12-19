//! 基于 `portable-pty` 的跨平台伪终端（PTY）会话管理器。

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use open_deveco_core::{
    CoreError, CoreResult, TerminalLaunch, TerminalService, TerminalTarget, ToolchainSettings,
};
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};

const MAX_PENDING_BYTES: usize = 1024 * 1024;

#[derive(Default)]
struct Output {
    bytes: Vec<u8>,
    closed: bool,
}

impl Output {
    fn drain(&mut self) -> Option<Vec<u8>> {
        (!self.closed || !self.bytes.is_empty()).then(|| std::mem::take(&mut self.bytes))
    }
}

struct PtySession {
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    child: Box<dyn Child + Send>,
    output: Arc<Mutex<Output>>,
}

/// 跨平台（Linux / macOS / Windows ConPTY）终端会话管理实现。
pub struct PtyTerminalManager {
    next_id: AtomicU64,
    sessions: Mutex<HashMap<u64, Arc<Mutex<PtySession>>>>,
}

impl std::fmt::Debug for PtyTerminalManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PtyTerminalManager")
            .field("next_id", &self.next_id.load(Ordering::Relaxed))
            .finish()
    }
}

impl Default for PtyTerminalManager {
    fn default() -> Self {
        Self::new()
    }
}

impl PtyTerminalManager {
    pub fn new() -> Self {
        Self {
            next_id: AtomicU64::new(1),
            sessions: Mutex::new(HashMap::new()),
        }
    }
}

impl TerminalService for PtyTerminalManager {
    fn name(&self) -> &'static str {
        "terminal-pty(portable-pty)"
    }

    fn shells(&self) -> Vec<PathBuf> {
        let mut paths = vec![detect_default_shell()];
        #[cfg(unix)]
        if let Ok(list) = std::fs::read_to_string("/etc/shells") {
            paths.extend(
                list.lines()
                    .map(str::trim)
                    .filter(|line| line.starts_with('/'))
                    .map(PathBuf::from),
            );
        }
        #[cfg(windows)]
        {
            if let Some(root) = std::env::var_os("SystemRoot") {
                let system = PathBuf::from(root).join("System32");
                paths.push(system.join("cmd.exe"));
                paths.push(system.join(r"WindowsPowerShell\v1.0\powershell.exe"));
            }
            if let Some(root) = std::env::var_os("ProgramFiles") {
                paths.push(PathBuf::from(root).join(r"PowerShell\7\pwsh.exe"));
            }
        }
        paths.sort();
        paths.dedup();
        paths.retain(|path| path.is_absolute() && path.is_file());
        paths
    }

    fn open_session(
        &self,
        cwd: &Path,
        shell: Option<&Path>,
        cols: u16,
        rows: u16,
    ) -> CoreResult<u64> {
        self.open_session_with_env(cwd, shell, cols, rows, &Default::default())
    }
    fn open_session_with_env(
        &self,
        cwd: &Path,
        shell: Option<&Path>,
        cols: u16,
        rows: u16,
        environment: &std::collections::BTreeMap<String, String>,
    ) -> CoreResult<u64> {
        self.open_terminal(TerminalLaunch {
            cwd,
            target: TerminalTarget::Local(shell),
            environment,
            toolchain: &ToolchainSettings::default(),
            cols,
            rows,
        })
    }

    fn open_terminal(&self, launch: TerminalLaunch<'_>) -> CoreResult<u64> {
        let (program, cmd) = command(launch)?;
        let (cols, rows) = (launch.cols, launch.rows);
        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows: rows.max(1),
                cols: cols.max(1),
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|err| {
                log::error!("Failed to open PTY: {err}");
                CoreError::ProcessFailed(format!("failed to open pty: {err}"))
            })?;

        let mut reader = pair.master.try_clone_reader().map_err(|err| {
            CoreError::ProcessFailed(format!("failed to clone pty reader: {err}"))
        })?;
        let writer = pair
            .master
            .take_writer()
            .map_err(|err| CoreError::ProcessFailed(format!("failed to take pty writer: {err}")))?;

        let child = pair.slave.spawn_command(cmd).map_err(|err| {
            log::error!("Failed to spawn PTY shell {}: {err}", program.display());
            CoreError::ProcessFailed(format!("failed to spawn {}: {err}", program.display()))
        })?;
        drop(pair.slave);

        let output = Arc::new(Mutex::new(Output::default()));
        let reader_buf = output.clone();
        thread::spawn(move || {
            let mut chunk = [0u8; 4096];
            loop {
                match reader.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => {
                        let mut buffer = reader_buf.lock().unwrap_or_else(|e| e.into_inner());
                        let guard = &mut buffer.bytes;
                        if guard.len() + n > MAX_PENDING_BYTES {
                            let drop_len = (guard.len() + n) - MAX_PENDING_BYTES;
                            let drain_to = drop_len.min(guard.len());
                            guard.drain(0..drain_to);
                        }
                        guard.extend_from_slice(&chunk[..n]);
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(err) => {
                        // Some PTYs report a read error when the slave hangs up.
                        log::debug!("PTY reader closed: {err}");
                        break;
                    }
                }
            }
            reader_buf.lock().unwrap_or_else(|e| e.into_inner()).closed = true;
        });

        let session_id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let session = Arc::new(Mutex::new(PtySession {
            master: pair.master,
            writer,
            child,
            output,
        }));
        self.sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(session_id, session);
        log::info!(
            "Opened PTY session #{session_id} ({}) at {}",
            program.display(),
            launch.cwd.display()
        );
        Ok(session_id)
    }

    fn write_input(&self, session_id: u64, data: &[u8]) -> CoreResult<()> {
        let session = {
            let guard = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            guard.get(&session_id).cloned()
        }
        .ok_or_else(|| {
            CoreError::InvalidInput(format!("terminal session {session_id} not found"))
        })?;

        let mut guard = session.lock().unwrap_or_else(|e| e.into_inner());
        guard
            .writer
            .write_all(data)
            .and_then(|_| guard.writer.flush())
            .map_err(|err| {
                log::error!("PTY #{session_id} write failed: {err}");
                CoreError::ProcessFailed(format!("pty write failed: {err}"))
            })
    }

    fn resize_session(&self, session_id: u64, cols: u16, rows: u16) -> CoreResult<()> {
        let session = {
            let guard = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            guard.get(&session_id).cloned()
        }
        .ok_or_else(|| {
            CoreError::InvalidInput(format!("terminal session {session_id} not found"))
        })?;

        let guard = session.lock().unwrap_or_else(|e| e.into_inner());
        guard
            .master
            .resize(PtySize {
                rows: rows.max(1),
                cols: cols.max(1),
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|err| CoreError::ProcessFailed(format!("pty resize failed: {err}")))
    }

    fn drain_output(&self, session_id: u64) -> CoreResult<Option<Vec<u8>>> {
        let sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        let Some(session) = sessions.get(&session_id) else {
            return Ok(None);
        };
        let session = session.lock().unwrap_or_else(|e| e.into_inner());
        Ok(session
            .output
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .drain())
    }

    fn close_session(&self, session_id: u64) -> CoreResult<()> {
        let removed = self
            .sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&session_id);
        if let Some(sess) = removed {
            // portable-pty can wait for SIGHUP before killing. Never block the
            // UI thread during a tab close or a project switch.
            thread::spawn(move || {
                let mut guard = sess.lock().unwrap_or_else(|e| e.into_inner());
                let child = &mut guard.child;
                if !matches!(child.try_wait(), Ok(Some(_))) {
                    if let Err(err) = child.kill() {
                        log::warn!("Could not stop PTY #{session_id}: {err}");
                    }
                    if let Err(err) = child.wait() {
                        log::warn!("Could not reap PTY #{session_id}: {err}");
                    }
                }
            });
        }
        Ok(())
    }
}

fn terminal_path(
    tools: &ToolchainSettings,
    inherited: Option<&std::ffi::OsStr>,
) -> CoreResult<Option<std::ffi::OsString>> {
    let mut paths = Vec::new();
    let mut push = |dir: PathBuf| {
        if dir.is_absolute() && !paths.contains(&dir) {
            paths.push(dir);
        }
    };
    for file in [
        &tools.hdc_path,
        &tools.ohpm_path,
        &tools.hvigorw_path,
        &tools.node_path,
        &tools.arkdown_path,
        &tools.cmake,
        &tools.clangd,
    ]
    .into_iter()
    .flatten()
    {
        if let Some(dir) = Path::new(file).parent() {
            push(dir.to_owned());
        }
    }
    for home in [&tools.java_home, &tools.cangjie_home, &tools.cargo_home]
        .into_iter()
        .flatten()
    {
        push(Path::new(home).join("bin"));
    }
    if paths.is_empty() {
        return Ok(None);
    }
    if let Some(previous) = inherited {
        for dir in std::env::split_paths(previous) {
            if !paths.contains(&dir) {
                paths.push(dir);
            }
        }
    }
    std::env::join_paths(paths)
        .map(Some)
        .map_err(|e| CoreError::InvalidInput(format!("Invalid toolchain PATH: {e}")))
}

fn command(launch: TerminalLaunch<'_>) -> CoreResult<(PathBuf, CommandBuilder)> {
    let tools = launch.toolchain;
    let program = match launch.target {
        TerminalTarget::Local(path) => path
            .map(Path::to_owned)
            .unwrap_or_else(detect_default_shell),
        TerminalTarget::Hdc(id) => {
            if id.is_empty()
                || id.starts_with('-')
                || id.chars().any(|c| c.is_control() || c.is_whitespace())
            {
                return Err(CoreError::InvalidInput("Invalid HDC target".into()));
            }
            crate::hdc::resolve_hdc(tools)?
        }
    };
    let mut cmd = CommandBuilder::new(&program);
    if let TerminalTarget::Hdc(id) = launch.target {
        cmd.args(["-t", id, "shell"]);
    }
    cmd.cwd(launch.cwd);
    cmd.env("TERM", "xterm-256color");
    cmd.env("COLORTERM", "truecolor");
    for (name, value) in [
        ("OHOS_SDK_HOME", &tools.sdk_path),
        ("JAVA_HOME", &tools.java_home),
        ("CANGJIE_HOME", &tools.cangjie_home),
        ("CARGO_HOME", &tools.cargo_home),
        ("OHOS_NDK_HOME", &tools.ndk_path),
    ] {
        if let Some(dir) = value.as_deref().filter(|s| !s.is_empty()) {
            cmd.env(name, dir);
        }
    }
    let mut path = std::env::var_os("PATH");
    for (key, value) in launch.environment {
        if key.is_empty() || key.contains(['=', '\0']) || value.contains('\0') {
            return Err(CoreError::InvalidInput(
                "Invalid terminal environment".into(),
            ));
        }
        if key == "PATH" || (cfg!(windows) && key.eq_ignore_ascii_case("PATH")) {
            path = Some(value.into());
        }
        cmd.env(key, value);
    }
    if let Some(value) = terminal_path(tools, path.as_deref())? {
        cmd.env("PATH", value);
    }
    Ok((program, cmd))
}

fn detect_default_shell() -> PathBuf {
    let (key, fallback) = if cfg!(windows) {
        ("COMSPEC", "powershell.exe")
    } else {
        ("SHELL", "/bin/sh")
    };
    std::env::var_os(key)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(fallback))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_directories_and_shell_variables_are_child_local() {
        let exe = std::env::current_exe().unwrap();
        let root = exe.parent().unwrap();
        let path = |name: &str| root.join(name).display().to_string();
        let tools = ToolchainSettings {
            sdk_path: Some(path("sdk root")),
            hdc_path: Some(path("sdk root/toolchains/hdc")),
            node_path: Some(path("node/bin/node")),
            ohpm_path: Some(path("node/bin/ohpm-rs")),
            hvigorw_path: Some(path("hvigor/hvigorw")),
            arkdown_path: Some(path("ark/arkdown")),
            cangjie_home: Some(path("cj")),
            java_home: Some(path("java")),
            ..Default::default()
        };
        let before = std::env::var_os("PATH");
        let env = std::collections::BTreeMap::from([
            ("PATH".into(), path("extras")),
            ("JAVA_HOME".into(), path("java")),
        ]);
        let (_, cmd) = command(TerminalLaunch {
            target: TerminalTarget::Local(None),
            cwd: root,
            environment: &env,
            toolchain: &tools,
            cols: 82,
            rows: 30,
        })
        .unwrap();
        assert_eq!(
            cmd.get_env("OHOS_SDK_HOME"),
            Some(root.join("sdk root").as_os_str())
        );
        assert_eq!(
            cmd.get_env("CANGJIE_HOME"),
            Some(root.join("cj").as_os_str())
        );
        assert_eq!(
            cmd.get_env("JAVA_HOME"),
            Some(root.join("java").as_os_str())
        );
        let dirs = std::env::split_paths(cmd.get_env("PATH").unwrap()).collect::<Vec<_>>();
        assert_eq!(
            dirs,
            [
                "sdk root/toolchains",
                "node/bin",
                "hvigor",
                "ark",
                "java/bin",
                "cj/bin",
                "extras"
            ]
            .map(|d| root.join(d))
        );
        assert_eq!(before, std::env::var_os("PATH"));
    }

    #[test]
    fn hdc_sessions_use_an_explicit_target_without_a_shell() {
        let exe = std::env::current_exe().unwrap();
        let tools = ToolchainSettings {
            hdc_path: Some(exe.display().to_string()),
            ..Default::default()
        };
        let env = Default::default();
        let build = |id: &str| {
            command(TerminalLaunch {
                target: TerminalTarget::Hdc(id),
                cwd: exe.parent().unwrap(),
                environment: &env,
                toolchain: &tools,
                cols: 80,
                rows: 24,
            })
        };
        for invalid in ["", "-t", "a b", "test\nother"] {
            assert!(build(invalid).is_err());
        }
        let (program, cmd) = build("127.0.0.1:5555").unwrap();
        assert_eq!(exe, program);
        assert_eq!(&cmd.get_argv()[1..], ["-t", "127.0.0.1:5555", "shell"]);
    }

    #[test]
    fn pending_bytes_are_delivered_before_eof() {
        let mut output = Output::default();
        assert_eq!(output.drain(), Some(vec![]));
        output.bytes.extend_from_slice(b"last line");
        output.closed = true;
        assert_eq!(output.drain().as_deref(), Some(b"last line".as_slice()));
        assert_eq!(output.drain(), None);
    }
}
