use open_deveco_core::{LanguageId, LspService, TextPosition, ToolchainSettings};
use open_deveco_lsp::LspManager;
use std::{fs, path::Path};

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn position_after(text: &str, needle: &str) -> TextPosition {
    let start = text.find(needle).expect("needle in source");
    let prefix = &text[..start + needle.len() / 2];
    let line = prefix.bytes().filter(|b| *b == b'\n').count() as u32;
    let column = prefix
        .rsplit('\n')
        .next()
        .unwrap_or_default()
        .encode_utf16()
        .count() as u32;
    TextPosition { line, column }
}

const ROUTER_DECL: &str = r#"
declare namespace router {
    /**
     * Navigates to a page.
     * @since 12
     * @syscap SystemCapability.Ability.AbilityRuntime.Core
     * @permission ohos.permission.INTERNET
     * @atomicservice
     * @form
     * @crossplatform
     * @deprecated since 18 use go instead
     * @param {RouterOptions} options - Describes the router options.
     * @example router.pushUrl({ url: 'pages/Index' })
     */
    function pushUrl(options: RouterOptions): Promise<void>;
}
/** Router options. */
interface RouterOptions {
    url: string;
}
export default router;
"#;

fn sdk_workspace(root: &Path) -> (LspManager, std::path::PathBuf, String) {
    let sdk = root.join("sdk");
    write(&sdk.join("26/ets/api/@ohos.router.d.ets"), ROUTER_DECL);
    write(
        &root.join("build-profile.json5"),
        "{app:{products:[{name:'default',compatibleSdkVersion:12,compileSdkVersion:26}]}}",
    );
    let file = root.join("entry/src/main/ets/pages/Home.ets");
    let source = "import router from '@ohos.router';\nconst options: RouterOptions = { url: 'pages/Index' };\nrouter.pushUrl(options);\n";
    write(&file, source);
    let lsp = LspManager::in_process();
    lsp.configure_workspace(
        root,
        &ToolchainSettings {
            sdk_path: Some(sdk.display().to_string()),
            ..Default::default()
        },
    );
    lsp.open_document(&file, LanguageId::ArkTs, source).unwrap();
    (lsp, file, source.to_owned())
}

#[test]
fn documentation_exposes_arktsdoc_metadata_parameters_links_and_symbol_resolution() {
    let dir = tempfile::tempdir().unwrap();
    let (lsp, file, source) = sdk_workspace(dir.path());
    let pos = position_after(&source, "pushUrl");

    let doc = lsp
        .documentation(&file, &source, pos)
        .unwrap()
        .expect("documentation");
    assert_eq!(doc.title, "pushUrl");
    assert!(doc.signature.contains("pushUrl(options: RouterOptions)"));
    assert_eq!(doc.metadata.since, "12");
    assert_eq!(
        doc.metadata.syscap,
        "SystemCapability.Ability.AbilityRuntime.Core"
    );
    assert_eq!(doc.metadata.permission, "ohos.permission.INTERNET");
    assert!(doc.metadata.atomicservice);
    assert!(doc.metadata.form);
    assert!(doc.metadata.crossplatform);
    assert!(doc.metadata.deprecated.contains("since 18 use go instead"));
    assert_eq!(doc.parameters.len(), 1);
    assert_eq!(doc.parameters[0].label, "options");
    assert!(
        doc.parameters[0]
            .documentation
            .as_deref()
            .is_some_and(|text| text.contains("Describes the router options"))
    );
    assert!(doc.summary.contains("Navigates to a page."));
    assert!(doc.example.contains("router.pushUrl"));
    assert!(doc.links.iter().any(|link| link.label == "RouterOptions"));
    let location = doc.location.as_ref().expect("declaration location");
    assert!(
        location
            .file
            .to_string_lossy()
            .ends_with("@ohos.router.d.ets"),
        "{location:?}"
    );

    let hover = lsp
        .hover(&file, &source, pos)
        .unwrap()
        .expect("hover documentation");
    for expected in [
        "@since 12",
        "@syscap SystemCapability.Ability.AbilityRuntime.Core",
        "@permission ohos.permission.INTERNET",
        "@atomicservice",
        "@form",
        "@crossplatform",
        "@deprecated since 18 use go instead",
        "Navigates to a page.",
    ] {
        assert!(
            hover.contents.contains(expected),
            "missing {expected}: {}",
            hover.contents
        );
    }

    let options = lsp
        .documentation_for_symbol(None, "RouterOptions")
        .unwrap()
        .expect("RouterOptions docs");
    assert_eq!(options.title, "RouterOptions");
    assert!(options.signature.contains("interface RouterOptions"));

    let linked = lsp
        .documentation_for_symbol(None, "router.pushUrl")
        .unwrap()
        .expect("router.pushUrl docs");
    assert_eq!(linked.title, "pushUrl");
    assert_eq!(linked.metadata.since, "12");
    assert_eq!(
        linked
            .links
            .iter()
            .filter(|link| link.target == "RouterOptions")
            .count(),
        1
    );
}

#[test]
fn quick_definition_returns_primary_declaration_and_implementations() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let file = root.join("entry/src/main/ets/Bell.ets");
    let source = "interface Bell {\n  ring(): string;\n}\nclass Chime implements Bell {\n  ring(): string { return 'Hi'; }\n}\nfunction use(b: Bell): string { return b.ring(); }\n";
    write(&file, source);
    let lsp = LspManager::in_process();
    lsp.configure_workspace(root, &Default::default());
    lsp.open_document(&file, LanguageId::ArkTs, source).unwrap();
    let pos = position_after(source, "Bell");
    let items = lsp.quick_definition(&file, source, pos).unwrap();
    assert!(items.len() >= 2, "{items:?}");
    assert!(
        items
            .iter()
            .any(|item| item.source.contains("interface Bell") && item.label == "Bell")
    );
    assert!(items.iter().any(|item| {
        item.source.contains("class Chime implements Bell") && item.label.contains("Chime")
    }));
    assert!(
        items
            .iter()
            .all(|item| item.language == "arkts" && !item.file.as_os_str().is_empty())
    );
}

#[test]
fn type_info_and_indexed_parameter_info_cover_local_and_sdk_expressions() {
    let lsp = LspManager::in_process();
    let source = "const total = 1 + 2;\nconst label: string = 'hi';\nfunction greet(name: string): string { return name; }\nconst text = greet('a');\ntotal;\nlabel;\ntext;\n";
    let path = Path::new("Type.ets");
    for (needle, expected) in [
        ("total;", "number"),
        ("label;", "string"),
        ("text;", "string"),
    ] {
        let pos = position_after(source, needle);
        let info = lsp
            .type_info(path, source, pos)
            .unwrap()
            .expect("type info");
        assert_eq!(info.type_name, expected, "{needle}: {info:?}");
    }

    let dir = tempfile::tempdir().unwrap();
    let (lsp, file, sdk_source) = sdk_workspace(dir.path());
    let push = position_after(&sdk_source, "pushUrl");
    let info = lsp
        .type_info(&file, &sdk_source, push)
        .unwrap()
        .expect("SDK method type info");
    assert_eq!(info.type_name, "Promise<void>");
    assert!(info.expression.contains("pushUrl"));

    let call = "import router from '@ohos.router';\nrouter.pushUrl(options);";
    let call_pos = position_after(call, "options");
    let help = lsp
        .signature_help(&file, call, call_pos)
        .unwrap()
        .expect("indexed parameter info");
    assert_eq!(help.signatures.len(), 1);
    assert!(
        help.signatures[0]
            .label
            .contains("pushUrl(options: RouterOptions)")
    );
    assert_eq!(help.signatures[0].parameters.len(), 1);
    assert_eq!(
        help.signatures[0].parameters[0].label.trim(),
        "options: RouterOptions"
    );
    assert!(
        help.signatures[0]
            .documentation
            .as_deref()
            .is_some_and(|text| text.contains("Navigates to a page"))
    );
}
