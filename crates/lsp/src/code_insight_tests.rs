//! Integration tests for Issue #463: SQLite `index.provider`, `lsp.read`
//! semantic bridge, `Inspect Code` rule integration & suppressions, cross-file
//! `WorkspaceEdit` & command-backed intentions, `completionItem/resolve` &
//! `CompletionWeigher`, dynamic plugin Live/Postfix Templates, and handlers.
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use open_deveco_core::plugin::host::LspPoint;
use open_deveco_core::plugin::point::ExtensionPoint;
use open_deveco_core::plugin::point::code_insight::{
    CompletionWeighOutput, CompletionWeigher, CompletionWeightAdjustment, EnterHandlerAction,
    EnterHandlerProvider, IndexFileInput, IndexFileOutput, IndexProvider, IndexStubEntry,
    InspectionFinding, InspectionInput, InspectionOutput, InspectionProvider,
    LiveTemplateEvalOutput, LiveTemplateProvider, LiveTemplateVarValue, PostfixEvalOutput,
    PostfixTemplateProvider, RuleTextEdit, TextSpan, TypedHandlerAction, TypedHandlerProvider,
};
use open_deveco_core::plugin::{
    Catalog, Extension, Language, PluginInfo, PluginService, Request, Response,
};
use open_deveco_core::{
    DiagnosticSeverity, LanguageId, LspService, TextEdit, TextPosition, TextRange,
    ToolchainSettings, WatchedFileChange, WatchedFileKind,
};
use serde_json::{Value, json};

use crate::LspManager;

struct FullCodeInsightHost {
    catalog: Arc<Catalog>,
    index_calls: Mutex<Vec<String>>,
    inspect_calls: AtomicUsize,
    resolve_calls: AtomicUsize,
    command_calls: Mutex<Vec<String>>,
}

impl FullCodeInsightHost {
    fn new(workspace_edit_grants: bool) -> Self {
        let mut permissions = vec![
            "syntax.read".into(),
            "editor.read-document".into(),
            "lsp.read".into(),
        ];
        if workspace_edit_grants {
            permissions.push("editor.read-workspace".into());
            permissions.push("editor.edit-workspace".into());
        }
        let catalog = Arc::new(Catalog {
            generation: 1,
            workspace_active: true,
            plugins: vec![PluginInfo {
                id: "insight".into(),
                version: "1.2.0".into(),
                enabled: true,
                permissions,
                ..Default::default()
            }],
            languages: vec![Language {
                id: "demolang".into(),
                plugin_id: "insight".into(),
                extensions: vec!["demo".into()],
                providers: vec![
                    "completion".into(),
                    "codeAction".into(),
                    "diagnostics".into(),
                ],
                workspace: true,
                ..Default::default()
            }],
            extensions: vec![
                Extension {
                    id: "insight.indexer".into(),
                    plugin_id: "insight".into(),
                    point: IndexProvider::ID.into(),
                    version: 1,
                    executable: true,
                    config: json!({
                        "languages": ["arkts", "plugin:demolang"],
                        "extensions": ["ets", "demo"],
                        "stub_version": 2
                    }),
                },
                Extension {
                    id: "insight.linter".into(),
                    plugin_id: "insight".into(),
                    point: InspectionProvider::ID.into(),
                    version: 1,
                    executable: true,
                    config: json!({
                        "languages": ["arkts", "plugin:demolang"],
                        "rules": [{
                            "id": "insight/no-magic",
                            "group": "Plugin Security",
                            "severity": "warn",
                            "title": "Avoid magic token",
                            "description": "Flags MAGIC_TOKEN literals.",
                            "enabled": true,
                            "supports_fix": true
                        }]
                    }),
                },
                Extension {
                    id: "insight.weigher".into(),
                    plugin_id: "insight".into(),
                    point: CompletionWeigher::ID.into(),
                    version: 1,
                    executable: true,
                    config: json!({
                        "languages": ["arkts", "plugin:demolang"],
                        "priority": 100
                    }),
                },
                Extension {
                    id: "insight.live".into(),
                    plugin_id: "insight".into(),
                    point: LiveTemplateProvider::ID.into(),
                    version: 1,
                    executable: true,
                    config: json!({
                        "templates": [{
                            "abbreviation": "dlog",
                            "description": "Dynamic scoped log",
                            "body": "console.info('$DYNAMIC_TAG$', $1);$END$",
                            "scopes": ["arkts_statement", "arkts_expression", "typescript", "arkts"],
                            "file_patterns": ["*.ets"],
                            "expand_variables": true
                        }]
                    }),
                },
                Extension {
                    id: "insight.postfix".into(),
                    plugin_id: "insight".into(),
                    point: PostfixTemplateProvider::ID.into(),
                    version: 1,
                    executable: true,
                    config: json!({
                        "templates": [{
                            "key": "wraperr",
                            "description": "Wrap with try/error helper",
                            "example": "tryWrap(expr)",
                            "languages": ["arkts"],
                            "body": "tryWrap($EXPR$)$END$",
                            "priority": 50,
                            "dynamic": true
                        }]
                    }),
                },
                Extension {
                    id: "insight.typed".into(),
                    plugin_id: "insight".into(),
                    point: TypedHandlerProvider::ID.into(),
                    version: 1,
                    executable: true,
                    config: json!({
                        "languages": ["arkts", "plugin:demolang"],
                        "trigger_chars": ["."],
                        "priority": 20
                    }),
                },
                Extension {
                    id: "insight.enter".into(),
                    plugin_id: "insight".into(),
                    point: EnterHandlerProvider::ID.into(),
                    version: 1,
                    executable: true,
                    config: json!({
                        "languages": ["arkts", "plugin:demolang"],
                        "priority": 20
                    }),
                },
            ],
            ..Catalog::default()
        });
        Self {
            catalog,
            index_calls: Mutex::new(Vec::new()),
            inspect_calls: AtomicUsize::new(0),
            resolve_calls: AtomicUsize::new(0),
            command_calls: Mutex::new(Vec::new()),
        }
    }
}

impl PluginService for FullCodeInsightHost {
    fn catalog(&self) -> Arc<Catalog> {
        self.catalog.clone()
    }

    fn invoke(&self, req: Request) -> Result<Response, String> {
        match req.kind.as_str() {
            "extension" => match req.command.as_str() {
                "insight.indexer" => {
                    let input: IndexFileInput = serde_json::from_value(req.data).unwrap();
                    self.index_calls.lock().unwrap().push(input.uri.clone());
                    let mut stubs = Vec::new();
                    for (line_idx, line) in input.text.lines().enumerate() {
                        if let Some(pos) = line.find("StubKey") {
                            let name = line[pos..]
                                .split(|c: char| !(c.is_alphanumeric() || c == '_'))
                                .next()
                                .unwrap_or("StubKey")
                                .to_owned();
                            stubs.push(IndexStubEntry {
                                key: name.clone(),
                                kind: "function".into(),
                                name,
                                container: Some(input.uri.clone()),
                                start_line: line_idx as u32,
                                start_col: pos as u32,
                                end_line: line_idx as u32,
                                end_col: (pos + 7) as u32,
                                payload: json!({ "indexedFrom": input.uri }),
                            });
                        }
                    }
                    Ok(Response {
                        data: serde_json::to_value(IndexFileOutput { stubs }).unwrap(),
                        ..Default::default()
                    })
                }
                "insight.linter" => {
                    self.inspect_calls.fetch_add(1, Ordering::Relaxed);
                    let input: InspectionInput = serde_json::from_value(req.data).unwrap();
                    let mut findings = Vec::new();
                    if input
                        .enabled_rules
                        .get("insight/no-magic")
                        .map(String::as_str)
                        != Some("off")
                    {
                        for (line_idx, line) in input.text.lines().enumerate() {
                            if let Some(col) = line.find("MAGIC_TOKEN") {
                                let want_fix =
                                    input.fix_codes.iter().any(|c| c == "insight/no-magic");
                                findings.push(InspectionFinding {
                                    code: "insight/no-magic".into(),
                                    severity: input
                                        .enabled_rules
                                        .get("insight/no-magic")
                                        .cloned()
                                        .unwrap_or_else(|| "warn".into()),
                                    message: "Avoid MAGIC_TOKEN".into(),
                                    range: TextSpan {
                                        start_line: line_idx as u32,
                                        start_col: col as u32,
                                        end_line: line_idx as u32,
                                        end_col: (col + 11) as u32,
                                    },
                                    fix_title: Some("Replace MAGIC_TOKEN".into()),
                                    fix_edits: if want_fix {
                                        vec![RuleTextEdit {
                                            range: TextSpan {
                                                start_line: line_idx as u32,
                                                start_col: col as u32,
                                                end_line: line_idx as u32,
                                                end_col: (col + 11) as u32,
                                            },
                                            new_text: "SAFE_TOKEN".into(),
                                        }]
                                    } else {
                                        Vec::new()
                                    },
                                });
                            }
                        }
                    }
                    Ok(Response {
                        data: serde_json::to_value(InspectionOutput { findings }).unwrap(),
                        ..Default::default()
                    })
                }
                "insight.weigher" => {
                    let input: open_deveco_core::plugin::point::code_insight::CompletionWeighInput =
                        serde_json::from_value(req.data).unwrap();
                    let weights = input
                        .candidates
                        .into_iter()
                        .map(|c| CompletionWeightAdjustment {
                            index: c.index,
                            weight: if c.label == "preferredCandidate" {
                                500
                            } else {
                                10
                            },
                            sort_text: None,
                        })
                        .collect();
                    Ok(Response {
                        data: serde_json::to_value(CompletionWeighOutput { weights }).unwrap(),
                        ..Default::default()
                    })
                }
                "insight.live" => Ok(Response {
                    data: serde_json::to_value(LiveTemplateEvalOutput {
                        variables: BTreeMap::from([(
                            "DYNAMIC_TAG".into(),
                            LiveTemplateVarValue {
                                value: "MOD_463".into(),
                                choices: vec!["MOD_463".into()],
                            },
                        )]),
                    })
                    .unwrap(),
                    ..Default::default()
                }),
                "insight.postfix" => Ok(Response {
                    data: serde_json::to_value(PostfixEvalOutput {
                        applicable: true,
                        replacement: Some("tryWrap($EXPR$)$END$".into()),
                        cursor_offset: None,
                    })
                    .unwrap(),
                    ..Default::default()
                }),
                "insight.typed" => Ok(Response {
                    data: serde_json::to_value(TypedHandlerAction {
                        handled: true,
                        stop_propagation: true,
                        edits: vec![RuleTextEdit {
                            range: TextSpan {
                                start_line: 0,
                                start_col: req.data["character"].as_u64().unwrap_or(0) as u32,
                                end_line: 0,
                                end_col: req.data["character"].as_u64().unwrap_or(0) as u32,
                            },
                            new_text: "/*hint*/".into(),
                        }],
                        cursor: Some((0, 0)),
                        trigger_completion: true,
                        trigger_parameter_info: false,
                    })
                    .unwrap(),
                    ..Default::default()
                }),
                "insight.enter" => Ok(Response {
                    data: serde_json::to_value(EnterHandlerAction {
                        handled: true,
                        stop_propagation: true,
                        edits: vec![RuleTextEdit {
                            range: TextSpan {
                                start_line: 0,
                                start_col: req.data["character"].as_u64().unwrap_or(0) as u32,
                                end_line: 0,
                                end_col: req.data["character"].as_u64().unwrap_or(0) as u32,
                            },
                            new_text: "\n  // continue".into(),
                        }],
                        cursor: Some((1, 13)),
                    })
                    .unwrap(),
                    ..Default::default()
                }),
                other => Err(format!("Unknown extension command {other}")),
            },
            "completion" => Ok(Response {
                data: json!([
                    { "label": "normalCandidate", "kind": 3 },
                    { "label": "preferredCandidate", "kind": 3, "data": { "token": 42 } }
                ]),
                ..Default::default()
            }),
            "completionResolve" => {
                self.resolve_calls.fetch_add(1, Ordering::Relaxed);
                let label = req.data["label"].as_str().unwrap_or_default().to_owned();
                Ok(Response {
                    data: json!({
                        "label": label,
                        "detail": "resolved detail()",
                        "documentation": { "kind": "markdown", "value": "Resolved from Wasm plugin" },
                        "additionalTextEdits": [{
                            "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 0 } },
                            "newText": "import { helper } from './peer';\n"
                        }]
                    }),
                    ..Default::default()
                })
            }
            "codeAction" => {
                let docs = req.data["workspaceDocuments"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                let mut actions = vec![json!({
                    "title": "Apply command intention",
                    "kind": "quickfix.intention",
                    "command": {
                        "command": "insight.applyFix",
                        "arguments": ["from-intention"]
                    }
                })];
                if let Some(peer) = docs.first().and_then(|d| d["uri"].as_str()) {
                    let peer_ver = docs[0]["version"].clone();
                    let cur_ver = req.data["textDocument"]["version"].clone();
                    actions.push(json!({
                        "title": "Cross-file WorkspaceEdit fix",
                        "kind": "refactor.crossfile",
                        "isPreferred": true,
                        "edit": {
                            "documentChanges": [
                                {
                                    "textDocument": { "uri": "open-deveco:current", "version": cur_ver },
                                    "edits": [{ "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 0 } }, "newText": "// cur\n" }]
                                },
                                {
                                    "textDocument": { "uri": peer, "version": peer_ver },
                                    "edits": [{ "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 0 } }, "newText": "// peer\n" }]
                                }
                            ]
                        }
                    }));
                }
                Ok(Response {
                    data: Value::Array(actions),
                    ..Default::default()
                })
            }
            "command" => {
                self.command_calls.lock().unwrap().push(req.command.clone());
                Ok(Response {
                    data: json!({
                        "edit": {
                            "changes": {
                                "open-deveco:current": [{
                                    "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 0 } },
                                    "newText": "// command applied\n"
                                }]
                            }
                        }
                    }),
                    ..Default::default()
                })
            }
            "diagnostics" => Ok(Response {
                data: json!([]),
                ..Default::default()
            }),
            other => Err(format!("Unsupported request kind {other}")),
        }
    }
}

#[test]
fn lsp_read_semantic_bridge_resolves_builtin_symbols_within_workspace_and_blocks_reentrancy() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let entry = root.join("entry.ets");
    let source = "class Greeter {\n  greet(): string {\n    return 'hi';\n  }\n}\nconst g = new Greeter();\ng.greet();\n";
    std::fs::write(&entry, source).unwrap();

    let host = Arc::new(FullCodeInsightHost::new(true));
    let manager = Arc::new(LspManager::with_plugins(host));
    manager.configure_workspace(root, &ToolchainSettings::default());
    manager
        .open_document(&entry, LanguageId::ArkTs, source)
        .unwrap();

    let bridge = manager.as_lsp_read_bridge();
    let syms = bridge
        .document_symbols("insight", root, "entry.ets")
        .unwrap();
    assert!(syms.iter().any(|s| s.name == "Greeter"));

    // Usage of `Greeter` on line 5 (`const g = new Greeter();`) resolves inside workspace.
    let col = "const g = new ".len() as u32;
    let defs = bridge
        .definition(
            "insight",
            root,
            "entry.ets",
            LspPoint {
                line: 5,
                character: col,
            },
        )
        .unwrap();
    assert!(
        !defs.is_empty(),
        "expected offline ArkTS definition via bridge"
    );
    assert_eq!(defs[0].path, "entry.ets");

    // Hover resolves info without re-entering plugins.
    let hover = bridge
        .hover(
            "insight",
            root,
            "entry.ets",
            LspPoint {
                line: 5,
                character: col,
            },
        )
        .unwrap();
    assert!(hover.is_some());

    // Traversal outside workspace is rejected.
    assert!(
        bridge
            .hover("insight", root, "../escape.ets", LspPoint::default())
            .is_err()
    );
}

#[test]
fn sqlite_index_provider_persists_across_restarts_and_updates_incrementally() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("proj");
    let db_path = dir.path().join("stub_index.sqlite");
    std::fs::create_dir_all(&root).unwrap();

    let a_ets = root.join("alpha.ets");
    let b_demo = root.join("beta.demo");
    std::fs::write(&a_ets, "export function StubKeyAlpha() { return 1; }\n").unwrap();
    std::fs::write(&b_demo, "fn StubKeyBeta() {}\n").unwrap();

    let host1 = Arc::new(FullCodeInsightHost::new(true));
    let m1 = LspManager::with_plugins(host1.clone()).with_plugin_index_db_path(&db_path);
    m1.configure_workspace(&root, &ToolchainSettings::default());
    m1.set_workspace_files(&root, vec![a_ets.clone(), b_demo.clone()]);

    let total = m1.sync_plugin_stub_index().unwrap();
    assert_eq!(total, 2);
    assert_eq!(host1.index_calls.lock().unwrap().len(), 2);
    host1.index_calls.lock().unwrap().clear();

    // Key lookup hits SQLite directly without invoking Wasm again.
    let hits = m1.query_plugin_stubs("StubKeyAlpha", true).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].path, a_ets);
    assert!(host1.index_calls.lock().unwrap().is_empty());

    // Workspace symbols surface persisted stubs cleanly.
    let syms = m1.workspace_symbols("StubKeyBeta").unwrap();
    assert_eq!(syms.len(), 1);
    assert_eq!(syms[0].file, b_demo);

    // Changing only alpha.ets updates ONLY alpha.ets in SQLite on sync.
    std::fs::write(
        &a_ets,
        "export function StubKeyAlpha() { return 2; }\nexport function StubKeyGamma() {}\n",
    )
    .unwrap();
    m1.did_change_watched_files(&[WatchedFileChange {
        path: a_ets.clone(),
        kind: WatchedFileKind::Changed,
    }])
    .unwrap();
    assert_eq!(host1.index_calls.lock().unwrap().as_slice(), &["alpha.ets"]);
    assert_eq!(
        m1.query_plugin_stubs("StubKeyGamma", true).unwrap().len(),
        1
    );

    // Restarting with a fresh LspManager preserves stubs on disk and avoids re-indexing unchanged files!
    let host2 = Arc::new(FullCodeInsightHost::new(true));
    let m2 = LspManager::with_plugins(host2.clone()).with_plugin_index_db_path(&db_path);
    m2.configure_workspace(&root, &ToolchainSettings::default());
    m2.set_workspace_files(&root, vec![a_ets.clone(), b_demo.clone()]);

    assert_eq!(m2.query_plugin_stubs("StubKeyBeta", true).unwrap().len(), 1);
    assert_eq!(m2.sync_plugin_stub_index().unwrap(), 3);
    assert!(
        host2.index_calls.lock().unwrap().is_empty(),
        "unchanged files should skip Wasm re-indexing after restart: {:?}",
        host2.index_calls.lock().unwrap()
    );

    // Deletion prunes stale SQLite rows.
    std::fs::remove_file(&b_demo).unwrap();
    m2.did_change_watched_files(&[WatchedFileChange {
        path: b_demo,
        kind: WatchedFileKind::Deleted,
    }])
    .unwrap();
    assert!(
        m2.query_plugin_stubs("StubKeyBeta", true)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn inspect_code_profiles_suppressions_and_fixes_integrate_plugin_rules() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let ets = root.join("main.ets");
    let demo = root.join("extra.demo");

    std::fs::write(
        &ets,
        "const a = MAGIC_TOKEN;\n// noinspection insight/no-magic\nconst b = MAGIC_TOKEN;\n",
    )
    .unwrap();
    std::fs::write(&demo, "let d = MAGIC_TOKEN;\n").unwrap();

    let host = Arc::new(FullCodeInsightHost::new(true));
    let manager = LspManager::with_plugins(host);
    manager.configure_workspace(root, &ToolchainSettings::default());

    let rules = manager.load_lint_rules(root).unwrap();
    let mut magic_rule = rules
        .iter()
        .find(|r| r.code == "insight/no-magic")
        .expect("plugin rule visible in Inspect Code catalog")
        .clone();
    assert_eq!(magic_rule.group, "Plugin Security");
    assert_eq!(magic_rule.severity, DiagnosticSeverity::Warning);

    // Workspace scan respects inline `// noinspection` suppression on line 3.
    let rows = manager
        .lint_selection(
            root,
            None,
            &["Plugin Security".into()],
            None,
            &Default::default(),
        )
        .unwrap();
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().any(|r| r.file == ets && r.line == 1));
    assert!(rows.iter().any(|r| r.file == demo && r.line == 1));

    // Persist severity override `error` to code-linter.json5 and re-verify.
    magic_rule.severity = DiagnosticSeverity::Error;
    let cfg_path = manager
        .save_lint_rules(root, &[magic_rule.clone()])
        .unwrap();
    assert!(
        std::fs::read_to_string(&cfg_path)
            .unwrap()
            .contains("insight/no-magic")
    );

    let updated = manager
        .lint_selection(
            root,
            None,
            &["Plugin Security".into()],
            None,
            &Default::default(),
        )
        .unwrap();
    assert!(
        updated
            .iter()
            .all(|r| r.severity == DiagnosticSeverity::Error)
    );

    // Partial quick fixes repair selected plugin findings cleanly.
    let ets_content = std::fs::read_to_string(&ets).unwrap();
    let ets_rows: Vec<_> = updated.iter().filter(|r| r.file == ets).cloned().collect();
    let edits = manager
        .fix_lint_findings(&ets, &ets_content, &ets_rows)
        .unwrap();
    let fixed = TextEdit::apply_all(&ets_content, &edits).unwrap();
    assert!(fixed.contains("const a = SAFE_TOKEN;"));
    assert!(fixed.contains("const b = MAGIC_TOKEN;"));

    // Turning rule off removes plugin findings completely.
    magic_rule.enabled = false;
    manager.save_lint_rules(root, &[magic_rule]).unwrap();
    let silenced = manager.lint_workspace(root).unwrap();
    assert!(
        !silenced
            .iter()
            .any(|r| r.code.as_deref() == Some("insight/no-magic"))
    );
}

#[test]
fn code_actions_support_cross_file_workspace_edit_with_permissions_and_command_intentions() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let main = root.join("main.demo");
    let peer = root.join("peer.demo");
    std::fs::write(&main, "x()").unwrap();
    std::fs::write(&peer, "y()").unwrap();

    // Without workspace permissions, cross-file edits are not exposed.
    let unprivileged = LspManager::with_plugins(Arc::new(FullCodeInsightHost::new(false)));
    unprivileged.configure_workspace(root, &ToolchainSettings::default());
    unprivileged
        .open_document(&main, LanguageId::Plugin, "x()")
        .unwrap();
    unprivileged
        .open_document(&peer, LanguageId::Plugin, "y()")
        .unwrap();
    let limited_actions = unprivileged
        .code_actions(&main, "x()", TextRange::default())
        .unwrap();
    assert!(
        !limited_actions
            .iter()
            .any(|a| a.title.contains("Cross-file"))
    );

    // With `editor.read-workspace` + `editor.edit-workspace`, cross-file WorkspaceEdit binds cleanly.
    let host = Arc::new(FullCodeInsightHost::new(true));
    let manager = LspManager::with_plugins(host.clone());
    manager.configure_workspace(root, &ToolchainSettings::default());
    manager
        .open_document(&main, LanguageId::Plugin, "x()")
        .unwrap();
    manager
        .open_document(&peer, LanguageId::Plugin, "y()")
        .unwrap();

    let actions = manager
        .code_actions(&main, "x()", TextRange::default())
        .unwrap();
    let cross = actions
        .iter()
        .find(|a| a.title == "Cross-file WorkspaceEdit fix")
        .expect("cross-file WorkspaceEdit returned");
    let edit = cross.edit.as_ref().unwrap();
    assert!(edit.snapshot.is_some());
    assert_eq!(edit.file_edits.len(), 2);
    manager.validate_workspace_edit(edit).unwrap();

    // Command-backed IntentionAction resolves & executes via LspManager cleanly.
    let intention = actions
        .iter()
        .find(|a| a.title == "Apply command intention")
        .expect("command-backed intention present");
    assert!(intention.edit.is_none());
    let applied = manager
        .execute_code_action(&main, "x()", intention)
        .unwrap()
        .expect("command produced WorkspaceEdit");
    manager.validate_workspace_edit(&applied).unwrap();
    assert_eq!(
        host.command_calls.lock().unwrap().as_slice(),
        &["insight.applyFix"]
    );
}

#[test]
fn completion_resolve_and_completion_weigher_rank_and_enrich_candidates() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("demo.demo");
    std::fs::write(&file, "pref").unwrap();

    let host = Arc::new(FullCodeInsightHost::new(true));
    let manager = LspManager::with_plugins(host.clone());
    manager
        .open_document(&file, LanguageId::Plugin, "pref")
        .unwrap();

    let items = manager
        .complete(&file, "pref", TextPosition { line: 0, column: 4 })
        .unwrap();
    assert_eq!(items[0].label, "preferredCandidate");
    assert!(items[0].resolve_id.is_some());

    let resolved = manager
        .resolve_completion(&file, "pref", &items[0])
        .unwrap();
    assert_eq!(resolved.detail.as_deref(), Some("resolved detail()"));
    assert_eq!(
        resolved.documentation.as_deref(),
        Some("Resolved from Wasm plugin")
    );
    assert_eq!(
        resolved.additional_text_edits[0].new_text,
        "import { helper } from './peer';\n"
    );
    assert!(resolved.resolve_id.is_none());
    assert_eq!(host.resolve_calls.load(Ordering::Relaxed), 1);

    // Editing document invalidates stale completion resolve candidate.
    manager
        .change_document(&file, LanguageId::Plugin, "pref2")
        .unwrap();
    assert!(
        manager
            .resolve_completion(&file, "pref2", &items[0])
            .is_err()
    );
}

#[test]
fn plugin_live_templates_postfix_and_typed_enter_handlers_work_end_to_end() {
    let dir = tempfile::tempdir().unwrap();
    let ets = dir.path().join("Index.ets");
    let src = "function demo() {\n  items.wraperr\n}\n";
    let host = Arc::new(FullCodeInsightHost::new(true));
    let manager = LspManager::with_plugins(host);

    let catalog = manager
        .live_template_catalog(&ets, src, TextPosition { line: 1, column: 4 }, &[])
        .unwrap();
    let dlog = catalog
        .iter()
        .find(|t| t.abbreviation == "dlog")
        .expect("dynamic plugin live template present");
    assert!(dlog.body.contains("MOD_463"));

    let postfix = manager
        .postfix_expansion(
            &ets,
            src,
            TextPosition {
                line: 1,
                column: 15,
            },
            &[],
        )
        .unwrap()
        .expect("dynamic plugin postfix matches");
    assert_eq!(postfix.expanded.text, "tryWrap(items)");

    let typed = manager
        .handle_typed_char(&ets, "obj.", TextPosition { line: 0, column: 4 }, '.')
        .unwrap();
    assert!(typed.handled);
    assert!(typed.trigger_completion);
    assert_eq!(typed.text, "obj./*hint*/");

    let entered = manager
        .handle_enter(&ets, "if (ok) {", TextPosition { line: 0, column: 9 }, "  ")
        .unwrap();
    assert!(entered.handled);
    assert_eq!(entered.text, "if (ok) {\n  // continue");
}

#[test]
fn stub_index_close_preserves_disk_stubs_filters_in_sql_and_cleans_disabled_providers() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("proj");
    let db_path = dir.path().join("stubs.sqlite");
    std::fs::create_dir_all(&root).unwrap();

    let a_ets = root.join("alpha.ets");
    let readme = root.join("README.md");
    std::fs::write(&a_ets, "export function StubKeepMe() {}\n").unwrap();
    std::fs::write(&readme, "export function StubIgnoreMd() {}\n").unwrap();

    let catalog = Arc::new(Catalog {
        generation: 1,
        workspace_active: true,
        plugins: vec![PluginInfo {
            id: "extidx".into(),
            version: "1.0.0".into(),
            enabled: true,
            permissions: vec!["editor.read-document".into()],
            ..Default::default()
        }],
        extensions: vec![Extension {
            id: "extidx.ets".into(),
            plugin_id: "extidx".into(),
            point: IndexProvider::ID.into(),
            version: 1,
            executable: true,
            config: json!({
                "languages": [],
                "extensions": ["ets"],
                "stub_version": 1
            }),
        }],
        ..Default::default()
    });

    struct ExtOnlyHost(Arc<Catalog>);
    impl PluginService for ExtOnlyHost {
        fn catalog(&self) -> Arc<Catalog> {
            self.0.clone()
        }
        fn invoke(&self, req: Request) -> Result<Response, String> {
            let input: IndexFileInput = serde_json::from_value(req.data).unwrap();
            let mut stubs = Vec::new();
            for (line_idx, line) in input.text.lines().enumerate() {
                if let Some(after) = line.split("function ").nth(1)
                    && let Some(name) = after.split('(').next()
                {
                    stubs.push(IndexStubEntry {
                        key: name.to_owned(),
                        kind: "function".into(),
                        name: name.to_owned(),
                        container: None,
                        start_line: line_idx as u32,
                        start_col: 0,
                        end_line: line_idx as u32,
                        end_col: line.len() as u32,
                        payload: Value::Null,
                    });
                }
            }
            Ok(Response {
                data: serde_json::to_value(IndexFileOutput { stubs }).unwrap(),
                ..Response::default()
            })
        }
    }

    let manager = LspManager::with_plugins(Arc::new(ExtOnlyHost(catalog)))
        .with_plugin_index_db_path(&db_path);
    manager.configure_workspace(&root, &ToolchainSettings::default());
    manager.set_workspace_files(&root, vec![a_ets.clone(), readme.clone()]);
    manager.sync_plugin_stub_index().unwrap();

    // Extension-only filter (`languages = [], extensions = ["ets"]`) ignores `.md`.
    assert_eq!(
        manager
            .query_plugin_stubs("StubKeepMe", true)
            .unwrap()
            .len(),
        1
    );
    assert!(
        manager
            .query_plugin_stubs("StubIgnoreMd", true)
            .unwrap()
            .is_empty()
    );

    // Open -> unsaved edit -> close WITHOUT flushing preserves/reverts to disk stubs cleanly.
    manager
        .open_document(
            &a_ets,
            LanguageId::ArkTs,
            "export function StubKeepMe() {}\n",
        )
        .unwrap();
    manager
        .change_document(
            &a_ets,
            LanguageId::ArkTs,
            "export function StubUnsaved() {}\n",
        )
        .unwrap();
    manager.close_document(&a_ets).unwrap();
    assert_eq!(
        manager
            .query_plugin_stubs("StubKeepMe", true)
            .unwrap()
            .len(),
        1
    );
    assert!(
        manager
            .query_plugin_stubs("StubUnsaved", true)
            .unwrap()
            .is_empty()
    );

    // >512 stale rows from another provider sharing the same key must NOT starve active stubs under LIMIT 512.
    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        let mut stmt = conn
            .prepare(
                "INSERT INTO stub_entries
                 (provider_id, path, key, kind, name, container, start_line, start_col, end_line, end_col, payload_json)
                 VALUES (?1, ?2, ?3, 'function', 'StubKeepMe', NULL, 0, 0, 0, 1, 'null')",
            )
            .unwrap();
        for i in 0..600 {
            stmt.execute(rusqlite::params![
                format!("aa_disabled.{i}"),
                format!("stale_{i}.ets"),
                "StubKeepMe"
            ])
            .unwrap();
        }
    }
    let filtered = manager.query_plugin_stubs("StubKeepMe", true).unwrap();
    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0].provider_id, "extidx.ets");

    // Removing all active providers and calling sync prunes stale SQLite rows.
    struct DisabledHost;
    impl PluginService for DisabledHost {
        fn catalog(&self) -> Arc<Catalog> {
            Arc::new(Catalog {
                generation: 2,
                workspace_active: true,
                ..Default::default()
            })
        }
    }
    let disabled =
        LspManager::with_plugins(Arc::new(DisabledHost)).with_plugin_index_db_path(&db_path);
    disabled.configure_workspace(&root, &ToolchainSettings::default());
    assert_eq!(disabled.sync_plugin_stub_index().unwrap(), 0);
    let conn = rusqlite::Connection::open(&db_path).unwrap();
    let count: i64 = conn
        .query_row("SELECT COUNT(*) FROM stub_entries", [], |r| r.get(0))
        .unwrap();
    assert_eq!(count, 0);
}

#[test]
fn inspection_isolates_failing_plugins_and_weigher_preserves_equal_score_order() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let ets = root.join("Check.ets");
    let content = "debugger;\nconst x = HEALTHY_TOKEN;\n";
    std::fs::write(&ets, content).unwrap();

    let catalog = Arc::new(Catalog {
        generation: 1,
        workspace_active: true,
        plugins: vec![
            PluginInfo {
                id: "broken".into(),
                version: "1.0.0".into(),
                enabled: true,
                permissions: vec!["editor.read-document".into()],
                ..Default::default()
            },
            PluginInfo {
                id: "healthy".into(),
                version: "1.0.0".into(),
                enabled: true,
                permissions: vec!["editor.read-document".into()],
                ..Default::default()
            },
        ],
        extensions: vec![
            Extension {
                id: "broken.linter".into(),
                plugin_id: "broken".into(),
                point: InspectionProvider::ID.into(),
                version: 1,
                executable: true,
                config: json!({
                    "languages": ["arkts"],
                    "rules": [{
                        "id": "broken/fail",
                        "group": "Plugin",
                        "severity": "error",
                        "title": "Broken",
                        "description": "",
                        "enabled": true,
                        "supports_fix": false
                    }]
                }),
            },
            Extension {
                id: "healthy.linter".into(),
                plugin_id: "healthy".into(),
                point: InspectionProvider::ID.into(),
                version: 1,
                executable: true,
                config: json!({
                    "languages": ["arkts"],
                    "rules": [{
                        "id": "healthy/no-token",
                        "group": "Plugin",
                        "severity": "warn",
                        "title": "Healthy",
                        "description": "",
                        "enabled": true,
                        "supports_fix": true
                    }]
                }),
            },
        ],
        ..Default::default()
    });

    struct PartialInspectHost(Arc<Catalog>);
    impl PluginService for PartialInspectHost {
        fn catalog(&self) -> Arc<Catalog> {
            self.0.clone()
        }
        fn invoke(&self, req: Request) -> Result<Response, String> {
            if req.command == "broken.linter" {
                return Err("simulated plugin trap".into());
            }
            let input: InspectionInput = serde_json::from_value(req.data).unwrap();
            let mut findings = Vec::new();
            if let Some(col) = input
                .text
                .lines()
                .nth(1)
                .and_then(|l| l.find("HEALTHY_TOKEN"))
            {
                findings.push(InspectionFinding {
                    code: "healthy/no-token".into(),
                    severity: "warn".into(),
                    message: "Replace HEALTHY_TOKEN".into(),
                    range: TextSpan {
                        start_line: 1,
                        start_col: col as u32,
                        end_line: 1,
                        end_col: (col + "HEALTHY_TOKEN".len()) as u32,
                    },
                    fix_title: Some("Replace".into()),
                    fix_edits: vec![RuleTextEdit {
                        range: TextSpan {
                            start_line: 1,
                            start_col: col as u32,
                            end_line: 1,
                            end_col: (col + "HEALTHY_TOKEN".len()) as u32,
                        },
                        new_text: "SAFE_VALUE".into(),
                    }],
                });
            }
            Ok(Response {
                data: serde_json::to_value(InspectionOutput { findings }).unwrap(),
                ..Response::default()
            })
        }
    }

    let manager = LspManager::with_plugins(Arc::new(PartialInspectHost(catalog)));
    manager.configure_workspace(root, &ToolchainSettings::default());
    let diags = manager.lint_document(&ets, content).unwrap();
    assert!(
        diags
            .iter()
            .any(|d| d.code.as_deref() == Some("no-debugger"))
    );
    assert!(
        diags
            .iter()
            .any(|d| d.code.as_deref() == Some("healthy/no-token"))
    );

    let plugin_diags: Vec<_> = diags
        .iter()
        .filter(|d| d.code.as_deref() == Some("healthy/no-token"))
        .cloned()
        .collect();
    let fixes = manager
        .fix_lint_findings(&ets, content, &plugin_diags)
        .unwrap();
    assert_eq!(fixes.len(), 1);
    assert_eq!(fixes[0].new_text, "SAFE_VALUE");

    // Completion weigher tie-breaks equal-score items by original relevance order.
    let mut items = vec![
        (
            open_deveco_core::CompletionItem {
                label: "zetaFirst".into(),
                kind: open_deveco_core::CompletionKind::Function,
                detail: None,
                documentation: None,
                insert_text: None,
                range: None,
                filter_text: None,
                sort_text: Some("zzzz".into()),
                additional_text_edits: Vec::new(),
                resolve_id: None,
            },
            None,
        ),
        (
            open_deveco_core::CompletionItem {
                label: "alphaSecond".into(),
                kind: open_deveco_core::CompletionKind::Function,
                detail: None,
                documentation: None,
                insert_text: None,
                range: None,
                filter_text: None,
                sort_text: Some("aaaa".into()),
                additional_text_edits: Vec::new(),
                resolve_id: None,
            },
            None,
        ),
    ];
    manager.apply_completion_weighers(&ets, "", TextPosition::default(), &mut items);
    assert_eq!(items[0].0.label, "zetaFirst");
    assert_eq!(items[1].0.label, "alphaSecond");
}
