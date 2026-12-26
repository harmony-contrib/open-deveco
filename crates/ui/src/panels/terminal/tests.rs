use super::*;
use crate::i18n::{LanguageOption, init_i18n};
use nsh_core::platform::Os;
use nsh_engine::{EngineConfig, Size};
use nsh_testing::Headless;
use open_deveco_core::CoreResult;
use std::{path::Path, sync::Mutex, time::Duration};

#[derive(Default)]
struct Trace {
    sizes: Vec<(u16, u16)>,
    input: Vec<(u64, Vec<u8>)>,
    closed: Vec<u64>,
    output: Vec<u8>,
}

static TRACE: Mutex<Trace> = Mutex::new(Trace {
    sizes: vec![],
    input: vec![],
    closed: vec![],
    output: vec![],
});

struct Service;
impl TerminalService for Service {
    fn name(&self) -> &'static str {
        "test-pty"
    }
    fn open_session(&self, _: &Path, _: Option<&Path>, cols: u16, rows: u16) -> CoreResult<u64> {
        let mut trace = TRACE.lock().unwrap();
        trace.sizes.push((cols, rows));
        let id = trace.sizes.len() as u64;
        trace.output = format!("\x1b[32mproject-{id}\x1b[0m\r\n\x1b[6n").into_bytes();
        Ok(id)
    }
    fn write_input(&self, id: u64, data: &[u8]) -> CoreResult<()> {
        TRACE.lock().unwrap().input.push((id, data.to_owned()));
        Ok(())
    }
    fn resize_session(&self, id: u64, cols: u16, rows: u16) -> CoreResult<()> {
        TRACE.lock().unwrap().sizes[id as usize - 1] = (cols, rows);
        Ok(())
    }
    fn drain_output(&self, _: u64) -> CoreResult<Option<Vec<u8>>> {
        Ok(Some(std::mem::take(&mut TRACE.lock().unwrap().output)))
    }
    fn close_session(&self, id: u64) -> CoreResult<()> {
        TRACE.lock().unwrap().closed.push(id);
        Ok(())
    }
}

#[component]
fn Harness() -> impl IntoElement {
    crate::theme::apply_ide_theme();
    init_i18n(LanguageOption::En);
    let previous = element_ref();
    view()
        .size_full()
        .flex_col()
        .child(
            nsh_base::button()
                .test_id("show")
                .on_press(|| store::select_bottom_stripe_tab(store::BottomTab::Terminal))
                .child(text("Toggle")),
        )
        .child(
            nsh_base::button()
                .test_id("restart")
                .on_press(terminal::restart)
                .child(text("Restart")),
        )
        .child(
            nsh_base::button()
                .element_ref(&previous)
                .test_id("large-font")
                .on_press(move || {
                    store::quick_preference(|p| p.font_size = 20);
                    previous.focus();
                })
                .child(text("Larger font")),
        )
        .child(dock(Arc::new(Service)))
}

fn close_focused_pane(app: &mut Headless) -> Result<(), String> {
    app.press_key("ctrl+w")?;
    let trace = TRACE.lock().unwrap();
    assert!(
        !trace.input.iter().any(|(_, bytes)| bytes == b"\x17"),
        "Ctrl+W reached a PTY after closing {:?}",
        trace.closed
    );
    Ok(())
}

#[test]
fn ghostty_responds_to_vt_queries_and_keeps_sessions_across_dock_switches() -> Result<(), String> {
    *TRACE.lock().unwrap() = Trace::default();
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<Harness>());
    config.environment.os = Os::MacOs;
    config.viewport = Size::new(px(820.), px(300.));
    let mut app = Headless::start(config).expect("terminal host");
    app.wait_for("id:show")?;
    assert!(TRACE.lock().unwrap().sizes.is_empty());
    app.press("id:show")?;
    app.wait_for("id:terminal-tab-1")?;
    app.wait_until("cursor report", Duration::from_secs(2), |_| {
        TRACE
            .lock()
            .unwrap()
            .input
            .iter()
            .any(|(id, data)| *id == 1 && data == b"\x1b[2;1R")
    })?;
    let (cols, rows) = TRACE.lock().unwrap().sizes[0];
    assert!(cols > 80 && rows > 5, "{cols}x{rows}");
    app.set_viewport(Size::new(px(1060.), px(380.)))?;
    app.wait_until("resized grid", Duration::from_secs(2), |_| {
        let size = TRACE.lock().unwrap().sizes[0];
        size.0 > cols && size.1 > rows
    })?;
    app.right_click("id:terminal-surface-1")?;
    app.press("Find in Terminal")?;
    app.wait_for("id:terminal-query")?;
    app.press("id:terminal-dismiss")?;
    app.press("id:terminal-new")?;
    app.wait_for("id:terminal-tab-2")?;
    let initial = TRACE.lock().unwrap().sizes[1];
    app.press("id:large-font")?;
    app.wait_until("font resized the PTY", Duration::from_secs(2), |_| {
        let current = TRACE.lock().unwrap().sizes[1];
        current.0 < initial.0 && current.1 < initial.1
    })?;
    for id in ["id:terminal-new", "id:terminal-find", "id:terminal-hide"] {
        let layout = app.screen().layout(id)?.unwrap();
        assert!(
            !layout.hidden && !layout.clipped && app.screen().enabled(id)?,
            "{id}"
        );
    }
    app.press_key("tab")?;
    app.press_key("enter")?;
    assert!(app.screen().selected("id:terminal-tab-1")?);
    app.press_key("cmd+f")?;
    app.wait_for("id:terminal-query")?;
    app.type_text("id:terminal-query", "project-1")?;
    app.wait_for("1")?;
    app.press_key("escape")?;
    app.wait_for_gone("id:terminal-query", Duration::from_secs(1))?;
    app.press("id:terminal-hide")?;
    app.press("id:show")?;
    app.wait_for("id:terminal-tab-1")?;
    app.press_key("enter")?;
    assert!(
        TRACE
            .lock()
            .unwrap()
            .input
            .iter()
            .any(|(id, data)| *id == 1 && data == b"\r")
    );
    assert_eq!(TRACE.lock().unwrap().sizes.len(), 2);
    assert!(TRACE.lock().unwrap().closed.is_empty());
    app.press("id:restart")?;
    app.wait_until("restart", Duration::from_secs(2), |_| {
        TRACE.lock().unwrap().sizes.len() == 3
    })?;
    app.press("id:terminal-close-2")?;
    app.press("id:terminal-find")?;
    app.wait_for("id:terminal-query")?;
    app.press("id:terminal-close-1")?;
    app.wait_for_gone("id:terminal-tab-1", Duration::from_secs(1))?;
    assert_eq!(TRACE.lock().unwrap().closed, [1, 2, 3]);

    app.press("id:show")?;
    app.wait_for("id:terminal-tab-3")?;
    app.wait_for_gone("id:terminal-query", Duration::from_secs(1))?;
    app.right_click("id:terminal-tab-3")?;
    app.press("Rename Session")?;
    app.wait_for("id:terminal-rename")?;
    app.type_text("id:terminal-rename", "Build logs")?;
    app.press_key("enter")?;
    app.wait_for("Build logs")?;
    app.right_click("id:terminal-tab-3")?;
    app.press("Split Right")?;
    app.wait_for("id:terminal-surface-4")?;
    app.wait_until("two equal columns", Duration::from_secs(2), |_| {
        let trace = TRACE.lock().unwrap();
        trace.sizes.len() == 5 && trace.sizes[3].0.abs_diff(trace.sizes[4].0) <= 1
    })?;
    // A menu is already open when the next grid receives its right click.
    app.right_click("id:terminal-surface-3")?;
    app.wait_for("id:terminal-copy")?;
    let copy_x = |ui: &Headless| -> Result<_, String> {
        Ok(ui
            .screen()
            .layout("id:terminal-copy")?
            .unwrap()
            .bounds
            .origin
            .x)
    };
    let first = copy_x(&app)?;
    app.right_click("id:terminal-surface-4")?;
    app.wait_for("id:terminal-copy")?;
    assert!(copy_x(&app)? > first);
    app.press_key("escape")?;
    app.wait_for_gone("id:terminal-copy", Duration::from_secs(1))?;
    let left = TRACE.lock().unwrap().sizes[3].0;
    app.drag(
        "id:terminal-divider-4",
        nsh_core::geometry::Point {
            x: px(100.),
            y: px(0.),
        },
        Default::default(),
    )?;
    app.wait_until("divider resized both PTYs", Duration::from_secs(2), |_| {
        let trace = TRACE.lock().unwrap();
        trace.sizes[3].0 > left && trace.sizes[4].0 < left
    })?;
    app.right_click("id:terminal-tab-3")?;
    app.press("Split Down")?;
    app.wait_for("id:terminal-surface-5")?;
    app.wait_until("stack in right column", Duration::from_secs(2), |_| {
        let trace = TRACE.lock().unwrap();
        trace.sizes.len() == 6
            && trace.sizes[3].1 > trace.sizes[4].1
            && trace.sizes[4].1.abs_diff(trace.sizes[5].1) <= 1
    })?;
    // A size notification can arrive while the context menu still owns
    // keyboard focus. Exercise the shortcut from the actual terminal.
    app.wait_for_gone("Split Down", Duration::from_secs(1))?;
    app.press("id:terminal-tab-3")?;
    app.press_key("enter")?;
    app.wait_until("input in the lower pane", Duration::from_secs(1), |_| {
        TRACE
            .lock()
            .unwrap()
            .input
            .iter()
            .any(|(id, data)| *id == 6 && data == b"\r")
    })?;
    close_focused_pane(&mut app)?;
    app.wait_for_gone("id:terminal-surface-5", Duration::from_secs(1))?;
    // Other control keys must still go to the terminal after the focus transfer.
    app.press_key("ctrl+l")?;
    assert!(
        TRACE
            .lock()
            .unwrap()
            .input
            .iter()
            .any(|(id, data)| *id == 5 && data == b"\x0c")
    );
    close_focused_pane(&mut app)?;
    app.wait_for_gone("id:terminal-surface-4", Duration::from_secs(1))?;
    close_focused_pane(&mut app)?;
    app.wait_for_gone("id:terminal-tab-3", Duration::from_secs(1))?;
    let trace = TRACE.lock().unwrap();
    assert_eq!(trace.closed, [1, 2, 3, 6, 5, 4]);
    assert_eq!(trace.sizes.len(), 6);
    Ok(())
}

#[test]
fn more_menu_copy_matches_pane_selection_and_updates_across_splits() -> Result<(), String> {
    *TRACE.lock().unwrap() = Trace::default();
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<Harness>());
    config.environment.os = Os::MacOs;
    config.viewport = Size::new(px(900.), px(360.));
    let mut app = Headless::start(config).expect("terminal host");
    app.set_clipboard(Some("sentinel".into()));
    app.wait_for("id:show")?;
    app.press("id:show")?;
    app.wait_for("id:terminal-surface-1")?;
    app.wait_until("initial terminal output", Duration::from_secs(2), |_| {
        TRACE
            .lock()
            .unwrap()
            .input
            .iter()
            .any(|(id, data)| *id == 1 && data == b"\x1b[2;1R")
    })?;

    let more = "label:Terminal Options";
    let more_copy = "id:terminal-options-copy";
    let ctx_copy = "id:terminal-copy";

    // 1. Empty selection disables Copy in both More and context menus.
    app.press(more)?;
    app.wait_for(more_copy)?;
    assert!(!app.screen().enabled(more_copy)?);
    assert_eq!(app.screen().clipboard(), Some("sentinel"));
    app.press_key("escape")?;
    app.wait_for_gone(more_copy, Duration::from_secs(1))?;

    app.right_click("id:terminal-surface-1")?;
    app.wait_for(ctx_copy)?;
    assert!(!app.screen().enabled(ctx_copy)?);
    app.press_key("escape")?;
    app.wait_for_gone(ctx_copy, Duration::from_secs(1))?;

    // 2. Selecting text enables Copy in both menus and copies active selection.
    app.press(more)?;
    app.wait_for("Select All")?;
    app.press("Select All")?;
    app.wait_for_gone(more_copy, Duration::from_secs(1))?;

    app.right_click("id:terminal-surface-1")?;
    app.wait_for(ctx_copy)?;
    assert!(app.screen().enabled(ctx_copy)?);
    app.press_key("escape")?;
    app.wait_for_gone(ctx_copy, Duration::from_secs(1))?;

    app.press(more)?;
    app.wait_for(more_copy)?;
    assert!(app.screen().enabled(more_copy)?);
    app.press(more_copy)?;
    app.wait_for_gone(more_copy, Duration::from_secs(1))?;
    assert!(
        app.screen()
            .clipboard()
            .is_some_and(|c| c.contains("project-1")),
        "expected clipboard to contain terminal output, got {:?}",
        app.screen().clipboard()
    );

    // 3. Clearing selection by clicking the surface disables Copy in both menus again.
    app.drag(
        "id:terminal-surface-1",
        nsh_core::geometry::Point {
            x: px(0.),
            y: px(0.),
        },
        Default::default(),
    )?;
    app.press(more)?;
    app.wait_for(more_copy)?;
    assert!(!app.screen().enabled(more_copy)?);
    app.press_key("escape")?;
    app.wait_for_gone(more_copy, Duration::from_secs(1))?;

    app.right_click("id:terminal-surface-1")?;
    app.wait_for(ctx_copy)?;
    assert!(!app.screen().enabled(ctx_copy)?);
    app.press_key("escape")?;
    app.wait_for_gone(ctx_copy, Duration::from_secs(1))?;

    // 4. Switching to a split pane updates Copy to the newly focused pane's selection.
    app.press(more)?;
    app.wait_for("Select All")?;
    app.press("Select All")?;
    app.wait_for_gone(more_copy, Duration::from_secs(1))?;

    app.press(more)?;
    app.wait_for(more_copy)?;
    assert!(app.screen().enabled(more_copy)?);
    app.press("Split Right")?;
    app.wait_for("id:terminal-surface-2")?;
    app.wait_until("split pane sized", Duration::from_secs(2), |_| {
        let trace = TRACE.lock().unwrap();
        trace.sizes.len() == 2 && trace.sizes[0].0.abs_diff(trace.sizes[1].0) <= 1
    })?;

    app.press(more)?;
    app.wait_for(more_copy)?;
    assert!(
        !app.screen().enabled(more_copy)?,
        "new split pane with empty selection must not inherit previous pane's Copy state"
    );
    app.press_key("escape")?;
    app.wait_for_gone(more_copy, Duration::from_secs(1))?;

    app.right_click("id:terminal-surface-2")?;
    app.wait_for(ctx_copy)?;
    assert!(!app.screen().enabled(ctx_copy)?);
    app.press_key("escape")?;
    app.wait_for_gone(ctx_copy, Duration::from_secs(1))?;

    // Focusing back to pane 1 (via right-click, preserving selection) re-enables Copy.
    app.right_click("id:terminal-surface-1")?;
    app.wait_for(ctx_copy)?;
    assert!(app.screen().enabled(ctx_copy)?);
    app.press_key("escape")?;
    app.wait_for_gone(ctx_copy, Duration::from_secs(1))?;

    app.press(more)?;
    app.wait_for(more_copy)?;
    assert!(app.screen().enabled(more_copy)?);
    app.press_key("escape")?;
    app.wait_for_gone(more_copy, Duration::from_secs(1))?;

    close_focused_pane(&mut app)?;
    app.wait_for_gone("id:terminal-surface-1", Duration::from_secs(1))?;
    close_focused_pane(&mut app)?;
    app.wait_for_gone("id:terminal-tab-1", Duration::from_secs(1))?;
    Ok(())
}

#[component]
fn RemountHarness() -> impl IntoElement {
    crate::theme::apply_ide_theme();
    init_i18n(LanguageOption::En);
    let slot = signal(0u8);
    view()
        .size_full()
        .flex_col()
        .child(
            nsh_base::button()
                .test_id("show")
                .on_press(|| store::select_bottom_stripe_tab(store::BottomTab::Terminal))
                .child(text("Toggle")),
        )
        .child(
            nsh_base::button()
                .test_id("next-slot")
                .on_press(move || slot.update(|v| *v = (*v + 1) % 4))
                .child(text("Move")),
        )
        .child(dynamic(move || {
            let _current = slot.get();
            dock(Arc::new(Service)).into_element()
        }))
}

#[test]
fn moving_dock_slot_or_floating_reuses_running_pty_and_history() -> Result<(), String> {
    *TRACE.lock().unwrap() = Trace::default();
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<RemountHarness>());
    config.environment.os = Os::MacOs;
    config.viewport = Size::new(px(900.), px(360.));
    let mut app = Headless::start(config).expect("terminal host");
    app.wait_for("id:show")?;
    app.press("id:show")?;
    app.wait_for("id:terminal-surface-1")?;
    app.wait_until("initial output recorded", Duration::from_secs(2), |_| {
        TRACE
            .lock()
            .unwrap()
            .input
            .iter()
            .any(|(id, data)| *id == 1 && data == b"\x1b[2;1R")
    })?;
    app.right_click("id:terminal-tab-1")?;
    app.press("Split Right")?;
    app.wait_for("id:terminal-surface-2")?;
    app.wait_until("second pane opened", Duration::from_secs(2), |_| {
        TRACE.lock().unwrap().sizes.len() == 2
    })?;

    // Remount across dock slot -> float -> standalone window -> re-dock.
    for _ in 0..4 {
        app.press("id:next-slot")?;
        app.wait_for("id:terminal-surface-1")?;
        app.wait_for("id:terminal-surface-2")?;
        let trace = TRACE.lock().unwrap();
        assert_eq!(trace.sizes.len(), 2, "remount must not spawn a new PTY");
        assert!(trace.closed.is_empty(), "remount must not close a PTY");
    }

    // Input after remount still goes to the live pane 2 PTY.
    app.press("id:terminal-tab-1")?;
    app.press_key("enter")?;
    app.wait_until(
        "input after remount reaches PTY 2",
        Duration::from_secs(1),
        |_| {
            TRACE
                .lock()
                .unwrap()
                .input
                .iter()
                .any(|(id, data)| *id == 2 && data == b"\r")
        },
    )?;

    // Explicit close terminates each split pane's PTY cleanly with no leaks.
    close_focused_pane(&mut app)?;
    app.wait_for_gone("id:terminal-surface-2", Duration::from_secs(1))?;
    close_focused_pane(&mut app)?;
    app.wait_for_gone("id:terminal-tab-1", Duration::from_secs(1))?;
    assert_eq!(TRACE.lock().unwrap().closed, [2, 1]);
    Ok(())
}
