use super::*;
use crate::{debug, hdc};
use open_deveco_core::{
    DeviceProcessInfo,
    hilog::{HiLogOptions, HiLogType, MAX_CAPACITY, MIN_CAPACITY},
    services::HiLogSession,
};

fn args(device: &str, options: HiLogOptions) -> CoreResult<Vec<String>> {
    debug::device(device)?;
    if !(MIN_CAPACITY..=MAX_CAPACITY).contains(&options.capacity) {
        return Err(CoreError::InvalidInput("Invalid HiLog capacity".into()));
    }
    let mut args: Vec<String> = vec!["-t".into(), device.into(), "shell".into(), "hilog".into()];
    if let Some(kind) = options.kind {
        args.extend([
            "-t".into(),
            match kind {
                HiLogType::App => "app",
                HiLogType::Core => "core",
            }
            .into(),
        ]);
    }
    if let Some(level) = options.level {
        args.extend(["-L".into(), level.as_char().to_string()]);
    }
    if let Some(domain) = options.domain {
        args.extend(["-D".into(), format!("{domain:05X}")]);
    }
    Ok(args)
}

pub(crate) fn open(
    tc: &ToolchainSettings,
    device: &str,
    options: HiLogOptions,
) -> CoreResult<Box<dyn HiLogSession>> {
    let stream = HiLogStream::new();
    stream.spawn(tc, args(device, options)?, options.capacity)?;
    Ok(Box::new(stream))
}

pub(crate) fn clear(tc: &ToolchainSettings, device: &str) -> CoreResult<()> {
    debug::device(device)?;
    // Only clear the default in-memory app/core buffer. Never touch persistent logs.
    let result = hdc::exec_hdc_shell(
        &resolve_hdc(tc)?,
        device,
        &["hilog -r && echo __ode_hilog_cleared"],
        false,
    )?;
    let Some(message) = result.trim_end().strip_suffix("__ode_hilog_cleared") else {
        return Err(CoreError::ProcessFailed(format!(
            "hilog -r: {}",
            result.trim()
        )));
    };
    let lower = message.to_ascii_lowercase();
    if [
        "failed",
        "denied",
        "invalid",
        "not permitted",
        "unknown option",
        "error",
        "unsupported",
    ]
    .iter()
    .any(|s| lower.contains(s))
    {
        return Err(CoreError::ProcessFailed(message.trim().to_owned()));
    }
    Ok(())
}

pub(crate) fn processes(
    tc: &ToolchainSettings,
    device: &str,
) -> CoreResult<Vec<DeviceProcessInfo>> {
    debug::device(device)?;
    let out = hdc::exec_hdc_shell(&resolve_hdc(tc)?, device, &["ps", "-ef"], false)?;
    parse_processes(&out)
}

// The debugger intentionally excludes system processes. This picker is read
// only and extracts the executable name, never command-line arguments.
fn parse_processes(out: &str) -> CoreResult<Vec<DeviceProcessInfo>> {
    let mut lines = out.lines().filter(|s| !s.trim().is_empty());
    let columns = lines
        .next()
        .unwrap_or_default()
        .split_whitespace()
        .collect::<Vec<_>>();
    let find = |names: &[&str]| {
        columns
            .iter()
            .position(|col| names.contains(col))
            .ok_or_else(|| CoreError::ProcessFailed("Unrecognized ps -ef columns".into()))
    };
    let pid = find(&["PID"])?;
    let user = find(&["USER", "UID"])?;
    let name = find(&["CMD", "COMMAND", "NAME", "ARGS"])?;
    let mut entries = Vec::new();
    for line in lines {
        let fields = line.split_whitespace().collect::<Vec<_>>();
        let Some(pid) = fields
            .get(pid)
            .and_then(|s| s.parse::<u32>().ok())
            .filter(|n| *n != 0)
        else {
            continue;
        };
        let (Some(user), Some(name)) = (fields.get(user), fields.get(name)) else {
            continue;
        };
        let name = name.rsplit('/').next().unwrap_or_default();
        if !name.is_empty() && !name.contains(char::is_control) {
            entries.push(DeviceProcessInfo {
                pid,
                bundle_name: name.to_owned(),
                user: (*user).to_owned(),
            });
        }
    }
    entries.sort_by(|a, b| a.bundle_name.cmp(&b.bundle_name).then(a.pid.cmp(&b.pid)));
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_deveco_core::HiLogLevel;

    #[test]
    fn capture_options_are_scoped_and_never_change_device_policy() {
        let options = HiLogOptions {
            level: Some(HiLogLevel::Warn),
            kind: Some(HiLogType::App),
            domain: Some(0x3200),
            ..Default::default()
        };
        assert_eq!(
            args("phone", options).unwrap(),
            [
                "-t", "phone", "shell", "hilog", "-t", "app", "-L", "W", "-D", "03200"
            ]
        );
        assert!(args("-t", options).is_err());
        assert!(args("", options).is_err());
        assert!(
            args(
                "phone",
                HiLogOptions {
                    capacity: usize::MAX,
                    ..options
                }
            )
            .is_err()
        );
    }

    #[test]
    fn includes_system_and_extension_process_names_without_arguments() {
        let rows = parse_processes("UID PID CMD\nroot 1 /init\nshell 2 /system/bin/hdcd --arg\nu0 42 com.demo:worker --example").unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].bundle_name, "com.demo:worker");
        assert_eq!(rows[1].bundle_name, "hdcd");
        assert_eq!(rows[2].bundle_name, "init");
        assert!(parse_processes("permission denied").is_err());
    }
}
