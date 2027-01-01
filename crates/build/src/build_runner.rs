use std::collections::{HashMap, HashSet};
use std::fs::{File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use open_deveco_core::{CoreError, CoreResult, ToolInstallPlan, ToolchainSettings};

use crate::runner::resolve_executable;

/// Maximum time a tool installation may run. The wait loop polls the child,
/// timeout and cancellation regardless of whether the installer writes output.
const DEFAULT_INSTALL_TIMEOUT: Duration = Duration::from_secs(600);

/// 构建与签名流水线运行器。
pub struct BuildRunner {
    pub(super) adapters: crate::adapter::Adapters,
    #[cfg(test)]
    pub(super) signing_dir: Option<PathBuf>,
    pub(super) stream_output: Arc<Mutex<Vec<String>>>,
    pub(super) cancel_flag: Arc<AtomicBool>,
    pub(super) plugins: Option<Arc<dyn open_deveco_core::plugin::PluginService>>,
    pub(super) install_control: Arc<InstallControl>,
    pub(super) install_timeout: Duration,
}

impl Default for BuildRunner {
    fn default() -> Self {
        Self {
            adapters: Default::default(),
            #[cfg(test)]
            signing_dir: None,
            stream_output: Default::default(),
            cancel_flag: Default::default(),
            plugins: None,
            install_control: Arc::new(InstallControl::default()),
            install_timeout: DEFAULT_INSTALL_TIMEOUT,
        }
    }
}

/// Shared state for in-flight tool installations. Child processes live in
/// their own process group, so cancellation can kill the whole tree without
/// leaving descendants behind.
#[derive(Default)]
pub(super) struct InstallControl {
    state: Mutex<InstallControlState>,
    reaped: Condvar,
}

#[derive(Default)]
struct InstallControlState {
    next_session: u64,
    sessions: HashMap<u64, InstallSessionEntry>,
    shutdown: bool,
}

struct InstallSessionEntry {
    cancel: Arc<AtomicBool>,
    pids: HashSet<u32>,
}

impl InstallControl {
    fn lock(&self) -> MutexGuard<'_, InstallControlState> {
        self.state.lock().unwrap_or_else(|err| err.into_inner())
    }

    fn begin(self: &Arc<Self>, label: &str, timeout: Duration) -> CoreResult<InstallSession> {
        let mut state = self.lock();
        if state.shutdown {
            return Err(installation_cancelled(label));
        }
        let id = state.next_session;
        state.next_session = state.next_session.wrapping_add(1);
        let cancel = Arc::new(AtomicBool::new(false));
        state.sessions.insert(
            id,
            InstallSessionEntry {
                cancel: Arc::clone(&cancel),
                pids: HashSet::new(),
            },
        );
        drop(state);
        Ok(InstallSession {
            control: Arc::clone(self),
            id,
            cancel,
            deadline: Instant::now() + timeout,
        })
    }

    /// Signal every active session and kill its registered process trees.
    /// When `shutdown` is set, future installations are rejected as the host
    /// is exiting. When `wait` is set, block until sessions have reaped their
    /// direct children (bounded so a wedged thread cannot hold the host).
    pub(super) fn cancel(&self, shutdown: bool, wait: bool) {
        {
            let mut state = self.lock();
            if shutdown {
                state.shutdown = true;
            }
            let mut pids = Vec::new();
            for entry in state.sessions.values_mut() {
                entry.cancel.store(true, Ordering::SeqCst);
                pids.extend(entry.pids.iter().copied());
            }
            // Kill while holding the lock: sessions only reap and unregister
            // under this lock, so a PID cannot be recycled before we signal it.
            for pid in pids {
                crate::runner::kill_process_tree(pid);
            }
        }
        if !wait {
            return;
        }
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut state = self.lock();
        while !state.sessions.is_empty() {
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                log::warn!(
                    "Timed out waiting for {} installer process(es) to exit",
                    state.sessions.len()
                );
                break;
            };
            let (next, timeout) = self
                .reaped
                .wait_timeout(state, remaining)
                .unwrap_or_else(|err| err.into_inner());
            state = next;
            if timeout.timed_out() {
                log::warn!(
                    "Timed out waiting for {} installer process(es) to exit",
                    state.sessions.len()
                );
                break;
            }
        }
    }
}

pub(super) struct InstallSession {
    control: Arc<InstallControl>,
    id: u64,
    cancel: Arc<AtomicBool>,
    deadline: Instant,
}

impl InstallSession {
    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }

    fn timed_out(&self) -> bool {
        Instant::now() >= self.deadline
    }

    fn check(&self, label: &str) -> CoreResult<()> {
        if self.cancelled() {
            return Err(installation_cancelled(label));
        }
        if self.timed_out() {
            return Err(installation_timed_out(label));
        }
        Ok(())
    }

    /// Register the live child so cancellation can signal its process group.
    /// Returns `true` when the session was already cancelled or the host is
    /// shutting down, in which case the caller must terminate the child.
    fn register_pid(&self, pid: u32) -> bool {
        let mut state = self.control.lock();
        if let Some(entry) = state.sessions.get_mut(&self.id) {
            entry.pids.insert(pid);
        }
        let cancelled = self.cancelled() || state.shutdown;
        drop(state);
        cancelled
    }

    /// Reap a child on the normal exit path while holding the control lock,
    /// so a concurrent cancellation cannot signal a recycled PID.
    fn try_wait(
        &self,
        child: &mut std::process::Child,
    ) -> std::io::Result<Option<std::process::ExitStatus>> {
        let mut state = self.control.lock();
        let result = child.try_wait();
        if matches!(result, Ok(Some(_)))
            && let Some(entry) = state.sessions.get_mut(&self.id)
        {
            entry.pids.remove(&child.id());
        }
        result
    }

    /// Kill the child's whole process group, wait for the direct child, and
    /// unregister it atomically against cancellation.
    fn terminate(&self, child: &mut std::process::Child) {
        let mut state = self.control.lock();
        let pid = child.id();
        crate::runner::kill_process_tree(pid);
        let _ = child.kill();
        if let Err(err) = child.wait() {
            log::warn!("Failed to reap installer process {pid}: {err}");
        }
        if let Some(entry) = state.sessions.get_mut(&self.id) {
            entry.pids.remove(&pid);
        }
    }
}

impl Drop for InstallSession {
    fn drop(&mut self) {
        let mut state = self.control.lock();
        // A session that unwinds before its command helper reaped the child
        // must not leave the installer tree running either.
        let pids = state
            .sessions
            .remove(&self.id)
            .map(|entry| entry.pids)
            .unwrap_or_default();
        for pid in pids {
            crate::runner::kill_process_tree(pid);
        }
        drop(state);
        self.control.reaped.notify_all();
    }
}

fn installation_cancelled(label: &str) -> CoreError {
    CoreError::ProcessFailed(format!("{label} installation cancelled"))
}

fn installation_timed_out(label: &str) -> CoreError {
    CoreError::ProcessFailed(format!("{label} installation timed out"))
}

/// Serialize installations targeting the same prefix across processes using
/// an advisory lock on a persistent file in that prefix.
struct InstallLock {
    file: File,
}

impl InstallLock {
    fn acquire(path: &Path, session: &InstallSession, label: &str) -> CoreResult<Self> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).map_err(|err| {
                CoreError::ProcessFailed(format!(
                    "failed to create installation lock directory {}: {err}",
                    parent.display()
                ))
            })?;
        }
        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(path)
            .map_err(|err| {
                CoreError::ProcessFailed(format!(
                    "failed to open installation lock {}: {err}",
                    path.display()
                ))
            })?;
        let mut waiting = false;
        loop {
            session.check(label)?;
            match file.try_lock() {
                Ok(()) => return Ok(Self { file }),
                Err(TryLockError::WouldBlock) => {
                    if !waiting {
                        waiting = true;
                        log::info!(
                            "Waiting for another Open-DevEco installation to finish ({})",
                            path.display()
                        );
                    }
                    std::thread::sleep(Duration::from_millis(25));
                }
                Err(TryLockError::Error(err)) => {
                    return Err(CoreError::ProcessFailed(format!(
                        "failed to lock installation target {}: {err}",
                        path.display()
                    )));
                }
            }
        }
    }
}

impl Drop for InstallLock {
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}

fn configure_child_process(cmd: &mut std::process::Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
        #[cfg(target_os = "linux")]
        {
            // SAFETY: the closure runs in the child between fork and exec and
            // only calls async-signal-safe prctl/getppid/_exit. The parent
            // death signal guarantees an abrupt host exit also kills npm.
            unsafe {
                cmd.pre_exec(|| {
                    if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    if libc::getppid() == 1 {
                        libc::_exit(1);
                    }
                    Ok(())
                });
            }
        }
    }
}

impl std::fmt::Debug for BuildRunner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BuildRunner").finish_non_exhaustive()
    }
}

impl BuildRunner {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_plugins(
        mut self,
        plugins: Arc<dyn open_deveco_core::plugin::PluginService>,
    ) -> Self {
        self.plugins = Some(plugins);
        self
    }

    /// Override the tool-install timeout. Kept crate-visible for tests and
    /// embedders that need a deterministic deadline.
    #[cfg(test)]
    pub(super) fn with_install_timeout(mut self, timeout: Duration) -> Self {
        self.install_timeout = timeout;
        self
    }

    pub(super) fn resolve_arkdown(
        tools: &ToolchainSettings,
        dirs: &[PathBuf],
    ) -> CoreResult<PathBuf> {
        let names = if cfg!(windows) {
            &["arkdown.exe", "arkdown.cmd", "arkdown.bat"][..]
        } else {
            &["arkdown"][..]
        };
        resolve_tool(tools.arkdown_path.as_deref(), "arkdown", names, dirs)
    }

    pub(super) fn detect_arkdown_version(
        &self,
        toolchain: &ToolchainSettings,
    ) -> CoreResult<Option<String>> {
        let (env_pairs, mut path_dirs) = crate::runner::toolchain_env_and_paths(toolchain);
        append_user_node_dirs(toolchain, &mut path_dirs);
        let Ok(arkdown) = Self::resolve_arkdown(toolchain, &path_dirs) else {
            return Ok(None);
        };
        Ok(self.probe_arkdown_version(&arkdown, &env_pairs, &path_dirs))
    }

    fn probe_arkdown_version(
        &self,
        arkdown: &Path,
        env_pairs: &[(String, String)],
        path_dirs: &[PathBuf],
    ) -> Option<String> {
        use std::io::Read;
        use std::process::{Command, Stdio};
        use std::time::{Duration, Instant};

        let mut cmd = Command::new(arkdown);
        cmd.arg("--version")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        configure_child_process(&mut cmd);
        for (k, v) in env_pairs {
            cmd.env(k, v);
        }
        if !path_dirs.is_empty() {
            let mut merged = path_dirs.to_vec();
            if let Some(existing) = std::env::var_os("PATH") {
                merged.extend(std::env::split_paths(&existing));
            }
            if let Ok(joined) = std::env::join_paths(merged) {
                cmd.env("PATH", joined);
            }
        }
        let mut child = match cmd.spawn() {
            Ok(child) => child,
            Err(err) => {
                log::warn!(
                    "Failed to probe arkdown version at {}: {err}",
                    arkdown.display()
                );
                return None;
            }
        };
        let stdout_handle = child.stdout.take().map(|pipe| {
            std::thread::spawn(move || {
                let mut buf = Vec::new();
                let _ = pipe.take(64 * 1024).read_to_end(&mut buf);
                String::from_utf8_lossy(&buf).into_owned()
            })
        });
        let deadline = Instant::now() + Duration::from_secs(10);
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(25));
                }
                Ok(None) => {
                    crate::runner::terminate(&mut child);
                    log::warn!("Timed out probing arkdown version at {}", arkdown.display());
                    return None;
                }
                Err(err) => {
                    crate::runner::terminate(&mut child);
                    log::warn!("Failed waiting for arkdown --version: {err}");
                    return None;
                }
            }
        };
        let stdout = stdout_handle
            .and_then(|handle| handle.join().ok())
            .unwrap_or_default();
        if !status.success() {
            log::warn!("arkdown --version exited with status {status}");
            return None;
        }
        parse_arkdown_version(&stdout)
    }

    fn resolve_npm(path_dirs: &[PathBuf]) -> Option<PathBuf> {
        let npm_names: &[&str] = if cfg!(windows) {
            &["npm.cmd", "npm.exe", "npm"]
        } else {
            &["npm"]
        };
        resolve_executable(None, npm_names, path_dirs)
    }

    /// Build the global npm install plan without invoking any process. Used
    /// both by the consent prompt and by the actual installer so the displayed
    /// command and target directory match what will run.
    pub(super) fn plan_arkdown_install(toolchain: &ToolchainSettings) -> ToolInstallPlan {
        let (_, mut path_dirs) = crate::runner::toolchain_env_and_paths(toolchain);
        append_user_node_dirs(toolchain, &mut path_dirs);
        let npm = Self::resolve_npm(&path_dirs);
        open_deveco_core::npm_tool_install_plan(
            npm.as_deref(),
            open_deveco_core::ARKDOWN_NPM_PACKAGE,
        )
    }

    pub(super) fn install_arkdown_cli(
        &self,
        toolchain: &ToolchainSettings,
        on_log: &mut (dyn FnMut(String) + Send),
    ) -> CoreResult<Option<PathBuf>> {
        let label = "arkdown";
        let session = self.install_control.begin(label, self.install_timeout)?;
        let (env_pairs, mut path_dirs) = crate::runner::toolchain_env_and_paths(toolchain);
        append_user_node_dirs(toolchain, &mut path_dirs);
        let npm = Self::resolve_npm(&path_dirs).ok_or_else(|| {
            CoreError::ProcessFailed(
                "npm not found. Install Node.js or configure its path in Toolchains".into(),
            )
        })?;
        if let Some(parent) = npm.parent()
            && !parent.as_os_str().is_empty()
            && !path_dirs.contains(&parent.to_path_buf())
        {
            path_dirs.push(parent.to_path_buf());
        }
        let plan = open_deveco_core::npm_tool_install_plan(
            Some(&npm),
            open_deveco_core::ARKDOWN_NPM_PACKAGE,
        );
        let prefix = plan.prefix.clone().unwrap_or_else(arkdown_tool_prefix);
        std::fs::create_dir_all(&prefix).map_err(|err| {
            CoreError::ProcessFailed(format!(
                "failed to create arkdown tool directory {}: {err}",
                prefix.display()
            ))
        })?;
        let _lock =
            InstallLock::acquire(&prefix.join(".open-deveco-install.lock"), &session, label)?;
        let args: Vec<&str> = plan.args.iter().map(String::as_str).collect();
        let mut install_dirs = Vec::with_capacity(path_dirs.len() + 2);
        for dir in [prefix.join("bin"), prefix.clone()] {
            if !install_dirs.contains(&dir) {
                install_dirs.push(dir);
            }
        }
        for dir in path_dirs {
            if !install_dirs.contains(&dir) {
                install_dirs.push(dir);
            }
        }
        self.run_install_command(
            &session,
            &npm,
            &args,
            &env_pairs,
            &install_dirs,
            label,
            on_log,
        )?;
        session.check(label)?;
        let resolved = resolve_installed_arkdown(&prefix).ok_or_else(|| {
            CoreError::ProcessFailed(format!(
                "arkdown installation could not be verified: no executable found under {}",
                prefix.display()
            ))
        })?;
        let Some(version) = self.probe_arkdown_version(&resolved, &env_pairs, &install_dirs) else {
            return Err(CoreError::ProcessFailed(format!(
                "arkdown installation could not be verified: {} --version did not report a valid version",
                resolved.display()
            )));
        };
        log::info!("Installed arkdown {version} at {}", resolved.display());
        on_log(format!("[arkdown] installed at {}", resolved.display()));
        Ok(Some(resolved))
    }

    pub(super) fn install_ohpm_rs_cli(
        &self,
        toolchain: &ToolchainSettings,
        on_log: &mut (dyn FnMut(String) + Send),
    ) -> CoreResult<Option<PathBuf>> {
        let label = "ohpm-rs";
        let session = self.install_control.begin(label, self.install_timeout)?;
        let (env_pairs, mut path_dirs) = crate::runner::toolchain_env_and_paths(toolchain);
        if let Some(cargo_home) = toolchain
            .cargo_home
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        {
            path_dirs.push(PathBuf::from(cargo_home).join("bin"));
        }
        let cargo_names: &[&str] = if cfg!(windows) {
            &["cargo.exe", "cargo"]
        } else {
            &["cargo"]
        };
        let cargo = resolve_executable(None, cargo_names, &path_dirs).ok_or_else(|| {
            CoreError::ProcessFailed(
                "cargo not found. Install Rust/Cargo or configure CARGO_HOME in Toolchains".into(),
            )
        })?;
        if let Some(parent) = cargo.parent()
            && !parent.as_os_str().is_empty()
        {
            path_dirs.push(parent.to_path_buf());
        }
        let args = [
            "install",
            "--git",
            "https://github.com/harmony-contrib/ohpm-rs.git",
            "--tag",
            "ohpm-cli-v0.7.0",
            "ohpm-cli",
        ];
        let lock_path = arkdown_tool_prefix().join(".open-deveco-ohpm-rs-install.lock");
        let _lock = InstallLock::acquire(&lock_path, &session, label)?;
        self.run_install_command(
            &session, &cargo, &args, &env_pairs, &path_dirs, label, on_log,
        )?;
        let names: &[&str] = if cfg!(windows) {
            &["ohpm-rs.exe", "ohpmrs.exe"]
        } else {
            &["ohpm-rs", "ohpmrs"]
        };
        let resolved = resolve_executable(None, names, &path_dirs);
        if let Some(ref path) = resolved {
            on_log(format!("[ohpm-rs] installed at {}", path.display()));
        } else {
            on_log("[ohpm-rs] installation completed".into());
        }
        Ok(resolved)
    }

    #[allow(clippy::too_many_arguments)]
    fn run_install_command(
        &self,
        session: &InstallSession,
        program: &std::path::Path,
        args: &[&str],
        env_pairs: &[(String, String)],
        path_dirs: &[PathBuf],
        label: &str,
        on_log: &mut (dyn FnMut(String) + Send),
    ) -> CoreResult<()> {
        use std::io::{BufRead, BufReader};
        use std::process::{Command, Stdio};
        use std::sync::mpsc::TryRecvError;

        session.check(label)?;
        let mut cmd = Command::new(program);
        cmd.args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        configure_child_process(&mut cmd);
        for (k, v) in env_pairs {
            cmd.env(k, v);
        }
        if !path_dirs.is_empty() {
            let mut merged = path_dirs.to_vec();
            if let Some(existing) = std::env::var_os("PATH") {
                merged.extend(std::env::split_paths(&existing));
            }
            if let Ok(joined) = std::env::join_paths(merged) {
                cmd.env("PATH", joined);
            }
        }

        on_log(format!("$ {} {}", program.display(), args.join(" ")));
        let mut child = cmd.spawn().map_err(|e| {
            CoreError::ProcessFailed(format!("failed to start {}: {e}", program.display()))
        })?;
        let pid = child.id();
        if session.register_pid(pid) {
            session.terminate(&mut child);
            return Err(installation_cancelled(label));
        }
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let (tx, rx) = std::sync::mpsc::channel::<String>();
        let mut handles = Vec::new();
        for reader in [
            stdout.map(|s| Box::new(s) as Box<dyn std::io::Read + Send>),
            stderr.map(|s| Box::new(s) as Box<dyn std::io::Read + Send>),
        ]
        .into_iter()
        .flatten()
        {
            let tx = tx.clone();
            handles.push(std::thread::spawn(move || {
                for line in BufReader::new(reader).lines().map_while(Result::ok) {
                    if tx.send(line).is_err() {
                        break;
                    }
                }
            }));
        }
        drop(tx);

        let outcome = loop {
            while let Ok(line) = rx.try_recv() {
                on_log(line);
            }
            if session.cancelled() {
                session.terminate(&mut child);
                break Err(installation_cancelled(label));
            }
            if session.timed_out() {
                session.terminate(&mut child);
                log::warn!(
                    "{label} installation timed out after {}s",
                    self.install_timeout.as_secs()
                );
                on_log(format!(
                    "[{label}] installation timed out after {}s",
                    self.install_timeout.as_secs()
                ));
                break Err(installation_timed_out(label));
            }
            match session.try_wait(&mut child) {
                Ok(Some(status)) => {
                    break if status.success() {
                        Ok(())
                    } else {
                        Err(CoreError::ProcessFailed(format!(
                            "{} {} exited with status {status}",
                            program.display(),
                            args.join(" ")
                        )))
                    };
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(20)),
                Err(err) => {
                    session.terminate(&mut child);
                    break Err(CoreError::ProcessFailed(format!(
                        "failed to wait for {}: {err}",
                        program.display()
                    )));
                }
            }
        };

        // Drain and join output readers without ever waiting for a new line
        // from a process tree that has already been terminated.
        let mut readers_done = false;
        let grace = Instant::now() + Duration::from_millis(200);
        loop {
            match rx.try_recv() {
                Ok(line) => on_log(line),
                Err(TryRecvError::Disconnected) => {
                    readers_done = true;
                    break;
                }
                Err(TryRecvError::Empty) => {
                    if Instant::now() >= grace {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
        }
        if readers_done {
            for handle in handles {
                let _ = handle.join();
            }
        }
        outcome
    }
}

fn push_existing_dir(path_dirs: &mut Vec<PathBuf>, dir: PathBuf) {
    if dir.is_dir() && !path_dirs.contains(&dir) {
        path_dirs.push(dir);
    }
}

fn append_user_node_dirs(toolchain: &ToolchainSettings, path_dirs: &mut Vec<PathBuf>) {
    if let Some(sdk) = toolchain
        .sdk_path
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        && let Some(studio) = std::path::Path::new(sdk)
            .ancestors()
            .find(|dir| dir.join("tools/hvigor/bin").is_dir())
    {
        for rel in ["tools/node/bin", "tools/node"] {
            push_existing_dir(path_dirs, studio.join(rel));
        }
    }
    #[cfg(unix)]
    {
        if let Some(nvm_bin) = std::env::var_os("NVM_BIN")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
        {
            push_existing_dir(path_dirs, nvm_bin);
        }
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            for rel in [
                ".local/share/fnm/aliases/default/bin",
                ".volta/bin",
                ".npm-global/bin",
                ".local/bin",
            ] {
                push_existing_dir(path_dirs, home.join(rel));
            }
            #[cfg(target_os = "macos")]
            push_existing_dir(
                path_dirs,
                home.join("Library/Application Support/fnm/aliases/default/bin"),
            );
        }
        #[cfg(target_os = "macos")]
        push_existing_dir(path_dirs, PathBuf::from("/opt/homebrew/bin"));
        push_existing_dir(path_dirs, PathBuf::from("/usr/local/bin"));
    }
    #[cfg(windows)]
    {
        if let Some(dir) = std::env::var_os("NVM_SYMLINK")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
        {
            push_existing_dir(path_dirs, dir);
        }
        if let Some(appdata) = std::env::var_os("APPDATA")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
        {
            push_existing_dir(path_dirs, appdata.join("npm"));
            push_existing_dir(
                path_dirs,
                appdata.join("fnm").join("aliases").join("default"),
            );
        }
        if let Some(local) = std::env::var_os("LOCALAPPDATA")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
        {
            push_existing_dir(path_dirs, local.join("Programs").join("nodejs"));
            push_existing_dir(
                path_dirs,
                local.join("Microsoft").join("WinGet").join("Links"),
            );
        }
        if let Some(profile) = std::env::var_os("USERPROFILE")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
        {
            push_existing_dir(path_dirs, profile.join(".volta").join("bin"));
        }
        for key in ["ProgramFiles", "ProgramFiles(x86)"] {
            if let Some(dir) = std::env::var_os(key)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
            {
                push_existing_dir(path_dirs, dir.join("nodejs"));
            }
        }
    }
}

fn parse_arkdown_version(output: &str) -> Option<String> {
    let first = output.lines().find(|line| !line.trim().is_empty())?.trim();
    let trimmed = first.strip_prefix("arkdown").map_or(first, str::trim);
    let stripped = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    let token = stripped.split_whitespace().next()?;
    let core = token.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let _ = parts.next()?.parse::<u64>().ok()?;
    let _ = parts.next()?.parse::<u64>().ok()?;
    let _ = parts.next()?.parse::<u64>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some(token.to_owned())
}

fn resolve_tool(
    explicit: Option<&str>,
    tool: &str,
    names: &[&str],
    dirs: &[PathBuf],
) -> CoreResult<PathBuf> {
    if let Some(path) = explicit
        .map(str::trim)
        .filter(|v| !v.is_empty() && *v != tool && !names.contains(v))
    {
        let input = open_deveco_core::path::expand_user_input_path(path);
        return open_deveco_core::path::resolve_executable(&input, dirs).ok_or_else(|| {
            CoreError::ProcessFailed(format!("configured {tool} executable {path} was not found"))
        });
    }
    resolve_executable(None, names, dirs).ok_or_else(|| {
        CoreError::ProcessFailed(format!(
            "{tool} not found. Install {tool} or configure its path in Toolchains"
        ))
    })
}

fn arkdown_tool_prefix() -> PathBuf {
    open_deveco_core::AppPaths::discover()
        .data_dir
        .join("tools")
}

fn resolve_installed_arkdown(prefix: &Path) -> Option<PathBuf> {
    let names: &[&str] = if cfg!(windows) {
        &["arkdown.exe", "arkdown.cmd", "arkdown.bat", "arkdown"]
    } else {
        &["arkdown"]
    };
    let dirs = if cfg!(windows) {
        [prefix.to_path_buf(), prefix.join("bin")]
    } else {
        [prefix.join("bin"), prefix.to_path_buf()]
    };
    dirs.iter()
        .find_map(|dir| {
            names
                .iter()
                .map(|name| dir.join(name))
                .find(|path| path.is_file())
        })
        .and_then(|path| std::path::absolute(path).ok())
}

#[cfg(test)]
mod portable_tests {
    use super::*;

    #[test]
    fn parses_arkdown_version_across_platforms() {
        assert_eq!(parse_arkdown_version("0.1.9\r\n").as_deref(), Some("0.1.9"));
        assert_eq!(
            parse_arkdown_version("arkdown v0.1.10\n").as_deref(),
            Some("0.1.10")
        );
        assert_eq!(
            parse_arkdown_version("0.1.10-rc.1\r\n").as_deref(),
            Some("0.1.10-rc.1")
        );
        assert_eq!(parse_arkdown_version("not-a-version"), None);
        assert_eq!(parse_arkdown_version(""), None);
    }

    #[test]
    fn appends_sdk_bundled_node_dir_when_present() {
        let tmp = tempfile::tempdir().unwrap();
        let studio = tmp.path().join("deveco");
        let hvigor = studio.join("tools/hvigor/bin");
        let node = studio.join("tools/node");
        std::fs::create_dir_all(&hvigor).unwrap();
        std::fs::create_dir_all(&node).unwrap();
        let tools = ToolchainSettings {
            sdk_path: Some(studio.join("sdk").display().to_string()),
            ..Default::default()
        };
        let mut dirs = Vec::new();
        append_user_node_dirs(&tools, &mut dirs);
        assert!(dirs.contains(&node));
    }
}

#[cfg(all(test, unix))]
mod install_tests {
    use super::*;
    use open_deveco_core::BuildService;
    use std::ffi::OsString;
    use std::os::unix::fs::PermissionsExt;
    use std::sync::{Arc, Barrier, Mutex, MutexGuard};
    use std::time::{Duration, Instant};

    static ENV_LOCK: Mutex<()> = Mutex::new(());

    pub(super) struct TestEnv {
        _lock: MutexGuard<'static, ()>,
        saved: Vec<(&'static str, Option<OsString>)>,
    }

    impl TestEnv {
        pub(super) fn new() -> Self {
            Self {
                _lock: ENV_LOCK.lock().unwrap_or_else(|err| err.into_inner()),
                saved: Vec::new(),
            }
        }

        pub(super) fn set_path(&mut self, key: &'static str, value: &Path) {
            if !self.saved.iter().any(|(saved, _)| *saved == key) {
                self.saved.push((key, std::env::var_os(key)));
            }
            // SAFETY: every test that mutates process environment holds ENV_LOCK
            // for the whole test, and the previous values are restored on drop.
            unsafe { std::env::set_var(key, value) };
        }
    }

    impl Drop for TestEnv {
        fn drop(&mut self) {
            for (key, value) in self.saved.drain(..).rev() {
                // SAFETY: this guard only restores values it saved while holding ENV_LOCK.
                unsafe {
                    match value {
                        Some(value) => std::env::set_var(key, value),
                        None => std::env::remove_var(key),
                    }
                }
            }
        }
    }

    struct RestorePermissions(PathBuf);

    impl Drop for RestorePermissions {
        fn drop(&mut self) {
            fn restore(path: &Path) {
                let Ok(meta) = std::fs::symlink_metadata(path) else {
                    return;
                };
                if meta.is_dir() {
                    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755));
                    if let Ok(entries) = std::fs::read_dir(path) {
                        for entry in entries.flatten() {
                            restore(&entry.path());
                        }
                    }
                } else {
                    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o644));
                }
            }
            restore(&self.0);
        }
    }

    fn write_executable(path: &Path, body: &str, mode: u32) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, body).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    fn set_readonly_tree(root: &Path) {
        fn walk(path: &Path) {
            let meta = std::fs::symlink_metadata(path).unwrap();
            if meta.is_dir() {
                for entry in std::fs::read_dir(path).unwrap() {
                    walk(&entry.unwrap().path());
                }
                std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o555)).unwrap();
            } else {
                std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o555)).unwrap();
            }
        }
        walk(root);
    }

    struct FakeStudio {
        studio: PathBuf,
        stale_arkdown: PathBuf,
        record: PathBuf,
    }

    fn setup_fake_studio(tmp: &Path, version_line: &str) -> FakeStudio {
        let studio = tmp.join("DevEco Studio.app/Contents");
        std::fs::create_dir_all(studio.join("tools/hvigor/bin")).unwrap();
        std::fs::create_dir_all(studio.join("tools/node/bin")).unwrap();
        std::fs::create_dir_all(studio.join("sdk")).unwrap();
        let record = tmp.join("npm-args.log");
        let npm = studio.join("tools/node/bin/npm");
        let script = format!(
            r#"#!/bin/sh
record='{record}'
printf '%s\n' "$@" > "$record"
prefix=""
prev=""
for arg in "$@"; do
  if [ "$prev" = "--prefix" ]; then
    prefix="$arg"
  fi
  prev="$arg"
done
if [ -z "$prefix" ]; then
  prefix="$(cd "$(dirname "$0")/.." && pwd)"
fi
mkdir -p "$prefix/bin" "$prefix/lib/node_modules/@ohos-rs/arkdown" || exit 1
cat > "$prefix/bin/arkdown" <<'ARKDOWN_EOF'
#!/bin/sh
echo '{version_line}'
ARKDOWN_EOF
chmod +x "$prefix/bin/arkdown"
echo "added 1 package"
"#,
            record = record.display(),
            version_line = version_line,
        );
        write_executable(&npm, &script, 0o755);
        let stale_arkdown = studio.join("tools/node/bin/arkdown");
        write_executable(&stale_arkdown, "#!/bin/sh\necho 'arkdown 0.1.9'\n", 0o755);
        FakeStudio {
            studio,
            stale_arkdown,
            record,
        }
    }

    fn toolchain_for(studio: &FakeStudio) -> ToolchainSettings {
        ToolchainSettings {
            sdk_path: Some(studio.studio.join("sdk").display().to_string()),
            node_path: Some(
                studio
                    .studio
                    .join("tools/node/bin/node")
                    .display()
                    .to_string(),
            ),
            arkdown_path: Some(studio.stale_arkdown.display().to_string()),
            ..Default::default()
        }
    }

    fn recorded_args(record: &Path) -> Vec<String> {
        std::fs::read_to_string(record)
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    fn assert_install_uses_user_prefix(studio: &FakeStudio, expected_prefix: &Path) {
        let runner = BuildRunner::new();
        let toolchain = toolchain_for(studio);
        let mut logs = Vec::new();
        let resolved = runner
            .install_arkdown_cli(&toolchain, &mut |line| logs.push(line))
            .unwrap()
            .expect("verified arkdown path");
        assert_eq!(resolved, expected_prefix.join("bin/arkdown"));
        assert!(resolved.starts_with(expected_prefix));
        assert!(logs.iter().any(|line| line.contains("installed at")));

        let args = recorded_args(&studio.record);
        let prefix_pos = args
            .iter()
            .position(|arg| arg == "--prefix")
            .expect("npm must receive --prefix");
        assert_eq!(Path::new(&args[prefix_pos + 1]), expected_prefix);
        assert!(args.iter().any(|arg| arg == "install"));
        assert!(args.iter().any(|arg| arg == "-g"));
        assert!(args.iter().any(|arg| arg == "@ohos-rs/arkdown@latest"));

        assert_eq!(
            std::fs::read_to_string(&studio.stale_arkdown)
                .unwrap()
                .trim(),
            "#!/bin/sh\necho 'arkdown 0.1.9'"
        );
        assert!(!studio.studio.join("tools/node/lib").exists());

        let installed = ToolchainSettings {
            arkdown_path: Some(resolved.display().to_string()),
            ..Default::default()
        };
        assert_eq!(
            runner
                .detect_arkdown_version(&installed)
                .unwrap()
                .as_deref(),
            Some("0.1.11")
        );
    }

    #[test]
    fn installs_into_open_deveco_tools_even_when_bundled_npm_app_is_writable() {
        let tmp = tempfile::tempdir().unwrap();
        let profile = tmp.path().join("profile");
        let mut env = TestEnv::new();
        env.set_path("OPEN_DEVECO_HOME", &profile);
        let studio = setup_fake_studio(tmp.path(), "arkdown 0.1.11");
        assert_install_uses_user_prefix(&studio, &profile.join("data/tools"));
    }

    #[test]
    fn installs_into_open_deveco_tools_when_bundled_npm_app_is_read_only() {
        let tmp = tempfile::tempdir().unwrap();
        let profile = tmp.path().join("profile");
        let mut env = TestEnv::new();
        env.set_path("OPEN_DEVECO_HOME", &profile);
        let studio = setup_fake_studio(tmp.path(), "arkdown 0.1.11");
        let _restore = RestorePermissions(studio.studio.clone());
        set_readonly_tree(&studio.studio);
        assert_install_uses_user_prefix(&studio, &profile.join("data/tools"));
    }

    #[test]
    fn custom_open_deveco_home_isolates_installed_arkdown_from_home_local() {
        let tmp = tempfile::tempdir().unwrap();
        let custom_home = tmp.path().join("portable profile");
        let fake_user_home = tmp.path().join("user-home");
        let mut env = TestEnv::new();
        env.set_path("HOME", &fake_user_home);
        env.set_path("OPEN_DEVECO_HOME", &custom_home);
        let studio = setup_fake_studio(tmp.path(), "arkdown 0.1.11");
        let expected = custom_home.join("data/tools");
        assert_install_uses_user_prefix(&studio, &expected);
        assert!(!expected.starts_with(&fake_user_home));
        assert!(!fake_user_home.join(".local").exists());
    }

    #[test]
    fn errors_when_installed_cli_fails_version_verification() {
        let tmp = tempfile::tempdir().unwrap();
        let profile = tmp.path().join("profile");
        let mut env = TestEnv::new();
        env.set_path("OPEN_DEVECO_HOME", &profile);
        let studio = setup_fake_studio(tmp.path(), "not-a-version");
        let runner = BuildRunner::new();
        let mut logs = Vec::new();
        let error = runner
            .install_arkdown_cli(&toolchain_for(&studio), &mut |line| logs.push(line))
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("could not be verified"),
            "unexpected error: {error}"
        );
        assert!(
            recorded_args(&studio.record)
                .iter()
                .any(|arg| arg == "--prefix")
        );
    }

    fn toolchain_for_npm(npm: &Path) -> ToolchainSettings {
        ToolchainSettings {
            node_path: Some(npm.display().to_string()),
            arkdown_path: Some(npm.with_file_name("missing-arkdown").display().to_string()),
            ..Default::default()
        }
    }

    fn process_exists(pid: u32) -> bool {
        // SAFETY: signal 0 performs only an existence/permission check.
        if unsafe { libc::kill(pid as libc::pid_t, 0) } == 0 {
            return true;
        }
        std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
    }

    fn wait_for_pids(path: &Path, min: usize) -> Vec<u32> {
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            let pids: Vec<u32> = std::fs::read_to_string(path)
                .unwrap_or_default()
                .lines()
                .filter_map(|line| line.trim().parse().ok())
                .collect();
            if pids.len() >= min {
                return pids;
            }
            assert!(
                Instant::now() < deadline,
                "expected at least {min} installer PIDs in {}, saw {pids:?}",
                path.display()
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn wait_processes_gone(pids: &[u32]) {
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            let alive: Vec<u32> = pids
                .iter()
                .copied()
                .filter(|pid| process_exists(*pid))
                .collect();
            if alive.is_empty() {
                return;
            }
            if Instant::now() >= deadline {
                panic!("installer process tree still alive: {alive:?}");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Fake npm that writes shell + child PIDs, sleeps silently, and only
    /// installs a stub arkdown after an optional gate file appears.
    fn slow_install_script(pid_file: &Path, release: Option<&Path>) -> String {
        let gate = match release {
            Some(release) => format!(
                "if [ ! -f \"{}\" ]; then\nsleep 60 &\necho $! >> \"{}\"\nwait\nfi\n",
                release.display(),
                pid_file.display()
            ),
            None => format!("sleep 60 &\necho $! >> \"{}\"\nwait\n", pid_file.display()),
        };
        format!(
            "#!/bin/sh\necho $$ >> \"{pid}\"\n{gate}prefix=\"\"\nprev=\"\"\nfor arg in \"$@\"; do\n  if [ \"$prev\" = \"--prefix\" ]; then prefix=\"$arg\"; fi\n  prev=\"$arg\"\ndone\nmkdir -p \"$prefix/bin\"\ncat > \"$prefix/bin/arkdown\" <<'ARKDOWN_EOF'\n#!/bin/sh\necho 'arkdown 0.1.11'\nARKDOWN_EOF\nchmod +x \"$prefix/bin/arkdown\"\necho \"added 1 package\"\n",
            pid = pid_file.display(),
            gate = gate,
        )
    }

    #[test]
    fn silent_install_cancellation_reaps_process_tree() {
        let tmp = tempfile::tempdir().unwrap();
        let profile = tmp.path().join("profile");
        let mut env = TestEnv::new();
        env.set_path("OPEN_DEVECO_HOME", &profile);
        let bin = tmp.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let npm = bin.join("npm");
        let pid_file = tmp.path().join("pids");
        write_executable(&npm, &slow_install_script(&pid_file, None), 0o755);

        let runner = Arc::new(BuildRunner::new());
        let toolchain = toolchain_for_npm(&npm);
        let worker = {
            let runner = Arc::clone(&runner);
            std::thread::spawn(move || {
                let mut logs = Vec::new();
                let result = runner.install_arkdown_cli(&toolchain, &mut |line| logs.push(line));
                (result, logs)
            })
        };
        let pids = wait_for_pids(&pid_file, 2);
        runner.cancel_active().unwrap();
        let (result, _logs) = worker.join().unwrap();
        let error = result.unwrap_err().to_string();
        assert!(
            error.contains("arkdown installation cancelled"),
            "unexpected error: {error}"
        );
        wait_processes_gone(&pids);
    }

    #[test]
    fn silent_install_times_out_and_reaps_process_tree() {
        let tmp = tempfile::tempdir().unwrap();
        let profile = tmp.path().join("profile");
        let mut env = TestEnv::new();
        env.set_path("OPEN_DEVECO_HOME", &profile);
        let bin = tmp.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let npm = bin.join("npm");
        let pid_file = tmp.path().join("pids");
        write_executable(&npm, &slow_install_script(&pid_file, None), 0o755);

        let runner = Arc::new(BuildRunner::new().with_install_timeout(Duration::from_millis(750)));
        let toolchain = toolchain_for_npm(&npm);
        let worker = {
            let runner = Arc::clone(&runner);
            std::thread::spawn(move || {
                let mut logs = Vec::new();
                let result = runner.install_arkdown_cli(&toolchain, &mut |line| logs.push(line));
                (result, logs)
            })
        };
        let pids = wait_for_pids(&pid_file, 2);
        let (result, logs) = worker.join().unwrap();
        let error = result.unwrap_err().to_string();
        assert!(
            error.contains("arkdown installation timed out"),
            "unexpected error: {error}"
        );
        assert!(
            logs.iter().any(|line| line.contains("timed out")),
            "missing timeout log: {logs:?}"
        );
        wait_processes_gone(&pids);
    }

    #[test]
    fn exit_hook_cancels_active_install_and_releases_prefix_lock() {
        let tmp = tempfile::tempdir().unwrap();
        let profile = tmp.path().join("profile");
        let mut env = TestEnv::new();
        env.set_path("OPEN_DEVECO_HOME", &profile);
        let bin = tmp.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let npm = bin.join("npm");
        let pid_file = tmp.path().join("pids");
        let release = tmp.path().join("release");
        write_executable(&npm, &slow_install_script(&pid_file, Some(&release)), 0o755);

        let runner = Arc::new(BuildRunner::new());
        let toolchain = toolchain_for_npm(&npm);
        let worker = {
            let runner = Arc::clone(&runner);
            let toolchain = toolchain.clone();
            std::thread::spawn(move || {
                let mut logs = Vec::new();
                let result = runner.install_arkdown_cli(&toolchain, &mut |line| logs.push(line));
                (result, logs)
            })
        };
        let pids = wait_for_pids(&pid_file, 2);
        runner.cancel_tool_installs().unwrap();
        let (result, _logs) = worker.join().unwrap();
        let error = result.unwrap_err().to_string();
        assert!(
            error.contains("arkdown installation cancelled"),
            "unexpected error: {error}"
        );
        wait_processes_gone(&pids);

        std::fs::write(&release, "go").unwrap();
        let resolved = BuildRunner::new()
            .install_arkdown_cli(&toolchain, &mut |_| {})
            .unwrap()
            .expect("released prefix lock allows a fresh install");
        assert!(resolved.starts_with(profile.join("data/tools")));
    }

    #[test]
    fn concurrent_installs_to_same_prefix_are_serialized() {
        let tmp = tempfile::tempdir().unwrap();
        let profile = tmp.path().join("profile");
        let mut env = TestEnv::new();
        env.set_path("OPEN_DEVECO_HOME", &profile);
        let bin = tmp.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let npm = bin.join("npm");
        let record = tmp.path().join("record.log");
        let script = format!(
            "#!/bin/sh\necho \"enter $$\" >> \"{record}\"\nsleep 0.3\necho \"leave $$\" >> \"{record}\"\nprefix=\"\"\nprev=\"\"\nfor arg in \"$@\"; do\n  if [ \"$prev\" = \"--prefix\" ]; then prefix=\"$arg\"; fi\n  prev=\"$arg\"\ndone\nmkdir -p \"$prefix/bin\"\ncat > \"$prefix/bin/arkdown\" <<'ARKDOWN_EOF'\n#!/bin/sh\necho 'arkdown 0.1.11'\nARKDOWN_EOF\nchmod +x \"$prefix/bin/arkdown\"\necho \"added 1 package\"\n",
            record = record.display()
        );
        write_executable(&npm, &script, 0o755);

        let toolchain = toolchain_for_npm(&npm);
        let barrier = Arc::new(Barrier::new(3));
        let mut workers = Vec::new();
        for _ in 0..2 {
            let barrier = Arc::clone(&barrier);
            let toolchain = toolchain.clone();
            workers.push(std::thread::spawn(move || {
                let runner = BuildRunner::new();
                barrier.wait();
                runner.install_arkdown_cli(&toolchain, &mut |_| {})
            }));
        }
        barrier.wait();
        for worker in workers {
            worker
                .join()
                .unwrap()
                .expect("serialized install should succeed");
        }

        let lines: Vec<String> = std::fs::read_to_string(&record)
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect();
        assert_eq!(lines.len(), 4, "record: {lines:?}");
        assert!(lines[0].starts_with("enter "), "record: {lines:?}");
        assert!(lines[1].starts_with("leave "), "record: {lines:?}");
        assert!(lines[2].starts_with("enter "), "record: {lines:?}");
        assert!(lines[3].starts_with("leave "), "record: {lines:?}");
        let pid = |line: &str| line.split_whitespace().nth(1).unwrap().to_owned();
        assert_eq!(pid(&lines[0]), pid(&lines[1]));
        assert_eq!(pid(&lines[2]), pid(&lines[3]));
        assert_ne!(pid(&lines[0]), pid(&lines[2]));
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    #[test]
    fn preserve_the_selected_dispatcher_name() {
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("dispatcher");
        std::fs::write(&target, b"").unwrap();
        for name in ["arkdown", "other"] {
            let alias = tmp.path().join(name);
            std::os::unix::fs::symlink(&target, &alias).unwrap();
            let tools = ToolchainSettings {
                arkdown_path: Some(format!("\"{}\"", alias.display())),
                ..Default::default()
            };
            assert_eq!(BuildRunner::resolve_arkdown(&tools, &[]).unwrap(), alias);
        }
    }

    #[test]
    fn detects_installed_arkdown_version_and_handles_missing_or_invalid() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir().unwrap();
        let runner = BuildRunner::new();
        let missing = ToolchainSettings {
            arkdown_path: Some(tmp.path().join("missing-arkdown").display().to_string()),
            ..Default::default()
        };
        assert_eq!(runner.detect_arkdown_version(&missing).unwrap(), None);

        let tool = tmp.path().join("arkdown");
        for (script_body, expected) in [
            ("#!/bin/sh\necho 0.1.9\n", Some("0.1.9")),
            ("#!/bin/sh\necho 'arkdown v0.1.10'\n", Some("0.1.10")),
            ("#!/bin/sh\necho '0.1.10-rc.1'\n", Some("0.1.10-rc.1")),
            ("#!/bin/sh\necho 'not-a-version'\n", None),
            ("#!/bin/sh\nexit 1\n", None),
        ] {
            std::fs::write(&tool, script_body).unwrap();
            let mut perms = std::fs::metadata(&tool).unwrap().permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(&tool, perms).unwrap();
            let tools = ToolchainSettings {
                arkdown_path: Some(tool.display().to_string()),
                ..Default::default()
            };
            assert_eq!(
                runner.detect_arkdown_version(&tools).unwrap().as_deref(),
                expected
            );
        }
    }

    #[test]
    fn plans_global_install_without_spawning_and_runs_fake_npm_only_on_request() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir().unwrap();
        let bin = tmp.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let recorder = tmp.path().join("npm-recorder.log");
        let npm = bin.join("npm");
        std::fs::write(
            &npm,
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" >> \"{}\"\nmkdir -p \"$5/bin\"\nprintf '#!/bin/sh\\necho arkdown 0.1.11\\n' > \"$5/bin/arkdown\"\nchmod +x \"$5/bin/arkdown\"\necho 'added 1 package in 0.1s'\n",
                recorder.display()
            ),
        )
        .unwrap();
        let mut perms = std::fs::metadata(&npm).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&npm, perms).unwrap();

        let profile = tmp.path().join("profile");
        let mut env = super::install_tests::TestEnv::new();
        env.set_path("OPEN_DEVECO_HOME", &profile);
        let expected_prefix = profile.join("data").join("tools");
        let tools = ToolchainSettings {
            node_path: Some(npm.display().to_string()),
            arkdown_path: Some(tmp.path().join("missing-arkdown").display().to_string()),
            ..Default::default()
        };
        let plan = BuildRunner::plan_arkdown_install(&tools);
        assert_eq!(
            plan.command,
            format!(
                "npm install -g @ohos-rs/arkdown@latest --prefix {}",
                expected_prefix.display()
            )
        );
        assert_eq!(plan.target_dir, expected_prefix);
        assert_eq!(plan.prefix, Some(expected_prefix.clone()));
        assert_eq!(
            plan.args[0..3],
            ["install", "-g", "@ohos-rs/arkdown@latest"]
        );
        assert_eq!(plan.args[3], "--prefix");
        assert_eq!(plan.args[4], expected_prefix.display().to_string());
        assert!(!recorder.exists(), "planning must not invoke npm");

        let runner = BuildRunner::new();
        let mut logs = Vec::new();
        let resolved = runner
            .install_arkdown_cli(&tools, &mut |line| logs.push(line))
            .unwrap();
        assert_eq!(resolved, Some(expected_prefix.join("bin").join("arkdown")));
        assert_eq!(
            std::fs::read_to_string(&recorder).unwrap().trim(),
            format!(
                "install\n-g\n@ohos-rs/arkdown@latest\n--prefix\n{}",
                expected_prefix.display()
            )
        );
        assert!(logs.iter().any(|line| line.contains("added 1 package")));
        assert!(logs.iter().any(|line| line.contains("installed at")));
    }
}
