//! Deliver metadata only, off the UI thread, in order. File identity is
//! local to this watcher. Guests receive a basename and never an absolute path.
use super::controller::{background_task, catalog};
use crate::store;
use nsh_core::prelude::*;
use open_deveco_core::plugin::{Catalog, Extension, Request};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet, VecDeque},
    path::{Path, PathBuf},
};

#[derive(Clone, Default, PartialEq)]
struct Documents {
    generation: u64,
    root: Option<PathBuf>,
    subscribers: BTreeSet<String>,
    open: BTreeMap<PathBuf, (bool, Option<SharedString>)>,
    active: Option<PathBuf>,
    debug: Option<&'static str>,
}

fn interested(extension: &Extension, event: &str, file: Option<&Path>) -> bool {
    let config = &extension.config;
    if !extension.executable
        || !config["events"]
            .as_array()
            .is_some_and(|items| items.iter().any(|v| v == event))
    {
        return false;
    }
    match (file, config.get("extensions")) {
        (Some(path), Some(filter)) => {
            path.extension()
                .and_then(|s| s.to_str())
                .is_some_and(|suffix| {
                    filter.as_array().is_some_and(|list| {
                        list.iter()
                            .filter_map(|v| v.as_str())
                            .any(|s| s.eq_ignore_ascii_case(suffix))
                    })
                })
        }
        _ => true,
    }
}

fn deliveries(catalog: &Catalog, event: &str, file: Option<&Path>) -> Vec<Request> {
    if !catalog.workspace_active {
        return Vec::new();
    }
    let name = file.and_then(Path::file_name).and_then(|s| s.to_str());
    catalog
        .contributions("ide.events", 1)
        .filter(|ext| {
            catalog.has_permission(&ext.plugin_id, "extension.ide.events")
                && interested(ext, event, file)
        })
        .map(|ext| Request {
            generation: catalog.generation,
            kind: "extension".into(),
            command: ext.id.clone(),
            data: serde_json::json!({"point":"ide.events","event":event,"file":name}),
            ..Default::default()
        })
        .collect()
}

#[derive(Default)]
struct Events {
    busy: bool,
    pending: VecDeque<Request>,
    build: Option<(&'static str, PathBuf)>,
}

impl Events {
    fn queue(&mut self, tasks: Vec<Request>) {
        let Some(first) = tasks.first() else {
            return;
        };
        self.pending
            .retain(|req| req.generation == first.generation);
        for request in tasks {
            // Only coalesce edits after the last save/activation/close.
            // A second subscriber may have another pending edit in the tail.
            if request.data["event"] == "document.changed"
                && self
                    .pending
                    .iter()
                    .rev()
                    .take_while(|last| last.data["event"] == "document.changed")
                    .any(|last| last.command == request.command && last.data == request.data)
            {
                continue;
            }
            if self.pending.len() >= 256 {
                // Reserve capacity for state transitions and successful saves.
                if let Some(index) = self
                    .pending
                    .iter()
                    .position(|r| r.data["event"] == "document.changed")
                {
                    self.pending.remove(index);
                } else {
                    log::warn!("Plugin event queue full");
                    break;
                }
            }
            self.pending.push_back(request);
        }
    }
}

fn drain() {
    let mut next = None;
    crate::projects::local::<RefCell<Events>>().with_untracked(|cell| {
        let mut s = cell.borrow_mut();
        if !s.busy {
            next = s.pending.pop_front();
            s.busy = next.is_some();
        }
    });
    if let Some(request) = next {
        background_task(
            move |service| {
                if request.generation != service.catalog().generation {
                    return Ok(None);
                }
                let saved = (request.data["event"] == "document.saved")
                    .then(|| (request.generation, request.command.clone()));
                service.invoke(request)?;
                Ok(saved)
            },
            |result| {
                match result {
                    Ok(Some((generation, id))) => store::test_document_saved(generation, &id),
                    Ok(None) => (),
                    Err(error) => log::warn!("Plugin event: {error}"),
                }
                crate::projects::local::<RefCell<Events>>()
                    .with_untracked(|cell| cell.borrow_mut().busy = false);
                drain();
            },
        );
    }
}

fn enqueue(catalog: &Catalog, event: &str, file: Option<&Path>) {
    dispatch(deliveries(catalog, event, file));
}

fn dispatch(tasks: Vec<Request>) {
    if tasks.is_empty() {
        return;
    }
    crate::projects::local::<RefCell<Events>>().with_untracked(|cell| {
        cell.borrow_mut().queue(tasks);
    });
    drain();
}

pub(crate) fn saved(path: &Path) {
    untracked(|| enqueue(&catalog(), "document.saved", Some(path)));
}

pub(crate) fn build_started(operation: &'static str) {
    let root = store::current_project_root();
    crate::projects::local::<RefCell<Events>>()
        .with_untracked(|cell| cell.borrow_mut().build = Some((operation, root)));
    emit("build.started", "operation", operation, None);
    if operation == "debug" {
        debug_event("starting");
    }
}

pub(crate) fn build_finished(success: bool, debug_failed: bool) {
    let Some((operation, root)) = crate::projects::local::<RefCell<Events>>()
        .with_untracked(|cell| cell.borrow_mut().build.take())
    else {
        return;
    };
    if store::current_screen() != store::AppScreen::Workspace
        || store::current_project_root() != root
    {
        return;
    }
    emit("build.finished", "operation", operation, Some(success));
    if debug_failed {
        debug_event("failed");
    }
}

pub(crate) fn debug_event(state: &'static str) {
    emit("debug.changed", "state", state, None);
}

fn emit(event: &str, key: &str, value: &str, success: Option<bool>) {
    untracked(|| {
        let mut tasks = deliveries(&catalog(), event, None);
        for req in &mut tasks {
            req.data[key] = value.into();
            if let Some(ok) = success {
                req.data["success"] = ok.into();
            }
        }
        dispatch(tasks);
    });
}

impl Documents {
    fn transitions(&self, old: &Self, catalog: &Catalog) -> Vec<Request> {
        if self.root.is_none() {
            return Vec::new();
        }
        let mut output = Vec::new();
        let same_root = self.root == old.root;
        // Activating a new watcher must not re-open documents in unrelated
        // subscriptions (a theme or preference change also bumps generation).
        for initial in [true, false] {
            let chosen = |id: &str| initial != (same_root && old.subscribers.contains(id));
            if !self.subscribers.iter().any(|id| chosen(id)) {
                continue;
            }
            let empty = Self::default();
            let prev = if initial { &empty } else { old };
            let mut send = |event: &str, path: Option<&Path>| {
                let mut items = deliveries(catalog, event, path);
                items.retain(|req| chosen(&req.command));
                if event == "debug.changed" {
                    for req in &mut items {
                        req.data["state"] = self.debug.unwrap_or("stopped").into();
                    }
                }
                output.extend(items);
            };
            if initial {
                send("workspace.activated", None);
            }
            if prev.active != self.active
                && let Some(path) = &prev.active
            {
                send("document.deactivated", Some(path));
            }
            for path in prev.open.keys().filter(|p| !self.open.contains_key(*p)) {
                send("document.closed", Some(path));
            }
            for (path, (dirty, content)) in &self.open {
                match prev.open.get(path) {
                    None => send("document.opened", Some(path)),
                    Some((was_dirty, before)) => {
                        if !was_dirty && *dirty {
                            send("document.dirty", Some(path));
                        }
                        if before != content {
                            send("document.changed", Some(path));
                        }
                    }
                }
            }
            if prev.active != self.active
                && let Some(path) = &self.active
            {
                send("document.activated", Some(path));
            }
            if prev.debug != self.debug && !(prev.debug == Some("stopped") && self.debug.is_none())
            {
                send("debug.changed", None);
            }
        }
        output
    }
}

pub(super) fn watch() {
    let previous = stored(Documents::default());
    let docs = computed(|| {
        let snapshot = catalog();
        if !snapshot.workspace_active || store::current_screen() != store::AppScreen::Workspace {
            return Documents::default();
        }
        let subscribers: BTreeSet<_> = snapshot
            .contributions("ide.events", 1)
            .filter(|e| {
                e.executable && snapshot.has_permission(&e.plugin_id, "extension.ide.events")
            })
            .map(|e| e.id.clone())
            .collect();
        if subscribers.is_empty() {
            return Documents::default();
        }
        let active = store::active_file_index();
        let mut docs = Documents {
            generation: snapshot.generation,
            root: Some(store::current_project_root()),
            subscribers,
            debug: store::debug_phase(),
            ..Default::default()
        };
        for index in store::open_tabs() {
            if let Some(file) = store::plugin_file(index) {
                if active == Some(index) {
                    docs.active = Some(file.full_path.clone());
                }
                docs.open.insert(file.full_path, (file.dirty, file.content));
            }
        }
        docs
    });
    effect(move || {
        let current = docs.get();
        untracked(|| {
            let old = previous.replace(current.clone());
            dispatch(current.transitions(&old, &catalog()));
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_deveco_core::plugin::PluginInfo;
    use serde_json::json;
    #[test]
    fn grants_filter_event_kind_and_hide_parent_paths() {
        let mut c = Catalog {
            generation: 12,
            workspace_active: true,
            plugins: vec![PluginInfo {
                id: "demo".into(),
                enabled: true,
                ..Default::default()
            }],
            extensions: vec![Extension {
                id: "demo.watch".into(),
                plugin_id: "demo".into(),
                point: "ide.events".into(),
                executable: true,
                version: 1,
                config: json!({"events":["document.saved"],"extensions":["demo"]}),
            }],
            ..Default::default()
        };
        let file = Some(Path::new("private/example.demo"));
        assert!(deliveries(&c, "document.saved", file).is_empty());
        c.plugins[0].permissions.push("extension.ide.events".into());
        assert!(deliveries(&c, "document.opened", file).is_empty());
        assert!(deliveries(&c, "document.saved", Some(Path::new("other.txt"))).is_empty());
        let tasks = deliveries(&c, "document.saved", file);
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].data["file"], "example.demo");
        assert!(tasks[0].text.is_empty());
        assert_eq!(tasks[0].generation, 12);
    }

    #[test]
    fn transitions_notify_only_new_subscribers_and_preserve_editor_order() {
        let mut c = Catalog {
            workspace_active: true,
            plugins: vec![PluginInfo {
                id: "demo".into(),
                enabled: true,
                permissions: vec!["extension.ide.events".into()],
                ..Default::default()
            }],
            ..Default::default()
        };
        for id in ["old", "new"] {
            let events = [
                "workspace.activated",
                "document.activated",
                "document.deactivated",
                "document.opened",
                "document.closed",
                "document.dirty",
                "document.changed",
                "document.saved",
                "debug.changed",
            ];
            c.extensions.push(Extension {
                id: id.into(),
                plugin_id: "demo".into(),
                point: "ide.events".into(),
                version: 1,
                executable: true,
                config: json!({"events":events}),
            });
        }
        let source = PathBuf::from("private/source.ets");
        let target = PathBuf::from("private/target.ets");
        let mut old = Documents {
            root: Some("private".into()),
            active: Some(source.clone()),
            open: [(source.clone(), (false, Some("before".into())))].into(),
            subscribers: ["old".into()].into(),
            ..Default::default()
        };
        let mut next = old.clone();
        next.generation += 1;
        next.subscribers.insert("new".into());
        let first = next.transitions(&old, &c);
        assert_eq!(first.len(), 3);
        assert!(first.iter().all(|r| r.command == "new"));
        old = next.clone();
        next.open
            .insert(source.clone(), (true, Some("after".into())));
        next.open
            .insert(target.clone(), (false, Some("sample".into())));
        next.active = Some(target);
        next.debug = Some("paused");
        let updated = next.transitions(&old, &c);
        let actions: Vec<_> = updated
            .iter()
            .filter(|r| r.command == "old")
            .map(|r| r.data["event"].as_str().unwrap())
            .collect();
        assert_eq!(
            actions,
            [
                "document.deactivated",
                "document.dirty",
                "document.changed",
                "document.opened",
                "document.activated",
                "debug.changed"
            ]
        );
        assert_eq!(updated.last().unwrap().data["state"], "paused");
        assert!(
            updated
                .iter()
                .all(|r| r.text.is_empty() && !r.data.to_string().contains("private"))
        );
        let mut queue = Events::default();
        for event in [
            "document.changed",
            "document.changed",
            "document.saved",
            "document.changed",
        ] {
            queue.queue(deliveries(&c, event, Some(&source)));
        }
        assert_eq!(queue.pending.len(), 6);
        c.generation += 1;
        queue.queue(deliveries(&c, "document.closed", Some(&source)));
        assert_eq!(queue.pending.len(), 2);
    }
}
