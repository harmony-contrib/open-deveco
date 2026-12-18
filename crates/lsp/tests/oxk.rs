//! Exercise both optional oxk servers, not just the offline formatting fallback.
use open_deveco_core::{CoreResult, LanguageId, LspService, ToolchainSettings};
use open_deveco_lsp::LspManager;

#[test]
#[ignore = "requires OXK_PATH pointing to an executable with format and lint --lsp"]
fn arkts_formats_components_and_reports_lint_from_oxk() -> CoreResult<()> {
    assert!(std::env::var_os("OXK_PATH").is_some());
    let root = std::env::temp_dir().join(format!("ode-oxk-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let root = root.canonicalize().unwrap();
    let path = root.join("Sample.ets");
    let source = "@Entry @Component struct Main {build(){Column(){Text('Hello')}}}\nfunction debug(){debugger;}\n";
    std::fs::write(&path, source).unwrap();
    let manager = LspManager::new();
    manager.configure_workspace(&root, &ToolchainSettings::default());
    manager.open_document(&path, LanguageId::ArkTs, source)?;
    let formatted = manager.format_document(&path, source)?;
    assert!(
        formatted.contains("build() {") && formatted.contains("Column() {"),
        "{formatted}"
    );
    let diagnostics = manager.lint_document(&path, source)?;
    assert!(
        diagnostics.iter().any(
            |d| d.message.contains("debugger") && d.message != "Remove the debugger statement."
        ),
        "{diagnostics:#?}"
    );
    assert_eq!(
        diagnostics
            .iter()
            .filter(|d| d.message.contains("debugger"))
            .count(),
        1,
        "{diagnostics:#?}"
    );
    let config = root.join("code-linter.json5");
    std::fs::write(&config, "{rules:{'no-debugger':'off'}}").unwrap();
    assert!(
        !manager
            .lint_document(&path, source)?
            .iter()
            .any(|d| d.message.contains("debugger"))
    );
    std::fs::remove_file(config).unwrap();
    let changed = source.replace("debugger;", "return;");
    manager.change_document(&path, LanguageId::ArkTs, &changed)?;
    let after_edit = manager.lint_document(&path, &changed)?;
    assert!(
        !after_edit.iter().any(|d| d.message.contains("debugger")),
        "{after_edit:#?}"
    );
    manager.shutdown()?;
    std::fs::remove_dir_all(root).unwrap();
    Ok(())
}
