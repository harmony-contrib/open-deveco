//! The latest frame replaces any unseen one; hiding the dock releases its worker.
use super::*;
use nsh_core::file_dialog::{FileFilter, OpenDialog, SaveDialog};
use open_deveco_core::{DeviceProcessInfo, InspectorOptions};
use std::{collections::BTreeMap, path::PathBuf};

#[derive(Default)]
pub(super) struct Inbox {
    options: Option<InspectorOptions>,
    frame: Option<Frame>,
    result: Option<Result<(), String>>,
}

pub(super) struct Frame {
    snapshot: UiInspectorSnapshot,
    image: Option<Arc<str>>,
    layers: BTreeMap<String, Arc<str>>,
    warning: Option<String>,
}

impl Frame {
    fn new(snapshot: UiInspectorSnapshot, warning: Option<String>) -> Self {
        let image = snapshot
            .screenshot_png
            .as_deref()
            .map(|png| screenshot_data_uri(png).into());
        let layers = snapshot
            .layers
            .iter()
            .map(|(id, png)| (id.clone(), screenshot_data_uri(png).into()))
            .collect();
        Self {
            snapshot,
            image,
            layers,
            warning,
        }
    }
}

pub(super) fn device() -> String {
    store::selected_online_device().unwrap_or_default()
}

pub(super) fn stop() {
    inspector_state().update(|s| {
        s.inbox = None;
        s.busy = false;
        s.live = false;
        s.record = false;
    });
}

// Keep dock geometry but retire data and pending lookups belonging to the
// previous target. Continued frames from a live session retain zoom and pose.
fn reset_target(s: &mut InspectorPanelState) {
    reset_source(s);
    s.window_id = None;
    s.snapshot = None;
    s.screenshot_uri = None;
    s.textures.clear();
    s.nodes.clear();
    s.filter.clear();
    s.selected_idx = None;
    s.hovered_idx = None;
    s.collapsed.clear();
    s.highlighted.clear();
    s.rs = false;
    s.tab = dock::Tab::Attributes;
    s.three_d = false;
    s.zoom = 0.;
    s.fit = 0.;
    depth::reset(s);
}

fn should_reset_on_device_change(
    has_offline: bool,
    bound_device: Option<&str>,
    current_device: &str,
) -> bool {
    !has_offline && bound_device.is_some_and(|id| id != current_device)
}

pub(super) fn start(live: bool) {
    stop();
    let id = device();
    if id.is_empty() {
        inspector_state().update(|s| {
            if s.offline.is_none() {
                reset_target(s);
            }
            s.device = None;
            s.process = None;
        });
        fail(nsh_core::t!("panels.profiler_no_device"));
        return;
    }
    let service = app_services().device;
    let tools = store::current_toolchain();
    let inbox = Arc::new(Mutex::new(Inbox::default()));
    // A toolbar change can arrive before the next poll clears the old PID.
    let mut pid = None;
    inspector_state().update(|s| {
        if s.device.as_ref() != Some(&id) {
            s.process = None;
            reset_target(s);
        }
        pid = s.process.as_ref().map(|p| p.pid);
        s.busy = true;
        s.live = live && pid.is_some();
        s.offline = None;
        s.error = None;
        s.source_error = None;
        s.device = Some(id.clone());
        s.inbox = Some(inbox.clone());
        update_options(s);
    });
    let weak = Arc::downgrade(&inbox);
    std::thread::spawn(move || {
        service.configure_toolchain(&tools);
        let options = || {
            weak.upgrade()?
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .options
        };
        let mut receive = |snapshot, warning| {
            let frame = Frame::new(snapshot, warning);
            if let Some(slot) = weak.upgrade() {
                slot.lock().unwrap_or_else(|e| e.into_inner()).frame = Some(frame);
            }
        };
        let result = match pid {
            Some(pid) => service.watch_ui_inspector(&id, pid, &options, &mut receive),
            None => service
                .capture_ui_inspector(&id)
                .map(|frame| receive(frame, None)),
        };
        if let Some(slot) = weak.upgrade() {
            slot.lock().unwrap_or_else(|e| e.into_inner()).result =
                Some(result.map_err(|e| e.to_string()));
        }
    });
}

pub(super) fn update_options(s: &InspectorPanelState) {
    if let Some(slot) = &s.inbox {
        slot.lock().unwrap_or_else(|e| e.into_inner()).options = Some(InspectorOptions {
            window_id: s.window_id,
            live: s.live,
            layers: s.three_d,
            events: s.record,
        });
    }
}

pub(super) fn poll() {
    let stale = inspector_state().with_untracked(|s| {
        should_reset_on_device_change(s.offline.is_some(), s.device.as_deref(), &device())
    });
    if stale {
        stop();
        inspector_state().update(|s| {
            s.process = None;
            s.device = None;
            reset_target(s);
        });
        return;
    }
    let Some((frame, result)) = inspector_state().with_untracked(|s| {
        let mut inbox = s.inbox.as_ref()?.lock().unwrap_or_else(|e| e.into_inner());
        Some((inbox.frame.take(), inbox.result.take()))
    }) else {
        return;
    };
    if let Some(frame) = frame {
        install(frame, false);
    }
    if let Some(result) = result {
        stop();
        if let Err(e) = result {
            fail(e);
        }
    }
}

fn install(mut frame: Frame, offline: bool) {
    inspector_state().update(|s| {
        s.busy = false;
        s.error = frame
            .warning
            .map(|reason| format!("{} · {reason}", nsh_core::t!("inspector.fallback")).into());
        if offline {
            reset_target(s);
        }
        if s.window_id.is_some() && s.window_id != frame.snapshot.window_id {
            s.window_id = None;
            update_options(s);
        }
        if s.snapshot
            .as_ref()
            .is_some_and(|old| old.window_id != frame.snapshot.window_id)
        {
            s.selected_idx = None;
            s.hovered_idx = None;
            s.highlighted.clear();
            s.collapsed.clear();
            reset_source(s);
        }
        let (w, h) = snapshot_screen_size(&frame.snapshot);
        s.fit = compute_fit(s.viewport.0, s.viewport.1, w, h);
        if !offline
            && s.process.is_some()
            && let Some(old) = s.snapshot.as_ref()
        {
            let mut events = old.events.clone();
            if s.record {
                events.append(&mut frame.snapshot.events);
            }
            events.drain(..events.len().saturating_sub(256));
            frame.snapshot.events = events;
        }
        s.snapshot = Some(Arc::new(frame.snapshot));
        s.screenshot_uri = frame.image;
        s.textures = frame.layers;
        select_tree(s, s.rs);
    });
}

pub(super) fn select_tree(s: &mut InspectorPanelState, render: bool) {
    let Some(snapshot) = &s.snapshot else {
        return;
    };
    let previous = s.selected_idx.and_then(|i| s.nodes.get(i));
    let id = previous.map(|n| n.component_id.as_ref().unwrap_or(&n.id));
    let nodes = if render {
        &snapshot.rs_nodes
    } else {
        &snapshot.nodes
    };
    let index = id
        .filter(|id| !id.is_empty())
        .and_then(|id| {
            nodes
                .iter()
                .position(|n| n.component_id.as_ref().unwrap_or(&n.id) == id)
        })
        .or_else(|| (!nodes.is_empty()).then_some(0));
    let changed = render != s.rs || index != s.selected_idx;
    if render != s.rs {
        s.collapsed.clear();
        s.filter.clear();
    }
    s.rs = render;
    s.nodes.clone_from(nodes);
    s.selected_idx = index;
    if changed {
        reset_source(s);
    }
}

pub(super) fn select_window(id: Option<u64>) {
    let live = inspector_state().with_untracked(|s| s.live);
    inspector_state().update(|s| {
        s.window_id = id;
    });
    // A fresh channel prevents pending screenshots, RS nodes and layer replies
    // from the old window being paired with the new window's tree.
    start(live);
}

pub(super) fn select_process(p: DeviceProcessInfo, id: String) {
    inspector_state().update(|s| {
        reset_target(s);
        s.device = Some(id);
        s.process = Some(p);
    });
    start(true);
}

fn fail(e: String) {
    inspector_state().update(|s| {
        s.error = Some(e.into());
        s.busy = false;
    });
}

pub(super) fn pick() {
    spawn(async move {
        match pick_paths(
            OpenDialog::files()
                .title(nsh_core::t!("inspector.load"))
                .filter(FileFilter::new(nsh_core::t!("inspector.load"), ["arkli"])),
        )
        .await
        {
            Ok(Some(paths)) => {
                if let Some(path) = paths.into_iter().next() {
                    load(path)
                }
            }
            Ok(None) => {}
            Err(e) => fail(e.to_string()),
        }
    });
}

pub(super) fn show_quality(snapshot: &UiInspectorSnapshot, index: usize) {
    stop();
    inspector_state().update(|s| {
        s.device = None;
        s.process = None;
        s.offline = Some(nsh_core::t!("quality.title"));
    });
    install(Frame::new(snapshot.clone(), None), true);
    inspector_state().update(|s| select_node(s, index));
}

pub(super) fn load(path: PathBuf) {
    stop();
    let service = app_services().device;
    let name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let inbox = Arc::new(Mutex::new(Inbox::default()));
    inspector_state().update(|s| {
        s.inbox = Some(inbox.clone());
        s.busy = true;
        s.device = None;
        s.process = None;
        s.error = None;
    });
    let weak = Arc::downgrade(&inbox);
    spawn(async move {
        let result = blocking(move || {
            service
                .load_ui_snapshot(&path)
                .map(|frame| Frame::new(frame, None))
        })
        .await;
        if weak.upgrade().is_none() {
            return;
        }
        stop();
        match result {
            Ok(Ok(frame)) => {
                inspector_state().update(|s| s.offline = Some(name));
                install(frame, true);
            }
            Ok(Err(e)) => fail(e.to_string()),
            Err(e) => fail(e.to_string()),
        }
    });
}

pub(super) fn save() {
    let Some(frame) = inspector_state().with_untracked(|s| s.snapshot.clone()) else {
        return;
    };
    let service = app_services().device;
    spawn(async move {
        match pick_save_path(
            SaveDialog::new()
                .title(nsh_core::t!("inspector.save"))
                .file_name("layout.arkli"),
        )
        .await
        {
            Ok(Some(mut path)) => {
                if path.extension().is_none() {
                    path.set_extension("arkli");
                }
                match blocking(move || service.save_ui_snapshot(&path, &frame)).await {
                    Ok(Ok(())) => {
                        store::set_status_custom(nsh_core::t!("inspector.saved").to_string())
                    }
                    Ok(Err(e)) => fail(e.to_string()),
                    Err(e) => fail(e.to_string()),
                }
            }
            Ok(None) => {}
            Err(e) => fail(e.to_string()),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::should_reset_on_device_change;

    #[test]
    fn device_change_resets_live_target_but_preserves_offline_snapshot() {
        // Switching live device A -> B or disconnecting resets stale live data.
        assert!(should_reset_on_device_change(false, Some("dev-a"), "dev-b"));
        assert!(should_reset_on_device_change(false, Some("dev-a"), ""));
        // Same device or unbound state does not reset.
        assert!(!should_reset_on_device_change(
            false,
            Some("dev-a"),
            "dev-a"
        ));
        assert!(!should_reset_on_device_change(false, None, "dev-b"));
        // Offline snapshots are never wiped when the toolbar device changes.
        assert!(!should_reset_on_device_change(true, Some("dev-a"), "dev-b"));
        assert!(!should_reset_on_device_change(true, Some("dev-a"), ""));
    }
}
