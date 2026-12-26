//! The selected tab is projected into IdeState for existing debugger actions.
//! All inactive data stays with the original session instead of being copied
//! from the toolbar selection or merged into the foreground console.
mod peers;
#[cfg(test)]
mod tests;
pub(in crate::store) use peers::*;

use super::*;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

#[derive(Clone, Default)]
pub(in crate::store) struct Sessions {
    next: u64,
    tabs: Vec<Tab>,
    selected: Option<u64>,
    closing: Option<u64>,
    last_poll: std::cell::Cell<Option<Instant>>,
}

#[derive(Clone, Default)]
struct Tab {
    id: u64,
    title: String,
    launch: Option<Launch>,
    pinned: bool,
    stopping: bool,
    parent: Option<u64>,
    child_id: Option<String>,
    content: Content,
}

impl Tab {
    fn deployment(launch: Launch) -> Self {
        Self {
            title: format!("{} · {}", launch.name, launch.device),
            launch: Some(launch),
            ..Default::default()
        }
    }
}

#[derive(Clone)]
struct Launch {
    name: String,
    module: String,
    product: String,
    target: String,
    bundle: String,
    device: String,
}

impl Launch {
    fn matches(&self, config: &RunConfiguration) -> bool {
        self.name == config.name
            && self.module == config.module_name
            && self.product == config.product_name
            && self.target == config.target_name
            && config.target == BuildTarget::Hap
            && config.deployment != Deployment::InstallOnly
    }
}

#[derive(Clone, Default)]
struct Content {
    snapshot: Option<DebugSessionSnapshot>,
    breakpoint_runtime: super::debug::DebugBreakpointRuntime,
    logs: Vec<SharedString>,
    eval: String,
    paused: Option<(Option<PathBuf>, u32)>,
    reload: Option<build::ReloadTarget>,
}

impl Content {
    fn take(s: &mut IdeState) -> Self {
        Self {
            snapshot: s.debug_snapshot.take(),
            breakpoint_runtime: std::mem::take(&mut s.breakpoint_runtime),
            logs: std::mem::take(&mut s.debug_console_logs),
            eval: std::mem::take(&mut s.debug_eval_input),
            paused: s.last_paused_location.take(),
            reload: s.reload.take(),
        }
    }
    fn restore(self, s: &mut IdeState) {
        s.debug_snapshot = self.snapshot;
        s.breakpoint_runtime = self.breakpoint_runtime;
        s.debug_console_logs = self.logs;
        s.debug_eval_input = self.eval;
        s.last_paused_location = self.paused;
        s.reload = self.reload;
        s.hover_tooltip = None;
        s.debug_view.quick_eval = None;
    }
}

impl Sessions {
    fn tab(&self, id: u64) -> Option<&Tab> {
        self.tabs.iter().find(|t| t.id == id)
    }
    fn tab_mut(&mut self, id: u64) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|t| t.id == id)
    }
    fn current(&self) -> Option<&Tab> {
        self.selected.and_then(|id| self.tab(id))
    }
    fn add(&mut self, mut tab: Tab) -> u64 {
        self.next += 1;
        tab.id = self.next;
        self.tabs.push(tab);
        self.next
    }
    fn trim(&mut self) {
        let selected = self.selected;
        let mut ended = 0;
        self.tabs.reverse();
        self.tabs.retain(|t| {
            if selected == Some(t.id)
                || t.pinned
                || t.stopping
                || live_snapshot(t.content.snapshot.as_ref()).is_some()
            {
                return true;
            }
            ended += 1;
            ended <= 12
        });
        self.tabs.reverse();
    }
}

fn live_snapshot(snapshot: Option<&DebugSessionSnapshot>) -> Option<&str> {
    snapshot
        .filter(|snap| {
            !matches!(
                snap.status,
                DebugSessionStatus::Stopped | DebugSessionStatus::Error(_)
            )
        })
        .map(|snap| snap.session_id.as_str())
}

fn sid(s: &IdeState, tab: &Tab) -> Option<String> {
    if s.debug_tabs.selected == Some(tab.id) {
        s.live_session_id().map(str::to_owned)
    } else {
        live_snapshot(tab.content.snapshot.as_ref()).map(str::to_owned)
    }
}

fn park(s: &mut IdeState) {
    let content = Content::take(s);
    if let Some(id) = s.debug_tabs.selected.take()
        && let Some(tab) = s.debug_tabs.tab_mut(id)
    {
        tab.content = content;
    }
    s.debug_tabs.closing = None;
    s.hover_tooltip = None;
    s.debug_view.quick_eval = None;
}

fn begin(s: &mut IdeState, tab: Tab) {
    park(s);
    let id = s.debug_tabs.add(tab);
    s.debug_tabs.selected = Some(id);
    s.debug_tabs.trim();
}

pub(super) fn deploying(s: &mut IdeState, config: &RunConfiguration, device: &str, bundle: &str) {
    begin(
        s,
        Tab::deployment(Launch {
            name: config.name.clone(),
            module: config.module_name.clone(),
            product: config.product_name.clone(),
            target: config.target_name.clone(),
            bundle: bundle.into(),
            device: device.into(),
        }),
    );
}

pub(super) fn attaching(s: &mut IdeState, cfg: &DebugSessionConfig) {
    let title = if let Some(file) = &cfg.core_dump {
        file.file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    } else {
        format!(
            "{} · {} · PID {}",
            cfg.bundle_name,
            cfg.device_id,
            cfg.pid.unwrap_or_default()
        )
    };
    begin(
        s,
        Tab {
            title,
            ..Default::default()
        },
    );
}

pub(crate) fn can_launch() -> bool {
    !crate::store::arkui_x::running()
        && !build_busy()
        && !run_output::stopping()
        && !testing::debugging()
        && state().with(|s| {
            s.debug_tabs.tabs.iter().all(|t| !t.stopping)
                && (s.live_session_id().is_none() || s.debug_tabs.current().is_some())
        })
}

pub(super) fn conflicts(devices: &[String], bundle: &str) -> bool {
    state().with_untracked(|s| {
        s.debug_tabs.tabs.iter().any(|tab| {
            tab.launch
                .as_ref()
                .is_some_and(|target| target.bundle == bundle && devices.contains(&target.device))
                && (tab.stopping || sid(s, tab).is_some())
        })
    })
}

pub(crate) fn tabs() -> Vec<u64> {
    state().with(|s| s.debug_tabs.tabs.iter().map(|t| t.id).collect())
}
pub(crate) fn selected() -> Option<u64> {
    state().with(|s| s.debug_tabs.selected)
}
pub(crate) fn label(id: u64) -> SharedString {
    state().with(|s| {
        s.debug_tabs
            .tab(id)
            .map(|t| SharedString::from(t.title.clone()))
            .unwrap_or_default()
    })
}
pub(crate) fn live(id: u64) -> bool {
    state().with(|s| s.debug_tabs.tab(id).is_some_and(|t| sid(s, t).is_some()))
}
pub(crate) fn pinned(id: u64) -> bool {
    state().with(|s| s.debug_tabs.tab(id).is_some_and(|t| t.pinned))
}
pub(crate) fn toggle_pin(id: u64) {
    state().update(|s| {
        if let Some(t) = s.debug_tabs.tab_mut(id) {
            t.pinned = !t.pinned;
            s.debug_tabs.closing = None;
        }
    });
}

fn switch(s: &mut IdeState, id: u64) {
    if s.debug_tabs.selected == Some(id) || s.debug_tabs.tab(id).is_none() {
        return;
    }
    park(s);
    let Some(tab) = s.debug_tabs.tab_mut(id) else {
        return;
    };
    let content = std::mem::take(&mut tab.content);
    content.restore(s);
    s.debug_tabs.selected = Some(id);
    s.debug_tabs.last_poll.set(None);
}

fn locked() -> bool {
    matches!(
        activity(),
        Some(Activity::Debug | Activity::Build(BuildTask::HotReload))
    ) || testing::debugging()
}

pub(crate) fn select(id: u64) {
    if !locked() {
        state().update(|s| switch(s, id));
    }
}

fn remove(s: &mut IdeState, id: u64) {
    let Some(i) = s.debug_tabs.tabs.iter().position(|t| t.id == id) else {
        return;
    };
    s.debug_tabs.tabs.remove(i);
    s.debug_tabs.closing = None;
    if s.debug_tabs.selected == Some(id) {
        Content::take(s);
        s.debug_tabs.selected = None;
        if let Some(next) = s
            .debug_tabs
            .tabs
            .get(i)
            .or_else(|| s.debug_tabs.tabs.last())
            .map(|t| t.id)
        {
            switch(s, next);
        }
    }
}

pub(crate) fn ask_close(id: u64) {
    if locked() {
        return;
    }
    state().update(|s| {
        let Some(tab) = s.debug_tabs.tab(id) else {
            return;
        };
        if tab.pinned || tab.stopping {
            return;
        }
        if sid(s, tab).is_some() {
            switch(s, id);
            s.debug_tabs.closing = Some(id);
        } else {
            remove(s, id);
        }
    });
}

pub(crate) fn closing() -> Option<u64> {
    state().with(|s| s.debug_tabs.closing)
}
pub(crate) fn cancel_close() {
    state().update(|s| s.debug_tabs.closing = None);
}
pub(crate) fn stop_and_close(id: u64) {
    if closing() == Some(id) && selected() == Some(id) {
        stop(id, true, false);
    }
}

/// Close one tab after the user confirmed stopping a live session.
pub(crate) fn close_now(id: u64) {
    if locked() {
        return;
    }
    let mut stop_live = false;
    state().update(|s| {
        let (pinned, stopping, live) = {
            let Some(tab) = s.debug_tabs.tab(id) else {
                return;
            };
            (tab.pinned, tab.stopping, sid(s, tab).is_some())
        };
        if pinned || stopping {
            return;
        }
        if live {
            switch(s, id);
            stop_live = true;
        } else {
            remove(s, id);
        }
    });
    if stop_live {
        stop(id, true, false);
    }
}

pub(crate) fn stopping() -> bool {
    state().with(|s| s.debug_tabs.current().is_some_and(|t| t.stopping))
}
pub(crate) fn any_live() -> bool {
    state().with(|s| {
        s.live_session_id().is_some()
            || s.debug_tabs
                .tabs
                .iter()
                .any(|t| live_snapshot(t.content.snapshot.as_ref()).is_some())
    })
}

fn ready(s: &IdeState, launch: &Launch) -> bool {
    s.profiles.items.iter().any(|c| launch.matches(c))
        && s.devices
            .iter()
            .any(|d| d.id == launch.device && d.state == DeviceState::Online)
}

pub(crate) fn can_rerun() -> bool {
    can_launch()
        && state().with(|s| {
            s.debug_tabs
                .current()
                .and_then(|t| t.launch.as_ref())
                .is_some_and(|launch| ready(s, launch))
        })
}

pub(crate) fn rerun() {
    if !can_rerun() {
        return;
    }
    let Some(id) = selected() else { return };
    if live(id) {
        stop(id, false, true);
    } else {
        restart(id);
    }
}

fn restart(id: u64) {
    if !can_rerun() || selected() != Some(id) {
        return;
    }
    let Some((index, target)) = state().with_untracked(|s| {
        let target = s.debug_tabs.current()?.launch.clone()?;
        let index = s.profiles.items.iter().position(|c| target.matches(c))?;
        Some((index, target))
    }) else {
        return;
    };
    configurations::choose(index);
    if state().with_untracked(|s| {
        !target.matches(configurations::active(s))
            || configurations::active_bundle(s) != target.bundle
    }) {
        set_status_custom(nsh_core::t!("run_tabs.changed_target"));
        return;
    }
    select_device(target.device);
    super::trigger_debug();
}

fn mark_ended(s: &mut IdeState, id: u64) {
    let line: SharedString = format!("[dap] {}", nsh_core::t!("status.debug_stopped")).into();
    let mut cleared_selected = false;
    for tab in &mut s.debug_tabs.tabs {
        if tab.id != id && tab.parent != Some(id) {
            continue;
        }
        if s.debug_tabs.selected == Some(tab.id) {
            cleared_selected = true;
        } else {
            tab.content.snapshot = None;
            tab.content.breakpoint_runtime.clear();
            tab.content.paused = None;
            tab.content.reload = None;
            tab.content.logs.push(line.clone());
        }
        if s.debug_tabs.closing == Some(tab.id) {
            s.debug_tabs.closing = None;
        }
    }
    if cleared_selected {
        s.clear_debug_session();
        s.reload = None;
        s.hover_tooltip = None;
        s.debug_view.quick_eval = None;
        s.debug_console_logs.push(line);
        s.status_message = StatusText::Key("status.debug_stopped");
    }
}

pub(super) fn stop_selected() -> bool {
    let Some(id) = selected() else { return false };
    if !live(id) {
        return false;
    }
    stop(id, false, false);
    true
}

fn stop(id: u64, close: bool, rerun: bool) {
    if locked() || selected() != Some(id) || stopping() {
        return;
    }
    let Some(session_id) = live_session_id() else {
        return;
    };
    state().update(|s| {
        if let Some(tab) = s.debug_tabs.tab_mut(id) {
            tab.stopping = true;
        }
        s.debug_tabs.closing = None;
    });
    let dap = app_services().dap;
    let root = current_project_root();
    let expected = session_id.clone();
    crate::plugins::background_task(
        move |_| {
            dap.stop_session(&DebugSessionHandle { session_id })
                .map_err(|e| e.to_string())
        },
        move |result| {
            if root != current_project_root() {
                return;
            }
            let mut restart_after = false;
            state().update(|s| {
                let Some(tab) = s.debug_tabs.tab(id) else {
                    return;
                };
                if !tab.stopping || sid(s, tab).is_some_and(|value| value != expected) {
                    return;
                }
                if let Some(tab) = s.debug_tabs.tab_mut(id) {
                    tab.stopping = false;
                }
                if let Err(error) = result {
                    let message: SharedString = format!("[dap] {error}").into();
                    if s.debug_tabs.selected == Some(id) {
                        s.status_message = StatusText::DebugNotice(message.clone());
                        s.debug_console_logs.push(message);
                    } else if let Some(tab) = s.debug_tabs.tab_mut(id) {
                        tab.content.logs.push(message);
                    }
                    return;
                }
                mark_ended(s, id);
                if close {
                    remove(s, id);
                }
                restart_after = rerun && s.debug_tabs.selected == Some(id);
            });
            if restart_after {
                restart(id);
            }
        },
    );
}

fn cleanup(dap: Arc<dyn DapService>, sessions: Vec<String>) {
    if sessions.is_empty() {
        return;
    }
    std::thread::spawn(move || {
        for session_id in sessions {
            if let Err(error) = dap.stop_session(&DebugSessionHandle { session_id }) {
                log::warn!("Could not release background debug session: {error}");
            }
        }
    });
}

pub(crate) fn reset() {
    let mut sessions = Vec::new();
    let mut external = false;
    state().update(|s| {
        for tab in &s.debug_tabs.tabs {
            if tab.parent.is_none()
                && !tab.stopping
                && let Some(id) = sid(s, tab)
            {
                sessions.push(id);
            }
        }
        external = s.debug_tabs.selected.is_none() && s.live_session_id().is_some();
        if !external {
            Content::take(s);
        }
        s.debug_tabs = Sessions {
            next: s.debug_tabs.next,
            ..Default::default()
        };
    });
    if external {
        super::debug_stop();
    }
    cleanup(app_services().dap, sessions);
}

pub(in crate::store) fn append_delta(
    logs: &mut Vec<SharedString>,
    previous: &[String],
    next: &[String],
) {
    let offset = if next.starts_with(previous) {
        previous.len()
    } else {
        (1..=previous.len().min(next.len()))
            .rev()
            .find(|&n| previous.ends_with(&next[..n]))
            .unwrap_or_default()
    };
    logs.extend(next[offset..].iter().cloned().map(SharedString::from));
    let overflow = logs.len().saturating_sub(1000);
    logs.drain(..overflow);
}

// The DAP manager exposes snapshots and the list of attached Ark runtimes
// from its cache. No transport request is made by the renderer.
pub(in crate::store) fn poll(dap: &Arc<dyn DapService>) {
    let (parents, changed) = state().with_untracked(|s| {
        let mut parents = Vec::new();
        let mut changed = Vec::new();
        if s.debug_tabs.tabs.is_empty()
            || s.debug_tabs
                .last_poll
                .get()
                .is_some_and(|last| last.elapsed() < Duration::from_millis(400))
        {
            return (parents, changed);
        }
        s.debug_tabs.last_poll.set(Some(Instant::now()));
        for tab in &s.debug_tabs.tabs {
            if tab.stopping {
                continue;
            }
            let Some(session_id) = sid(s, tab) else {
                continue;
            };
            if tab.parent.is_none() {
                parents.push((tab.id, session_id.clone()));
            }
            if s.debug_tabs.selected != Some(tab.id) {
                let snapshot = dap.snapshot(&session_id);
                if snapshot != tab.content.snapshot {
                    changed.push((tab.id, snapshot));
                }
            }
        }
        (parents, changed)
    });
    let mut children = Vec::new();
    for (parent, session_id) in parents {
        for (target, handle) in dap.ark_sessions(&session_id) {
            let id = &handle.session_id;
            if id == &session_id
                || state().with_untracked(|s| {
                    s.debug_tabs
                        .tabs
                        .iter()
                        .any(|t| t.child_id.as_ref() == Some(id) || sid(s, t).as_ref() == Some(id))
                })
            {
                continue;
            }
            let Some(snapshot) = dap.snapshot(id) else {
                continue;
            };
            if live_snapshot(Some(&snapshot)).is_none() {
                continue;
            }
            let instance = target
                .instance_id
                .map(|n| format!(" · {n}"))
                .unwrap_or_default();
            let mut child = Tab {
                parent: Some(parent),
                child_id: Some(handle.session_id),
                title: format!(
                    "{} · {} · PID {}{instance}",
                    target.kind, target.process_name, target.pid
                ),
                ..Default::default()
            };
            append_delta(&mut child.content.logs, &[], &snapshot.console_lines);
            child.content.snapshot = Some(snapshot);
            children.push(child);
        }
    }
    if changed.is_empty() && children.is_empty() {
        return;
    }
    let mut ended = Vec::new();
    state().update(|s| {
        for (id, snapshot) in changed {
            let Some(tab) = s.debug_tabs.tab_mut(id) else {
                continue;
            };
            let content = &mut tab.content;
            if let Some(snapshot) = &snapshot {
                let previous = content
                    .snapshot
                    .as_ref()
                    .map(|p| p.console_lines.as_slice())
                    .unwrap_or_default();
                append_delta(&mut content.logs, previous, &snapshot.console_lines);
            }
            if live_snapshot(snapshot.as_ref()).is_none() {
                if let Some(snap) = &snapshot {
                    if let DebugSessionStatus::Error(error) = &snap.status {
                        content.logs.push(format!("[dap] {error}").into());
                    }
                    ended.push(snap.session_id.clone());
                }
                mark_ended(s, id);
            } else if let Some(snap) = snapshot.as_ref() {
                let prev = content.snapshot.as_ref();
                content
                    .breakpoint_runtime
                    .absorb_snapshot_changes(prev, snap);
                content.snapshot = snapshot;
            }
        }
        for child in children {
            if child
                .parent
                .and_then(|id| s.debug_tabs.tab(id))
                .and_then(|t| sid(s, t))
                .is_some()
            {
                s.debug_tabs.add(child);
            }
        }
        s.debug_tabs.trim();
    });
    cleanup(dap.clone(), ended);
}

pub(in crate::store) fn route_message(s: &mut IdeState, line: String) -> Result<(), String> {
    let Some(id) = s
        .debug_tabs
        .tabs
        .iter()
        .find(|t| {
            t.launch.as_ref().is_some_and(|target| {
                line.starts_with(&format!("[{}] [WebView] {} ", target.device, target.bundle))
            }) && (sid(s, t).is_some()
                || s.debug_tabs.selected == Some(t.id) && s.activity() == Some(Activity::Debug))
        })
        .map(|tab| tab.id)
    else {
        if s.debug_tabs.selected.is_none() && s.live_session_id().is_some() {
            s.debug_console_logs.push(line.into());
            return Ok(());
        }
        return Err(line);
    };
    if s.debug_tabs.selected == Some(id) {
        s.debug_console_logs.push(line.into());
    } else if let Some(tab) = s.debug_tabs.tab_mut(id) {
        tab.content.logs.push(line.into());
    }
    Ok(())
}
