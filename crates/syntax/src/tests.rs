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
        ("README.md", "# Title\n\nHello **world**.\n"),
        ("cjpm.toml", "[package]\nname = \"demo\"\n"),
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

#[test]
fn markdown_and_toml_highlight_inject_fold_and_outline() {
    let syntax = SyntaxManager::default();
    assert_eq!(
        syntax.language_for_path(Path::new("README.md")),
        Some("markdown")
    );
    assert_eq!(
        syntax.language_for_path(Path::new("cjpm.toml")),
        Some("toml")
    );
    assert_eq!(
        syntax.language_for_path(Path::new("Cargo.lock")),
        Some("toml")
    );

    let md = "# Title\n\nHello **world** and `code`.\n\n```rust\nfn main() {}\n```\n";
    let md_tokens = syntax
        .highlight("markdown", md)
        .expect("markdown highlight");
    assert!(!md_tokens.is_empty(), "expected markdown tokens");
    assert!(
        md_tokens
            .iter()
            .any(|t| t.scope.contains("keyword") || t.scope.contains("function")),
        "expected injected rust block tokens in {md_tokens:?}"
    );
    let md_struct = syntax
        .structure("markdown", Path::new("README.md"), md)
        .expect("markdown structure");
    assert!(!md_struct.folds.is_empty(), "expected markdown folds");
    assert!(
        md_struct.outline.iter().any(|s| s.name.contains("Title")),
        "expected markdown heading outline: {:?}",
        md_struct.outline
    );

    let toml = "[package]\nname = \"demo\"\nitems = [\n  1,\n  2,\n]\n";
    let toml_tokens = syntax.highlight("toml", toml).expect("toml highlight");
    assert!(!toml_tokens.is_empty(), "expected toml tokens");
    let toml_struct = syntax
        .structure("toml", Path::new("cjpm.toml"), toml)
        .expect("toml structure");
    assert!(!toml_struct.folds.is_empty(), "expected toml folds");
    assert!(
        toml_struct
            .outline
            .iter()
            .any(|s| s.name.contains("package")),
        "expected toml table outline: {:?}",
        toml_struct.outline
    );
}

#[test]
fn five_thousand_line_arkts_file_queries_and_subtrees_without_truncation() {
    use open_deveco_core::plugin::host::{
        SyntaxNodeAtOptions, SyntaxQueryOptions, SyntaxSubtreeOptions,
    };

    let mut source = String::with_capacity(320 * 1024);
    for i in 0..5200 {
        source.push_str(&format!("const v_{i}: number = {i}; // comment line {i}\n"));
    }
    let marker = "const targetTailArrow = (x: number): number => x + 1;\n";
    let marker_offset = source.len();
    source.push_str(marker);

    let syntax = SyntaxManager::default();
    // Legacy whole-tree serialization remains capped at 4096 nodes.
    assert!(
        syntax
            .syntax_tree("arkts", &source)
            .unwrap_err()
            .to_string()
            .contains("node or time limit")
    );

    // Host-side ranged .scm query operates accurately beyond line 5,000 without truncation.
    let tail_query = syntax
        .syntax_query(
            "arkts",
            &source,
            &SyntaxQueryOptions {
                query: "(identifier) @id (comment) @doc".into(),
                start: Some(marker_offset.saturating_sub(128)),
                end: Some(source.len()),
                include_unnamed: false,
                include_trivia: false,
                max_matches: Some(128),
            },
        )
        .expect("ranged query on 5200+ line ArkTS succeeds");
    assert!(!tail_query.truncated);
    assert!(tail_query.matches.iter().any(|m| {
        m.captures
            .iter()
            .any(|c| c.name == "id" && c.node.text.as_deref() == Some("targetTailArrow"))
    }));

    // Unnamed token lookup at `=>` on line 5201+.
    let arrow_offset = marker_offset + marker.find("=>").expect("arrow offset");
    let arrow_node = syntax
        .syntax_node_at(
            "arkts",
            &source,
            &SyntaxNodeAtOptions {
                offset: arrow_offset,
                include_unnamed: true,
                include_trivia: false,
            },
        )
        .expect("unnamed token lookup");
    assert!(!arrow_node.named);
    assert_eq!(arrow_node.text.as_deref(), Some("=>"));

    // Bounded subtree including unnamed tokens, comments, and whitespace trivia.
    let marker_end = marker_offset + marker.trim_end().len();
    let sub_with_trivia = syntax
        .syntax_subtree(
            "arkts",
            &source,
            &SyntaxSubtreeOptions {
                node_id: None,
                start: Some(marker_offset),
                end: Some(marker_end),
                depth: Some(6),
                include_unnamed: true,
                include_trivia: true,
                max_nodes: Some(256),
            },
        )
        .expect("subtree with trivia");
    assert!(sub_with_trivia.nodes.iter().any(|n| n.kind == "trivia"));
    assert!(
        sub_with_trivia
            .nodes
            .iter()
            .any(|n| !n.named && n.kind == "=>")
    );

    // Same subtree without unnamed tokens or trivia omits punctuation & trivia nodes.
    let sub_ast_only = syntax
        .syntax_subtree(
            "arkts",
            &source,
            &SyntaxSubtreeOptions {
                node_id: None,
                start: Some(marker_offset),
                end: Some(marker_end),
                depth: Some(6),
                include_unnamed: false,
                include_trivia: false,
                max_nodes: Some(256),
            },
        )
        .expect("ast subtree");
    assert!(!sub_ast_only.nodes.iter().any(|n| n.kind == "trivia"));
    assert!(!sub_ast_only.nodes.iter().any(|n| !n.named));
}

#[derive(Default)]
struct MockPluginHost(open_deveco_core::plugin::Catalog);
impl open_deveco_core::plugin::PluginService for MockPluginHost {
    fn catalog(&self) -> Arc<open_deveco_core::plugin::Catalog> {
        Arc::new(self.0.clone())
    }
}

#[test]
fn zed_outline_tasks_overrides_redactions_and_first_line_pattern_work() {
    use open_deveco_core::plugin::{Catalog, GrammarQueries, Language, PluginInfo};
    let catalog = Catalog {
        generation: 7,
        plugins: vec![PluginInfo {
            id: "zed.demo".into(),
            enabled: true,
            ..Default::default()
        }],
        languages: vec![Language {
            plugin_id: "zed.demo".into(),
            id: "demo_ts".into(),
            name: "DemoTS".into(),
            extensions: vec!["dts".into()],
            first_line_pattern: r"^#!.*\bdemo-runtime\b".into(),
            grammar: "typescript".into(),
            queries: GrammarQueries {
                // Zed outline.scm style: @context + @name + @item without #set! kind, plus standalone @annotation.
                outline: r#"
                    (function_declaration "function" @context name: (identifier) @name) @item
                    (class_declaration "class" @context name: (type_identifier) @name) @item
                    (decorator) @annotation
                "#
                .into(),
                // Zed tasks.scm style: @run + #set! tag / #set! tags
                tasks: r#"
                    ((function_declaration name: (identifier) @name) @run
                     (#set! tag "ts-run"))
                "#
                .into(),
                overrides: "(comment) @comment (string) @string".into(),
                redactions: "(string) @redact".into(),
                ..Default::default()
            },
            ..Default::default()
        }],
        ..Default::default()
    };
    let service = SyntaxManager::new(Arc::new(MockPluginHost(catalog)));
    let src = "function main() { return \"secret\"; }\nclass Widget {}\n// note\n";
    let tree = service
        .structure("plugin:demo_ts", Path::new("app.dts"), src)
        .unwrap();
    assert_eq!(tree.outline.len(), 2);
    assert_eq!(tree.outline[0].name, "main");
    assert_eq!(tree.outline[0].kind, "function");
    assert_eq!(tree.outline[1].name, "Widget");
    assert_eq!(tree.outline[1].kind, "class");
    assert_eq!(tree.runnables.len(), 1);
    assert_eq!(tree.runnables[0].kind, "ts-run");
    assert_eq!(tree.runnables[0].name, "main");
    assert!(tree.overrides.iter().any(|r| r.kind == "comment"));
    assert!(tree.overrides.iter().any(|r| r.kind == "string"));
    assert_eq!(tree.redactions.len(), 1);
    assert_eq!(&src[tree.redactions[0].clone()], "\"secret\"");

    assert_eq!(
        service.language_for_content(Path::new("bin/runner"), "#!/usr/bin/env demo-runtime\n"),
        Some("plugin:demo_ts".into())
    );
    assert_eq!(
        service.language_for_content(Path::new("bin/py"), "#!/usr/bin/env python3\nprint(1)\n"),
        Some("python".into())
    );
}

#[test]
fn cross_extension_injections_support_zed_captures_and_combined_blocks() {
    use open_deveco_core::plugin::{Catalog, GrammarQueries, Language, PluginInfo};
    let catalog = Catalog {
        generation: 9,
        plugins: vec![PluginInfo {
            id: "zed.bundle".into(),
            enabled: true,
            ..Default::default()
        }],
        languages: vec![
            Language {
                plugin_id: "zed.bundle".into(),
                id: "zed_html".into(),
                name: "ZedHTML".into(),
                extensions: vec!["zhtml".into()],
                grammar: "html".into(),
                queries: GrammarQueries {
                    // Use Zed's @language/@content plus #set! injection.combined across multiple <script> blocks.
                    injections: r#"
                        ((script_element
                          (raw_text) @content)
                         (#set! language "zed-script")
                         (#set! injection.combined))
                    "#
                    .into(),
                    ..Default::default()
                },
                ..Default::default()
            },
            Language {
                plugin_id: "zed.bundle".into(),
                id: "zed_ts".into(),
                name: "ZedTS".into(),
                code_fence_block_name: "zed-script".into(),
                extensions: vec!["zts".into()],
                grammar: "typescript".into(),
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let service = SyntaxManager::new(Arc::new(MockPluginHost(catalog)));
    // Split a function declaration across two separate <script> tags to verify #set! injection.combined
    // resolves another plugin language (`zed-script` -> `plugin:zed_ts`) and maps offsets accurately.
    let doc = "<script>function greet(x: number) {</script><p>hi</p><script>return x; }</script>";
    let tokens = service.highlight("plugin:zed_html", doc).unwrap();
    let fn_start = doc.find("function").unwrap();
    let ret_start = doc.find("return").unwrap();
    assert!(
        tokens
            .iter()
            .any(|t| t.range == (fn_start..fn_start + "function".len())
                && t.scope.contains("keyword")),
        "missing cross-extension keyword in first script fragment: {tokens:?}"
    );
    assert!(
        tokens
            .iter()
            .any(|t| t.range == (ret_start..ret_start + "return".len())
                && t.scope.contains("keyword")),
        "missing combined cross-extension keyword in second script fragment: {tokens:?}"
    );
}

fn lexical_class(
    ranges: &open_deveco_core::LexicalRanges,
    at: usize,
    needle: &str,
) -> (bool, bool) {
    ranges.classify(at..at + needle.len())
}

#[test]
fn lexical_ranges_cover_comments_strings_templates_and_unicode() {
    let service = SyntaxManager::default();
    let source = concat!(
        "const count = 1\n",
        "const label = \"count \\\"count\\\"\"\n",
        "// count\n",
        "/* count\n",
        " count */\n",
        "const tpl = `count ${count} count`\n",
        "const zh = \"计数\" // 计数\n",
        "const esc = \"count \\\"// count\\\"\"\n",
        "const multi = `count\n",
        "count`\n",
    );
    let ranges = service
        .lexical_ranges(Path::new("sample.ets"), source)
        .unwrap()
        .expect("arkts has a lexical scanner");
    let occurrences: Vec<usize> = source.match_indices("count").map(|(at, _)| at).collect();
    assert_eq!(occurrences.len(), 13);
    let classes: Vec<(bool, bool)> = occurrences
        .iter()
        .map(|&at| lexical_class(&ranges, at, "count"))
        .collect();
    assert_eq!(
        classes.iter().filter(|(c, s)| !c && !s).count(),
        2,
        "plain code: declaration and template interpolation"
    );
    assert_eq!(
        classes.iter().filter(|(c, _)| *c).count(),
        3,
        "line comment and both block comment lines"
    );
    assert_eq!(
        classes.iter().filter(|(_, s)| *s).count(),
        8,
        "plain strings, escaped quotes, string comment marker and templates"
    );
    assert_eq!(classes[0], (false, false));
    assert_eq!(classes[1], (false, true));
    assert_eq!(classes[2], (false, true));
    assert_eq!(classes[3], (true, false));
    assert_eq!(classes[4], (true, false));
    assert_eq!(classes[5], (true, false));
    assert_eq!(
        classes[6],
        (false, true),
        "template fragment before interpolation"
    );
    assert_eq!(classes[7], (false, false), "template interpolation is code");
    assert_eq!(
        classes[8],
        (false, true),
        "template fragment after interpolation"
    );
    assert_eq!(
        classes[11],
        (false, true),
        "escaped quote keeps string open"
    );
    assert_eq!(
        classes[12],
        (false, true),
        "comment marker inside string stays string"
    );

    let zh: Vec<usize> = source.match_indices("计数").map(|(at, _)| at).collect();
    assert_eq!(zh.len(), 2);
    assert_eq!(lexical_class(&ranges, zh[0], "计数"), (false, true));
    assert_eq!(lexical_class(&ranges, zh[1], "计数"), (true, false));

    let block_line = source.find("count\n count").unwrap();
    assert_eq!(
        lexical_class(&ranges, block_line, "count\n count"),
        (true, false),
        "multiline block comment match"
    );
    let template_line = source.find("count\ncount").unwrap();
    assert_eq!(
        lexical_class(&ranges, template_line, "count\ncount"),
        (false, true),
        "multiline template literal match"
    );
}

#[test]
fn lexical_ranges_use_textmate_scopes_and_report_unsupported_paths() {
    let service = SyntaxManager::default();
    assert!(
        service
            .lexical_ranges(Path::new("notes.txt"), "// count\n\"count\"")
            .unwrap()
            .is_none(),
        "plain text has no lexical language"
    );
    let source = "// 计数\nlet label = \"count\"\n";
    let ranges = service
        .lexical_ranges(Path::new("main.cj"), source)
        .unwrap()
        .expect("cangjie textmate grammar classifies comments and strings");
    let comment = source.find("计数").unwrap();
    assert_eq!(lexical_class(&ranges, comment, "计数"), (true, false));
    let string = source.find("count").unwrap();
    assert_eq!(lexical_class(&ranges, string, "count"), (false, true));
}
