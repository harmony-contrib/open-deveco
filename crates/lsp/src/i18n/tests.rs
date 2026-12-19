use super::*;
use open_deveco_core::{DiagnosticSeverity, LspService};

fn fixture() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("code-linter.json5"), "{ruleSet:['i18n']}").unwrap();
    dir
}

fn file(root: &Path, qualifier: &str, name: &str, text: &str) -> PathBuf {
    let path = root
        .join("entry/src/main/resources")
        .join(qualifier)
        .join("element")
        .join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, text).unwrap();
    path
}

fn rows(lsp: &LspManager, path: &Path, source: &str) -> Vec<Diagnostic> {
    lsp.lint_document(path, source)
        .unwrap()
        .into_iter()
        .filter(|d| d.code.as_deref().is_some_and(|s| s.starts_with("@i18n/")))
        .collect()
}

#[test]
fn formatting_tracks_bindings_types_escapes_and_multiplicity() {
    use language::arguments;
    assert_eq!(arguments("%s %d %%"), arguments("%2$d %1$s"));
    assert_eq!(arguments("%1$.2f"), arguments("%.1f"));
    assert_ne!(arguments("%1$s %2$d"), arguments("%1$d %2$s"));
    assert_ne!(arguments("%1$s %1$s"), arguments("%1$s"));
    assert_ne!(arguments("%s %d"), arguments("%d %s"));
    assert_eq!(arguments("%%s %%d"), arguments("plain"));
}

#[test]
fn missing_and_redundant_actions_keep_comments_and_fix_the_current_buffer() {
    let dir = fixture();
    file(
        dir.path(),
        "base",
        "string.json",
        r#"{"string":[{"name":"share","value":"Share %1$s"},{"name":"stay","value":"Stay"}]}"#,
    );
    let source = "{\n  string:[\n    // Keep this label\n    {name:'stay',value:'留下'},\n    {name:'old',value:'过期'}\n  ]\n}";
    let path = file(dir.path(), "zh_CN", "resources.json5", source);
    let lsp = LspManager::in_process();
    let results = rows(&lsp, &path, source);
    assert_eq!(results.len(), 2);
    assert_eq!((results[0].line, results[0].column), (2, 3));
    assert_eq!((results[1].line, results[1].column), (5, 11));
    assert_eq!(results[1].severity, DiagnosticSeverity::Error);
    for row in &results {
        let actions = lsp.code_actions(&path, source, row.range.unwrap()).unwrap();
        let edit = actions.iter().find_map(|a| a.edit.as_ref()).unwrap();
        assert_eq!(edit.file_edits[0].file, path);
        let updated = TextEdit::apply_all(source, &edit.file_edits[0].edits).unwrap();
        assert!(updated.contains("// Keep this label"));
        assert!(
            !rows(&lsp, &path, &updated)
                .iter()
                .any(|d| d.code == row.code)
        );
    }
    let fixed = TextEdit::apply_all(source, &lsp.fix_document(&path, source).unwrap()).unwrap();
    assert!(fixed.contains("[TODO]"));
    assert!(fixed.contains("Share %1$s"));
    assert!(fixed.contains("留下"));
    assert!(rows(&lsp, &path, &fixed).is_empty());
    assert!(lsp.fix_document(&path, &fixed).unwrap().is_empty());
}

#[test]
fn cldr_arabic_requires_six_categories_chinese_only_other_and_english_two() {
    let dir = fixture();
    let base = r#"{"plural":[{"name":"n","value":[{"quantity":"one","value":"%d item"},{"quantity":"other","value":"%d items"}]}]}"#;
    file(dir.path(), "base", "plural.json", base);
    let data = r#"{"plural":[{"name":"n","value":[{"quantity":"other","value":"%d"}]}]}"#;
    let lsp = LspManager::in_process();
    for (lang, count) in [("ar", 6), ("en_US", 2), ("zh_CN", 1)] {
        let path = file(dir.path(), lang, "plural.json", data);
        let result = rows(&lsp, &path, data);
        if count == 1 {
            assert!(result.is_empty());
            continue;
        }
        assert_eq!(result.len(), 1);
        assert_eq!(
            result[0].code.as_deref(),
            Some("@i18n/quantity-translation")
        );
        let actions = lsp
            .code_actions(&path, data, result[0].range.unwrap())
            .unwrap();
        let updated =
            TextEdit::apply_all(data, &actions[0].edit.as_ref().unwrap().file_edits[0].edits)
                .unwrap();
        let json: serde_json::Value = serde_json::from_str(&updated).unwrap();
        assert_eq!(json["plural"][0]["value"].as_array().unwrap().len(), count);
        assert!(rows(&lsp, &path, &updated).is_empty());
    }
}

#[test]
fn scope_is_per_source_set_and_settings_control_hybrid_severity_and_terms() {
    let dir = fixture();
    let base = r#"{"string":[{"name":"greeting","value":"%s"}],"strarray":[{"name":"a","value":["%d","two"]}]}"#;
    file(dir.path(), "base", "data.json", base);
    let source = r#"{"string":[{"name":"greeting","value":"用户 Atlas %s"}],"strarray":[{"name":"a","value":["%s"]}]}"#;
    let path = file(dir.path(), "zh_CN", "data.json", source);
    file(dir.path(), "dark", "data.json", source);
    file(dir.path(), "landscape", "data.json", source);
    file(dir.path(), "en_US", "data.json", base);
    file(
        &dir.path().join("separate"),
        "base",
        "data.json",
        r#"{"string":[{"name":"other","value":"test"}]}"#,
    );
    let lsp = LspManager::in_process();
    let results = lsp.lint_workspace(dir.path()).unwrap();
    assert_eq!(results.len(), 3, "{results:?}");
    assert!(results.iter().all(|row| row.file == path));
    for expected in [
        "@i18n/hybrid-string",
        "@i18n/inconsistent-array-length",
        "@i18n/inconsistent-formatting-arguments",
    ] {
        assert!(results.iter().any(|d| d.code.as_deref() == Some(expected)));
    }
    let config = dir.path().join("code-linter.json5");
    fs::write(&config, "{}").unwrap();
    assert_eq!(rows(&lsp, &path, source).len(), 2);
    fs::write(
        &config,
        "{rules:{'@i18n/*':'off','@i18n/hybrid-string':['error',{allow:['Atlas']}]}}",
    )
    .unwrap();
    assert!(rows(&lsp, &path, source).is_empty());
    let error = rows(&lsp, &path, &source.replace("Atlas", "Welcome"));
    assert_eq!(error.len(), 1);
    assert_eq!(error[0].severity, DiagnosticSeverity::Error);
    fs::write(&config, "{ruleSet:['i18n'],ignore:['**/zh_CN/**']}").unwrap();
    assert!(lsp.lint_workspace(dir.path()).unwrap().is_empty());
}

#[test]
fn rtl_uses_arkts_syntax_and_locales_instead_of_matching_comments() {
    let dir = fixture();
    let root = dir.path();
    let source = "function page() { view.margin({ left: 2, right: 8 }).padding({ left: 3, right: 3 }).align(Alignment.Left); /* .align(Alignment.Right) */ }";
    let page = root.join("entry/src/main/Index.ets");
    fs::create_dir_all(page.parent().unwrap()).unwrap();
    fs::write(&page, source).unwrap();
    let lsp = LspManager::in_process();
    assert!(lsp.lint_workspace(root).unwrap().is_empty());
    file(root, "ar", "string.json", r#"{"string":[]}"#);
    let diagnostics = lsp.lint_workspace(root).unwrap();
    assert_eq!(diagnostics.len(), 6, "{diagnostics:?}");
    assert_eq!(rows(&lsp, &page, source).len(), 6);
    assert_eq!(
        diagnostics
            .iter()
            .filter(|row| row.code.as_deref() == Some("@i18n/padding-margin-symmetry"))
            .count(),
        1
    );
    assert!(
        rows(
            &lsp,
            &page,
            "view.margin({ start: 2, end: 8 }).align(Alignment.Start)"
        )
        .is_empty()
    );
    assert!(rows(&lsp, &page.with_extension("ts"), source).is_empty());
}

#[test]
fn incremental_changes_recompute_only_affected_keys_and_refresh_columns() {
    let dir = fixture();
    let base = r#"{"string":[{"name":"a","value":"%d"},{"name":"b","value":"%d"}]}"#;
    let origin = file(dir.path(), "base", "string.json", base);
    let source = base.replace("%d", "%s");
    let path = file(dir.path(), "en_US", "string.json", &source);
    let lsp = LspManager::in_process();
    let count = || {
        lsp.i18n
            .catalogs
            .lock()
            .unwrap()
            .values()
            .next()
            .unwrap()
            .lock()
            .unwrap()
            .evaluated
    };
    assert_eq!(rows(&lsp, &path, &source).len(), 2);
    assert_eq!(count(), 2);
    let update = format!("\n{}", source.replacen("%s", "%d", 1));
    let diagnostics = rows(&lsp, &path, &update);
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(diagnostics[0].line, 2);
    assert_eq!(count(), 3);
    assert_eq!(rows(&lsp, &path, &format!("\n{update}"))[0].line, 3);
    assert_eq!(count(), 3);
    lsp.open_document(&origin, open_deveco_core::LanguageId::Json5, &source)
        .unwrap();
    assert!(rows(&lsp, &path, &source).is_empty());
    assert!(lsp.lint_workspace(dir.path()).unwrap().is_empty());
    lsp.close_document(&origin).unwrap();
    fs::write(origin, "{").unwrap();
    assert!(rows(&lsp, &path, &source).is_empty());
    assert!(lsp.fix_document(&path, &source).unwrap().is_empty());
}

#[test]
fn generated_scope_includes_resource_changes_and_reports_only_touched_lines() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let lsp = LspManager::in_process();
    lsp.generate_lint_config(root).unwrap();
    let base = r#"{"string":[
    {"name":"one","value":"%d"},
    {"name":"two","value":"%d"}
    ]}"#;
    file(root, "base", "string.json", base);
    let source = base.replace("%d", "%s");
    let path = file(root, "zh_CN", "string.json", &source);
    let report = lsp.lint_workspace(root).unwrap();
    assert_eq!(
        report.iter().filter(|d| d.file == path).count(),
        2,
        "{report:?}"
    );
    let change = open_deveco_core::LintChange {
        relative_path: path.strip_prefix(root).unwrap().to_owned(),
        source,
        lines: std::iter::once(2..3).collect(),
    };
    let rows = lsp.lint_changes(root, &[change]).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].line, 3);
    assert_eq!(rows[0].file, path);
    assert_eq!(
        rows[0].code.as_deref(),
        Some("@i18n/inconsistent-formatting-arguments")
    );
}

#[test]
fn absent_element_file_uses_its_own_kind_and_keeps_the_source_value() {
    let dir = fixture();
    let data = r#"{"string":[{"name":"title","value":"Map","comment":"Navigation"}]}"#;
    let source = file(dir.path(), "base", "string.json", data);
    let color = r##"{"color":[{"name":"bg","value":"#ffffff"}]}"##;
    let target = file(dir.path(), "zh_CN", "color.json", color);
    file(dir.path(), "car", "color.json", color);
    file(dir.path(), "tv", "color.json", color);
    let lsp = LspManager::in_process();
    let results = lsp.lint_workspace(dir.path()).unwrap();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].file, source);
    let actions = lsp
        .code_actions(&source, data, results[0].range.unwrap())
        .unwrap();
    assert_eq!(actions[0].kind.as_deref(), Some("quickfix.i18n.create"));
    let edit = &actions[0].edit.as_ref().unwrap().file_edits[0];
    assert_eq!(edit.file, target.with_file_name("string.json"));
    let text = TextEdit::apply_all("", &edit.edits).unwrap();
    let json: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(json["string"][0]["comment"], "[TODO] Navigation");
    assert_eq!(json["string"][0]["value"], "Map");
    assert!(lsp.fix_document(&target, color).unwrap().is_empty());
    fs::write(&edit.file, &text).unwrap();
    assert!(lsp.lint_workspace(dir.path()).unwrap().is_empty());
}

#[test]
fn malformed_base_and_excluded_base_files_do_not_enable_removal() {
    let dir = fixture();
    let source = r#"{"string":[{"name":"name","value":"Hi"}]}"#;
    let file_path = file(dir.path(), "en_US", "string.json", source);
    let lsp = LspManager::in_process();
    for broken in [
        r#"{"string":null}"#,
        r#"{"string":[{}]}"#,
        r#"{"string":[{"name":"other"}]}"#,
    ] {
        file(dir.path(), "base", "string.json", broken);
        assert!(lsp.fix_document(&file_path, source).unwrap().is_empty());
    }
    file(dir.path(), "base", "string.json", source);
    file(dir.path(), "base", "other.json", r#"{"string":[]}"#);
    fs::write(
        dir.path().join("code-linter.json5"),
        "{ignore:['**/base/element/string.json']}",
    )
    .unwrap();
    assert!(rows(&lsp, &file_path, source).is_empty());
}
