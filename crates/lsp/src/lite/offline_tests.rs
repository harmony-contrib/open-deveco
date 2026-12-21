use super::*;
use crate::text::position_at;
use open_deveco_core::{CoreError, DiagnosticSeverity, LspService, ToolchainSettings};
use std::fs;

fn at(text: &str, word: &str) -> TextPosition {
    position_at(text, text.find(word).unwrap() + 1)
}

#[test]
fn hml_templates_are_not_html_and_hover_uses_the_original_utf16_ranges() {
    let lsp = LspManager::in_process();
    let path = Path::new("card.hml");
    let markup = r#"<div><!-- {{ignored --><text if="{{ a < b && b > 0 }}">{{"}}"}}🌷</text><image src="icon.png" /></div>"#;
    let rows = lsp.lint_document(path, markup).unwrap();
    assert!(rows.is_empty(), "{rows:?}");
    for (word, expected) in [("image", "src"), ("if", "Conditional"), ("a <", "binding")] {
        let hover = lsp.hover(path, markup, at(markup, word)).unwrap().unwrap();
        assert!(hover.contents.contains(expected), "{}", hover.contents);
        assert_eq!(
            hover.range.unwrap().start,
            position_at(markup, markup.find(word).unwrap())
        );
    }
    assert!(
        lsp.hover(path, markup, at(markup, "ignored"))
            .unwrap()
            .is_none()
    );
    let css = "/* width */\n.title { width: 40px; color: #fff; }";
    for word in ["title", "color"] {
        let hover = lsp
            .hover(Path::new("card.css"), css, at(css, word))
            .unwrap()
            .unwrap();
        assert!(hover.contents.contains(word) && hover.contents.contains("CSS"));
        assert_eq!(
            hover.range.unwrap().start,
            position_at(css, css.find(word).unwrap())
        );
    }
    assert!(
        lsp.hover(Path::new("card.css"), css, at(css, "width"))
            .unwrap()
            .is_none()
    );
}

#[test]
fn malformed_markup_and_styles_are_reported_and_never_automatically_rewritten() {
    let lsp = LspManager::in_process();
    for (file, text, code) in [
        ("card.hml", "<div><text>x</div>", "hml."),
        ("card.hml", "<text>🌷 {{name</text>", "hml.binding"),
        (
            "card.hml",
            "<text id='a' id='b' />",
            "hml.duplicate-attribute",
        ),
        ("card.css", ".title { color: red;", "css.syntax"),
        ("card.css", ".title { color: ; }", "css.syntax"),
    ] {
        let path = Path::new(file);
        let rows = lsp.lint_document(path, text).unwrap();
        assert!(
            rows.iter()
                .any(|row| row.code.as_deref().is_some_and(|s| s.starts_with(code))),
            "{text} {rows:?}"
        );
        assert!(rows.iter().all(|d| d.severity == DiagnosticSeverity::Error
            && d.range.is_some()
            && d.file == path));
        if code == "hml.binding" {
            let binding = rows
                .iter()
                .find(|d| d.code.as_deref() == Some(code))
                .unwrap();
            assert_eq!(
                binding.range.unwrap().start,
                position_at(text, text.find("{{").unwrap())
            );
        }
        assert!(matches!(
            lsp.format_snapshot(path, text),
            Err(CoreError::InvalidInput(_))
        ));
    }
}

#[test]
fn hml_component_alias_and_css_imports_resolve_live_files_through_a_cycle() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let pages = root.join("pages");
    fs::create_dir_all(&pages).unwrap();
    let page = pages.join("page.hml");
    let template = root.join("card.hml");
    let style = page.with_extension("css");
    let common = root.join("common.css");
    let other = root.join("palette.css");
    let markup =
        r#"<element name="mini-card" src="../card.hml" /><div><mini-card class="accent"/></div>"#;
    let css = "/* @import 'absent.css'; */\n@import url('../common.css');";
    let lsp = LspManager::in_process();
    lsp.configure_workspace(root, &ToolchainSettings::default());
    fs::write(&template, "<text>content</text>").unwrap();
    fs::write(&style, css).unwrap();
    fs::write(&common, "@import 'palette.css';").unwrap();
    fs::write(&other, ".obsolete {color: red;}").unwrap();
    let live = "@import 'common.css';\n.accent {color: blue;}";
    lsp.open_document(&other, LanguageId::Css, live).unwrap();
    for cursor in [
        at(markup, "card.hml"),
        position_at(markup, markup.rfind("mini-card").unwrap()),
    ] {
        let link = lsp.goto_definition(&page, markup, cursor).unwrap().unwrap();
        assert_eq!(link.file, template);
    }
    let link = lsp
        .goto_definition(&style, css, at(css, "common.css"))
        .unwrap()
        .unwrap();
    assert_eq!(link.file, common);
    assert!(
        lsp.goto_definition(&style, css, at(css, "absent.css"))
            .unwrap()
            .is_none()
    );
    let cursor = at(markup, "accent");
    let link = lsp.goto_definition(&page, markup, cursor).unwrap().unwrap();
    assert_eq!(link.file, other);
    assert_eq!(
        link.range.start,
        position_at(live, live.find("accent").unwrap())
    );
    let items = lsp.complete(&page, markup, cursor).unwrap();
    assert!(items.iter().any(|i| i.label == "accent"));
    assert!(items.iter().all(|i| i.label != "obsolete"));
    assert!(
        lsp.goto_definition(&page, &markup.replace("accent", "unused"), cursor)
            .unwrap()
            .is_none()
    );
}

#[test]
fn traversal_external_links_and_symlinks_are_not_navigation_targets() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("project");
    fs::create_dir_all(&root).unwrap();
    let file = root.join("p.css");
    fs::write(temp.path().join("outside.css"), ".other {}").unwrap();
    let lsp = LspManager::in_process();
    lsp.configure_workspace(&root, &ToolchainSettings::default());
    #[cfg(unix)]
    std::os::unix::fs::symlink(temp.path(), root.join("alias")).unwrap();
    for value in [
        "../outside.css",
        "https://example.org/a.css",
        "file:///outside.css",
        "alias/outside.css",
        "{{dst}}.css",
        "/outside.css",
    ] {
        let text = format!("@import '{value}';");
        assert!(
            lsp.goto_definition(&file, &text, at(&text, value))
                .unwrap()
                .is_none(),
            "{value}"
        );
    }
    let outside = temp.path().join("outside.hml");
    lsp.open_document(&outside, LanguageId::Hml, "<div/>")
        .unwrap();
    let text = "<element name='other' src='../outside.hml' />";
    assert!(
        lsp.goto_definition(&root.join("page.hml"), text, at(text, "outside"))
            .unwrap()
            .is_none()
    );
}

#[test]
fn workspace_scans_check_unsaved_lite_documents() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("sample.css");
    fs::write(&path, ".title { color: red; }").unwrap();
    let lsp = LspManager::in_process();
    lsp.configure_workspace(temp.path(), &ToolchainSettings::default());
    lsp.open_document(&path, LanguageId::Css, ".title {")
        .unwrap();
    let rows = lsp.lint_workspace(temp.path()).unwrap();
    assert!(
        rows.iter()
            .any(|d| d.file == path && d.code.as_deref() == Some("css.syntax"))
    );
    lsp.close_document(&path).unwrap();
    assert!(lsp.lint_workspace(temp.path()).unwrap().is_empty());
}

#[test]
fn css_empty_value_diagnostics_stop_at_declaration_boundaries() {
    let lsp = LspManager::in_process();
    let file = Path::new("page.css");
    let style = ".ok { content: 'color: ;'; } /* width: ; */\n.bad { color: ; width: 2px; } .next { color: blue }";
    let issues = lsp.lint_document(file, style).unwrap();
    assert_eq!(issues.len(), 1, "{issues:?}");
    let start = style.find("color: ; width").unwrap();
    assert_eq!(issues[0].range, Some(range_of(style, &(start..start + 5))));
    for malformed in [
        ".bad { color: /* red */ ; } .next { color: blue; }",
        ".bad { margin: !important; }",
        ".bad { color: } .next { color: blue }",
    ] {
        let issues = lsp.lint_document(file, malformed).unwrap();
        assert!(
            issues
                .iter()
                .any(|d| d.code.as_deref() == Some("css.syntax")),
            "{malformed}: {issues:?}"
        );
        assert!(lsp.format_snapshot(file, malformed).is_err());
    }
    for valid in [
        ".a { color: /* red */ blue !important; } .b { content: ''; }",
        ".a { --blank: ; --value: 20px; width: var(--value) }",
        ".a { content: 'margin: ;'; } /* color: ; */ .b:hover { opacity: 0; }",
    ] {
        let issues = lsp.lint_document(file, valid).unwrap();
        assert!(issues.is_empty(), "{valid}: {issues:?}");
    }
}
