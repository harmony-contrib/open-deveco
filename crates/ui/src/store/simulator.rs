//! Link state shared by the docked Simulator viewport and Simulator Profiler.
use super::*;
use crate::services::app_services;
use open_deveco_core::{
    DeviceFoldPosture, DeviceInput, DeviceKey, EmulatorCapabilities, EmulatorCommand,
    EmulatorControl, EmulatorFoldState, EmulatorInstance, EmulatorKey, EmulatorStatus,
    MonitorSample, ProfileSampleKind, ProfileTarget,
};

#[derive(Clone, Default)]
pub(crate) struct Simulator {
    /// HDC serial linked to both simulator panels.
    pub target: Option<String>,
    /// Owning local emulator instance when the target is a managed emulator.
    pub emulator: Option<String>,
    pub busy: bool,
    pub error: Option<String>,
    pub message: Option<String>,
    pub capabilities: Option<EmulatorCapabilities>,
    pub capabilities_for: Option<String>,
    pub monitor_active: bool,
    pub monitor_starting: bool,
    pub monitor_device: Option<String>,
    pub monitor_error: Option<String>,
    pub monitor_samples: Vec<MonitorSample>,
}

pub(crate) fn state() -> Signal<Simulator> {
    crate::projects::local::<Simulator>()
}

pub(crate) fn running_instances() -> Vec<EmulatorInstance> {
    super::emulator::instances()
        .into_iter()
        .filter(|d| d.status == EmulatorStatus::Running && super::emulator::serial(d).is_some())
        .collect()
}

pub(crate) fn linked_emulator() -> Option<EmulatorInstance> {
    let (target, emulator) = state().with(|s| (s.target.clone(), s.emulator.clone()));
    running_instances().into_iter().find(|d| {
        emulator.as_deref() == Some(d.id.as_str())
            || target
                .as_deref()
                .is_some_and(|target| super::emulator::serial(d).as_deref() == Some(target))
    })
}

pub(crate) fn linked_device() -> Option<String> {
    if let Some(target) = state().with(|s| s.target.clone())
        && super::devices()
            .iter()
            .any(|d| d.id == target && d.state == DeviceState::Online)
    {
        return Some(target);
    }
    if let Some(serial) = running_instances()
        .first()
        .and_then(super::emulator::serial)
    {
        return Some(serial);
    }
    super::selected_online_device()
}

/// Keep both panels attached to the newest running local emulator or the
/// selected online device, without overwriting an explicit valid choice.
pub(crate) fn sync() {
    let running = running_instances();
    let devices = super::devices();
    let selected = super::selected_online_device();
    let next = state().with_untracked(|s| {
        let valid = s.target.as_ref().is_some_and(|id| {
            devices
                .iter()
                .any(|d| &d.id == id && d.state == DeviceState::Online)
        });
        if valid {
            return (s.target.clone(), s.emulator.clone(), false);
        }
        if let Some(instance) = running.first()
            && let Some(serial) = super::emulator::serial(instance)
        {
            return (Some(serial), Some(instance.id.clone()), true);
        }
        (selected, None, true)
    });
    if state().with_untracked(|s| s.target != next.0 || s.emulator != next.1) {
        state().update(|s| {
            s.target = next.0.clone();
            s.emulator = next.1.clone();
            s.error = None;
        });
    }
}

/// Called when a local emulator transitions to Running. Links the target and
/// opens the docked Simulator viewport on the right tool window rail.
pub(crate) fn link_running(target: String) {
    let emulator = running_instances()
        .into_iter()
        .find(|d| super::emulator::serial(d).as_deref() == Some(target.as_str()))
        .map(|d| d.id);
    if state().with_untracked(|s| s.target.as_deref() != Some(target.as_str())) {
        state().update(|s| {
            s.capabilities = None;
            s.capabilities_for = None;
        });
    }
    state().update(|s| {
        s.target = Some(target);
        s.emulator = emulator;
        s.error = None;
    });
    super::dock::ensure_tool(RightPanelTab::Simulator);
    refresh_capabilities();
}

pub(crate) fn link(target: String, emulator: Option<String>) {
    if target.trim().is_empty() {
        return;
    }
    super::select_device(target.clone());
    state().update(|s| {
        if s.target.as_deref() != Some(target.as_str()) {
            s.capabilities = None;
            s.capabilities_for = None;
        }
        s.target = Some(target);
        s.emulator = emulator;
        s.error = None;
        s.message = None;
    });
    refresh_capabilities();
}

fn fail(message: impl Into<String>) {
    state().update(|s| {
        s.busy = false;
        s.error = Some(message.into());
        s.message = None;
    });
}

fn run(work: impl FnOnce() -> Result<String, String> + Send + 'static) {
    if state().with_untracked(|s| s.busy) {
        return;
    }
    state().update(|s| {
        s.busy = true;
        s.error = None;
        s.message = None;
    });
    crate::plugins::background_task(
        move |_| work(),
        move |outcome| match outcome {
            Ok(msg) => state().update(|s| {
                s.busy = false;
                s.message = (!msg.is_empty()).then_some(msg);
                s.error = None;
            }),
            Err(e) => fail(e),
        },
    );
}

pub(crate) fn refresh_capabilities() {
    let Some(instance) = linked_emulator() else {
        return;
    };
    if state()
        .with_untracked(|s| s.busy || s.capabilities_for.as_deref() == Some(instance.id.as_str()))
    {
        return;
    }
    let id = instance.id;
    let finish_id = id.clone();
    let device = app_services().device;
    state().update(|s| {
        s.busy = true;
        s.error = None;
    });
    crate::plugins::background_task(
        move |_| {
            let Some(service) = device.emulators() else {
                return Ok(None);
            };
            service
                .capabilities(&id)
                .map(Some)
                .map_err(|e| e.to_string())
        },
        move |outcome| match outcome {
            Ok(capabilities) => state().update(|s| {
                s.busy = false;
                s.capabilities = capabilities;
                s.capabilities_for = Some(finish_id.clone());
            }),
            Err(e) => fail(e),
        },
    );
}

pub(crate) fn start(instance: &str, cold: bool) {
    super::emulator::execute(EmulatorCommand::Start(instance.to_owned(), cold));
}
pub(crate) fn stop(instance: &str) {
    super::emulator::execute(EmulatorCommand::Stop(instance.to_owned()));
}
pub(crate) fn restart(instance: &str) {
    super::emulator::execute(EmulatorCommand::Restart(instance.to_owned()));
}

fn control_emulator(instance: String, command: EmulatorControl) {
    let device = app_services().device;
    let offline = nsh_core::t!("extended.offline").to_string();
    let done = nsh_core::t!("device_tools.done").to_string();
    run(move || {
        let service = device.emulators().ok_or_else(|| offline.clone())?;
        service
            .control(&instance, command)
            .map_err(|e| e.to_string())?;
        Ok(done.clone())
    });
}

fn input_device(device_id: String, input: DeviceInput) {
    let device = app_services().device;
    let tools = super::current_toolchain();
    let done = nsh_core::t!("device_tools.done").to_string();
    run(move || {
        device.configure_toolchain(&tools);
        device
            .send_device_input(&device_id, input)
            .map_err(|e| e.to_string())?;
        Ok(done.clone())
    });
}

pub(crate) fn key(key: DeviceKey) {
    if let Some(emulator) = linked_emulator() {
        let mapped = match key {
            DeviceKey::Power => Some(EmulatorKey::Power),
            DeviceKey::VolumeUp => Some(EmulatorKey::VolumeUp),
            DeviceKey::VolumeDown => Some(EmulatorKey::VolumeDown),
            DeviceKey::Home => Some(EmulatorKey::Home),
            DeviceKey::Back => Some(EmulatorKey::Back),
            DeviceKey::Recent => Some(EmulatorKey::Recent),
            _ => None,
        };
        if let Some(key) = mapped {
            control_emulator(emulator.id, EmulatorControl::PressKey(key));
        }
        return;
    }
    let Some(device_id) = linked_device() else {
        fail(nsh_core::t!("simulator.no_device").to_string());
        return;
    };
    input_device(device_id, DeviceInput::Key(key));
}

pub(crate) fn rotate() {
    if let Some(emulator) = linked_emulator() {
        control_emulator(emulator.id, EmulatorControl::Rotate { clockwise: true });
        return;
    }
    let Some(device_id) = linked_device() else {
        fail(nsh_core::t!("simulator.no_device").to_string());
        return;
    };
    input_device(device_id, DeviceInput::Key(DeviceKey::Rotate));
}

pub(crate) fn fold_emulator(fold: EmulatorFoldState) {
    let Some(emulator) = linked_emulator() else {
        fail(nsh_core::t!("simulator.no_device").to_string());
        return;
    };
    control_emulator(emulator.id, EmulatorControl::SetFoldState(fold));
}

pub(crate) fn fold_posture(posture: DeviceFoldPosture) {
    if let Some(emulator) = linked_emulator() {
        let fold = match posture {
            DeviceFoldPosture::Unfolded => EmulatorFoldState::Open,
            DeviceFoldPosture::HalfFolded => EmulatorFoldState::HalfOpen,
            DeviceFoldPosture::Folded => EmulatorFoldState::Closed,
        };
        control_emulator(emulator.id, EmulatorControl::SetFoldState(fold));
        return;
    }
    let Some(device_id) = linked_device() else {
        fail(nsh_core::t!("simulator.no_device").to_string());
        return;
    };
    let device = app_services().device;
    let tools = super::current_toolchain();
    let done = nsh_core::t!("device_tools.done").to_string();
    run(move || {
        device.configure_toolchain(&tools);
        device
            .apply_device_appearance(
                &device_id,
                open_deveco_core::DeviceAppearance {
                    fold_posture: Some(posture),
                    ..Default::default()
                },
            )
            .map_err(|e| e.to_string())?;
        Ok(done.clone())
    });
}

/// Keep the main device selection aligned with the Simulator's linked target.
pub(crate) fn ensure_selected() {
    if let Some(target) = linked_device()
        && super::selected_device_id().as_deref() != Some(target.as_str())
    {
        super::select_device(target);
    }
}

pub(crate) fn open_extended_controls() {
    if let Some(emulator) = linked_emulator() {
        super::open_device_window();
        super::emulator::action(emulator, super::emulator::Page::Controls);
    } else {
        state().update(|s| s.error = Some(nsh_core::t!("simulator.no_extended").to_string()));
    }
}

pub(crate) fn open_profiler() {
    if let Some(target) = linked_device() {
        super::select_device(target);
    }
    super::dock::ensure_tool(BottomTab::SimulatorProfiler);
}

pub(crate) fn start_monitor(bundle: String) {
    if state().with_untracked(|s| s.monitor_active || s.monitor_starting) {
        return;
    }
    let Some(device_id) = linked_device() else {
        state().update(|s| s.monitor_error = Some(nsh_core::t!("simulator.no_device").to_string()));
        return;
    };
    let bundle = bundle.trim().to_owned();
    if bundle.is_empty() {
        state().update(|s| s.monitor_error = Some(nsh_core::t!("simulator.no_bundle").to_string()));
        return;
    }
    let profiler = app_services().profiler;
    state().update(|s| {
        s.monitor_starting = true;
        s.monitor_error = None;
        s.monitor_samples.clear();
        s.monitor_device = Some(device_id.clone());
    });
    crate::plugins::background_task(
        move |_| {
            profiler
                .start_target(ProfileTarget {
                    device_id,
                    bundle_name: bundle,
                    pid: None,
                    kind: ProfileSampleKind::Realtime,
                })
                .map_err(|e| e.to_string())
        },
        move |outcome| match outcome {
            Ok(()) => {
                let samples = app_services().profiler.live_monitor();
                state().update(|s| {
                    s.monitor_starting = false;
                    s.monitor_active = true;
                    s.monitor_error = None;
                    s.monitor_samples = samples;
                });
            }
            Err(e) => state().update(|s| {
                s.monitor_starting = false;
                s.monitor_active = false;
                s.monitor_error = Some(e);
            }),
        },
    );
}

pub(crate) fn stop_monitor() {
    if !state().with_untracked(|s| s.monitor_active) {
        return;
    }
    let profiler = app_services().profiler;
    state().update(|s| {
        s.monitor_active = false;
        s.monitor_device = None;
    });
    crate::plugins::background_task(
        move |_| {
            profiler
                .stop_monitor()
                .map(|_| ())
                .map_err(|e| e.to_string())
        },
        move |outcome| {
            if let Err(e) = outcome {
                state().update(|s| s.monitor_error = Some(e));
            }
        },
    );
}

/// Read live samples from the shared Profiler service and reset linkage when
/// the simulator target changes.
pub(crate) fn poll_monitor() {
    let linked = linked_device();
    if state().with_untracked(|s| {
        s.monitor_active
            && s.monitor_device
                .as_deref()
                .zip(linked.as_deref())
                .is_some_and(|(old, new)| old != new)
    }) {
        stop_monitor();
    }
    if !state().with_untracked(|s| s.monitor_active) {
        return;
    }
    let samples = app_services().profiler.live_monitor();
    let changed = state().with_untracked(|s| s.monitor_samples != samples);
    if changed {
        state().update(|s| s.monitor_samples = samples);
    }
}
