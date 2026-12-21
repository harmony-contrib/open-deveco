//! JSON-RPC interoperability tests against all four native routing plans.
//! No SDK or real language server is needed.
use super::*;
use open_deveco_core::{TextEdit, TextRange, WatchedFileChange, WatchedFileKind};
use open_deveco_lsp::jsonrpc::path_to_uri;
use std::io::{BufRead, Write};
use std::sync::atomic::AtomicBool;

const SOURCE: &str = "//🌻x\n  Sym";
const CPP: &str = "int x;\n#if 0\nvoid dead();\n#endif";
const IMPORT: &str = "import { SymbolName } from './lib';\n";

fn pos(line: u32, column: u32) -> TextPosition {
    TextPosition { line, column }
}
fn range(line: u32, a: u32, b: u32) -> Value {
    json!({"start":{"line":line,"character":a},"end":{"line":line,"character":b}})
}

pub(super) fn exercise(manager: &LspManager, root: &Path) -> CoreResult<()> {
    let ark = root.join("protocol.ets");
    manager.open_document(&ark, LanguageId::ArkTs, SOURCE)?;
    let values = manager.complete(&ark, SOURCE, pos(1, 5))?;
    let lazy = values.iter().find(|i| i.label == "SymbolName").unwrap();
    let eager = values.iter().find(|i| i.label == "EagerSymbol").unwrap();
    assert!(lazy.resolve_id.is_some());
    assert!(lazy.additional_text_edits.is_empty());
    assert!(eager.resolve_id.is_none());
    assert_eq!(eager.additional_text_edits[0].new_text, IMPORT);
    assert_eq!(inspect(manager, &ark, SOURCE)?["resolves"], 0);
    let resolved = manager.resolve_completion(&ark, SOURCE, lazy)?;
    assert_eq!(resolved.detail.as_deref(), Some("from lib"));
    let mut edits = resolved.additional_text_edits;
    edits.push(TextEdit {
        range: resolved.range.unwrap(),
        new_text: resolved.insert_text.unwrap(),
    });
    assert_eq!(
        TextEdit::apply_all(SOURCE, &edits)?,
        format!("{IMPORT}//🌻x\n  SymbolName")
    );

    let cursor = pos(1, 3);
    let actions = manager.code_actions(
        &ark,
        SOURCE,
        TextRange {
            start: cursor,
            end: cursor,
        },
    )?;
    assert!(actions.iter().any(|a| a.title == "Eager fix"));
    assert!(actions.iter().all(|a| !matches!(
        a.title.as_str(),
        "Disabled" | "Run script" | "Stale fix" | "Partial fix"
    )));
    let action = actions.iter().find(|a| a.title == "Resolved fix").unwrap();
    assert!(action.is_preferred);
    assert_eq!(
        action.edit.as_ref().unwrap().file_edits[0].edits[0].new_text,
        "Fixed"
    );
    let active = AtomicBool::new(false);
    assert!(
        manager
            .semantic_tokens(&ark, SOURCE, &AtomicBool::new(true))?
            .is_empty()
    );
    let tokens = manager.semantic_tokens(&ark, SOURCE, &active)?;
    assert_eq!(tokens[0].range.start, pos(0, 4));
    assert_eq!(tokens[0].modifiers, ["readonly"]);
    assert_eq!(tokens[1].range.start, pos(1, 2));
    assert_eq!(tokens[1].modifiers, ["deprecated", "unused"]);

    manager.did_save(&ark, SOURCE)?;
    let change = |path: &str, kind| WatchedFileChange {
        path: root.join(path),
        kind,
    };
    manager.did_change_watched_files(&[
        change("src/新 #.ets", WatchedFileKind::Created),
        change("ignored.ts", WatchedFileKind::Changed),
        change("old.ts", WatchedFileKind::Deleted),
        change("unrelated.txt", WatchedFileKind::Deleted),
        change("../private.ets", WatchedFileKind::Created),
    ])?;
    let state = inspect(manager, &ark, SOURCE)?;
    assert_eq!(state["resolves"], 1);
    assert_eq!(state["tokenRequests"], 1);
    assert_eq!(state["saved"], SOURCE);
    assert_eq!(
        state["watched"],
        json!([
            {"uri":path_to_uri(&root.join("src/新 #.ets")),"type":1},
            {"uri":path_to_uri(&root.join("old.ts")),"type":3}
        ])
    );
    manager.change_document(&ark, LanguageId::ArkTs, "new")?;
    assert!(manager.resolve_completion(&ark, SOURCE, lazy).is_err());
    manager.change_document(&ark, LanguageId::ArkTs, SOURCE)?;
    assert!(manager.resolve_completion(&ark, SOURCE, lazy).is_err());
    manager.close_document(&ark)?;
    manager.open_document(&ark, LanguageId::ArkTs, SOURCE)?;
    assert!(manager.resolve_completion(&ark, SOURCE, lazy).is_err());
    manager.close_document(&ark)?;

    for (name, kind) in [
        ("protocol.cpp", LanguageId::Cpp),
        ("rust/protocol.rs", LanguageId::Rust),
        ("cj/protocol.cj", LanguageId::Cangjie),
    ] {
        let path = root.join(name);
        let text = if kind == LanguageId::Cpp { CPP } else { SOURCE };
        manager.open_document(&path, kind, "before")?;
        manager.change_document(&path, kind, text)?;
        let actions = manager.code_actions(&path, text, TextRange::default())?;
        assert!(
            actions
                .iter()
                .any(|a| a.title == "Resolved fix" && a.edit.is_some())
        );
        let tokens = manager.semantic_tokens(&path, text, &active)?;
        if kind == LanguageId::Cpp {
            assert_eq!(tokens[0].modifiers, ["inactiveCode"]);
            assert_eq!(tokens[0].range.start, pos(2, 0));
        } else {
            assert_eq!(tokens[1].token_type, "class");
        }
        manager.did_save(&path, text)?;
        assert_eq!(inspect(manager, &path, text)?["saved"], true);
        manager.close_document(&path)?;
    }
    Ok(())
}

pub(super) fn advertise(
    params: &Value,
    capabilities: &mut Value,
    arkts: bool,
    input: &mut impl BufRead,
    output: &mut impl Write,
) -> CoreResult<()> {
    let caps = &params["capabilities"];
    let doc = &caps["textDocument"];
    assert!(
        doc["completion"]["completionItem"]["resolveSupport"]["properties"]
            .as_array()
            .unwrap()
            .contains(&json!("additionalTextEdits"))
    );
    assert_eq!(doc["publishDiagnostics"]["dataSupport"], true);
    assert_eq!(doc["synchronization"]["didSave"], true);
    assert_eq!(doc["semanticTokens"]["requests"]["full"], true);
    assert_eq!(
        caps["workspace"]["didChangeWatchedFiles"]["dynamicRegistration"],
        true
    );
    capabilities["completionProvider"]["resolveProvider"] = json!(true);
    capabilities["semanticTokensProvider"] = json!({
        "full":true,"legend":{"tokenTypes":["comment","variable","class"],"tokenModifiers":["readonly","deprecated"]}
    });
    if arkts {
        capabilities["textDocumentSync"]["save"] = json!({"includeText":true});
        write_lsp_frame(
            output,
            &json!({
                "jsonrpc":"2.0","id":"watch","method":"client/registerCapability","params":{"registrations":[{
                    "id":"watch-1","method":"workspace/didChangeWatchedFiles",
                    "registerOptions":{"watchers":[{"globPattern":"**/*.{ets,ts}","kind":5}]}
                }]}
            }),
        )?;
        let reply = read_lsp_frame(input)?.unwrap();
        assert_eq!(reply, json!({"jsonrpc":"2.0","id":"watch","result":null}));
    }
    Ok(())
}

#[derive(Default)]
pub(super) struct State {
    resolves: usize,
    tokens: usize,
    saved: Value,
    watched: Value,
}

impl State {
    pub(super) fn respond(
        &mut self,
        method: &str,
        params: &Value,
        docs: &HashMap<String, Value>,
        arkts: bool,
    ) -> Option<Value> {
        if method == "workspace/didChangeWatchedFiles" {
            self.watched = params["changes"].clone();
            return Some(Value::Null);
        }
        let uri = params["textDocument"]["uri"]
            .as_str()
            .or_else(|| params["data"]["uri"].as_str())?;
        if !uri.contains("/protocol.") {
            return None;
        }
        let doc = docs.get(uri)?;
        let data = json!({"uri":uri,"version":doc["version"],"opaque":[17,"#"]});
        let import = json!({"range":range(0,0,0),"newText":IMPORT});
        Some(match method {
            "textDocument/completion" => json!({
                "itemDefaults":{"editRange":range(1,2,5),"data":data},
                "items":[
                    {"label":"SymbolName","textEditText":"SymbolName"},
                    {"label":"EagerSymbol","additionalTextEdits":[import]}
                ]
            }),
            "completionItem/resolve" => {
                assert_eq!(params["data"], data);
                assert_eq!(params["textEdit"]["range"], range(1, 2, 5));
                self.resolves += 1;
                json!({"label":"SymbolName","detail":"from lib","additionalTextEdits":[import]})
            }
            "textDocument/diagnostic" => json!({"kind":"full","items":[
                {"range":range(0,0,1),"message":"outside"},
                {"range":range(1,2,5),"message":"target","tags":[1],"code":2322,"data":data}
            ]}),
            "textDocument/codeAction" => {
                let diagnostics = params["context"]["diagnostics"].as_array().unwrap();
                assert_eq!(diagnostics.len(), 1);
                if arkts {
                    assert_eq!(diagnostics[0]["code"], 2322);
                    assert_eq!(diagnostics[0]["data"], data);
                } else {
                    assert_eq!(diagnostics[0]["message"], "current");
                }
                json!([
                    {"title":"Run script","command":"unsafe.command"},
                    {"title":"Disabled","disabled":{"reason":"No"},"data":data},
                    {"title":"Stale fix","edit":{"documentChanges":[{"textDocument":{"uri":uri,"version":-1},"edits":[{"range":range(0,0,1),"newText":"Old"}]}]}},
                    {"title":"Partial fix","edit":{"changes":{(uri):[{"range":range(0,0,1),"newText":"A"},{"newText":"No range"}]}}},
                    {"title":"Resolved fix","kind":"quickfix","isPreferred":true,"data":data},
                    {"title":"Eager fix","edit":{"changes":{(uri):[{"range":range(0,0,1),"newText":"A"}]}}}
                ])
            }
            "codeAction/resolve" => {
                assert_eq!(params["title"], "Resolved fix");
                assert_eq!(params["data"], data);
                json!({"edit":{"documentChanges":[{"textDocument":{"uri":uri,"version":doc["version"]},"edits":[{"range":range(0,0,1),"newText":"Fixed"}]}]}})
            }
            "textDocument/semanticTokens/full" => {
                self.tokens += 1;
                if uri.ends_with(".cpp") {
                    json!({"data":[2,0,12,0,0]})
                } else {
                    json!({"data":[0,4,1,1,1,1,2,3,2,2]})
                }
            }
            "textDocument/didSave" => {
                if arkts {
                    self.saved = params["text"].clone();
                } else {
                    assert!(params.get("text").is_none());
                    self.saved = json!(true);
                }
                Value::Null
            }
            "textDocument/hover" => {
                json!({"contents":json!({"resolves":self.resolves,"tokenRequests":self.tokens,"saved":self.saved,"watched":self.watched}).to_string()})
            }
            _ => return None,
        })
    }
}
