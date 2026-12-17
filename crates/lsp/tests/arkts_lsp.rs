//! Opt in to exercising the actual OXC + tsrs executable, outside hermetic CI.
use open_deveco_core::{CoreResult, LanguageId, LspService, TextPosition, ToolchainSettings};
use open_deveco_lsp::LspManager;
use std::path::{Path, PathBuf};

#[test]
#[ignore = "requires an oxk-zed arkts-lsp executable at ARKTS_LSP_PATH"]
fn tsrs_type_diagnostics_follow_utf16_edits() -> CoreResult<()> {
    let executable = PathBuf::from(
        std::env::var_os("ARKTS_LSP_PATH")
            .expect("set ARKTS_LSP_PATH to an absolute arkts-lsp executable"),
    );
    let root = std::env::temp_dir().join(format!("ode-arkts-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let root = root.canonicalize().unwrap();
    let path = root.join("main.ets");
    let original = "const emoji = '🦀'; const total: number = 'wrong';\n";
    std::fs::write(&path, original).unwrap();
    let helper = "export function greet(name: string): string { return name; }\nexport class Greeter { greet(name: string): string { return name; } }\n";
    let consumer = "import { greet, Greeter } from './math';\nconst n = greet('Tom');\nconst g = new Greeter();\ng.greet(n);\n";
    let module = root.join("entry/src/main");
    let element = module.join("resources/base/element");
    let strings = element.join("string.json");
    let manifest = module.join("module.json5");
    let json5 = "{module:{name:'entry',type:'entry',label:'$string:app_name',description:'$string:missing'}}";
    let scripts = [
        (
            "tools.ts",
            "export const count: number = 'invalid';\n",
            "count",
        ),
        (
            "app.js",
            "// @ts-check\n/** @type {number} */\nexport const size = 'invalid';\n",
            "size",
        ),
    ];
    std::fs::create_dir_all(&element).unwrap();
    std::fs::write(
        &strings,
        r#"{"string":[{"name":"app_name","value":"Demo"}]}"#,
    )
    .unwrap();
    std::fs::write(&manifest, json5).unwrap();
    std::fs::write(root.join("math.ets"), helper).unwrap();
    std::fs::write(root.join("consumer.ets"), consumer).unwrap();
    for (name, text, _) in scripts {
        std::fs::write(root.join(name), text).unwrap();
    }
    std::fs::write(
        root.join("tsconfig.json"),
        r#"{"compilerOptions":{"strict":true,"noEmit":true,"allowJs":true,"checkJs":true},"include":["**/*.ets","**/*.js","**/*.ts"]}"#,
    )
    .unwrap();
    let manager = LspManager::new().with_arkts_lsp(executable, None);
    manager.configure_workspace(&root, &ToolchainSettings::default());
    manager.open_document(&path, LanguageId::ArkTs, original)?;
    let diagnostics = manager.lint_document(&path, original)?;
    assert!(
        diagnostics
            .iter()
            .any(|d| d.code.as_deref() == Some("2322")),
        "{diagnostics:?}"
    );
    let fixed = original.replace("'wrong'", "42");
    manager.change_document(&path, LanguageId::ArkTs, &fixed)?;
    let diagnostics = manager.lint_document(&path, &fixed)?;
    assert!(
        !diagnostics
            .iter()
            .any(|d| d.code.as_deref() == Some("2322")),
        "{diagnostics:?}"
    );
    assert!(
        manager
            .document_symbols(&path, &fixed)?
            .iter()
            .any(|s| s.name == "total")
    );
    check_number(&manager, &path, &fixed, "total")?;

    let math = root.join("math.ets");
    let consumer_path = root.join("consumer.ets");
    manager.open_document(&math, LanguageId::ArkTs, helper)?;
    manager.open_document(&consumer_path, LanguageId::ArkTs, consumer)?;
    let pos = position(consumer, "greet('Tom')", 2);
    let definition = manager
        .goto_definition(&consumer_path, consumer, pos)?
        .expect("cross-file definition");
    assert_eq!(definition.file, math);
    assert_eq!(definition.range.start, position(helper, "greet", 0));
    let refs = manager.references(&consumer_path, consumer, pos, true)?;
    assert!(refs.iter().any(|link| link.file == math), "{refs:?}");
    assert!(
        refs.iter()
            .any(|link| link.file == consumer_path && link.range.start.line == 1),
        "{refs:?}"
    );
    let completions =
        manager.complete(&consumer_path, consumer, position(consumer, "g.greet", 2))?;
    assert!(
        completions
            .iter()
            .any(|item| item.label == "greet"
                && item.kind == open_deveco_core::CompletionKind::Method),
        "{completions:?}"
    );

    for (name, text, symbol) in scripts {
        let file = root.join(name);
        manager.open_document(&file, LanguageId::TypeScript, text)?;
        let diagnostics = manager.lint_document(&file, text)?;
        assert!(
            diagnostics
                .iter()
                .any(|d| d.code.as_deref() == Some("2322")),
            "{name}: {diagnostics:?}"
        );
        check_number(&manager, &file, text, symbol)?;
    }

    manager.open_document(&manifest, LanguageId::Json5, json5)?;
    let diagnostics = manager.lint_document(&manifest, json5)?;
    assert!(
        diagnostics
            .iter()
            .any(|d| d.code.as_deref() == Some("APP_RESOURCE_NOT_FOUND")),
        "{diagnostics:?}"
    );
    let items = manager.complete(&manifest, json5, position(json5, "$string:app_name", 8))?;
    assert!(
        items
            .iter()
            .any(|item| item.insert_text.as_deref() == Some("$string:app_name")),
        "{items:?}"
    );
    let link = manager
        .goto_definition(&manifest, json5, position(json5, "$string:app_name", 3))?
        .expect("resource link");
    assert_eq!(link.file, strings);
    manager.shutdown()?;
    std::fs::remove_dir_all(&root).unwrap();
    Ok(())
}

fn position(text: &str, needle: &str, delta: u32) -> TextPosition {
    let prefix = text.split_once(needle).unwrap().0;
    TextPosition {
        line: prefix.bytes().filter(|byte| *byte == b'\n').count() as u32,
        column: prefix.rsplit('\n').next().unwrap().encode_utf16().count() as u32 + delta,
    }
}

fn check_number(manager: &LspManager, file: &Path, text: &str, symbol: &str) -> CoreResult<()> {
    let symbols = manager.document_symbols(file, text)?;
    assert!(symbols.iter().any(|s| s.name == symbol), "{symbols:?}");
    let hover = manager
        .hover(file, text, position(text, symbol, 1))?
        .expect("hover");
    assert!(hover.contents.contains("number"), "{hover:?}");
    assert_eq!(hover.range.unwrap().start, position(text, symbol, 0));
    Ok(())
}
