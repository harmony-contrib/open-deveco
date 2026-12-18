//! Optional end-to-end smoke test with the rustup language server.
use open_deveco_core::{CoreResult, LanguageId, LspService, TextPosition};
use open_deveco_lsp::LspManager;
use std::time::{Duration, Instant};

#[test]
#[ignore = "requires rust-analyzer and the arm64 OHOS Rust target"]
fn rust_analyzer_resolves_an_unsaved_reference() -> CoreResult<()> {
    let root = std::env::temp_dir().join(format!("ode-rust-{}", std::process::id()));
    std::fs::create_dir_all(root.join("src")).unwrap();
    let root = root.canonicalize().unwrap();
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname='demo'\nversion='0.1.0'\nedition='2021'\n",
    )
    .unwrap();
    let path = root.join("src/lib.rs");
    std::fs::write(&path, "").unwrap();
    let manager = LspManager::new();
    manager.configure_workspace(&root, &Default::default());
    manager.prepare_native(&root, &[LanguageId::Rust], false);
    let text = "pub fn triple(x: i32) -> i32 { x * 3 }\npub fn run() -> i32 { triple(2) }";
    manager.open_document(&path, LanguageId::Rust, text)?;
    let pos = TextPosition {
        line: 1,
        column: 24,
    };
    // initialize completes before the asynchronous Cargo workspace load.
    let started = Instant::now();
    let link = loop {
        if let Some(link) = manager.goto_definition(&path, text, pos)? {
            break link;
        }
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "rust-analyzer never resolved triple"
        );
        std::thread::sleep(Duration::from_millis(250));
    };
    assert_eq!(link.file, path);
    assert_eq!(link.range.start.line, 0);
    assert!(
        manager
            .hover(&path, text, pos)?
            .unwrap()
            .contents
            .contains("triple")
    );
    manager.shutdown()?;
    std::fs::remove_dir_all(root).unwrap();
    Ok(())
}
