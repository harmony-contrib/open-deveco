use super::*;
use crate::services::{app_services, set_app_services};
use nsh_engine::{EngineConfig, Size};
use nsh_testing::Headless;
use open_deveco_core::{
    AppServices, CoreResult, DapService, DebugBackendKind, DebugCommand, DebugResponse, DebugScope,
    DebugSessionConfig, DebugSessionHandle, DebugSessionSnapshot, FrameOrigin,
};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

fn paused_snapshot(revision: u64) -> DebugSessionSnapshot {
    let variable = |name: &str, child| DebugVariable {
        name: name.into(),
        value: "42".into(),
        var_type: Some("int".into()),
        variables_reference: child,
        memory_reference: None,
    };
    let frame = |id, file: &str, column| DebugStackFrame {
        id,
        origin: if id == 1 {
            FrameOrigin::Async
        } else {
            FrameOrigin::Native
        },
        instruction_pointer: None,
        name: format!("frame{id}"),
        file: Some(file.into()),
        line: 1,
        column,
        module: None,
        can_restart: false,
    };
    DebugSessionSnapshot {
        session_id: "native".into(),
        backend: DebugBackendKind::LldbDap,
        status: Status::Paused {
            thread_id: 7,
            reason: "step".into(),
        },
        active_thread_id: Some(7),
        selected_frame_id: Some(0),
        frames: vec![
            frame(0, "active.ets", 1),
            frame(1, "inactive.rs", 2),
            frame(2, "active.ets", 3),
        ],
        scopes: vec![DebugScope {
            name: "Locals".into(),
            variables_reference: 1,
            expensive: false,
        }],
        children: [
            (1, vec![variable("count", 2)]),
            (2, vec![variable("member", 0)]),
        ]
        .into(),
        watches: vec![variable("watch", 2)],
        revision,
        ..Default::default()
    }
}

struct Adapter(Mutex<DebugSessionSnapshot>);
impl DapService for Adapter {
    fn name(&self) -> &'static str {
        "test-native"
    }
    fn start_session(&self, _: DebugSessionConfig) -> CoreResult<DebugSessionHandle> {
        unreachable!()
    }
    fn stop_session(&self, _: &DebugSessionHandle) -> CoreResult<()> {
        Ok(())
    }
    fn snapshot(&self, _: &str) -> Option<DebugSessionSnapshot> {
        Some(self.0.lock().unwrap().clone())
    }
    fn debug_command(
        &self,
        _: &str,
        revision: u64,
        command: DebugCommand,
    ) -> CoreResult<DebugResponse> {
        match command {
            DebugCommand::ReadMemory {
                address,
                offset,
                count,
            } => {
                assert_eq!(address, "0x1000");
                let base = 0x1000 + offset;
                Ok(DebugResponse::Memory {
                    address: format!("0x{base:X}"),
                    bytes: vec![revision as u8; count as usize],
                    unreadable: 0,
                })
            }
            DebugCommand::Disassemble { address, .. } => {
                Ok(DebugResponse::Instructions(vec![(address, "ret".into())]))
            }
            _ => unreachable!(),
        }
    }
    fn expand_variables(&self, _: &str, parent: i64) -> CoreResult<Vec<DebugVariable>> {
        Ok(self.0.lock().unwrap().children[&parent].clone())
    }
    fn select_frame(&self, _: &str, id: i64) -> CoreResult<()> {
        assert_ne!(id, 1, "async frames cannot be selected in the adapter");
        let mut snapshot = self.0.lock().unwrap();
        snapshot.revision += 1;
        snapshot.selected_frame_id = Some(id);
        Ok(())
    }
    fn variable_display(&self, _: &str, options: Display) -> CoreResult<()> {
        self.0.lock().unwrap().display = options;
        Ok(())
    }
}

#[component]
fn Panel() -> impl IntoElement {
    crate::theme::apply_ide_theme();
    crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
    crate::plugins::initialize();
    store::seed_plugin_editor();
    store::seed_debug_snapshot(paused_snapshot(1));
    pane()
        .child(
            row()
                .child(secondary_button("Run step", || {
                    store::seed_debug_snapshot(DebugSessionSnapshot {
                        session_id: "native".into(),
                        backend: DebugBackendKind::LldbDap,
                        revision: 2,
                        status: Status::Running,
                        ..Default::default()
                    })
                }))
                .child(secondary_button("Finish step", || {
                    store::seed_debug_snapshot(paused_snapshot(3))
                }))
                .child(secondary_button("Hex", || {
                    store::toggle_display(|d| &mut d.hex)
                }))
                .child(secondary_button("Other", || store::select_file(1)))
                .child(text(|| {
                    format!(
                        "file {:?} {:?}",
                        store::active_file_index(),
                        store::editor_cursor_pos()
                    )
                }))
                .child(text(|| {
                    format!(
                        "frame {:?}",
                        store::read_debug(|s| s.selected_frame_id).flatten()
                    )
                }))
                .child(text(|| match store::inspection().response {
                    Some(DebugResponse::Memory { address, bytes, .. }) => {
                        format!("{address} byte {}", bytes[0])
                    }
                    _ => String::new(),
                })),
        )
        .child(debug_panel())
        .child(crate::controls::floating_context_menu_layer())
}

struct Restore(AppServices);
impl Drop for Restore {
    fn drop(&mut self) {
        set_app_services(self.0.clone());
    }
}
fn harness() -> (Restore, Headless) {
    let original = app_services();
    let restore = Restore(original.clone());
    set_app_services(AppServices {
        dap: Arc::new(Adapter(Mutex::new(paused_snapshot(1)))),
        ..original
    });
    let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<Panel>());
    cfg.environment.os = nsh_core::platform::Os::MacOs;
    cfg.environment.idiom = nsh_core::platform::Idiom::Desktop;
    cfg.viewport = Size::new(px(1240.), px(520.));
    (restore, Headless::start(cfg).unwrap())
}

#[test]
fn native_step_keeps_tab_address_page_and_filter() -> Result<(), String> {
    let (_restore, mut ui) = harness();
    ui.wait_for("id:debugger.memory")?;
    ui.type_text("id:debugger.variables_filter", "cou")?;
    ui.press("id:debugger.memory")?;
    ui.wait_for("id:debug.address")?;
    for id in ["id:debug.read", "id:debug.previous", "id:debug.next"] {
        assert!(!ui.screen().enabled(id)?);
    }
    ui.type_text("id:debug.address", "0x1000")?;
    ui.press("id:debug.next")?;
    ui.wait_for("0x1100 byte 1")?;
    ui.set_viewport(Size::new(px(1240.), px(245.)))?;
    let reader_y = |ui: &Headless| -> Result<_, String> {
        Ok(ui
            .screen()
            .layout("id:debug.contents")?
            .unwrap()
            .bounds
            .origin
            .y)
    };
    let top = reader_y(&ui)?;
    ui.scroll("id:debug.reader", px(60.))?;
    let scrolled = reader_y(&ui)?;
    assert!(scrolled < top);
    ui.press("Run step")?;
    assert!(ui.screen().selected("id:debugger.memory")?);
    assert_eq!(ui.screen().input_text("id:debug.address")?, Some("0x1000"));
    assert!(!ui.screen().enabled("id:debug.next")?);
    ui.press("Finish step")?;
    ui.wait_for("0x1100 byte 3")?;
    assert_eq!(reader_y(&ui)?, scrolled);
    ui.set_viewport(Size::new(px(1240.), px(520.)))?;
    ui.right_click("id:debug.contents")?;
    ui.press("Copy Visible Output")?;
    assert!(
        ui.screen()
            .clipboard()
            .unwrap()
            .starts_with("0x00001100   03 03")
    );
    ui.press("id:debugger.disassembly")?;
    ui.type_text("id:debug.address", "0x1234")?;
    ui.press("id:debug.read")?;
    ui.wait_for("0x1234   ret")?;
    ui.press("id:debugger.variables")?;
    assert_eq!(
        ui.screen().input_text("id:debugger.variables_filter")?,
        Some("cou")
    );
    Ok(())
}

#[test]
fn arrows_cross_async_frames_and_repeat_click_reopens_source() -> Result<(), String> {
    let (_restore, mut ui) = harness();
    ui.wait_for("id:debugger.frame-0")?;
    ui.press("Other")?;
    ui.press("id:debugger.frame-0")?;
    ui.wait_for("file Some(0) (1, 1)")?;
    ui.press_key("down")?;
    ui.wait_for("file Some(1) (1, 2)")?;
    assert!(ui.screen().selected("id:debugger.frame-1")?);
    ui.press_key("down")?;
    ui.wait_for("frame Some(2)")?;
    ui.wait_for("file Some(0) (1, 3)")?;
    ui.press_key("up")?;
    ui.wait_for("file Some(1) (1, 2)")?;
    ui.press_key("up")?;
    ui.wait_for("frame Some(0)")
}

#[test]
fn variables_keep_expansion_and_edits_across_filter_and_display_changes() -> Result<(), String> {
    let (_restore, mut ui) = harness();
    let parent = "id:debugger.variable-1-count";
    let child = "id:debugger.variable-2-member";
    let edit = "id:debugger.variable_edit_input";
    ui.wait_for(parent)?;
    ui.press(parent)?;
    assert!(ui.screen().layout(child)?.is_none());
    ui.press_key("right")?;
    ui.wait_for(child)?;
    ui.press_key("enter")?;
    ui.wait_for(edit)?;
    ui.type_text("id:debugger.variables_filter", " COU")?;
    ui.wait_for(child)?;
    ui.press("Hex")?;
    ui.wait_for("id:debugger.variable-2-member >> = {int} 0x2a")?;
    assert_eq!(ui.screen().input_text(edit)?, Some("42"));
    ui.type_text(edit, "3")?;
    ui.press_key("escape")?;
    ui.wait_for_gone(edit, Duration::from_secs(1))?;
    ui.wait_for(child)?;
    ui.press("id:debugger.variable-0-watch")?;
    ui.press_key("enter")?;
    ui.wait_for("id:debugger.watch_edit_input")?;
    ui.press_key("escape")?;
    ui.wait_for_gone("id:debugger.watch_edit_input", Duration::from_secs(1))?;
    ui.wait_for("id:debugger.variable-0-watch")
}

#[test]
fn narrow_toolbar_and_native_tabs_remain_reachable() -> Result<(), String> {
    let (_restore, mut ui) = harness();
    ui.wait_for("id:debugger.variables_filter")?;
    ui.set_viewport(Size::new(px(580.), px(480.)))?;
    let top = ui.screen().layout("id:debugger.view")?.unwrap();
    let evaluate = ui.screen().layout("id:debugger.evaluate")?.unwrap();
    assert!(!top.clipped && !evaluate.clipped);
    assert!(top.bounds.bottom() <= evaluate.bounds.top());
    ui.scroll("id:debug.tabs", px(800.))?;
    assert!(
        !ui.screen()
            .layout("id:debugger.watchpoints")?
            .unwrap()
            .clipped
    );
    ui.press("id:debugger.registers")?;
    assert!(ui.screen().selected("id:debugger.registers")?);
    Ok(())
}

#[component]
fn FrameJump() -> impl IntoElement {
    crate::theme::apply_ide_theme();
    crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
    crate::plugins::initialize();
    store::seed_plugin_editor();
    let snapshot = paused_snapshot(1);
    let frame = snapshot.frames[1].clone();
    store::seed_debug_snapshot(snapshot);
    let focused = signal(true);
    store::preview_stack_frame(&frame, focused);
    assert_eq!(store::take_editor_jump(), Some((0, 1, false)));
    assert_eq!(store::take_editor_jump(), None);
    store::preview_stack_frame(&frame, focused);
    store::open_diagnostic_location(frame.file.clone().unwrap(), frame.line, frame.column);
    assert_eq!(store::take_editor_jump(), Some((0, 1, true)));
    assert_eq!(store::take_editor_jump(), None);
    store::preview_stack_frame(&frame, focused);
    focused.set(false);
    assert_eq!(store::take_editor_jump(), Some((0, 1, true)));
    focused.set(true);
    store::preview_stack_frame(&frame, focused);
    store::seed_debug_snapshot(DebugSessionSnapshot::default());
    assert_eq!(store::take_editor_jump(), None);
    text("Frame jump consumed")
}

#[test]
fn only_the_current_focused_stack_preview_keeps_focus() -> Result<(), String> {
    let config = EngineConfig::new(nsh_testing::windowed_root::<FrameJump>());
    Headless::start(config)
        .unwrap()
        .wait_for("Frame jump consumed")
}
