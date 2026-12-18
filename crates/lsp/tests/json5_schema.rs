use std::path::Path;

use open_deveco_core::{DiagnosticSeverity, LanguageId, LspService, ResourceEntry, TextPosition};
use open_deveco_lsp::LspManager;

fn pos(line: u32, col: u32) -> TextPosition {
    TextPosition { line, column: col }
}

#[test]
fn app_and_module_schemas_report_errors_at_precise_lines() {
    let lsp = LspManager::new();
    let app = "{\n  app: {\n    bundleName: 'com.example.app',\n    versionCode: 'oops',\n    versionName: '1.0.0',\n    unknownField: true,\n  },\n}";
    let diags = lsp
        .lint_document(Path::new("AppScope/app.json5"), app)
        .unwrap();
    let type_diag = diags
        .iter()
        .find(|d| d.message.contains("type") && d.message.contains("integer"))
        .expect("versionCode type error");
    assert_eq!(type_diag.line, 4, "{diags:?}");
    assert_eq!(type_diag.severity, DiagnosticSeverity::Error);
    let unknown = diags
        .iter()
        .find(|d| d.message.contains("unknownField"))
        .expect("unknown field error");
    assert_eq!(unknown.line, 6, "{diags:?}");

    let module = "{\n  module: {\n    name: 'entry',\n    type: 'invalid',\n    deviceTypes: ['phone', 'badDevice'],\n  },\n}";
    let diags = lsp
        .lint_document(Path::new("entry/src/main/module.json5"), module)
        .unwrap();
    let type_error = diags
        .iter()
        .find(|d| d.code.as_deref() == Some("ohos-module-type"))
        .expect("module type error");
    assert_eq!(type_error.line, 4, "{diags:?}");
    let device_error = diags
        .iter()
        .find(|d| d.code.as_deref() == Some("ohos-module-schema"))
        .expect("device enum error");
    assert_eq!(device_error.line, 5, "{diags:?}");
    assert_eq!(device_error.column, 28, "{diags:?}");
}

#[test]
fn all_builtin_schema_kinds_accept_valid_and_reject_invalid_payloads() {
    let lsp = LspManager::new();
    let cases: Vec<(&str, &str, &str, bool)> = vec![
        (
            "AppScope/app.json5",
            r#"{"app":{"bundleName":"com.a.b","versionCode":1,"versionName":"1.0.0"}}"#,
            r#"{"app":{"bundleName":"bad","versionCode":"x","versionName":"1"}}"#,
            true,
        ),
        (
            "entry/src/main/module.json5",
            r#"{"module":{"name":"entry","type":"entry","deviceTypes":["phone"]}}"#,
            r#"{"module":{"name":"entry","type":"bad"}}"#,
            true,
        ),
        (
            "build-profile.json5",
            r#"{"app":{"products":[{"name":"default","compatibleSdkVersion":"5.0.0(12)","runtimeOS":"HarmonyOS"}]},"modules":[]}"#,
            r#"{"app":{"products":[{"name":"default","runtimeOS":"BadOS"}]}}"#,
            true,
        ),
        (
            "entry/build-profile.json5",
            r#"{"apiType":"stageMode","buildOption":{},"targets":[{"name":"default"}]}"#,
            r#"{"apiType":"badMode","buildOption":{},"targets":[]}"#,
            true,
        ),
        (
            "oh-package.json5",
            r#"{"name":"demo","version":"1.0.0","dependencies":{}}"#,
            r#"{"name":123}"#,
            true,
        ),
        (
            "hvigor/hvigor-config.json5",
            r#"{"modelVersion":"5.0.0","dependencies":{}}"#,
            r#"{"modelVersion":42}"#,
            true,
        ),
        (
            "code-linter.json5",
            r#"{"files":["**/*.ets"],"rules":{}}"#,
            r#"{"files":"not-an-array"}"#,
            true,
        ),
        (
            "entry/src/main/resources/base/profile/main_pages.json",
            r#"{"src":["pages/Index"]}"#,
            r#"{"src":"pages/Index"}"#,
            true,
        ),
        (
            "entry/src/main/resources/base/profile/form_config.json",
            r#"{"forms":[{"name":"widget","src":"./ets/widget.ets","colorMode":"auto"}]}"#,
            r#"{"forms":[{"name":"widget","src":2}]}"#,
            true,
        ),
        (
            "entry/src/main/resources/base/profile/router_map.json",
            r#"{"routerMap":[{"name":"home","pageSourceFile":"./ets/Home.ets","buildFunction":"HomeBuilder"}]}"#,
            r#"{"routerMap":[{"name":"home"}]}"#,
            true,
        ),
        (
            "entry/src/main/resources/base/profile/syscap.json",
            r#"{"devices":{"general":["default","tablet"]}}"#,
            r#"{"devices":{"general":["not-a-device"]}}"#,
            true,
        ),
        (
            "entry/src/main/resources/base/element/string.json",
            r#"{"string":[{"name":"app_name","value":"Demo"}]}"#,
            r#"{"string":[{"name":"bad-name","value":1}]}"#,
            true,
        ),
        (
            "entry/src/main/resources/base/element/color.json",
            r##"{"color":[{"name":"bg","value":"#FFFFFF"}]}"##,
            r##"{"color":[{"name":"bg","value":"not-a-color"}]}"##,
            true,
        ),
        (
            "entry/src/main/resources/base/element/float.json",
            r#"{"float":[{"name":"gap","value":"12vp"}]}"#,
            r#"{"float":[{"name":"gap","value":true}]}"#,
            true,
        ),
        (
            "entry/src/main/resources/base/element/plural.json",
            r#"{"plural":[{"name":"count","value":[{"quantity":"one","value":"%d item"}]}]}"#,
            r#"{"plural":[{"name":"count","value":[{"quantity":"many_bad","value":"x"}]}]}"#,
            true,
        ),
    ];
    for (file, valid, invalid, expect_invalid) in cases {
        let valid_diags = lsp.lint_document(Path::new(file), valid).unwrap();
        assert!(valid_diags.is_empty(), "{file} valid: {valid_diags:?}");
        let invalid_diags = lsp.lint_document(Path::new(file), invalid).unwrap();
        assert_eq!(
            !invalid_diags.is_empty(),
            expect_invalid,
            "{file} invalid: {invalid_diags:?}"
        );
    }
}

#[test]
fn json5_completion_provides_keys_enums_permissions_and_resources() {
    let lsp = LspManager::new();
    let app = "{\n  app: {\n    \n  }\n}";
    let items = lsp
        .complete(Path::new("AppScope/app.json5"), app, pos(2, 4))
        .unwrap();
    assert!(items.iter().any(|i| i.label == "bundleName"), "{items:?}");
    assert!(
        items
            .iter()
            .any(|i| i.documentation.as_deref().unwrap_or("").contains("bundle"))
    );

    let module = "{\n  module: {\n    type: \n  }\n}";
    let items = lsp
        .complete(Path::new("entry/src/main/module.json5"), module, pos(2, 9))
        .unwrap();
    assert!(items.iter().any(|i| i.label == "entry"), "{items:?}");

    let devices = "{\n  module: {\n    deviceTypes: ['ph\n  }\n}";
    let items = lsp
        .complete(
            Path::new("entry/src/main/module.json5"),
            devices,
            pos(2, 21),
        )
        .unwrap();
    assert!(items.iter().any(|i| i.label == "phone"), "{items:?}");

    let permissions =
        "{\n  module: {\n    requestPermissions: [\n      { name: 'ohos.permission.\n    ]\n  }\n}";
    let items = lsp
        .complete(
            Path::new("entry/src/main/module.json5"),
            permissions,
            pos(3, 29),
        )
        .unwrap();
    assert!(
        items.iter().any(|i| i.label == "ohos.permission.INTERNET"),
        "{items:?}"
    );

    let resources = vec![
        ResourceEntry {
            module_name: "entry".into(),
            kind: "string".into(),
            name: "app_name".into(),
            resource_expr: "$r('app.string.app_name')".into(),
            value: "Demo".into(),
            qualifier: "base".into(),
            file_path: "/tmp/string.json".into(),
            line: 1,
        },
        ResourceEntry {
            module_name: "entry".into(),
            kind: "media".into(),
            name: "app_icon".into(),
            resource_expr: "$r('app.media.app_icon')".into(),
            value: "app_icon.svg".into(),
            qualifier: "base".into(),
            file_path: "/tmp/app_icon.svg".into(),
            line: 1,
        },
    ];
    lsp.update_resource_index(resources);
    let app_label = "{\n  app: {\n    label: '$str\n  }\n}";
    let items = lsp
        .complete(Path::new("AppScope/app.json5"), app_label, pos(2, 16))
        .unwrap();
    assert!(
        items.iter().any(|i| i.label == "$string:app_name"),
        "{items:?}"
    );
}

#[test]
fn json5_hover_describes_keys_enums_and_resources() {
    let lsp = LspManager::new();
    let content = "{\n  module: {\n    type: 'entry',\n    deviceTypes: ['phone'],\n  },\n}";
    let key_hover = lsp
        .hover(Path::new("entry/src/main/module.json5"), content, pos(1, 4))
        .unwrap()
        .expect("module key hover");
    assert!(key_hover.contents.contains("module"), "{key_hover:?}");
    let type_hover = lsp
        .hover(Path::new("entry/src/main/module.json5"), content, pos(2, 5))
        .unwrap()
        .expect("type key hover");
    assert!(
        type_hover.contents.contains("type") && type_hover.contents.contains("Allowed values"),
        "{type_hover:?}"
    );
    let enum_hover = lsp
        .hover(
            Path::new("entry/src/main/module.json5"),
            content,
            pos(3, 18),
        )
        .unwrap()
        .expect("enum hover");
    assert!(
        enum_hover.contents.contains("Allowed values"),
        "{enum_hover:?}"
    );
    assert!(enum_hover.contents.contains("phone"), "{enum_hover:?}");
    assert_eq!(enum_hover.range.unwrap().start.line, 3);
}

#[test]
fn semantic_cross_checks_validate_src_entry_pages_and_resource_refs() {
    let lsp = LspManager::new();
    lsp.configure_workspace(Path::new("/tmp/proj"), &Default::default());
    let manifest = "{\n  module: {\n    name: 'entry',\n    type: 'entry',\n    description: '$string:missing',\n    abilities: [\n      { name: 'EntryAbility', srcEntry: './ets/entryability/Missing.ets' }\n    ]\n  }\n}";
    let diags = lsp
        .lint_document(Path::new("/tmp/proj/entry/src/main/module.json5"), manifest)
        .unwrap();
    assert!(
        diags
            .iter()
            .any(|d| d.code.as_deref() == Some("ohos-src-entry-missing")),
        "{diags:?}"
    );
    assert!(
        diags
            .iter()
            .all(|d| d.code.as_deref() != Some("ohos-src-entry-missing"))
            || diags.iter().any(|d| d.line == 7)
    );

    let root = std::env::temp_dir().join(format!("ode-json5-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("entry/src/main/ets/pages")).unwrap();
    std::fs::write(root.join("entry/src/main/ets/pages/Index.ets"), "").unwrap();
    let pages_path = root.join("entry/src/main/resources/base/profile/main_pages.json");
    std::fs::create_dir_all(pages_path.parent().unwrap()).unwrap();
    let pages = "{\n  src: [\n    'pages/Index',\n    'pages/Missing'\n  ]\n}";
    std::fs::write(&pages_path, pages).unwrap();
    lsp.configure_workspace(&root, &Default::default());
    lsp.open_document(&pages_path, LanguageId::Json5, pages)
        .unwrap();
    let diags = lsp.lint_document(&pages_path, pages).unwrap();
    let missing = diags
        .iter()
        .find(|d| d.code.as_deref() == Some("ohos-page-not-found"))
        .expect("missing page diagnostic");
    assert_eq!(missing.line, 4, "{diags:?}");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn json5_permission_names_are_validated_against_sdk_permission_list() {
    let lsp = LspManager::new();
    let valid = "{\n  module: {\n    name: 'entry',\n    type: 'entry',\n    requestPermissions: [{ name: 'ohos.permission.INTERNET' }]\n  }\n}";
    assert!(
        lsp.lint_document(Path::new("entry/src/main/module.json5"), valid)
            .unwrap()
            .is_empty()
    );
    let invalid = "{\n  module: {\n    name: 'entry',\n    type: 'entry',\n    requestPermissions: [{ name: 'ohos.permission.NOT_REAL' }]\n  }\n}";
    let diags = lsp
        .lint_document(Path::new("entry/src/main/module.json5"), invalid)
        .unwrap();
    let diag = diags
        .iter()
        .find(|d| d.code.as_deref() == Some("ohos-module-schema"))
        .expect("unknown permission diagnostic");
    assert_eq!(diag.line, 5, "{diags:?}");
    assert!(
        diag.message.contains("Invalid value") || diag.message.contains("ohos.permission.NOT_REAL"),
        "{diag:?}"
    );
}

#[test]
fn json5_completion_covers_sign_alg_and_runtime_os_enums() {
    let lsp = LspManager::new();
    let content = "{\n  app: {\n    signingConfigs: [{\n      material: { signAlg: 'SHA256' }\n    }],\n    products: [{ name: 'default', runtimeOS: '' }]\n  }\n}";
    let sign_alg_pos = {
        let prefix = content.split_once("signAlg: 'SHA256").unwrap().0;
        pos(
            prefix.bytes().filter(|b| *b == b'\n').count() as u32,
            prefix.rsplit('\n').next().unwrap().encode_utf16().count() as u32 + 8,
        )
    };
    let items = lsp
        .complete(Path::new("build-profile.json5"), content, sign_alg_pos)
        .unwrap();
    assert!(
        items.iter().any(|i| i.label == "SHA256withECDSA"),
        "{items:?}"
    );
    let runtime_pos = {
        let prefix = content.split_once("runtimeOS: ''").unwrap().0;
        pos(
            prefix.bytes().filter(|b| *b == b'\n').count() as u32,
            prefix.rsplit('\n').next().unwrap().encode_utf16().count() as u32 + 12,
        )
    };
    let items = lsp
        .complete(Path::new("build-profile.json5"), content, runtime_pos)
        .unwrap();
    assert!(items.iter().any(|i| i.label == "HarmonyOS"), "{items:?}");
    assert!(items.iter().any(|i| i.label == "OpenHarmony"), "{items:?}");
}

#[test]
fn semantic_cross_checks_report_precise_lines_for_resources() {
    let lsp = LspManager::new();
    let root = std::env::temp_dir().join(format!("ode-json5-refs-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("entry/src/main/resources/base/element")).unwrap();
    let string_path = root.join("entry/src/main/resources/base/element/string.json");
    std::fs::write(
        &string_path,
        r#"{"string":[{"name":"app_name","value":"Demo"}]}"#,
    )
    .unwrap();
    let toolchain = open_deveco_core::ToolchainSettings {
        sdk_path: Some(root.display().to_string()),
        ..Default::default()
    };
    lsp.configure_workspace(&root, &toolchain);
    lsp.update_resource_index(vec![ResourceEntry {
        module_name: "entry".into(),
        kind: "string".into(),
        name: "app_name".into(),
        resource_expr: "$r('app.string.app_name')".into(),
        value: "Demo".into(),
        qualifier: "base".into(),
        file_path: string_path,
        line: 1,
    }]);
    let app = "{\n  app: {\n    bundleName: 'com.a.b',\n    versionCode: 1,\n    versionName: '1.0.0',\n    label: '$string:app_name',\n    icon: '$media:missing_icon'\n  }\n}";
    let diags = lsp
        .lint_document(
            Path::new(&format!("{}/AppScope/app.json5", root.display())),
            app,
        )
        .unwrap();
    assert!(
        diags.iter().all(|d| d.message
            != "Resource '$string:app_name' does not exist in the workspace resource index."),
        "{diags:?}"
    );
    let missing = diags
        .iter()
        .find(|d| d.code.as_deref() == Some("APP_RESOURCE_NOT_FOUND"))
        .expect("missing media resource diagnostic");
    assert_eq!(missing.line, 7, "{diags:?}");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn sdk_schema_override_is_preferred_when_present() {
    let lsp = LspManager::new();
    let root = std::env::temp_dir().join(format!("ode-sdk-schema-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("schemas")).unwrap();
    std::fs::write(
        root.join("schemas/app.schema.json"),
        r#"{"type":"object","additionalProperties":false,"required":["app"],"properties":{"app":{"type":"object","additionalProperties":false,"required":["bundleName"],"properties":{"bundleName":{"type":"string"}}}}}"#,
    )
    .unwrap();
    lsp.configure_workspace(
        &root,
        &open_deveco_core::ToolchainSettings {
            sdk_path: Some(root.display().to_string()),
            ..Default::default()
        },
    );
    let app = r#"{"app":{"bundleName":"com.a.b","versionCode":1}}"#;
    let diags = lsp
        .lint_document(Path::new("AppScope/app.json5"), app)
        .unwrap();
    assert!(
        diags.iter().any(|d| d.message.contains("versionCode")),
        "{diags:?}"
    );
    let _ = std::fs::remove_dir_all(&root);
}
