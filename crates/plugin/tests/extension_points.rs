//! End-to-end Wasm component integration tests for Issue #467 extension points and pre-hooks:
//! - `run.configurationType` (schema validation, runnable matching, real Wasm execution)
//! - Bounded pre-lifecycle hooks (`document.willSave`, `build.before`, `vcs.preCommit`, timeout safety)
//! - HarmonyOS domain extension points (`device.inspectorAction`, `profiler.analyzer`,
//!   `preview.inspectorExtension`, `ai.inlineCompletion`, `ai.contextProvider`, `ai.tool`)

use open_deveco_core::plugin::{
    AiContextProviderInput, AiInlineCompletionInput, BuildBeforeInput, ExtensionPoint as _,
    PluginRunConfigAction, PluginService, RunConfigurationTypePoint, VcsPreCommitInput,
    WillSaveInput, ai_tools, collect_ai_context, device_inspector_actions,
    execute_plugin_run_configuration, invoke_ai_inline_completion, invoke_ai_tool,
    match_runnable_configuration, preview_inspector_extensions, profiler_analyzers,
    run_configuration_types, run_device_inspector_action, run_preview_inspector_extensions,
    run_profiler_analyzers, validate_plugin_run_configuration,
};
use open_deveco_core::{
    PreviewNode, PreviewSnapshot, ProfileHotspot, ProfileReport, ProfileSampleKind,
    UiInspectorNode, UiInspectorSnapshot,
};
use open_deveco_plugin::PluginHost;
use serde_json::Value;
use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

fn wasm_fixture(response_json: &Value, body: &str) -> Vec<u8> {
    let text = response_json.to_string();
    let len = text.len() as u32;
    assert!(len <= 4000, "fixture response too large for single page");
    let len_hex: String = len
        .to_le_bytes()
        .iter()
        .map(|b| format!("\\{b:02x}"))
        .collect();
    let payload_hex: String = text.bytes().map(|b| format!("\\{b:02x}")).collect();
    wat::parse_str(format!(
        r#"(component
            (core module $m
                (memory (export "memory") 1)
                (data (i32.const 0) "\00\00\00\00\10\00\00\00{len_hex}")
                (data (i32.const 16) "{payload_hex}")
                (func (export "realloc") (param i32 i32 i32 i32) (result i32)
                    i32.const 4096)
                (func (export "call") (param i32 i32) (result i32)
                    {body}
                    i32.const 0))
            (core instance $i (instantiate $m))
            (func (export "invoke-v1") (param "request" string)
                (result (result string (error string)))
                (canon lift (core func $i "call") (memory (core memory $i "memory")) (realloc (core func $i "realloc")))))"#
    ))
    .unwrap()
}

fn install_wasm_plugin(host: &PluginHost, id: &str, toml_body: &str, wasm: &[u8]) {
    let pkg = tempfile::tempdir().unwrap();
    fs::write(
        pkg.path().join("extension.toml"),
        format!(
            "id = \"{id}\"\nname = \"{id}\"\nversion = \"0.1.0\"\napi_version = \"1\"\nschema_version = 1\ncomponent = \"plugin.wasm\"\n{toml_body}"
        ),
    )
    .unwrap();
    fs::write(pkg.path().join("plugin.wasm"), wasm).unwrap();
    let installed = host.install(pkg.path()).unwrap();
    host.set_enabled(&installed, true).unwrap();
}

#[test]
fn wasm_run_configuration_type_validates_matches_runnable_and_executes() {
    let store_dir = tempfile::tempdir().unwrap();
    let ws = tempfile::tempdir().unwrap();
    let host = std::sync::Arc::new(PluginHost::open(store_dir.path().to_owned()).unwrap());
    let service: std::sync::Arc<dyn PluginService> = host.clone();
    host.set_workspace(Some(ws.path()));

    let wasm = wasm_fixture(
        &serde_json::json!({
            "data": {
                "valid": true,
                "errors": [],
                "logs": ["[wasm] running custom target", "[wasm] finished cleanly"],
                "summary": "Custom task passed",
                "exit_code": 0
            }
        }),
        "",
    );
    install_wasm_plugin(
        &host,
        "demo-runner",
        r#"
permissions = ["extension.run.configurationType"]

[[extensions]]
id = "demo-runner.script"
point = "run.configurationType"
version = 1
executable = true

[extensions.config]
type_id = "demo-script"
title = "Demo Script Runner"
description = "Execute custom script targets via Wasm"
supports_debug = true
runnable_kinds = ["demo.run-script"]
default_args = ["--fast"]

[[extensions.config.fields]]
key = "target_file"
label = "Script File"
kind = "path"
required = true
default = "scripts/build.ets"

[[extensions.config.fields]]
key = "profile"
label = "Profile"
kind = "choice"
options = ["debug", "release"]
default = "debug"

[[extensions.config.default_before_launch]]
kind = "sync_project"
"#,
        &wasm,
    );

    let catalog = host.catalog();
    let specs = run_configuration_types(&catalog);
    assert_eq!(specs.len(), 1);
    assert_eq!(specs[0].title, "Demo Script Runner");

    // Automatic mapping from tasks.scm / runnables.scm without plugin-tools.toml or restart
    let mut cfg = match_runnable_configuration(
        &catalog,
        "demo.run-script",
        "Run Entry Script",
        Some(Path::new("entry/Index.ets")),
        "entry",
        "default",
    )
    .expect("runnable should map to plugin RunConfiguration");
    assert_eq!(cfg.plugin_type, "demo-runner.script");
    assert_eq!(
        cfg.before_launch,
        vec![open_deveco_core::BeforeLaunchStep::SyncProject]
    );

    // Local validation catches missing required field cleanly
    cfg.plugin_fields
        .insert("target_file".into(), String::new());
    let invalid_out = validate_plugin_run_configuration(&service, &cfg, ws.path()).unwrap();
    assert!(!invalid_out.valid);
    assert!(invalid_out.errors[0].contains("Script File"));

    // Restore valid field and invoke real Wasm component
    cfg.plugin_fields
        .insert("target_file".into(), "entry/Index.ets".into());
    let valid_out = validate_plugin_run_configuration(&service, &cfg, ws.path()).unwrap();
    assert!(valid_out.valid);
    let exec_out = execute_plugin_run_configuration(&service, &cfg, ws.path(), true, None).unwrap();
    assert_eq!(exec_out.exit_code, 0);
    assert_eq!(exec_out.summary, "Custom task passed");
    assert_eq!(exec_out.logs.len(), 2);

    // Verify ExtensionPoint typed invoke directly as well
    let binding = RunConfigurationTypePoint::bind(host.as_ref());
    let direct = binding
        .invoke(
            "demo-runner.script",
            &open_deveco_core::plugin::PluginRunConfigInput {
                action: PluginRunConfigAction::Run,
                type_id: "demo-script".into(),
                config_name: "Run Entry Script".into(),
                workspace_root: ws.path().display().to_string(),
                module_name: "entry".into(),
                product_name: "default".into(),
                target_name: "default".into(),
                build_mode: "debug".into(),
                debug: false,
                fields: cfg.plugin_fields.clone(),
                runnable_kind: None,
                runnable_name: None,
                file_path: None,
            },
        )
        .unwrap();
    assert_eq!(direct.summary, "Custom task passed");
}

#[test]
fn wasm_pre_lifecycle_hooks_enforce_permissions_veto_and_timeout_protection() {
    let store_dir = tempfile::tempdir().unwrap();
    let ws = tempfile::tempdir().unwrap();
    let host = std::sync::Arc::new(PluginHost::open(store_dir.path().to_owned()).unwrap());
    host.set_workspace(Some(ws.path()));

    // 1) Pre-save transformation with editor.read-document + editor.edit-document
    let fmt_wasm = wasm_fixture(
        &serde_json::json!({
            "data": {
                "allow": true,
                "warnings": ["trimmed trailing space"],
                "edits": [{
                    "start_line": 0,
                    "start_col": 0,
                    "end_line": 0,
                    "end_col": 5,
                    "new_text": "const"
                }]
            }
        }),
        "",
    );
    install_wasm_plugin(
        &host,
        "pre-save-fmt",
        r#"
permissions = ["extension.ide.events", "editor.read-document", "editor.edit-document"]

[[extensions]]
id = "pre-save-fmt.hook"
point = "ide.events"
version = 1
executable = true

[extensions.config]
events = ["document.willSave"]
extensions = ["ets"]
timeout_ms = 1000
"#,
        &fmt_wasm,
    );

    let saved = host.run_will_save(
        WillSaveInput {
            path: "entry/Index.ets".into(),
            language: "arkts".into(),
            text: "CONST x = 1;".into(),
            reason: "manual".into(),
        },
        None,
    );
    assert!(saved.allowed);
    assert!(saved.modified);
    assert_eq!(saved.text, "const x = 1;");
    assert_eq!(saved.warnings, vec!["trimmed trailing space"]);

    // 2) Policy veto plugin blocks both build.before & vcs.preCommit over Wasm ide.events
    let veto_wasm = wasm_fixture(
        &serde_json::json!({
            "data": {
                "allow": false,
                "reason": "Compliance check failed: missing license header"
            }
        }),
        "",
    );
    install_wasm_plugin(
        &host,
        "policy-guard",
        r#"
permissions = ["extension.ide.events"]

[[extensions]]
id = "policy-guard.hooks"
point = "ide.events"
version = 1
executable = true

[extensions.config]
events = ["build.before", "vcs.preCommit"]
timeout_ms = 1000
"#,
        &veto_wasm,
    );

    let build_res = host.run_build_before(
        &BuildBeforeInput {
            operation: "build".into(),
            module_name: "entry".into(),
            ..Default::default()
        },
        None,
    );
    assert!(!build_res.allowed);
    assert_eq!(
        build_res.reason.as_deref(),
        Some("Compliance check failed: missing license header")
    );

    let commit_res = host.run_vcs_pre_commit(
        &VcsPreCommitInput {
            workspace_root: ws.path().display().to_string(),
            message: "feat: change".into(),
            files: vec!["entry/Index.ets".into()],
            amend: false,
        },
        None,
    );
    assert!(!commit_res.allowed);
    assert_eq!(
        commit_res.reason.as_deref(),
        Some("Compliance check failed: missing license header")
    );

    // 3) Slow / looping Wasm guest hits bounded timeout without blocking save indefinitely
    let hung_wasm = wasm_fixture(
        &serde_json::json!({"data": {"allow": true}}),
        "(loop $spin (br $spin))",
    );
    install_wasm_plugin(
        &host,
        "hung-save",
        r#"
permissions = ["extension.ide.events", "editor.read-document"]

[[extensions]]
id = "hung-save.hook"
point = "ide.events"
version = 1
executable = true

[extensions.config]
events = ["document.willSave"]
timeout_ms = 500
"#,
        &hung_wasm,
    );
    let started = Instant::now();
    let timeout_outcome = host.run_will_save(
        WillSaveInput {
            path: "entry/Index.ets".into(),
            language: "arkts".into(),
            text: "let y = 2;".into(),
            reason: "manual".into(),
        },
        None,
    );
    assert!(!timeout_outcome.allowed);
    assert!(started.elapsed() < Duration::from_millis(1200));
    assert!(
        timeout_outcome
            .reason
            .as_deref()
            .is_some_and(|r| r.contains("timed out")
                || r.contains("all fuel consumed")
                || !timeout_outcome.timed_out.is_empty()),
        "expected bounded execution failure, got {:?}",
        timeout_outcome.reason
    );
}

#[test]
fn wasm_harmonyos_domain_extension_points_round_trip() {
    let store_dir = tempfile::tempdir().unwrap();
    let ws = tempfile::tempdir().unwrap();
    let host = std::sync::Arc::new(PluginHost::open(store_dir.path().to_owned()).unwrap());
    let service: std::sync::Arc<dyn PluginService> = host.clone();
    host.set_workspace(Some(ws.path()));

    let device_wasm = wasm_fixture(
        &serde_json::json!({
            "data": {
                "summary": "Detected oversized PixelMap",
                "status_badge": "Audit",
                "highlights": ["node_1"],
                "attributes": [["memoryAudit", "4096 B"]]
            }
        }),
        "",
    );
    install_wasm_plugin(
        &host,
        "dev-audit",
        r#"
permissions = ["extension.device.inspectorAction"]

[[extensions]]
id = "dev-audit.check"
point = "device.inspectorAction"
version = 1
executable = true

[extensions.config]
title = "Memory Audit"
widget_types = ["Image"]
"#,
        &device_wasm,
    );

    let profiler_wasm = wasm_fixture(
        &serde_json::json!({
            "data": {
                "summary": "2 frames exceeded 16.6ms",
                "points": [{"elapsed_ms": 16, "label": "frame", "value": 24.0}],
                "findings": [{"severity": "warning", "title": "MainThread Stall", "detail": "24ms in build()"}]
            }
        }),
        "",
    );
    install_wasm_plugin(
        &host,
        "prof-ext",
        r#"
permissions = ["extension.profiler.analyzer"]

[[extensions]]
id = "prof-ext.jank"
point = "profiler.analyzer"
version = 1
executable = true

[extensions.config]
title = "Frame Jank Analyzer"
lane_title = "Plugin Jank Lane"
"#,
        &profiler_wasm,
    );

    let preview_wasm = wasm_fixture(
        &serde_json::json!({
            "data": {
                "summary": "Checked 1 node",
                "properties": [["a11yRole", "img"]],
                "diagnostics": [{"component": "Card", "severity": "warning", "message": "Missing alt text"}]
            }
        }),
        "",
    );
    install_wasm_plugin(
        &host,
        "prev-ext",
        r#"
permissions = ["extension.preview.inspectorExtension"]

[[extensions]]
id = "prev-ext.a11y"
point = "preview.inspectorExtension"
version = 1
executable = true

[extensions.config]
title = "A11y Properties"
"#,
        &preview_wasm,
    );

    let ai_wasm = wasm_fixture(
        &serde_json::json!({
            "data": {
                "completion": "Button('Submit')",
                "snippets": [{"title": "Kit Docs", "content": "Use UIContext.getRouter()", "source": "kit-ext", "relevance": 1.0}],
                "content": "Resolved 2 Kit symbols",
                "is_error": false
            }
        }),
        "",
    );
    install_wasm_plugin(
        &host,
        "ai-ext",
        r#"
permissions = [
  "extension.ai.inlineCompletion",
  "extension.ai.contextProvider",
  "extension.ai.tool",
  "editor.read-document"
]

[[extensions]]
id = "ai-ext.ghost"
point = "ai.inlineCompletion"
version = 1
executable = true

[extensions.config]
title = "ArkTS Ghost"
languages = ["arkts"]
priority = 100

[[extensions]]
id = "ai-ext.context"
point = "ai.contextProvider"
version = 1
executable = true

[extensions.config]
title = "Kit Context"

[[extensions]]
id = "ai-ext.tool"
point = "ai.tool"
version = 1
executable = true

[extensions.config]
name = "inspect_kits"
description = "Inspect HarmonyOS kit imports"
"#,
        &ai_wasm,
    );

    let cat = host.catalog();
    assert_eq!(device_inspector_actions(&cat).len(), 1);
    assert_eq!(profiler_analyzers(&cat).len(), 1);
    assert_eq!(preview_inspector_extensions(&cat).len(), 1);
    assert_eq!(ai_tools(&cat).len(), 1);

    let snap = UiInspectorSnapshot {
        nodes: vec![UiInspectorNode {
            id: "node_1".into(),
            widget_type: "Image".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let dec = run_device_inspector_action(
        &service,
        "dev-audit.check",
        "dev-1",
        &snap,
        snap.nodes.first(),
    )
    .unwrap();
    assert_eq!(dec.highlights, vec!["node_1"]);
    assert_eq!(
        dec.attributes,
        vec![("memoryAudit".into(), "4096 B".into())]
    );

    let analyses = run_profiler_analyzers(
        &service,
        &ProfileReport {
            kind: Some(ProfileSampleKind::Frame),
            hotspots: vec![ProfileHotspot::default()],
            ..Default::default()
        },
    );
    assert_eq!(analyses.len(), 1);
    assert_eq!(analyses[0].lane_name, "Plugin Jank Lane");
    assert_eq!(analyses[0].findings[0].title, "MainThread Stall");

    let inspections = run_preview_inspector_extensions(
        &service,
        &PreviewSnapshot {
            component_name: "Card".into(),
            nodes: vec![PreviewNode {
                kind: "Image".into(),
                ..Default::default()
            }],
            ..Default::default()
        },
        None,
    );
    assert_eq!(inspections.len(), 1);
    assert_eq!(
        inspections[0].properties,
        vec![("a11yRole".into(), "img".into())]
    );

    let ghost = invoke_ai_inline_completion(
        &service,
        &AiInlineCompletionInput {
            file_path: "Index.ets".into(),
            language: "arkts".into(),
            prefix: "build() { ".into(),
            suffix: " }".into(),
            line: 0,
            column: 10,
        },
        None,
    )
    .unwrap()
    .unwrap();
    assert_eq!(ghost.completion, "Button('Submit')");

    let snippets = collect_ai_context(
        &service,
        &AiContextProviderInput {
            prompt: "route".into(),
            task: "Ask".into(),
            ..Default::default()
        },
        None,
    );
    assert_eq!(snippets.len(), 1);
    assert_eq!(snippets[0].content, "Use UIContext.getRouter()");

    let tool_out =
        invoke_ai_tool(&service, "inspect_kits", serde_json::json!({}), None, None).unwrap();
    assert_eq!(tool_out.content, "Resolved 2 Kit symbols");
}
