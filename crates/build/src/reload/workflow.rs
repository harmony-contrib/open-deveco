use super::*;
use std::sync::atomic::AtomicBool;

fn fixture(path: &Path) -> (BuildRequest, Layout) {
    let root = path.canonicalize().unwrap();
    let shared = root.join("packages/shared");
    fs::create_dir_all(&shared).unwrap();
    let req = BuildRequest {
        workspace_root: root,
        module_name: "shared".into(),
        module_root: Some(shared),
        product_name: "demo".into(),
        target: Some(BuildTarget::Hsp),
        target_name: "mobile".into(),
        ..Default::default()
    };
    let layout = Layout::new(&req).unwrap();
    (req, layout)
}

fn put(path: &Path, content: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

#[test]
fn target_sources_deletions_and_resources_are_compared_by_content() {
    let dir = tempfile::tempdir().unwrap();
    let (req, layout) = fixture(dir.path());
    let cancel = AtomicBool::new(false);
    let scan = || sources::scan(&layout, &req, &cancel).unwrap();
    put(
        &layout.module.join("build-profile.json5"),
        r#"{targets:[
        {name:'mobile',source:{sourceRoots:['./generated/contracts']}},
        {name:'tablet',source:{sourceRoots:['./unused']}}]}"#,
    );
    put(
        &layout.workspace.join("build-profile.json5"),
        r#"{modules:[
        {name:'shared',targets:[{name:'mobile',source:{sourceRoots:['src/custom']}}]}]}"#,
    );
    let first = layout.source.join("Index.ets");
    put(&first, "count=1");
    let old = scan();
    let timestamp = first.metadata().unwrap().modified().unwrap();
    put(&first, "count=2");
    fs::File::options()
        .write(true)
        .open(&first)
        .unwrap()
        .set_modified(timestamp)
        .unwrap();
    let current = scan();
    let delta = sources::compare(&layout, &old, &current).unwrap().unwrap();
    assert!(delta.hot);
    assert_eq!(delta.list["modifiedFiles"], json!(["Index.ets"]));
    assert_eq!(delta.list["modifiedFilesV2"][0]["filePath"], json!(first));
    assert!(
        sources::compare(&layout, &current, &scan())
            .unwrap()
            .is_none()
    );
    fs::remove_file(&first).unwrap();
    let deleted = sources::compare(&layout, &current, &scan())
        .unwrap()
        .unwrap();
    assert!(deleted.deleted_scripts && deleted.scripts);
    assert!(!deleted.hot && !deleted.resources);
    for name in [
        "src/custom/ets/library.ts",
        "src/mobile/ets/Button.ets",
        "generated/contracts/contract.js",
        "unused/excluded.ts",
        "src/tablet/ets/Other.ets",
        "src/main/resources/rawfile/note.txt",
        "src/mobile/resources/base/media/splash.png",
    ] {
        put(&layout.module.join(name), "data");
    }
    let delta = sources::compare(&layout, &current, &scan())
        .unwrap()
        .unwrap();
    assert!(!delta.hot);
    assert_eq!(delta.list["removedFiles"], json!(["Index.ets"]));
    assert_eq!(delta.list["modifiedFiles"].as_array().unwrap().len(), 3);
    assert_eq!(
        delta.list["resources"]["rawFile"][0]["filePath"],
        json!(layout.module.join("src/main/resources/rawfile/note.txt"))
    );
    assert_eq!(
        delta.list["resources"]["resFile"][0]["resourcePath"],
        json!(layout.module.join("src/mobile/resources"))
    );
    let with_resources = scan();
    fs::remove_file(layout.module.join("src/main/resources/rawfile/note.txt")).unwrap();
    let deleted = sources::compare(&layout, &with_resources, &scan())
        .unwrap()
        .unwrap();
    assert!(deleted.resources && !deleted.scripts && !deleted.deleted_scripts);
    cancel.store(true, Ordering::Release);
    assert!(sources::scan(&layout, &req, &cancel).is_err());
}

#[test]
fn a_late_or_replaced_patch_cannot_confirm_the_wrong_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let (req, layout) = fixture(dir.path());
    let file = layout.output.join("shared-signed.hqf");
    put(&file, "signed fixture");
    let patch = HotReloadPatch {
        package: file.clone(),
        source_map: None,
    };
    let hash = sources::digest(&file, &AtomicBool::new(false)).unwrap();
    let base = json!({"generation":"run","current":{"Index.ets":1}});
    layout.save(BASE, &base).unwrap();
    layout
        .save(
            PENDING,
            &json!({"generation":"old","digest":hash,"snapshot":{"Index.ets":2}}),
        )
        .unwrap();
    assert!(applied(&req, &patch).is_err());
    layout
        .save(
            PENDING,
            &json!({"generation":"run","digest":hash,"snapshot":{"Index.ets":2}}),
        )
        .unwrap();
    put(&file, "different");
    assert!(applied(&req, &patch).is_err());
    assert_eq!(layout.read(BASE).unwrap().unwrap(), base);
    put(&file, "signed fixture");
    applied(&req, &patch).unwrap();
    assert_eq!(
        layout.read(BASE).unwrap().unwrap()["current"],
        json!({"Index.ets":2})
    );
    assert!(applied(&req, &patch).is_err());
}

#[test]
fn resource_only_hqf_is_valid_only_for_a_non_script_change_in_the_matching_module() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("resources.hqf");
    let mut zip = zip::ZipWriter::new(fs::File::create(&path).unwrap());
    let options = zip::write::SimpleFileOptions::default();
    zip.start_file("patch.json", options).unwrap();
    zip.write_all(br#"{"app":{"patchVersionCode":3},"module":{"name":"shared"}}"#)
        .unwrap();
    zip.start_file("resources/rawfile/note.txt", options)
        .unwrap();
    zip.write_all(b"hello").unwrap();
    zip.finish().unwrap();
    assert!(validate(&path, "shared", false, true).is_ok());
    assert!(validate(&path, "entry", false, true).is_err());
    assert!(validate(&path, "shared", true, false).is_err());
    assert!(validate(&path, "shared", true, true).is_err());
}

#[cfg(unix)]
#[test]
fn hvigor_uses_its_own_hsp_worker_and_a_current_hqf_without_arkdown() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let (mut req, layout) = fixture(dir.path());
    let wrapper = layout.workspace.join("hvigorw");
    put(
        &wrapper,
        r#"#!/bin/sh
set -eu
echo "$*" >> calls
case "$*" in
  *"module=shared@mobile"*) ;;
  *) exit 55 ;;
esac
base=packages/shared/build
case "$*" in
  *" assembleHsp")
    mkdir -p "$base/demo/outputs/mobile"
    echo base > "$base/demo/outputs/mobile/shared-unsigned.hsp";;
  *" tasks") echo 'HotReloadBuild'; echo 'assembleDevHqf';;
  *"--hot-reload-build HotReloadBuild")
    grep -q 'hotReload' "$base/config/buildConfig.json"
    echo symbols > "$base/demo/intermediates/loader_out/mobile/ets/symbolMap.map";;
  *"--hot-compile assembleDevHqf")
    grep -q 'hotReload' "$base/config/buildConfig.json"
    mkdir -p "$base/demo/outputs/mobile"
    echo hot > "$base/demo/outputs/mobile/shared-unsigned.hqf";;
  *" assembleDevHqf")
    grep -q 'coldReload' "$base/config/buildConfig.json"
    echo stale > "$base/demo/outputs/mobile/shared-unsigned.hqf";;
  *) exit 56 ;;
esac
"#,
    );
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o700)).unwrap();
    req.toolchain.build_backend = BuildBackend::Hvigor;
    req.toolchain.hvigorw_path = Some(wrapper.display().to_string());
    req.toolchain.arkdown_path = Some("must-never-run".into());
    let runner = BuildRunner::default();
    put(&layout.source.join("Panel.ets"), "let a=1");
    assert!(runner.run_reloadable(&req).unwrap().reload_ready);
    assert!(runner.run_reloadable(&req).unwrap().reload_ready);
    let tasks = tasks::Tasks::load(&layout.read(BASE).unwrap().unwrap());
    let previous = json!({"packages/shared/src/main/ets/Panel.ets":{"digest":"old"}});
    let current = json!({"packages/shared/src/main/ets/Panel.ets":{"digest":"new"}});
    let changes = sources::compare(&layout, &previous, &current)
        .unwrap()
        .unwrap();
    let (path, signed) = tasks
        .package(
            &runner,
            &req,
            &layout,
            &changes,
            &Default::default(),
            Path::new("base.hsp"),
        )
        .unwrap();
    assert_eq!(fs::read_to_string(path).unwrap(), "hot\n");
    assert!(!signed);

    // Repackaging a previous bytecode file cannot acknowledge a removal.
    let stale = layout.changes.with_file_name("ets").join("modules.abc");
    put(&stale, "old bytecode");
    fs::File::options()
        .write(true)
        .open(&stale)
        .unwrap()
        .set_modified(SystemTime::UNIX_EPOCH)
        .unwrap();
    let removed = sources::compare(&layout, &current, &json!({}))
        .unwrap()
        .unwrap();
    let err = tasks
        .package(
            &runner,
            &req,
            &layout,
            &removed,
            &Default::default(),
            Path::new("base.hsp"),
        )
        .unwrap_err();
    assert!(err.to_string().contains("deleted files"));
    assert!(!layout.config.exists());
    let calls = fs::read_to_string(layout.workspace.join("calls")).unwrap();
    assert!(!calls.contains("--no-incremental"));
    assert_eq!(calls.matches("HotReloadBuild").count(), 1);
    assert_eq!(calls.matches("assembleHsp").count(), 2);
    assert!(calls.contains("--hot-compile assembleDevHqf"));
    let (_guard, program, args) = crate::hot_reload::command(&req).unwrap();
    assert_eq!(program, wrapper);
    assert_eq!(args.last().unwrap(), "HotReloadBuild");
}
