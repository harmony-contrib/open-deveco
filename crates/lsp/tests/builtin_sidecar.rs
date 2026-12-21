//! Exercise real process handshakes, message routing and lifetime without
//! requiring a developer SDK. This test doubles as both mock executables.
use open_deveco_core::plugin::{Catalog, Language, PluginService};
use std::collections::HashMap;
use std::io::{stdin, stdout};
use std::path::Path;
use std::sync::{Arc, RwLock};

use open_deveco_core::{
    CoreError, CoreResult, LanguageId, LspService, TextPosition, ToolchainSettings,
};
use open_deveco_lsp::{
    LspManager,
    jsonrpc::{read_lsp_frame, write_lsp_frame},
};
use serde_json::{Value, json};

#[path = "builtin_sidecar/protocol.rs"]
mod protocol;
#[path = "builtin_sidecar/vision.rs"]
mod vision;

#[derive(Default)]
struct Host(RwLock<Arc<Catalog>>);

impl PluginService for Host {
    fn catalog(&self) -> Arc<Catalog> {
        self.0.read().unwrap().clone()
    }
}

struct Native(LanguageId, std::path::PathBuf);
impl open_deveco_core::LanguageToolchainService for Native {
    fn name(&self) -> &'static str {
        "test"
    }
    fn language(&self) -> LanguageId {
        self.0
    }
    fn detect_toolchain(
        &self,
        root: Option<&Path>,
        settings: &ToolchainSettings,
    ) -> open_deveco_core::LanguageToolchainReport {
        let root = root.unwrap();
        let manifest = match self.0 {
            LanguageId::Rust => "rust/Cargo.toml",
            LanguageId::Cangjie => "cj/cjpm.toml",
            _ => "cpp dir/compile_commands.json",
        };
        open_deveco_core::LanguageToolchainReport {
            language: self.0,
            backend_name: "test".into(),
            available: true,
            sdk_or_root: settings
                .sdk_path
                .as_ref()
                .map(|sdk| Path::new(sdk).join("cangjie")),
            compiler_path: None,
            package_manager_path: None,
            lsp_server_path: Some(self.1.clone()),
            project_files: vec![root.join(manifest)],
            notes: String::new(),
        }
    }
    fn build_command_preview(&self, _: &Path, _: &ToolchainSettings) -> CoreResult<Vec<String>> {
        unreachable!()
    }
    fn format_file(&self, _: &Path, content: &str, _: &ToolchainSettings) -> CoreResult<String> {
        if self.0 == LanguageId::Rust {
            return Err(CoreError::MissingFormatter("rustfmt"));
        }
        Ok(content.to_uppercase())
    }
}

fn main() -> CoreResult<()> {
    if let Some("rust-analyzer" | "LSPServer") = std::env::current_exe()
        .unwrap()
        .file_stem()
        .and_then(|s| s.to_str())
    {
        return server(false);
    }
    match std::env::args().nth(1).as_deref() {
        Some("--stdio") => return server(true),
        Some("--background-index") => return server(false),
        _ => {}
    }
    let root = std::env::temp_dir().join(format!("ode-builtin-{}", std::process::id()));
    let default_sdk = root.join("sdk").join("default");
    let sdk = default_sdk.join("openharmony");
    let hms = default_sdk.join("hms");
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
    let mut tools: Vec<Arc<dyn open_deveco_core::LanguageToolchainService>> = Vec::new();
    for (id, name, dir) in [
        (LanguageId::Cangjie, "LSPServer", "cj"),
        (LanguageId::Rust, "rust-analyzer", "rust"),
        (LanguageId::Cpp, "clangd", "cpp dir"),
    ] {
        std::fs::create_dir_all(root.join(dir)).unwrap();
        let bin = binaries.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
        if bin != clangd {
            std::fs::copy(&program, &bin).unwrap();
        }
        tools.push(Arc::new(Native(id, bin)));
    }
    for dir in ["cj", "cj-other"] {
        std::fs::create_dir_all(root.join(dir)).unwrap();
        std::fs::write(root.join(dir).join("cjpm.toml"), "[package]").unwrap();
    }
    let manager = LspManager::with_plugins(host.clone())
        .with_arkts_lsp(program, None)
        .with_toolchains(tools);
    manager.configure_workspace(&root, &settings);
    manager.prepare_native(
        &root,
        &[LanguageId::Rust, LanguageId::Cangjie, LanguageId::Cpp],
        false,
    );
    for (id, file, wire) in [
        (LanguageId::Rust, "rust/demo.rs", "rust"),
        (LanguageId::Cangjie, "cj/main.cj", "cangjie"),
    ] {
        let path = root.join(file);
        manager.open_document(&path, id, "draft")?;
        let first = inspect(&manager, &path, "draft")?;
        assert_eq!(first["id"], wire);
        if id == LanguageId::Rust {
            assert_eq!(
                first["settings"]["cargo"]["target"],
                "aarch64-unknown-linux-ohos"
            );
            assert_eq!(
                first["settings"]["linkedProjects"],
                json!([root.join("rust/Cargo.toml")])
            );
        } else {
            assert!(first["cwd"].as_str().unwrap().ends_with("cj"));
            assert_eq!(first["cj_home"], json!(root.join("sdk").join("cangjie")));
            let second = root.join("cj-other/main.cj");
            manager.open_document(&second, id, "other")?;
            let other = inspect(&manager, &second, "other")?;
            assert!(other["cwd"].as_str().unwrap().ends_with("cj-other"));
            assert_ne!(other["pid"], first["pid"]);
            let protocol_a = root.join("cj/protocol.cj");
            let protocol_b = root.join("cj-other/protocol.cj");
            manager.open_document(&protocol_a, id, "first package")?;
            manager.open_document(&protocol_b, id, "second package")?;
            manager.did_save(&protocol_b, "second package")?;
            assert_eq!(
                inspect(&manager, &protocol_b, "second package")?["saved"],
                true
            );
            assert_ne!(
                inspect(&manager, &protocol_a, "first package")?["saved"],
                true
            );
            manager.close_document(&protocol_b)?;
            manager.close_document(&protocol_a)?;
            manager.close_document(&second)?;
        }
        manager.change_document(&path, id, "edited")?;
        let next = inspect(&manager, &path, "edited")?;
        assert_eq!(first["pid"], next["pid"]);
        assert_eq!(next["change"]["text"], "edited");
        assert_eq!(
            manager.complete(&path, "edited", TextPosition::default())?[0].label,
            "native_symbol"
        );
        assert!(
            manager
                .goto_definition(&path, "edited", TextPosition::default())?
                .is_some()
        );
        assert_eq!(
            manager.lint_document(&path, "edited")?[0].message,
            "current"
        );
        if id == LanguageId::Rust {
            // An enabled server may take over if the standalone executable is absent.
            assert_eq!(manager.format_document(&path, "edited")?, "server: edited");
            assert_eq!(
                manager.format_snapshot(&path, "unsynchronized"),
                Err(CoreError::MissingFormatter("rustfmt"))
            );
        } else {
            assert_eq!(manager.format_document(&path, "edited")?, "EDITED");
        }
        manager.close_document(&path)?;
    }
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
    assert_eq!(
        cpp["args"][1],
        format!("--compile-commands-dir={}", root.join("cpp dir").display())
    );
    manager.change_document(&c, LanguageId::Cpp, &edited)?;
    assert_eq!(
        inspect(&manager, &c, &edited)?["change"],
        json!({"text":edited})
    );
    let snapshot = manager.lint_document(&c, &edited)?;
    assert_eq!(snapshot.len(), 1);
    assert_eq!(snapshot[0].message, "current");
    manager.prepare_native(&root, &[LanguageId::Cpp], true);
    let reloaded = inspect(&manager, &c, &edited)?;
    assert_ne!(cpp["pid"], reloaded["pid"]);
    assert_eq!(reloaded["text"], edited);
    manager.close_document(&tsx)?;
    vision::exercise(&manager, &root)?;
    protocol::exercise(&manager, &root)?;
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
    let mut modified = false;
    let mut protocol = protocol::State::default();
    while let Some(message) = read_lsp_frame(&mut input)? {
        let params = &message["params"];
        let doc = &params["textDocument"];
        let uri = doc["uri"].as_str().unwrap_or_default();
        let method = message["method"].as_str().unwrap();
        if let Some(result) = protocol.respond(method, params, &docs, arkts) {
            if let Some(id) = message.get("id") {
                write_lsp_frame(
                    &mut output,
                    &json!({"jsonrpc":"2.0","id":id,"result":result}),
                )?;
            }
            continue;
        }
        let result = match method {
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
                if !arkts {
                    settings = params["initializationOptions"].clone();
                }
                let sync = if arkts {
                    json!({"openClose":true,"change":2})
                } else {
                    json!(1)
                };
                let mut capabilities = json!({"textDocumentSync":sync, "hoverProvider":true,"completionProvider":{},"definitionProvider":true});
                if arkts {
                    capabilities["diagnosticProvider"] = json!({});
                }
                capabilities["documentFormattingProvider"] = json!(true);
                vision::advertise(params, &mut capabilities, arkts);
                protocol::advertise(params, &mut capabilities, arkts, &mut input, &mut output)?;
                json!({"capabilities":capabilities})
            }
            "textDocument/didOpen" => {
                opens += 1;
                let previous=docs.insert(uri.to_owned(),json!({
                    "pid":std::process::id(),"args":std::env::args().skip(1).collect::<Vec<_>>(),"cwd":std::env::current_dir().unwrap(),
                    "cj_home":std::env::var("CANGJIE_HOME").ok(),"id":doc["languageId"],"text":doc["text"],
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
            "textDocument/formatting" => json!([{
                "range":{"start":{"line":0,"character":0},"end":{"line":0,"character":0}},
                "newText":"server: "
            }]),
            "textDocument/completion" => json!([{"label":"native_symbol"}]),
            "textDocument/definition" => {
                json!({"uri":uri,"range":{"start":{"line":0,"character":0},"end":{"line":0,"character":1}}})
            }
            "textDocument/hover" if uri.ends_with(".rs") && !modified => {
                // A Cargo metadata reload may invalidate a read even while the
                // buffer revision stays unchanged.
                modified = true;
                write_lsp_frame(
                    &mut output,
                    &json!({"jsonrpc":"2.0","id":message["id"],"error":{"code":-32801,"message":"content modified"}}),
                )?;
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
            method => match vision::respond(method, params, &docs) {
                Some(value) => value,
                None => continue,
            },
        };
        write_lsp_frame(
            &mut output,
            &json!({"jsonrpc":"2.0","id":message["id"],"result":result}),
        )?;
    }
    Ok(())
}
