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

#[test]
fn script_formatting_honors_the_import_sort_style() {
    use open_deveco_core::model::LanguageStyle;

    let lsp = LspManager::in_process();
    let source = "import { zeta } from './zeta';\nimport { alpha } from './alpha';\n";
    let options = EditorConfigOptions::default();
    let off = LanguageStyle::default();
    let on = LanguageStyle {
        import_sort: true,
        ..Default::default()
    };
    for name in ["x.ts", "Index.ets"] {
        let path = Path::new(name);
        let format = |style| {
            lsp.format_with_style(path, source, &options, Some(style), true)
                .unwrap()
        };
        let imports = |text: String| {
            text.lines()
                .filter(|line| line.starts_with("import "))
                .map(str::to_owned)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            imports(format(off)),
            [
                "import { zeta } from './zeta';",
                "import { alpha } from './alpha';",
            ],
            "{name}"
        );
        assert_eq!(
            imports(format(on)),
            [
                "import { alpha } from './alpha';",
                "import { zeta } from './zeta';",
            ],
            "{name}"
        );
    }
    let duplicates = concat!(
        "import { zeta } from './zeta';\n",
        "import { beta } from './zeta';\n",
        "import { alpha } from './alpha';\n",
        "export { alpha, beta, zeta };\n",
    );
    let path = Path::new("x.ts");
    let formatted = lsp
        .format_with_style(path, duplicates, &options, Some(on), true)
        .unwrap();
    assert_eq!(formatted.matches("from './zeta'").count(), 2);
    assert!(formatted.find("./alpha").unwrap() < formatted.find("./zeta").unwrap());
    let organized = lsp.organize_imports(path, &formatted).unwrap();
    assert_eq!(organized.matches("from './zeta'").count(), 1);
}

#[test]
fn script_formatting_separates_indent_and_tab_width() {
    use open_deveco_core::model::LanguageStyle;

    let lsp = LspManager::in_process();
    let path = Path::new("Index.ets");
    let style = LanguageStyle {
        tab_width: 4,
        indent_width: 2,
        ..Default::default()
    };
    let output = lsp
        .format_with_style(
            path,
            "function f() {\n    return 1;\n}\n",
            &EditorConfigOptions::default(),
            Some(style),
            true,
        )
        .unwrap();
    assert!(output.contains("\n  return 1;"), "{output}");
    assert!(!output.contains("\n    return 1;"), "{output}");

    let options = EditorConfigOptions {
        indent_style: Some(open_deveco_core::IndentStyle::Space),
        indent_size: Some(4),
        tab_width: Some(8),
        ..Default::default()
    };
    let output = lsp
        .format_with_style(
            path,
            "function f() {\n  return 1;\n}\n",
            &options,
            Some(style),
            true,
        )
        .unwrap();
    assert!(output.contains("\n    return 1;"), "{output}");
}

fn blank_gap_before(text: &str, marker: &str) -> usize {
    let lines: Vec<&str> = text.lines().collect();
    let index = lines
        .iter()
        .position(|line| line.trim_start().starts_with(marker))
        .unwrap_or_else(|| panic!("missing marker {marker:?} in:\n{text}"));
    let mut count = 0;
    let mut cursor = index;
    while cursor > 0 && lines[cursor - 1].trim().is_empty() {
        count += 1;
        cursor -= 1;
    }
    count
}

#[test]
fn script_formatting_applies_blank_line_rules_like_the_settings_preview() {
    use open_deveco_core::model::LanguageStyle;

    let lsp = LspManager::in_process();
    let style = LanguageStyle {
        keep_blank_lines_in_code: 3,
        blank_lines_after_imports: 2,
        blank_lines_around_class: 1,
        blank_lines_around_field: 1,
        blank_lines_around_method: 2,
        blank_lines_around_function: 3,
        blank_lines_around_field_in_interface: 2,
        blank_lines_around_method_in_interface: 2,
        blank_lines_around_field_in_struct: 2,
        blank_lines_around_method_in_struct: 2,
        ..Default::default()
    };
    let source = concat!(
        "import { zeta } from './zeta';\n",
        "import { alpha } from './alpha';\n",
        "abstract class Devices {\n",
        "  value: number = 1;\n",
        "  name: string = 'HarmonyOS';\n",
        "  devices(): string {\n",
        "    const first = 1;\n",
        "\n",
        "\n",
        "\n",
        "\n",
        "    return this.name;\n",
        "  }\n",
        "}\n",
        "interface Device {\n",
        "  name: string;\n",
        "  label(): string;\n",
        "  label2(): string;\n",
        "}\n",
        "@Component\n",
        "struct DeviceItem {\n",
        "  @State name: string = 'HarmonyOS';\n",
        "  @State count: number = 0;\n",
        "  build() {\n",
        "    Text(this.name);\n",
        "  }\n",
        "}\n",
        "function devices() {\n",
        "  return [\n",
        "    { name: 'HarmonyOS' },\n",
        "    { name: 'OpenHarmony' }\n",
        "  ];\n",
        "}\n",
    );
    let options = EditorConfigOptions::default();
    let path = Path::new("Index.ets");
    let output = lsp
        .format_with_style(path, source, &options, Some(style), true)
        .unwrap();
    assert_eq!(blank_gap_before(&output, "import { alpha }"), 0, "{output}");
    assert_eq!(
        blank_gap_before(&output, "abstract class Devices"),
        2,
        "{output}"
    );
    assert_eq!(blank_gap_before(&output, "interface Device"), 1, "{output}");
    assert_eq!(blank_gap_before(&output, "@Component"), 1, "{output}");
    assert_eq!(
        blank_gap_before(&output, "function devices()"),
        3,
        "{output}"
    );
    assert_eq!(blank_gap_before(&output, "name: string ="), 1, "{output}");
    assert_eq!(
        blank_gap_before(&output, "devices(): string"),
        2,
        "{output}"
    );
    assert_eq!(blank_gap_before(&output, "return this.name"), 3, "{output}");
    assert_eq!(blank_gap_before(&output, "label(): string"), 2, "{output}");
    assert_eq!(blank_gap_before(&output, "label2(): string"), 2, "{output}");
    assert_eq!(blank_gap_before(&output, "@State count"), 2, "{output}");
    assert_eq!(blank_gap_before(&output, "build()"), 2, "{output}");
    assert_eq!(
        lsp.format_with_style(path, &output, &options, Some(style), true)
            .unwrap(),
        output
    );

    // A zero maximum removes blank lines that the formatter would otherwise keep.
    let compact_style = LanguageStyle {
        keep_blank_lines_in_code: 0,
        blank_lines_after_imports: 0,
        blank_lines_around_class: 0,
        blank_lines_around_field: 0,
        blank_lines_around_method: 0,
        blank_lines_around_function: 0,
        blank_lines_around_field_in_interface: 0,
        blank_lines_around_method_in_interface: 0,
        blank_lines_around_field_in_struct: 0,
        blank_lines_around_method_in_struct: 0,
        ..style
    };
    let compact = lsp
        .format_with_style(path, source, &options, Some(compact_style), true)
        .unwrap();
    assert_eq!(
        blank_gap_before(&compact, "abstract class Devices"),
        0,
        "{compact}"
    );
    assert_eq!(
        blank_gap_before(&compact, "return this.name"),
        0,
        "{compact}"
    );
}

#[test]
fn arkts_spacing_style_is_wired_through_format_with_style() {
    use open_deveco_core::model::LanguageStyle;

    let lsp = LspManager::in_process();
    let options = EditorConfigOptions::default();
    let source = concat!(
        "function clamp(value: number) {\n",
        "  if (value > 0) {\n",
        "    return helper(value + 1);\n",
        "  }\n",
        "  return 0;\n",
        "}\n",
    );
    let base = LanguageStyle::default();
    let custom = LanguageStyle {
        space_before_declaration_parentheses: true,
        space_before_call_parentheses: true,
        space_before_control_parentheses: false,
        space_around_operators: false,
        space_before_left_brace: false,
        ..base
    };
    let arkts = Path::new("Index.ets");
    let off = lsp
        .format_with_style(arkts, source, &options, Some(base), true)
        .unwrap();
    let on = lsp
        .format_with_style(arkts, source, &options, Some(custom), true)
        .unwrap();
    assert!(off.contains("function clamp(value: number) {"), "{off}");
    assert!(off.contains("if (value > 0) {"), "{off}");
    assert!(off.contains("helper(value + 1)"), "{off}");
    assert!(on.contains("function clamp (value: number){"), "{on}");
    assert!(on.contains("if(value>0){"), "{on}");
    assert!(on.contains("helper (value+1)"), "{on}");
    assert_eq!(
        lsp.format_with_style(arkts, &on, &options, Some(custom), true)
            .unwrap(),
        on
    );

    let typescript = Path::new("Index.ts");
    let ts_off = lsp
        .format_with_style(typescript, source, &options, Some(base), true)
        .unwrap();
    let ts_on = lsp
        .format_with_style(typescript, source, &options, Some(custom), true)
        .unwrap();
    assert_eq!(ts_off, ts_on);
}
