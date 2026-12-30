use super::*;
use crate::services::set_app_services;
use nsh_testing::Headless;
use std::sync::Mutex;

#[derive(Default)]
struct Fixture {
    started: Mutex<Vec<String>>,
    ended: Mutex<Vec<String>>,
    muted: Mutex<Vec<String>>,
    actions: Mutex<Vec<String>>,
}

impl DeviceService for Fixture {
    fn name(&self) -> &'static str {
        "fixture"
    }
    fn list_devices(&self) -> CoreResult<Vec<DeviceInfo>> {
        Ok(Vec::new())
    }
    fn install_package(&self, _: &str, _: &std::path::Path) -> CoreResult<()> {
        unreachable!()
    }
    fn launch_ability(&self, config: &LaunchConfig) -> CoreResult<String> {
        if config.device_id == "untrusted" {
            return Err(CoreError::ProcessFailed("Access denied".into()));
        }
        Ok(String::new())
    }
    fn resolve_pid(&self, _: &str, _: &str) -> CoreResult<Option<u32>> {
        Ok(Some(42))
    }
}

impl DapService for Fixture {
    fn name(&self) -> &'static str {
        "fixture"
    }
    fn start_session(&self, cfg: DebugSessionConfig) -> CoreResult<DebugSessionHandle> {
        assert_eq!(cfg.pid, Some(42));
        let mut started = self.started.lock().unwrap();
        started.push(cfg.device_id.clone());
        let index = started
            .iter()
            .filter(|device| *device == &cfg.device_id)
            .count();
        Ok(DebugSessionHandle {
            session_id: format!("{}-{index}", cfg.device_id),
        })
    }

    fn stop_session(&self, handle: &DebugSessionHandle) -> CoreResult<()> {
        self.ended.lock().unwrap().push(handle.session_id.clone());
        Ok(())
    }

    fn ark_sessions(&self, id: &str) -> Vec<(ArkDebugTarget, DebugSessionHandle)> {
        if id != "phone-1"
            || self
                .ended
                .lock()
                .unwrap()
                .iter()
                .any(|sid| sid == "worker-1")
        {
            return Vec::new();
        }
        vec![(
            ArkDebugTarget {
                pid: 42,
                process_name: "org.example".into(),
                instance_id: Some(87),
                kind: "Worker".into(),
            },
            DebugSessionHandle {
                session_id: "worker-1".into(),
            },
        )]
    }

    fn mute_breakpoints(&self, id: &str, muted: bool) -> CoreResult<()> {
        let mut state = self.muted.lock().unwrap();
        state.retain(|session| session != id);
        if muted {
            state.push(id.to_owned());
        }
        Ok(())
    }

    fn force_step_into(&self, id: &str) -> CoreResult<()> {
        self.actions.lock().unwrap().push(format!("force {id}"));
        Ok(())
    }

    fn execution_control(&self, id: &str, command: DebugExecutionControl) -> CoreResult<()> {
        self.actions
            .lock()
            .unwrap()
            .push(format!("{id} {command:?}"));
        Ok(())
    }

    fn snapshot(&self, id: &str) -> Option<DebugSessionSnapshot> {
        if self.ended.lock().unwrap().iter().any(|item| item == id) {
            return None;
        }
        let paused = id == "tablet-1";
        Some(DebugSessionSnapshot {
            session_id: id.into(),
            breakpoints_muted: self
                .muted
                .lock()
                .unwrap()
                .iter()
                .any(|session| session == id),
            status: if paused {
                DebugSessionStatus::Paused {
                    thread_id: 1,
                    reason: "breakpoint".into(),
                }
            } else {
                DebugSessionStatus::Running
            },
            capabilities: DebugCapabilities {
                restart_frame: paused,
                ..Default::default()
            },
            selected_frame_id: paused.then_some(55),
            frames: if paused {
                vec![DebugStackFrame {
                    id: 55,
                    origin: FrameOrigin::ArkTs,
                    name: "main".into(),
                    line: 1,
                    column: 1,
                    file: None,
                    can_restart: true,
                    module: None,
                    instruction_pointer: None,
                }]
            } else {
                Vec::new()
            },
            console_lines: vec![format!("console {id}")],
            ..Default::default()
        })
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
    crate::theme::apply_ide_theme();
    crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
    crate::plugins::initialize();
    seed_plugin_editor();
    state().update(|s| {
        s.project.root = "demo".into();
        s.project.bundle_name = Some("org.example".into());
        s.devices = ["phone", "tablet", "untrusted"]
            .into_iter()
            .map(|id| DeviceInfo {
                id: id.into(),
                name: id.into(),
                is_emulator: false,
                state: DeviceState::Online,
            })
            .collect();
        s.selected_device_id = Some("phone".into());
        s.run_devices = Some(s.devices.iter().map(|d| d.id.clone()).collect());
        s.profiles = RunConfigurations {
            items: vec![RunConfiguration {
                deployment: Deployment::LaunchOnly,
                specified_ability: true,
                ability_name: "EntryAbility".into(),
                ..Default::default()
            }],
            active: 0,
        };
    });
    let _timer = set_interval(Duration::from_millis(20), poll_runtime_streams);
    view()
        .size_full()
        .flex_col()
        .child(crate::controls::secondary_button(
            "Start fixture",
            trigger_debug,
        ))
        .child(crate::controls::secondary_button("Set expression", || {
            set_debug_eval_input("draft".into())
        }))
        .child(crate::controls::secondary_button("Rerun selected", rerun).disabled(|| !can_rerun()))
        .child(crate::controls::secondary_button("Reset fixture", reset))
        .child(text(|| {
            format!("selected={}", live_session_id().unwrap_or_default())
        }))
        .child(text(|| format!("expression={}", debug_eval_input())))
        .child(text(|| {
            format!(
                "lines={}",
                debug_console_logs().last().cloned().unwrap_or_default()
            )
        }))
        .child(
            view()
                .flex_1()
                .min_h(px(0.))
                .child(crate::panels::debug::debug_panel()),
        )
}

#[test]
fn debug_tabs_keep_device_errors_workers_and_expressions_in_their_own_session() -> Result<(), String>
{
    let previous = app_services();
    let _restore = Restore(previous.clone());
    let fixture = Arc::new(Fixture::default());
    set_app_services(AppServices {
        device: fixture.clone(),
        dap: fixture.clone(),
        ..previous
    });
    let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Harness>());
    cfg.viewport = nsh_engine::Size::new(px(1120.), px(780.));
    let mut ui = Headless::start(cfg).unwrap();
    ui.wait_for("Start fixture")?;
    ui.press("Start fixture")?;
    ui.wait_for("selected=phone-1")?;
    ui.wait_for("id:debug-tab-4")?;
    ui.press("id:debug-pin")?;
    ui.wait_for("id:debug-unpin-1")?;
    ui.press("Set expression")?;
    ui.press("id:debug-tab-2")?;
    ui.wait_for("selected=tablet-1")?;
    ui.wait_for("lines=console tablet-1")?;
    ui.press("id:debugger.mute-breakpoints")?;
    ui.wait_until(
        "mute is reflected in the toolbar",
        Duration::from_secs(2),
        |screen| {
            screen
                .selected("id:debugger.mute-breakpoints")
                .unwrap_or(false)
        },
    )?;
    assert!(!ui.screen().enabled("id:debugger.apply")?);
    ui.press("id:debugger.force-step-into")?;
    ui.press("id:debugger.reset-frame")?;
    ui.wait_until(
        "commands target the selected session",
        Duration::from_secs(2),
        |_| fixture.actions.lock().unwrap().len() == 2,
    )?;
    assert_eq!(
        *fixture.actions.lock().unwrap(),
        ["force tablet-1", "tablet-1 RestartFrame(55)"]
    );
    assert!(ui.screen().layout("expression=draft")?.is_none());
    ui.press("id:debug-tab-3")?;
    ui.wait_until(
        "only the denied device displays its error",
        Duration::from_secs(2),
        |screen| {
            screen
                .texts()
                .iter()
                .any(|line| line.contains("[untrusted]") && line.contains("Access denied"))
        },
    )?;
    ui.press("id:debug-tab-4")?;
    ui.wait_for("selected=worker-1")?;
    assert!(!ui.screen().selected("id:debugger.mute-breakpoints")?);
    assert!(!ui.screen().enabled("id:debugger.reset-frame")?);
    assert!(!ui.screen().enabled("id:debugger.force-step-into")?);
    assert!(!ui.screen().enabled("Rerun selected")?);
    ui.press("id:debug-close-4")?;
    ui.wait_for("id:debug-cancel-close")?;
    ui.press("id:debug-cancel-close")?;
    assert!(fixture.ended.lock().unwrap().is_empty());
    ui.press("id:debug-close-4")?;
    ui.press("id:debug-stop-close")?;
    ui.wait_for_gone("id:debug-tab-4", Duration::from_secs(2))?;
    assert_eq!(*fixture.ended.lock().unwrap(), ["worker-1"]);
    ui.press("id:debug-tab-2")?;
    ui.press("Rerun selected")?;
    ui.wait_for("selected=tablet-2")?;
    assert!(!ui.screen().selected("id:debugger.mute-breakpoints")?);
    assert_eq!(*fixture.ended.lock().unwrap(), ["worker-1", "tablet-1"]);
    ui.press("id:debug-tab-1")?;
    ui.wait_for("selected=phone-1")?;
    ui.wait_for("expression=draft")?;
    ui.press("Reset fixture")?;
    ui.wait_until(
        "all active adapters released",
        Duration::from_secs(2),
        |_| {
            let ended = fixture.ended.lock().unwrap();
            ended.len() == 4
                && ended.iter().any(|id| id == "tablet-2")
                && ended.iter().any(|id| id == "phone-1")
        },
    )?;
    Ok(())
}

#[test]
fn incremental_debug_logs_do_not_replay_the_rolling_window() {
    let mut logs = vec![SharedString::from("a"), SharedString::from("b")];
    append_delta(
        &mut logs,
        &["a".into(), "b".into()],
        &["b".into(), "c".into()],
    );
    assert_eq!(
        logs.iter().map(SharedString::as_str).collect::<Vec<_>>(),
        ["a", "b", "c"]
    );
    append_delta(
        &mut logs,
        &[],
        &(0..1001).map(|i| i.to_string()).collect::<Vec<_>>(),
    );
    assert_eq!(logs.len(), 1000);
    assert_eq!(logs[0].as_str(), "1");
}

#[component]
fn DebugFocusHarness() -> impl IntoElement {
    crate::projects::test_scope();
    crate::theme::apply_ide_theme();
    crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
    crate::plugins::initialize();
    seed_plugin_editor();
    state().update(|s| {
        s.project.root = "demo".into();
        s.project.bundle_name = Some("org.example".into());
        s.devices = vec![DeviceInfo {
            id: "phone".into(),
            name: "phone".into(),
            is_emulator: false,
            state: DeviceState::Online,
        }];
        s.selected_device_id = Some("phone".into());
        s.run_devices = None;
        s.profiles = RunConfigurations {
            items: vec![RunConfiguration {
                deployment: Deployment::LaunchOnly,
                ..Default::default()
            }],
            active: 0,
        };
    });
    let _timer = set_interval(Duration::from_millis(20), poll_runtime_streams);
    let configure = move |activate: bool, focus: bool| {
        state().update(|s| {
            s.profiles.items[0].activate_output = activate;
            s.profiles.items[0].focus_output = focus;
        });
    };
    view()
        .size_full()
        .flex_col()
        .child(
            nsh_base::button()
                .test_id("debug-focus-launch-off")
                .on_press(move || {
                    configure(true, false);
                    trigger_debug();
                })
                .child(text("Debug without focus")),
        )
        .child(
            nsh_base::button()
                .test_id("debug-focus-launch-on")
                .on_press(move || {
                    configure(true, true);
                    trigger_debug();
                })
                .child(text("Debug with focus")),
        )
        .child(
            nsh_base::button()
                .test_id("debug-focus-launch-hidden")
                .on_press(move || {
                    configure(false, false);
                    trigger_debug();
                })
                .child(text("Debug hidden")),
        )
        .child(
            nsh_base::button()
                .test_id("debug-focus-launch-hidden-focus")
                .on_press(move || {
                    configure(false, true);
                    trigger_debug();
                })
                .child(text("Debug hidden focus")),
        )
        .child(
            nsh_base::button()
                .test_id("debug-focus-reset")
                .on_press(|| {
                    if let Some((_, seq)) = crate::store::dock::focus_request() {
                        crate::store::dock::clear_focus_request(seq);
                    }
                    super::reset();
                    state().update(|s| {
                        s.hide_tool(crate::store::dock::Tool::Bottom(BottomTab::Debug));
                        s.hide_tool(crate::store::dock::Tool::Bottom(BottomTab::BuildOutput));
                    });
                })
                .child(text("Reset debug focus")),
        )
        .child(
            text(|| {
                let pending = crate::store::dock::focus_request()
                    .map(|(tool, _)| tool.key())
                    .unwrap_or("none");
                format!(
                    "debug-focus visible={} pending={} selected={} busy={}",
                    BottomTab::Debug.visible(),
                    pending,
                    live_session_id().unwrap_or_default(),
                    build_busy(),
                )
            })
            .test_id("debug-focus-state"),
        )
        .child(
            view()
                .flex_1()
                .min_h(px(0.))
                .child(crate::panels::debug::debug_panel()),
        )
}

#[test]
fn debug_output_activation_and_focus_match_run_configuration() -> Result<(), String> {
    let previous = app_services();
    let _restore = Restore(previous.clone());
    let fixture = Arc::new(Fixture::default());
    set_app_services(AppServices {
        device: fixture.clone(),
        dap: fixture.clone(),
        ..previous
    });
    let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<DebugFocusHarness>());
    cfg.viewport = nsh_engine::Size::new(px(1120.), px(780.));
    let mut ui = Headless::start(cfg).unwrap();
    ui.wait_for("id:debug-focus-launch-off")?;

    ui.press("id:debug-focus-launch-off")?;
    ui.wait_until(
        "debug shown without focus",
        Duration::from_secs(3),
        |screen| {
            screen.texts().iter().any(|line| {
                line.contains("debug-focus visible=true pending=none")
                    && line.contains("selected=phone-1")
                    && line.contains("busy=false")
            })
        },
    )?;

    ui.press("id:debug-focus-reset")?;
    ui.wait_until("debug reset", Duration::from_secs(3), |screen| {
        screen.texts().iter().any(|line| {
            line.contains("debug-focus visible=false pending=none")
                && line.contains("selected= busy=false")
        })
    })?;
    ui.press("id:debug-focus-launch-on")?;
    ui.wait_until(
        "debug shown and focused",
        Duration::from_secs(3),
        |screen| {
            screen.texts().iter().any(|line| {
                line.contains("debug-focus visible=true pending=tabs.debug")
                    && line.contains("selected=phone-2")
                    && line.contains("busy=false")
            })
        },
    )?;

    ui.press("id:debug-focus-reset")?;
    ui.wait_until("debug reset", Duration::from_secs(3), |screen| {
        screen.texts().iter().any(|line| {
            line.contains("debug-focus visible=false pending=none")
                && line.contains("selected= busy=false")
        })
    })?;
    ui.press("id:debug-focus-launch-hidden")?;
    ui.wait_until("debug keeps hidden", Duration::from_secs(3), |screen| {
        screen.texts().iter().any(|line| {
            line.contains("debug-focus visible=false pending=none")
                && line.contains("selected=phone-3")
                && line.contains("busy=false")
        })
    })?;

    ui.press("id:debug-focus-reset")?;
    ui.wait_until("debug reset", Duration::from_secs(3), |screen| {
        screen.texts().iter().any(|line| {
            line.contains("debug-focus visible=false pending=none")
                && line.contains("selected= busy=false")
        })
    })?;
    ui.press("id:debug-focus-launch-hidden-focus")?;
    ui.wait_until(
        "focused debug shows even with activation off",
        Duration::from_secs(3),
        |screen| {
            screen.texts().iter().any(|line| {
                line.contains("debug-focus visible=true pending=tabs.debug")
                    && line.contains("selected=phone-4")
                    && line.contains("busy=false")
            })
        },
    )?;
    Ok(())
}
