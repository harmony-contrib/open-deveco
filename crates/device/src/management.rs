//! Wireless target and installed application operations.
use crate::{debug::device, hdc};
use open_deveco_core::{CoreError, CoreResult, ToolchainSettings as Settings};
use std::net::SocketAddr;

fn run(tc: &Settings, args: &[&str]) -> CoreResult<()> {
    let out = hdc::run_hdc(
        tc,
        &args.iter().copied().map(String::from).collect::<Vec<_>>(),
    )?;
    let lower = out.to_ascii_lowercase();
    if lower.contains("failed")
        || lower.contains("unsuccessful")
        || lower.contains("not connected")
        || lower.contains("permission denied")
    {
        return Err(CoreError::ProcessFailed(out));
    }
    Ok(())
}

fn address(addr: &str) -> CoreResult<&str> {
    if addr
        .parse::<SocketAddr>()
        .is_ok_and(|a| a.port() != 0 && !a.ip().is_unspecified() && !a.ip().is_multicast())
    {
        Ok(addr)
    } else {
        Err(CoreError::InvalidInput("Expected IP:port".into()))
    }
}
pub(super) fn connect(tc: &Settings, addr: &str) -> CoreResult<()> {
    run(tc, &["tconn", address(addr)?])
}
pub(super) fn disconnect(tc: &Settings, addr: &str) -> CoreResult<()> {
    run(tc, &["tconn", address(addr)?, "-remove"])
}
pub(super) fn wireless(tc: &Settings, id: &str, port: u16) -> CoreResult<()> {
    device(id)?;
    if port == 0 {
        return Err(CoreError::InvalidInput("Invalid HDC port".into()));
    }
    run(tc, &["-t", id, "tmode", "port", &port.to_string()])
}
pub(super) fn restart(tc: &Settings) -> CoreResult<()> {
    run(tc, &["kill", "-r"])
}
fn parse_bundles(text: &str) -> Vec<String> {
    let mut bundles = text
        .lines()
        .filter_map(|line| {
            let name = line.trim().trim_start_matches("bundleName:").trim();
            (name.contains('.')
                && name.starts_with(|c: char| c.is_ascii_alphabetic())
                && hdc::validate_bundle(name).is_ok())
            .then(|| name.to_string())
        })
        .collect::<Vec<_>>();
    bundles.sort();
    bundles.dedup();
    bundles
}
pub(super) fn bundles(tc: &Settings, id: &str) -> CoreResult<Vec<String>> {
    device(id)?;
    let text = hdc::exec_hdc_shell(&hdc::resolve_hdc(tc)?, id, &["bm", "dump", "-a"], true)?;
    Ok(parse_bundles(&text))
}
pub(super) fn uninstall(tc: &Settings, id: &str, bundle: &str) -> CoreResult<()> {
    device(id)?;
    hdc::validate_bundle(bundle)?;
    run(tc, &["-t", id, "uninstall", bundle])
}
pub(super) fn force_stop(tc: &Settings, id: &str, bundle: &str) -> CoreResult<()> {
    device(id)?;
    hdc::validate_bundle(bundle)?;
    run(tc, &["-t", id, "shell", "aa", "force-stop", bundle])
}
pub(super) fn clean(tc: &Settings, id: &str, bundle: &str, cache_only: bool) -> CoreResult<()> {
    device(id)?;
    hdc::validate_bundle(bundle)?;
    run(
        tc,
        &[
            "-t",
            id,
            "shell",
            "bm",
            "clean",
            if cache_only { "-c" } else { "-d" },
            "-n",
            bundle,
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn extracts_bundles_without_headers_or_duplicates() {
        let out = "ID: 100:\r\n  com.ohos.clock\n  org.sample\nID: 101:\n  org.sample\nbundleName: com.example.app\nTotal: 4\n";
        assert_eq!(
            parse_bundles(out),
            ["com.example.app", "com.ohos.clock", "org.sample"]
        );
    }
    #[test]
    fn accepts_only_socket_addresses_with_real_ports() {
        for addr in ["127.0.0.1:4567", "[::1]:4567"] {
            assert!(address(addr).is_ok());
        }
        for addr in [
            "::1",
            "localhost:0",
            "127.0.0.1:0",
            "10.1.255.1:99999",
            "-remove",
            "10.0.0.1:35 -remove",
        ] {
            assert!(address(addr).is_err());
        }
    }
}
