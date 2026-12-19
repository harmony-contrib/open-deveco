use super::*;
use ProjectTransfer::*;
use serde_json::json;
use std::{fs, io::Write};
use tempfile::TempDir;

static RUN: AtomicBool = AtomicBool::new(false);

fn write(path: &Path, bytes: impl AsRef<[u8]>) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

fn project() -> (TempDir, ProjectManager, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let manager = ProjectManager::with_db_path(dir.path().join("state.db"));
    let path = dir.path().join("Project");
    write(
        &path.join("build-profile.json5"),
        r#"{
        // preserve module mappings
        app: {products: [{name:'default',compatibleSdkVersion:'6.1.0(23)'}]},
        modules:[{name:'entry',srcPath:'./entry'}],
    }"#,
    );
    write(
        &path.join("entry/src/main/module.json5"),
        "{module:{name:'entry',type:'entry'}}",
    );
    write(
        &path.join("entry/build-profile.json5"),
        "{targets:[{name:'default'}]}",
    );
    write(
        &path.join("entry/oh-package.json5"),
        "{name:'entry',version:'1.0.0'}",
    );
    let root = canonicalize_clean(&path).unwrap();
    (dir, manager, root)
}

#[test]
fn module_export_checks_boundaries_in_the_workspace_path_namespace() {
    let (_dir, manager, root) = project();
    // A native picker can return a verbatim path on Windows.
    let picked = root.canonicalize().unwrap();
    let review = |destination| {
        manager.review_transfer(
            &picked,
            &ExportModule {
                module: "entry".into(),
                destination,
            },
            &RUN,
        )
    };
    let sibling = root.join("entry-other");
    fs::create_dir(&sibling).unwrap();
    let export = review(picked.join("entry-other").join("copy.zip")).unwrap();
    assert_eq!(export.files, [sibling.join("copy.zip")]);
    assert!(review(picked.join("entry").join("copy.zip")).is_err());
    #[cfg(unix)]
    {
        let alias = root.join("alias");
        std::os::unix::fs::symlink(root.join("entry"), &alias).unwrap();
        assert!(review(alias.join("copy.zip")).is_err());
        fs::rename(root.join("entry"), root.join("moved")).unwrap();
        std::os::unix::fs::symlink(root.join("moved"), root.join("entry")).unwrap();
        assert!(review(sibling.join("copy.zip")).is_err());
    }
}

#[test]
fn archive_round_trip_preserves_comments_and_renames_before_registration() {
    let (dir, manager, root) = project();
    let zip = dir.path().join("entry.zip");
    write(&root.join("entry/build/artifact"), [1, 2]);
    write(&root.join("entry/.hvigor/cache"), [0]);
    write(&root.join("entry/oh_modules/dependency"), [3]);
    write(&root.join("entry/src/main/icon.png"), [0, 255, 254]);
    let export = manager
        .review_transfer(
            &root,
            &ExportModule {
                module: "entry".into(),
                destination: zip.clone(),
            },
            &RUN,
        )
        .unwrap();
    assert!(!zip.exists());
    manager.apply_transfer(&root, &export, &[], &RUN).unwrap();
    let contents = archive::collect(&zip, &RUN).unwrap();
    assert_eq!(contents.len(), 5);
    assert!(contents.contains_key("entry/src/main/module.json5"));
    let request = |name: &str| ImportModule {
        source: zip.clone(),
        name: name.into(),
    };
    assert!(manager.review_transfer(&root, &request(""), &RUN).is_err());
    let plan = manager
        .review_transfer(&root, &request("second"), &RUN)
        .unwrap();
    assert!(!root.join("second").exists());
    let cancel = AtomicBool::new(true);
    assert!(manager.apply_transfer(&root, &plan, &[], &cancel).is_err());
    assert!(!root.join("second").exists());
    manager.apply_transfer(&root, &plan, &[], &RUN).unwrap();
    let history = manager
        .list_local_history(&root, "build-profile.json5")
        .unwrap();
    assert_eq!(history.len(), 1);
    assert!(!history[0].content.contains("second"));
    assert!(
        fs::read_to_string(root.join("build-profile.json5"))
            .unwrap()
            .contains("// preserve module mappings")
    );
    assert_eq!(
        fs::read(root.join("second/src/main/icon.png")).unwrap(),
        [0, 255, 254]
    );
    assert_eq!(
        parse(&fs::read(root.join("second/src/main/module.json5")).unwrap()).unwrap()["module"]["name"],
        "second"
    );
    let info = scanner::detect_project(&root).unwrap();
    assert_eq!(info.modules.len(), 2);
    assert_eq!(info.modules[1].targets[0].apply_to_products, ["default"]);
}

#[test]
fn har_dir_checks_models_sdk_dependencies_and_stale_bytes() {
    let (dir, manager, root) = project();
    let src = dir.path().join("har");
    write(
        &src.join("src/main/module.json5"),
        "{module:{name:'sharedutils',type:'har'}}",
    );
    let request = ImportModule {
        source: src.clone(),
        name: String::new(),
    };
    let review = || manager.review_transfer(&root, &request, &RUN);
    write(&src.join("build-profile.json5"), "{apiType:'faMode'}");
    assert!(review().is_err());
    write(
        &src.join("build-profile.json5"),
        "{compatibleSdkVersion:24}",
    );
    assert!(review().is_err());
    write(
        &src.join("build-profile.json5"),
        "{compatibleSdkVersion:22}",
    );
    write(
        &src.join("oh-package.json5"),
        "{dependencies:{other:'file:../missing'}}",
    );
    assert!(review().is_err());
    write(
        &src.join("oh-package.json5"),
        "{dependencies:{other:'file:../entry'}}",
    );
    let plan = review().unwrap();
    assert!(plan.install_dependencies);
    write(&src.join("Index.ets"), "changed");
    assert!(manager.apply_transfer(&root, &plan, &[], &RUN).is_err());
    assert!(!root.join("sharedutils").exists());
    manager
        .apply_transfer(&root, &review().unwrap(), &[], &RUN)
        .unwrap();
    assert!(root.join("sharedutils/Index.ets").is_file());
    assert!(root.join("sharedutils/src/main/resources").is_dir());
}

#[test]
fn app_scope_merges_by_property_resource_name_and_binary_file() {
    let (dir, manager, root) = project();
    let a = root.join("AppScope");
    let b = dir.path().join("incoming");
    let file = "resources/base/element/string.json";
    write(&a.join("app.json5"), "{app:{vendor:'one',versionCode:1}}");
    write(&b.join("app.json5"), "{app:{vendor:'two',versionName:'1'}}");
    write(
        &a.join(file),
        r#"{"string":[{"name":"label","value":"A"}]}"#,
    );
    write(
        &b.join(file),
        r#"{"string":[{"name":"new","value":"N"},{"name":"label","value":"B"}]}"#,
    );
    write(&a.join("resources/logo.png"), [255]);
    write(&b.join("resources/logo.png"), [254]);
    let plan = manager
        .review_transfer(&root, &ImportAppScope { source: b }, &RUN)
        .unwrap();
    assert_eq!(plan.conflicts.len(), 3);
    assert!(manager.apply_transfer(&root, &plan, &[], &RUN).is_err());
    use TransferChoice::*;
    manager
        .apply_transfer(&root, &plan, &[Current, Incoming, Incoming], &RUN)
        .unwrap();
    let doc = parse(&fs::read(a.join("app.json5")).unwrap()).unwrap();
    assert_eq!(
        doc["app"],
        json!({"vendor":"one","versionCode":1,"versionName":"1"})
    );
    let resource = parse(&fs::read(a.join(file)).unwrap()).unwrap();
    assert_eq!(resource["string"][0]["value"], "B");
    assert_eq!(resource["string"][1]["value"], "N");
    assert_eq!(fs::read(a.join("resources/logo.png")).unwrap(), [254]);
}

#[test]
fn archive_rejects_escape_and_portability_collisions() {
    for name in [
        "../evil",
        "module/../../evil",
        "C:/absolute",
        "x\\..\\evil",
        "foo/.git/hooks",
        "a/CON",
        "x//y",
    ] {
        assert!(archive::safe(name).is_err());
    }
    let (dir, manager, root) = project();
    let path = dir.path().join("app.zip");
    let mut zip = zip::ZipWriter::new(fs::File::create(&path).unwrap());
    for file in ["app.json5", "resources/a", "resources/A"] {
        zip.start_file(file, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(b"{app:{}}").unwrap();
    }
    drop(zip.finish().unwrap());
    assert!(
        manager
            .review_transfer(&root, &ImportAppScope { source: path }, &RUN)
            .is_err()
    );
    assert!(!root.join("AppScope").exists());
}

#[test]
fn migration_preflights_all_packages_and_writes_a_restorable_backup() {
    let (_dir, manager, root) = project();
    fs::remove_file(root.join("entry/oh-package.json5")).unwrap();
    let legacy = br#"{"name":"root","version":"1","dependencies":{"@ohos/hvigor":"5","lib":"1"}}"#;
    write(&root.join("package.json"), legacy);
    write(&root.join(".npmrc"), "registry=https://example.invalid\n");
    write(&root.join("entry/package.json"), "invalid");
    write(&root.join("entry/build/outputs/old.har"), "old");
    write(&root.join(".hvigor/cache"), "cache");
    let review = || manager.review_transfer(&root, &MigrateToOhpm, &RUN);
    assert!(manager.needs_ohpm_migration(&root).unwrap());
    assert!(review().is_err());
    assert!(!root.join("oh-package.json5").exists());
    write(
        &root.join("entry/package.json"),
        r#"{"name":"entry","version":"1"}"#,
    );
    let plan = review().unwrap();
    let report = manager.apply_transfer(&root, &plan, &[], &RUN).unwrap();
    assert!(!root.join("entry/build").exists());
    assert!(!root.join(".hvigor").exists());
    let backup = report.backup.unwrap();
    assert_eq!(
        fs::read(
            backup
                .with_extension("outputs")
                .join("entry/build/outputs/old.har")
        )
        .unwrap(),
        b"old"
    );
    let saved = archive::collect(&backup, &RUN).unwrap();
    assert_eq!(saved["package.json"], legacy);
    assert!(!root.join("package.json").exists());
    assert!(root.join(".ohpmrc").is_file());
    assert!(root.join("entry/oh-package.json5").is_file());
    assert!(!manager.needs_ohpm_migration(&root).unwrap());
    let doc = parse(&fs::read(root.join("hvigor/hvigor-config.json5")).unwrap()).unwrap();
    assert_eq!(doc["dependencies"]["@ohos/hvigor"], "5");
}

#[test]
fn migrating_a_module_leaves_the_unrelated_node_root_untouched() {
    let (_dir, manager, root) = project();
    let node_files = [
        ("package.json", r#"{"name":"tooling","version":"1.0.0"}"#),
        ("package-lock.json", "{}"),
        ("npm-shrinkwrap.json", "{}"),
        (".npmrc", "//registry.invalid/:_authToken=test-only-token\n"),
        ("build/index.js", "console.log('node')"),
    ];
    for (name, data) in node_files {
        write(&root.join(name), data);
    }
    assert!(!manager.needs_ohpm_migration(&root).unwrap());

    fs::remove_file(root.join("entry/oh-package.json5")).unwrap();
    write(
        &root.join("entry/package.json"),
        r#"{"name":"entry","version":"1"}"#,
    );
    write(&root.join("entry/build/old.har"), "old");
    assert!(manager.needs_ohpm_migration(&root).unwrap());

    let plan = manager
        .review_transfer(&root, &MigrateToOhpm, &RUN)
        .unwrap();
    let report = manager.apply_transfer(&root, &plan, &[], &RUN).unwrap();
    let saved = archive::collect(report.backup.as_ref().unwrap(), &RUN).unwrap();
    assert!(saved.contains_key("entry/package.json"));
    assert!(root.join("entry/oh-package.json5").is_file());
    assert!(!root.join("entry/build").exists());
    for (name, data) in node_files {
        assert!(!plan.files.contains(&root.join(name)));
        assert!(!saved.contains_key(name));
        assert_eq!(fs::read_to_string(root.join(name)).unwrap(), data);
    }
    assert!(!root.join("oh-package.json5").exists());
    assert!(!root.join(".ohpmrc").exists());
    assert!(!manager.needs_ohpm_migration(&root).unwrap());
}

#[test]
fn published_files_are_rolled_back_on_a_late_conflict() {
    let (_dir, _manager, root) = project();
    let first = root.join("new/file.bin");
    let other = root.join("build-profile.json5");
    let edits = [
        write::Edit {
            path: first.clone(),
            old: None,
            next: Some(vec![1]),
        },
        write::Edit {
            path: other.clone(),
            old: None,
            next: Some(vec![9]),
        },
    ];
    assert!(write::commit(&root, &edits, &[], &[], &RUN).is_err());
    assert!(other.exists());
    assert!(!root.join("new").exists());
}

#[test]
#[ignore = "Requires an installed HarmonyOS SDK with syscap_tool"]
fn pcid_round_trip_uses_the_sdk_and_preserves_other_devices() {
    let (dir, manager, root) = project();
    let settings = crate::toolchain::detect_toolchain_settings();
    let tool =
        crate::syscap_tool::sdk_tool(Path::new(settings.sdk_path.as_ref().unwrap()), None).unwrap();
    manager.save_toolchain_settings(&settings).unwrap();
    let json = dir.path().join("pcid.json");
    write(&json,br#"{"api_version":23,"system_type":"standard","manufacturer_id":123,"syscap":{"os":["SystemCapability.Ability.AbilityRuntime.Core"],"private":["SystemCapability.Demo.Feature"]}}"#);
    crate::syscap_tool::execute(&tool, "-P", "-e", &json, dir.path(), &RUN).unwrap();
    let path = root.join("entry/src/main/syscap.json");
    write(&path,br#"{"devices":{"general":["default"],"custom":[{"other":["SystemCapability.Demo.Other"]}]}}"#);
    let file = dir.path().join("pcid.sc");
    let request = ImportPcid {
        sources: vec![file.clone()],
        modules: vec!["entry".into()],
    };
    let plan = manager.review_transfer(&root, &request, &RUN).unwrap();
    manager.apply_transfer(&root, &plan, &[], &RUN).unwrap();
    let next: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(next["devices"]["general"][0], "default");
    assert_eq!(
        next["devices"]["custom"][0]["other"][0],
        "SystemCapability.Demo.Other"
    );
    assert_eq!(
        next["devices"]["custom"][1]["pcid"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    write(&file, b"invalid");
    assert!(manager.review_transfer(&root, &request, &RUN).is_err());
}
