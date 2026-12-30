//! A deployment has one shared build, but one independent console per target.
//! Never derive process ownership from the current toolbar selection.
mod process;

use super::*;
use open_deveco_core::{BuildTarget, DeviceService, HiLogEntry, RunConfiguration};
use std::{
    cell::RefCell,
    collections::VecDeque,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
};

const MAX_LINES: usize = 10_000;
const MAX_HISTORY: usize = 12;
const STOP_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

pub(super) enum Event {
    Message(String, String),
    Launched(String, Option<u32>),
}

#[derive(Clone)]
struct Origin {
    name: String,
    module: String,
    product: String,
    target: BuildTarget,
    target_name: String,
}

impl From<&RunConfiguration> for Origin {
    fn from(c: &RunConfiguration) -> Self {
        Self {
            name: c.name.clone(),
            module: c.module_name.clone(),
            product: c.product_name.clone(),
            target: c.target,
            target_name: c.target_name.clone(),
        }
    }
}

impl Origin {
    fn matches(&self, c: &RunConfiguration) -> bool {
        self.name == c.name
            && self.module == c.module_name
            && self.product == c.product_name
            && self.target == c.target
            && self.target_name == c.target_name
    }
}

#[derive(Default)]
struct Run {
    id: u64,
    origin: Option<Origin>,
    device: String,
    bundle: String,
    lines: VecDeque<SharedString>,
    revision: u64,
    pinned: bool,
    pending: bool,
    launched: bool,
    pid: Option<u32>,
    identity: Option<u64>,
    stream: Option<process::Stream>,
    stopping: Option<Arc<AtomicBool>>,
    stop_requested: bool,
    close_after_stop: bool,
}

impl Run {
    fn append(&mut self, message: &str) {
        for line in message.lines() {
            if self.lines.len() == MAX_LINES {
                self.lines.pop_front();
            }
            self.lines.push_back(line.to_owned().into());
        }
        self.revision += 1;
    }

    fn release(&mut self) {
        if let Some(cancel) = self.stopping.take() {
            cancel.store(true, Ordering::Release);
        }
        self.stream = None;
        self.launched = false;
        self.pid = None;
        self.identity = None;
        self.stop_requested = false;
    }

    fn protected(&self) -> bool {
        self.pinned || self.pending || self.launched || self.stopping.is_some()
    }

    fn label(&self) -> SharedString {
        let profile = self.origin.as_ref().map_or("", |c| c.name.as_str());
        if self.device.is_empty() {
            profile.to_owned().into()
        } else {
            format!("{profile} · {}", self.device).into()
        }
    }
}

struct Batch {
    ids: Vec<u64>,
    events: mpsc::Receiver<Event>,
    output: OutputActivation,
    launch_only: bool,
}

#[derive(Default)]
struct Sessions {
    next: u64,
    tabs: Vec<Run>,
    active: Option<u64>,
    closing: Option<u64>,
    batch: Option<Batch>,
    cross: Option<u64>,
}

impl Sessions {
    fn get(&self, id: u64) -> Option<&Run> {
        self.tabs.iter().find(|run| run.id == id)
    }
    fn get_mut(&mut self, id: u64) -> Option<&mut Run> {
        self.tabs.iter_mut().find(|run| run.id == id)
    }
    fn selected(&self) -> Option<&Run> {
        self.active.and_then(|id| self.get(id))
    }
    fn add(&mut self, mut run: Run) -> u64 {
        self.next += 1;
        run.id = self.next;
        self.tabs.push(run);
        self.next
    }
    fn trim(&mut self) {
        let mut excess = self
            .tabs
            .iter()
            .filter(|r| !r.protected())
            .count()
            .saturating_sub(MAX_HISTORY);
        self.tabs.retain(|r| {
            if excess > 0 && !r.protected() && self.active != Some(r.id) {
                excess -= 1;
                return false;
            }
            true
        });
    }
    fn remove(&mut self, id: u64) {
        let Some(index) = self.tabs.iter().position(|r| r.id == id) else {
            return;
        };
        self.tabs[index].release();
        self.tabs.remove(index);
        if self.active == Some(id) {
            self.active = self
                .tabs
                .get(index)
                .or_else(|| self.tabs.last())
                .map(|r| r.id);
        }
        if self.cross == Some(id) {
            self.cross = None;
        }
        self.closing = None;
    }

    fn record(&mut self, event: Event, service: &Arc<dyn DeviceService>) {
        let Some(batch) = &self.batch else { return };
        let device = match &event {
            Event::Message(device, _) | Event::Launched(device, _) => device,
        };
        let Some(id) = batch
            .ids
            .iter()
            .copied()
            .find(|&id| self.get(id).is_some_and(|r| &r.device == device))
        else {
            return;
        };
        match event {
            Event::Message(device, text) => {
                // Keep the original deployment summary in the primary console.
                // Process output and controls remain per target.
                let primary = batch.ids.first().copied();
                for run in &mut self.tabs {
                    if run.id == id || Some(run.id) == primary {
                        for line in text.lines() {
                            run.append(&format!("[{device}] {line}"));
                        }
                    }
                }
            }
            Event::Launched(device, pid) => {
                let Some(bundle) = self.get(id).map(|r| r.bundle.clone()) else {
                    return;
                };
                for run in &mut self.tabs {
                    if run.id != id && run.launched && run.device == device && run.bundle == bundle
                    {
                        run.release();
                        run.append(&nsh_core::t!("run_tabs.replaced"));
                    }
                }
                let Some(run) = self.get_mut(id) else { return };
                run.launched = true;
                if let Some(pid) = pid.filter(|pid| *pid != 0) {
                    run.pid = Some(pid);
                    run.identity = service.run_identity(&device, &bundle, pid);
                    if let Some(identity) = run.identity
                        && service.supports_run_log()
                    {
                        run.stream = Some(process::Stream::open(
                            service.clone(),
                            device,
                            bundle,
                            pid,
                            identity,
                        ));
                    }
                }
            }
        }
    }
}

fn model() -> Signal<Rc<RefCell<Sessions>>> {
    crate::projects::local()
}

fn observe<R>(read: impl FnOnce(&Sessions) -> R) -> R {
    model().with(|sessions| read(&sessions.borrow()))
}

fn peek<R>(read: impl FnOnce(&Sessions) -> R) -> R {
    model().with_untracked(|sessions| read(&sessions.borrow()))
}

fn change<R>(write: impl FnOnce(&mut Sessions) -> R) -> R {
    let signal = model();
    let sessions = signal.get_untracked();
    let result = write(&mut sessions.borrow_mut());
    signal.set(sessions);
    result
}

pub(super) fn append_cross(lines: Vec<String>) {
    let running = super::arkui_x::running();
    change(|s| {
        let Some(id) = s.cross else { return };
        let Some(run) = s.get_mut(id) else { return };
        for line in lines {
            run.append(&line);
        }
        if !running {
            let close = run.close_after_stop;
            run.release();
            s.cross = None;
            if close {
                s.remove(id);
            }
        }
    });
}

pub(crate) fn reset() {
    super::arkui_x::reset();
    change(|s| {
        for run in &mut s.tabs {
            run.release();
        }
        *s = Sessions {
            next: s.next,
            ..Default::default()
        };
    });
}

pub(super) fn rejected(s: &mut IdeState, config: &RunConfiguration, error: &str) {
    change(|sessions| {
        let mut run = Run {
            origin: Some(config.into()),
            device: s.selected_device_id.clone().unwrap_or_default(),
            ..Default::default()
        };
        run.append(&format!("[{}] {error}", config.name));
        sessions.active = Some(sessions.add(run));
        sessions.closing = None;
        sessions.trim();
    });
    s.reveal_output(BottomTab::Run, OutputActivation::from_config(config));
}

pub(super) fn begin(
    config: &RunConfiguration,
    name: &str,
    bundle: &str,
    ability: &str,
    activation: OutputActivation,
    launch_only: bool,
) -> mpsc::Sender<Event> {
    let (tx, rx) = mpsc::channel();
    let origin = Origin::from(config);
    let cross = matches!(origin.target, BuildTarget::ArkUiX(_));
    let targets = if cross {
        vec![ability.to_owned()]
    } else {
        run_targets()
    };
    change(|s| {
        let ids = targets
            .into_iter()
            .map(|device| {
                let mut run = Run {
                    origin: Some(origin.clone()),
                    device,
                    bundle: bundle.into(),
                    pending: true,
                    ..Default::default()
                };
                run.append(&format!("{name} · {bundle}/{ability}"));
                s.add(run)
            })
            .collect::<Vec<_>>();
        s.active = ids.first().copied();
        s.closing = None;
        if cross {
            s.cross = s.active;
        }
        s.batch = Some(Batch {
            ids,
            events: rx,
            output: activation,
            launch_only,
        });
    });
    tx
}

pub(super) fn poll(messages: Vec<String>, logs: &[HiLogEntry]) {
    let source = super::hilog::source();
    let (events, incoming, shared) = peek(|s| {
        let events = s
            .batch
            .as_ref()
            .map(|batch| batch.events.try_iter().collect::<Vec<_>>())
            .unwrap_or_default();
        let incoming = s
            .tabs
            .iter()
            .filter_map(|run| {
                let updates = run.stream.as_ref()?.drain();
                (!updates.is_empty()).then_some((run.id, updates))
            })
            .collect::<Vec<_>>();
        let shared = !logs.is_empty()
            && s.tabs.iter().any(|r| {
                r.launched
                    && source.as_ref() == Some(&r.device)
                    && r.stream.is_none()
                    && r.pid.is_some()
            });
        (events, incoming, shared)
    });
    if events.is_empty() && messages.is_empty() && incoming.is_empty() && !shared {
        return;
    }
    let service = app_services().device;
    let activation = change(|s| {
        let activation = if events.is_empty() {
            OutputActivation::Hidden
        } else {
            s.batch.as_mut().map_or(OutputActivation::Hidden, |batch| {
                std::mem::take(&mut batch.output)
            })
        };
        for event in events {
            s.record(event, &service);
        }
        for (id, updates) in incoming {
            if let Some(run) = s.get_mut(id).filter(|r| r.stream.is_some()) {
                process::receive(run, updates);
            }
        }
        for line in messages {
            let mut matches = s.tabs.iter().filter(|r| {
                r.launched
                    && line.split_whitespace().any(|word| word == r.bundle)
                    && (!line.contains("] [WebView] ")
                        || line.starts_with(&format!("[{}] ", r.device)))
            });
            if let Some(id) = matches.next().map(|r| r.id)
                && matches.next().is_none()
                && let Some(run) = s.get_mut(id)
            {
                run.append(&line);
            }
        }
        for run in &mut s.tabs {
            if run.launched
                && source.as_ref() == Some(&run.device)
                && let Some(pid) = run.pid
                && run.stream.is_none()
                && run.identity.is_some()
            {
                for log in logs.iter().filter(|l| l.pid == pid) {
                    run.append(&log.raw);
                }
            }
        }
        s.trim();
        activation
    });
    if activation.show() {
        state().update(|s| s.reveal_output(BottomTab::Run, activation));
    }
}

pub(super) fn launch_only() -> bool {
    peek(|s| s.batch.as_ref().is_some_and(|b| b.launch_only))
}

pub(super) fn finish(message: Option<&str>) {
    let service = app_services().device;
    let (stop, activation) = change(|s| {
        let mut stop = Vec::new();
        let Some(batch) = s.batch.as_ref() else {
            return (stop, OutputActivation::Hidden);
        };
        for event in batch.events.try_iter().collect::<Vec<_>>() {
            s.record(event, &service);
        }
        let Some(batch) = s.batch.take() else {
            return (stop, OutputActivation::Hidden);
        };
        for (index, id) in batch.ids.into_iter().enumerate() {
            let cross = s.cross == Some(id);
            let Some(run) = s.get_mut(id) else { continue };
            run.pending = false;
            if index == 0
                && let Some(line) = message
            {
                run.append(line);
            }
            if run.launched && run.identity.is_none() {
                run.append(&nsh_core::t!("run_tabs.no_identity"));
                run.release();
            }
            if std::mem::take(&mut run.stop_requested) && run.identity.is_some() {
                stop.push(id);
            }
            if !cross && !run.launched {
                run.close_after_stop = false;
            }
        }
        s.trim();
        let activation = if message.is_some() {
            batch.output
        } else {
            OutputActivation::Hidden
        };
        (stop, activation)
    });
    if activation.show() {
        state().update(|s| s.reveal_output(BottomTab::Run, activation));
    }
    for id in stop {
        process::stop(id, STOP_TIMEOUT);
    }
}

pub(crate) fn tabs() -> Vec<u64> {
    observe(|s| s.tabs.iter().map(|r| r.id).collect())
}
pub(crate) fn selected() -> Option<u64> {
    observe(|s| s.active)
}
pub(crate) fn label(id: u64) -> SharedString {
    observe(|s| s.get(id).map(Run::label).unwrap_or_default())
}
pub(crate) fn live(id: u64) -> bool {
    observe(|s| {
        s.get(id).is_some_and(|r| r.pending || r.launched)
            || (s.cross == Some(id) && super::arkui_x::running())
    })
}
pub(crate) fn pinned(id: u64) -> bool {
    observe(|s| s.get(id).is_some_and(|r| r.pinned))
}
pub(crate) fn needs_confirmation(id: u64) -> bool {
    observe(|s| {
        s.get(id)
            .is_some_and(|r| r.pending || r.launched || r.stopping.is_some())
            || (s.cross == Some(id) && super::arkui_x::running())
    })
}

enum ClosePlan {
    None,
    Remove,
    Stop,
    StopCross,
}

/// Close one tab after the user confirmed stopping a running session.
pub(crate) fn close_now(id: u64) {
    let plan = change(|s| {
        let Some(run) = s.get(id) else {
            return ClosePlan::None;
        };
        if run.pinned {
            return ClosePlan::None;
        }
        if run.stopping.is_some() {
            if let Some(run) = s.get_mut(id) {
                run.close_after_stop = true;
            }
            return ClosePlan::None;
        }
        if run.pending {
            return ClosePlan::Remove;
        }
        if run.launched && run.identity.is_some() {
            if let Some(run) = s.get_mut(id) {
                run.close_after_stop = true;
            }
            return ClosePlan::Stop;
        }
        if s.cross == Some(id) && super::arkui_x::running() {
            if let Some(run) = s.get_mut(id) {
                run.close_after_stop = true;
            }
            return ClosePlan::StopCross;
        }
        ClosePlan::Remove
    });
    match plan {
        ClosePlan::None => {}
        ClosePlan::Remove => {
            change(|s| s.remove(id));
        }
        ClosePlan::Stop => process::stop(id, STOP_TIMEOUT),
        ClosePlan::StopCross => super::arkui_x::stop(),
    }
}
pub(crate) fn select(id: u64) {
    change(|s| {
        if s.get(id).is_some() {
            s.active = Some(id);
            s.closing = None;
        }
    });
}
pub(crate) fn toggle_pin(id: u64) {
    change(|s| {
        if let Some(run) = s.get_mut(id) {
            run.pinned = !run.pinned;
            s.closing = None;
        }
    });
}
pub(crate) fn ask_close(id: u64) {
    let cross = super::arkui_x::running();
    change(|s| {
        let Some(run) = s.get(id) else { return };
        if run.pinned || run.stopping.is_some() || run.stop_requested {
            return;
        }
        if run.pending || run.launched || (s.cross == Some(id) && cross) {
            s.active = Some(id);
            s.closing = Some(id);
        } else {
            s.remove(id);
        }
    });
}
pub(crate) fn confirming(id: u64) -> bool {
    observe(|s| s.closing == Some(id))
}
pub(crate) fn cancel_close() {
    change(|s| s.closing = None);
}
pub(crate) fn can_detach(id: u64) -> bool {
    observe(|s| {
        s.closing == Some(id)
            && s.cross != Some(id)
            && s.get(id)
                .is_some_and(|r| !r.pending && !r.pinned && r.stopping.is_none())
    })
}
pub(crate) fn detach(id: u64) {
    if can_detach(id) {
        change(|s| s.remove(id));
    }
}
pub(crate) fn stop_and_close(id: u64) {
    if confirming(id) && selected() == Some(id) && can_stop() {
        change(|s| {
            s.closing = None;
            if let Some(run) = s.get_mut(id) {
                run.close_after_stop = true;
            }
        });
        stop();
    }
}

pub(crate) fn revision(id: u64) -> u64 {
    observe(|s| s.get(id).map_or(0, |r| r.revision))
}
pub(crate) fn lines(id: u64) -> Vec<SharedString> {
    peek(|s| {
        s.get(id)
            .map(|r| r.lines.iter().cloned().collect())
            .unwrap_or_default()
    })
}
pub(crate) fn clear() {
    change(|s| {
        if let Some(run) = s.active.and_then(|id| s.get_mut(id)) {
            run.lines.clear();
            run.revision += 1;
        }
    });
}
pub(crate) fn stopping() -> bool {
    observe(|s| s.tabs.iter().any(|r| r.stopping.is_some()))
}
pub(crate) fn conflicting_busy() -> bool {
    build_busy() || stopping()
}

pub(crate) fn can_stop() -> bool {
    observe(|s| {
        let Some(run) = s.selected() else {
            return false;
        };
        if run.stopping.is_some() || run.stop_requested {
            return false;
        }
        if run.pending {
            return activity() == Some(Activity::Run) && !cancelling();
        }
        if s.cross == Some(run.id) {
            return super::arkui_x::running();
        }
        run.identity.is_some() && !debug_active()
    })
}

pub(crate) fn can_rerun() -> bool {
    if super::arkui_x::running() || conflicting_busy() {
        return false;
    }
    observe(|s| {
        let Some(run) = s.selected() else {
            return false;
        };
        let Some(origin) = &run.origin else {
            return false;
        };
        let valid = state().with(|state| {
            state.profiles.items.iter().any(|c| origin.matches(c))
                && (matches!(origin.target, BuildTarget::ArkUiX(_))
                    || state
                        .devices
                        .iter()
                        .any(|d| d.id == run.device && d.state == DeviceState::Online))
        });
        valid
            && (!matches!(origin.target, BuildTarget::ArkUiX(_))
                || super::arkui_x::choices().iter().any(|d| d.id == run.device))
    })
}

pub(crate) fn rerun() {
    if !can_rerun() {
        return;
    }
    let Some((origin, device, bundle)) = peek(|s| {
        let run = s.selected()?;
        Some((run.origin.clone()?, run.device.clone(), run.bundle.clone()))
    }) else {
        return;
    };
    let Some(index) =
        state().with_untracked(|s| s.profiles.items.iter().position(|c| origin.matches(c)))
    else {
        return;
    };
    configurations::choose(index);
    // Persisting a selection can fail. Never run an unrelated configuration.
    if !state().with_untracked(|s| origin.matches(configurations::active(s))) {
        return;
    }
    if matches!(origin.target, BuildTarget::ArkUiX(_)) {
        super::arkui_x::select(&device);
        if super::arkui_x::selected().as_ref() != Some(&device) {
            return;
        }
    } else {
        if !bundle.is_empty() && state().with_untracked(configurations::active_bundle) != bundle {
            set_status_custom(nsh_core::t!("run_tabs.changed_target"));
            return;
        }
        select_device(device);
    }
    super::trigger_run();
}

pub(crate) fn stop() {
    stop_with_timeout(STOP_TIMEOUT);
}

fn stop_with_timeout(timeout: std::time::Duration) {
    if !can_stop() {
        return;
    }
    let Some(id) = selected() else { return };
    let (pending, single, cross) = peek(|s| {
        (
            s.get(id).is_some_and(|r| r.pending),
            s.batch.as_ref().is_some_and(|batch| batch.ids.len() == 1),
            s.cross == Some(id),
        )
    });
    if pending {
        change(|s| {
            if let Some(run) = s.get_mut(id) {
                run.stop_requested = true;
            }
        });
        // Never cancel the shared build or peer launches for a multi-device run.
        if single {
            cancel_active_build();
        }
    } else if cross {
        super::arkui_x::stop();
    } else {
        process::stop(id, timeout);
    }
}

#[cfg(test)]
mod tests;
