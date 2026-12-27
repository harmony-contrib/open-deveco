use super::*;
use open_deveco_core::{LspService, plugin::Response};

#[derive(Default)]
struct MockHost(RwLock<Arc<Catalog>>);

impl MockHost {
    fn new() -> Self {
        let language = Language {
            id: "demo".into(),
            plugin_id: "example.demo-tools".into(),
            extensions: vec!["demo".into(), "ets".into()],
            filenames: vec!["DemoFile".into()],
            keywords: vec!["define".into()],
            snippets: BTreeMap::from([("fn".into(), "function demo() {}".into())]),
            providers: [
                "completion",
                "diagnostics",
                "hover",
                "format",
                "rename",
                "definition",
            ]
            .into_iter()
            .map(String::from)
            .collect(),
            grammar: "arkts".into(),
            queries: open_deveco_core::plugin::GrammarQueries {
                highlights: "(identifier) @type".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        Self(RwLock::new(Arc::new(Catalog {
            generation: 1,
            languages: vec![language],
            ..Default::default()
        })))
    }
}

impl PluginService for MockHost {
    fn catalog(&self) -> Arc<Catalog> {
        self.0.read().unwrap().clone()
    }

    fn invoke(&self, request: Request) -> Result<Response, String> {
        assert_eq!(request.generation, 1);
        assert_eq!(request.language, "demo");
        if request.kind == "semanticTokens" {
            assert!(request.target.is_empty());
            assert_eq!(request.data["legend"]["tokenTypes"][15], "keyword");
        } else {
            assert_eq!(request.target, "sample.DEMO");
        }
        assert_eq!(request.data["textDocument"]["uri"], DOCUMENT_URI);
        let range = json!({"start":{"line":0,"character":0}, "end":{"line":0,"character":1}});
        let data = match request.kind.as_str() {
            "completion" => json!({"items":[{"label":"hello", "kind":3}]}),
            "semanticTokens" => json!([{"start":0, "end":3, "scope":"type"}]),
            "documentSymbol" => json!([{
                "name":"Foo","kind":5,"range":range, "selectionRange":range,
                "children":[{"name":"run","kind":6,"range":{
                    "start":{"line":1,"character":0}, "end":{"line":1,"character":3}
                }}]
            }]),
            "diagnostics" => json!([{"range": range, "message":"todo", "severity":2}]),
            "hover" => json!({"contents":{"kind":"markdown","value":"demo!"}}),
            "format" => Value::String(request.text.trim().into()),
            "definition" => json!({"uri":DOCUMENT_URI,"range":range}),
            "rename" => {
                let uri = if request.data["newName"] == "bad" {
                    "file:///other"
                } else {
                    DOCUMENT_URI
                };
                json!({"changes":{(uri):[{"range":range,"newText":"good"}]}})
            }
            _ => panic!("undeclared provider called"),
        };
        Ok(Response {
            data,
            ..Default::default()
        })
    }
}

#[test]
fn plugin_language_and_provider_contracts() {
    let host = Arc::new(MockHost::new());
    let manager = LspManager::with_plugins(host.clone());
    let path = Path::new("project/sample.DEMO");
    assert_eq!(
        manager.infer_language(Path::new("Example.ets")),
        LanguageId::ArkTs
    );
    assert_eq!(
        manager.infer_language(Path::new("mod.mjs")),
        LanguageId::TypeScript
    );
    assert_eq!(
        manager.infer_language(Path::new("DemoFile")),
        LanguageId::Plugin
    );
    assert_eq!(manager.infer_language(path), LanguageId::Plugin);
    manager
        .open_document(path, LanguageId::Plugin, "todo ")
        .unwrap();
    let pos = TextPosition::default();
    let completions = manager.complete(path, "todo ", pos).unwrap();
    assert_eq!(completions[0].label, "hello");
    assert_eq!(completions[1].kind, CompletionKind::Snippet);
    assert_eq!(completions[2].kind, CompletionKind::Keyword);
    let diagnostics = manager.lint_document(path, "todo ").unwrap();
    assert_eq!(diagnostics[0].file, path);
    assert_eq!(diagnostics[0].line, 1);
    assert_eq!(
        manager.hover(path, "todo ", pos).unwrap().unwrap().contents,
        "demo!"
    );
    assert_eq!(manager.format_document(path, "todo ").unwrap(), "todo");
    assert_eq!(
        manager
            .goto_definition(path, "todo ", pos)
            .unwrap()
            .unwrap()
            .file,
        path
    );
    assert!(manager.rename(path, "todo ", pos, "bad").is_err());
    assert_eq!(
        manager
            .rename(path, "todo ", pos, "good")
            .unwrap()
            .unwrap()
            .file_edits[0]
            .file,
        path
    );
    let stale = manager.plugin_document(path, "todo ").unwrap();
    *host.0.write().unwrap() = Arc::new(Catalog {
        generation: 2,
        ..Default::default()
    });
    assert!(stale.complete(pos).is_err());
    assert_eq!(manager.infer_language(path), LanguageId::PlainText);
    assert_eq!(
        manager.format_document(path, "todo "),
        Err(CoreError::UnsupportedFormatting(LanguageId::PlainText))
    );
    assert!(manager.lint_document(path, "todo ").unwrap().is_empty());
    assert!(manager.complete(path, "todo ", pos).unwrap().is_empty());
}

#[test]
fn server_requires_absolute_host_mapping_and_both_ids() {
    let host = Arc::new(MockHost::new());
    let mut next = host.catalog().as_ref().clone();
    next.languages[0].server = true;
    *host.0.write().unwrap() = Arc::new(next);
    let manager = LspManager::with_plugins(host);
    assert!(
        manager
            .register_language_server("example.demo-tools", "demo", "relative".into(), vec![])
            .is_err()
    );
    manager
        .register_language_server(
            "different.owner",
            "demo",
            std::env::current_exe().unwrap(),
            vec![],
        )
        .unwrap();
    assert!(
        manager
            .plugin_document(Path::new("sample.DEMO"), "")
            .unwrap()
            .extension_server()
            .is_none()
    );
}

#[test]
fn guest_grammar_outline_and_search_follow_open_document_snapshots() {
    let host = Arc::new(MockHost::new());
    {
        let mut catalog = host.0.write().unwrap();
        let language = &mut Arc::get_mut(&mut *catalog).unwrap().languages[0];
        language.grammar.clear();
        language.queries.highlights.clear();
        language
            .providers
            .extend(["semanticTokens".to_owned(), "documentSymbol".to_owned()]);
    }
    let manager = LspManager::with_plugins(host.clone());
    let path = Path::new("project/sample.DEMO");
    let text = "Foo\nrun";
    manager
        .open_document(path, LanguageId::Plugin, text)
        .unwrap();
    let outline = manager.document_symbols(path, text).unwrap();
    assert_eq!((outline[0].line, outline[0].depth), (1, 0));
    assert_eq!((outline[1].line, outline[1].depth), (2, 1));
    let matches = manager.workspace_symbols("Ru").unwrap();
    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0].kind, CompletionKind::Method);
    assert_eq!(matches[0].container.as_deref(), Some("Foo"));
    assert_eq!(matches[0].file, path);
    manager
        .change_document(path, LanguageId::Plugin, "")
        .unwrap();
    // Even a late result for a previous snapshot cannot repopulate search.
    manager.document_symbols(path, text).unwrap();
    assert!(manager.workspace_symbols("").unwrap().is_empty());
    manager
        .open_document(path, LanguageId::Plugin, text)
        .unwrap();
    manager.document_symbols(path, text).unwrap();
    assert_eq!(manager.workspace_symbols("").unwrap().len(), 2);
    manager.close_document(path).unwrap();
    assert!(manager.workspace_symbols("").unwrap().is_empty());
    manager
        .open_document(path, LanguageId::Plugin, text)
        .unwrap();
    manager.document_symbols(path, text).unwrap();
    *host.0.write().unwrap() = Arc::new(Catalog {
        generation: 2,
        ..Default::default()
    });
    assert!(manager.workspace_symbols("").unwrap().is_empty());
}

#[derive(Default)]
struct WorkspaceHost {
    index: bool,
}

impl PluginService for WorkspaceHost {
    fn catalog(&self) -> Arc<Catalog> {
        Arc::new(Catalog {
            generation: 1,
            languages: vec![Language {
                id: "demo".into(),
                plugin_id: "example.demo-tools".into(),
                extensions: vec!["demo".into()],
                providers: vec![
                    "rename".into(),
                    "references".into(),
                    "definition".into(),
                    "documentSymbol".into(),
                ],
                workspace: true,
                index_workspace: self.index,
                ..Default::default()
            }],
            ..Default::default()
        })
    }

    fn invoke(&self, req: Request) -> Result<Response, String> {
        assert!(req.target.is_empty());
        if req.kind == "documentSymbol" {
            assert!(self.index);
            assert!(req.data.get("workspaceDocuments").is_none());
            let name = req.text.split_whitespace().next().unwrap();
            return Ok(Response {
                data: json!([{"name":name,"kind":13,"range":{
                    "start":{"line":0,"character":0},"end":{"line":0,"character":1}
                }}]),
                ..Default::default()
            });
        }
        assert_eq!(req.text, "x()");
        assert_eq!(req.data["textDocument"]["uri"], DOCUMENT_URI);
        let docs = req.data["workspaceDocuments"].as_array().unwrap();
        assert_eq!(docs.len(), 1);
        let sibling = &docs[0];
        assert_eq!(sibling["text"], "x = 1");
        let uri = sibling["uri"].as_str().unwrap();
        assert!(uri.starts_with("open-deveco:document-"));
        assert!(!req.data.to_string().contains("demo"));
        let range = json!({"start":{"line":0,"character":0},"end":{"line":0,"character":1}});
        let patch = json!({"range":range, "newText":"new"});
        let data = match req.kind.as_str() {
            "definition" => json!({"targetUri":uri,"targetSelectionRange":range}),
            "references" => json!([{"uri":DOCUMENT_URI,"range":range},{"uri":uri,"range":range}]),
            "rename" => {
                let mut changes = json!([
                    {"textDocument":req.data["textDocument"],"edits":[patch]},
                    {"textDocument":{"uri":uri,"version":sibling["version"]},"edits":[patch]}
                ]);
                match req.data["newName"].as_str().unwrap() {
                    "foreign" => changes[1]["textDocument"]["uri"] = json!("file:///other"),
                    "stale" => changes[1]["textDocument"]["version"] = json!(-1),
                    "broken" => changes[1]["edits"][0]["range"] = Value::Null,
                    "overlap" => changes[1]["edits"] = json!([patch, patch]),
                    "delete" => changes[1] = json!({"kind":"delete","uri":uri}),
                    _ => {}
                }
                json!({"documentChanges":changes})
            }
            _ => panic!("unexpected request"),
        };
        Ok(Response {
            data,
            ..Default::default()
        })
    }
}

#[test]
fn workspace_callbacks_are_opaque_scoped_and_revision_checked() {
    use open_deveco_core::ToolchainSettings;
    let base = std::env::temp_dir().join(format!("ode-plugin-workspace-{}", std::process::id()));
    let root = base.join("root");
    std::fs::create_dir_all(&root).unwrap();
    let main = root.join("main.demo");
    let peer = root.join("peer.demo");
    let external = base.join("external.demo");
    let manager = LspManager::with_plugins(Arc::new(WorkspaceHost::default()));
    manager.configure_workspace(&root, &ToolchainSettings::default());
    for (path, content) in [
        (&main, "x()"),
        (&peer, "x = 1"),
        (&external, "outside"),
        (&root.join("app.ets"), "builtin"),
    ] {
        std::fs::write(path, "disk content").unwrap();
        manager
            .open_document(path, LanguageId::Plugin, content)
            .unwrap();
    }
    #[cfg(unix)]
    {
        let link = root.join("escaped.demo");
        std::os::unix::fs::symlink(&external, &link).unwrap();
        manager
            .open_document(&link, LanguageId::Plugin, "outside")
            .unwrap();
    }
    let pos = TextPosition::default();
    assert_eq!(
        manager
            .goto_definition(&main, "x()", pos)
            .unwrap()
            .unwrap()
            .file,
        peer
    );
    let references = manager.references(&main, "x()", pos, true).unwrap();
    assert_eq!(references[0].file, main);
    assert_eq!(references[1].file, peer);
    for bad in ["foreign", "stale", "broken", "overlap", "delete"] {
        assert!(manager.rename(&main, "x()", pos, bad).is_err(), "{bad}");
    }
    let edit = manager.rename(&main, "x()", pos, "new").unwrap().unwrap();
    assert_eq!(edit.file_edits.len(), 2);
    manager.validate_workspace_edit(&edit).unwrap();
    manager
        .change_document(&peer, LanguageId::Plugin, "x = 2")
        .unwrap();
    assert!(manager.validate_workspace_edit(&edit).is_err());
    manager.close_document(&peer).unwrap();
    manager
        .open_document(&peer, LanguageId::Plugin, "x = 1")
        .unwrap();
    assert!(manager.validate_workspace_edit(&edit).is_err());
    assert_eq!(std::fs::read_to_string(&peer).unwrap(), "disk content");
    std::fs::remove_dir_all(base).unwrap();
}

#[test]
fn disk_symbols_and_refactoring_require_grants_and_revalidate_the_file_set() {
    use open_deveco_core::ToolchainSettings;
    let base = std::env::temp_dir().join(format!("ode-index-{}", std::process::id()));
    let root = base.join("root");
    std::fs::create_dir_all(&root).unwrap();
    let main = root.join("main.demo");
    let peer = root.join("peer.demo");
    let files = vec![
        main.clone(),
        peer.clone(),
        base.join("outside.demo"),
        root.join(".private.demo"),
        root.join("main.ets"),
    ];
    for file in &files {
        std::fs::write(file, "secret").unwrap();
    }
    std::fs::write(&peer, "x = 1").unwrap();
    #[cfg(unix)]
    let files = {
        let link = root.join("alias.demo");
        std::os::unix::fs::symlink(&peer, &link).unwrap();
        let mut files = files;
        files.push(link);
        files
    };
    let unprivileged = LspManager::with_plugins(Arc::new(WorkspaceHost::default()));
    unprivileged.configure_workspace(&root, &ToolchainSettings::default());
    unprivileged.set_workspace_files(&root, files.clone());
    assert_eq!(unprivileged.index_workspace().unwrap(), 0);

    let manager = LspManager::with_plugins(Arc::new(WorkspaceHost { index: true }));
    manager.configure_workspace(&root, &ToolchainSettings::default());
    manager
        .open_document(&main, LanguageId::Plugin, "x()")
        .unwrap();
    manager.set_workspace_files(&root, files.clone());
    manager.index_workspace().unwrap();
    assert!(manager.workspace_symbols("secret").unwrap().is_empty());
    assert_eq!(manager.workspace_symbols("x").unwrap()[0].file, peer);
    let pos = TextPosition::default();
    assert_eq!(
        manager
            .goto_definition(&main, "x()", pos)
            .unwrap()
            .unwrap()
            .file,
        peer
    );
    assert_eq!(
        manager.references(&main, "x()", pos, true).unwrap().len(),
        2
    );
    let edit = manager.rename(&main, "x()", pos, "new").unwrap().unwrap();
    assert!(edit.snapshot.as_ref().unwrap().documents[&peer].0 < 0);
    manager.validate_workspace_edit(&edit).unwrap();
    std::fs::write(&peer, "y = 1").unwrap();
    assert!(manager.validate_workspace_edit(&edit).is_err());
    manager.set_workspace_files(&root, files);
    assert!(manager.workspace_symbols("x").unwrap().is_empty());
    manager.index_workspace().unwrap();
    assert_eq!(manager.workspace_symbols("y").unwrap()[0].file, peer);
    std::fs::write(&peer, "x = 1").unwrap();
    assert!(manager.validate_workspace_edit(&edit).is_err());
    manager.refresh_plugins();
    assert!(manager.workspace_symbols("y").unwrap().is_empty());
    std::fs::remove_dir_all(base).unwrap();
}

#[test]
fn plugin_server_registry_shares_multi_language_binding_and_filters_code_actions() {
    use open_deveco_core::{
        CodeLabel, CodeLabelRange, CodeLabelSpan, PluginLspProvider, PluginLspServerSpec,
    };

    struct StaticProvider(Vec<PluginLspServerSpec>);
    impl PluginLspProvider for StaticProvider {
        fn language_servers(&self, _catalog: &Catalog) -> Vec<PluginLspServerSpec> {
            self.0.clone()
        }
    }

    let catalog = Arc::new(Catalog {
        generation: 7,
        languages: vec![Language {
            plugin_id: "demo.multi".into(),
            id: "alpha".into(),
            name: "Alpha".into(),
            extensions: vec!["alpha".into()],
            ..Default::default()
        }],
        ..Default::default()
    });
    let spec = PluginLspServerSpec {
        plugin_id: "demo.multi".into(),
        server_name: "multi-lsp".into(),
        display_name: "Multi LSP".into(),
        languages: vec!["Alpha".into(), "TypeScript".into(), "TSX".into()],
        language_ids: BTreeMap::from([
            ("Alpha".into(), "alpha-wire".into()),
            ("TSX".into(), "typescriptreact".into()),
        ]),
        code_action_kinds: Some(vec!["quickfix".into()]),
    };
    let registry =
        crate::registry::Registry::build_with_servers(catalog.clone(), vec![spec.clone()]);
    assert_eq!(registry.servers.len(), 1);
    let alpha_chain = registry.chain(
        Path::new("demo.alpha"),
        LanguageId::Plugin,
        crate::registry::Method::Completion,
    );
    let ts_chain = registry.chain(
        Path::new("index.ts"),
        LanguageId::TypeScript,
        crate::registry::Method::Completion,
    );
    let tsx_chain = registry.chain(
        Path::new("App.tsx"),
        LanguageId::TypeScript,
        crate::registry::Method::Completion,
    );
    assert!(
        alpha_chain
            .iter()
            .any(|b| b.source == crate::registry::Source::PluginServer(0))
    );
    assert!(
        ts_chain
            .iter()
            .any(|b| b.source == crate::registry::Source::PluginServer(0))
    );
    assert!(
        tsx_chain
            .iter()
            .any(|b| b.source == crate::registry::Source::PluginServer(0))
    );
    assert_eq!(
        spec.wire_language_id(Some("Alpha"), Some("alpha"), "alpha"),
        "alpha-wire"
    );
    assert_eq!(
        spec.wire_language_id(Some("TSX"), Some("typescriptreact"), "typescript"),
        "typescriptreact"
    );

    let label = CodeLabel {
        code: "fn demo(x: i32)".into(),
        spans: vec![
            CodeLabelSpan::Literal {
                text: "fn ".into(),
                highlight_name: Some("keyword".into()),
            },
            CodeLabelSpan::Literal {
                text: "demo".into(),
                highlight_name: Some("title".into()),
            },
            CodeLabelSpan::CodeRange(CodeLabelRange { start: 7, end: 15 }),
        ],
        filter_range: CodeLabelRange { start: 3, end: 7 },
    };
    assert_eq!(label.text(), "fn demo(x: i32)");
    assert_eq!(label.filter_text().as_deref(), Some("demo"));

    let _ = StaticProvider(vec![spec]);
}
