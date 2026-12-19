//! Exercise the public LSP service through the existing ArkTS and clangd doubles.
//! Responses deliberately differ from local analysis, so fallback cannot pass.
use super::*;
use open_deveco_core::{HighlightKind, LensAction, TextRange};
use std::sync::atomic::AtomicBool;

const SOURCE: &str = "import {z} from './m'\r\n'😀'; z=z; // 😀";
const CLEAN: &str = "import { z } from \"./m\";";
const INCLUDES: &str = "#include \"z.h\"\n#include \"a.h\"";
const SORTED: &str = "#include \"a.h\"\n#include \"z.h\"";

fn pos(column: u32) -> TextPosition {
    TextPosition { line: 1, column }
}

pub(super) fn exercise(manager: &LspManager, root: &Path) -> CoreResult<()> {
    let path = root.join("Vision #图.ets");
    manager.open_document(&path, LanguageId::ArkTs, SOURCE)?;
    let cancelled = AtomicBool::new(true);
    assert!(
        manager
            .document_highlight(&path, SOURCE, pos(0), &cancelled)?
            .is_empty()
    );

    let active = AtomicBool::new(false);
    let rows = manager.document_highlight(&path, SOURCE, pos(6), &active)?;
    assert_eq!(
        rows.iter().map(|row| row.kind).collect::<Vec<_>>(),
        [
            HighlightKind::Text,
            HighlightKind::Write,
            HighlightKind::Read
        ]
    );
    assert_eq!(rows[1].range.start, pos(6));
    let linked = manager.linked_editing_ranges(&path, SOURCE, pos(6), &active)?;
    assert_eq!(linked.word_pattern.as_deref(), Some("[a-z]+"));
    assert_eq!(
        linked.ranges,
        [6, 8].map(|start| TextRange {
            start: pos(start),
            end: pos(start + 1)
        })
    );
    // A malformed pair in the next response must not edit unrelated text.
    assert!(
        manager
            .linked_editing_ranges(&path, SOURCE, pos(8), &active)?
            .ranges
            .is_empty()
    );

    let lenses = manager.code_lenses(&path, SOURCE)?;
    assert!(lenses.iter().all(|lens| lens.targets.is_none()));
    let implementations = manager.implementations(&path, SOURCE, lenses[1].range.start)?;
    assert_eq!(implementations.len(), 2);
    assert_eq!(implementations[0].file, path);
    assert_eq!(implementations[0].range.start, pos(6));
    assert_eq!(implementations[1].range.start, pos(8));
    assert_eq!(
        lenses.into_iter().map(|l| l.action).collect::<Vec<_>>(),
        [
            LensAction::References(23),
            LensAction::Implementations(2),
            LensAction::Information("Show graph".into()),
        ]
    );
    assert_eq!(
        manager.organize_imports(&path, SOURCE)?,
        SOURCE.replacen(SOURCE.lines().next().unwrap(), CLEAN, 1)
    );
    assert!(!path.exists());
    manager.close_document(&path)?;

    // A stale version must not silently switch to a different local edit.
    let stale = root.join("stale.ets");
    manager.open_document(&stale, LanguageId::ArkTs, SOURCE)?;
    assert!(matches!(
        manager.organize_imports(&stale, SOURCE),
        Err(open_deveco_core::CoreError::InvalidInput(_))
    ));
    manager.close_document(&stale)?;

    let cpp = root.join("includes.cpp");
    manager.open_document(&cpp, LanguageId::Cpp, INCLUDES)?;
    // The clangd double does not advertise implementations.
    assert!(manager.implementations(&cpp, INCLUDES, pos(0))?.is_empty());
    assert_eq!(manager.organize_imports(&cpp, INCLUDES)?, SORTED);
    manager.close_document(&cpp)
}

pub(super) fn advertise(params: &Value, capabilities: &mut Value, arkts: bool) {
    let client = &params["capabilities"]["textDocument"];
    for method in ["documentHighlight", "linkedEditingRange", "codeLens"] {
        assert!(client[method].is_object());
    }
    assert_eq!(client["implementation"]["linkSupport"], true);
    if arkts {
        capabilities["implementationProvider"] = json!({});
    }
    let action = &client["codeAction"];
    assert_eq!(action["dataSupport"], true);
    assert!(
        action["resolveSupport"]["properties"]
            .as_array()
            .unwrap()
            .contains(&json!("edit"))
    );
    assert!(
        action["codeActionLiteralSupport"]["codeActionKind"]["valueSet"]
            .as_array()
            .unwrap()
            .contains(&json!("source.organizeImports"))
    );
    capabilities["documentHighlightProvider"] = json!(true);
    capabilities["linkedEditingRangeProvider"] = json!({});
    capabilities["codeLensProvider"] = json!({"resolveProvider":true});
    capabilities["codeActionProvider"] =
        json!({"codeActionKinds":["source.organizeImports"],"resolveProvider":true});
}

fn range(line: u32, column: u32, end: u32) -> Value {
    json!({"start":{"line":line,"character":column},"end":{"line":line,"character":end}})
}

pub(super) fn respond(
    method: &str,
    params: &Value,
    docs: &HashMap<String, Value>,
) -> Option<Value> {
    let uri = params["textDocument"]["uri"].as_str().unwrap_or_default();
    Some(match method {
        "textDocument/documentHighlight" => {
            assert_eq!(docs[uri]["text"], SOURCE);
            assert!(uri.contains("%20%23"));
            assert_eq!(params["position"], json!({"line":1,"character":6}));
            json!([{"range":range(0,8,9)},{"range":range(1,6,7),"kind":3},{"range":range(1,8,9),"kind":2}])
        }
        "textDocument/linkedEditingRange" => {
            assert_eq!(docs[uri]["text"], SOURCE);
            let first = if params["position"]["character"] == 6 {
                6
            } else {
                7
            };
            json!({"ranges":[range(1,8,9), range(1,first,first+1)],"wordPattern":"[a-z]+"})
        }
        "textDocument/codeLens" => {
            assert_eq!(docs[uri]["text"], SOURCE);
            json!([
                {"range":range(0,8,9),"data":{"id":17}},
                {"range":range(0,8,9),"command":{"title":"2 implementations","command":"mock.navigate"}},
                {"range":range(1,6,7),"command":{"title":"Show graph","command":"mock.graph"}}
            ])
        }
        "textDocument/implementation" => {
            assert_eq!(docs[uri]["text"], SOURCE);
            assert_eq!(params["position"], json!({"line":0,"character":8}));
            json!([
                {"uri":uri,"range":range(1,6,7)},
                {"targetUri":uri,"targetRange":range(1,0,10),"targetSelectionRange":range(1,8,9)}
            ])
        }
        "codeLens/resolve" => {
            assert_eq!(params, &json!({"range":range(0,8,9),"data":{"id":17}}));
            json!({"range":params["range"],"command":{"title":"23 references","command":"mock.refs"}})
        }
        "textDocument/codeAction" => {
            assert_eq!(params["context"]["only"], json!(["source.organizeImports"]));
            assert_eq!(params["context"]["diagnostics"], json!([]));
            let span = &params["range"];
            assert_eq!(span["start"], json!({"line":0,"character":0}));
            if uri.ends_with(".cpp") {
                assert_eq!(docs[uri]["text"], INCLUDES);
                assert_eq!(span["end"], json!({"line":1,"character":14}));
                json!([{"kind":"source.organizeImports","title":"Sort includes","edit":{"changes":{(uri):[{"range":span,"newText":SORTED}]}}}])
            } else {
                assert_eq!(docs[uri]["text"], SOURCE);
                assert_eq!(span["end"], json!({"line":1,"character":16}));
                json!([
                    {"kind":"quickfix","title":"Ignore","edit":{"changes":{(uri):[]}}},
                    {"kind":"source.organizeImports","title":"Disabled","disabled":{"reason":"Not available"},"edit":{"changes":{(uri):[]}}},
                    {"kind":"source.organizeImports","title":"Organize","data":{"uri":uri,"version":docs[uri]["version"]}}
                ])
            }
        }
        "codeAction/resolve" => {
            let mut doc = params["data"].clone();
            let uri = doc["uri"].as_str().unwrap();
            let state = &docs[uri];
            assert_eq!(doc["version"], state["version"]);
            if uri.ends_with("stale.ets") {
                doc["version"] = json!(state["version"].as_i64().unwrap() - 1);
            }
            assert_eq!(params["title"], "Organize");
            json!({"kind":params["kind"],"title":params["title"],"edit":{"documentChanges":[{
                "textDocument":doc,"edits":[{"range":range(0,0,21),"newText":CLEAN}]
            }]}})
        }
        "workspace/executeCommand" => panic!("Code Vision must not execute commands"),
        _ => return None,
    })
}
