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

#[test]
fn lite_formatting_is_structural_idempotent_and_uses_the_editor_indentation() {
    let lsp = LspManager::in_process();
    let css = Path::new("page.css");
    let raw = ".card{color:red;margin:0  1px;content:';{}';}\r\n";
    let formatted = ".card {\r\n  color: red;\r\n  margin: 0  1px;\r\n  content: ';{}';\r\n}\r\n";
    assert_eq!(lsp.format_document(css, raw).unwrap(), formatted);
    assert_eq!(lsp.format_snapshot(css, formatted).unwrap(), formatted);
    let hml = Path::new("page.hml");
    let raw = r#"<div><text class="foo">  {{ count < 3 ? 'a' : 'b' }}  </text><image src="a.png"/></div>"#;
    let formatted = "<div>\n  <text class=\"foo\">  {{ count < 3 ? 'a' : 'b' }}  </text>\n  <image src=\"a.png\" />\n</div>";
    assert_eq!(lsp.format_document(hml, raw).unwrap(), formatted);
    assert_eq!(lsp.format_snapshot(hml, formatted).unwrap(), formatted);
    let tabs = EditorConfigOptions {
        indent_style: Some(open_deveco_core::IndentStyle::Tab),
        insert_final_newline: Some(true),
        ..Default::default()
    };
    assert_eq!(
        lsp.format_snapshot_with_options(hml, raw, &tabs).unwrap(),
        formatted.replace("\n  ", "\n\t") + "\n"
    );
    let mixed = "<div>Before <span>  text  </span> after</div>";
    assert_eq!(lsp.format_document(hml, mixed).unwrap(), mixed);
}
