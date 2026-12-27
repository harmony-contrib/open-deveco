//! IDE events expose only a subscribed event and optional display filename.
//! UI prefiltering is an optimization. An embedding host may invoke directly.
use crate::{
    api::{Catalog, Extension, Request},
    package::valid_id,
};
use serde::Deserialize;
use std::path::Path;

#[derive(Deserialize)]
struct Subscription {
    events: Vec<String>,
    #[serde(default)]
    extensions: Option<Vec<String>>,
    #[serde(default)]
    timeout_ms: Option<u64>,
    #[serde(default)]
    fail_open: bool,
}

impl Subscription {
    fn parse(ext: &Extension) -> Result<Self, String> {
        serde_json::from_value(ext.config.clone())
            .map_err(|e| format!("Invalid ide.events subscription: {e}"))
    }
}

pub(super) fn validate(ext: &Extension) -> Result<(), String> {
    let subscription = Subscription::parse(ext)?;
    if !ext.executable
        || subscription.events.is_empty()
        || subscription.events.iter().any(|event| {
            !matches!(
                event.as_str(),
                "workspace.activated"
                    | "workspace.closed"
                    | "build.started"
                    | "build.finished"
                    | "build.before"
                    | "debug.changed"
                    | "document.changed"
                    | "document.deactivated"
                    | "document.opened"
                    | "document.activated"
                    | "document.closed"
                    | "document.dirty"
                    | "document.willSave"
                    | "document.saved"
                    | "vcs.preCommit"
            )
        })
        || subscription
            .timeout_ms
            .is_some_and(|ms| !(500..=5_000).contains(&ms))
        || subscription.extensions.is_some_and(|extensions| {
            extensions.is_empty()
                || extensions
                    .iter()
                    .any(|suffix| !valid_id(suffix) || suffix.contains('.'))
        })
    {
        return Err(
            "ide.events requires an executable, supported events and valid file extensions".into(),
        );
    }
    let _ = subscription.fail_open;
    Ok(())
}

pub(super) fn authorize(
    catalog: &Catalog,
    ext: &Extension,
    req: &mut Request,
) -> Result<(), String> {
    if !catalog.workspace_active
        || ext.version != 1
        || !catalog.has_permission(&ext.plugin_id, "extension.ide.events")
    {
        return Err("No active workspace or approval for IDE events".into());
    }
    let subscription = Subscription::parse(ext)?;
    let event = req.data["event"].as_str().ok_or("Missing event name")?;
    if !subscription.events.iter().any(|e| e == event) {
        return Err("Unsubscribed event".into());
    }
    if event == "workspace.closed" {
        return Err("Only the host may close a workspace".into());
    }
    if event == crate::api::EVENT_BUILD_BEFORE {
        let operation = req.data["operation"]
            .as_str()
            .filter(|s| !s.trim().is_empty() && s.len() <= 32 && !s.chars().any(char::is_control))
            .ok_or("Invalid build.before operation")?;
        let text_field = |key: &str| {
            req.data[key]
                .as_str()
                .filter(|s| s.len() <= 256 && !s.chars().any(char::is_control))
                .unwrap_or_default()
        };
        req.data = serde_json::json!({
            "point": "ide.events",
            "event": event,
            "operation": operation,
            "module_name": text_field("module_name"),
            "product_name": text_field("product_name"),
            "target_name": text_field("target_name"),
            "build_mode": text_field("build_mode"),
            "target": text_field("target"),
            "workspace_root": req.data["workspace_root"].as_str().unwrap_or_default(),
        });
        return Ok(());
    }
    if event == crate::api::EVENT_VCS_PRE_COMMIT {
        let message = req.data["message"]
            .as_str()
            .filter(|s| s.len() <= 64 * 1024)
            .ok_or("Missing vcs.preCommit message")?;
        let amend = req.data["amend"].as_bool().unwrap_or(false);
        let files = req.data["files"]
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| {
                        item.as_str()
                            .filter(|p| crate::api::vcs::valid_path(p))
                            .map(str::to_owned)
                    })
                    .take(4096)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        req.data = serde_json::json!({
            "point": "ide.events",
            "event": event,
            "workspace_root": req.data["workspace_root"].as_str().unwrap_or_default(),
            "message": message,
            "amend": amend,
            "files": files,
        });
        return Ok(());
    }
    if event == crate::api::EVENT_DOCUMENT_WILL_SAVE {
        if !catalog.has_permission(&ext.plugin_id, "editor.read-document") {
            return Err("document.willSave requires editor.read-document permission".into());
        }
        let path = req.data["path"]
            .as_str()
            .or_else(|| req.data["file"].as_str())
            .ok_or("Missing document.willSave path")?;
        if !crate::api::vcs::valid_path(path)
            && (path.is_empty() || path.contains(['/', '\\']) || matches!(path, "." | ".."))
        {
            return Err("Invalid document.willSave path".into());
        }
        if let Some(extensions) = &subscription.extensions {
            let suffix = Path::new(path).extension().and_then(|ext| ext.to_str());
            if !extensions
                .iter()
                .any(|ext| suffix.is_some_and(|s| s.eq_ignore_ascii_case(ext)))
            {
                return Err("File does not match document.willSave subscription".into());
            }
        }
        let text = req.data["text"]
            .as_str()
            .filter(|s| s.len() <= crate::api::MAX_HOOK_TEXT_BYTES)
            .ok_or("document.willSave text missing or exceeds 512 KiB")?;
        let language = req.data["language"]
            .as_str()
            .filter(|s| s.len() <= 64 && !s.chars().any(char::is_control))
            .unwrap_or_default();
        let reason = req.data["reason"]
            .as_str()
            .filter(|s| s.len() <= 64 && !s.chars().any(char::is_control))
            .unwrap_or("manual");
        req.data = serde_json::json!({
            "point": "ide.events",
            "event": event,
            "path": path,
            "language": language,
            "text": text,
            "reason": reason,
        });
        return Ok(());
    }
    if matches!(event, "build.started" | "build.finished") {
        let operation = req.data["operation"]
            .as_str()
            .filter(|s| matches!(*s, "build" | "sync" | "run" | "debug"))
            .ok_or("Invalid build operation")?;
        let mut payload =
            serde_json::json!({"point":"ide.events","event":event,"operation":operation});
        if event == "build.finished" {
            payload["success"] = req.data["success"]
                .as_bool()
                .ok_or("Missing build status")?
                .into();
        }
        req.data = payload;
        return Ok(());
    }
    if event == "debug.changed" {
        let state = req.data["state"]
            .as_str()
            .filter(|s| matches!(*s, "starting" | "running" | "paused" | "stopped" | "failed"))
            .ok_or("Invalid debug state")?;
        req.data = serde_json::json!({"point":"ide.events","event":event,"state":state});
        return Ok(());
    }
    let file = if event == "workspace.activated" {
        None
    } else {
        let file = req.data["file"].as_str().ok_or("Missing event filename")?;
        if file.is_empty() || file.contains(['/', '\\']) || matches!(file, "." | "..") {
            return Err("IDE events accept a filename only".into());
        }
        if let Some(extensions) = &subscription.extensions {
            let suffix = Path::new(file).extension().and_then(|ext| ext.to_str());
            if !extensions
                .iter()
                .any(|ext| suffix.is_some_and(|s| s.eq_ignore_ascii_case(ext)))
            {
                return Err("File does not match event subscription".into());
            }
        }
        Some(file)
    };
    req.data = serde_json::json!({"point":"ide.events","event":event,"file":file});
    Ok(())
}

use crate::{
    PluginHost,
    api::{Dependency, DependencyState, host::HostEvent},
    registry::Registry,
};
use std::sync::{Arc, mpsc::sync_channel};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Topics {
    source: String,
    topics: Vec<String>,
}

pub(super) fn validate_plugin(ext: &Extension, dependencies: &[Dependency]) -> Result<(), String> {
    let filter: Topics = serde_json::from_value(ext.config.clone())
        .map_err(|e| format!("Invalid plugin.events subscription: {e}"))?;
    if !ext.executable
        || ext.version != 1
        || !(1..=64).contains(&filter.topics.len())
        || filter.topics.iter().any(|s| !valid_id(s))
        || !dependencies.iter().any(|dep| dep.id == filter.source)
    {
        return Err(
            "plugin.events requires executable, a declared dependency and explicit topics".into(),
        );
    }
    Ok(())
}

fn accepts(catalog: &Catalog, ext: &Extension, event: &HostEvent) -> bool {
    event.generation == catalog.generation
        && ext.config["source"] == event.plugin_id
        && ext.config["topics"]
            .as_array()
            .is_some_and(|list| list.iter().any(|t| t == &event.topic))
        && catalog.has_permission(&event.plugin_id, "host.events")
        && catalog.has_permission(&ext.plugin_id, "extension.plugin.events")
        && catalog.plugins.iter().any(|p| {
            p.id == ext.plugin_id
                && p.dependencies
                    .iter()
                    .any(|d| d.id == event.plugin_id && d.state == DependencyState::Active)
        })
}

pub(super) fn authorize_plugin(
    catalog: &Catalog,
    ext: &Extension,
    event: Option<&HostEvent>,
    req: &mut Request,
) -> Result<(), String> {
    let event = event
        .filter(|e| accepts(catalog, ext, e))
        .ok_or("Unauthorized plugin event")?;
    req.data = serde_json::json!({"point":"plugin.events","source":event.plugin_id,"topic":event.topic,"data":event.data});
    Ok(())
}

impl PluginHost {
    /// A bounded, serial dispatcher. The worker holds no host reference while idle.
    pub fn start_event_dispatch(self: &Arc<Self>) -> Result<(), String> {
        let (sender, rx) = sync_channel::<HostEvent>(64);
        let weak = Arc::downgrade(self);
        std::thread::Builder::new()
            .name("plugin-events".into())
            .spawn(move || {
                for event in rx {
                    let Some(host) = weak.upgrade() else { break };
                    let catalog = host.snapshot().catalog.clone();
                    for ext in catalog
                        .contributions("plugin.events", 1)
                        .filter(|ext| accepts(&catalog, ext, &event))
                    {
                        let request = Request {
                            generation: event.generation,
                            kind: "extension".into(),
                            command: ext.id.clone(),
                            ..Default::default()
                        };
                        if let Err(err) = host.dispatch_from(request, Some(&event), false) {
                            log::warn!("Event delivery to {} failed: {err}", ext.id);
                        }
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        self.set_event_sender(sender)?;
        let (sender, rx) = sync_channel::<Arc<Registry>>(4);
        let weak = Arc::downgrade(self);
        std::thread::Builder::new()
            .name("plugin-close".into())
            .spawn(move || {
                for previous in rx {
                    let Some(host) = weak.upgrade() else { break };
                    for ext in previous
                        .catalog
                        .contributions("ide.events", 1)
                        .filter(|ext| subscribed_close(ext))
                    {
                        if let Err(e) = host.closed(&previous, ext) {
                            log::warn!("Close notification to {} failed: {e}", ext.id);
                        }
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        self.closes
            .set(sender)
            .map_err(|_| "Close dispatcher already set".into())
    }

    pub(super) fn notify_closed(&self, old: &Arc<Registry>) {
        if old.workspace.is_some()
            && old
                .catalog
                .contributions("ide.events", 1)
                .any(subscribed_close)
            && let Some(sender) = self.closes.get()
            && let Err(e) = sender.try_send(old.clone())
        {
            log::warn!("Could not queue workspace close: {e}");
        }
    }

    // Never give a retired subscriber a handle to the next workspace, storage,
    // or other plugins. Invoke a fresh, unprivileged instance after revocation.
    fn closed(&self, old: &Registry, ext: &Extension) -> Result<(), String> {
        let id = &ext.plugin_id;
        if !old.catalog.has_permission(id, "extension.ide.events") {
            return Err("Missing event permission".into());
        }
        let digest = &old.index.records[id].digest;
        let package = crate::Package::read(&self.dir.join("packages").join(digest))?;
        if &package.digest != digest {
            return Err("Package fingerprint mismatch".into());
        }
        let fresh = self
            .runtime()?
            .compile(package.component().ok_or("Missing component")?)?;
        let request = Request {
            generation: old.catalog.generation,
            kind: "extension".into(),
            command: ext.id.clone(),
            data: serde_json::json!({"point":"ide.events","event":"workspace.closed","file":null}),
            ..Default::default()
        };
        let raw = fresh.invoke(&serde_json::to_string(&request).map_err(|e| e.to_string())?)?;
        let response: crate::api::Response =
            serde_json::from_str(&raw).map_err(|e| e.to_string())?;
        if let Some(message) = response.message {
            log::info!(
                "Workspace closed for {id}: {:?}",
                message.chars().take(512).collect::<String>()
            );
        }
        Ok(())
    }
}

fn subscribed_close(ext: &Extension) -> bool {
    ext.config["events"]
        .as_array()
        .is_some_and(|a| a.iter().any(|e| e == "workspace.closed"))
}

impl PluginHost {
    /// Run bounded `document.willSave` interceptors across active plugins.
    pub fn run_will_save(
        self: &std::sync::Arc<Self>,
        input: crate::api::WillSaveInput,
        cancel: Option<&std::sync::atomic::AtomicBool>,
    ) -> crate::api::WillSaveOutcome {
        let service: std::sync::Arc<dyn crate::api::PluginService> =
            std::sync::Arc::<Self>::clone(self);
        crate::api::invoke_document_will_save(service, input, cancel)
    }

    /// Run bounded `build.before` interceptors across active plugins.
    pub fn run_build_before(
        self: &std::sync::Arc<Self>,
        input: &crate::api::BuildBeforeInput,
        cancel: Option<&std::sync::atomic::AtomicBool>,
    ) -> crate::api::PreHookOutcome {
        let service: std::sync::Arc<dyn crate::api::PluginService> =
            std::sync::Arc::<Self>::clone(self);
        crate::api::invoke_build_before(service, input, cancel)
    }

    /// Run bounded `vcs.preCommit` interceptors across active plugins.
    pub fn run_vcs_pre_commit(
        self: &std::sync::Arc<Self>,
        input: &crate::api::VcsPreCommitInput,
        cancel: Option<&std::sync::atomic::AtomicBool>,
    ) -> crate::api::PreHookOutcome {
        let service: std::sync::Arc<dyn crate::api::PluginService> =
            std::sync::Arc::<Self>::clone(self);
        crate::api::invoke_vcs_pre_commit(service, input, cancel)
    }
}
