use super::*;

fn entry(path: &str, is_dir: bool) -> Entry {
    Entry {
        name: path.rsplit('/').next().unwrap().to_owned(),
        path: path.into(),
        is_dir,
        size: 0,
        modified: String::new(),
        permissions: if is_dir { "drwx------" } else { "-rw-------" }.into(),
    }
}

fn fetch(remote: &str, local: &Path) -> CoreResult<()> {
    fs::write(local, remote).map_err(failed)
}

fn scan(root: &Path, entries: Vec<Entry>) -> (Plan, Vec<Item>) {
    let (mut plan, dir) = Plan::new(root, TaskContext::default()).unwrap();
    let items = plan
        .scan(entries, Some(&dir), Path::new(""), &mut |path| {
            Ok(vec![entry(&format!("{path}/data"), false)])
        })
        .unwrap();
    (plan, items)
}

#[test]
fn inspect_before_transfer_and_reserve_both_original_and_alternate_names() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(root.join("file.txt"), "original").unwrap();
    fs::write(root.join("file (1).txt"), "other").unwrap();
    let (plan, items) = scan(
        root,
        vec![
            entry("/a/file.txt", false),
            entry("/b/file.txt", false),
            entry("/a/file (2).txt", false),
        ],
    );
    assert_eq!(plan.conflicts.len(), 2);
    assert!(!plan.can_replace);
    assert!(plan.run(&items, Choice::Replace, &mut fetch).is_err());
    assert!(!root.join("file (2).txt").exists());
    let result = plan.run(&items, Choice::KeepBoth, &mut fetch).unwrap();
    assert_eq!(result.saved, 3);
    assert!(result.failures.is_empty());
    assert_eq!(
        result.renamed,
        [root.join("file (3).txt"), root.join("file (4).txt")]
    );
    for (name, value) in [
        ("file.txt", "original"),
        ("file (1).txt", "other"),
        ("file (2).txt", "/a/file (2).txt"),
        ("file (3).txt", "/a/file.txt"),
        ("file (4).txt", "/b/file.txt"),
    ] {
        assert_eq!(fs::read_to_string(root.join(name)).unwrap(), value);
    }
}

#[test]
fn nested_conflicts_require_confirmation_and_recheck_same_inode_after_transfer() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::create_dir(root.join("folder")).unwrap();
    let dest = root.join("folder/data");
    fs::write(&dest, "old").unwrap();
    let (plan, items) = scan(root, vec![entry("/folder", true)]);
    assert_eq!(plan.conflicts, std::slice::from_ref(&dest));
    assert!(plan.can_replace);
    let result = plan
        .run(&items, Choice::Skip, &mut |_, _| panic!("skipped file"))
        .unwrap();
    assert_eq!((result.skipped, result.saved), (1, 0));
    assert_eq!(fs::read_to_string(&dest).unwrap(), "old");
    let result = plan
        .run(&items, Choice::Replace, &mut |remote, local| {
            fs::write(&dest, "new").unwrap();
            fetch(remote, local)
        })
        .unwrap();
    assert_eq!((result.saved, result.failures.len()), (0, 1));
    assert_eq!(fs::read_to_string(&dest).unwrap(), "new");
    let (plan, items) = scan(root, vec![entry("/folder", true)]);
    assert_eq!(
        plan.run(&items, Choice::Replace, &mut fetch).unwrap().saved,
        1
    );
    assert_eq!(fs::read_to_string(&dest).unwrap(), "/folder/data");
}

#[test]
fn new_files_and_cancellation_during_transfer_never_publish_over_existing_data() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let (plan, items) = scan(root, vec![entry("/data", false)]);
    assert!(plan.conflicts.is_empty());
    let result = plan
        .run(&items, Choice::Skip, &mut |remote, local| {
            fs::write(root.join("data"), "raced").unwrap();
            fetch(remote, local)
        })
        .unwrap();
    assert_eq!(result.failures.len(), 1);
    assert_eq!(fs::read_to_string(root.join("data")).unwrap(), "raced");
    let (plan, items) = scan(root, vec![entry("/fresh", false)]);
    assert!(
        plan.run(&items, Choice::Skip, &mut |remote, local| {
            plan.task.cancel();
            fetch(remote, local)
        })
        .is_err()
    );
    assert_eq!(fs::read_dir(root).unwrap().count(), 1);
}

#[cfg(unix)]
#[test]
fn protected_files_are_preserved_and_directory_links_are_not_traversed() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let temp = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(root.join("old"), "original").unwrap();
    fs::set_permissions(root.join("old"), fs::Permissions::from_mode(0o444)).unwrap();
    symlink(outside.path(), root.join("folder")).unwrap();
    let (plan, items) = scan(root, vec![entry("/folder", true), entry("/old", false)]);
    assert!(!plan.can_replace);
    assert!(plan.run(&items, Choice::Replace, &mut fetch).is_err());
    let result = plan.run(&items, Choice::KeepBoth, &mut fetch).unwrap();
    assert_eq!(result.renamed.len(), 2);
    assert_eq!(result.saved, 2);
    assert_eq!(fs::read_to_string(root.join("old")).unwrap(), "original");
    assert!(root.join("folder (1)/data").is_file());
    assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0);
}

#[cfg(unix)]
#[test]
fn replacing_an_open_directory_with_a_link_invalidates_the_transfer() {
    use std::os::unix::fs::symlink;
    let temp = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let root = temp.path();
    let folder = root.join("folder");
    fs::create_dir(&folder).unwrap();
    let (plan, items) = scan(root, vec![entry("/folder", true)]);
    let result = plan
        .run(&items, Choice::Skip, &mut |remote, local| {
            fs::rename(&folder, outside.path().join("moved")).unwrap();
            symlink(outside.path(), &folder).unwrap();
            fetch(remote, local)
        })
        .unwrap();
    assert_eq!(result.failures.len(), 1);
    assert!(!outside.path().join("data").exists());
    assert!(!outside.path().join("moved/data").exists());
}

#[cfg(unix)]
#[test]
fn save_as_defers_hdc_until_the_local_conflict_has_been_resolved() {
    use open_deveco_core::DeviceService;
    use std::os::unix::fs::PermissionsExt;

    let tmp = tempfile::tempdir().unwrap();
    let hdc = tmp.path().join("test hdc");
    fs::write(
        &hdc,
        r#"#!/bin/sh
set -eu
[ "$#" = 6 ] && [ "$1 $2 $3 $4 $5" = "-t usb-1 file recv /data/original.txt" ] || exit 1
echo called >> "$0.calls"
printf 'new' > "$6"
"#,
    )
    .unwrap();
    fs::set_permissions(&hdc, fs::Permissions::from_mode(0o700)).unwrap();
    let device = crate::DeviceManager::new();
    device.configure_toolchain(&Settings {
        hdc_path: Some(hdc.to_string_lossy().into_owned()),
        ..Default::default()
    });
    let target = tmp.path().join("report.txt");
    let calls = tmp.path().join("test hdc.calls");
    fs::write(&target, "old").unwrap();
    let prepare = || {
        device
            .prepare_device_download(
                "usb-1",
                None,
                &[entry("/data/original.txt", false)],
                &target,
                &TaskContext::default(),
            )
            .unwrap()
    };
    let pending = prepare();
    assert_eq!(pending.conflicts(), std::slice::from_ref(&target));
    assert!(pending.can_replace());
    drop(pending);
    assert_eq!(prepare().save(Choice::Skip).unwrap().skipped, 1);
    assert!(!calls.exists());
    let report = prepare().save(Choice::KeepBoth).unwrap();
    assert!(report.failures.is_empty(), "{:?}", report.failures);
    let copy = tmp.path().join("report (1).txt");
    assert_eq!(report.renamed, std::slice::from_ref(&copy));
    assert_eq!(fs::read_to_string(&copy).unwrap(), "new");
    assert_eq!(fs::read_to_string(&target).unwrap(), "old");
    let report = prepare().save(Choice::Replace).unwrap();
    assert!(report.failures.is_empty(), "{:?}", report.failures);
    assert_eq!(fs::read_to_string(&target).unwrap(), "new");
    assert_eq!(fs::read_to_string(calls).unwrap(), "called\ncalled\n");
}
