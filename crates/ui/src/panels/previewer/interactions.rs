use super::*;
use crate::services::set_app_services;
use nsh_core::{
    EventKind, EventPayload,
    platform::{ColorScheme, Os},
};
use nsh_engine::{EngineConfig, Size};
use nsh_testing::{Headless, TouchAction, TouchPointer};
use open_deveco_core::{AppServices, CoreResult, PreviewService};
use std::{
    path::Path,
    sync::{Arc, Mutex},
};

fn setup() {
    crate::theme::apply_ide_theme();
    crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
    crate::plugins::initialize();
    store::seed_plugin_editor();
}

#[component]
fn Controls() -> impl IntoElement {
    setup();
    let panel = Panel::new();
    let room = signal(238.);
    panel.custom.set(vec![PreviewPreset {
        id: "Lab phone".into(),
        profile: PreviewDeviceProfile::default(),
        corner_radius: Some(8),
    }]);
    view()
        .size_full()
        .flex_col()
        .child(titlebar(panel))
        .child(actions(panel, room))
        .child(when(
            move || panel.manager.get(),
            move || profiles::manager(panel, room),
        ))
        .child(view().flex_1())
        .child(
            view()
                .test_id("outside")
                .h(px(30.))
                .w_full()
                .on_press(|| {}),
        )
}

fn start_controls() -> Headless {
    let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<Controls>());
    cfg.environment.os = Os::MacOs;
    cfg.viewport = Size::new(px(238.), px(850.));
    Headless::start(cfg).unwrap()
}

#[test]
fn preview_actions_follow_input_and_live_state() -> Result<(), String> {
    let mut ui = start_controls();
    ui.wait_for("id:preview.devices")?;
    for id in [
        "id:preview.play",
        "id:preview.refresh",
        "id:debugger.preview",
    ] {
        assert!(!ui.screen().enabled(id)?);
    }
    assert!(ui.screen().selected("id:preview.live")?);
    ui.press("id:preview.live")?;
    assert!(!ui.screen().selected("id:preview.live")?);
    ui.press("Options")?;
    ui.wait_for("id:preview.mocks")?;
    assert!(!ui.screen().enabled("id:preview.mocks")?);
    Ok(())
}

#[test]
fn profile_escape_respects_child_menus_and_outside_press_dismisses() -> Result<(), String> {
    let mut ui = start_controls();
    ui.wait_for("id:preview.devices")?;
    ui.press("id:preview.devices")?;
    ui.wait_for("id:profiles.new")?;
    ui.press("id:profiles.new")?;
    ui.wait_for("id:profiles.name")?;
    ui.type_text("id:profiles.name", "Small")?;
    ui.press("Phone")?;
    ui.wait_for("Foldable")?;
    ui.press_key("escape")?;
    ui.wait_for_gone("Foldable", Duration::from_secs(1))?;
    assert_eq!(ui.screen().input_text("id:profiles.name")?, Some("Small"));
    for id in ["id:profiles.manager", "id:profiles.name", "Phone", "OK"] {
        let layout = ui.screen().layout(id)?.unwrap();
        assert!(
            !layout.clipped && layout.bounds.right() <= px(238.),
            "{id}: {layout:?}"
        );
    }
    ui.press_key("escape")?;
    ui.wait_for("id:profiles.delete")?;
    ui.press("id:profiles.delete")?;
    ui.wait_for("id:profiles.confirm-delete")?;
    ui.press("id:profiles.cancel-delete")?;
    ui.wait_for("Lab phone")?;
    ui.press("id:outside")?;
    ui.wait_for_gone("id:profiles.manager", Duration::from_secs(1))
}

#[component]
fn Structural() -> impl IntoElement {
    setup();
    let panel = Panel::new();
    panel.snapshot.set(Some(PreviewSnapshot {
        nodes: [
            "ListItem",
            "GridItem",
            "TextInput",
            "TextArea",
            "Checkbox",
            "Radio",
        ]
        .into_iter()
        .map(|kind| PreviewNode {
            kind: kind.into(),
            ..Default::default()
        })
        .collect(),
        ..Default::default()
    }));
    outline(panel)
}

#[test]
fn structural_controls_follow_live_theme_changes() -> Result<(), String> {
    let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<Structural>());
    cfg.environment.color_scheme = ColorScheme::Light;
    let mut ui = Headless::start(cfg).unwrap();
    ui.wait_for("id:preview.node-TextInput")?;
    for (scheme, expected) in [
        (ColorScheme::Light, 0xe1e8f1ff),
        (ColorScheme::Dark, 0x384454ff),
    ] {
        ui.set_environment("appearance", |env| env.color_scheme = scheme)?;
        for kind in ["ListItem", "GridItem", "TextInput", "TextArea"] {
            let style = ui
                .screen()
                .view_style(&format!("id:preview.node-{kind}"))?
                .unwrap();
            assert_eq!(style.background_color, Some(expected), "{kind}");
        }
    }
    Ok(())
}

#[component]
fn Logs() -> impl IntoElement {
    setup();
    let log = console::Log::new();
    log.append(0, "A long line ".repeat(45));
    log.append(1, "Console error".into());
    log.visible.set(true);
    view()
        .w_full()
        .h_full()
        .flex_col()
        .child(console::footer(log))
        .child(crate::controls::floating_context_menu_layer())
}

#[test]
fn log_search_copy_and_horizontal_scrolling_share_the_filtered_output() -> Result<(), String> {
    let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<Logs>());
    cfg.environment.os = Os::MacOs;
    cfg.viewport = Size::new(px(420.), px(390.));
    let mut ui = Headless::start(cfg).unwrap();
    ui.wait_for("id:preview.log-query")?;
    assert!(ui.screen().in_selectable_view("id:preview.log-text")?);
    ui.press("Soft-Wrap")?;
    ui.wait_for("id:preview.log-horizontal")?;
    ui.scroll("id:preview.log-horizontal", px(275.))?;
    ui.type_text("id:preview.log-query", "error")?;
    ui.wait_for("[2] Console error")?;
    assert!(ui.screen().in_selectable_view("id:preview.log-text")?);
    ui.right_click("id:preview.log-text")?;
    ui.press("Copy Visible Output")?;
    assert_eq!(ui.screen().clipboard(), Some("[2] Console error"));
    Ok(())
}

#[component]
fn StackLogs() -> impl IntoElement {
    setup();
    store::seed_plugin_editor();
    let log = console::Log::new();
    log.append(0, "Uncaught TypeError: first".into());
    log.append(0, "Stacktrace:".into());
    log.append(0, "  at render (active.ets:8:2)".into());
    log.append(0, "  at build (inactive.rs:3:4)".into());
    log.append(0, "plain debug line".into());
    log.append(1, "Uncaught RangeError: second".into());
    log.append(1, "Stacktrace:".into());
    log.append(1, "  at click (active.ets:12:5)".into());
    log.append(1, "  at tap (inactive.rs:7:1)".into());
    log.visible.set(true);
    view()
        .w_full()
        .h_full()
        .flex_col()
        .child(text(move || {
            format!(
                "file={:?} pos={:?} status={}",
                store::active_file_index(),
                store::editor_cursor_pos(),
                store::status_message()
            )
        }))
        .child(console::footer(log))
        .child(crate::controls::floating_context_menu_layer())
}

fn start_stack_logs() -> Headless {
    let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<StackLogs>());
    cfg.environment.os = Os::MacOs;
    cfg.viewport = Size::new(px(480.), px(420.));
    Headless::start(cfg).unwrap()
}

#[test]
fn stack_navigation_stays_with_the_selected_exception_and_respects_boundaries() -> Result<(), String>
{
    let mut ui = start_stack_logs();
    ui.wait_for("id:preview.log-line-8")?;
    let previous = "id:preview.stack-previous";
    let next = "id:preview.stack-next";
    assert!(ui.screen().enabled(previous)?);
    assert!(ui.screen().enabled(next)?);

    // The latest exception is current by default. Down enters its innermost
    // frame; Up walks back without crossing into the first exception.
    ui.press(next)?;
    ui.wait_for("file=Some(0) pos=(12, 5) status=active.ets:12:5")?;
    assert!(!ui.screen().enabled(previous)?);
    assert!(ui.screen().enabled(next)?);
    ui.press(next)?;
    ui.wait_for("file=Some(1) pos=(7, 1) status=inactive.rs:7:1")?;
    assert!(ui.screen().enabled(previous)?);
    assert!(!ui.screen().enabled(next)?);
    ui.press(previous)?;
    ui.wait_for("file=Some(0) pos=(12, 5) status=active.ets:12:5")?;

    // Selecting a frame in the first exception targets only that exception.
    ui.press("id:preview.log-line-2")?;
    ui.wait_for("file=Some(0) pos=(8, 2) status=active.ets:8:2")?;
    assert!(!ui.screen().enabled(previous)?);
    assert!(ui.screen().enabled(next)?);
    ui.press_key("ctrl+alt+down")?;
    ui.wait_for("file=Some(1) pos=(3, 4) status=inactive.rs:3:4")?;
    assert!(!ui.screen().enabled(next)?);
    ui.press_key("ctrl+alt+up")?;
    ui.wait_for("file=Some(0) pos=(8, 2) status=active.ets:8:2")?;
    Ok(())
}

#[test]
fn stack_navigation_follows_filtering_clearing_and_unlocatable_lines() -> Result<(), String> {
    let mut ui = start_stack_logs();
    ui.wait_for("id:preview.log-line-8")?;
    let previous = "id:preview.stack-previous";
    let next = "id:preview.stack-next";
    ui.press("id:preview.log-line-2")?;
    ui.wait_for("file=Some(0) pos=(8, 2) status=active.ets:8:2")?;
    assert!(ui.screen().enabled(next)?);

    ui.type_text("id:preview.log-query", "second")?;
    ui.wait_for_gone("id:preview.log-line-2", Duration::from_secs(1))?;
    assert!(!ui.screen().enabled(previous)?);
    assert!(!ui.screen().enabled(next)?);
    ui.clear("id:preview.log-query")?;
    ui.wait_for("id:preview.log-line-2")?;

    ui.press("id:preview.log-line-4")?;
    assert!(!ui.screen().enabled(previous)?);
    assert!(!ui.screen().enabled(next)?);

    ui.press("Clear All")?;
    ui.wait_for_gone("id:preview.log-line-2", Duration::from_secs(1))?;
    assert!(!ui.screen().enabled(previous)?);
    assert!(!ui.screen().enabled(next)?);
    Ok(())
}

#[test]
fn escape_cancels_stack_selection_and_returns_from_previewer_log() -> Result<(), String> {
    let mut ui = start_stack_logs();
    ui.wait_for("id:preview.log-line-2")?;
    ui.press("id:preview.log-line-2")?;
    ui.wait_for("file=Some(0) pos=(8, 2) status=active.ets:8:2")?;
    assert!(!ui.screen().enabled("id:preview.stack-previous")?);

    ui.press_key("escape")?;
    ui.wait_for("id:preview.stack-previous")?;
    assert!(ui.screen().enabled("id:preview.stack-previous")?);
    assert!(ui.screen().enabled("id:preview.stack-next")?);
    ui.press_key("escape")?;
    ui.wait_for_gone("id:preview.log-query", Duration::from_secs(1))?;
    ui.press("PreviewerLog")?;
    ui.wait_for("id:preview.log-query")
}

#[derive(Default)]
struct Recorder(Mutex<Vec<PreviewInputEvent>>);
impl PreviewService for Recorder {
    fn name(&self) -> &'static str {
        "canvas"
    }
    fn state(&self) -> PreviewState {
        PreviewState::Stopped
    }
    fn start_preview(&self, _: &Path) -> CoreResult<()> {
        unreachable!()
    }
    fn stop_preview(&self) -> CoreResult<()> {
        Ok(())
    }
    fn send_input(&self, event: PreviewInputEvent) -> CoreResult<()> {
        self.0.lock().unwrap().push(event);
        Ok(())
    }
}
struct Restore(AppServices);
impl Drop for Restore {
    fn drop(&mut self) {
        set_app_services(self.0.clone());
    }
}
#[component]
fn Canvas() -> impl IntoElement {
    setup();
    let panel = Panel::new();
    view()
        .size_full()
        .flex_col()
        .child(text_field().test_id("blur-target"))
        .child(canvas_view(
            panel,
            || 200.,
            element_ref(),
            element_ref(),
            signal((0., 0.)),
        ))
}

#[test]
fn held_space_pans_without_typing_and_blur_releases_the_canvas() -> Result<(), String> {
    let mut services = app_services();
    let _restore = Restore(services.clone());
    let recorder = Arc::new(Recorder::default());
    services.preview = recorder.clone();
    set_app_services(services);
    let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<Canvas>());
    cfg.environment.os = Os::Linux;
    let mut ui = Headless::start(cfg).unwrap();
    let target = "id:preview.canvas-0";
    ui.wait_for(target)?;
    let tap = || {
        TouchPointer::new(
            1,
            vec![
                TouchAction::Down {
                    target: target.into(),
                    position: None,
                },
                TouchAction::Up,
            ],
        )
    };
    ui.touch(&[tap()])?;
    ui.press_key("a")?;
    let mut space = KeyEvent::default();
    space.key = " ".into();
    ui.engine().control().dispatch_event(
        ui.screen().id(target)?,
        EventKind::KeyDown,
        EventPayload::Key(space),
    );
    ui.touch(&[tap()])?;
    ui.type_text("id:blur-target", "x")?;
    ui.touch(&[tap()])?;
    let events = recorder.0.lock().unwrap();
    assert!(
        matches!(events.as_slice(),[
        PreviewInputEvent::Press(..),PreviewInputEvent::Release(..),
        PreviewInputEvent::Text(letter),PreviewInputEvent::Press(..),
        PreviewInputEvent::Release(..)
    ] if letter == "a"),
        "{events:?}"
    );
    Ok(())
}

#[component]
fn Devices() -> impl IntoElement {
    setup();
    let panel = Panel::new();
    panel.snapshot.set(Some(PreviewSnapshot {
        rich_previewer_path: Some("mock".into()),
        ..Default::default()
    }));
    panel.multi.set(true);
    panel.count.set(3);
    for view in panel.views.iter().take(3) {
        view.name
            .set(Some("Long profile name with limited space".into()));
        view.screen.set((500, 960));
        view.frame.set(Some(ImageSrc::rgba(1, 1, [255; 4])));
    }
    panel_body(panel)
}

#[test]
fn narrow_multi_device_grid_keeps_controls_and_settings_reachable() -> Result<(), String> {
    let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<Devices>());
    cfg.viewport = Size::new(px(236.), px(480.));
    let mut ui = Headless::start(cfg).unwrap();
    ui.wait_for("id:preview.grid")?;
    let settings = "id:preview.device-settings-2";
    ui.scroll("id:preview.grid", px(500.))?;
    let button = ui.screen().layout(settings)?.unwrap();
    assert!(
        !button.clipped && button.bounds.right() <= px(236.),
        "{button:?}"
    );
    ui.press(settings)?;
    ui.wait_for("id:preview.settings-close")?;
    let close = ui.screen().layout("id:preview.settings-close")?.unwrap();
    assert!(
        !close.clipped && close.bounds.right() <= px(236.),
        "{close:?}"
    );
    ui.press("id:preview.settings-close")?;
    ui.wait_for_gone("id:preview.settings", Duration::from_secs(1))
}
