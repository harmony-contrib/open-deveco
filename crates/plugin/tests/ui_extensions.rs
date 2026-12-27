//! Manifest, security, and live Wasmtime host-call tests for workbench UI extension
//! points: `ui.toolWindow`, `ui.statusBarWidget`, `ui.editorBanner`, and rich
//! `ui.editorAnnotations`.
use open_deveco_core::plugin::host::PluginUiEvent;
use open_deveco_plugin::{
    PluginHost,
    api::{PluginService, Request},
};
use serde_json::{Value, json};
use std::{fs, sync::Arc};
use tempfile::TempDir;

mod support;
use support::component;

struct Fixture {
    host: Arc<PluginHost>,
    _root: TempDir,
    package: TempDir,
}

impl Fixture {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let host = Arc::new(PluginHost::open(root.path().join("profile")).unwrap());
        host.set_workspace(Some(root.path()));
        Self {
            host,
            _root: root,
            package: tempfile::tempdir().unwrap(),
        }
    }

    fn install_manifest(&self, manifest_body: &str, op: Value) -> Result<(), String> {
        fs::write(self.package.path().join("plugin.wasm"), component(op)).unwrap();
        fs::write(
            self.package.path().join("extension.toml"),
            format!(
                r#"
id = "sample"
name = "Sample"
version = "1.0.0"
schema_version = 1
api_version = "^1.7"
component = "plugin.wasm"
{manifest_body}
"#
            ),
        )
        .unwrap();
        if self.host.catalog().plugins.is_empty() {
            self.host.install(self.package.path())?;
        } else {
            self.host.reload("sample")?;
        }
        Ok(())
    }

    fn invoke_command(&self, command: &str) -> Result<Value, String> {
        self.host
            .invoke(Request {
                kind: "command".into(),
                command: command.into(),
                ..Default::default()
            })
            .map(|r| r.data)
    }
}

#[test]
fn validates_tool_window_status_widget_and_editor_banner_manifests() {
    let f = Fixture::new();

    // Valid combined manifest with dockable toolWindow, statusBarWidget, editorBanner
    let ok_manifest = r#"
permissions = ["editor.read-document"]
[[commands]]
id = "sample.refresh"
title = "Refresh"
[[extensions]]
id = "sample.inspector"
point = "ui.toolWindow"
version = 1
executable = true
[extensions.config]
title = "Inspector"
anchor = "left"
icon = "activity"
[extensions.config.badge]
count = 3
tone = "warning"
[[extensions.config.header_actions]]
id = "refresh"
title = "Refresh"
icon = "refresh-cw"
command = "sample.refresh"
[[extensions]]
id = "sample.widget"
point = "ui.statusBarWidget"
version = 1
executable = true
[extensions.config]
title = "Ready"
icon = "gauge"
alignment = "right"
command = "sample.refresh"
[[extensions]]
id = "sample.banner"
point = "ui.editorBanner"
version = 1
executable = true
[extensions.config]
extensions = ["ets"]
priority = 10
"#;
    assert!(
        f.install_manifest(ok_manifest, json!({"op": "log", "message": "init"}),)
            .is_ok()
    );

    // Reject foreign command on toolWindow header_actions
    let bad_header_action = r#"
[[commands]]
id = "sample.refresh"
title = "Refresh"
[[extensions]]
id = "sample.inspector"
point = "ui.toolWindow"
version = 1
[extensions.config]
title = "Inspector"
[[extensions.config.header_actions]]
id = "steal"
title = "Steal"
command = "foreign.cmd"
"#;
    assert!(
        f.install_manifest(bad_header_action, json!({"op": "log", "message": "x"}))
            .is_err()
    );

    // Reject unsafe SVG snippet in statusBarWidget config
    let bad_svg = r#"
[[commands]]
id = "sample.refresh"
title = "Refresh"
[[extensions]]
id = "sample.widget"
point = "ui.statusBarWidget"
version = 1
[extensions.config]
title = "Status"
svg = "<svg><script>alert(1)</script></svg>"
"#;
    assert!(
        f.install_manifest(bad_svg, json!({"op": "log", "message": "x"}))
            .is_err()
    );

    // Reject non-executable ui.editorBanner
    let non_exec_banner = r#"
[[extensions]]
id = "sample.banner"
point = "ui.editorBanner"
version = 1
executable = false
[extensions.config]
extensions = ["ets"]
"#;
    assert!(
        f.install_manifest(non_exec_banner, json!({"op": "log", "message": "x"}))
            .is_err()
    );
}

#[test]
fn host_calls_emit_scoped_ui_events_and_reject_unauthorized_payloads() {
    let manifest = r#"
[[commands]]
id = "sample.pushWidget"
title = "Push Widget"
[[commands]]
id = "sample.pushWindow"
title = "Push Window"
[[commands]]
id = "sample.pushBanner"
title = "Push Banner"
[[extensions]]
id = "sample.widget"
point = "ui.statusBarWidget"
version = 1
executable = true
[extensions.config]
title = "Sync"
[[extensions]]
id = "sample.dock"
point = "ui.toolWindow"
version = 1
[extensions.config]
title = "Metrics"
anchor = "bottom"
[[extensions]]
id = "sample.banner"
point = "ui.editorBanner"
version = 1
executable = true
[extensions.config]
extensions = ["ets"]
"#;

    let f = Fixture::new();
    let _ = f
        .install_manifest(
            manifest,
            json!({
                "op": "setStatusBarWidget",
                "widget_id": "sample.widget",
                "state": {
                    "text": "Indexing 42%",
                    "spinning": true,
                    "tone": "warning",
                    "tooltip_markdown": "**Busy**\nIndexing files"
                }
            }),
        )
        .unwrap();
    f.invoke_command("sample.pushWidget").unwrap();
    let events = f.host.drain_ui_events();
    assert!(events.iter().any(|ev| matches!(
        ev,
        PluginUiEvent::StatusBarWidget(u)
            if u.plugin_id == "sample"
                && u.widget_id == "sample.widget"
                && u.state["text"] == "Indexing 42%"
                && u.state["spinning"] == true
    )));

    // Push live badge update to toolWindow
    f.install_manifest(
        manifest,
        json!({
            "op": "updateToolWindow",
            "window_id": "sample.dock",
            "update": {
                "title": "Metrics (Live)",
                "badge": {"count": 7, "tone": "error"}
            }
        }),
    )
    .unwrap();
    f.invoke_command("sample.pushWindow").unwrap();
    let events = f.host.drain_ui_events();
    assert!(events.iter().any(|ev| matches!(
        ev,
        PluginUiEvent::ToolWindow(u)
            if u.plugin_id == "sample"
                && u.window_id == "sample.dock"
                && u.badge.as_ref().and_then(|b| b.count) == Some(7)
    )));

    // Push live editorBanner with valid action
    f.install_manifest(
        manifest,
        json!({
            "op": "setEditorBanner",
            "extension_id": "sample.banner",
            "path": "entry/src/main/ets/Index.ets",
            "banners": [{
                "id": "stale",
                "message": "Generated file needs refresh",
                "severity": "warning",
                "dismissible": true,
                "actions": [{
                    "id": "refresh",
                    "label": "Refresh",
                    "command": "sample.pushWidget",
                    "primary": true
                }]
            }]
        }),
    )
    .unwrap();
    f.invoke_command("sample.pushBanner").unwrap();
    let events = f.host.drain_ui_events();
    assert!(events.iter().any(|ev| matches!(
        ev,
        PluginUiEvent::EditorBanner(u)
            if u.plugin_id == "sample"
                && u.extension_id == "sample.banner"
                && u.banners.len() == 1
                && u.banners[0].actions[0].command == "sample.pushWidget"
    )));

    // Reject path traversal in editorBanner push
    f.install_manifest(
        manifest,
        json!({
            "op": "setEditorBanner",
            "extension_id": "sample.banner",
            "path": "../secret.ets",
            "banners": []
        }),
    )
    .unwrap();
    assert!(f.invoke_command("sample.pushBanner").is_err());

    // Reject foreign command in editorBanner push
    f.install_manifest(
        manifest,
        json!({
            "op": "setEditorBanner",
            "extension_id": "sample.banner",
            "banners": [{
                "id": "bad",
                "message": "Bad command",
                "severity": "error",
                "actions": [{
                    "id": "hijack",
                    "label": "Run",
                    "command": "other.plugin.run"
                }]
            }]
        }),
    )
    .unwrap();
    assert!(f.invoke_command("sample.pushBanner").is_err());
}
