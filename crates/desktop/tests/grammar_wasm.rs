//! Exercise the installed parser through the actual desktop worker process.
//! See scripts/test-grammar.sh. No parser binary is checked into the repository.
use open_deveco_core::{PluginHighlight, SyntaxService, plugin::PluginService};
use open_deveco_plugin::PluginHost;
use open_deveco_syntax::SyntaxManager;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

const LANGUAGE: &str = "plugin:tree_notes";
const WASM: &str = "tree-sitter-tree-notes.wasm";

fn example() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/plugins/tree-notes")
}

fn syntax(host: &Arc<PluginHost>) -> SyntaxManager {
    SyntaxManager::new(host.clone()).with_worker(PathBuf::from(env!("CARGO_BIN_EXE_open-deveco")))
}

fn assert_scope(tokens: &[PluginHighlight], source: &str, expected: &str, scope: &str) {
    let offset = source.find(expected).expect("text appears in sample");
    let range = offset..offset + expected.len();
    assert!(
        tokens
            .iter()
            .any(|token| token.range == range && token.scope.split('.').next() == Some(scope)),
        "Missing {scope} for {expected:?} at {range:?}: {tokens:?}"
    );
}

#[test]
#[ignore = "run scripts/test-grammar.sh to generate the Tree-sitter module first"]
fn desktop_worker_parses_injections_structures_edits_and_revocation() {
    let profile = tempfile::tempdir().unwrap();
    let host = Arc::new(PluginHost::open(profile.path().to_owned()).unwrap());
    let source = example();
    let path = source.join("sample.tnotes");
    let text = fs::read_to_string(&path).unwrap();
    let id = host.install(&source).unwrap();
    assert!(host.catalog().language_for_path(&path).is_none());
    host.set_enabled(&id, true).unwrap();
    let active = host.catalog();
    assert_eq!(active.language_for_path(&path).unwrap().id, "tree_notes");
    let parser = syntax(&host);

    let tokens = parser.highlight(LANGUAGE, &text).unwrap();
    assert_scope(&tokens, &text, "group", "keyword");
    assert_scope(&tokens, &text, "应用", "type");
    assert_scope(&tokens, &text, "标题", "property");
    assert_scope(&tokens, &text, "2.5", "number");
    // The outer grammar treats the complete ArkTS body as opaque. This
    // capture requires parsing the injected text and shifting its byte range.
    assert_scope(&tokens, &text, "boolean", "type");
    let tree = parser.structure(LANGUAGE, &path, &text).unwrap();
    let nodes = parser.syntax_tree(LANGUAGE, &text).unwrap();
    assert!(nodes.iter().any(|n| n.field.as_deref() == Some("name")
        && &text[n.start..n.end] == "应用"
        && nodes[n.parent.unwrap() as usize].kind == "group"));
    assert_eq!(tree.brackets.len(), 2);
    assert_eq!(tree.indents.len(), 2);
    assert!(
        tree.textobjects
            .iter()
            .any(|r| r.kind == "entry.inside" && &text[r.range.clone()] == "2.5")
    );
    for start in [1, 5, 10] {
        assert!(
            tree.folds
                .iter()
                .any(|fold| fold.start_line == start && fold.end_line > start),
            "{:?}",
            tree.folds
        );
    }
    for name in ["应用", "标题", "enabled", "网络", "retries", "timeout"] {
        assert!(
            tree.outline.iter().any(|item| item.name == name),
            "{:?}",
            tree.outline
        );
        assert!(
            tree.symbols
                .iter()
                .any(|symbol| symbol.name == name && symbol.file == path),
            "{:?}",
            tree.symbols
        );
    }

    // Multiple snapshots in one long-lived worker. Include UTF-8 width and
    // line changes before both the nested group and the injection.
    let edited = text
        .replace("标题", "发布标题")
        .replace("欢迎", "你好 🌏")
        .replace("2.5", "12.75");
    let edited_tokens = parser.highlight(LANGUAGE, &edited).unwrap();
    assert_scope(&edited_tokens, &edited, "发布标题", "property");
    assert_scope(&edited_tokens, &edited, "12.75", "number");
    assert_scope(&edited_tokens, &edited, "boolean", "type");
    let shifted = format!("# Δ\n{edited}");
    let updated = parser.structure(LANGUAGE, &path, &shifted).unwrap();
    assert!(!updated.outline.iter().any(|item| item.name == "标题"));
    assert!(
        updated
            .symbols
            .iter()
            .any(|s| s.name == "发布标题" && s.range.start.line == 3)
    );
    assert!(updated.folds.iter().any(|fold| fold.start_line == 6));
    assert_eq!(parser.highlight(LANGUAGE, &text).unwrap(), tokens);

    host.set_enabled(&id, false).unwrap();
    assert!(host.catalog().language_for_path(&path).is_none());
    assert!(parser.syntax_tree(LANGUAGE, &text).is_err());
    assert!(host.grammar_bytes(active.generation, "tree_notes").is_err());
    if let Ok(tokens) = parser.highlight(LANGUAGE, &text) {
        assert!(
            tokens.is_empty(),
            "cached parser remained accessible after disable"
        );
    }
    if let Ok(tree) = parser.structure(LANGUAGE, &path, &text) {
        assert!(tree.folds.is_empty() && tree.outline.is_empty() && tree.symbols.is_empty());
    }
}

#[test]
#[ignore = "run scripts/test-grammar.sh to generate the Tree-sitter module first"]
fn failed_grammar_initialization_is_isolated_and_recoverable_on_reload() {
    let profile = tempfile::tempdir().unwrap();
    let host = Arc::new(PluginHost::open(profile.path().to_owned()).unwrap());
    let source = example();
    let draft = tempfile::tempdir().unwrap();
    fs::copy(
        source.join("extension.toml"),
        draft.path().join("extension.toml"),
    )
    .unwrap();
    fs::create_dir(draft.path().join("queries")).unwrap();
    for file in [
        "brackets.scm",
        "indents.scm",
        "textobjects.scm",
        "highlights.scm",
        "injections.scm",
        "outline.scm",
        "folds.scm",
    ] {
        let path = Path::new("queries").join(file);
        fs::copy(source.join(&path), draft.path().join(path)).unwrap();
    }
    // A core module without the required dynamic linking section or language export.
    fs::write(draft.path().join(WASM), b"\0asm\x01\0\0\0").unwrap();
    let id = host.install(draft.path()).unwrap();
    host.set_enabled(&id, true).unwrap();
    let parser = syntax(&host);
    let text = "group 示例 { number = 10 }";
    assert!(parser.highlight(LANGUAGE, text).is_err());
    fs::copy(source.join(WASM), draft.path().join(WASM)).unwrap();
    host.reload(&id).unwrap();
    assert_scope(
        &parser.highlight(LANGUAGE, text).unwrap(),
        text,
        "示例",
        "type",
    );
}
