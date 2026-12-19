use super::*;
use open_deveco_core::{ModuleInfo, ModuleKind, ProductInfo, ProjectInfo, TextEdit};

fn fixture(root: &Path) -> (KitTarget, KitSnippet) {
    let dir = root.join("entry");
    let main = dir.join("src/main");
    let file = main.join("ets/pages/Index.ets");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, "@Component struct Index { build() { Column() {} } }").unwrap();
    fs::create_dir_all(main.join("resources/base/element")).unwrap();
    fs::write(
        main.join("resources/base/element/string.json"),
        r#"{"string":[{"name":"title","value":"Demo"}]}"#,
    )
    .unwrap();
    fs::write(
        main.join("module.json5"),
        "{module:{// retain\nname:'entry',mainElement:'Main',deviceTypes:['phone']}}",
    )
    .unwrap();
    let sdk = root.join("sdk/default/openharmony/ets/kits");
    fs::create_dir_all(&sdk).unwrap();
    fs::write(sdk.join("@kit.LocationKit.d.ts"),"import geoLocationManager from '@ohos.geoLocationManager';\nexport { geoLocationManager };").unwrap();
    let snippet = catalog(&root.join("sdk"), None)
        .unwrap()
        .groups
        .remove(0)
        .snippets
        .remove(0);
    let project = ProjectInfo {
        name: "Demo".into(),
        root: root.to_owned(),
        bundle_name: None,
        arkui_x: None,
        build_modes: vec![],
        products: vec![ProductInfo {
            name: "default".into(),
            compatible_sdk_version: Some("5.0.0(12)".into()),
            runtime_os: Some("HarmonyOS".into()),
            ..Default::default()
        }],
        modules: vec![ModuleInfo {
            name: "entry".into(),
            kind: ModuleKind::Entry,
            root: dir,
            targets: vec![],
            abilities: vec!["Main".into()],
            device_types: vec!["phone".into()],
        }],
    };
    (
        KitTarget {
            project,
            product: "default".into(),
            file,
            cursor: Default::default(),
            open: BTreeMap::new(),
            reason: "Find nearby stops".into(),
        },
        snippet,
    )
}

#[test]
fn location_adds_a_reason_and_permission_once_without_writing() {
    let temp = tempfile::tempdir().unwrap();
    let (mut target, snippet) = fixture(temp.path());
    let p = plan(&target, &snippet).unwrap();
    assert!(p.issues.is_empty());
    assert_eq!(p.edit.file_edits.len(), 2);
    for file in p.edit.file_edits {
        let next = TextEdit::apply_all(&p.originals[&file.file], &file.edits).unwrap();
        if file.file.ends_with("module.json5") {
            assert!(next.contains("ohos.permission.APPROXIMATELY_LOCATION"));
            assert!(next.contains("// retain"));
            assert!(next.contains("$string:kit_approximately_location_reason"));
        } else {
            assert!(next.contains("Find nearby stops"));
            serde_json::from_str::<serde_json::Value>(&next).unwrap();
        }
        assert_eq!(
            fs::read_to_string(&file.file).unwrap(),
            p.originals[&file.file]
        );
        target.open.insert(file.file, next);
    }
    assert!(plan(&target, &snippet).unwrap().edit.is_empty());
}

#[test]
fn unsupported_models_api_levels_and_device_types_have_reasons() {
    use KitApplicability::*;
    let temp = tempfile::tempdir().unwrap();
    let (mut target, snippet) = fixture(temp.path());
    let main = temp.path().join("entry/src/main");
    target.project.products[0].compatible_sdk_version = Some("11".into());
    target.project.products[0].runtime_os = Some("OpenHarmony".into());
    fs::write(main.join("module.json5"), "{module:{deviceTypes:['tv']}}").unwrap();
    fs::write(
        main.join("syscap.json"),
        "{production:{removedSysCaps:['SystemCapability.Location.Location.Core']}}",
    )
    .unwrap();
    let p = plan(&target, &snippet).unwrap();
    assert!(
        p.edit.is_empty() && p.issues.contains(&Api(12, None)) && p.issues.contains(&OpenHarmony)
    );
    assert!(p.issues.iter().any(|i| matches!(i, Device(_))));
    assert!(p.issues.contains(&Capability(snippet.syscap.clone())));
    fs::remove_file(main.join("module.json5")).unwrap();
    assert!(plan(&target, &snippet).unwrap().issues.contains(&FaModel));
}

#[test]
fn detects_form_profiles_and_atomic_service_descriptors() {
    use KitApplicability::*;
    let temp = tempfile::tempdir().unwrap();
    let (target, snippet) = fixture(temp.path());
    let main = temp.path().join("entry/src/main");
    fs::create_dir_all(main.join("resources/base/profile")).unwrap();
    fs::create_dir_all(temp.path().join("AppScope")).unwrap();
    fs::write(
        temp.path().join("AppScope/app.json5"),
        "{app:{bundleType:'atomicService'}}",
    )
    .unwrap();
    fs::write(main.join("module.json5"),"{module:{extensionAbilities:[{type:'form',metadata:[{name:'ohos.extension.form',resource:'$profile:cards'}]}]}}").unwrap();
    fs::write(
        main.join("resources/base/profile/cards.json"),
        r#"{"forms":[{"src":"./ets/pages/Index.ets"}]}"#,
    )
    .unwrap();
    let p = plan(&target, &snippet).unwrap();
    assert!(p.issues.contains(&Widget));
    assert!(p.issues.contains(&Atomic));
    assert!(p.edit.is_empty());
}

#[test]
fn hms_and_partner_sdks_must_come_from_the_selected_catalogs() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fixture(root);
    let sdk = root.join("sdk");
    let hms = sdk.join("default/hms/ets/kits");
    fs::create_dir_all(&hms).unwrap();
    fs::write(hms.join("@kit.PartnerKit.d.ts"), "export { Network };").unwrap();
    let index = root.join("vendors.toml");
    fs::write(
        &index,
        r#"[[partners]]
name="Map"
package="@vendor/map"
publisher="Vendor"
version="1.0.1"
description="Map display"
category="Navigation"
guide="Initialize the SDK after configuring it."
registry="https://registry.example.org/ohpm"
"#,
    )
    .unwrap();
    let full = catalog(&sdk, Some(&index)).unwrap();
    assert!(
        full.groups
            .iter()
            .any(|item| item.hms && item.name == "PartnerKit")
    );
    assert_eq!(full.partners[0].package, "@vendor/map");
    assert!(
        !catalog(&sdk.join("default/openharmony"), None)
            .unwrap()
            .groups
            .iter()
            .any(|item| item.hms)
    );
}

#[test]
fn registry_confirmation_preserves_credentials_order_comments_and_newlines() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let rc = root.join(".ohpmrc");
    let url = "https://registry.example.org/ohpm/";
    let old = "# local\r\nregistry = https://first.example.org  # pinned\r\nscope:key=preserve\r\n";
    fs::write(&rc, old).unwrap();
    assert!(!repository(root, url, false).unwrap());
    assert_eq!(fs::read_to_string(&rc).unwrap(), old);
    assert!(repository(root, url, true).unwrap());
    assert!(repository(root, url, false).unwrap());
    assert!(repository(root, url.trim_end_matches('/'), true).unwrap());
    assert_eq!(
        fs::read_to_string(&rc).unwrap(),
        old.replace("  # pinned", ",https://registry.example.org/ohpm  # pinned")
    );
    assert!(repository(root, "https://user:secret@example.org", true).is_err());
    assert!(repository(root, "https://example.org/\nx=y", true).is_err());
}
