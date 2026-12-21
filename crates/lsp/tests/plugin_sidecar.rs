//! A real JSON-RPC subprocess using this test executable as the server.
//! No node installation, downloads, interpreter or user credentials required.
use std::io::{stdin, stdout};
use std::sync::Arc;

use open_deveco_core::{
    CoreResult, LanguageId, LspService, TextPosition, ToolchainSettings,
    plugin::{Catalog, Language, PluginService},
};
use open_deveco_lsp::{
    LspManager,
    jsonrpc::{read_lsp_frame, write_lsp_frame},
};
use serde_json::{Value, json};

struct CatalogService(Arc<Catalog>);

impl PluginService for CatalogService {
    fn catalog(&self) -> Arc<Catalog> {
        self.0.clone()
    }
}

fn main() -> CoreResult<()> {
    if std::env::args().nth(1).as_deref() == Some("--mock-language-server") {
        return server();
    }

    let plugin_id = "test.sidecar";
    let id = "mock";
    let language = Language {
        plugin_id: plugin_id.into(),
        id: id.into(),
        name: "Mock".into(),
        extensions: vec![id.into()],
        server: true,
        ..Default::default()
    };
    let service = CatalogService(Arc::new(Catalog {
        generation: 1,
        builtin_languages: true,
        languages: vec![
            language,
            Language {
                id: "mock.aux".into(),
                plugin_id: plugin_id.into(),
                targets: vec!["arkts".into()],
                methods: vec!["completion".into(), "workspaceSymbol".into()],
                server: true,
                exclusive: true,
                ..Default::default()
            },
        ],
        ..Default::default()
    }));
    let manager = LspManager::with_plugins(Arc::new(service));
    let root = std::env::current_dir().unwrap();
    let path = root.join("sample.mock");
    manager.configure_workspace(&root, &ToolchainSettings::default());
    manager.open_document(&path, LanguageId::Plugin, "first")?;
    let pos = TextPosition::default();
    assert!(manager.complete(&path, "first", pos)?.is_empty());
    manager.register_language_server(
        plugin_id,
        id,
        std::env::current_exe().unwrap(),
        vec!["--mock-language-server".into()],
    )?;
    assert_eq!(
        manager.lint_document(&path, "first")?[0].message,
        "example warning"
    );
    let first = manager.complete(&path, "first", pos)?;
    assert_eq!(first[0].label, "mock.first");
    assert!(first[0].resolve_id.is_some());
    let resolved = manager.resolve_completion(&path, "first", &first[0])?;
    assert_eq!(resolved.documentation.as_deref(), Some("mock.first"));
    assert_eq!(manager.format_document(&path, "first")?, "First");
    assert_eq!(manager.document_symbols(&path, "first")?[0].name, "first");
    assert_eq!(manager.workspace_symbols("fir")?[0].file, path);
    manager.change_document(&path, LanguageId::Plugin, "next")?;
    // Save without another query. The lazy sidecar must receive didChange
    // before didSave and must never see ungranted workspace inventories.
    manager.did_save(&path, "next")?;
    manager.did_change_watched_files(&[open_deveco_core::WatchedFileChange {
        path: root.join("private.ets"),
        kind: open_deveco_core::WatchedFileKind::Created,
    }])?;
    assert!(manager.workspace_symbols("fir")?.is_empty());
    let second = manager.complete(&path, "next", pos)?;
    assert_eq!(second[0].label, "mock.next");
    assert_eq!(second[0].documentation.as_deref(), Some("saved"));
    assert_eq!(first[0].detail, second[0].detail);
    manager.change_document(&path, LanguageId::Plugin, "temporary")?;
    manager.change_document(&path, LanguageId::Plugin, "next")?;
    assert!(
        manager
            .resolve_completion(&path, "next", &second[0])
            .is_err()
    );
    let before_refresh = manager.complete(&path, "next", pos)?;
    manager.refresh_plugins();
    let restarted = manager.complete(&path, "next", pos)?;
    assert_ne!(second[0].detail, restarted[0].detail);
    assert!(
        manager
            .resolve_completion(&path, "next", &before_refresh[0])
            .is_err()
    );
    assert!(
        manager
            .resolve_completion(&path, "next", &restarted[0])
            .is_ok()
    );
    manager.close_document(&path)?;
    let script = root.join("sample.ets");
    manager.register_language_server(
        plugin_id,
        "mock.aux",
        std::env::current_exe().unwrap(),
        vec!["--mock-language-server".into()],
    )?;
    manager.open_document(&script, LanguageId::ArkTs, "auxiliary")?;
    let got = manager.complete(&script, "auxiliary", pos)?;
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].label, "ets.auxiliary");
    let symbols = manager.workspace_symbols("search")?;
    assert_eq!(symbols.len(), 1);
    assert_eq!(symbols[0].file, script);
    assert_eq!(symbols[0].name, "search");
    // The auxiliary server implements formatting but did not register it.
    assert_eq!(
        manager.format_document(&script, "auxiliary"),
        Err(open_deveco_core::CoreError::UnsupportedFormatting(
            LanguageId::ArkTs
        ))
    );
    manager.close_document(&script)?;
    manager.shutdown()
}

fn server() -> CoreResult<()> {
    let (mut input, mut output) = (stdin().lock(), stdout().lock());
    let mut language = String::new();
    let mut text = String::new();
    let mut uri = Value::Null;
    let mut saved = false;
    while let Some(message) = read_lsp_frame(&mut input)? {
        let method = message["method"].as_str().unwrap();
        let params = &message["params"];
        let result = match method {
            "initialize" => {
                json!({"capabilities":{"completionProvider":{"resolveProvider":true}, "documentFormattingProvider":true, "documentSymbolProvider":{}, "textDocumentSync":1}})
            }
            "textDocument/didOpen" => {
                let document = &params["textDocument"];
                uri = document["uri"].clone();
                language = document["languageId"].as_str().unwrap().to_owned();
                text = document["text"].as_str().unwrap().to_owned();
                write_lsp_frame(
                    &mut output,
                    &json!({
                        "jsonrpc":"2.0", "method":"textDocument/publishDiagnostics",
                        "params":{"uri":document["uri"], "diagnostics":[
                            {"range":{"start":{"line":0,"character":1},"end":{"line":0,"character":2}},
                             "message":"example warning","severity":2}
                        ]}
                    }),
                )?;
                continue;
            }
            "textDocument/didChange" => {
                text = params["contentChanges"][0]["text"]
                    .as_str()
                    .unwrap()
                    .to_owned();
                continue;
            }
            "textDocument/didSave" => {
                assert_eq!(text, "next");
                saved = true;
                continue;
            }
            "workspace/didChangeWatchedFiles" => panic!("plugin saw workspace inventory"),
            "textDocument/completion" => {
                json!([{"label":format!("{language}.{text}"),"detail":std::process::id().to_string(),"documentation":saved.then_some("saved")}])
            }
            "completionItem/resolve" => {
                assert_eq!(params["label"], format!("{language}.{text}"));
                json!({"documentation":params["label"]})
            }
            "workspace/symbol" => {
                let range =
                    json!({"start":{"line":0,"character":0},"end":{"line":0,"character":1}});
                json!([
                    {"name":"search","kind":12,"location":{"uri":uri,"range":range}},
                    {"name":"outside","kind":12,"location":{"uri":"file:///outside.ets","range":range}}
                ])
            }
            "textDocument/documentSymbol" => json!([{
                "name":text,"kind":12,
                "range":{"start":{"line":0,"character":0},"end":{"line":0,"character":1}}
            }]),
            "textDocument/formatting" => json!([{
                "range":{"start":{"line":0,"character":0},"end":{"line":0,"character":1}},
                "newText":"F"
            }]),
            "shutdown" => Value::Null,
            "exit" => break,
            _ => continue,
        };
        write_lsp_frame(
            &mut output,
            &json!({"jsonrpc":"2.0","id":message["id"],"result":result}),
        )?;
    }
    Ok(())
}
