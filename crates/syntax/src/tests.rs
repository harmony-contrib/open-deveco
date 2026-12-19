use super::*;

#[test]
fn incremental_structure_reports_and_recovers_from_syntax_errors() {
    let service = SyntaxManager::default();
    let path = Path::new("source.ts");
    for (source, expected) in [
        ("const value = 1;", false),
        ("const value = (;", true),
        ("const value = (5);", false),
    ] {
        let tree = service.structure("typescript", path, source).unwrap();
        assert_eq!(tree.has_syntax_errors, expected, "{source}");
    }
}

#[test]
fn every_bundled_parser_loads_without_a_language_server() {
    let service = SyntaxManager::default();
    let cases = [
        (
            "index.ets",
            "@Entry @Component struct Index { build() { Text('Hello') } }",
        ),
        ("main.ts", "let answer: number = 42;"),
        ("app.tsx", "let title = <Title/>;"),
        ("app.jsx", "const name = <p>Hello</p>;"),
        ("main.js", "const count = 42;"),
        ("main.c", "int main() { return 0; }"),
        ("main.cpp", "class Test {};"),
        (
            "IExample.idl",
            "interface OHOS.IExample { int Run([in] int value); }",
        ),
        ("math.taihe", "function sum(x: i32): i32;"),
        (
            "hello.cj",
            "@Interop[ArkTS] public func greet(): String { return \"世界\" }",
        ),
        ("CMakeLists.txt", "project(demo)"),
        ("lib.rs", "fn main() {}"),
        ("one.json", r#"{"count":1}"#),
        ("two.json5", "{ // comment\n title: 'Hello', }"),
        ("main.py", "def name(): pass"),
        ("main.go", "package main"),
        ("main.java", "class Test {}"),
        ("index.html", "<p>Hello</p>"),
        ("index.hml", r#"<text onclick="tap">{{title}}</text>"#),
        ("main.css", "body {color: red}"),
        ("main.sh", "echo 'hello'"),
        ("one.yaml", "name: foo"),
    ];
    let mut seen = vec![];
    let mut errors = vec![];
    for (path, text) in cases {
        let id = service.language_for_path(Path::new(path)).unwrap();
        seen.push(id);
        match service.highlight(id, text) {
            Ok(tokens) if !tokens.is_empty() => {}
            result => errors.push(format!("{id} {result:?}")),
        }
    }
    assert!(errors.is_empty(), "{errors:#?}");
    assert!(service.languages().iter().all(|name| seen.contains(name)));
}

#[test]
fn arkts_keeps_both_base_tokens_and_arkui_syntax_through_edits() {
    let service = SyntaxManager::default();
    for name in ["主页", "主项", "Index"] {
        let text = format!(
            "@Entry\n@Component\nstruct {name} {{\n build() {{\n Column() {{ Text('🦀') }}.padding(4)\n }}\n}}"
        );
        let tokens = service.highlight("arkts", &text).unwrap();
        for (token, scope) in [
            ("struct", "keyword"),
            ("Column", "constructor"),
            ("padding", "function.method"),
            ("'🦀'", "string"),
        ] {
            assert!(
                tokens
                    .iter()
                    .any(|s| &text[s.range.clone()] == token && s.scope == scope),
                "{tokens:?}"
            );
        }
        let structure = service
            .structure("arkts", Path::new("Page.ets"), &text)
            .unwrap();
        assert_eq!(structure.outline[0].name, name);
        assert_eq!(structure.symbols[1].container.as_deref(), Some(name));
        assert_eq!(structure.outline[1].depth, 1);
        assert!(!structure.folds.is_empty());
        assert!(
            structure
                .brackets
                .iter()
                .any(|(a, b)| &text[a.clone()] == "{" && &text[b.clone()] == "}")
        );
        assert!(!structure.indents.is_empty());
        assert!(
            structure
                .textobjects
                .iter()
                .any(|r| r.kind == "struct.around" && text[r.range.clone()].contains(name))
        );
    }
}

#[test]
fn html_injects_css_and_javascript_at_utf8_offsets() {
    let text = "<p>世界</p><script>const color = 42;</script><style>body {color: red}</style>";
    let tokens = SyntaxManager::default().highlight("html", text).unwrap();
    assert!(
        tokens
            .iter()
            .any(|t| &text[t.range.clone()] == "const" && t.scope == "keyword")
    );
    assert!(
        tokens
            .iter()
            .any(|t| &text[t.range.clone()] == "color" && t.scope == "property")
    );
}

#[test]
fn empty_and_failed_exclusive_semantic_providers_preserve_lower_priority_tokens() {
    use open_deveco_core::plugin::{Catalog, Request, Response};
    struct Host;
    impl PluginService for Host {
        fn catalog(&self) -> Arc<Catalog> {
            Arc::new(Catalog {
                generation: 1,
                languages: ["unused", "answer", "empty", "failed"]
                    .into_iter()
                    .enumerate()
                    .map(|(priority, id)| Language {
                        id: id.into(),
                        priority: priority as i32,
                        exclusive: true,
                        targets: vec!["arkts".into()],
                        providers: vec!["semanticTokens".into()],
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            })
        }
        fn invoke(&self, request: Request) -> Result<Response, String> {
            assert_eq!(request.data["language"], "arkts");
            match request.language.as_str() {
                "failed" => Err("provider failed".into()),
                "empty" => Ok(Response::default()),
                "answer" => Ok(Response {
                    data: serde_json::json!([{"start":4,"end":8,"scope":"variable.overlay"}]),
                    ..Default::default()
                }),
                _ => panic!("nonempty exclusive answer must stop dispatch"),
            }
        }
    }
    let service = SyntaxManager::new(Arc::new(Host));
    let tokens = service.highlight("arkts", "let name = 1;").unwrap();
    assert!(tokens.iter().any(|t| t.scope == "variable.overlay"));
    assert!(tokens.iter().any(|t| t.scope == "keyword"));
}

#[test]
fn arkts_incremental_import_edit_refreshes_tokens() {
    let service = SyntaxManager::default();
    let before = "import { common } from \"@kit.AbilityKit\";\nimport { KeyboardAvoidMode } from \"@kit.ArkUI\";\n";
    let after = "import { common } from \"@kit.AbilityKit\";\nimport { AbilityResult } from '@ohos.app.ability.common';\nimport { KeyboardAvoidMode } from \"@kit.ArkUI\";\n";
    let first = service.highlight("arkts", before).unwrap();
    assert!(first.iter().any(|s| &before[s.range.clone()] == "import"));
    let second = service.highlight("arkts", after).unwrap();
    assert!(
        second
            .iter()
            .any(|s| &after[s.range.clone()] == "AbilityResult"),
        "new import line missing tokens: {second:?}"
    );
    assert!(
        second
            .iter()
            .any(|s| &after[s.range.clone()] == "import" && s.scope.contains("keyword")),
        "{second:?}"
    );
}

#[test]
fn hml_highlights_bindings_and_event_handlers() {
    let text = r#"<text onclick="tap">{{title}}</text>"#;
    let tokens = SyntaxManager::default().highlight("hml", text).unwrap();
    for (word, scope) in [("tap", "function"), ("{{title}}", "variable")] {
        assert!(
            tokens
                .iter()
                .any(|s| &text[s.range.clone()] == word && s.scope == scope),
            "{tokens:?}"
        );
    }
}
