use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use open_deveco_core::{CoreError, CoreResult, ToolInstallPlan, ToolchainSettings};

use crate::runner::resolve_executable;

/// 构建与签名流水线运行器。
#[derive(Default)]
pub struct BuildRunner {
    pub(super) adapters: crate::adapter::Adapters,
    #[cfg(test)]
    pub(super) signing_dir: Option<PathBuf>,
    pub(super) stream_output: Arc<Mutex<Vec<String>>>,
    pub(super) cancel_flag: Arc<AtomicBool>,
    pub(super) plugins: Option<Arc<dyn open_deveco_core::plugin::PluginService>>,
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
                    let _ = child.kill();
                    let _ = child.wait();
                    log::warn!("Timed out probing arkdown version at {}", arkdown.display());
                    return None;
                }
                Err(err) => {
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
        self.run_install_command(&npm, &args, &env_pairs, &install_dirs, "arkdown", on_log)?;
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
        self.run_install_command(&cargo, &args, &env_pairs, &path_dirs, "ohpm-rs", on_log)?;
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

    fn run_install_command(
        &self,
        program: &std::path::Path,
        args: &[&str],
        env_pairs: &[(String, String)],
        path_dirs: &[PathBuf],
        label: &str,
        on_log: &mut (dyn FnMut(String) + Send),
    ) -> CoreResult<()> {
        use std::io::{BufRead, BufReader};
        use std::process::{Command, Stdio};
        use std::sync::atomic::Ordering;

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
        self.cancel_flag.store(false, Ordering::SeqCst);
        let mut child = cmd.spawn().map_err(|e| {
            CoreError::ProcessFailed(format!("failed to start {}: {e}", program.display()))
        })?;
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let (tx, rx) = std::sync::mpsc::channel::<String>();
        let handles: Vec<_> = [
            stdout.map(|s| Box::new(s) as Box<dyn std::io::Read + Send>),
            stderr.map(|s| Box::new(s) as Box<dyn std::io::Read + Send>),
        ]
        .into_iter()
        .flatten()
        .map(|reader| {
            let tx = tx.clone();
            std::thread::spawn(move || {
                for line in BufReader::new(reader).lines().map_while(Result::ok) {
                    let _ = tx.send(line);
                }
            })
        })
        .collect();
        drop(tx);

        for line in rx {
            on_log(line);
            if self.cancel_flag.load(Ordering::SeqCst) {
                let _ = child.kill();
                let _ = child.wait();
                return Err(CoreError::ProcessFailed(format!(
                    "{label} installation cancelled"
                )));
            }
        }
        for handle in handles {
            let _ = handle.join();
        }
        let status = child.wait().map_err(|e| {
            CoreError::ProcessFailed(format!("failed to wait for {}: {e}", program.display()))
        })?;
        if !status.success() {
            return Err(CoreError::ProcessFailed(format!(
                "{} {} exited with status {status}",
                program.display(),
                args.join(" ")
            )));
        }
        Ok(())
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
    use std::ffi::OsString;
    use std::os::unix::fs::PermissionsExt;
    use std::sync::{Mutex, MutexGuard};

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
