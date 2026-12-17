//! Optional integration with an actual LLVM language server.
use open_deveco_core::{CoreResult, LanguageId, LspService, TextPosition, ToolchainSettings};
use open_deveco_lsp::{LspManager, jsonrpc::find_clangd_binary};

#[test]
#[ignore = "requires a working clangd in the configured SDK or PATH"]
fn clangd_serves_c_and_cpp_from_one_workspace() -> CoreResult<()> {
    let settings = ToolchainSettings {
        sdk_path: std::env::var("OHOS_SDK_HOME").ok(),
        ..Default::default()
    };
    let (bin, _) = find_clangd_binary(&settings).expect("clangd missing");
    let root = std::env::temp_dir().join(format!("ode-clangd-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let root = root.canonicalize().unwrap();
    let manager = LspManager::new();
    manager.configure_workspace(&root, &settings);
    for filename in ["sum.c", "sum.cpp"] {
        let path = root.join(filename);
        let text =
            "static int triple(int x) { return x * 3; }\nint run(void) { return triple(7); }\n";
        std::fs::write(&path, text).unwrap();
        manager.open_document(&path, LanguageId::Cpp, text)?;
        let position = TextPosition {
            line: 1,
            column: 25,
        };
        let outline = manager.document_symbols(&path, text)?;
        assert!(
            outline.iter().any(|s| s.name == "triple"),
            "{bin:?} {filename}: {outline:?}"
        );
        let hover = manager.hover(&path, text, position)?.expect("clangd hover");
        assert!(hover.contents.contains("triple"), "{hover:?}");
        let link = manager
            .goto_definition(&path, text, position)?
            .expect("clangd definition");
        assert_eq!(link.file, path);
        assert_eq!(link.range.start.line, 0);
        let refs = manager.references(&path, text, position, true)?;
        assert!(
            refs.iter()
                .any(|r| r.file == path && r.range.start.line == 1),
            "{refs:?}"
        );
        let amended = text.replace("triple", "quadruple");
        manager.change_document(&path, LanguageId::Cpp, &amended)?;
        let symbols = manager.document_symbols(&path, &amended)?;
        assert!(symbols.iter().any(|s| s.name == "quadruple"), "{symbols:?}");
    }
    manager.shutdown()?;
    std::fs::remove_dir_all(root).unwrap();
    Ok(())
}
