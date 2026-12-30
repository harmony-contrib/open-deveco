use super::*;

use serde_json::json;

#[test]
fn release_hvigor_resolves_commands_and_keeps_the_selected_entry_point() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("Studio Tools");
    let bin = home.join("tools/hvigor/bin");
    fs::create_dir_all(&bin).unwrap();
    let entry = bin.join(if cfg!(windows) {
        "hvigorw.cmd"
    } else {
        "hvigorw"
    });
    #[cfg(unix)]
    {
        let dispatcher = bin.join("dispatcher");
        fs::write(&dispatcher, b"").unwrap();
        std::os::unix::fs::symlink(dispatcher, &entry).unwrap();
    }
    #[cfg(not(unix))]
    fs::write(&entry, b"").unwrap();
    let mut tools = ToolchainSettings {
        sdk_path: Some(home.join("sdk").display().to_string()),
        hvigorw_path: Some("hvigorw".into()),
        ..Default::default()
    };
    assert_eq!(hvigor(&tools).unwrap(), entry);
    tools.hvigorw_path = Some(format!("\"{}\"", entry.display()));
    assert_eq!(hvigor(&tools).unwrap(), entry);
    tools.hvigorw_path = Some(bin.join("missing").display().to_string());
    assert!(hvigor(&tools).is_err());
}

#[test]
fn only_builds_release_and_rejects_extra_cli_arguments() {
    for bad in [
        "",
        "--debug",
        "..",
        "../other",
        "default@debug",
        "demo -p debug=true",
        "a&b",
    ] {
        assert!(identifier(bad).is_err())
    }
    assert!(identifier("app-store.01").is_ok());
    let plan = ReleasePlan {
        product: "trial".into(),
        build_mode: "release".into(),
        modules: vec![module(ModuleKind::Entry, "entry")],
    };
    let args = arguments(&plan, &MemorySettings::default())
        .unwrap()
        .remove(0);
    assert!(args.ends_with(&[
        "--no-incremental".into(),
        "--no-daemon".into(),
        "assembleApp".into()
    ]));
    assert!(args.contains(&"buildMode=release".into()));
    assert!(args.contains(&"product=trial".into()));
}

#[test]
fn does_not_copy_secrets_outputs_or_modify_the_source_profile() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("demo");
    fs::create_dir_all(root.join("entry/build")).unwrap();
    let raw = "{app:{products:[{name:'full',signingConfig:'dist'}],signingConfigs:[{name:'dist',material:{keyPassword:'secret',storeFile:'entry/store.bin'}}]}}";
    fs::write(root.join("build-profile.json5"), raw).unwrap();
    fs::write(root.join("entry/build/sourceMaps.map"), "old").unwrap();
    fs::write(root.join("entry/sign.p12"), "secret").unwrap();
    fs::write(root.join("entry/store.bin"), "secret").unwrap();
    let stage = temp.path().join("staged");
    staging::project(&BuildRunner::new(), &root, &stage).unwrap();
    let doc = fs::read_to_string(stage.join("build-profile.json5")).unwrap();
    assert!(!doc.contains("secret") && !doc.contains("signingConfig"));
    assert!(!stage.join("entry/sign.p12").exists());
    assert!(!stage.join("entry/store.bin").exists());
    assert!(!stage.join("entry/build").exists());
    assert_eq!(
        fs::read_to_string(root.join("build-profile.json5")).unwrap(),
        raw
    );
}

#[test]
fn refuses_a_debug_profile_before_starting_hvigor() {
    let base = tempfile::tempdir().unwrap();
    let mut runner = BuildRunner::new();
    runner.signing_dir = Some(base.path().join("signing"));
    let cfg = runner.generate_debug("dev", "org.example.demo").unwrap();
    assert!(release_profile(&cfg, "org.example.demo").is_err());
}

#[test]
fn maps_must_belong_to_the_selected_product_target_and_variant() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let src = root.join("entry");
    let module = ReleaseModule {
        name: "app".into(),
        kind: ModuleKind::Entry,
        obfuscated: true,
        directory: src.clone(),
        target: "mobile".into(),
    };
    let cache = src.join("build/store/cache/mobile/mobile@CompileArkTS/esmodule/release");
    fs::create_dir_all(cache.join("obfuscation")).unwrap();
    fs::write(cache.join("sourceMaps.map"), json!({"index":1}).to_string()).unwrap();
    fs::write(
        cache.join("obfuscation/nameCache.json"),
        json!({"feature":2}).to_string(),
    )
    .unwrap();
    let archive = tempfile::tempdir().unwrap();
    staging::maps(&src, archive.path(), "store", "release", &module).unwrap();
    assert!(archive.path().join("app/sourceMaps.map").exists());
    assert!(archive.path().join("app/nameCache.json").exists());
    let other = tempfile::tempdir().unwrap();
    assert!(staging::maps(&src, other.path(), "other", "release", &module).is_err());
}

#[cfg(unix)]
#[test]
fn refuses_symlinks_outside_the_project_or_into_another_output() {
    let base = tempfile::tempdir().unwrap();
    let root = base.path().join("app");
    fs::create_dir(&root).unwrap();
    let other = base.path().join("other");
    fs::create_dir(&other).unwrap();
    fs::write(root.join("build-profile.json5"), "{app:{products:[]}}").unwrap();
    std::os::unix::fs::symlink(&other, root.join("src")).unwrap();
    assert!(staging::project(&BuildRunner::new(), &root, &base.path().join("staged")).is_err());
    std::os::unix::fs::symlink(&other, root.join("build")).unwrap();
    assert!(staging::archive_root(&root).is_err());
    assert!(!other.join("releases").exists());
}

fn module(kind: ModuleKind, name: &str) -> ReleaseModule {
    ReleaseModule {
        name: name.to_owned(),
        kind,
        directory: PathBuf::from(name),
        target: "mobile".into(),
        obfuscated: false,
    }
}

#[test]
fn library_only_projects_build_the_selected_mode_without_an_app() {
    let mut plan = ReleasePlan {
        product: "store".into(),
        build_mode: "production".into(),
        modules: vec![
            module(ModuleKind::Har, "ui"),
            module(ModuleKind::Hsp, "shared"),
        ],
    };
    let tasks = arguments(&plan, &MemorySettings::default()).unwrap();
    assert_eq!(tasks.len(), 2);
    assert_eq!(tasks[0].last().unwrap(), "assembleHar");
    assert_eq!(tasks[1].last().unwrap(), "assembleHsp");
    assert!(tasks[0].contains(&"module=ui@mobile".to_string()));
    assert!(tasks[1].contains(&"buildMode=production".to_string()));
    plan.modules.push(module(ModuleKind::Entry, "entry"));
    let tasks = arguments(&plan, &MemorySettings::default()).unwrap();
    assert_eq!(tasks.len(), 2);
    assert_eq!(tasks[0].last().unwrap(), "assembleApp");
    assert_eq!(tasks[1].last().unwrap(), "assembleHar");
    for mode in ["debug", "--release", "x -p debug=true"] {
        plan.build_mode = mode.into();
        assert!(arguments(&plan, &MemorySettings::default()).is_err());
    }
}

#[test]
fn plain_release_archives_only_existing_well_formed_maps() {
    let src = tempfile::tempdir().unwrap();
    let dest = tempfile::tempdir().unwrap();
    let pkg = module(ModuleKind::Har, "m");
    let collect = || staging::maps(src.path(), dest.path(), "demo", "production", &pkg);
    assert!(collect().unwrap().is_empty());
    let dir = src
        .path()
        .join("build/demo/cache/mobile/mobile@CompileArkTS/esmodule/production");
    fs::create_dir_all(dir.join("obfuscation")).unwrap();
    fs::write(dir.join("obfuscation/nameCache.json"), "{}").unwrap();
    fs::write(dir.join("sourceMaps.map"), "bad").unwrap();
    assert!(collect().is_err());
    fs::write(dir.join("sourceMaps.map"), r#"{"file":1}"#).unwrap();
    assert_eq!(collect().unwrap(), ["sourceMaps.map"]);
    assert!(!dest.path().join("m/nameCache.json").exists());
}

#[cfg(unix)]
#[test]
fn linked_dependencies_are_copied_privately_and_aliases_cannot_expose_keys() {
    use std::os::unix::fs::symlink;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("project");
    let stage = temp.path().join("work");
    let dep = temp.path().join("cache/lib");
    fs::create_dir_all(root.join("oh_modules")).unwrap();
    fs::create_dir_all(dep.join("bin")).unwrap();
    fs::write(root.join("build-profile.json5"), "{app:{products:[]}}").unwrap();
    fs::write(dep.join("oh-package.json5"), "{}").unwrap();
    fs::write(dep.join("bin/lib"), "original").unwrap();
    let shared = temp.path().join("cache/node_modules");
    fs::create_dir_all(shared.join(".bin")).unwrap();
    fs::write(shared.join(".npmrc"), "test").unwrap();
    symlink(&shared, root.join("node_modules")).unwrap();
    symlink(dep.join("bin/lib"), shared.join(".bin/tool")).unwrap();
    symlink("lib", dep.join("bin/alias")).unwrap();
    symlink(&dep, root.join("oh_modules/lib")).unwrap();
    staging::project(&BuildRunner::new(), &root, &stage).unwrap();
    assert!(!stage.join("node_modules/.npmrc").exists());
    assert_eq!(
        fs::read(stage.join("node_modules/.bin/tool")).unwrap(),
        b"original"
    );
    let alias = stage.join("oh_modules/lib/bin/alias");
    fs::write(&alias, "updated").unwrap();
    assert_eq!(fs::read_to_string(dep.join("bin/lib")).unwrap(), "original");
    assert_eq!(
        fs::read_to_string(stage.join("oh_modules/lib/bin/lib")).unwrap(),
        "updated"
    );
    fs::write(dep.join("secret.key"), "test").unwrap();
    symlink("secret.key", dep.join("alias")).unwrap();
    assert!(staging::project(&BuildRunner::new(), &root, &temp.path().join("other")).is_err());
}

#[test]
fn archived_release_symbols_copy_unstripped_native_libraries() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("project");
    let module_dir = root.join("entry");
    fs::create_dir_all(&module_dir).unwrap();
    let staged = temp.path().join("staged");
    let libs = staged.join("entry/build/store/intermediates/libs/mobile/arm64-v8a");
    fs::create_dir_all(&libs).unwrap();
    fs::write(libs.join("libentry.so"), "unstripped").unwrap();
    let cxx = staged.join("entry/build/store/intermediates/.cxx/mobile/obj/arm64-v8a");
    fs::create_dir_all(&cxx).unwrap();
    fs::write(cxx.join("libnative.so.debug"), "symbols").unwrap();
    let stripped =
        staged.join("entry/build/store/intermediates/stripped_native_libs/mobile/arm64-v8a");
    fs::create_dir_all(&stripped).unwrap();
    fs::write(stripped.join("libstripped.so"), "stripped").unwrap();
    let dest = temp.path().join("archive/default");
    fs::create_dir_all(&dest).unwrap();
    let module = ReleaseModule {
        name: "entry".into(),
        kind: ModuleKind::Entry,
        obfuscated: false,
        directory: module_dir.clone(),
        target: "mobile".into(),
    };
    let plan = ReleasePlan {
        product: "store".into(),
        build_mode: "release".into(),
        modules: vec![module.clone()],
    };
    assert!(staging::symbols(&staged, &root, &dest, &plan, &module).unwrap());
    assert_eq!(
        fs::read(dest.join("symbols/entry/libentry.so")).unwrap(),
        b"unstripped"
    );
    assert!(dest.join("symbols/entry/libnative.so.debug").is_file());
    assert!(!dest.join("symbols/entry/libstripped.so").exists());
}
