//! Exercise real process handshakes, message routing and lifetime without
//! requiring a developer SDK. This test doubles as both mock executables.
use open_deveco_core::plugin::{Catalog, Language, PluginService};
use std::collections::HashMap;
use std::io::{stdin, stdout};
use std::path::Path;
use std::sync::{Arc, RwLock};

use open_deveco_core::{CoreResult, LanguageId, LspService, TextPosition, ToolchainSettings};
use open_deveco_lsp::{
    LspManager,
    jsonrpc::{read_lsp_frame, write_lsp_frame},
};
use serde_json::{Value, json};

#[derive(Default)]
struct Host(RwLock<Arc<Catalog>>);

impl PluginService for Host {
    fn catalog(&self) -> Arc<Catalog> {
        self.0.read().unwrap().clone()
    }
}

fn main() -> CoreResult<()> {
    match std::env::args().nth(1).as_deref() {
        Some("--stdio") => return server(true),
        Some("--background-index=false") => return server(false),
        _ => {}
    }
    let root = std::env::temp_dir().join(format!("ode-builtin-{}", std::process::id()));
    let sdk = root.join("sdk/default/openharmony");
    let hms = root.join("sdk/default/hms");
    let binaries = sdk.join("native/llvm/bin");
    std::fs::create_dir_all(&binaries).unwrap();
    std::fs::create_dir_all(sdk.join("ets")).unwrap();
    std::fs::create_dir_all(hms.join("ets")).unwrap();
    let program = std::env::current_exe().unwrap();
    let clangd = binaries.join(format!("clangd{}", std::env::consts::EXE_SUFFIX));
    std::fs::copy(&program, &clangd).unwrap();
    let mut settings = ToolchainSettings {
        sdk_path: Some(root.join("sdk").to_string_lossy().into()),
        ..Default::default()
    };
    let host = Arc::new(Host::default());
    let manager = LspManager::with_plugins(host.clone()).with_arkts_lsp(program, None);
    manager.configure_workspace(&root, &settings);
    let ets = root.join("entry #测试.ets");
    let text = "let s = '🌷'; let a = 1";
    manager.open_document(&ets, LanguageId::ArkTs, text)?;
    let first = inspect(&manager, &ets, text)?;
    assert_eq!(first["settings"], json!({"sdkPath":sdk,"hmsPath":hms}));
    assert_eq!(first["id"], "ets");
    assert!(first["uri"].as_str().unwrap().contains("%20%23"));
    let pid = &first["pid"];

    settings.java_home = Some("/unrelated".into());
    manager.configure_workspace(&root, &settings);
    manager.open_document(&ets, LanguageId::ArkTs, text)?;
    let edited = text.replace('1', "42");
    manager.change_document(&ets, LanguageId::ArkTs, &edited)?;
    manager.change_document(&ets, LanguageId::ArkTs, &edited)?;
    let changed = inspect(&manager, &ets, &edited)?;
    assert_eq!(&changed["pid"], pid);
    assert_eq!(changed["opens"], 1);
    assert_eq!(changed["edits"], 1);
    assert_eq!(changed["change"]["text"], "42");
    assert_eq!(
        changed["change"]["range"]["start"]["character"],
        text.encode_utf16().count() - 1
    );
    assert!(changed["version"].as_i64().unwrap() > first["version"].as_i64().unwrap());
    for (name, language, id) in [
        ("feature.ts", LanguageId::TypeScript, "typescript"),
        ("view.jsx", LanguageId::TypeScript, "javascriptreact"),
        ("module.json5", LanguageId::Json5, "json5"),
    ] {
        let path = root.join(name);
        manager.change_document(&path, language, "{}")?;
        let details = inspect(&manager, &path, "{}")?;
        assert_eq!(details["id"], id);
        assert_eq!(&details["pid"], pid);
        assert!(
            manager
                .lint_document(&path, "{}")?
                .iter()
                .any(|d| d.code.as_deref() == Some("2322"))
        );
        manager.close_document(&path)?;
    }
    // A valid empty diagnostic report takes precedence over the local
    // parser even when the two providers disagree about an input.
    let tsx = root.join("valid.tsx");
    manager.open_document(&tsx, LanguageId::TypeScript, "const malformed = ;")?;
    assert!(
        manager
            .lint_document(&tsx, "const malformed = ;")?
            .is_empty()
    );

    let c = root.join("test.c");
    manager.open_document(&c, LanguageId::Cpp, text)?;
    let cpp = inspect(&manager, &c, text)?;
    assert_ne!(&cpp["pid"], pid);
    assert_eq!(cpp["id"], "c");
    manager.change_document(&c, LanguageId::Cpp, &edited)?;
    assert_eq!(
        inspect(&manager, &c, &edited)?["change"],
        json!({"text":edited})
    );
    let snapshot = manager.lint_document(&c, &edited)?;
    assert_eq!(snapshot.len(), 1);
    assert_eq!(snapshot[0].message, "current");
    manager.close_document(&tsx)?;
    settings.sdk_path = Some(sdk.to_string_lossy().into());
    manager.configure_workspace(&root, &settings);
    let reset = inspect(&manager, &ets, &edited)?;
    assert_ne!(&reset["pid"], pid);
    assert_eq!(reset["text"], edited);
    assert_eq!(reset["opens"], 1);
    manager.configure_workspace(&sdk, &settings);
    assert!(manager.hover(&ets, "", TextPosition::default())?.is_none());
    let other = sdk.join("next.ets");
    manager.open_document(&other, LanguageId::ArkTs, text)?;
    assert_ne!(inspect(&manager, &other, text)?["pid"], reset["pid"]);
    // A queued request from the old project must never be sent to this server.
    assert!(manager.hover(&ets, "", TextPosition::default())?.is_none());
    assert_eq!(inspect(&manager, &other, text)?["opens"], 1);
    // Disable the managed builtin while its buffer remains open. No local
    // fallback is allowed to resurrect it. Re-enabling replays unsaved text.
    *host.0.write().unwrap() = Arc::new(Catalog {
        generation: 1,
        builtin_languages: true,
        ..Default::default()
    });
    manager.refresh_plugins();
    assert!(
        manager
            .hover(&other, text, TextPosition::default())?
            .is_none()
    );
    assert!(
        manager
            .complete(&other, text, TextPosition::default())?
            .is_empty()
    );
    *host.0.write().unwrap() = Arc::new(Catalog {
        generation: 2,
        builtin_languages: true,
        languages: vec![Language {
            id: "open-deveco.arkts.native".into(),
            plugin_id: "open-deveco.arkts".into(),
            adapter: "arkts-lsp".into(),
            methods: vec!["hover".into()],
            targets: vec!["arkts".into()],
            ..Default::default()
        }],
        ..Default::default()
    });
    manager.refresh_plugins();
    let restored = inspect(&manager, &other, text)?;
    assert_eq!(restored["opens"], 1);
    manager.shutdown()?;
    std::fs::remove_dir_all(&root).unwrap();
    Ok(())
}

fn inspect(manager: &LspManager, path: &Path, text: &str) -> CoreResult<Value> {
    let hover = manager
        .hover(path, text, TextPosition::default())?
        .expect("server hover");
    Ok(serde_json::from_str(&hover.contents).expect("server probe must return its state"))
}

fn server(arkts: bool) -> CoreResult<()> {
    let (mut input, mut output) = (stdin().lock(), stdout().lock());
    let mut settings = Value::Null;
    let mut docs = HashMap::<String, Value>::new();
    let mut opens = 0;
    while let Some(message) = read_lsp_frame(&mut input)? {
        let params = &message["params"];
        let doc = &params["textDocument"];
        let uri = doc["uri"].as_str().unwrap_or_default();
        let result = match message["method"].as_str().unwrap() {
            "initialize" => {
                assert_eq!(
                    params["capabilities"]["general"]["positionEncodings"],
                    json!(["utf-16"])
                );
                if arkts {
                    // Server request id deliberately collides with initialize.
                    write_lsp_frame(
                        &mut output,
                        &json!({
                            "jsonrpc":"2.0","id":message["id"],"method":"workspace/configuration",
                            "params":{"items":[{"section":"ets"}]}
                        }),
                    )?;
                    let reply = read_lsp_frame(&mut input)?.unwrap();
                    settings = reply["result"][0].clone();
                    assert_eq!(settings, params["initializationOptions"]["ets"]);
                }
                let sync = if arkts {
                    json!({"openClose":true,"change":2})
                } else {
                    json!(1)
                };
                let mut capabilities = json!({"textDocumentSync":sync, "hoverProvider":true});
                if arkts {
                    capabilities["diagnosticProvider"] = json!({});
                }
                json!({"capabilities":capabilities})
            }
            "textDocument/didOpen" => {
                opens += 1;
                let previous=docs.insert(uri.to_owned(),json!({
                    "pid":std::process::id(),"id":doc["languageId"],"text":doc["text"],
                    "uri":uri,"settings":settings,"version":doc["version"],"opens":opens,"edits":0
                }));
                assert!(previous.is_none());
                continue;
            }
            "textDocument/didChange" => {
                let state = docs.get_mut(uri).expect("didChange without didOpen");
                state["change"] = params["contentChanges"][0].clone();
                state["version"] = doc["version"].clone();
                state["edits"] = json!(state["edits"].as_u64().unwrap() + 1);
                if !arkts {
                    let revision = doc["version"].as_i64().unwrap();
                    // An older analysis completes after the current revision.
                    for (version, text) in [(revision, "current"), (revision - 1, "stale")] {
                        write_lsp_frame(
                            &mut output,
                            &json!({
                                "jsonrpc":"2.0", "method":"textDocument/publishDiagnostics",
                                "params":{"uri":uri, "version":version, "diagnostics":[{
                                    "message":text, "range":{
                                        "start":{"line":0,"character":0},
                                        "end":{"line":0,"character":1}
                                    }
                                }]}
                            }),
                        )?;
                    }
                }
                continue;
            }
            "textDocument/didClose" => {
                docs.remove(uri);
                continue;
            }
            "textDocument/hover" => json!({"contents":docs[uri].to_string()}),
            "textDocument/diagnostic" if uri.ends_with("valid.tsx") => {
                json!({"kind":"full","items":[]})
            }
            "textDocument/diagnostic" => json!({"kind":"full","items":[{
                "message":"example type error","code":2322,"severity":1,
                "range":{"start":{"line":0,"character":0},"end":{"line":0,"character":1}}
            }]}),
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
