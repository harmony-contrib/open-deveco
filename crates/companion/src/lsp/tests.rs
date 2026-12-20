use super::*;
use open_deveco_core::CompletionKind;
use std::sync::Mutex;

#[derive(Default)]
struct MockLsp(Mutex<Vec<(PathBuf, String)>>);
impl LspService for MockLsp {
    fn name(&self) -> &'static str {
        "mock"
    }
    fn open_document(&self, path: &Path, _: LanguageId, text: &str) -> CoreResult<()> {
        self.0
            .lock()
            .unwrap()
            .push((path.to_owned(), text.to_owned()));
        Ok(())
    }
    fn close_document(&self, path: &Path) -> CoreResult<()> {
        self.0
            .lock()
            .unwrap()
            .push((path.to_owned(), "closed".into()));
        Ok(())
    }
    fn lint_document(&self, _: &Path, _: &str) -> CoreResult<Vec<Diagnostic>> {
        Ok(vec![])
    }
    fn format_document(&self, path: &Path, text: &str) -> CoreResult<String> {
        use open_deveco_core::CoreError;
        match LanguageId::builtin(path) {
            Some(LanguageId::Rust) => Err(CoreError::MissingFormatter("rustfmt")),
            Some(LanguageId::Css) => Err(CoreError::UnsupportedFormatting(LanguageId::Css)),
            _ => Ok(text.trim().into()),
        }
    }
    fn hover(&self, _: &Path, text: &str, pos: TextPosition) -> CoreResult<Option<HoverInfo>> {
        Ok(Some(HoverInfo {
            contents: format!("{text}@{}", pos.column),
            range: None,
        }))
    }
    fn goto_definition(
        &self,
        path: &Path,
        _: &str,
        _: TextPosition,
    ) -> CoreResult<Option<LocationLink>> {
        Ok(Some(LocationLink {
            file: path.with_file_name("target.ets"),
            range: TextRange::default(),
        }))
    }
    fn rename(
        &self,
        path: &Path,
        _: &str,
        _: TextPosition,
        new_name: &str,
    ) -> CoreResult<Option<WorkspaceEdit>> {
        Ok(Some(workspace_edit(vec![FileEdit {
            file: path.join(new_name),
            edits: Vec::new(),
        }])))
    }
    fn workspace_symbols(&self, query: &str) -> CoreResult<Vec<WorkspaceSymbol>> {
        Ok(vec![WorkspaceSymbol {
            name: query.into(),
            kind: CompletionKind::Text,
            container: None,
            file: "local".into(),
            range: TextRange::default(),
        }])
    }
}

#[test]
fn unpaired_documents_keep_local_language_features() {
    let service = Arc::new(MockLsp::default());
    let client = Client::new(service.clone(), None);
    let path = Path::new("dir/Index.ets");
    client.configure_workspace(Path::new("dir"), &ToolchainSettings::default());
    client.open_document(path, LanguageId::ArkTs, "A").unwrap();
    client
        .change_document(path, LanguageId::ArkTs, "💬")
        .unwrap();
    assert_eq!(client.name(), "mock");
    assert_eq!(
        client
            .hover(path, "💬", TextPosition { line: 0, column: 2 })
            .unwrap()
            .unwrap()
            .contents,
        "💬@2"
    );
    assert_eq!(client.format_document(path, " x ").unwrap(), "x");
    assert_eq!(client.workspace_symbols("foo").unwrap()[0].name, "foo");
    client.close_document(path).unwrap();
    assert_eq!(service.0.lock().unwrap().len(), 3);
}

#[test]
fn rejects_external_targets_nested_inside_an_action() {
    let root = tempfile::tempdir().unwrap();
    for name in [
        "../escape.ets",
        "src/.Git/config.ets",
        "src/.env.json",
        "target/artifact.rs",
        "/external.ets",
        r"C:\external.ets",
        "",
    ] {
        let mut action = Action {
            title: "test".into(),
            kind: None,
            preferred: false,
            edits: Some(vec![FileEdit {
                file: name.into(),
                edits: Vec::new(),
            }]),
        };
        assert!(action.remap(&|path| local_path(root.path(), path)).is_err());
    }
}

#[cfg(feature = "server")]
#[test]
fn server_handles_unsaved_edits_and_remaps_only_workspace_locations() {
    let service = MockLsp::default();
    let server_root = tempfile::tempdir().unwrap();
    let client_root = tempfile::tempdir().unwrap();
    let root = server_root.path();
    let request = |file: &str, action: Method| {
        let packet = Request {
            changes: vec![Change {
                file: "other.ets".into(),
                text: Some("unsaved".into()),
            }],
            native: None,
            product: None,
            query: Query::Document {
                file: file.into(),
                text: "💬".into(),
                temporary: true,
                action,
            },
        };
        let wire = serde_json::to_vec(&packet).unwrap();
        server::dispatch(root, &service, serde_json::from_slice(&wire).unwrap())
    };
    let pos = TextPosition { line: 0, column: 2 };
    assert!(request("../outside.ets", Method::Hover(pos)).is_err());
    assert!(service.0.lock().unwrap().is_empty());
    let result = request("src/Index.ets", Method::Hover(pos)).unwrap();
    assert_eq!(result["contents"], "💬@2");
    assert_eq!(
        *service.0.lock().unwrap(),
        vec![
            (root.join("other.ets"), "unsaved".into()),
            (root.join("src/Index.ets"), "💬".into()),
            (root.join("src/Index.ets"), "closed".into()),
        ]
    );
    let format = |path, options| {
        let value = request(path, Method::Format(options))?;
        serde_json::from_value::<protocol::FormatReply>(value)
            .unwrap()
            .result()
    };
    assert_eq!(format("main.ets", None).unwrap(), "💬");
    assert_eq!(
        format("main.rs", Some(Default::default())),
        Err(open_deveco_core::CoreError::MissingFormatter("rustfmt"))
    );
    assert_eq!(
        format("main.css", None),
        Err(open_deveco_core::CoreError::UnsupportedFormatting(
            LanguageId::Css
        ))
    );
    let mut location: LocationLink =
        serde_json::from_value(request("src/Index.ets", Method::Definition(pos)).unwrap()).unwrap();
    assert_eq!(location.file, Path::new("src/target.ets"));
    location
        .remap(&|p| local_path(client_root.path(), p))
        .unwrap();
    assert_eq!(location.file, client_root.path().join("src/target.ets"));
    assert!(
        request(
            "Index.ets",
            Method::Rename(pos, "../../external.ets".into())
        )
        .is_err()
    );
}

#[test]
fn pairing_does_not_expose_excluded_documents_or_route_superseded_snapshots() {
    let root = tempfile::tempdir().unwrap();
    let client = Client::new(Arc::new(MockLsp::default()), None);
    let tools = ToolchainSettings::default();
    client.configure_workspace(root.path(), &tools);
    // This synthetic connection cannot perform a request. The assertions below
    // exercise dispatch and invalidation before transport can be reached.
    let peer = Arc::new(Connection {
        root: root.path().to_owned(),
        agent: ureq::Agent::config_builder().proxy(None).build().into(),
        url: String::new(),
        token: String::new(),
        sync: Default::default(),
    });
    *client.active.write().unwrap() = Some(peer.clone());
    assert_eq!(client.name(), "companion-lsp");
    let file = root.path().join("src/Main.ets");
    let excluded = root.path().join("src/.ENV/Private.ets");
    client
        .open_document(&file, LanguageId::ArkTs, "new")
        .unwrap();
    assert!(client.document_peer(&file).is_some());
    assert!(client.document_peer(&excluded).is_none());
    assert_eq!(
        client
            .hover(&excluded, "local", TextPosition::default())
            .unwrap()
            .unwrap()
            .contents,
        "local@0"
    );
    assert!(
        client
            .hover(&file, "old", TextPosition::default())
            .unwrap_err()
            .to_string()
            .contains("document changed")
    );
    client.active.write().unwrap().take();
    let stale = client.lsp.request::<Vec<WorkspaceSymbol>>(
        &client,
        &peer,
        None,
        Query::WorkspaceSymbols("abc".into()),
    );
    assert!(
        stale
            .unwrap_err()
            .to_string()
            .contains("connection changed")
    );
    assert_eq!(client.name(), "mock");
}
