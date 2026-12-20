use std::path::Path;

use open_deveco_core::{CoreError, EditorConfigOptions, LanguageId, LspService};
use open_deveco_lsp::LspManager;

#[test]
fn unavailable_formatters_are_distinct_from_successful_no_edits() {
    let manager = LspManager::in_process();
    let options = EditorConfigOptions {
        trim_trailing_whitespace: Some(true),
        insert_final_newline: Some(true),
        ..Default::default()
    };
    for (name, expected) in [
        (
            "index.hml",
            CoreError::UnsupportedFormatting(LanguageId::Hml),
        ),
        (
            "site.css",
            CoreError::UnsupportedFormatting(LanguageId::Css),
        ),
        (
            "plain.txt",
            CoreError::UnsupportedFormatting(LanguageId::PlainText),
        ),
        ("lib.rs", CoreError::MissingFormatter("rustfmt")),
        ("main.cc", CoreError::MissingFormatter("clang-format")),
        ("app.cj", CoreError::MissingFormatter("cjfmt")),
    ] {
        let path = Path::new(name);
        for result in [
            manager.format_document(path, "source "),
            manager.format_document_with_options(path, "source ", &options),
            manager.format_snapshot(path, "source "),
        ] {
            assert_eq!(result.as_ref().unwrap_err(), &expected, "{name}");
        }
    }
}

#[test]
fn editorconfig_never_converts_a_formatter_error_into_an_edit() {
    let manager = LspManager::in_process();
    let path = Path::new("config.json5");
    let options = EditorConfigOptions {
        trim_trailing_whitespace: Some(true),
        insert_final_newline: Some(true),
        ..Default::default()
    };
    assert!(matches!(
        manager.format_document_with_options(path, "{invalid: ", &options),
        Err(CoreError::InvalidInput(_))
    ));
    let unchanged = "{}\n";
    assert_eq!(
        manager
            .format_document_with_options(path, unchanged, &options)
            .unwrap(),
        unchanged
    );
}
