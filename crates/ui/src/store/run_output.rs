//! One Run console per workspace. Record the device at the launch boundary:
//! the toolbar selection and the availability of hot reload can both change.
use super::*;
use open_deveco_core::{DeviceService, HiLogEntry};
use std::{
    cell::RefCell,
    collections::{BTreeMap, VecDeque},
    rc::Rc,
    sync::mpsc,
};

const MAX_LINES: usize = 10_000;
const STOP_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

pub(super) enum Event {
    Message(String, String),
    Launched(String, Option<u32>),
}

#[derive(Default)]
struct Run {
    profile: String,
    bundle: String,
    launched: BTreeMap<String, Option<u32>>,
    lines: VecDeque<SharedString>,
    events: Option<mpsc::Receiver<Event>>,
    activate: bool,
    launch_only: bool,
    stopping: bool,
    stop_serial: u64,
    stop_requested: bool,
    generation: u64,
}

impl Run {
    fn append(&mut self, message: &str) {
        for line in message.lines() {
            if self.lines.len() == MAX_LINES {
                self.lines.pop_front();
            }
            self.lines.push_back(line.to_owned().into());
        }
    }

    fn record(&mut self, event: Event) {
        match event {
            Event::Message(device, text) => {
                for line in text.lines() {
                    self.append(&format!("[{device}] {line}"));
                }
            }
            Event::Launched(device, pid) => {
                self.launched.insert(device, pid);
            }
        }
    }

    fn stopped(&mut self, device: &str, outcome: Result<bool, String>) {
        let status = match outcome {
            Err(message) => format!("{} · {message}", nsh_core::t!("health.failed")),
            Ok(sent) => {
                self.launched.remove(device);
                let action = if sent { "aa force-stop · " } else { "" };
                format!("{action}{}", nsh_core::t!("debugger.stopped"))
            }
        };
        self.append(&format!("[{device}] {} · {status}", self.bundle));
    }
}

fn model() -> Signal<Rc<RefCell<Run>>> {
    crate::projects::local()
}

fn observe<R>(read: impl FnOnce(&Run) -> R) -> R {
    model().with(|run| read(&run.borrow()))
}

fn peek<R>(read: impl FnOnce(&Run) -> R) -> R {
    model().with_untracked(|run| read(&run.borrow()))
}

// The mailbox and bounded console belong to this workspace. Only clone the
// handle and publish once per batch, after releasing the mutable borrow.
fn change<R>(write: impl FnOnce(&mut Run) -> R) -> R {
    let signal = model();
    let run = signal.get_untracked();
    let result = write(&mut run.borrow_mut());
    signal.set(run);
    result
}

pub(super) fn append_cross(lines: Vec<String>) {
    change(|run| {
        for line in lines {
            run.append(&line);
        }
    });
}

pub(crate) fn reset() {
    super::arkui_x::reset();
    change(|run| {
        *run = Run {
            generation: run.generation + 1,
            ..Default::default()
        }
    });
}

pub(super) fn rejected(s: &mut IdeState, config: &open_deveco_core::RunConfiguration, error: &str) {
    change(|run| {
        // A failed preflight must not orphan an already launched application.
        if run.launched.is_empty() {
            run.profile.clone_from(&config.name);
        }
        run.append(&format!("[{}] {error}", config.name));
    });
    if config.activate_output {
        s.open_tool(BottomTab::Run);
    }
}

pub(super) fn begin(
    name: &str,
    bundle: &str,
    ability: &str,
    activate: bool,
    launch_only: bool,
) -> mpsc::Sender<Event> {
    let (tx, rx) = mpsc::channel();
    change(|run| {
        *run = Run {
            generation: run.generation + 1,
            profile: name.into(),
            bundle: bundle.into(),
            events: Some(rx),
            activate,
            launch_only,
            ..Default::default()
        };
        run.append(&format!("{name} · {bundle}/{ability}"));
    });
    tx
}

// The deployment worker sends events before publishing its final BuildReport.
// Only the selected HiLog device and the app's own PID can feed this console.
pub(super) fn poll(messages: Vec<String>, logs: &[HiLogEntry]) {
    let source = super::hilog::source();
    let (events, pid) = peek(|run| {
        let events = run
            .events
            .as_ref()
            .map(|rx| rx.try_iter().collect::<Vec<_>>())
            .unwrap_or_default();
        let pid = source
            .as_ref()
            .and_then(|id| run.launched.get(id).copied().flatten());
        (events, pid)
    });
    if events.is_empty() && messages.is_empty() && !logs.iter().any(|l| Some(l.pid) == pid) {
        return;
    }
    let activate = change(|run| {
        let activate = !events.is_empty() && std::mem::take(&mut run.activate);
        for event in events {
            run.record(event);
        }
        for line in messages {
            if !run.bundle.is_empty() && line.split_whitespace().any(|s| s == run.bundle) {
                run.append(&line);
            }
        }
        if let Some(pid) = source.and_then(|id| run.launched.get(&id).copied().flatten()) {
            for log in logs.iter().filter(|log| log.pid == pid) {
                run.append(&log.raw);
            }
        }
        activate
    });
    if activate {
        state().update(|s| s.open_tool(BottomTab::Run));
    }
}

pub(super) fn launch_only() -> bool {
    peek(|r| r.launch_only && r.events.is_some())
}

pub(super) fn finish(message: Option<&str>) {
    let (stop, activate) = change(|run| {
        run.events = None;
        let activate = std::mem::take(&mut run.activate) && message.is_some();
        if let Some(line) = message {
            run.append(line);
        }
        (std::mem::take(&mut run.stop_requested), activate)
    });
    if activate {
        state().update(|s| s.open_tool(BottomTab::Run));
    }
    if stop {
        self::stop();
    }
}

pub(crate) fn profile() -> SharedString {
    observe(|run| run.profile.clone().into())
}

pub(crate) fn lines() -> Vec<SharedString> {
    observe(|run| run.lines.iter().cloned().collect())
}

pub(crate) fn clear() {
    change(|run| run.lines.clear());
}

pub(crate) fn stopping() -> bool {
    observe(|run| run.stopping)
}

pub(crate) fn conflicting_busy() -> bool {
    build_busy() || stopping()
}

pub(crate) fn can_stop() -> bool {
    if super::arkui_x::running() {
        return true;
    }
    if activity() == Some(Activity::Run) {
        return !cancelling();
    }
    !build_busy() && !debug_active() && observe(|r| !r.stopping && !r.launched.is_empty())
}

pub(crate) fn can_rerun() -> bool {
    if super::arkui_x::running() {
        return false;
    }
    let name = profile();
    !build_busy()
        && !stopping()
        && state().with(|s| s.profiles.items.iter().any(|c| c.name == name.as_str()))
}

pub(crate) fn rerun() {
    if !can_rerun() {
        return;
    }
    let name = profile();
    if let Some(index) = configurations::choices()
        .1
        .iter()
        .position(|v| v == name.as_str())
    {
        configurations::choose(index);
        // Persisting a selection can fail. Never run an unrelated configuration.
        if selected_module_label() == name {
            super::trigger_run();
        }
    }
}

fn stop_one(
    service: &dyn DeviceService,
    device: &str,
    bundle: &str,
    pid: Option<u32>,
) -> Result<bool, String> {
    if let Some(pid) = pid
        && service
            .resolve_pid(device, bundle)
            .map_err(|e| e.to_string())?
            != Some(pid)
    {
        // The process we started is gone. Do not kill a replacement instance.
        return Ok(false);
    }
    service
        .force_stop_bundle(device, bundle)
        .map(|_| true)
        .map_err(|e| e.to_string())
}

pub(crate) fn stop() {
    stop_with_timeout(STOP_TIMEOUT);
}

fn stop_with_timeout(timeout: std::time::Duration) {
    if super::arkui_x::running() {
        super::arkui_x::stop();
        return;
    }
    if !can_stop() {
        return;
    }
    if activity() == Some(Activity::Run) {
        change(|r| r.stop_requested = true);
        cancel_active_build();
        return;
    }
    let (generation, stop_serial, bundle, launched) = change(|r| {
        r.stopping = true;
        r.stop_serial += 1;
        (
            r.generation,
            r.stop_serial,
            r.bundle.clone(),
            r.launched.clone(),
        )
    });
    let service = app_services().device;
    let target = bundle.clone();
    let timeout_target = target.clone();
    crate::plugins::app_owner().run(|| {
        nsh_core::prelude::set_timeout(timeout, move || {
            let timed_out =
                peek(|r| r.stopping && r.generation == generation && r.stop_serial == stop_serial);
            if !timed_out {
                return;
            }
            let notice = nsh_core::t!("run_output.stop_timeout");
            change(|run| {
                run.stopping = false;
                run.stop_serial += 1;
                run.append(&format!("{timeout_target} · {notice}"));
            });
            if !build_busy() {
                set_status_custom(format!("{timeout_target} · {notice}"));
            }
        });
    });
    crate::plugins::background_task(
        move |_| {
            Ok(launched
                .into_iter()
                .map(|(id, pid)| {
                    let result = stop_one(service.as_ref(), &id, &bundle, pid);
                    (id, result)
                })
                .collect::<Vec<_>>())
        },
        move |answer| {
            if peek(|r| !r.stopping || r.generation != generation || r.stop_serial != stop_serial) {
                return;
            }
            if let Ok(results) = &answer {
                for (device, result) in results {
                    if result.is_ok() {
                        super::build::stopped(device, &target);
                    }
                }
            }
            let stopped = change(|run| {
                run.stopping = false;
                run.stop_serial += 1;
                match answer {
                    Err(error) => run.append(&error),
                    Ok(results) => {
                        for (device, result) in results {
                            run.stopped(&device, result);
                        }
                    }
                }
                run.launched.is_empty()
            });
            if !build_busy() {
                let status = if stopped {
                    nsh_core::t!("debugger.stopped")
                } else {
                    nsh_core::t!("health.failed")
                };
                set_status_custom(format!("{target} · {status}"));
            }
        },
    );
}

#[cfg(test)]
mod tests;
