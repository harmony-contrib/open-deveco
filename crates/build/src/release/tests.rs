use super::*;
use open_deveco_core::ReleaseModule;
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
    let args = arguments("trial");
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
    staging::maps(&src, archive.path(), "store", &module).unwrap();
    assert!(archive.path().join("app/sourceMaps.map").exists());
    assert!(archive.path().join("app/nameCache.json").exists());
    let other = tempfile::tempdir().unwrap();
    assert!(staging::maps(&src, other.path(), "other", &module).is_err());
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
