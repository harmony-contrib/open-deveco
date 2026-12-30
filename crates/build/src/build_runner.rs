use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use open_deveco_core::{CoreError, CoreResult, ToolchainSettings};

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
        use std::io::Read;
        use std::process::{Command, Stdio};
        use std::time::{Duration, Instant};

        let (env_pairs, mut path_dirs) = crate::runner::toolchain_env_and_paths(toolchain);
        append_user_node_dirs(toolchain, &mut path_dirs);
        let Ok(arkdown) = Self::resolve_arkdown(toolchain, &path_dirs) else {
            return Ok(None);
        };
        let mut cmd = Command::new(&arkdown);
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
        for (k, v) in &env_pairs {
            cmd.env(k, v);
        }
        if !path_dirs.is_empty() {
            let mut merged = path_dirs;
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
                return Ok(None);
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
                    return Ok(None);
                }
                Err(err) => {
                    log::warn!("Failed waiting for arkdown --version: {err}");
                    return Ok(None);
                }
            }
        };
        let stdout = stdout_handle
            .and_then(|handle| handle.join().ok())
            .unwrap_or_default();
        if !status.success() {
            log::warn!("arkdown --version exited with status {status}");
            return Ok(None);
        }
        Ok(parse_arkdown_version(&stdout))
    }

    pub(super) fn install_arkdown_cli(
        &self,
        toolchain: &ToolchainSettings,
        on_log: &mut (dyn FnMut(String) + Send),
    ) -> CoreResult<Option<PathBuf>> {
        let (env_pairs, mut path_dirs) = crate::runner::toolchain_env_and_paths(toolchain);
        append_user_node_dirs(toolchain, &mut path_dirs);
        let npm_names: &[&str] = if cfg!(windows) {
            &["npm.cmd", "npm.exe", "npm"]
        } else {
            &["npm"]
        };
        let npm = resolve_executable(None, npm_names, &path_dirs).ok_or_else(|| {
            CoreError::ProcessFailed(
                "npm not found. Install Node.js or configure its path in Toolchains".into(),
            )
        })?;
        if let Some(parent) = npm.parent()
            && !parent.as_os_str().is_empty()
        {
            path_dirs.push(parent.to_path_buf());
        }
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut args = vec!["install", "-g", "@ohos-rs/arkdown@latest"];
        #[cfg(unix)]
        let prefix_dir = {
            // If npm lives under a read-only system/root prefix (such as
            // DevEco Studio's bundled /opt/devecostudio/tools/node), install
            // into ~/.local so `npm install -g` succeeds without EACCES.
            let ro_prefix = npm
                .parent()
                .and_then(|bin| bin.parent())
                .is_some_and(|prefix| {
                    let lib = prefix.join("lib").join("node_modules");
                    !is_writable_dir(prefix) || (lib.exists() && !is_writable_dir(&lib))
                });
            if ro_prefix {
                std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local"))
            } else {
                None
            }
        };
        #[cfg(unix)]
        let prefix_str = prefix_dir.as_ref().map(|p| {
            let bin = p.join("bin");
            if !path_dirs.contains(&bin) {
                path_dirs.push(bin);
            }
            p.display().to_string()
        });
        #[cfg(unix)]
        if let Some(ref prefix) = prefix_str {
            args.push("--prefix");
            args.push(prefix.as_str());
        }
        self.run_install_command(&npm, &args, &env_pairs, &path_dirs, "arkdown", on_log)?;
        let resolved = Self::resolve_arkdown(toolchain, &path_dirs).ok();
        if let Some(ref path) = resolved {
            on_log(format!("[arkdown] installed at {}", path.display()));
        } else {
            on_log("[arkdown] installation completed".into());
        }
        Ok(resolved)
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
        for key in ["NVM_SYMLINK"] {
            if let Some(dir) = std::env::var_os(key)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
            {
                push_existing_dir(path_dirs, dir);
            }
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

#[cfg(unix)]
fn is_writable_dir(dir: &std::path::Path) -> bool {
    let probe = dir.join(format!(".open-deveco-write-check-{}", std::process::id()));
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
    {
        Ok(_) => {
            let _ = std::fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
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
}
