use super::*;

#[test]
fn paths_are_virtual_and_permissions_and_versions_are_not_shell_expressions() {
    assert_eq!(relative(ROOT, true).unwrap(), "data/storage/el2/base");
    assert!(relative(ROOT, false).is_err());
    for path in [
        "",
        "/",
        "/data/app/el2/100/base/org.dev",
        "/data/storage/el2/base2",
        "/data/storage/el2/base/..",
        "/data/storage/el2/base/x//a",
        "/data/storage/el2/base/\\a",
        "/data/storage/el2/base/a\nb",
    ] {
        assert!(relative(path, true).is_err(), "{path}");
    }
    assert!(hash_guard("file", "0; echo yes").is_err());
    assert!(hash_guard("file", &digest("")).is_ok());
}

#[cfg(unix)]
mod unix {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    // Execute only the generated file operations against disposable fixture
    // files. No device transport, credentials, or project are involved.
    fn fixture() -> (tempfile::TempDir, Settings) {
        let dir = tempfile::tempdir().unwrap();
        let hdc = dir.path().join("mock");
        fs::create_dir_all(dir.path().join(&ROOT[1..])).unwrap();
        fs::write(
            &hdc,
            r#"#!/bin/sh
cd -P "$(dirname "$0")" || exit 1
[ "$1" = -t ] && [ "$2" = fixture ] || exit 1
shift 2
printf '%s\n' "$*" >> calls
case "$*" in
    "shell bm dump -n "*)
        if [ -e release ]; then debug=false; else debug=true; fi
        printf '{"applicationInfo":{"bundleName":"org.dev","debug":%s}}\n' "$debug";;
    "shell -b org.dev "*)
        [ ! -e denied ] || { echo "Permission denied"; exit 0; }
        export LC_ALL=C
        {
            cat <<'SH'
# Production HDC mounts allow traversal but deny realpath on ancestors.
realpath() { echo 'Permission denied' >&2; return 1; }
if ! command -v sha256sum >/dev/null; then sha256sum() { shasum -a 256 "$@"; }; fi
stat() {
    case "$2" in
        %h) echo 1;;
        *) printf '%s:4:mtime\n' "$(wc -c < "$3" | tr -d ' ')";;
    esac
}
SH
            # Emulate HDC consuming double quotes before executing the script.
            printf '%s\n' "$4" | tr -d '"' | sed 's/ | sh$//' | /bin/sh
            echo
        } | /bin/sh;;
    "file send -b org.dev "*)
        [ ! -e fail ] || { echo '[Fail] upload'; exit 0; }
        cp "$5" "$6";;
    "file recv -b org.dev "*) cp "$5" "$6";;
    *) echo "unscoped" >> unexpected; exit 1;;
esac
"#,
        )
        .unwrap();
        fs::set_permissions(&hdc, fs::Permissions::from_mode(0o700)).unwrap();
        (
            dir,
            Settings {
                hdc_path: Some(hdc.display().to_string()),
                ..Default::default()
            },
        )
    }

    #[test]
    fn requires_exact_debug_bundle_and_never_retries_without_scope() {
        let (tmp, tc) = fixture();
        assert!(connect(tc.clone(), "fixture", "org.other", &TaskContext::default()).is_err());
        fs::write(tmp.path().join("release"), "").unwrap();
        assert!(connect(tc.clone(), "fixture", "org.dev", &TaskContext::default()).is_err());
        fs::remove_file(tmp.path().join("release")).unwrap();
        fs::write(tmp.path().join("denied"), "").unwrap();
        let err = connect(tc, "fixture", "org.dev", &TaskContext::default())
            .err()
            .unwrap();
        assert!(err.to_string().contains("Permission denied"));
        let calls = fs::read_to_string(tmp.path().join("calls")).unwrap();
        assert_eq!(calls.matches("shell -b org.dev").count(), 1);
        assert!(!tmp.path().join("unexpected").exists());
    }

    #[test]
    fn dropping_the_target_cancels_later_mutations() {
        let (tmp, tc) = fixture();
        let task = TaskContext::default();
        let files = connect(tc, "fixture", "org.dev", &task).unwrap();
        let calls = fs::read(tmp.path().join("calls")).unwrap();
        task.cancel();
        assert!(files.mkdir(&format!("{ROOT}/unwanted")).is_err());
        assert_eq!(fs::read(tmp.path().join("calls")).unwrap(), calls);
    }

    #[test]
    fn round_trips_utf8_preserves_permissions_and_rejects_modified_destinations() {
        let (tmp, tc) = fixture();
        let files = connect(tc, "fixture", "org.dev", &TaskContext::default()).unwrap();
        let name = "a'b $(touch unexpected).txt";
        let path = format!("{ROOT}/{name}");
        let local = tmp.path().join("upload");
        let original = "\u{feff}旧\r\n";
        fs::write(&local, original).unwrap();
        assert!(files.version(&path).unwrap().is_none());
        files.upload(&local, &path, None).unwrap();
        assert_eq!(
            files.preview(&path).unwrap(),
            Preview::Text(original.into())
        );
        files.chmod(&path, 0o640).unwrap();
        assert!(files.chmod(&path, 0o4755).is_err());
        let version = files.version(&path).unwrap().unwrap();
        assert!(files.upload(&local, &path, None).is_err());
        files.save(&path, original, "new\n").unwrap();
        let saved = tmp.path().join(&path[1..]);
        assert_eq!(
            fs::metadata(&saved).unwrap().permissions().mode() & 0o777,
            0o640
        );
        assert!(files.save(&path, original, "stale").is_err());
        assert!(files.upload(&local, &path, Some(&version)).is_err());
        assert_eq!(fs::read_to_string(&saved).unwrap(), "new\n");
        fs::write(tmp.path().join("fail"), "").unwrap();
        assert!(files.save(&path, "new\n", "lost").is_err());
        fs::remove_file(tmp.path().join("fail")).unwrap();
        assert_eq!(fs::read_to_string(&saved).unwrap(), "new\n");
        files.upload(&local, &path, Some(&digest("new\n"))).unwrap();
        assert_eq!(fs::read_to_string(&saved).unwrap(), original);
        assert_eq!(files.list(ROOT).unwrap().len(), 1);
        assert!(!tmp.path().join("unexpected").exists());
    }

    #[test]
    fn download_plan_binds_a_conflicting_save_as_to_the_debug_bundle() {
        use open_deveco_core::DownloadChoice;
        let (tmp, tc) = fixture();
        fs::write(tmp.path().join(&ROOT[1..]).join("info.txt"), "device").unwrap();
        let target = tmp.path().join("copy.txt");
        fs::write(&target, "original").unwrap();
        let task = TaskContext::default();
        let files = connect(tc.clone(), "fixture", "org.dev", &task).unwrap();
        let entries = files.list(ROOT).unwrap();
        let plan =
            download::prepare(tc, "fixture", Some("org.dev"), &entries, &target, &task).unwrap();
        assert_eq!(plan.conflicts(), std::slice::from_ref(&target));
        assert!(plan.can_replace());
        assert_eq!(fs::read_to_string(&target).unwrap(), "original");
        let result = plan.save(DownloadChoice::KeepBoth).unwrap();
        assert_eq!(result.saved, 1);
        assert_eq!(fs::read_to_string(&target).unwrap(), "original");
        assert_eq!(
            fs::read_to_string(tmp.path().join("copy (1).txt")).unwrap(),
            "device"
        );
        assert!(!tmp.path().join("unexpected").exists());
    }

    #[test]
    fn recursive_operations_reject_links_and_require_explicit_deletion() {
        let (tmp, tc) = fixture();
        let files = connect(tc, "fixture", "org.dev", &TaskContext::default()).unwrap();
        let local = tmp.path().join("upload");
        fs::create_dir_all(local.join("nested")).unwrap();
        fs::write(local.join("nested/file"), "text").unwrap();
        let original = format!("{ROOT}/before");
        let after = format!("{ROOT}/after");
        files.upload(&local, &original, None).unwrap();
        files.rename(&original, "after").unwrap();
        files.mkdir(&original).unwrap();
        assert!(files.rename(&original, "after").is_err());
        assert!(files.rename(&original, "../escape").is_err());
        assert!(files.delete(ROOT, true).is_err());
        assert!(files.delete(&after, false).is_err());
        let link = tmp.path().join(&after[1..]).join("indirect");
        symlink(&local, &link).unwrap();
        assert!(
            files
                .preview(&format!("{after}/indirect/nested/file"))
                .is_err()
        );
        assert!(files.mkdir(&format!("{after}/indirect/escape")).is_err());
        assert!(files.delete(&after, true).is_err());
        assert!(!local.join("escape").exists());
        fs::remove_file(link).unwrap();
        let output = tmp.path().join("output");
        fs::create_dir(&output).unwrap();
        symlink(&local, output.join("nested")).unwrap();
        assert!(files.download(&after, &output, true).is_err());
        fs::remove_file(output.join("nested")).unwrap();
        files.download(&after, &output, true).unwrap();
        assert_eq!(
            fs::read_to_string(output.join("nested/file")).unwrap(),
            "text"
        );
        files.delete(&after, true).unwrap();
        assert_eq!(files.list(ROOT).unwrap()[0].path, original);
    }
}

// Match the shell contract of production debug mounts, including a read-only
// original descriptor and a writable /proc/self/fd handle for the same inode.
#[cfg(target_os = "linux")]
#[test]
fn restricted_mount_restores_a_failed_write_without_following_a_new_name() {
    let tmp = std::env::temp_dir();
    let dir = tempfile::tempdir_in(tmp).unwrap();
    let root = dir.path();
    std::fs::create_dir(root.join("files")).unwrap();
    let file = root.join("files/current");
    let backup = root.join("files/backup");
    let source = root.join("files/new");
    let save = |hash: &str| {
        std::process::Command::new("sh")
            .current_dir(root)
            .args(["-c", &format!(
                "{DIRECT_PATH} {REPLACE} ode_replace files/current files/backup files/new {} {hash}",
                digest("before"),
            )])
            .status().unwrap().success()
    };
    std::fs::write(&file, "before").unwrap();
    std::fs::write(&backup, "before").unwrap();
    std::fs::write(&source, "after").unwrap();
    assert!(!save(&digest("different")));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "before");
    assert!(!root.join("files/backup.keep").exists());
    assert!(save(&digest("after")));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "after");
    assert!(!save(&digest("after")));
    assert!(!root.join("files/backup.keep").exists());
}
