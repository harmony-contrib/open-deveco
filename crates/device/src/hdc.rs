//! `hdc` CLI 双模式设备通信封装（枚举设备、端口转发、包安装与 Ability 拉起）。

mod diagnostics;
#[cfg(all(test, unix))]
mod discovery_tests;
pub(crate) use diagnostics::check;

use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use open_deveco_core::{
    CoreError, CoreResult, DeviceInfo, DeviceState, LaunchConfig, ToolchainSettings,
};

/// 根据配置与常见 OpenHarmony/HarmonyOS SDK 目录解析 `hdc` 可执行文件路径。
pub fn resolve_hdc(toolchain: &ToolchainSettings) -> CoreResult<PathBuf> {
    if let Some(explicit) = toolchain
        .hdc_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let p = PathBuf::from(explicit);
        if p.is_file() {
            return Ok(p);
        }
        return Err(CoreError::ProcessFailed(format!(
            "configured hdc executable not found: {}",
            p.display()
        )));
    }

    let names = if cfg!(target_os = "windows") {
        &["hdc.exe", "hdc"][..]
    } else {
        &["hdc"][..]
    };

    if let Some(sdk) = toolchain
        .sdk_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let sdk_dir = Path::new(sdk);
        for dir in [
            sdk_dir.join("toolchains"),
            sdk_dir.join("default/openharmony/toolchains"),
            sdk_dir.join("default/hms/toolchains"),
        ] {
            for name in names {
                let c = dir.join(name);
                if c.is_file() {
                    return Ok(c);
                }
            }
        }
    }

    if let Some(path_var) = env::var_os("PATH") {
        for dir in env::split_paths(&path_var) {
            for name in names {
                let c = dir.join(name);
                if c.is_file() {
                    return Ok(c);
                }
            }
        }
    }

    Err(CoreError::ProcessFailed(
        "hdc executable not found (configure hdc path in Toolchain Settings or add to PATH)"
            .to_owned(),
    ))
}

/// 解析 `hdc list targets -v` 或 `hdc list targets` 输出。
pub fn parse_list_targets(stdout: &str) -> Vec<DeviceInfo> {
    let mut devices = Vec::new();
    for raw in stdout.lines() {
        let line = raw.trim();
        if line.is_empty()
            || line
                .split_whitespace()
                .next()
                .is_some_and(|id| id.eq_ignore_ascii_case("[Empty]"))
            || line.starts_with("Target")
            || line.starts_with("---")
        {
            continue;
        }

        let cols: Vec<&str> = line.split_whitespace().collect();
        let Some(&id) = cols.first() else {
            continue;
        };

        let state = cols
            .get(2)
            .or_else(|| cols.get(1))
            .map(|s| parse_device_state(s))
            .unwrap_or(DeviceState::Online);

        let transport = cols.get(1).copied().unwrap_or("USB");
        let is_emulator = id.contains("emulator")
            || id.starts_with("127.0.0.1:")
            || id.starts_with("localhost:")
            || line.to_ascii_lowercase().contains("emulator");
        let name = if is_emulator {
            format!("Emulator ({id})")
        } else {
            format!("{id} [{transport}]")
        };

        devices.push(DeviceInfo {
            id: id.to_owned(),
            name,
            is_emulator,
            state,
        });
    }
    devices
}

fn parse_device_state(token: &str) -> DeviceState {
    let lower = token.trim().to_ascii_lowercase();
    if lower.contains("unauth") {
        DeviceState::Unauthorized
    } else if lower.contains("offline") || lower.contains("disconnect") {
        DeviceState::Offline
    } else {
        DeviceState::Online
    }
}

pub fn check_hdc_output_error(stdout: &str, stderr: &str) -> Option<String> {
    let combined = format!("{stdout}\n{stderr}");
    for line in combined.lines() {
        let t = line.trim();
        let lower = t.to_ascii_lowercase();
        if lower.contains("[fail]")
            || lower.contains("failure")
            || lower.contains("error:")
            || lower.contains("fail to ")
            || lower.contains("failed to ")
            || lower.contains("unauthorized")
            || lower.contains("permission denied")
            || lower.contains("operation not permitted")
        {
            return Some(t.to_owned());
        }
    }
    None
}

fn bounded_command(program: &Path, args: &[String]) -> std::io::Result<std::process::Output> {
    execute(program, args, Duration::from_secs(120), None)
}

/// Bounded profiler traffic. Neither shell dumps nor app data enter the error log.
pub(super) fn run_cancellable(
    tc: &ToolchainSettings,
    device: &str,
    args: &[&str],
    cancel: &AtomicBool,
    timeout: Duration,
) -> CoreResult<String> {
    if device.is_empty()
        || device.starts_with('-')
        || device.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(CoreError::InvalidInput("Invalid device ID".into()));
    }
    let full: Vec<String> = ["-t", device]
        .into_iter()
        .chain(args.iter().copied())
        .map(str::to_owned)
        .collect();
    let output = execute(&resolve_hdc(tc)?, &full, timeout, Some(cancel))
        .map_err(|e| CoreError::ProcessFailed(format!("HDC: {e}")))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    // A service on a restricted build may decline an optional probe. Individual
    // shell sections are parsed separately; file transfers require full success.
    if !output.status.success()
        || stdout.trim_start().starts_with("[Fail]")
        || check_hdc_output_error("", &stderr).is_some()
        || (args.first() != Some(&"shell") && check_hdc_output_error(&stdout, "").is_some())
    {
        return Err(CoreError::ProcessFailed(
            "Profiler HDC request failed".into(),
        ));
    }
    Ok(stdout.into_owned())
}

pub(super) fn execute(
    program: &Path,
    args: &[String],
    timeout: Duration,
    cancel: Option<&AtomicBool>,
) -> std::io::Result<std::process::Output> {
    use std::{io::Read, process::Stdio, time::Instant};
    let cancelled = || cancel.is_some_and(|c| c.load(Ordering::Acquire));
    if cancelled() {
        return Err(std::io::Error::other("HDC cancelled"));
    }
    let mut child = Command::new(program)
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .stdin(Stdio::null())
        .spawn()?;
    let read = |stream: Box<dyn Read + Send>, limit: u64| {
        let limit = if cancel.is_some() { limit } else { u64::MAX };
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            stream
                .take(limit.saturating_add(1))
                .read_to_end(&mut bytes)?;
            if bytes.len() as u64 > limit {
                return Err(std::io::Error::other("HDC output too large"));
            }
            Ok::<_, std::io::Error>(bytes)
        })
    };
    let out = read(Box::new(child.stdout.take().unwrap()), 4 * 1024 * 1024);
    let err = read(Box::new(child.stderr.take().unwrap()), 4096);
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()?
            && out.is_finished()
            && err.is_finished()
        {
            break status;
        }
        if cancelled() || start.elapsed() >= timeout {
            let _ = child.kill();
            child.wait()?;
            if cancelled() {
                return Err(std::io::Error::other("HDC cancelled"));
            }
            return Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "HDC timed out",
            ));
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    Ok(std::process::Output {
        status,
        stdout: out
            .join()
            .map_err(|_| std::io::Error::other("hdc stdout"))??,
        stderr: err
            .join()
            .map_err(|_| std::io::Error::other("hdc stderr"))??,
    })
}

pub(super) fn signing_udid(toolchain: &ToolchainSettings, device: &str) -> CoreResult<String> {
    let failure = || CoreError::ProcessFailed("Cannot read selected device UDID".into());
    if device.is_empty() || device.starts_with('-') || device.chars().any(char::is_whitespace) {
        return Err(failure());
    }
    let out = run_hdc(
        toolchain,
        &[
            "-t".into(),
            device.into(),
            "shell".into(),
            "bm".into(),
            "get".into(),
            "-u".into(),
        ],
    )
    .map_err(|_| failure())?;
    parse_udid(&out).ok_or_else(failure)
}

fn parse_udid(out: &str) -> Option<String> {
    let mut values = out
        .lines()
        .map(str::trim)
        .map(|s| {
            s.strip_prefix("udid:")
                .or_else(|| s.strip_prefix("UDID:"))
                .unwrap_or(s)
                .trim()
        })
        .filter(|s| {
            (32..=128).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
        });
    let udid = values.next()?;
    values.next().is_none().then(|| udid.to_owned())
}

#[test]
fn signing_identifier_does_not_use_serial_or_ambiguous_output() {
    let id = "AB".repeat(32);
    assert_eq!(parse_udid(&format!("udid: {id}\r\n")), Some(id.clone()));
    for invalid in [
        "serial123".to_owned(),
        format!("{id}\n{id}"),
        format!("Error: {id}"),
    ] {
        assert_eq!(parse_udid(&invalid), None);
    }
}

pub(super) fn apply_patch(
    toolchain: &ToolchainSettings,
    device: &str,
    file: &Path,
) -> CoreResult<()> {
    if device.trim().is_empty()
        || device.starts_with('-')
        || !file.is_file()
        || file.extension().is_none_or(|e| e != "hqf")
    {
        return Err(CoreError::InvalidInput(
            "Expected a device and a local HQF".into(),
        ));
    }
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| CoreError::Internal(e.to_string()))?
        .as_nanos();
    let remote = format!("/data/local/tmp/ode-{}-{nonce}.hqf", std::process::id());
    let run = |args: &[&str]| {
        let mut command = vec!["-t".to_string(), device.to_string()];
        command.extend(args.iter().map(|s| s.to_string()));
        run_hdc(toolchain, &command)
    };
    let result = run(&[
        "file",
        "send",
        &file
            .canonicalize()
            .map_err(|e| CoreError::InvalidInput(e.to_string()))?
            .to_string_lossy(),
        &remote,
    ])
    .and_then(|_| run(&["shell", "bm", "quickfix", "-a", "-f", &remote]))
    .and_then(|out| {
        if out
            .to_ascii_lowercase()
            .split(|c: char| !c.is_ascii_alphabetic())
            .any(|word| {
                matches!(
                    word,
                    "success" | "successful" | "successfully" | "succeed" | "succeeded"
                )
            })
        {
            Ok(())
        } else {
            Err(CoreError::ProcessFailed(format!("bm quickfix: {out}")))
        }
    });
    if let Err(e) = run(&["shell", "rm", "-f", &remote]) {
        log::warn!("HQF cleanup: {e}");
    }
    result
}

pub(crate) fn run_hdc(toolchain: &ToolchainSettings, args: &[String]) -> CoreResult<String> {
    let hdc = resolve_hdc(toolchain)?;
    let output = bounded_command(&hdc, args).map_err(|err| {
        CoreError::ProcessFailed(format!("failed to execute {}: {err}", hdc.display()))
    })?;
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();

    if !output.status.success() {
        let detail = if stderr.trim().is_empty() {
            stdout.trim()
        } else {
            stderr.trim()
        };
        return Err(CoreError::ProcessFailed(format!(
            "hdc {} exited with {:?}: {detail}",
            args.join(" "),
            output.status.code()
        )));
    }
    if let Some(err_line) = check_hdc_output_error(&stdout, &stderr) {
        return Err(CoreError::ProcessFailed(format!(
            "hdc {} reported failure: {err_line}",
            args.join(" ")
        )));
    }

    Ok(stdout)
}

const DISCOVERY_TIMEOUT: Duration = Duration::from_secs(8);

fn discover(hdc: &Path, timeout: Duration) -> CoreResult<Vec<DeviceInfo>> {
    // Use the same bounded output capture and deadline as the connection
    // assistant. A timeout is terminal: a second probe would block refresh again.
    let cancel = AtomicBool::new(false);
    let run = |args: &[&str]| {
        let args: Vec<_> = args.iter().copied().map(String::from).collect();
        execute(hdc, &args, timeout, Some(&cancel))
            .map_err(|e| CoreError::ProcessFailed(format!("hdc {}: {e}", args.join(" "))))
    };
    let mut output = run(&["list", "targets", "-v"])?;
    if !output.status.success() {
        output = run(&["list", "targets"])?;
    }
    Ok(parse_list_targets(&String::from_utf8_lossy(&output.stdout)))
}

pub fn list_devices(toolchain: &ToolchainSettings) -> CoreResult<Vec<DeviceInfo>> {
    match resolve_hdc(toolchain) {
        Ok(hdc) => discover(&hdc, DISCOVERY_TIMEOUT),
        Err(err) => {
            log::info!("HDC binary not available when listing devices: {err}");
            Ok(Vec::new())
        }
    }
}

pub fn install_packages(
    toolchain: &ToolchainSettings,
    device_id: &str,
    paths: &[PathBuf],
    replace: bool,
    flags: &[String],
) -> CoreResult<()> {
    if paths.is_empty() {
        return Err(CoreError::InvalidInput("No installable packages".into()));
    }
    let mut args = Vec::new();
    if !device_id.trim().is_empty() {
        args.extend(["-t".into(), device_id.trim().into()]);
    }
    args.push("install".to_owned());
    if replace {
        args.push("-r".to_owned());
    }
    args.extend(install_flags(flags)?);
    for path in paths {
        if !path.is_file() {
            return Err(CoreError::InvalidInput(format!(
                "Missing package: {}",
                path.display()
            )));
        }
        args.push(
            path.canonicalize()
                .map_err(|e| CoreError::InvalidInput(e.to_string()))?
                .display()
                .to_string(),
        );
    }
    let result = run_hdc(toolchain, &args)?;
    if result
        .lines()
        .any(|l| l.contains("[Fail]") || l.contains("install failed"))
    {
        return Err(CoreError::ProcessFailed(result));
    }
    Ok(())
}

/// HDC requires each bm option and its operand in a single argument.
fn install_flags(flags: &[String]) -> CoreResult<Vec<String>> {
    let mut values = flags.iter();
    let mut args = Vec::new();
    while let Some(flag) = values.next() {
        match flag.as_str() {
            "-g" | "-s" => args.push(flag.clone()),
            "-w" | "-u" => {
                let val = values
                    .next()
                    .and_then(|v| v.parse::<u32>().ok())
                    .ok_or_else(|| {
                        CoreError::InvalidInput(format!("Expected number after {flag}"))
                    })?;
                args.push(format!("{flag} {val}"));
            }
            _ => {
                return Err(CoreError::InvalidInput(format!(
                    "Unsupported or reserved install option: {flag}"
                )));
            }
        }
    }
    Ok(args)
}

#[test]
fn install_options_cannot_replace_a_package_path() {
    assert_eq!(
        install_flags(&["-g".into(), "-u".into(), "101".into()]).unwrap(),
        ["-g", "-u 101"]
    );
    for bad in ["-u", "-p", "-r", "other.hap"] {
        assert!(install_flags(&[bad.into()]).is_err());
    }
}

pub fn build_launch_args(config: &LaunchConfig) -> Vec<String> {
    let mut args = Vec::new();
    if !config.device_id.trim().is_empty() {
        args.push("-t".to_owned());
        args.push(config.device_id.trim().to_owned());
    }
    args.extend(["shell".to_owned(), "aa".to_owned(), "start".to_owned()]);
    if config.debug_mode {
        args.push("-D".to_owned());
    }
    args.extend([
        "-a".to_owned(),
        config.ability_name.clone(),
        "-b".to_owned(),
        config.bundle_name.clone(),
    ]);
    if let Some(module) = config
        .module_name
        .as_deref()
        .filter(|m| !m.trim().is_empty())
    {
        args.push("-m".to_owned());
        args.push(module.to_owned());
    }
    args.extend(config.launch_args.iter().cloned());
    args
}

pub fn launch_ability(toolchain: &ToolchainSettings, config: &LaunchConfig) -> CoreResult<String> {
    let mut args = build_launch_args(config);
    // hdc joins the words following "shell" into a remote shell command.
    // Quote data, including values read from the project, for that second parse.
    let start = if config.device_id.trim().is_empty() {
        3
    } else {
        5
    };
    for arg in &mut args[start..] {
        if arg.contains(['\0', '\n', '\r']) {
            return Err(CoreError::InvalidInput(
                "invalid control character in launch argument".into(),
            ));
        }
        if arg.is_empty()
            || !arg
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "-._/:=@".contains(c))
        {
            *arg = format!("'{}'", arg.replace('\'', "'\\''"));
        }
    }
    log::info!(
        "Launching {}/{} on device '{}' (debug={})",
        config.bundle_name,
        config.ability_name,
        config.device_id,
        config.debug_mode
    );
    run_hdc(toolchain, &args)
}

pub fn parse_pidof_output(stdout: &str) -> Option<u32> {
    stdout
        .split_whitespace()
        .find_map(|tok| tok.trim().parse::<u32>().ok())
}

pub(super) fn validate_bundle(bundle: &str) -> CoreResult<()> {
    if bundle.is_empty()
        || bundle.starts_with('-')
        || !bundle
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
    {
        return Err(CoreError::InvalidInput("Invalid bundle name".into()));
    }
    Ok(())
}

pub fn resolve_pid(
    toolchain: &ToolchainSettings,
    device_id: &str,
    bundle_name: &str,
) -> CoreResult<Option<u32>> {
    if bundle_name.trim().is_empty() {
        return Ok(None);
    }
    validate_bundle(bundle_name)?;
    let mut args = Vec::new();
    if !device_id.trim().is_empty() {
        args.push("-t".to_owned());
        args.push(device_id.trim().to_owned());
    }
    args.extend([
        "shell".to_owned(),
        "pidof".to_owned(),
        bundle_name.trim().to_owned(),
    ]);
    match run_hdc(toolchain, &args) {
        Ok(out) => Ok(parse_pidof_output(&out)),
        Err(err) => {
            log::info!("hdc shell pidof {} returned no PID: {err}", bundle_name);
            Ok(None)
        }
    }
}

/// Run `hdc [-t <id>] <args>` and return raw stdout bytes.
pub(crate) fn exec_hdc_raw(hdc: &Path, device_id: &str, args: &[&str]) -> CoreResult<Vec<u8>> {
    let mut full = Vec::with_capacity(args.len() + 3);
    if !device_id.trim().is_empty() {
        full.push("-t".to_owned());
        full.push(device_id.trim().to_owned());
    }
    full.extend(args.iter().map(|s| (*s).to_owned()));
    let output = bounded_command(hdc, &full).map_err(|err| {
        CoreError::ProcessFailed(format!("failed to execute {}: {err}", hdc.display()))
    })?;
    if !output.status.success() {
        let stderr_text = String::from_utf8_lossy(&output.stderr);
        let detail = if stderr_text.trim().is_empty() {
            String::from_utf8_lossy(&output.stdout).trim().to_owned()
        } else {
            stderr_text.trim().to_owned()
        };
        return Err(CoreError::ProcessFailed(format!(
            "hdc {} exited with {:?}: {detail}",
            full.join(" "),
            output.status.code()
        )));
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    if let Some(err_line) = check_hdc_output_error("", &stderr) {
        return Err(CoreError::ProcessFailed(format!(
            "hdc {} reported failure: {err_line}",
            full.join(" ")
        )));
    }
    if let Some(err_line) = check_hdc_output_error(&String::from_utf8_lossy(&output.stdout), "") {
        return Err(CoreError::ProcessFailed(format!(
            "hdc {} reported failure: {err_line}",
            full.join(" ")
        )));
    }
    Ok(output.stdout)
}

pub(crate) fn exec_hdc_shell(
    hdc: &Path,
    device_id: &str,
    shell_args: &[&str],
    check_stdout_keywords: bool,
) -> CoreResult<String> {
    let mut args = Vec::with_capacity(shell_args.len() + 3);
    if !device_id.trim().is_empty() {
        args.push("-t".to_owned());
        args.push(device_id.trim().to_owned());
    }
    args.push("shell".to_owned());
    args.extend(shell_args.iter().map(|s| (*s).to_owned()));

    let output = bounded_command(hdc, &args).map_err(|err| {
        CoreError::ProcessFailed(format!("failed to execute {}: {err}", hdc.display()))
    })?;
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();

    if !output.status.success() {
        let detail = if stderr.trim().is_empty() {
            stdout.trim()
        } else {
            stderr.trim()
        };
        return Err(CoreError::ProcessFailed(format!(
            "hdc {} exited with {:?}: {detail}",
            args.join(" "),
            output.status.code()
        )));
    }

    if let Some(err_line) = check_hdc_output_error("", &stderr) {
        return Err(CoreError::ProcessFailed(format!(
            "hdc {} reported failure: {err_line}",
            args.join(" ")
        )));
    }

    let trimmed_stdout = stdout.trim_start();
    if trimmed_stdout.to_ascii_lowercase().starts_with("[fail]") {
        let first_line = trimmed_stdout
            .lines()
            .next()
            .unwrap_or(trimmed_stdout)
            .trim();
        return Err(CoreError::ProcessFailed(format!(
            "hdc {} reported failure: {first_line}",
            args.join(" ")
        )));
    }

    if check_stdout_keywords {
        if let Some(err_line) = check_hdc_output_error(&stdout, "") {
            return Err(CoreError::ProcessFailed(format!(
                "hdc {} reported failure: {err_line}",
                args.join(" ")
            )));
        }
        let lower = stdout.to_ascii_lowercase();
        if lower.contains("inaccessible or not found") || lower.contains("command not found") {
            let first_line = stdout.trim().lines().next().unwrap_or(stdout.trim());
            return Err(CoreError::ProcessFailed(format!(
                "hdc {} reported failure: {first_line}",
                args.join(" ")
            )));
        }
    }

    Ok(stdout)
}

pub fn port_forward(
    toolchain: &ToolchainSettings,
    device_id: &str,
    local: &str,
    remote: &str,
) -> CoreResult<()> {
    let mut args = Vec::new();
    if !device_id.trim().is_empty() {
        args.push("-t".to_owned());
        args.push(device_id.trim().to_owned());
    }
    args.extend(["fport".to_owned(), local.to_owned(), remote.to_owned()]);
    let _ = run_hdc(toolchain, &args)?;
    Ok(())
}
