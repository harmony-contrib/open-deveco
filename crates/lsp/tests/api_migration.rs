use open_deveco_core::{
    ApiMigrationRequest, LspService, ModuleInfo, ModuleKind, TextEdit, TextPosition, TextRange,
    ToolchainSettings,
};
use open_deveco_lsp::LspManager;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn setup(root: &Path) -> (LspManager, PathBuf) {
    let sdk = root.join("sdk");
    write(
        &sdk.join("26/ets/api/@ohos.camera.d.ets"),
        r#"
declare namespace camera {
    /**
     * @syscap SystemCapability.Photo.Camera
     * @since 18
     * @atomicservice
     * @crossplatform
     * @permission ohos.permission.CAMERA
     */
    function capture(): void;
    /** @since 9 @deprecated since 17 use capture instead */
    function old(): void;
}
export default camera;
"#,
    );
    write(
        &sdk.join("26/ets/kits/@kit.CameraKit.d.ts"),
        "import camera from '@ohos.camera'; export { camera };",
    );
    write(
        &sdk.join("26/ets/api/device-define/phone.json"),
        r#"{"SysCaps":["SystemCapability.Photo.Camera"]}"#,
    );
    write(
        &sdk.join("26/ets/api/device-define/wearable.json"),
        r#"{"SysCaps":[]}"#,
    );
    write(
        &root.join("build-profile.json5"),
        "{app:{products:[{name:'default',compatibleSdkVersion:12,compileSdkVersion:26}]}}",
    );
    write(
        &root.join("entry/src/main/module.json5"),
        "{module:{name:'entry',deviceTypes:['phone','wearable']}}",
    );
    let file = root.join("entry/src/main/ets/pages/Home.ets");
    write(&file, "");
    let lsp = LspManager::new();
    lsp.configure_workspace(
        root,
        &ToolchainSettings {
            sdk_path: Some(sdk.display().to_string()),
            ..Default::default()
        },
    );
    (lsp, file)
}
fn at(line: u32) -> TextRange {
    let pos = TextPosition { line, column: 2 };
    TextRange {
        start: pos,
        end: pos,
    }
}
const IMPORT: &str = "import { camera as lens } from '@kit.CameraKit';\n";

#[test]
fn product_diagnostics_and_actions_are_local_to_each_workspace_session() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let (first, file) = setup(root);
    let tools = ToolchainSettings {
        sdk_path: Some(root.join("sdk").display().to_string()),
        ..Default::default()
    };
    let second = LspManager::in_process();
    second.configure_workspace(root, &tools);
    write(
        &root.join("build-profile.json5"),
        "{app:{compileSdkVersion:26,products:[{name:'default',compatibleSdkVersion:20},{name:'pro',compatibleSdkVersion:12}]}}",
    );
    write(
        &root.join("entry/src/main/module.json5"),
        "{module:{name:'entry',deviceTypes:['phone']}}",
    );
    let source = format!("{IMPORT}lens.capture();");
    write(&file, &source);
    let check = |lsp: &LspManager, warn: bool| {
        let since = |rows: Vec<open_deveco_core::Diagnostic>| {
            rows.iter()
                .any(|d| d.file == file && d.code.as_deref() == Some("ohos-api-since"))
        };
        assert_eq!(since(lsp.lint_document(&file, &source).unwrap()), warn);
        assert_eq!(since(lsp.lint_workspace(root).unwrap()), warn);
        assert_eq!(
            lsp.code_actions(&file, &source, at(1))
                .unwrap()
                .iter()
                .any(|a| a.kind.as_deref() == Some("quickfix.ohos.canIUse")),
            warn
        );
    };
    first.set_workspace_product(root, "pro");
    first.set_workspace_product(&root.join("unrelated"), "default");
    second.set_workspace_product(root, "default");
    check(&first, true);
    check(&second, false);
    first.set_workspace_product(root, "default");
    check(&first, false);
    first.set_workspace_product(root, "pro");
    first.configure_workspace(&root.join("unrelated"), &tools);
    first.configure_workspace(root, &tools);
    check(&first, false);
}

#[test]
fn imported_calls_use_device_intersection_and_only_matching_positive_guards() {
    let tmp = tempfile::tempdir().unwrap();
    let (lsp, file) = setup(tmp.path());
    let source = format!("{IMPORT}lens.capture();");
    let rows = lsp.lint_document(&file, &source).unwrap();
    assert!(
        rows.iter()
            .any(|d| d.code.as_deref() == Some("ohos-api-since") && d.line == 2 && d.column == 6),
        "{rows:?}"
    );
    assert!(rows.iter().any(|d|d.code.as_deref()==Some("ohos-api-syscap")&&d.message.contains("wearable")));
    let actions = lsp.code_actions(&file, &source, at(1)).unwrap();
    let fix = actions
        .iter()
        .find(|a| a.kind.as_deref() == Some("quickfix.ohos.canIUse"))
        .unwrap();
    let after =
        TextEdit::apply_all(&source, &fix.edit.as_ref().unwrap().file_edits[0].edits).unwrap();
    assert!(after.contains("if (canIUse('SystemCapability.Photo.Camera'))"));
    assert!(lsp.lint_document(&file, &after).unwrap().iter().all(|d| {
        !d.code
            .as_deref()
            .unwrap_or_default()
            .starts_with("ohos-api-")
    }));
    for (condition, expected) in [
        ("canIUse('Other')", true),
        ("!canIUse('SystemCapability.Photo.Camera')", true),
        ("ready || canIUse('SystemCapability.Photo.Camera')", true),
        ("canIUse('SystemCapability.Photo.Camera') && ready", false),
    ] {
        let text = format!("{IMPORT}if ({condition}) {{ lens.capture(); }}");
        let rows = lsp.lint_document(&file, &text).unwrap();
        assert_eq!(
            rows.iter()
                .any(|d| d.code.as_deref() == Some("ohos-api-syscap")),
            expected,
            "{condition} {rows:?}"
        );
    }
    let text = format!("{IMPORT}// lens.capture();\nconst caption = 'lens.capture()';");
    assert!(
        !lsp.lint_document(&file, &text)
            .unwrap()
            .iter()
            .any(|d| d.code.as_deref() == Some("ohos-api-syscap"))
    );
}

#[test]
fn capability_overrides_and_deprecation_edit_are_scoped() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let (lsp, file) = setup(root);
    let text = "import camera from '@ohos.camera';\ncamera.old();\ncamera.capture();";
    let config = root.join("entry/src/main/syscap.json");
    write(
        &config,
        "{development:{addedSysCaps:['SystemCapability.Photo.Camera']}}",
    );
    let rows = lsp.lint_document(&file, text).unwrap();
    assert!(
        !rows
            .iter()
            .any(|d| d.code.as_deref() == Some("ohos-api-syscap"))
    );
    let actions = lsp.code_actions(&file, text, at(1)).unwrap();
    let fix = actions
        .iter()
        .find(|a| a.kind.as_deref() == Some("quickfix.ohos.replace"))
        .expect("safe replacement");
    let result =
        TextEdit::apply_all(text, &fix.edit.as_ref().unwrap().file_edits[0].edits).unwrap();
    assert_eq!(result, text.replace("camera.old", "camera.capture"));
    write(
        &config,
        "{production:{removedSysCaps:['SystemCapability.Photo.Camera']}}",
    );
    let rows = lsp.lint_document(&file, text).unwrap();
    assert!(
        rows.iter()
            .any(|d| d.code.as_deref() == Some("ohos-api-syscap") && d.message.contains("phone"))
    );
}

#[test]
fn sdk_upgrade_groups_native_and_arkts_and_supports_cancellation() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let (lsp, file) = setup(root);
    write(
        &file,
        &format!("{IMPORT}lens.old();\nlens.capture();\nlens.legacy();"),
    );
    write(
        &root.join("sdk/12/ets/api/@ohos.camera.d.ets"),
        "/** @since 9 */ function legacy(): void;",
    );
    write(
        &root.join("sdk/12/ets/kits/@kit.CameraKit.d.ts"),
        "import camera from '@ohos.camera'; export { camera };",
    );
    let cpp = root.join("entry/src/main/cpp/camera.cpp");
    write(&cpp, "#include <camera.h>\nvoid use() { Camera_Open(); }\n");
    for (level, cap) in [
        (12, "SystemCapability.Basic"),
        (26, "SystemCapability.Photo.Camera"),
    ] {
        write(
            &root.join(format!("sdk/{level}/native/ndk_system_capability.json")),
            &format!(r#"{{"camera":"{cap}"}}"#),
        );
        write(
            &root.join(format!("sdk/{level}/native/sysroot/usr/include/camera.h")),
            "/** @since 16 */\nint Camera_Open();",
        );
    }
    let request = ApiMigrationRequest {
        product_name: "default".into(),
        root: root.into(),
        modules: vec![ModuleInfo {
            name: "entry".into(),
            root: root.join("entry"),
            kind: ModuleKind::Entry,
            targets: vec![],
            abilities: vec![],
            device_types: vec![],
        }],
        from_api: 12,
        to_api: 26,
        memory_mb: 32,
    };
    let report = lsp
        .api_migration(&request, &AtomicBool::new(false))
        .unwrap();
    assert_eq!(report.files, 2);
    for (file, code, line) in [
        (&cpp, "ohos-native-syscap-change", 1),
        (&cpp, "ohos-api-syscap", 2),
        (&file, "ohos-api-deprecated", 2),
        (&file, "ohos-api-permission", 3),
        (&file, "ohos-api-removed", 4),
    ] {
        assert!(
            report.findings.iter().any(|f| f.module == "entry"
                && f.diagnostic.file == *file
                && f.diagnostic.code.as_deref() == Some(code)
                && f.diagnostic.line == line),
            "{code} {report:?}"
        );
    }
    assert!(lsp.api_migration(&request, &AtomicBool::new(true)).is_err());
}
