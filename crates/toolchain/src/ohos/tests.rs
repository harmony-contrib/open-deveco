use super::*;
use open_deveco_core::{LanguageBuildReport, LanguageBuildRequest};
use serde_json::json;

#[test]
fn declared_sibling_host_uses_selected_mode_target_and_deduplicates_filters() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path();
    let rust = ws.join("native");
    fs::create_dir_all(&rust).unwrap();
    let entry = ws.join("client");
    fs::create_dir_all(entry.join("src/main")).unwrap();
    fs::write(
        ws.join("build-profile.json5"),
        "{modules:[{srcPath:'./client'},{srcPath:'feature'}]}",
    )
    .unwrap();
    fs::write(ws.join("oh-package.json5"), "{name:'root'}").unwrap();
    fs::create_dir_all(ws.join("feature")).unwrap();
    fs::write(ws.join("feature/oh-package.json5"), "{}").unwrap();
    fs::write(entry.join("oh-package.json5"), "{}").unwrap();
    fs::write(
        entry.join("src/main/module.json5"),
        "{module:{type:'entry'}}",
    )
    .unwrap();
    fs::write(entry.join("build-profile.json5"),r#"{
      buildOption:{externalNativeOptions:{abiFilters:['arm64-v8a']}},
      buildOptionSet:[{name:'release',externalNativeOptions:{abiFilters:['arm64-v8a','x86_64','arm64']}}],
      targets:[{name:'sim',buildOption:{externalNativeOptions:{abiFilters:['x86_64']}}}]
    }"#).unwrap();
    let mut settings = ToolchainSettings {
        native_workspace: Some(ws.into()),
        ..Default::default()
    };
    let profile = Profile::load(&rust, &settings).unwrap();
    assert_eq!(profile.host, Some(entry.clone()));
    assert_eq!(profile.targets, [Abi::Arm64]);
    settings.native_profile = Some(("release".into(), "default".into()));
    assert_eq!(
        Profile::load(&rust, &settings).unwrap().targets,
        [Abi::Arm64, Abi::X86_64]
    );
    settings.native_profile = Some(("release".into(), "sim".into()));
    assert_eq!(
        Profile::load(&rust, &settings).unwrap().targets,
        [Abi::X86_64]
    );
    fs::remove_file(entry.join("src/main/module.json5")).unwrap();
    let ambiguous = Profile::load(&rust, &settings).unwrap();
    assert!(Bindings::prepare(&rust, &ambiguous, "example", Producer::Rust).is_err());
    assert!(!entry.join("types").exists() && !ws.join("types").exists());
    fs::write(
        ws.join("build-profile.json5"),
        "{modules:[{srcPath:'../foreign'}]}",
    )
    .unwrap();
    assert!(Profile::load(&rust, &settings).is_err());
    assert!(Profile::load(&ws.join("../outside"), &settings).is_err());
}

#[test]
fn filters_refuse_unrecognized_or_parameter_like_targets() {
    for values in [
        json!([]),
        json!(["arm64", "../wrong"]),
        json!(["--source"]),
        json!([3]),
        json!("x86_64"),
    ] {
        let json = json!({"buildOption":{"externalNativeOptions":{"abiFilters":values}}});
        assert!(filters(&json, "debug", "default").is_err());
    }
}

#[test]
fn publication_requires_every_requested_elf_and_an_unchanged_host() {
    let temp = tempfile::tempdir().unwrap();
    let host = temp.path();
    let root = host.join("native");
    let dist = root.join("dist");
    fs::create_dir_all(&dist).unwrap();
    let cfg = host.join("oh-package.json5");
    let original = "{ // preserve\nname:'host' }";
    fs::write(&cfg, original).unwrap();
    fs::write(
        host.join("build-profile.json5"),
        "{buildOption:{externalNativeOptions:{abiFilters:['arm64-v8a','x86_64']}}}",
    )
    .unwrap();
    let settings = ToolchainSettings::default();
    let profile = Profile::load(&root, &settings).unwrap();
    let cancel = std::sync::atomic::AtomicBool::default();
    let job = LanguageBuildRequest {
        root: &root,
        toolchain: &settings,
        cancel: &cancel,
        output: &mut |_| {},
    };
    let prepare = || {
        Bindings::prepare(&root, &profile, "demo", Producer::Rust)
            .unwrap()
            .unwrap()
    };
    let types = dist.join("index.d.ts");
    fs::write(&types, "export function add(a:number,b:number):number;").unwrap();
    let arm = dist.join("libdemo.so");
    fs::write(&arm, [0; 20]).unwrap();
    let mut report = LanguageBuildReport {
        success: true,
        artifacts: vec![types, arm.clone()],
        ..Default::default()
    };
    assert!(prepare().publish(&job, &mut report).is_err());
    let mut elf = [0; 20];
    elf[..6].copy_from_slice(b"\x7fELF\x02\x01");
    elf[16] = 3;
    elf[18] = 183;
    fs::write(&arm, elf).unwrap();
    assert!(prepare().publish(&job, &mut report).is_err());
    let sim = dist.join("x86_64/libdemo.so");
    fs::create_dir_all(sim.parent().unwrap()).unwrap();
    elf[18] = 62;
    fs::write(&sim, elf).unwrap();
    report.artifacts.push(sim);
    let plan = prepare();
    fs::write(&cfg, "{user:'edit'}").unwrap();
    assert!(plan.publish(&job, &mut report).is_err());
    assert_eq!(fs::read_to_string(&cfg).unwrap(), "{user:'edit'}");
    fs::write(&cfg, original).unwrap();
    cancel.store(true, std::sync::atomic::Ordering::Release);
    assert!(prepare().publish(&job, &mut report).is_err());
    cancel.store(false, std::sync::atomic::Ordering::Release);
    assert!(!host.join("libs").exists());
    assert!(!host.join("types").exists());
    let user = host.join("types/libdemo/index.d.ts");
    fs::create_dir_all(user.parent().unwrap()).unwrap();
    fs::write(&user, "user owned").unwrap();
    assert!(Bindings::prepare(&root, &profile, "demo", Producer::Rust).is_err());
    assert_eq!(fs::read_to_string(&user).unwrap(), "user owned");
}

#[cfg(unix)]
#[test]
fn symlinked_paths_do_not_escape_the_host() {
    use std::os::unix::fs::symlink;
    let temp = tempfile::tempdir().unwrap();
    let ws = temp.path().join("project");
    let outside = temp.path().join("other");
    let root = ws.join("native");
    fs::create_dir_all(&root).unwrap();
    fs::create_dir_all(&outside).unwrap();
    fs::write(ws.join("oh-package.json5"), "{}").unwrap();
    let settings = ToolchainSettings {
        native_workspace: Some(ws.clone()),
        ..Default::default()
    };
    let profile = Profile::load(&root, &settings).unwrap();
    symlink(&outside, ws.join("types")).unwrap();
    symlink(&outside, root.join("dist")).unwrap();
    assert!(Bindings::prepare(&root, &profile, "demo", Producer::Rust).is_err());
    assert!(check_paths(&root, &settings, &["dist"]).is_err());
    assert!(Profile::load(&ws.join("types/package"), &settings).is_err());
    assert_eq!(outside.read_dir().unwrap().count(), 0);
}
