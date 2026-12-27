//! Docked Simulator viewport: links the mirrored frame, local emulator
//! lifecycle and physical key bar with the bottom Simulator Profiler.
use super::screen;
use super::*;
use crate::controls::{icon_button, popup_menu};
use open_deveco_core::{DeviceFoldPosture, DeviceKey, EmulatorFoldState, EmulatorStatus};
use std::time::Duration;

fn linked_label() -> SharedString {
    if let Some(instance) = store::simulator::linked_emulator() {
        if let Some(serial) = store::emulator::serial(&instance) {
            return format!("{} · {serial}", instance.spec.name).into();
        }
        return instance.spec.name.into();
    }
    if let Some(target) = store::simulator::linked_device() {
        let devices = store::devices();
        return devices
            .iter()
            .find(|d| d.id == target)
            .map(|d| store::device_label(&d.name, &d.id))
            .unwrap_or_else(|| target.into());
    }
    tr("simulator.no_device")()
}

fn header() -> impl IntoElement {
    let tab = store::RightPanelTab::Simulator;
    crate::panels::on_header_double_click(
        view()
            .w_full()
            .h(move || px(crate::theme::display::dock_header_height()))
            .flex_shrink_0()
            .bg(|| theme().sidebar)
            .px_2()
            .flex_row()
            .items_center()
            .border_b_1()
            .border_color(|| theme().border),
    )
    .child(crate::controls::tool_title(tab.icon(), tr(tab.i18n_key())).flex_1())
    .child(
        icon_button(
            Lucide::Gauge,
            tr("simulator.open_profiler"),
            || false,
            store::simulator::open_profiler,
        )
        .test_id("simulator.open-profiler"),
    )
    .child(
        icon_button(
            Lucide::Minus,
            tr("explorer.hide_right_panel"),
            || false,
            store::toggle_right_panel,
        )
        .test_id("simulator.close"),
    )
}

fn target_row() -> impl IntoElement {
    let devices = computed(store::devices);
    let running = computed(store::simulator::running_instances);
    let label = computed(linked_label);
    let menu = view()
        .test_id("simulator.target")
        .flex_1()
        .min_w(px(0.))
        .child(config_menu(
            Lucide::Smartphone,
            move || label.get(),
            || px(250.),
            vec![
                dynamic(move || {
                    let mut items: Vec<AnyElement> = Vec::new();
                    for instance in running.get() {
                        let Some(serial) = store::emulator::serial(&instance) else {
                            continue;
                        };
                        let id = instance.id.clone();
                        let target = serial.clone();
                        items.push(
                            menu_action(format!("{} · {serial}", instance.spec.name), move || {
                                store::simulator::link(target.clone(), Some(id.clone()))
                            })
                            .into_element(),
                        );
                    }
                    for device in devices
                        .get()
                        .into_iter()
                        .filter(|d| d.state == DeviceState::Online)
                    {
                        let id = device.id.clone();
                        items.push(
                            menu_action(store::device_label(&device.name, &device.id), move || {
                                store::simulator::link(id.clone(), None)
                            })
                            .into_element(),
                        );
                    }
                    if items.is_empty() {
                        items.push(
                            menu_action(tr("simulator.no_device"), || {})
                                .disabled(true)
                                .into_element(),
                        );
                    }
                    items
                })
                .into_element(),
            ],
        ));
    view()
        .w_full()
        .flex_row()
        .items_center()
        .gap_1()
        .child(menu)
        .child(
            secondary_button(
                tr("simulator.open_profiler"),
                store::simulator::open_profiler,
            )
            .test_id("simulator.open-profiler-button"),
        )
}

fn status_key(status: EmulatorStatus) -> &'static str {
    match status {
        EmulatorStatus::Stopped => "emulator.stopped",
        EmulatorStatus::Starting => "emulator.starting",
        EmulatorStatus::Running => "emulator.running",
        EmulatorStatus::Stopping => "emulator.stopping",
        EmulatorStatus::Error => "emulator.error",
    }
}

fn lifecycle() -> impl IntoElement {
    dynamic(|| {
        let instances = store::emulator::instances();
        let Some(instance) =
            store::simulator::linked_emulator().or_else(|| instances.first().cloned())
        else {
            return view()
                .test_id("simulator.lifecycle")
                .w_full()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    text(tr("simulator.no_emulators"))
                        .flex_1()
                        .text_size(px(11.5))
                        .text_color(|| theme().muted_foreground),
                )
                .child(
                    secondary_button(tr("simulator.open_manager"), || {
                        store::open_device_window();
                        crate::windows::device::open_local_manager();
                    })
                    .test_id("simulator.open-manager"),
                )
                .into_element();
        };
        let id = instance.id.clone();
        let serial = store::emulator::serial(&instance);
        let linked = serial
            .as_deref()
            .is_some_and(|serial| store::simulator::linked_device().as_deref() == Some(serial));
        let startable = matches!(
            instance.status,
            EmulatorStatus::Stopped | EmulatorStatus::Error
        );
        let stoppable = matches!(
            instance.status,
            EmulatorStatus::Running | EmulatorStatus::Starting
        );
        let restartable = instance.status == EmulatorStatus::Running;
        let start_id = id.clone();
        let stop_id = id.clone();
        let restart_id = id.clone();
        let link_id = id.clone();
        let has_serial = serial.is_some();
        let link_serial = serial.clone();
        view()
            .test_id("simulator.lifecycle")
            .w_full()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap_1()
            .child(
                text(format!(
                    "{} · {}",
                    instance.spec.name,
                    tr(status_key(instance.status))()
                ))
                .test_id("simulator.lifecycle-status")
                .flex_1()
                .min_w(px(0.))
                .truncate()
                .text_size(px(11.5))
                .text_color(|| theme().foreground),
            )
            .child(
                primary_button(tr("emulator.start"), move || {
                    store::simulator::start(&start_id, false)
                })
                .test_id("simulator.lifecycle-start")
                .disabled(move || !startable),
            )
            .child(
                secondary_button(tr("emulator.stop"), move || {
                    store::simulator::stop(&stop_id)
                })
                .test_id("simulator.lifecycle-stop")
                .disabled(move || !stoppable),
            )
            .child(
                secondary_button(tr("emulator.restart"), move || {
                    store::simulator::restart(&restart_id)
                })
                .test_id("simulator.lifecycle-restart")
                .disabled(move || !restartable),
            )
            .child(when(move || !linked && has_serial, {
                let serial = link_serial;
                move || {
                    let serial = serial.clone();
                    let link_id = link_id.clone();
                    secondary_button(tr("simulator.link"), move || {
                        if let Some(serial) = serial.clone() {
                            store::simulator::link(serial, Some(link_id.clone()));
                        }
                    })
                    .test_id("simulator.link")
                }
            }))
            .into_element()
    })
}

fn side_button(
    icon: Lucide,
    key: &'static str,
    test_id: &'static str,
    disabled: impl Fn() -> bool + Copy + 'static,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    icon_button(icon, tr(key), || false, on_press)
        .test_id(test_id)
        .tooltip(hint_tooltip(tr(key)))
        .disabled(disabled)
}

fn fold_menu() -> impl IntoElement {
    dynamic(fold_menu_inner)
}

fn fold_menu_inner() -> impl IntoElement {
    let emulator = store::simulator::linked_emulator();
    let caps = store::simulator::state().with(|s| {
        if let Some(instance) = &emulator
            && s.capabilities_for.as_deref() == Some(instance.id.as_str())
        {
            s.capabilities.clone()
        } else {
            None
        }
    });
    let items: Vec<AnyElement> = if emulator.is_some() {
        match caps.map(|c| c.folds) {
            Some(folds) if !folds.is_empty() => folds
                .into_iter()
                .map(|fold| {
                    let key = match fold {
                        EmulatorFoldState::Open => "extended.opened",
                        EmulatorFoldState::HalfOpen => "extended.half",
                        EmulatorFoldState::Closed => "extended.closed",
                        EmulatorFoldState::Portrait => "extended.portrait",
                        EmulatorFoldState::Single => "extended.single",
                        EmulatorFoldState::Double => "extended.double",
                        EmulatorFoldState::Triple => "extended.triple",
                    };
                    menu_action(tr(key), move || store::simulator::fold_emulator(fold))
                        .into_element()
                })
                .collect(),
            _ => vec![
                menu_action(tr("simulator.fold_unavailable"), || {})
                    .disabled(true)
                    .into_element(),
            ],
        }
    } else if store::simulator::linked_device().is_some() {
        [
            (DeviceFoldPosture::Unfolded, "extended.opened"),
            (DeviceFoldPosture::HalfFolded, "extended.half"),
            (DeviceFoldPosture::Folded, "extended.closed"),
        ]
        .into_iter()
        .map(|(posture, key)| {
            menu_action(tr(key), move || store::simulator::fold_posture(posture)).into_element()
        })
        .collect()
    } else {
        vec![
            menu_action(tr("simulator.fold_unavailable"), || {})
                .disabled(true)
                .into_element(),
        ]
    };
    let disabled = || {
        store::simulator::state().with(|s| s.busy) || store::simulator::linked_device().is_none()
    };
    let mut menu = popup_menu().trigger(
        view()
            .disabled(disabled)
            .disabled_style(|s| s.opacity(0.45))
            .accessible(true)
            .label(tr("simulator.fold"))
            .focusable(true)
            .cursor_pointer()
            .test_id("simulator.fold")
            .w(px(30.))
            .h(px(26.))
            .flex_row()
            .items_center()
            .justify_center()
            .rounded(move || theme().radius)
            .hover(|s| s.bg(|| theme().accent))
            .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
            .tooltip(hint_tooltip(tr("simulator.fold")))
            .child(crate::controls::lucide_icon(
                Lucide::RectangleHorizontal,
                15.,
                || color(theme().muted_foreground),
            )),
    );
    for item in items {
        menu = menu.child(item);
    }
    view().test_id("simulator.fold-menu").child(menu)
}

fn key_bar() -> impl IntoElement {
    let disabled = || {
        store::simulator::state().with(|s| s.busy) || store::simulator::linked_device().is_none()
    };
    view()
        .test_id("simulator.keys")
        .w(px(38.))
        .flex_shrink_0()
        .h_full()
        .py_2()
        .flex_col()
        .items_center()
        .gap_1p5()
        .bg(|| theme().sidebar)
        .border_r_1()
        .border_color(|| theme().border)
        .child(side_button(
            Lucide::Power,
            "device_tools.power",
            "simulator.power",
            disabled,
            || store::simulator::key(DeviceKey::Power),
        ))
        .child(side_button(
            Lucide::Volume2,
            "device_tools.volume_up",
            "simulator.volume-up",
            disabled,
            || store::simulator::key(DeviceKey::VolumeUp),
        ))
        .child(side_button(
            Lucide::Volume1,
            "device_tools.volume_down",
            "simulator.volume-down",
            disabled,
            || store::simulator::key(DeviceKey::VolumeDown),
        ))
        .child(side_button(
            Lucide::RotateCw,
            "device_tools.rotate",
            "simulator.rotate",
            disabled,
            store::simulator::rotate,
        ))
        .child(side_button(
            Lucide::Camera,
            "device_tools.take_screenshot",
            "simulator.screenshot",
            disabled,
            screen::screenshot,
        ))
        .child(fold_menu())
        .child(side_button(
            Lucide::SlidersHorizontal,
            "extended.title",
            "simulator.extended",
            || {
                store::simulator::state().with(|s| s.busy)
                    || store::simulator::linked_emulator().is_none()
            },
            store::simulator::open_extended_controls,
        ))
}

pub(super) fn panel() -> impl IntoElement {
    screen::mount_sessions();
    let _poll = set_interval(Duration::from_millis(33), screen::poll);
    let _live = set_interval(Duration::from_millis(300), screen::ensure_live);
    let _emulator = set_interval(Duration::from_millis(400), || {
        store::emulator::poll();
        store::simulator::sync();
        store::simulator::ensure_selected();
        store::simulator::refresh_capabilities();
    });
    effect(|| {
        let _ = store::simulator::linked_device();
        untracked(|| {
            store::simulator::sync();
            store::simulator::ensure_selected();
            store::simulator::refresh_capabilities();
        });
    });
    view()
        .test_id("simulator.panel")
        .size_full()
        .min_w(px(0.))
        .min_h(px(0.))
        .flex_col()
        .bg(|| theme().card)
        .child(header())
        .child(
            view()
                .w_full()
                .flex_col()
                .gap_2()
                .p_2()
                .child(target_row())
                .child(lifecycle())
                .child(when(
                    || store::simulator::state().with(|s| s.error.is_some()),
                    || {
                        text(|| {
                            store::simulator::state()
                                .with(|s| s.error.clone())
                                .unwrap_or_default()
                        })
                        .test_id("simulator.error")
                        .w_full()
                        .text_size(px(11.5))
                        .text_color(|| theme().destructive)
                    },
                ))
                .child(when(
                    || store::simulator::state().with(|s| s.message.is_some()),
                    || {
                        text(|| {
                            store::simulator::state()
                                .with(|s| s.message.clone())
                                .unwrap_or_default()
                        })
                        .test_id("simulator.status")
                        .w_full()
                        .text_size(px(11.))
                        .text_color(|| theme().muted_foreground)
                    },
                )),
        )
        .child(
            view()
                .w_full()
                .flex_1()
                .min_h(px(0.))
                .flex_row()
                .overflow_hidden()
                .child(key_bar())
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.))
                        .h_full()
                        .min_h(px(0.))
                        .flex_col()
                        .child(screen::canvas()),
                ),
        )
        .child(screen::screenshot_modal())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::{app_services, set_app_services};
    use nsh_engine::{EngineConfig, Points, Size};
    use nsh_testing::Headless;
    use open_deveco_core::{
        AppServices, CoreResult, DeviceInfo, DeviceScreen, DeviceService, DeviceState,
        EmulatorBackend, EmulatorCapabilities, EmulatorCommand, EmulatorControl, EmulatorFoldState,
        EmulatorInstance, EmulatorInventory, EmulatorKey, EmulatorService, EmulatorSpec,
        EmulatorStatus, MonitorSample, ProfileReport, ProfileSampleKind, ProfileTarget,
        ProfilerService,
    };
    use std::sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    };

    static MOCK: OnceLock<Arc<MockDevice>> = OnceLock::new();

    struct MockDevice {
        capabilities: EmulatorCapabilities,
        controls: Mutex<Vec<EmulatorControl>>,
        commands: Mutex<Vec<EmulatorCommand>>,
        started: Mutex<Vec<ProfileTarget>>,
        stopped: AtomicBool,
        samples: Vec<MonitorSample>,
    }

    impl MockDevice {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                capabilities: EmulatorCapabilities {
                    keys: vec![
                        EmulatorKey::Power,
                        EmulatorKey::VolumeUp,
                        EmulatorKey::VolumeDown,
                    ],
                    rotation: true,
                    folds: vec![EmulatorFoldState::Open, EmulatorFoldState::Closed],
                    ..Default::default()
                },
                controls: Mutex::new(Vec::new()),
                commands: Mutex::new(Vec::new()),
                started: Mutex::new(Vec::new()),
                stopped: AtomicBool::new(false),
                samples: vec![
                    MonitorSample {
                        time_ms: 0.,
                        cpu_percent: Some(11.),
                        pss_mib: Some(120.),
                        fps: Some(60.),
                        device_mw: Some(420.),
                        ..Default::default()
                    },
                    MonitorSample {
                        time_ms: 1000.,
                        cpu_percent: Some(22.),
                        pss_mib: Some(128.),
                        fps: Some(59.),
                        device_mw: Some(460.),
                        ..Default::default()
                    },
                ],
            })
        }
        fn inventory(&self) -> EmulatorInventory {
            app_services()
                .device
                .emulators()
                .map(|service| service.inventory())
                .unwrap_or_default()
        }
    }

    impl DeviceService for MockDevice {
        fn name(&self) -> &'static str {
            "simulator-ui-device"
        }
        fn list_devices(&self) -> CoreResult<Vec<DeviceInfo>> {
            Ok(vec![DeviceInfo {
                id: "127.0.0.1:10001".into(),
                name: "Local".into(),
                is_emulator: true,
                state: DeviceState::Online,
            }])
        }
        fn install_package(&self, _: &str, _: &std::path::Path) -> CoreResult<()> {
            Ok(())
        }
        fn emulators(&self) -> Option<&dyn EmulatorService> {
            Some(self)
        }
        fn foreground_bundle(&self, _: &str) -> CoreResult<String> {
            Ok("org.demo".into())
        }
        fn resolve_pid(&self, _: &str, _: &str) -> CoreResult<Option<u32>> {
            Ok(Some(7))
        }
        fn mirror_device_screen(
            &self,
            _: &str,
            _: Option<&std::path::Path>,
            _: &mut dyn FnMut(DeviceScreen) -> bool,
        ) -> CoreResult<()> {
            Ok(())
        }
        fn take_screenshot(&self, _: &str) -> CoreResult<DeviceScreen> {
            Ok(DeviceScreen {
                png: Vec::new(),
                width: 72,
                height: 128,
            })
        }
        fn send_device_input(&self, _: &str, _: open_deveco_core::DeviceInput) -> CoreResult<()> {
            Ok(())
        }
    }

    impl EmulatorService for MockDevice {
        fn capabilities(&self, _: &str) -> CoreResult<EmulatorCapabilities> {
            Ok(self.capabilities.clone())
        }
        fn control(&self, _: &str, command: EmulatorControl) -> CoreResult<()> {
            self.controls.lock().unwrap().push(command);
            Ok(())
        }
        fn inventory(&self) -> EmulatorInventory {
            EmulatorInventory {
                instances: vec![EmulatorInstance {
                    id: "emu1".into(),
                    spec: EmulatorSpec {
                        name: "Test Phone".into(),
                        provider: EmulatorBackend::OhosQemu,
                        version: "1".into(),
                        api_version: None,
                        arch: "arm64".into(),
                        kind: "phone".into(),
                        cpu: 2,
                        memory_mb: 2048,
                        storage_gb: 4,
                        width: 720,
                        height: 1280,
                        image: "fixture".into(),
                        host_audio: false,
                    },
                    status: EmulatorStatus::Running,
                    hdc_port: Some(10001),
                    pid: Some(123),
                    detail: "127.0.0.1:10001".into(),
                }],
                ..Default::default()
            }
        }
        fn execute(&self, command: EmulatorCommand) -> CoreResult<()> {
            self.commands.lock().unwrap().push(command);
            Ok(())
        }
        fn cancel_download(&self) {}
        fn startup_log(&self, _: &str) -> CoreResult<String> {
            Ok(String::new())
        }
        fn shutdown(&self) {}
    }

    impl ProfilerService for MockDevice {
        fn name(&self) -> &'static str {
            "simulator-ui-profiler"
        }
        fn start_capture(&self, _: &str, _: ProfileSampleKind) -> CoreResult<()> {
            Ok(())
        }
        fn stop_capture(&self, _: &str) -> CoreResult<()> {
            Ok(())
        }
        fn start_target(&self, target: ProfileTarget) -> CoreResult<()> {
            self.started.lock().unwrap().push(target);
            Ok(())
        }
        fn live_monitor(&self) -> Vec<MonitorSample> {
            self.samples.clone()
        }
        fn stop_monitor(&self) -> CoreResult<ProfileReport> {
            self.stopped.store(true, Ordering::Release);
            Ok(ProfileReport::default())
        }
    }

    struct Restore(AppServices);
    impl Drop for Restore {
        fn drop(&mut self) {
            set_app_services(self.0.clone());
        }
    }

    #[component]
    fn Harness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        let inventory = MOCK.get().map(|mock| mock.inventory()).unwrap_or_default();
        store::emulator::state().update(|s| s.inventory = inventory);
        store::discover_devices(app_services().device.clone(), false);
        let tick = signal(0u32);
        let _poll = set_interval(Duration::from_millis(60), move || {
            store::emulator::poll();
            store::simulator::sync();
            store::simulator::poll_monitor();
            tick.update(|value| *value = value.wrapping_add(1));
        });
        view()
            .size_full()
            .flex_col()
            .child(text(|| {
                format!("linked={:?}", store::simulator::linked_device())
            }))
            .child(text(|| {
                format!(
                    "caps={}",
                    store::simulator::state().with(|s| s.capabilities.is_some())
                )
            }))
            .child(text(move || {
                let _ = tick.get();
                format!(
                    "controls={}",
                    MOCK.get()
                        .map(|mock| mock.controls.lock().unwrap().len())
                        .unwrap_or(0)
                )
            }))
            .child(text(move || {
                let _ = tick.get();
                format!(
                    "commands={}",
                    MOCK.get()
                        .map(|mock| mock.commands.lock().unwrap().len())
                        .unwrap_or(0)
                )
            }))
            .child(text(move || {
                let _ = tick.get();
                format!(
                    "started={:?}",
                    MOCK.get().and_then(|mock| {
                        mock.started
                            .lock()
                            .unwrap()
                            .last()
                            .map(|t| (t.device_id.clone(), t.bundle_name.clone()))
                    })
                )
            }))
            .child(text(move || {
                let _ = tick.get();
                format!(
                    "stopped={}",
                    MOCK.get()
                        .is_some_and(|mock| mock.stopped.load(Ordering::Acquire))
                )
            }))
            .child(
                view()
                    .w_full()
                    .flex_1()
                    .min_h(px(0.))
                    .flex_row()
                    .child(view().w(px(520.)).h_full().child(super::panel())),
            )
            .child(when(
                || store::BottomTab::SimulatorProfiler.visible(),
                || {
                    view()
                        .w_full()
                        .h(px(280.))
                        .child(crate::panels::simulator_profiler_panel())
                },
            ))
    }

    #[test]
    fn simulator_panel_controls_and_profiler_link_to_the_running_emulator() -> Result<(), String> {
        let old = app_services();
        let _restore = Restore(old.clone());
        let mock = MockDevice::new();
        let _ = MOCK.set(mock.clone());
        let device: Arc<dyn DeviceService> = mock.clone();
        let profiler: Arc<dyn ProfilerService> = mock.clone();
        set_app_services(AppServices {
            device,
            profiler,
            ..old
        });
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<Harness>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = Size::new(Points(1160.), Points(900.));
        let mut app = Headless::start(config).expect("simulator harness");
        app.wait_for("id:simulator.panel")?;
        app.wait_for("id:simulator.lifecycle-status")?;
        app.wait_for("linked=Some(\"127.0.0.1:10001\")")?;
        app.wait_for("Test Phone · Running")?;
        app.wait_for("caps=true")?;
        app.press("id:simulator.power")?;
        app.wait_for("controls=1")?;
        app.press("id:simulator.volume-up")?;
        app.wait_for("controls=2")?;
        app.press("id:simulator.rotate")?;
        app.wait_for("controls=3")?;
        app.wait_for("id:simulator.fold")?;
        app.press("id:simulator.fold")?;
        app.wait_for("Fold")?;
        app.press("Fold")?;
        app.wait_for("controls=4")?;
        {
            let controls = mock.controls.lock().unwrap().clone();
            assert!(matches!(
                &controls[0],
                EmulatorControl::PressKey(EmulatorKey::Power)
            ));
            assert!(matches!(
                &controls[1],
                EmulatorControl::PressKey(EmulatorKey::VolumeUp)
            ));
            assert!(matches!(
                &controls[2],
                EmulatorControl::Rotate { clockwise: true }
            ));
            assert!(matches!(
                &controls[3],
                EmulatorControl::SetFoldState(EmulatorFoldState::Closed)
            ));
        }
        app.press("id:simulator.lifecycle-stop")?;
        app.wait_for("commands=1")?;
        assert!(matches!(
            &mock.commands.lock().unwrap()[0],
            EmulatorCommand::Stop(_)
        ));
        app.press("id:simulator.open-profiler-button")?;
        app.wait_for("id:simulator-profiler.panel")?;
        app.wait_for("Test Phone · 127.0.0.1:10001 · 720×1280 · 2048 MiB")?;
        app.clear("id:simulator-profiler.bundle")?;
        app.type_text("id:simulator-profiler.bundle", "org.demo")?;
        app.press("id:simulator-profiler.start")?;
        app.wait_for("started=Some((\"127.0.0.1:10001\", \"org.demo\"))")?;
        app.wait_for("id:simulator-profiler.lane-0")?;
        app.wait_for("id:simulator-profiler.lane-3")?;
        app.wait_for("id:simulator-profiler.ruler")?;
        app.hover("id:simulator-profiler.ruler")?;
        app.press("id:simulator-profiler.add-flag")?;
        app.wait_for("id:simulator-profiler.flag-1")?;
        app.press("id:simulator-profiler.remove-flag-1")?;
        app.press("id:simulator-profiler.stop")?;
        app.wait_for("stopped=true")?;
        app.wait_for("id:simulator-profiler.start")?;
        Ok(())
    }
}
