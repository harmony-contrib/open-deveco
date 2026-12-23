//! Wireless target and installed application operations.
use crate::{debug::device, hdc};
use open_deveco_core::{
    BundleDetails, BundlePermission, CoreError, CoreResult, DeviceAppearance, DeviceColorMode,
    DeviceFoldPosture, ToolchainSettings as Settings,
};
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
pub(super) fn reboot(tc: &Settings, id: &str) -> CoreResult<()> {
    device(id)?;
    run(tc, &["-t", id, "target", "boot"])
}
pub(super) fn reconnect(tc: &Settings, id: &str) -> CoreResult<()> {
    device(id)?;
    if id.parse::<SocketAddr>().is_ok() {
        run(tc, &["tconn", id])
    } else {
        run(tc, &["reconnect", id])
    }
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

fn validate_permission(permission: &str) -> CoreResult<()> {
    if permission.is_empty()
        || permission.len() > 160
        || !permission.starts_with(|c: char| c.is_ascii_alphabetic())
        || !permission
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    {
        return Err(CoreError::InvalidInput(format!(
            "Invalid permission name: {permission}"
        )));
    }
    Ok(())
}

fn parse_bundle_dump(bundle: &str, text: &str) -> BundleDetails {
    let mut details = BundleDetails {
        bundle: bundle.to_string(),
        ..Default::default()
    };
    let json_text = text.find('{').map(|i| &text[i..]);
    if let Some(raw) = json_text
        && let Ok(val) = serde_json::from_str::<serde_json::Value>(raw)
    {
        let app = val.get("applicationInfo");
        details.version_name = val
            .get("versionName")
            .or_else(|| val.get("appVersionName"))
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        details.version_code = val
            .get("versionCode")
            .or_else(|| app.and_then(|a| a.get("versionCode")))
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as u32;
        details.target_api = val
            .get("targetAPIVersion")
            .or_else(|| val.get("apiTargetVersion"))
            .or_else(|| app.and_then(|a| a.get("apiTargetVersion")))
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as u32;
        details.min_api = val
            .get("minAPIVersion")
            .or_else(|| app.and_then(|a| a.get("minCompatibleVersionCode")))
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as u32;
        details.debuggable = app
            .and_then(|a| a.get("debug"))
            .or_else(|| val.get("debug"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        details.install_path = app
            .and_then(|a| a.get("codePath"))
            .or_else(|| val.get("codePath"))
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        if let Some(modules) = val.get("hapModuleInfos").and_then(|m| m.as_array()) {
            for m in modules {
                if let Some(abilities) = m.get("abilities").and_then(|a| a.as_array()) {
                    for ab in abilities {
                        if let Some(name) = ab.get("name").and_then(|n| n.as_str())
                            && !name.is_empty()
                            && !details.abilities.iter().any(|existing| existing == name)
                        {
                            details.abilities.push(name.to_string());
                        }
                    }
                }
            }
        }
        if let Some(perms) = val.get("reqPermissionDetails").and_then(|p| p.as_array()) {
            let states = val.get("reqPermissionStates").and_then(|s| s.as_array());
            for (idx, perm) in perms.iter().enumerate() {
                if let Some(name) = perm.get("name").and_then(|n| n.as_str()) {
                    let granted = states
                        .and_then(|s| s.get(idx))
                        .and_then(|v| v.as_i64())
                        .is_some_and(|v| v == 0);
                    let grant_type = perm
                        .get("grantMode")
                        .and_then(|v| v.as_str())
                        .or_else(|| perm.get("usedScene").map(|_| "user_grant"))
                        .unwrap_or("system_grant")
                        .to_string();
                    details.permissions.push(BundlePermission {
                        name: name.to_string(),
                        granted,
                        grant_type,
                    });
                }
            }
        } else if let Some(perms) = val.get("reqPermissions").and_then(|p| p.as_array()) {
            let states = val.get("reqPermissionStates").and_then(|s| s.as_array());
            for (idx, perm) in perms.iter().enumerate() {
                if let Some(name) = perm.as_str() {
                    let granted = states
                        .and_then(|s| s.get(idx))
                        .and_then(|v| v.as_i64())
                        .is_some_and(|v| v == 0);
                    details.permissions.push(BundlePermission {
                        name: name.to_string(),
                        granted,
                        grant_type: "runtime".into(),
                    });
                }
            }
        }
    }
    if details.install_path.is_empty() {
        details.install_path = format!("/data/app/el2/100/base/{bundle}");
    }
    details
}

pub(super) fn dump_bundle(tc: &Settings, id: &str, bundle: &str) -> CoreResult<BundleDetails> {
    device(id)?;
    hdc::validate_bundle(bundle)?;
    let out = hdc::exec_hdc_shell(
        &hdc::resolve_hdc(tc)?,
        id,
        &["bm", "dump", "-n", bundle],
        true,
    )?;
    Ok(parse_bundle_dump(bundle, &out))
}

pub(super) fn set_bundle_permission(
    tc: &Settings,
    id: &str,
    bundle: &str,
    permission: &str,
    granted: bool,
) -> CoreResult<()> {
    device(id)?;
    hdc::validate_bundle(bundle)?;
    validate_permission(permission)?;
    let flag = if granted { "-g" } else { "-r" };
    run(
        tc,
        &[
            "-t", id, "shell", "atm", "perm", flag, "-n", bundle, "-p", permission,
        ],
    )
}

fn validate_font_scale(scale: f32) -> CoreResult<f32> {
    if !scale.is_finite() || !(0.5..=2.0).contains(&scale) {
        return Err(CoreError::InvalidInput(format!(
            "Invalid font scale: {scale}"
        )));
    }
    Ok(scale)
}

pub(super) fn apply_appearance(
    tc: &Settings,
    id: &str,
    appearance: DeviceAppearance,
) -> CoreResult<()> {
    device(id)?;
    if let Some(mode) = appearance.color_mode {
        let value = match mode {
            DeviceColorMode::Light => "light",
            DeviceColorMode::Dark => "dark",
        };
        run(
            tc,
            &[
                "-t",
                id,
                "shell",
                "param",
                "set",
                "persist.sys.color_mode",
                value,
            ],
        )?;
    }
    if let Some(scale) = appearance.font_scale {
        let scale = validate_font_scale(scale)?;
        let value = format!("{scale:.2}");
        run(
            tc,
            &[
                "-t",
                id,
                "shell",
                "param",
                "set",
                "persist.sys.font_scale_level",
                &value,
            ],
        )?;
    }
    if let Some(posture) = appearance.fold_posture {
        let value = match posture {
            DeviceFoldPosture::Unfolded => "0",
            DeviceFoldPosture::HalfFolded => "1",
            DeviceFoldPosture::Folded => "2",
        };
        run(
            tc,
            &[
                "-t",
                id,
                "shell",
                "param",
                "set",
                "const.window.fold_status",
                value,
            ],
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_bundle_dump_json_with_prefix_and_states() {
        let raw = "com.example.demo:\n{\n  \"versionName\": \"2.1.0\",\n  \"versionCode\": 20100,\n  \"targetAPIVersion\": 15,\n  \"minAPIVersion\": 12,\n  \"applicationInfo\": { \"debug\": true, \"codePath\": \"/data/app/el1/bundle/public/com.example.demo\" },\n  \"hapModuleInfos\": [{ \"abilities\": [{ \"name\": \"EntryAbility\" }, { \"name\": \"EntryAbility\" }, { \"name\": \"SettingsAbility\" }] }],\n  \"reqPermissionDetails\": [\n    { \"name\": \"ohos.permission.CAMERA\", \"grantMode\": \"user_grant\" },\n    { \"name\": \"ohos.permission.INTERNET\", \"grantMode\": \"system_grant\" }\n  ],\n  \"reqPermissionStates\": [0, -1]\n}\n";
        let d = parse_bundle_dump("com.example.demo", raw);
        assert_eq!(d.bundle, "com.example.demo");
        assert_eq!(d.version_name, "2.1.0");
        assert_eq!(d.version_code, 20100);
        assert_eq!(d.target_api, 15);
        assert_eq!(d.min_api, 12);
        assert!(d.debuggable);
        assert_eq!(
            d.install_path,
            "/data/app/el1/bundle/public/com.example.demo"
        );
        assert_eq!(d.abilities, ["EntryAbility", "SettingsAbility"]);
        assert_eq!(d.permissions.len(), 2);
        assert!(d.permissions[0].granted);
        assert!(!d.permissions[1].granted);
    }
    #[test]
    fn validates_permission_names_and_font_scale() {
        assert!(validate_permission("ohos.permission.CAMERA").is_ok());
        for bad in ["", "ohos.permission.CAM;rm -rf /", "-bad", "a b"] {
            assert!(validate_permission(bad).is_err());
        }
        assert!(validate_font_scale(1.15).is_ok());
        for bad in [0.1, 3.0, f32::NAN, f32::INFINITY] {
            assert!(validate_font_scale(bad).is_err());
        }
    }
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
