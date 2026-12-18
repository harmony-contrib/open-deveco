//! `hdc` CLI 双模式设备通信封装（枚举设备、端口转发、包安装与 Ability 拉起）。

use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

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
            || line.eq_ignore_ascii_case("[Empty]")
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
        {
            return Some(t.to_owned());
        }
    }
    None
}

fn run_hdc(toolchain: &ToolchainSettings, args: &[String]) -> CoreResult<String> {
    let hdc = resolve_hdc(toolchain)?;
    let output = Command::new(&hdc).args(args).output().map_err(|err| {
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

pub fn list_devices(toolchain: &ToolchainSettings) -> CoreResult<Vec<DeviceInfo>> {
    match resolve_hdc(toolchain) {
        Ok(hdc) => {
            let output = Command::new(&hdc)
                .args(["list", "targets", "-v"])
                .output()
                .map_err(|err| {
                    CoreError::ProcessFailed(format!("failed to execute {}: {err}", hdc.display()))
                })?;
            let stdout = String::from_utf8_lossy(&output.stdout);
            if output.status.success() {
                return Ok(parse_list_targets(&stdout));
            }
            let fallback = Command::new(&hdc)
                .args(["list", "targets"])
                .output()
                .map_err(|err| {
                    CoreError::ProcessFailed(format!("failed to execute {}: {err}", hdc.display()))
                })?;
            let fb_out = String::from_utf8_lossy(&fallback.stdout);
            Ok(parse_list_targets(&fb_out))
        }
        Err(err) => {
            log::info!("HDC binary not available when listing devices: {err}");
            Ok(Vec::new())
        }
    }
}

pub fn install_package(
    toolchain: &ToolchainSettings,
    device_id: &str,
    package_path: &Path,
) -> CoreResult<()> {
    if !package_path.is_file() {
        return Err(CoreError::InvalidInput(format!(
            "package file does not exist: {}",
            package_path.display()
        )));
    }
    let mut args = Vec::new();
    if !device_id.trim().is_empty() {
        args.push("-t".to_owned());
        args.push(device_id.trim().to_owned());
    }
    args.push("install".to_owned());
    args.push("-r".to_owned());
    args.push(package_path.display().to_string());

    log::info!(
        "Installing package {} onto device '{}'",
        package_path.display(),
        device_id
    );
    let _ = run_hdc(toolchain, &args)?;
    Ok(())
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
    args
}

pub fn launch_ability(toolchain: &ToolchainSettings, config: &LaunchConfig) -> CoreResult<String> {
    let args = build_launch_args(config);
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

pub fn resolve_pid(
    toolchain: &ToolchainSettings,
    device_id: &str,
    bundle_name: &str,
) -> CoreResult<Option<u32>> {
    if bundle_name.trim().is_empty() {
        return Ok(None);
    }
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

    let output = Command::new(hdc).args(&args).output().map_err(|err| {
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
