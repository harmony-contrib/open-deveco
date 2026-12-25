use super::*;
use nsh_engine::{EngineConfig, Size};
use nsh_testing::Headless;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

#[component]
fn Session() -> impl IntoElement {
    crate::theme::apply_ide_theme();
    crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
    crate::plugins::initialize();
    seed_plugin_editor();
    assert!(supports_exceptions(ExceptionBreakpoints::All));
    assert!(!can_smart_step());
    state().update(|s| {
        s.exceptions = ExceptionBreakpoints::All;
        s.debug_snapshot = Some(DebugSessionSnapshot {
            session_id: "paused".into(),
            status: DebugSessionStatus::Paused {
                thread_id: 7,
                reason: "step".into(),
            },
            ..Default::default()
        });
    });
    assert!(can_resume());
    assert!(!can_watch_data());
    assert!(!can_smart_step());
    assert!(!supports_exceptions(ExceptionBreakpoints::All));
    assert_eq!(displayed_exceptions(), ExceptionBreakpoints::None);
    assert_eq!(exceptions(), ExceptionBreakpoints::All);
    smart_step();
    inspect(DebugCommand::Watch {
        parent: 1,
        name: "counter".into(),
        access: WatchAccess::Write,
    });
    assert!(!inspection().pending);
    state().update(|s| {
        let snap = s.debug_snapshot.as_mut().unwrap();
        snap.capabilities.supports_step_in_targets = true;
        snap.capabilities.supports_data_breakpoints = true;
        snap.capabilities.supported_exception_filters = vec!["uncaught".into()];
        snap.exception_mode = ExceptionBreakpoints::Uncaught;
    });
    for (thread, frame, offline, enabled) in [
        (Some(7), None, false, false),
        (None, Some(0), false, false),
        (Some(7), Some(0), true, false),
        (Some(7), Some(0), false, true),
    ] {
        state().update(|s| {
            let snap = s.debug_snapshot.as_mut().unwrap();
            snap.active_thread_id = thread;
            snap.selected_frame_id = frame;
            snap.offline = offline;
        });
        assert_eq!(can_smart_step(), enabled);
        assert_eq!(can_watch_data(), enabled);
    }
    assert!(supports_exceptions(ExceptionBreakpoints::Uncaught));
    assert!(!supports_exceptions(ExceptionBreakpoints::All));
    assert_eq!(displayed_exceptions(), ExceptionBreakpoints::Uncaught);
    let response = Inspection {
        session: "paused".into(),
        response: Some(DebugResponse::StepTargets(vec![])),
        ..Default::default()
    };
    crate::projects::local::<Inspection>().set(response);
    crate::panels::debug_panel()
}

#[test]
fn debugger_commands_track_capability_changes_and_empty_lines() -> Result<(), String> {
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<Session>());
    config.viewport = Size::new(px(1240.), px(480.));
    let mut app = Headless::start(config).unwrap();
    app.wait_for("id:debugger.smart")?;
    app.wait_for("No calls to step into on this line.")
}

#[derive(Default)]
struct Adapter(AtomicUsize);

impl DapService for Adapter {
    fn name(&self) -> &'static str {
        "all-only"
    }
    fn start_session(&self, _: DebugSessionConfig) -> CoreResult<DebugSessionHandle> {
        unreachable!()
    }
    fn stop_session(&self, _: &DebugSessionHandle) -> CoreResult<()> {
        Ok(())
    }
    fn set_exception_breakpoints(&self, id: &str, mode: ExceptionBreakpoints) -> CoreResult<()> {
        assert_eq!(id, "current");
        assert_eq!(mode, ExceptionBreakpoints::All);
        if self.0.fetch_add(1, Ordering::SeqCst) == 0 {
            return Err(CoreError::ProcessFailed("filter rejected".into()));
        }
        Ok(())
    }
    fn snapshot(&self, id: &str) -> Option<DebugSessionSnapshot> {
        Some(DebugSessionSnapshot {
            session_id: id.into(),
            status: DebugSessionStatus::Running,
            capabilities: DebugCapabilities {
                supported_exception_filters: vec!["all".into()],
                ..Default::default()
            },
            exception_mode: if self.0.load(Ordering::SeqCst) >= 2 {
                ExceptionBreakpoints::All
            } else {
                ExceptionBreakpoints::None
            },
            ..Default::default()
        })
    }
}

#[component]
fn ExceptionHarness() -> impl IntoElement {
    use crate::windows::breakpoints;
    crate::theme::apply_ide_theme();
    crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
    crate::plugins::initialize();
    seed_plugin_editor();
    let snapshot = app_services().dap.snapshot("current");
    state().update(|s| s.debug_snapshot = snapshot);
    view()
        .flex_col()
        .child(crate::controls::secondary_button(
            "Edit exceptions",
            breakpoints::open,
        ))
        .child(text(|| {
            format!(
                "saved {:?}, active {:?}",
                exceptions(),
                displayed_exceptions()
            )
        }))
        .child(text(|| {
            debug_console_logs().last().cloned().unwrap_or_default()
        }))
        .child(breakpoints::window())
}

#[test]
fn an_explicit_retry_updates_the_live_filter_even_when_the_preference_matches() -> Result<(), String>
{
    use crate::services::set_app_services;
    struct Restore(AppServices);
    impl Drop for Restore {
        fn drop(&mut self) {
            set_app_services(self.0.clone())
        }
    }
    let original = app_services();
    let _restore = Restore(original.clone());
    let adapter = Arc::new(Adapter::default());
    set_app_services(AppServices {
        dap: adapter.clone(),
        ..original
    });
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<ExceptionHarness>());
    config.viewport = Size::new(px(1100.), px(740.));
    let mut ui = Headless::start(config).unwrap();
    ui.wait_for("Edit exceptions")?;
    ui.press("Edit exceptions")?;
    ui.wait_for("id:debugger.exception_hint")?;
    ui.press("id:debugger.exception_toggle")?;
    ui.press("id:debugger.done")?;
    ui.wait_for("[dap] process failed: filter rejected")?;
    ui.wait_for("saved All, active None")?;

    // Closing without changing exceptions must not retry a rejected choice.
    ui.press("Edit exceptions")?;
    ui.wait_for("id:debugger.done")?;
    ui.press("id:debugger.done")?;
    ui.wait_for("saved All, active None")?;
    ui.press("Edit exceptions")?;
    ui.wait_for("id:debugger.exception_hint")?;
    ui.press("id:debugger.exception_toggle")?;
    ui.press("id:debugger.done")?;
    ui.wait_for("saved All, active All")?;
    assert_eq!(adapter.0.load(Ordering::SeqCst), 2);
    Ok(())
}

#[component]
fn TemporaryPersistenceHarness() -> impl IntoElement {
    crate::theme::apply_ide_theme();
    crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
    crate::plugins::initialize();
    seed_plugin_editor();
    let root = PathBuf::from("/samples/temp-bp-258");
    seed_project_root(root.clone());
    let keep = SourceBreakpoint {
        file: PathBuf::from("active.ets"),
        line: 1,
        ..Default::default()
    };
    let once = SourceBreakpoint {
        file: PathBuf::from("active.ets"),
        line: 2,
        temporary: true,
        after: Some((PathBuf::from("active.ets"), 1)),
        ..Default::default()
    };
    let dependent = SourceBreakpoint {
        file: PathBuf::from("inactive.rs"),
        line: 1,
        after: Some((PathBuf::from("active.ets"), 2)),
        ..Default::default()
    };
    update_breakpoints(
        vec![keep, once.clone(), dependent],
        Some(ExceptionBreakpoints::Uncaught),
    );
    view()
        .child(crate::controls::secondary_button("Consume", move || {
            record_test_session(DebugSessionSnapshot {
                session_id: "s1".into(),
                status: DebugSessionStatus::Paused {
                    thread_id: 1,
                    reason: "breakpoint".into(),
                },
                consumed_breakpoints: vec![once.clone()],
                ..Default::default()
            });
        }))
        .child(text(|| {
            let root = current_project_root();
            let loaded = app_services().project.load_breakpoints(&root).unwrap();
            let has_after = loaded.breakpoints.iter().any(|b| b.after.is_some());
            format!(
                "mem={} db={} has_after={has_after}",
                all_breakpoints().len(),
                loaded.breakpoints.len()
            )
        }))
}

#[test]
fn consumed_temporary_breakpoints_do_not_resurrect_from_persisted_store() -> Result<(), String> {
    let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<TemporaryPersistenceHarness>());
    cfg.viewport = Size::new(px(900.), px(480.));
    let mut ui = Headless::start(cfg).unwrap();
    ui.wait_for("mem=3 db=3 has_after=true")?;
    ui.press("Consume")?;
    ui.wait_for("mem=2 db=2 has_after=false")
}
