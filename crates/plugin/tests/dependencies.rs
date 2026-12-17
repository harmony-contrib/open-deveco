mod support;

use open_deveco_plugin::{
    PluginHost,
    api::{DependencyState, PluginInfo, PluginService, Request},
};
use serde_json::json;
use std::{fmt::Write, fs, path::Path};

fn write(dir: &Path, id: &str, version: &str, body: &str) {
    fs::write(dir.join("extension.toml"),format!("id='{id}'\nname='Plugin'\nversion='{version}'\nschema_version=1\napi_version='^1.3'\n{body}")).unwrap();
}

fn plugin(host: &PluginHost, id: &str) -> PluginInfo {
    host.catalog()
        .plugins
        .iter()
        .find(|p| p.id == id)
        .unwrap()
        .clone()
}

fn depends(id: &str) -> String {
    format!("[[dependencies]]\nid='{id}'\nversion='^1'\n")
}

#[test]
fn approvals_and_required_dependencies_are_independent_across_workspaces_and_upgrades() {
    use DependencyState::*;
    let root = tempfile::tempdir().unwrap();
    let host = PluginHost::open(root.path().into()).unwrap();
    let a = tempfile::tempdir().unwrap();
    let b = tempfile::tempdir().unwrap();
    let c = tempfile::tempdir().unwrap();
    write(
        a.path(),
        "a",
        "1.0.0",
        &format!(
            "{}[[extensions]]\nid='a.example'\npoint='example'\nversion=1",
            depends("b")
        ),
    );
    write(b.path(), "b", "1.0.0", &depends("c"));
    write(
        c.path(),
        "c",
        "1.0.0",
        "permissions=['editor.read-selection']",
    );
    host.install(a.path()).unwrap();
    assert_eq!(plugin(&host, "a").dependencies[0].state, Missing);
    host.install(b.path()).unwrap();
    assert_eq!(plugin(&host, "a").dependencies[0].state, Blocked);
    host.install(c.path()).unwrap();
    assert_eq!(plugin(&host, "b").dependencies[0].state, Disabled);
    assert!(host.catalog().extensions.is_empty());
    assert!(!plugin(&host, "c").authorized);
    host.set_workspace(Some(root.path()));
    host.enable_in_workspace("c", host.catalog().generation)
        .unwrap();
    assert_eq!(host.catalog().extensions.len(), 1);
    host.set_workspace(None);
    assert!(host.catalog().extensions.is_empty());
    assert!(plugin(&host, "a").authorized);
    host.set_workspace(Some(root.path()));
    assert_eq!(host.catalog().extensions.len(), 1);

    write(
        c.path(),
        "c",
        "2.0.0",
        "permissions=['editor.read-selection']",
    );
    host.reload("c").unwrap();
    assert_eq!(plugin(&host, "b").dependencies[0].state, Incompatible);
    assert!(plugin(&host, "b").error.unwrap().contains("2.0.0"));
    assert!(!plugin(&host, "a").enabled);
    write(
        c.path(),
        "c",
        "1.2.3",
        "permissions=['editor.read-document']",
    );
    host.reload("c").unwrap();
    assert!(!plugin(&host, "c").authorized);
    assert!(!plugin(&host, "a").enabled);
    host.set_enabled("c", true).unwrap();
    assert!(plugin(&host, "a").enabled);
    host.set_enabled("b", false).unwrap();
    assert_eq!(plugin(&host, "a").dependencies[0].state, Disabled);
    host.set_enabled("b", true).unwrap();
    host.uninstall("b").unwrap();
    assert_eq!(plugin(&host, "a").dependencies[0].state, Missing);
    assert!(host.catalog().extensions.is_empty());
    drop(host);
    let host = PluginHost::open(root.path().into()).unwrap();
    assert!(!plugin(&host, "a").enabled);
    host.install(b.path()).unwrap();
    assert_eq!(host.catalog().extensions.len(), 1);
}

#[test]
fn required_cycles_are_isolated_and_optional_links_do_not_block_activation() {
    use DependencyState::*;
    let root = tempfile::tempdir().unwrap();
    let host = PluginHost::open(root.path().into()).unwrap();
    let a = tempfile::tempdir().unwrap();
    let b = tempfile::tempdir().unwrap();
    let c = tempfile::tempdir().unwrap();
    let d = tempfile::tempdir().unwrap();
    for (id, dir, target) in [("a", &a, "b"), ("b", &b, "a"), ("c", &c, "b")] {
        write(dir.path(), id, "1.0.0", &depends(target));
        host.install(dir.path()).unwrap();
    }
    write(d.path(), "d", "1.0.0", &(depends("a") + "optional=true"));
    host.install(d.path()).unwrap();
    assert_eq!(plugin(&host, "a").dependencies[0].state, Cycle);
    assert_eq!(plugin(&host, "b").dependencies[0].state, Cycle);
    assert_eq!(plugin(&host, "c").dependencies[0].state, Blocked);
    assert_eq!(plugin(&host, "d").dependencies[0].state, Blocked);
    assert!(plugin(&host, "d").enabled);
    write(a.path(), "a", "1.0.1", &(depends("b") + "optional=true"));
    host.reload("a").unwrap();
    assert!(
        host.catalog()
            .plugins
            .iter()
            .all(|p| p.enabled && p.dependencies[0].state == Active)
    );
    for invalid in [
        depends("a"),
        depends("b") + &depends("b"),
        depends("b").replace("^1", "bad"),
        "permissions=['service.call.b']".into(),
    ] {
        let generation = host.catalog().generation;
        write(a.path(), "a", "1.0.2", &invalid);
        assert!(host.reload("a").is_err());
        assert_eq!(host.catalog().generation, generation);
    }
}

#[test]
fn indexing_needs_all_workspace_grants_and_a_language_opt_in() {
    let profile = tempfile::tempdir().unwrap();
    let host = PluginHost::open(profile.path().into()).unwrap();
    let src = tempfile::tempdir().unwrap();
    let valid = "permissions=['editor.read-workspace','editor.read-document','editor.index-workspace']\n[[languages]]\nid='demo'\nname='Demo'\nextensions=['demo']\nworkspace=true\nindex_workspace=true";
    for missing in [
        "'editor.index-workspace'",
        "'editor.read-document',",
        "'editor.read-workspace',",
        "index_workspace=true",
        "\nworkspace=true",
    ] {
        write(src.path(), "index", "1.0.0", &valid.replace(missing, ""));
        assert!(host.install(src.path()).is_err(), "{missing}");
    }
    write(src.path(), "index", "1.0.0", valid);
    host.install(src.path()).unwrap();
    assert!(host.catalog().languages.is_empty());
    host.set_enabled("index", true).unwrap();
    assert!(host.catalog().languages[0].index_workspace);
}

// The guest chooses a response by searching its input for an eight-byte
// marker. The host performs real WIT calls with no SDK enforcing policy.
fn component(source: &Path, marker: &[u8; 8], first: &str, second: &str) {
    fn encode(bytes: &[u8]) -> String {
        let mut out = String::new();
        for b in bytes {
            write!(out, "\\{b:02x}").unwrap();
        }
        out
    }
    let wasm=wat::parse_str(format!(r#"(component
        (core module $m
            (memory (export "memory") 1)
            (data (i32.const 0) "\00\00\00\00\20\00\00\00{}")
            (data (i32.const 16) "\00\00\00\00\00\04\00\00{}")
            (data (i32.const 32) "{}")
            (data (i32.const 1024) "{}")
            (func (export "realloc") (param i32 i32 i32 i32) (result i32) i32.const 2048)
            (func (export "call") (param $ptr i32) (param $len i32) (result i32)
                (loop $scan
                    local.get $ptr i64.load i64.const {} i64.eq
                    if i32.const 16 return end
                    local.get $ptr i32.const 1 i32.add local.set $ptr
                    local.get $len i32.const 1 i32.sub local.tee $len i32.const 8 i32.ge_u br_if $scan)
                i32.const 0))
        (core instance $i (instantiate $m))
        (func (export "invoke-v1") (param "request" string)
            (result (result string (error string)))
            (canon lift (core func $i "call") (memory (core memory $i "memory")) (realloc (core func $i "realloc")))))"#,
        encode(&(first.len() as u32).to_le_bytes()),encode(&(second.len() as u32).to_le_bytes()),
        encode(first.as_bytes()),encode(second.as_bytes()),u64::from_le_bytes(*marker))).unwrap();
    fs::write(source.join("plugin.wasm"), wasm).unwrap();
}

#[test]
fn only_declared_clients_can_call_an_active_service_without_leaking_editor_context() {
    let profile = tempfile::tempdir().unwrap();
    let host = PluginHost::open(profile.path().into()).unwrap();
    let server = tempfile::tempdir().unwrap();
    let client = tempfile::tempdir().unwrap();
    component(
        server.path(),
        b"SECRETS!",
        r#"{"data":"count.42"}"#,
        r#"{"message":"ambient editor data leaked"}"#,
    );
    let provider = "component='plugin.wasm'\n[[extensions]]\nid='server.count'\npoint='plugin.service'\nversion=1\nexecutable=true\nconfig={clients=['client']}";
    write(server.path(), "server", "1.0.0", provider);
    host.install(server.path()).unwrap();
    component(
        client.path(),
        b"count.42",
        r#"{"data":{"service":{"plugin":"server","id":"server.count","input":"count this"}}}"#,
        r#"{"message":"Success"}"#,
    );
    let caller = "component='plugin.wasm'\npermissions=['editor.read-document','service.call.server']\n[[dependencies]]\nid='server'\nversion='^1'\noptional=true\n[[commands]]\nid='client.call'\ntitle='Call'";
    write(client.path(), "client", "1.0.0", caller);
    host.install(client.path()).unwrap();
    let invoke = || {
        host.invoke(Request {
            kind: "command".into(),
            command: "client.call".into(),
            text: "SECRETS!".into(),
            ..Default::default()
        })
    };
    assert!(invoke().is_err());
    host.set_enabled("client", true).unwrap();
    assert_eq!(invoke().unwrap().message.as_deref(), Some("Success"));
    assert!(
        host.invoke(Request {
            kind: "extension".into(),
            command: "server.count".into(),
            ..Default::default()
        })
        .is_err()
    );
    write(
        server.path(),
        "server",
        "1.0.1",
        &provider.replace("'client'", "'other'"),
    );
    host.reload("server").unwrap();
    assert!(invoke().unwrap_err().contains("does not accept"));
    host.set_enabled("server", false).unwrap();
    assert!(plugin(&host, "client").enabled);
    assert!(invoke().unwrap_err().contains("active dependency"));
    host.set_enabled("server", true).unwrap();
    write(
        client.path(),
        "client",
        "1.0.1",
        &caller.replace(",'service.call.server'", ""),
    );
    host.reload("client").unwrap();
    assert!(invoke().unwrap_err().contains("active dependency"));
}

#[test]
fn editors_may_only_return_text_on_explicit_writable_submit() {
    let profile = tempfile::tempdir().unwrap();
    let host = PluginHost::open(profile.path().into()).unwrap();
    let src = tempfile::tempdir().unwrap();
    component(
        src.path(),
        b"SECRETS!",
        r#"{}"#,
        r#"{"data":{"editor":{"text":"replacement"}}}"#,
    );
    let body = "component='plugin.wasm'\npermissions=['editor.read-document','editor.edit-document']\n[[commands]]\nid='custom.submit'\ntitle='Submit'\n[[extensions]]\nid='custom.editor'\npoint='ui.editor'\nversion=1\nexecutable=true\nconfig={title='Custom',extensions=['demo'],editable=true}";
    write(
        src.path(),
        "custom",
        "1.0.0",
        &body.replace(",'editor.edit-document'", ""),
    );
    assert!(host.install(src.path()).is_err());
    write(src.path(), "custom", "1.0.0", body);
    host.install(src.path()).unwrap();
    host.set_enabled("custom", true).unwrap();
    let invoke = |event: &str, read_only: bool, target: &str| {
        host.invoke(Request{
        kind:"editor".into(), command:"custom.editor".into(), text:"SECRETS!".into(), target:target.into(),
        data:json!({"event":event,"action":"custom.submit","panel":{"id":"custom.editor","values":{}},"read_only":read_only}),
        ..Default::default()
    })
    };
    assert!(invoke("open", false, "a.demo").is_err());
    assert!(invoke("submit", true, "a.demo").is_err());
    assert!(invoke("submit", false, "a.txt").is_err());
    assert_eq!(
        invoke("submit", false, "a.demo").unwrap().data["editor"]["text"],
        "replacement"
    );
    assert!(invoke("close", false, "a.demo").unwrap().data.is_null());
}

#[test]
fn language_resources_are_bounded_fingerprinted_and_owned_by_the_installed_copy() {
    let root = tempfile::tempdir().unwrap();
    let host = PluginHost::open(root.path().into()).unwrap();
    let src = tempfile::tempdir().unwrap();
    let dir = src.path();
    let body = r#"
[[languages]]
id = "source"
name = "Source"
extensions = ["sample"]
patterns = { keyword = "demo" }
snippet_file = "snippets.json"
grammar_file = "grammar.json"
"#;
    write(dir, "demo", "1.0.0", body);
    fs::write(dir.join("snippets.json"), "{}").unwrap();
    fs::write(dir.join("grammar.json"), [255]).unwrap();
    assert!(host.install(dir).is_err());
    fs::write(dir.join("grammar.json"), "x".repeat(512 * 1024 + 1)).unwrap();
    assert!(host.install(dir).is_err());
    fs::write(dir.join("grammar.json"), "{}").unwrap();
    write(
        dir,
        "demo",
        "1.0.0",
        &body.replace("grammar.json", "../grammar.json"),
    );
    assert!(host.install(dir).is_err());
    write(dir, "demo", "1.0.0", body);
    let digest = open_deveco_plugin::package_digest(dir).unwrap();
    host.install(dir).unwrap();
    fs::write(dir.join("grammar.json"), "[]").unwrap();
    assert_ne!(open_deveco_plugin::package_digest(dir).unwrap(), digest);
    drop(host);
    drop(src);
    let host = PluginHost::open(root.path().into()).unwrap();
    let catalog = host.catalog();
    let language = &catalog.languages[0];
    assert_eq!(language.patterns["keyword"], "demo");
    assert_eq!(language.snippet_source, "{}");
    assert_eq!(language.grammar_source, "{}");
}

#[test]
fn lifecycle_is_published_after_commit_and_covers_dependency_changes() {
    use open_deveco_plugin::LifecycleKind::*;
    use std::sync::{Arc, Mutex};
    let root = tempfile::tempdir().unwrap();
    let host = Arc::new(PluginHost::open(root.path().into()).unwrap());
    let weak = Arc::downgrade(&host);
    let events = Arc::new(Mutex::new(Vec::new()));
    let received = events.clone();
    host.on_lifecycle(move |batch| {
        let generation = weak.upgrade().unwrap().catalog().generation;
        for change in batch {
            assert_eq!(change.generation, generation);
            if change.plugin_id == "a" {
                received.lock().unwrap().push(change.kind);
            }
        }
    })
    .unwrap();
    let a = tempfile::tempdir().unwrap();
    let b = tempfile::tempdir().unwrap();
    write(a.path(), "a", "1.0.0", &depends("b"));
    write(b.path(), "b", "1.0.0", "");
    host.install(a.path()).unwrap();
    host.install(b.path()).unwrap();
    host.reload("a").unwrap();
    host.uninstall("b").unwrap();
    assert_eq!(*events.lock().unwrap(), [Activated, Reloaded, Deactivated]);
}

#[test]
fn events_require_an_active_workspace_and_a_matching_metadata_subscription() {
    let profile = tempfile::tempdir().unwrap();
    let host = PluginHost::open(profile.path().into()).unwrap();
    let src = tempfile::tempdir().unwrap();
    component(
        src.path(),
        b"SECRETS!",
        r#"{}"#,
        r#"{"message":"leaked data"}"#,
    );
    let body = r#"
component='plugin.wasm'
[[extensions]]
id='watch.saved'
point='ide.events'
version=1
executable=true
config={events=['document.saved'],extensions=['demo']}
"#;
    write(src.path(), "watch", "1.0.0", body);
    assert!(host.install(src.path()).is_err());
    write(
        src.path(),
        "watch",
        "1.0.0",
        &format!("permissions=['extension.ide.events']{body}"),
    );
    host.install(src.path()).unwrap();
    host.set_enabled("watch", true).unwrap();
    let invoke = |event: &str, file: &str| {
        host.invoke(Request {
            kind: "extension".into(),
            command: "watch.saved".into(),
            text: "SECRETS!".into(),
            data: json!({"event":event,"file":file,"extra":"SECRETS!"}),
            ..Default::default()
        })
    };
    assert!(invoke("document.saved", "a.demo").is_err());
    host.set_workspace(Some(profile.path()));
    assert!(invoke("document.opened", "a.demo").is_err());
    assert!(invoke("document.saved", "a.txt").is_err());
    assert!(invoke("document.saved", "/tmp/a.demo").is_err());
    assert!(
        invoke("document.saved", "a.demo")
            .unwrap()
            .message
            .is_none()
    );
}

#[test]
fn two_languages_can_share_a_single_fingerprinted_snippet_file() {
    let profile = tempfile::tempdir().unwrap();
    let host = PluginHost::open(profile.path().into()).unwrap();
    let src = tempfile::tempdir().unwrap();
    let dir = src.path();
    let body = r#"
[[languages]]
id = "source"
name = "Source"
extensions = ["source"]
snippet_file = "languages/common.code-snippets"

[[languages]]
id = "template"
name = "Template"
extensions = ["template"]
snippet_file = "languages/common.code-snippets"
"#;
    write(dir, "sample", "1.0.0", body);
    fs::create_dir(dir.join("languages")).unwrap();
    let snippets = dir.join("languages/common.code-snippets");
    fs::write(&snippets, "{}").unwrap();
    host.install(dir).unwrap();
    let original = open_deveco_plugin::package_digest(dir).unwrap();
    let updated = r#"{"Example":{"prefix":"hello","body":"world"}}"#;
    fs::write(&snippets, updated).unwrap();
    assert_ne!(open_deveco_plugin::package_digest(dir).unwrap(), original);
    host.reload("sample").unwrap();
    drop(src);
    drop(host);
    let host = PluginHost::open(profile.path().into()).unwrap();
    let installed = host.catalog();
    assert_eq!(installed.languages.len(), 2);
    for language in &installed.languages {
        assert_eq!(language.snippet_source, updated);
    }
}

#[test]
fn embedded_language_switches_persist_and_cannot_be_requested_by_installed_packages() {
    const ARKTS: &str = include_str!("../../../plugins/arkts/extension.toml");
    const CPP: &str = include_str!("../../../plugins/cpp/extension.toml");
    let profile = tempfile::tempdir().unwrap();
    let open = || {
        PluginHost::open(profile.path().to_owned())
            .unwrap()
            .with_builtin_languages(&[ARKTS, CPP])
            .unwrap()
    };
    let host = open();
    assert!(host.catalog().builtin_languages);
    let info = plugin(&host, "open-deveco.arkts");
    assert_eq!(info.localized_name("zh-CN"), "ArkTS 语言服务");
    assert_eq!(info.localized_name("unavailable"), info.name);
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("extension.toml"),
        CPP.replace("open-deveco.cpp", "external"),
    )
    .unwrap();
    assert!(
        host.install(dir.path())
            .unwrap_err()
            .contains("native adapter")
    );
    write(
        dir.path(),
        "consumer",
        "1.0.0",
        &depends("open-deveco.arkts"),
    );
    host.install(dir.path()).unwrap();
    assert!(plugin(&host, "consumer").enabled);
    host.set_enabled("open-deveco.arkts", false).unwrap();
    drop(host);
    let host = open();
    assert!(!plugin(&host, "consumer").enabled);
    assert!(!plugin(&host, "open-deveco.arkts").enabled);
    assert_eq!(host.catalog().languages.len(), 1);
    assert_eq!(host.catalog().languages[0].adapter, "clangd");
    host.set_enabled("open-deveco.arkts", true).unwrap();
    assert!(plugin(&host, "consumer").enabled);
    assert!(host.uninstall("open-deveco.cpp").is_err());
}

#[test]
fn annotation_ranges_use_utf16_and_only_the_owner_can_supply_commands() {
    let profile = tempfile::tempdir().unwrap();
    let host = PluginHost::open(profile.path().to_owned()).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let body = r#"
component='plugin.wasm'
permissions=['editor.read-document']
[[extensions]]
id='watch.notes'
point='ui.editorAnnotations'
version=1
executable=true
config={extensions=['ets']}
"#;
    write(dir.path(), "watch", "1.0.0", body);
    let request = |file: &str| Request {
        kind: "extension".into(),
        command: "watch.notes".into(),
        target: file.into(),
        text: "🦀 test".into(),
        ..Default::default()
    };
    for (col, command, valid) in [(1, "", false), (2, "unknown.run", false), (2, "", true)] {
        let response = json!({"data":{"annotations":[{"kind":"lens","column":col,"title":"test","command":command}]}});
        component(dir.path(), b"12345678", &response.to_string(), "{}");
        if host.catalog().plugins.is_empty() {
            host.install(dir.path()).unwrap();
            host.set_enabled("watch", true).unwrap();
        } else {
            host.reload("watch").unwrap();
        }
        assert!(host.invoke(request("a.js")).is_err());
        assert!(host.invoke(request("../a.ets")).is_err());
        assert_eq!(host.invoke(request("a.ets")).is_ok(), valid);
    }
}

#[test]
fn plugin_notifications_require_an_active_dependency_and_are_routed_by_the_host() {
    use std::{
        sync::Arc,
        time::{Duration, Instant},
    };
    let root = tempfile::tempdir().unwrap();
    let host = Arc::new(PluginHost::open(root.path().into()).unwrap());
    host.start_event_dispatch().unwrap();
    let source = tempfile::tempdir().unwrap();
    let subscriber = tempfile::tempdir().unwrap();
    let input = json!({"op":"emit","topic":"files.created","data":{"marker":"received"}});
    fs::write(source.path().join("plugin.wasm"), support::component(input)).unwrap();
    write(
        source.path(),
        "sender",
        "1.0.0",
        r#"
component='plugin.wasm'
permissions=['host.events']
[[commands]]
id='sender.send'
title='Send'
"#,
    );
    host.install(source.path()).unwrap();
    let manifest = r#"
component='plugin.wasm'
permissions=['extension.plugin.events','storage.private']
[[extensions]]
point='plugin.events'
id='listener.created'
version=1
executable=true
config={source='sender',topics=['files.created']}
"#;
    component(
        subscriber.path(),
        b"received",
        "{}",
        r#"{"storage":{"event":true}}"#,
    );
    write(subscriber.path(), "listener", "1.0.0", manifest);
    assert!(host.install(subscriber.path()).is_err());
    write(
        subscriber.path(),
        "listener",
        "1.0.0",
        &format!("{manifest}{}", depends("sender")),
    );
    host.install(subscriber.path()).unwrap();
    host.set_enabled("listener", true).unwrap();
    assert!(!plugin(&host, "listener").enabled);
    host.set_enabled("sender", true).unwrap();
    assert!(plugin(&host, "listener").enabled);
    let forged = Request {
        kind: "extension".into(),
        command: "listener.created".into(),
        data: json!({"point":"plugin.events","source":"sender","topic":"files.created","data":"received"}),
        ..Default::default()
    };
    assert!(host.invoke(forged).is_err());
    host.invoke(Request {
        kind: "command".into(),
        command: "sender.send".into(),
        ..Default::default()
    })
    .unwrap();
    let start = Instant::now();
    loop {
        if let Some(file) = fs::read_dir(root.path())
            .unwrap()
            .flatten()
            .find(|e| e.file_name().to_string_lossy().starts_with("kv-"))
        {
            let value: serde_json::Value =
                serde_json::from_slice(&fs::read(file.path()).unwrap()).unwrap();
            assert_eq!(value["values"]["event"], true);
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "missing subscriber storage update"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    host.set_enabled("sender", false).unwrap();
    assert!(!plugin(&host, "listener").enabled);
}

#[test]
fn build_and_debug_events_accept_only_the_documented_metadata() {
    let p = tempfile::tempdir().unwrap();
    let host = PluginHost::open(p.path().into()).unwrap();
    let d = tempfile::tempdir().unwrap();
    component(d.path(), b"SECRETS!", r#"{}"#, r#"{"message":"leak"}"#);
    write(
        d.path(),
        "events",
        "1.0.0",
        r#"
component='plugin.wasm'
permissions=['extension.ide.events']
[[extensions]]
point='ide.events'
id='events.watch'
version=1
executable=true
config={events=['build.started','build.finished','debug.changed','workspace.closed']}
"#,
    );
    host.install(d.path()).unwrap();
    host.set_enabled("events", true).unwrap();
    host.set_workspace(Some(p.path()));
    let invoke = |mut data: serde_json::Value| {
        data["file"] = "SECRETS!".into();
        host.invoke(Request {
            kind: "extension".into(),
            command: "events.watch".into(),
            text: "SECRETS!".into(),
            data,
            ..Default::default()
        })
    };
    for valid in [
        json!({"event":"build.started","operation":"run"}),
        json!({"event":"build.finished","operation":"sync","success":true}),
        json!({"event":"debug.changed","state":"paused"}),
    ] {
        assert!(invoke(valid).unwrap().message.is_none());
    }
    for invalid in [
        json!({"event":"build.finished","operation":"run"}),
        json!({"event":"build.started","operation":"other"}),
        json!({"event":"debug.changed","state":"invalid"}),
        json!({"event":"workspace.closed"}),
    ] {
        assert!(invoke(invalid).is_err());
    }
}

#[test]
fn adding_bundled_names_to_an_existing_profile_isolates_only_the_collisions() {
    let root = tempfile::tempdir().unwrap();
    let open = || PluginHost::open(root.path().to_owned()).unwrap();
    let host = open();
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "open-deveco.cpp", "1.0.0", "");
    host.install(dir.path()).unwrap();
    write(
        dir.path(),
        "collision",
        "1.0.0",
        "[[languages]]\nid='open-deveco.cpp.clangd'\nname='Legacy'\nextensions=['old']",
    );
    host.install(dir.path()).unwrap();
    write(dir.path(), "unrelated", "1.0.0", "");
    host.install(dir.path()).unwrap();
    drop(host);
    let managed = open()
        .with_builtin_languages(&[include_str!("../../../plugins/cpp/extension.toml")])
        .unwrap();
    assert!(plugin(&managed, "open-deveco.cpp").builtin);
    assert!(plugin(&managed, "collision").error.is_some());
    assert!(plugin(&managed, "unrelated").enabled);
    assert_eq!(managed.catalog().languages.len(), 1);
    assert_eq!(managed.catalog().languages[0].adapter, "clangd");
    assert!(plugin(&open(), "collision").enabled);
}
