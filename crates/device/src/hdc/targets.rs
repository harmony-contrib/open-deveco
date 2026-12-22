//! Device Manager and the connection assistant must interpret the same HDC
//! reply identically. In particular, an unauthorized row is data, while a
//! server error may arrive on either stream with exit status zero.
use super::execute;
use open_deveco_core::{DeviceInfo, DeviceState};
use std::{
    collections::HashSet,
    io,
    net::{IpAddr, Ipv6Addr, SocketAddr},
    path::Path,
    process::Output,
    sync::atomic::AtomicBool,
    time::Duration,
};

pub(super) fn request(
    hdc: &Path,
    passive: bool,
    timeout: Duration,
    cancel: &AtomicBool,
) -> io::Result<Output> {
    let run = |verbose: bool| {
        let mut args = Vec::<String>::new();
        if passive {
            args.push("-p".into());
        }
        args.push("list".into());
        args.push("targets".into());
        if verbose {
            args.push("-v".into());
        }
        execute(hdc, &args, timeout, Some(cancel))
            .map_err(|e| io::Error::new(e.kind(), format!("hdc {}: {e}", args.join(" "))))
    };
    let output = run(true)?;
    // Some legacy clients exit without a diagnostic when passed -v.
    // A server, permission or transport error must not trigger a second probe.
    let detail = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
    .to_ascii_lowercase();
    let unsupported = [
        "unknown option",
        "invalid option",
        "unrecognized option",
        "unsupported option",
        "unknown parameter",
        "unsupported flag",
    ]
    .iter()
    .any(|prefix| detail.contains(prefix));
    if (matches!(detail.trim(), "" | "unsupported" | "unsupported -v") && !output.status.success())
        || (unsupported && (detail.contains("-v") || !output.status.success()))
    {
        run(false)
    } else {
        Ok(output)
    }
}

fn diagnostic(line: &str) -> String {
    line.trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(512)
        .collect()
}

pub(super) fn decode(output: &Output) -> Result<Vec<DeviceInfo>, String> {
    let stdout = std::str::from_utf8(&output.stdout).map_err(|e| e.to_string())?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !output.status.success() {
        let message = if stderr.trim().is_empty() {
            stdout
        } else {
            &stderr
        };
        return Err(format!("{} {}", output.status, diagnostic(message)));
    }
    if let Some(line) = stderr
        .lines()
        .map(str::trim)
        .find(|s| !s.is_empty() && !info(s))
    {
        return Err(diagnostic(line));
    }
    parse(stdout)
}

fn info(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    lower.starts_with("[info]") && !protocol_error(&lower)
}

pub(super) fn protocol_error(lower: &str) -> bool {
    [
        "[fail]",
        "[error]",
        "error:",
        "failed to",
        "fail to",
        "unknown command",
        "connect failed",
        "server is not running",
        "connection refused",
        "version mismatch",
        "permission denied",
        "access denied",
        "address already in use",
    ]
    .iter()
    .any(|e| lower.contains(e))
}

fn valid_id(id: &str) -> bool {
    if id.contains(':') {
        if let Ok(endpoint) = id.parse::<SocketAddr>() {
            return endpoint.port() != 0
                && !endpoint.ip().is_unspecified()
                && !endpoint.ip().is_multicast();
        }
        // HDC also prints unbracketed IPv6 endpoints on some clients.
        return id.rsplit_once(':').is_some_and(|(host, port)| {
            port.parse::<u16>().is_ok_and(|p| p > 0)
                && (host.eq_ignore_ascii_case("localhost")
                    || host
                        .parse::<Ipv6Addr>()
                        .is_ok_and(|ip| !ip.is_unspecified() && !ip.is_multicast()))
        });
    }
    id.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))
        && id.parse::<IpAddr>().is_err()
        && !matches!(
            id.to_ascii_lowercase().as_str(),
            "error"
                | "fail"
                | "failed"
                | "failure"
                | "unknown"
                | "timeout"
                | "invalid"
                | "connected"
                | "online"
                | "unauthorized"
                | "offline"
                | "disconnected"
                | "hdc"
                | "server"
                | "empty"
                | "null"
        )
}

fn state(token: &str) -> DeviceState {
    match token.to_ascii_lowercase().as_str() {
        "connected" | "online" => DeviceState::Online,
        "unauthorized" | "unauthorised" | "unauth" => DeviceState::Unauthorized,
        _ => DeviceState::Offline,
    }
}

pub(super) fn parse(stdout: &str) -> Result<Vec<DeviceInfo>, String> {
    let mut devices = Vec::new();
    let mut seen = HashSet::new();
    let mut empty = false;
    let mut plain = None;
    for raw in stdout.lines() {
        let line = raw.trim().trim_end_matches("\r\thdc").trim_end();
        if line.is_empty() || line.bytes().all(|c| c == b'-' || c.is_ascii_whitespace()) {
            continue;
        }
        let error = || format!("Invalid target list: {}", diagnostic(line));
        let lower = line.to_ascii_lowercase();
        if protocol_error(&lower) {
            return Err(error());
        }
        if lower.starts_with("[info]") {
            continue;
        }
        let mut fields = line.split_whitespace();
        let Some(id) = fields.next() else { continue };
        let kind = fields.next();
        if id.eq_ignore_ascii_case("[empty]") && kind.is_none() {
            empty = true;
            continue;
        }
        if id.eq_ignore_ascii_case("target")
            && kind.is_some_and(|s| {
                matches!(
                    s.to_ascii_lowercase().as_str(),
                    "type" | "transport" | "status" | "state" | "connection"
                )
            })
        {
            continue;
        }
        if !valid_id(id) || !seen.insert(id) || plain.is_some_and(|p| p != kind.is_none()) {
            return Err(error());
        }
        plain = Some(kind.is_none());
        let (transport, state) = if let Some(kind) = kind {
            if !matches!(
                kind.to_ascii_lowercase().as_str(),
                "usb" | "tcp" | "ip" | "uart" | "wifi" | "wi-fi" | "bluetooth" | "unknown"
            ) {
                return Err(error());
            }
            let status = state(fields.next().ok_or_else(error)?);
            if kind.eq_ignore_ascii_case("unknown") && status == DeviceState::Online {
                (kind, DeviceState::Offline)
            } else {
                (kind, status)
            }
        } else {
            (
                if id.contains(':') { "TCP" } else { "USB" },
                DeviceState::Online,
            )
        };
        let is_emulator = id.starts_with("127.0.0.1:")
            || id.starts_with("localhost:")
            || lower.contains("emulator");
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
    if !stdout.trim().is_empty() && devices.is_empty() != empty {
        return Err("Inconsistent HDC target list".into());
    }
    Ok(devices)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_lists_are_distinct_from_protocol_errors_and_partial_replies() {
        for list in ["", "  \r\n", "[Empty]\n[Empty]\r\thdc\n"] {
            assert!(parse(list).unwrap().is_empty());
        }
        for bad in [
            "[Fail] server is not running",
            "[FAIL][E001003] USB communication abnormal",
            "[Info] TCP listening",
            "error: unexpected result",
            "server startup error",
            "Unauthorized",
            "[Empty]\nserial USB Connected",
            "serial USB Connected\n[Fail] failed to refresh",
            "serial USB Connected\nserial USB Unauthorized",
            "serial USB",
            "serial USB Connected\nmalformed",
            "-t",
            "192.0.2.1:0",
            "192.0.2.1:bad",
            "[not-ip]:5555",
            "a/b",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
            assert!(super::super::parse_list_targets(bad).is_empty(), "{bad}");
        }
    }

    #[test]
    fn legacy_usb_and_network_keys_remain_selectable() {
        let devices = parse("TargetUSB-1\r\thdc\n192.0.2.1:5555\n[2001:db8::1]:5555\n::ffff:127.0.0.1:8710\nlocalhost:5555").unwrap();
        assert_eq!(devices.len(), 5);
        assert!(devices.iter().all(|d| d.state == DeviceState::Online));
        assert_eq!(devices[0].id, "TargetUSB-1");
        assert!(devices[4].is_emulator);
    }

    #[test]
    fn only_explicitly_online_verbose_rows_can_be_deployed() {
        let rows = parse("Target Type Status\n---\nA USB Connected\nB USB Unauthorized\nC USB Connecting\nD USB Disconnected\nE TCP Unknown\nF Unknown Connected\nG TCP Online localhost").unwrap();
        assert_eq!(rows.len(), 7);
        assert_eq!(rows[1].state, DeviceState::Unauthorized);
        assert!(rows[2..6].iter().all(|d| d.state == DeviceState::Offline));
        assert_eq!(
            rows.iter()
                .filter(|d| d.state == DeviceState::Online)
                .map(|d| d.id.as_str())
                .collect::<Vec<_>>(),
            ["A", "G"]
        );
    }
}
