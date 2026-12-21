use super::*;

const CLICK: &str = r#"{"EVENT_TYPE":"pointer","OP_TYPE":"click","fingerNumber":"1","fingerList":[{"X_POSI":"40","Y_POSI":"82","W1_Text":"ignore this text"}],"BUNDLE":"org.demo"}"#;
const SWIPE: &str = r#"{"EVENT_TYPE":"pointer","OP_TYPE":"swipe","fingerNumber":"1","fingerList":[{"X_POSI":"220","Y_POSI":"82.000000","X2_POSI":"36","Y2_POSI":""}],"VELO":"756.000000"}"#;

#[test]
fn only_whitelisted_single_finger_coordinates_reach_the_injector() {
    let target = Target {
        bundle: "org.demo".into(),
        width: 240,
        height: 320,
        rotation: 0,
    };
    for (name, source, expected) in [
        ("click", CLICK, "click 40 82"),
        ("doubleClick", CLICK, "doubleClick 40 82"),
        ("longClick", CLICK, "longClick 40 82"),
        ("swipe", SWIPE, "swipe 220 82 36 0 756"),
        ("drag", SWIPE, "drag 220 82 36 0 756"),
        ("fling", SWIPE, "fling 220 82 36 0 756"),
    ] {
        let raw = source.replace("click", name).replace("swipe", name);
        let list = gestures::parse(&raw, &target).unwrap();
        assert_eq!(list[0].args(), expected);
    }
    for bad in [
        CLICK.replace("40", "240"),
        CLICK.replace("40", "-2"),
        CLICK.replace("40", "nan"),
        CLICK.replace("40", "40; exit"),
        CLICK.replace("click", "back"),
        CLICK.replace("org.demo", "org.other"),
        CLICK.replace("pointer", "keyboard"),
        CLICK.replace("click", "click && other"),
        CLICK.replace("\"1\"", "\"2\""),
        "{bad".to_owned(),
        format!("{CLICK}\n{{\"EVENT_TYPE\":\"key\"}}"),
        format!("{CLICK}\n").repeat(257),
    ] {
        assert!(
            gestures::parse(&bad, &target).is_err(),
            "accepted invalid UI input"
        );
    }
    assert!(gestures::parse("", &target).is_err());
}

#[test]
fn recording_and_playback_exclude_one_another_across_windows_and_devices() {
    let book = Recordings::default();
    assert!(book.lease("one", "", true).is_err());
    let owner = book.lease("one", "window", true).unwrap();
    assert!(book.lease("two", "window", false).is_err());
    assert!(book.lease("one", "other", false).is_err());
    assert!(book.lease("two", "other", true).is_ok());
    drop(owner);
    assert!(book.lease("one", "window", false).is_ok());
}

#[cfg(unix)]
mod hdc_fixture {
    use super::*;
    use crate::DeviceManager;
    use open_deveco_core::DeviceService;
    use std::{fs, os::unix::fs::PermissionsExt, path::Path};

    fn exe(path: &Path, contents: &str) {
        fs::write(path, contents).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    }

    fn setup() -> (tempfile::TempDir, DeviceManager) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let hdc = root.join("mock-hdc");
        fs::create_dir(root.join("sandbox")).unwrap();
        fs::write(root.join("rows"), format!("{CLICK}\n{SWIPE}\n")).unwrap();
        // Run the recorder's own script against temporary files with a fake
        // uitest. No argument from the user, a project or a device is evaluated.
        exe(
            &hdc,
            r#"#!/bin/sh
set -eu
cd "$(dirname "$0")"
[ "$1" = -t ] && [ "$2" = usb1 ] && [ "$3" = shell ] || exit 1
case "$4" in
    hidumper)
        echo "Width: 240"
        echo "Height: 320"
        if [ -f rotate ]; then echo 'Rotation: 1'; else echo 'Rotation: 0'; fi ;;
    aa)
        echo 'AbilityRecord ID #1'
        if [ -f switched ]; then echo "app name [org.other]"; else echo 'app name [org.demo]'; fi
        echo 'state #FOREGROUND' ;;
    *'ode-record-'*)
        script=$(printf '%s\n' "$4" | sed 's|/data/local/tmp|./sandbox|g;s|sleep 1$|sleep 0.2|g')
        case "$script" in *'/data/'*) exit 1;; esac
        PATH="$PWD:$PATH" /bin/sh -c "$script" ;;
    'uitest uiInput '*)
        echo "$4" >> commands
        [ ! -f switch_after_one ] || touch switched
        echo ODE_INPUT_OK ;;
    *) exit 1 ;;
esac
"#,
        );
        exe(
            &root.join("uitest"),
            r#"#!/bin/sh
set -eu
[ "$1" = uiRecord ] || exit 1
case "$2" in
    record)
        [ "$3 $4 $5 $6" = "-W false -c false" ] || exit 1
        cat rows > sandbox/record.csv
        echo 'Started Recording Successfully...'
        trap 'exit 0' TERM
        n=0
        while [ "$n" -lt 200 ]; do n=$((n+1)); sleep 0.05; done ;;
    read) cat sandbox/record.csv ;;
    *) exit 1 ;;
esac
"#,
        );
        #[cfg(target_os = "macos")]
        exe(
            &root.join("stat"),
            r#"#!/bin/sh
case "$2" in
    %s) /usr/bin/stat -f '%z' "$3" ;;
    %d:%i) /usr/bin/stat -f '%d:%i' "$3" ;;
    *) exit 1 ;;
esac
"#,
        );
        let manager = DeviceManager::new();
        manager.configure_toolchain(&ToolchainSettings {
            hdc_path: Some(hdc.display().to_string()),
            ..Default::default()
        });
        (dir, manager)
    }

    #[test]
    fn only_the_just_finished_recording_on_the_same_target_replays() {
        let (dir, manager) = setup();
        let root = dir.path();
        let stop = AtomicBool::new(false);
        let cancel = AtomicBool::new(false);
        let (token, n) = manager
            .record_ui_test("usb1", "window", &stop, &cancel, &mut || {
                stop.store(true, Ordering::Release)
            })
            .unwrap();
        assert_eq!(n, 2);
        assert_eq!(fs::read_dir(root.join("sandbox")).unwrap().count(), 0);
        for (id, window, key) in [
            ("other", "window", token.as_str()),
            ("usb1", "other", &token),
            ("usb1", "window", "forged"),
        ] {
            assert!(manager.replay_ui_test(id, window, key, &cancel).is_err());
        }
        assert!(
            manager
                .replay_ui_test("usb1", "window", &token, &AtomicBool::new(true))
                .is_err()
        );
        fs::write(root.join("rotate"), "").unwrap();
        assert!(
            manager
                .replay_ui_test("usb1", "window", &token, &cancel)
                .is_err()
        );
        fs::remove_file(root.join("rotate")).unwrap();
        assert!(!root.join("commands").exists());
        manager
            .replay_ui_test("usb1", "window", &token, &cancel)
            .unwrap();
        let commands = fs::read_to_string(root.join("commands")).unwrap();
        assert_eq!(
            commands,
            "uitest uiInput click 40 82 && echo ODE_INPUT_OK\nuitest uiInput swipe 220 82 36 0 756 && echo ODE_INPUT_OK\n"
        );
        fs::write(root.join("switch_after_one"), "").unwrap();
        assert!(
            manager
                .replay_ui_test("usb1", "window", &token, &cancel)
                .is_err()
        );
        assert_eq!(
            fs::read_to_string(root.join("commands"))
                .unwrap()
                .lines()
                .count(),
            3
        );
        fs::remove_file(root.join("switched")).unwrap();
        stop.store(false, Ordering::Release);
        assert!(
            manager
                .record_ui_test("usb1", "window", &stop, &cancel, &mut || cancel
                    .store(true, Ordering::Release))
                .is_err()
        );
        assert_eq!(fs::read_dir(root.join("sandbox")).unwrap().count(), 0);
        cancel.store(false, Ordering::Release);
        assert!(
            manager
                .replay_ui_test("usb1", "window", &token, &cancel)
                .is_err()
        );
        assert_eq!(
            fs::read_to_string(root.join("commands"))
                .unwrap()
                .lines()
                .count(),
            3
        );
    }

    #[test]
    fn existing_or_replaced_csv_is_neither_overwritten_nor_removed() {
        let (dir, manager) = setup();
        let csv = dir.path().join("sandbox/record.csv");
        fs::write(&csv, "existing").unwrap();
        let stop = AtomicBool::new(false);
        let cancel = AtomicBool::new(false);
        let err = manager
            .record_ui_test("usb1", "window", &stop, &cancel, &mut || {
                panic!("not our file")
            })
            .unwrap_err();
        assert!(err.to_string().contains("already contains"), "{err}");
        assert_eq!(fs::read_to_string(&csv).unwrap(), "existing");
        fs::remove_file(&csv).unwrap();
        let err = manager
            .record_ui_test("usb1", "window", &stop, &cancel, &mut || {
                fs::remove_file(&csv).unwrap();
                fs::write(&csv, "other owner").unwrap();
                stop.store(true, Ordering::Release)
            })
            .unwrap_err();
        assert!(err.to_string().contains("cleanup"), "{err}");
        assert_eq!(fs::read_to_string(csv).unwrap(), "other owner");
        assert!(!dir.path().join("commands").exists());
    }
}
