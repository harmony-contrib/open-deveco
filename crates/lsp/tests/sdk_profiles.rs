use open_deveco_core::{LspService, TextEdit, TextPosition, TextRange, ToolchainSettings};
use open_deveco_lsp::LspManager;
use std::{fs, path::Path};

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn manager(root: &Path, sdk: &Path) -> LspManager {
    let lsp = LspManager::new();
    lsp.configure_workspace(
        root,
        &ToolchainSettings {
            sdk_path: Some(sdk.display().to_string()),
            ..Default::default()
        },
    );
    lsp
}

#[test]
fn sdk_version_switch_and_indirect_bindings_drive_diagnostics_and_completion() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let sdk = root.join("sdk");
    let main = root.join("entry/src/main");
    write(
        &main.join("module.json5"),
        "{module:{pages:'$profile:routes',metadata:[{name:'ohos.extension.form',resource:'$profile:cards'}],abilities:[{startWindow:'$profile:launch'}]}}",
    );
    let lsp = manager(root, &sdk);
    for (api, name) in [(18, "first"), (26, "second")] {
        write(
            &root.join("build-profile.json5"),
            &format!("{{app:{{products:[{{name:'default',compileSdkVersion:'7.0.0({api})'}}]}}}}"),
        );
        for (dir, schema, file) in [
            (
                "openharmony",
                "modulecheck/pages",
                "resources/base/profile/routes.json",
            ),
            (
                "openharmony",
                "modulecheck/forms",
                "resources/base/profile/cards.json",
            ),
            (
                "openharmony",
                "modulecheck/startWindow",
                "resources/base/profile/launch.json",
            ),
            ("openharmony", "modulecheck/module", "module.json5"),
            ("openharmony", "modulecheck/app", "app.json5"),
            (
                "openharmony",
                "configcheck/configSchema_rich",
                "config.json",
            ),
            ("openharmony", "syscapcheck/sysCapSchema", "syscap.json"),
            (
                "hms",
                "modulecheck/backup_config",
                "resources/base/profile/backup_config.json",
            ),
            ("hms", "paccheck/pacSchema", "pac.json"),
        ] {
            write(
                &sdk.join(format!("default/{dir}/{api}/toolchains/{schema}.json")),
                &format!(
                    r#"{{"type":"object","required":["{name}"],"properties":{{"{name}":{{"type":"string"}}}}}}"#
                ),
            );
            let path = main.join(file);
            let rows = lsp.lint_document(&path, "{}").unwrap();
            assert!(
                rows.iter().any(|d| d.message.contains(name)),
                "{path:?} {rows:?}"
            );
            let keys = lsp
                .complete(&path, "{ \"\" }", TextPosition { line: 0, column: 3 })
                .unwrap();
            assert!(keys.iter().any(|k| k.label == name), "{file} {keys:?}");
        }
    }
}

#[test]
fn permission_fix_preserves_comments_and_user_choices_and_acl_is_product_specific() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let file = root.join("entry/src/main/module.json5");
    let text = "{module:{mainElement:'Scan',requestPermissions:[\n{name:'ohos.permission.CAMERA', /* preserve */ usedScene:{when:'always'}},\n{name:'ohos.permission.SECURE'},\n{name:'ohos.permission.MICROPHONE',reason:'$string:voice'}]}}";
    write(&file, text);
    write(
        &root.join("sdk/26/toolchains/lib/PermissionDefinitions.json"),
        r#"{"definePermissions":[{"name":"ohos.permission.SECURE","availableLevel":"system_basic","deprecated":"26"}]}"#,
    );
    write(
        &root.join("build-profile.json5"),
        "{app:{products:[{compileSdkVersion:26,signingConfig:'test'}],signingConfigs:[{name:'test',material:{profile:'local.json'}}]}}",
    );
    let lsp = manager(root, &root.join("sdk"));
    let rows = lsp.lint_document(&file, text).unwrap();
    for (code, line) in [
        ("ohos-permission-reason", 2),
        ("ohos-permission-acl", 3),
        ("ohos-permission-deprecated", 3),
        ("ohos-permission-scene", 4),
    ] {
        assert!(
            rows.iter()
                .any(|d| d.code.as_deref() == Some(code) && d.line == line),
            "{rows:?}"
        );
    }
    let at = TextPosition {
        line: 1,
        column: 14,
    };
    let actions = lsp
        .code_actions(&file, text, TextRange { start: at, end: at })
        .unwrap();
    assert_eq!(actions.len(), 1);
    let fixed =
        TextEdit::apply_all(text, &actions[0].edit.as_ref().unwrap().file_edits[0].edits).unwrap();
    assert!(
        fixed.contains("/* preserve */")
            && fixed.contains("$string:permission_camera_reason")
            && fixed.contains("'always'"),
        "{fixed}"
    );
    let all = TextEdit::apply_all(text, &lsp.fix_document(&file, text).unwrap()).unwrap();
    assert!(all.contains("$string:voice"));
    assert!(lsp.fix_document(&file, &all).unwrap().is_empty());
    write(
        &root.join("local.json"),
        r#"{"acls":{"allowed-acls":["ohos.permission.SECURE"]}}"#,
    );
    assert!(
        !lsp.lint_document(&file, &all)
            .unwrap()
            .iter()
            .any(|d| d.code.as_deref() == Some("ohos-permission-acl"))
    );
}

#[test]
fn workspace_includes_stage_paths_atomic_service_and_package_checks() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let main = root.join("entry/src/main");
    write(
        &root.join("AppScope/app.json5"),
        "{app:{bundleType:'atomicService'}}",
    );
    write(
        &root.join("build-profile.json5"),
        "{app:{products:[{compileSdkVersion:18,compatibleSdkVersion:19}]}}",
    );
    write(
        &root.join("oh-package.json5"),
        "{dependencies:{'@team/foo':'file:missing',bar:'@module:unknown',lib:'file:lib'}}",
    );
    write(
        &root.join("lib/oh-package.json5"),
        "{compatibleSdkVersion:20}",
    );
    write(
        &main.join("module.json5"),
        "{module:{name:'entry',pages:'$profile:custom',extensionAbilities:[{type:'service',srcEntry:'./ets/Missing.ets'}]}}",
    );
    write(
        &main.join("resources/base/profile/custom.json"),
        "{src:['pages/Home','pages/Missing']}",
    );
    write(&main.join("ets/pages/Home.ets"), "");
    let lsp = manager(root, &root.join("sdk"));
    let rows = lsp.lint_workspace(root).unwrap();
    for (code, n) in [
        ("ohos-sdk-version", 1),
        ("ohos-dependency-missing", 2),
        ("ohos-dependency-sdk", 1),
        ("ohos-atomic-installation", 1),
        ("ohos-atomic-extension", 1),
        ("ohos-page-not-found", 1),
        ("ohos-src-entry-missing", 1),
    ] {
        assert_eq!(
            rows.iter()
                .filter(|d| d.code.as_deref() == Some(code))
                .count(),
            n,
            "{code} {rows:?}"
        );
    }
}

#[test]
fn project_diagnostics_follow_unsaved_manifest_until_close() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let file = root.join("entry/src/main/module.json5");
    write(
        &file,
        "{module:{name:'entry',type:'entry',requestPermissions:[{name:'ohos.permission.CAMERA'}]}}",
    );
    let lsp = manager(root, &root.join("sdk"));
    let reports_camera = || {
        lsp.lint_workspace(root)
            .unwrap()
            .iter()
            .any(|d| d.code.as_deref() == Some("ohos-permission-reason"))
    };
    assert!(reports_camera());
    lsp.open_document(
        &file,
        open_deveco_core::LanguageId::Json5,
        "{module:{name:'entry',type:'entry'}}",
    )
    .unwrap();
    assert!(!reports_camera());
    lsp.close_document(&file).unwrap();
    assert!(reports_camera());
}

#[test]
fn harmony_product_uses_platform_extensions_without_changing_openharmony() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path();
    let oh = root.join("sdk/default/openharmony");
    for (dir, key) in [("openharmony", "openOnly"), ("hms", "harmonyOnly")] {
        write(
            &root.join(format!(
                "sdk/default/{dir}/toolchains/modulecheck/module.json"
            )),
            &format!(r#"{{"required":["{key}"]}}"#),
        );
    }
    let lsp = manager(root, &oh);
    for (platform, expected) in [("HarmonyOS", "harmonyOnly"), ("OpenHarmony", "openOnly")] {
        write(
            &root.join("build-profile.json5"),
            &format!("{{app:{{products:[{{runtimeOS:'{platform}'}}]}}}}"),
        );
        let rows = lsp
            .lint_document(&root.join("entry/src/main/module.json5"), "{}")
            .unwrap();
        assert!(
            rows.iter().any(|d| d.message.contains(expected)),
            "{rows:?}"
        );
    }
}

#[test]
fn build_profile_api_validation_handles_unified_versions_and_json_integers() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let lsp = manager(root, &root.join("sdk"));
    let file = root.join("build-profile.json5");
    for (compile, compatible, expected) in [
        (
            "'6.1.0(23)'",
            "'6.1.1(24)'",
            Some("Compatible API 24 exceeds compile API 23."),
        ),
        (
            "'6.1.1(24)'",
            "'26.0.0'",
            Some("Compatible API 26 exceeds compile API 24."),
        ),
        (
            "'26.0.0'",
            "'27.0.0'",
            Some("Compatible API 27 exceeds compile API 26."),
        ),
        ("'26.0.0'", "'6.1.1(24)'", None),
        ("'26.0.0'", "'26.0.0'", None),
        (
            "23",
            "24",
            Some("Compatible API 24 exceeds compile API 23."),
        ),
        (
            "26",
            "27",
            Some("Compatible API 27 exceeds compile API 26."),
        ),
        ("26", "24", None),
    ] {
        let text = format!(
            "{{\n  app: {{\n    products: [\n      {{\n        name: 'default',\n        compileSdkVersion: {compile},\n        compatibleSdkVersion: {compatible}\n      }}\n    ]\n  }}\n}}"
        );
        let rows: Vec<_> = lsp
            .lint_document(&file, &text)
            .unwrap()
            .into_iter()
            .filter(|d| d.code.as_deref() == Some("ohos-sdk-version"))
            .collect();
        assert_eq!(
            rows.len(),
            usize::from(expected.is_some()),
            "{compile}/{compatible}: {rows:?}"
        );
        if let Some(message) = expected {
            assert_eq!(rows[0].line, 7, "{compile}/{compatible}");
            assert_eq!(rows[0].message, message, "{compile}/{compatible}");
        }
    }
}

#[test]
fn build_profile_api_validation_marks_the_originating_field() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let lsp = manager(root, &root.join("sdk"));
    let file = root.join("build-profile.json5");
    let text = "\
{
  app: {
    compileSdkVersion: '6.1.1(24)',
    compatibleSdkVersion: '26.0.0',
    products: [
      { name: 'default' },
      { name: 'inherited' },
      { name: 'override', compileSdkVersion: '26.0.0' },
      { name: 'legacy', compatibleSdkVersion: '6.1.1(24)' },
      { name: 'bad', compatibleSdkVersion: '27.0.0' }
    ]
  }
}";
    let rows: Vec<_> = lsp
        .lint_document(&file, text)
        .unwrap()
        .into_iter()
        .filter(|d| d.code.as_deref() == Some("ohos-sdk-version"))
        .collect();
    assert_eq!(rows.len(), 2, "{rows:?}");
    let app: Vec<_> = rows.iter().filter(|d| d.line == 4).collect();
    assert_eq!(app.len(), 1, "{rows:?}");
    assert_eq!(app[0].message, "Compatible API 26 exceeds compile API 24.");
    let product: Vec<_> = rows.iter().filter(|d| d.line == 10).collect();
    assert_eq!(product.len(), 1, "{rows:?}");
    assert_eq!(
        product[0].message,
        "Compatible API 27 exceeds compile API 24."
    );
}
