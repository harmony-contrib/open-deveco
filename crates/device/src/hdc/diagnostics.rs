//! Explicit, cancellable diagnostics. Unlike normal discovery, a missing or
//! broken executable must be distinguishable from an empty target list.
use super::{execute, parse_list_targets, resolve_hdc};
use open_deveco_core::{
    CoreError, CoreResult, DeviceInfo, DeviceState, HdcCheck, HdcStep, HealthStatus,
    ToolchainSettings,
};
use std::{
    io::ErrorKind,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

pub(crate) fn check(
    tools: &ToolchainSettings,
    step: HdcStep,
    cancel: &AtomicBool,
) -> CoreResult<HdcCheck> {
    let cancelled = || {
        if cancel.load(Ordering::Acquire) {
            Err(CoreError::ProcessFailed("HDC diagnostic cancelled".into()))
        } else {
            Ok(())
        }
    };
    cancelled()?;
    let mut check = HdcCheck {
        status: HealthStatus::Missing,
        path: tools
            .hdc_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(Into::into),
        detail: String::new(),
        devices: vec![],
    };
    let Ok(path) = resolve_hdc(tools) else {
        return Ok(check);
    };
    check.path = Some(path.clone());
    let args: &[&str] = match step {
        HdcStep::Executable => &["-v"],
        // Do not start a missing server during a read-only check.
        HdcStep::Server => &["-p", "checkserver"],
        HdcStep::Targets => &["-p", "list", "targets", "-v"],
    };
    let args = args.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let output = execute(&path, &args, Duration::from_secs(8), Some(cancel));
    cancelled()?;
    match output {
        Err(e) => {
            check.status = match e.kind() {
                ErrorKind::PermissionDenied => HealthStatus::Unavailable,
                ErrorKind::TimedOut => HealthStatus::TimedOut,
                ErrorKind::NotFound => HealthStatus::Missing,
                _ => HealthStatus::Failed,
            };
            check.detail = e.to_string();
        }
        Ok(out) => {
            let stdout = String::from_utf8_lossy(&out.stdout);
            let stderr = String::from_utf8_lossy(&out.stderr);
            check.detail = format!("{}\n{}", stdout.trim(), stderr.trim())
                .trim()
                .chars()
                .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
                .take(4096)
                .collect();
            let lower = check.detail.to_ascii_lowercase();
            check.status = if [
                "address already in use",
                "eaddrinuse",
                "port is occupied",
                "bind failed",
                "bind socket failed",
            ]
            .iter()
            .any(|s| lower.contains(s))
            {
                HealthStatus::InUse
            } else if [
                "permission denied",
                "access denied",
                "insufficient permissions",
                "no permission",
            ]
            .iter()
            .any(|s| lower.contains(s))
            {
                HealthStatus::Unavailable
            } else if !out.status.success()
                || [
                    "[fail]",
                    "error:",
                    "failed to",
                    "fail to",
                    "unknown command",
                    "connect failed",
                    "server is not running",
                    "connection refused",
                    "version mismatch",
                ]
                .iter()
                .any(|s| lower.contains(s))
            {
                HealthStatus::Failed
            } else if step == HdcStep::Targets {
                check.devices = verbose_targets(&stdout);
                if check.devices.is_empty() {
                    if stdout.trim().is_empty() || lower.contains("[empty]") {
                        HealthStatus::Missing
                    } else {
                        HealthStatus::Failed
                    }
                } else if check.devices.iter().any(|d| d.state != DeviceState::Online) {
                    HealthStatus::Incomplete
                } else {
                    HealthStatus::Passed
                }
            } else if version_reported(step, &lower) {
                HealthStatus::Passed
            } else {
                HealthStatus::Failed
            };
        }
    }
    Ok(check)
}

// Some HDC releases return success even when the server cannot be reached.
// A port number in an error message is not a version.
fn version_reported(step: HdcStep, output: &str) -> bool {
    fn version(text: &str) -> bool {
        let text = text.trim();
        let value = text.strip_prefix("ver:").unwrap_or(text).trim_start();
        let Some((major, rest)) = value.split_once('.') else {
            return false;
        };
        !major.is_empty()
            && major.bytes().all(|b| b.is_ascii_digit())
            && rest.starts_with(|c: char| c.is_ascii_digit())
    }
    match step {
        HdcStep::Executable => output.lines().any(version),
        HdcStep::Server => output
            .split_once("server version:")
            .is_some_and(|(_, server)| version(server)),
        HdcStep::Targets => false,
    }
}

fn verbose_targets(stdout: &str) -> Vec<DeviceInfo> {
    // Diagnostics require verbose transport information. A banner
    // on stdout is not a connected device.
    let rows = stdout
        .lines()
        .filter(|line| {
            let mut cols = line.split_whitespace();
            let Some(id) = cols.next() else { return false };
            let Some(kind) = cols.next() else {
                return false;
            };
            (!id.starts_with('[') || id.parse::<std::net::SocketAddrV6>().is_ok())
                && [
                    "usb",
                    "tcp",
                    "ip",
                    "uart",
                    "wifi",
                    "wi-fi",
                    "bluetooth",
                    "unknown",
                ]
                .contains(&kind.to_ascii_lowercase().as_str())
                && cols.next().is_some()
        })
        .collect::<Vec<_>>()
        .join("\n");
    parse_list_targets(&rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_checks_require_a_reply_from_the_requested_component() {
        assert!(version_reported(HdcStep::Executable, "ver: 3.2.0f"));
        assert!(version_reported(
            HdcStep::Server,
            "client version:ver: 3.2.0f, server version:ver: 3.2.0f"
        ));
        assert!(version_reported(HdcStep::Server, "server version: 3.1.0"));
        assert!(!version_reported(HdcStep::Server, "client version: 3.1.0"));
        for step in [HdcStep::Executable, HdcStep::Server] {
            assert!(!version_reported(step, "server startup error 8710"));
            assert!(!version_reported(
                step,
                "server version: unavailable at 127.0.0.1"
            ));
        }
    }

    #[test]
    fn verbose_targets_keep_ipv6_sockets_and_exclude_banner_lines() {
        let tcp = "[::1]:5555 TCP Connected";
        let targets = verbose_targets(tcp);
        assert_eq!(targets.len(), 1);
        assert_eq!(targets[0].id, "[::1]:5555");
        assert_eq!(targets[0].state, DeviceState::Online);

        let targets = verbose_targets(&format!(
            "[Info] TCP listening\nserial USB Connected\n{tcp}\n[2001:db8::2]:8710 TCP Offline"
        ));
        assert_eq!(targets.len(), 3);
        assert_eq!(targets[0].id, "serial");
        assert_eq!(targets[1].id, "[::1]:5555");
        assert_eq!(targets[2].state, DeviceState::Offline);
    }

    #[test]
    fn explicit_path_failure_and_cancellation_are_not_reported_as_no_targets() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("missing-hdc");
        let tools = ToolchainSettings {
            hdc_path: Some(path.to_string_lossy().into()),
            ..Default::default()
        };
        let probe = check(&tools, HdcStep::Executable, &AtomicBool::new(false)).unwrap();
        assert_eq!(probe.path.as_ref(), Some(&path));
        assert_eq!(probe.status, HealthStatus::Missing);
        assert!(check(&tools, HdcStep::Server, &AtomicBool::new(true)).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn checks_versions_permissions_transport_and_nonzero_or_embedded_failures() {
        use std::{fs, os::unix::fs::PermissionsExt};
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("test hdc");
        let tools = ToolchainSettings {
            hdc_path: Some(path.to_string_lossy().into()),
            ..Default::default()
        };
        let run = |step| check(&tools, step, &AtomicBool::new(false)).unwrap();
        fs::write(
            &path,
            r#"#!/bin/sh
case "$*" in
  "-v") echo 'Ver: 3.2.0f';;
  "-p checkserver") echo '[Fail] Address already in use' >&2;;
  "-p list targets -v") printf 'serial USB Connected\n192.0.2.1:8710 TCP Unauthorized\n';;
  *) exit 1;;
esac
"#,
        )
        .unwrap();
        assert_eq!(run(HdcStep::Executable).status, HealthStatus::Unavailable);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(run(HdcStep::Executable).status, HealthStatus::Passed);
        assert_eq!(run(HdcStep::Server).status, HealthStatus::InUse);
        let targets = run(HdcStep::Targets);
        assert_eq!(targets.status, HealthStatus::Incomplete);
        assert_eq!(targets.devices.len(), 2);
        assert_eq!(targets.devices[1].state, DeviceState::Unauthorized);
        for (body, status) in [
            ("echo '[Empty]'", HealthStatus::Missing),
            (
                "echo 'permission denied' >&2;exit 1",
                HealthStatus::Unavailable,
            ),
            (
                "echo '[Fail] failed to connect to server'",
                HealthStatus::Failed,
            ),
            ("echo 'server startup error'", HealthStatus::Failed),
            ("echo 'serial USB Connected'", HealthStatus::Passed),
        ] {
            fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
            assert_eq!(run(HdcStep::Targets).status, status);
        }
    }
}
