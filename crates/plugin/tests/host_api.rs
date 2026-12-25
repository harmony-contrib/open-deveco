//! End-to-end tests of the optional WIT import using a real component. The
//! guest forwards one host response as its Response.data or propagates Err.
use open_deveco_core::plugin::host::PluginUiEvent;
use open_deveco_plugin::{
    MemorySecretVault, PluginHost,
    api::{PluginService, Request, host::HostEvent},
};
use serde_json::{Value, json};
use std::{
    fs,
    sync::{Arc, mpsc::sync_channel},
    time::{Duration, Instant},
};
use tempfile::TempDir;

mod support;
use support::{component, script};

struct Fixture {
    host: Arc<PluginHost>,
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
        let host = Arc::new(PluginHost::open(root.path().join("profile")).unwrap());
        host.set_workspace(Some(root.path()));
        Self {
            host,
            root,
            package: tempfile::tempdir().unwrap(),
        }
    }

    fn install(&self, options: &str, op: Value) -> Result<(), String> {
        self.install_wasm(options, component(op))
    }

    fn install_wasm(&self, options: &str, wasm: Vec<u8>) -> Result<(), String> {
        fs::write(self.package.path().join("plugin.wasm"), wasm).unwrap();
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

#[test]
fn background_progress_and_notifications_reach_the_host_outbox() {
    let f = Fixture::new();
    let operations = [
        json!({"op":"reportProgress","task_id":"sync","fraction":0.25,"message":"Fetching","cancellable":true}),
        json!({"op":"reportProgress","task_id":"sync","fraction":0.5,"message":"Applying","cancellable":true}),
        json!({"op":"reportProgress","task_id":"sync","fraction":1.0,"message":"Done","cancellable":false}),
        json!({"op":"notify","group":"plugins","severity":"success","title":"Sync complete","body":"All modules updated","actions":[{"title":"Open","command":"sample.run"}]}),
    ];
    f.install("", operations[0].clone()).unwrap();
    assert!(f.invoke().unwrap_err().contains("host.progress"));
    f.install_wasm(
        "permissions=['host.progress','host.notifications']",
        script(&operations, false),
    )
    .unwrap();
    f.authorize();
    let generation = f.host.catalog().generation;
    assert_eq!(f.invoke().unwrap(), Value::Null);
    let events = f.host.drain_ui_events();
    let updates: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            PluginUiEvent::Task(update) if update.task_id == "sync" && update.active => {
                Some(update.clone())
            }
            _ => None,
        })
        .collect();
    assert_eq!(updates.len(), 3);
    assert!((updates[0].fraction - 0.25).abs() < f32::EPSILON);
    assert_eq!(updates[1].message, "Applying");
    assert!(!updates[2].cancellable);
    assert!(
        updates
            .iter()
            .all(|update| update.plugin_id == "sample" && update.generation == generation)
    );
    let notification = events
        .iter()
        .find_map(|event| match event {
            PluginUiEvent::Notification(notification) => Some(notification),
            _ => None,
        })
        .unwrap();
    assert_eq!(notification.title, "Sync complete");
    assert_eq!(notification.actions.len(), 1);
    assert_eq!(notification.actions[0].command, "sample.run");
    assert!(
        events
            .iter()
            .any(|event| matches!(event, PluginUiEvent::Task(update) if update.task_id == "sync" && !update.active))
    );

    f.install(
        "permissions=['host.progress','host.notifications']",
        json!({"op":"notify","group":"plugins","severity":"info","title":"Bad","body":"","actions":[{"title":"Open","command":"other.run"}]}),
    )
    .unwrap();
    f.authorize();
    assert!(f.invoke().unwrap_err().contains("not registered"));
}

#[test]
fn background_tasks_queue_and_cancel_through_the_runtime() {
    let f = Fixture::new();
    let report = json!({"op":"reportProgress","task_id":"long","fraction":0.0,"message":"Working","cancellable":true});
    f.install_wasm("permissions=['host.progress']", script(&[report], true))
        .unwrap();
    f.authorize();
    let host = f.host.clone();
    let worker = std::thread::spawn(move || {
        host.invoke_background(Request {
            kind: "command".into(),
            command: "sample.run".into(),
            ..Default::default()
        })
    });
    let started = Instant::now();
    loop {
        let events = f.host.drain_ui_events();
        if events.iter().any(|event| {
            matches!(event, PluginUiEvent::Task(update) if update.task_id == "long" && update.active)
        }) {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "background task did not report progress"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(f.host.cancel_task("sample", "long"));
    let error = worker.join().unwrap().unwrap_err();
    assert!(error.contains("cancelled"), "{error}");
    assert!(
        f.host
            .drain_ui_events()
            .iter()
            .any(|event| matches!(event, PluginUiEvent::Task(update) if update.task_id == "long" && !update.active))
    );
}

#[test]
fn secrets_use_the_installed_vault_and_isolate_plugin_and_workspace() {
    let f = Fixture::new();
    f.host
        .set_secret_vault(Arc::new(MemorySecretVault::new()))
        .unwrap();
    f.install(
        "",
        json!({"op":"secretsSet","key":"api.token","value":"alpha"}),
    )
    .unwrap();
    assert!(f.invoke().unwrap_err().contains("storage.secrets"));
    f.install(
        "permissions=['storage.secrets']",
        json!({"op":"secretsSet","key":"api.token","value":"alpha"}),
    )
    .unwrap();
    f.authorize();
    assert_eq!(f.invoke().unwrap(), Value::Null);
    f.install(
        "permissions=['storage.secrets']",
        json!({"op":"secretsGet","key":"api.token"}),
    )
    .unwrap();
    f.authorize();
    assert_eq!(f.invoke().unwrap(), json!("alpha"));

    let other = tempfile::tempdir().unwrap();
    f.host.set_workspace(Some(other.path()));
    f.authorize();
    assert_eq!(f.invoke().unwrap(), Value::Null);
    f.install(
        "permissions=['storage.secrets']",
        json!({"op":"secretsSet","key":"api.token","value":"beta"}),
    )
    .unwrap();
    f.authorize();
    f.invoke().unwrap();
    f.install(
        "permissions=['storage.secrets']",
        json!({"op":"secretsGet","key":"api.token"}),
    )
    .unwrap();
    f.authorize();
    assert_eq!(f.invoke().unwrap(), json!("beta"));

    f.host.set_workspace(Some(f.root.path()));
    f.install(
        "permissions=['storage.secrets']",
        json!({"op":"secretsGet","key":"api.token"}),
    )
    .unwrap();
    f.authorize();
    assert_eq!(f.invoke().unwrap(), json!("alpha"));
    f.install(
        "permissions=['storage.secrets']",
        json!({"op":"secretsDelete","key":"api.token"}),
    )
    .unwrap();
    f.authorize();
    assert_eq!(f.invoke().unwrap(), json!(true));
    f.install(
        "permissions=['storage.secrets']",
        json!({"op":"secretsDelete","key":"api.token"}),
    )
    .unwrap();
    f.authorize();
    assert_eq!(f.invoke().unwrap(), json!(false));
}

#[test]
fn https_requests_validate_method_headers_and_scopes_before_any_network() {
    let f = Fixture::new();
    let network = "permissions=['network.https']\n[host]\nhosts=['api.example.org']";
    for (op, expected) in [
        (
            json!({"op":"http","method":"POST","url":"https://other.example.org/v1","headers":{},"body":"{}"}),
            "outside approved",
        ),
        (
            json!({"op":"http","method":"POST","url":"https://api.example.org/v1","headers":{"Host":"evil.test"},"body":"{}"}),
            "not allowed",
        ),
        (
            json!({"op":"http","method":"GET","url":"https://api.example.org/v1","headers":{},"body":"{}"}),
            "POST and PUT",
        ),
        (
            json!({"op":"http","method":"PATCH","url":"https://api.example.org/v1","headers":{},"body":"{}"}),
            "Invalid host call",
        ),
    ] {
        f.install(network, op).unwrap();
        f.authorize();
        let error = f.invoke().unwrap_err();
        assert!(error.contains(expected), "{error}");
    }
}

#[test]
fn set_context_publishes_authorized_values_and_rejects_reserved_keys() {
    use open_deveco_plugin::api::ContextValue;

    let f = Fixture::new();
    let permitted = "permissions = ['host.context']";
    let publish = json!({"op":"setContext","key":"sample.ready","value":true});
    f.install("", publish.clone()).unwrap();
    assert!(f.invoke().unwrap_err().contains("host.context"));
    f.install(permitted, publish.clone()).unwrap();
    f.authorize();
    assert_eq!(f.invoke().unwrap(), Value::Null);
    assert_eq!(
        f.host.context_values().get("sample.ready"),
        Some(&ContextValue::Bool(true))
    );
    let phase = json!({"op":"setContext","key":"sample.phase","value":"beta"});
    f.install(permitted, phase).unwrap();
    f.authorize();
    f.invoke().unwrap();
    assert_eq!(
        f.host.context_values().get("sample.phase"),
        Some(&ContextValue::String("beta".into()))
    );
    let reserved = json!({"op":"setContext","key":"workspace.open","value":true});
    f.install(permitted, reserved).unwrap();
    f.authorize();
    assert!(f.invoke().unwrap_err().contains("reserved"));
    assert!(!f.host.context_values().contains_key("workspace.open"));
}
