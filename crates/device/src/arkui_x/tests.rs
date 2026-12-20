use super::*;
use crate::{DeviceManager, DeviceService};

#[test]
fn non_deployable_artifacts_do_not_resolve_devices_or_run_commands() {
    for target in [
        ArkUiXTarget::AndroidAab,
        ArkUiXTarget::IosFramework,
        ArkUiXTarget::IosDevice,
    ] {
        let manager = DeviceManager::new();
        let cancel = AtomicBool::new(false);
        let run = ArkUiXRun {
            target,
            device_id: "not-selected".into(),
            artifact: PathBuf::new(),
            tools: Tools::default(),
        };
        assert!(
            manager
                .arkui_x_devices(target, &run.tools, &cancel)
                .unwrap()
                .is_empty()
        );
        let error = manager
            .run_arkui_x(&run, &cancel, &mut |_| panic!("unexpected command"))
            .unwrap_err();
        assert!(error.to_string().contains("Only Android APKs"));
    }
}

#[test]
fn explicit_bad_paths_do_not_fall_through_to_other_installations() {
    let tools = Tools {
        adb_path: Some("./project/adb".into()),
        ..Default::default()
    };
    let error = devices(ArkUiXTarget::AndroidApk, &tools, &AtomicBool::new(false)).unwrap_err();
    assert!(error.to_string().contains("Settings > ArkUI-X"));
    if !cfg!(target_os = "macos") {
        assert!(
            devices(ArkUiXTarget::IosSimulator, &tools, &AtomicBool::new(false))
                .unwrap_err()
                .to_string()
                .contains("macOS")
        );
    }
}

#[cfg(unix)]
mod mock {
    use super::*;
    use std::{fs, os::unix::fs::PermissionsExt, process::Command, time::Duration};
    use tempfile::TempDir;

    fn script(file: &Path, body: &str) {
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(
            file,
            format!("#!/bin/sh\nset -eu\nprintf '%s\\n' \"$*\" >> \"$0.calls\"\n{body}\n"),
        )
        .unwrap();
        fs::set_permissions(file, fs::Permissions::from_mode(0o700)).unwrap();
    }

    const ADB: &str = r#"
case "$*" in
    "devices -l")
        printf '%s\n' 'List of devices attached' 'emulator-5554 device product:sdk model:Pixel_8 transport_id:1' 'abc123 device model:Android_Phone' 'abc123 device' 'deny unauthorized' 'offline offline' 'bad;id device' ;;
    "-s emulator-5554 install -r "*)
        [ "$#" = 5 ] && [ -f "$5" ] || exit 7
        printf '%s\n' 'Performing Streamed Install' 'Success' ;;
    "-s emulator-5554 shell am start -W -a android.intent.action.MAIN -c android.intent.category.LAUNCHER -p dev.example.debug")
        echo 'Status: ok' ;;
    "-s emulator-5554 shell pidof dev.example.debug")
        if [ -f "$0.replaced" ]; then echo 456; else echo 123; fi ;;
    "-s emulator-5554 logcat -v threadtime -T 1 --pid=123")
        echo 'fixture log'
        exec sleep 3 ;;
    "-s emulator-5554 shell am force-stop dev.example.debug") ;;
    *) echo 'Unexpected adb operation' >&2; exit 42 ;;
esac
"#;
    const BADGING: &str = r#"
[ "$#" = 3 ] && [ "$1" = dump ] && [ "$2" = badging ] && [ -f "$3" ] || exit 7
echo "package: name='dev.example.debug' versionCode='8'"
"#;

    fn android(dir: &TempDir) -> ArkUiXRun {
        let root = dir.path();
        script(&root.join("platform-tools/adb"), ADB);
        script(&root.join("build-tools/9.0.0/aapt2"), "exit 1");
        script(&root.join("build-tools/35.0.0/aapt2"), BADGING);
        let apk = root.join("app with spaces ; &.apk");
        fs::write(&apk, "fixture").unwrap();
        ArkUiXRun {
            target: ArkUiXTarget::AndroidApk,
            device_id: "emulator-5554".into(),
            artifact: apk,
            tools: Tools {
                android_sdk_path: Some(root.to_string_lossy().into_owned()),
                ..Default::default()
            },
        }
    }

    #[test]
    fn adb_filters_devices_and_follows_only_the_selected_app() {
        for replaced in [false, true] {
            let dir = TempDir::new().unwrap();
            let run = android(&dir);
            let cancel = AtomicBool::new(false);
            let manager = DeviceManager::new();
            let list = manager
                .arkui_x_devices(run.target, &run.tools, &cancel)
                .unwrap();
            assert_eq!(list.len(), 2);
            assert_eq!(list[0].name, "Pixel 8");
            assert!(list[0].is_emulator);
            assert!(!list[1].is_emulator);
            manager
                .run_arkui_x(&run, &cancel, &mut |line| {
                    if line == "fixture log" {
                        if replaced {
                            fs::write(dir.path().join("platform-tools/adb.replaced"), "").unwrap();
                        }
                        cancel.store(true, Ordering::Release);
                    }
                })
                .unwrap();
            let calls = fs::read_to_string(dir.path().join("platform-tools/adb.calls")).unwrap();
            assert!(cancel.load(Ordering::Acquire));
            assert!(calls.contains("-s emulator-5554 logcat -v threadtime -T 1 --pid=123"));
            assert_eq!(calls.contains("force-stop dev.example.debug"), !replaced);
            assert!(!calls.contains("kill-server"));
        }
    }

    #[test]
    fn malformed_android_target_or_manifest_and_offline_devices_never_install() {
        let dir = TempDir::new().unwrap();
        let mut request = android(&dir);
        let cancel = AtomicBool::new(false);
        let log = dir.path().join("platform-tools/adb.calls");
        for device in ["-a", "unsafe && cmd", ""] {
            request.device_id = device.into();
            assert!(run(&request, &cancel, &mut |_| {}).is_err());
        }
        assert!(!log.exists());
        request.device_id = "offline".into();
        assert!(run(&request, &cancel, &mut |_| {}).is_err());
        assert_eq!(fs::read_to_string(&log).unwrap(), "devices -l\n");
        request.device_id = "emulator-5554".into();
        script(
            &dir.path().join("build-tools/35.0.0/aapt2"),
            r#"echo "package: name='dev.example;other'""#,
        );
        let error = run(&request, &cancel, &mut |_| {}).unwrap_err();
        assert!(error.to_string().contains("Invalid Android application ID"));
        assert_eq!(fs::read_to_string(&log).unwrap(), "devices -l\n");
    }

    #[test]
    fn failed_install_never_launches_and_pre_cancel_starts_nothing() {
        let dir = TempDir::new().unwrap();
        let request = android(&dir);
        let cancel = AtomicBool::new(true);
        run(&request, &cancel, &mut |_| panic!("unexpected output")).unwrap();
        let log = dir.path().join("platform-tools/adb.calls");
        assert!(!log.exists());
        cancel.store(false, Ordering::Release);
        script(
            &dir.path().join("platform-tools/adb"),
            &ADB.replace("'Success'", "'Failure [INSTALL_FAILED]'"),
        );
        let error = run(&request, &cancel, &mut |_| {}).unwrap_err();
        assert!(error.to_string().contains("INSTALL_FAILED"));
        assert!(!fs::read_to_string(log).unwrap().contains("shell am"));
    }

    const UDID: &str = "12345678-0123-1234-1234-123456789ABC";
    const XCRUN: &str = r#"
[ "$DEVELOPER_DIR" = "$0.sdk" ] || exit 2
case "$*" in
    "simctl list devices --json")
        cat <<'JSON'
{"devices":{
  "com.apple.CoreSimulator.SimRuntime.iOS-18-2":[
    {"name":"Test Phone","udid":"12345678-0123-1234-1234-123456789ABC","isAvailable":true,"state":"Booted"},
    {"name":"Unavailable","udid":"12345678-0123-1234-1234-123456789ABD","isAvailable":false,"state":"Booted"},
    {"name":"Off","udid":"12345678-0123-1234-1234-123456789ABE","isAvailable":true,"state":"Shutdown"}
  ],
  "com.apple.CoreSimulator.SimRuntime.watchOS-11-0":[
    {"name":"Watch","udid":"12345678-0123-1234-1234-123456789ABF","isAvailable":true,"state":"Booted"}
  ]
}}
JSON
        ;;
    "simctl install 12345678-0123-1234-1234-123456789ABC "*)
        [ "$#" = 4 ] && [ -d "$4" ] || exit 5 ;;
    "simctl launch --console 12345678-0123-1234-1234-123456789ABC dev.example.simulator")
        echo 'simulator output' >&2
        exec sleep 3 ;;
    "simctl terminate 12345678-0123-1234-1234-123456789ABC dev.example.simulator") ;;
    *) exit 42 ;;
esac
"#;
    #[test]
    fn simulator_scopes_install_console_and_terminate_to_one_booted_ios_app() {
        let dir = TempDir::new().unwrap();
        let path = dir.path();
        let tool = ios::Simulator {
            xcrun: path.join("xcrun"),
            developer: Some(path.join("xcrun.sdk")),
            plutil: path.join("plutil"),
        };
        script(&tool.xcrun, XCRUN);
        script(
            &tool.plutil,
            r#"[ "$1" = -extract ] && [ "$2" = CFBundleIdentifier ] && [ -f "$6" ] || exit 7
echo dev.example.simulator"#,
        );
        let app = path.join("Simulator App.app");
        fs::create_dir(&app).unwrap();
        fs::write(app.join("Info.plist"), "fixture").unwrap();
        let mut request = ArkUiXRun {
            target: ArkUiXTarget::IosSimulator,
            device_id: "booted".into(),
            artifact: app,
            tools: Tools::default(),
        };
        let cancel = AtomicBool::new(false);
        assert!(tool.run(&request, &cancel, &mut |_| {}).is_err());
        assert!(!path.join("xcrun.calls").exists());
        let devices = tool.devices(&cancel).unwrap();
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].name, "Test Phone (iOS 18.2)");
        request.device_id = UDID.into();
        tool.run(&request, &cancel, &mut |line| {
            if line == "simulator output" {
                cancel.store(true, Ordering::Release);
            }
        })
        .unwrap();
        let calls = fs::read_to_string(path.join("xcrun.calls")).unwrap();
        assert!(calls.contains(&format!(
            "simctl launch --console {UDID} dev.example.simulator"
        )));
        assert!(calls.contains(&format!("simctl terminate {UDID} dev.example.simulator")));
        assert!(!calls.contains("shutdown"));
    }

    #[test]
    fn capture_bounds_quiet_commands_and_reports_stderr() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("tool");
        let cancel = AtomicBool::new(false);
        script(&path, "exec sleep 5");
        let result = runner::capture(&mut Command::new(&path), &cancel, Duration::from_millis(90));
        assert!(result.err().unwrap().to_string().contains("timed out"));
        script(&path, "echo 'SDK missing' >&2; exit 7");
        let error = runner::capture(&mut Command::new(&path), &cancel, runner::QUERY)
            .unwrap()
            .checked("test")
            .unwrap_err();
        assert!(error.to_string().contains("SDK missing"));
    }
}
