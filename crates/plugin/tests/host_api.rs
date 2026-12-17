//! End-to-end tests of the optional WIT import using a real component. The
//! guest forwards one host response as its Response.data or propagates Err.
use open_deveco_plugin::{
    PluginHost,
    api::{PluginService, Request, host::HostEvent},
};
use serde_json::{Value, json};
use std::{fs, sync::mpsc::sync_channel};
use tempfile::TempDir;

mod support;
use support::component;

struct Fixture {
    host: PluginHost,
    root: TempDir,
    package: TempDir,
}

const FILES: &str = r#"
permissions = ["workspace.read", "workspace.write"]
[host]
read = ["src"]
write = ["generated"]
persistent = true
"#;

impl Fixture {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let host = PluginHost::open(root.path().join("profile")).unwrap();
        host.set_workspace(Some(root.path()));
        Self {
            host,
            root,
            package: tempfile::tempdir().unwrap(),
        }
    }

    fn install(&self, options: &str, op: Value) -> Result<(), String> {
        fs::write(self.package.path().join("plugin.wasm"), component(op)).unwrap();
        fs::write(
            self.package.path().join("extension.toml"),
            format!(
                r#"
id = "sample"
name = "Sample"
version = "1.0.0"
schema_version = 1
api_version = "^1.5"
component = "plugin.wasm"
{options}
[[commands]]
id = "sample.run"
title = "Run"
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

    fn invoke(&self) -> Result<Value, String> {
        self.host
            .invoke(Request {
                kind: "command".into(),
                command: "sample.run".into(),
                ..Default::default()
            })
            .map(|r| r.data)
    }

    fn authorize(&self) {
        self.host
            .enable_in_workspace("sample", self.host.catalog().generation)
            .unwrap();
    }
}

#[test]
fn context_and_events_use_the_real_caller_and_a_bounded_queue() {
    let f = Fixture::new();
    f.install("", json!({"op":"context"})).unwrap();
    assert_eq!(
        f.invoke().unwrap(),
        json!({
            "plugin_id":"sample", "generation":f.host.catalog().generation,
            "kind":"command", "command":"sample.run", "workspace":true
        })
    );
    let (tx, rx) = sync_channel(1);
    f.host.set_event_sender(tx).unwrap();
    let op = json!({"op":"emit","topic":"demo.changed","data":{"count":3}});
    f.install("", op.clone()).unwrap();
    assert!(f.invoke().unwrap_err().contains("host.events"));
    let permissions = "permissions = ['host.events']";
    f.install(permissions, op.clone()).unwrap();
    assert!(f.invoke().is_err());
    f.authorize();
    assert_eq!(f.invoke().unwrap(), Value::Null);
    assert!(f.invoke().unwrap_err().contains("queue full"));
    assert_eq!(
        rx.try_recv().unwrap(),
        HostEvent {
            plugin_id: "sample".into(),
            generation: f.host.catalog().generation,
            topic: "demo.changed".into(),
            data: json!({"count":3}),
        }
    );
    let mut forged = op;
    forged["plugin_id"] = json!("other");
    f.install(permissions, forged).unwrap();
    assert!(f.invoke().is_err());
    assert!(rx.try_recv().is_err());
}

#[test]
fn traversal_scopes_create_new_and_revocation() {
    let f = Fixture::new();
    let root = f.root.path();
    fs::create_dir(root.join("src")).unwrap();
    fs::create_dir(root.join("generated")).unwrap();
    fs::write(root.join("src/input.ets"), "你好").unwrap();
    fs::write(root.join("src/.env"), "secret").unwrap();
    f.install(FILES, json!({"op":"listDir","path":"src"}))
        .unwrap();
    assert!(f.invoke().is_err());
    f.authorize();
    assert_eq!(
        f.invoke().unwrap(),
        json!([{"name":"input.ets","is_dir":false}])
    );
    f.install(FILES, json!({"op":"readFile","path":"src/input.ets"}))
        .unwrap();
    assert_eq!(f.invoke().unwrap(), "你好");
    let op = json!({"op":"writeFile","path":"generated/out.ets","text":"example"});
    f.install(FILES, op.clone()).unwrap();
    f.invoke().unwrap();
    fs::write(root.join("generated/out.ets"), "user changes").unwrap();
    assert!(f.invoke().is_err());
    assert_eq!(
        fs::read_to_string(root.join("generated/out.ets")).unwrap(),
        "user changes"
    );
    f.install(&FILES.replace("generated", "more"), op).unwrap();
    assert!(!f.host.catalog().plugins[0].authorized);
    f.authorize();
    assert!(f.invoke().unwrap_err().contains("outside approved"));
    f.host.set_workspace(None);
    assert!(f.invoke().is_err());
}

#[test]
fn rejects_broad_scopes_and_unauthorized_downloads_without_network_access() {
    let f = Fixture::new();
    for scopes in [
        "permissions=['workspace.read']",
        "[host]\nread=['src']",
        "permissions=['workspace.write']\n[host]\nwrite=['../other']",
        "permissions=['network.https']\n[host]\nhosts=['*.example.org']",
        "permissions=['network.https']\n[host]\nhosts=['127.0.0.1']",
    ] {
        assert!(
            f.install(scopes, json!({"op":"context"})).is_err(),
            "{scopes}"
        );
    }
    let op = json!({"op":"download","url":"https://other.example.org/"});
    f.install(
        "permissions=['network.https']\n[host]\nhosts=['example.org']",
        op,
    )
    .unwrap();
    f.authorize();
    assert!(f.invoke().unwrap_err().contains("outside approved"));
}

#[test]
fn project_requires_separate_approval_and_a_matching_current_workspace() {
    use open_deveco_plugin::api::host::{Project, ProjectModule};
    let f = Fixture::new();
    let root = f.root.path();
    let model = Project {
        name: "Sample".into(),
        bundle_name: Some("org.sample".into()),
        modules: vec![ProjectModule {
            name: "entry".into(),
            kind: "entry".into(),
            targets: vec!["default".into()],
            ..Default::default()
        }],
    };
    f.install(
        "permissions=['workspace.read']\n[host]\nread=['src']",
        json!({"op":"project"}),
    )
    .unwrap();
    f.authorize();
    assert!(f.invoke().unwrap_err().contains("project.read"));
    f.install("permissions=['project.read']", json!({"op":"project"}))
        .unwrap();
    f.authorize();
    f.host
        .set_project(&root.join("unrelated"), Some(model.clone()));
    assert!(f.invoke().is_err());
    f.host.set_project(root, Some(model.clone()));
    assert_eq!(f.invoke().unwrap(), json!(model));
    f.host.set_workspace(None);
    f.host.set_workspace(Some(root));
    assert!(f.invoke().is_err());
}
