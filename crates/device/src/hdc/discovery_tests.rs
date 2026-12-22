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
