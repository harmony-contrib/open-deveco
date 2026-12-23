use super::*;
use std::{fs, os::unix::fs::PermissionsExt, time::Instant};

fn adapter(path: &Path, script: &str) {
    fs::write(path, format!("#!/bin/sh\n{script}\n")).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
}

#[test]
fn stalled_verbose_and_legacy_probes_release_discovery_and_allow_reconnection() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("fixture hdc");
    let tools = ToolchainSettings {
        hdc_path: Some(path.to_string_lossy().into_owned()),
        ..Default::default()
    };
    for (script, failed) in [
        (
            r#"case "$*" in
            "list targets -v") exec sleep 10;;
            *) echo "unexpected fallback";;
        esac"#,
            "list targets -v",
        ),
        (
            r#"case "$*" in
            "list targets -v") echo 'unknown option: -v'; exit 1;;
            "list targets") exec sleep 10;;
        esac"#,
            "list targets",
        ),
    ] {
        adapter(&path, script);
        let start = Instant::now();
        let error = discover(&path, Duration::from_millis(400)).unwrap_err();
        assert!(start.elapsed() < Duration::from_secs(5));
        assert!(
            error
                .to_string()
                .contains(&format!("hdc {failed}: HDC timed out")),
            "{error}"
        );
        adapter(
            &path,
            r#"case "$*" in
            "list targets -v") echo "serial USB Connected";;
            "tconn 192.0.2.1:5555") echo connected;;
            *) exit 1;;
        esac"#,
        );
        assert_eq!(list_devices(&tools).unwrap()[0].id, "serial");
        crate::management::connect(&tools, "192.0.2.1:5555").unwrap();
    }
}

#[test]
fn rejects_failures_on_either_stream_and_recovers_with_a_legacy_list() {
    use open_deveco_core::{HdcStep, HealthStatus};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test hdc");
    let tools = ToolchainSettings {
        hdc_path: Some(path.to_string_lossy().into_owned()),
        ..Default::default()
    };
    let diagnose = || check(&tools, HdcStep::Targets, &AtomicBool::new(false)).unwrap();
    for script in [
        "echo '[Fail] server is not running'",
        "echo 'serial USB Connected'; echo '[Fail] server error' >&2",
        "echo '[Empty]'; echo 'connection refused' >&2",
        "echo 'serial USB Connected'; exit 7",
        r#"case "$*" in
            *"-v") echo "unknown option: -v"; exit 1;;
            *) echo "[Fail] server is not running";;
        esac"#,
        r#"case "$*" in
            *"-v") exit 1;;
            *) echo "serial"; exit 3;;
        esac"#,
    ] {
        adapter(&path, script);
        assert!(list_devices(&tools).is_err(), "{script}");
        let result = diagnose();
        assert_eq!(result.status, HealthStatus::Failed, "{script}");
        assert!(result.devices.is_empty());
    }
    adapter(
        &path,
        r#"case "$*" in
        "list targets -v"|"-p list targets -v") echo "unknown option: -v"; exit 1;;
        "list targets"|"-p list targets") printf 'usb-1\n[::1]:5555\n';;
        *) exit 4;;
    esac"#,
    );
    let devices = list_devices(&tools).unwrap();
    assert_eq!(devices.len(), 2);
    assert_eq!(diagnose().devices, devices);
    adapter(&path, "echo '[Empty]'");
    assert!(list_devices(&tools).unwrap().is_empty());
    assert_eq!(diagnose().status, HealthStatus::Missing);
}

#[test]
fn reconnect_and_reboot_bind_the_requested_target() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("fixture hdc");
    let log = dir.path().join("calls.log");
    adapter(
        &path,
        &format!(r#"printf '%s\n' "$*" >> "{}"; echo ok"#, log.display()),
    );
    let tools = ToolchainSettings {
        hdc_path: Some(path.to_string_lossy().into_owned()),
        ..Default::default()
    };
    crate::management::reconnect(&tools, "usb-1").unwrap();
    crate::management::reconnect(&tools, "127.0.0.1:5555").unwrap();
    crate::management::reboot(&tools, "usb-1").unwrap();
    let calls = fs::read_to_string(log).unwrap();
    assert_eq!(
        calls.lines().collect::<Vec<_>>(),
        [
            "reconnect usb-1",
            "tconn 127.0.0.1:5555",
            "-t usb-1 target boot"
        ]
    );
}
