use super::*;
use crate::services::{app_services, set_app_services};
use nsh_engine::{EngineConfig, Size};
use nsh_testing::Headless;
use open_deveco_core::{
    AppServices, CoreResult, DapService, DebugBackendKind, DebugCommand, DebugResponse, DebugScope,
    DebugSessionConfig, DebugSessionHandle, DebugSessionSnapshot, DebugThread, DebugVariable,
    FrameOrigin,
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
                let base = u64::from_str_radix(address.trim_start_matches("0x"), 16)
                    .expect("hex memory address")
                    + offset as u64;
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
    fn variable_json_at(&self, _: &str, _: i64, variable: &DebugVariable) -> CoreResult<String> {
        let value = if matches!(
            variable.var_type.as_deref(),
            Some("string" | "String" | "std::string")
        ) {
            serde_json::json!(variable.value)
        } else {
            serde_json::from_str(&variable.value)
                .unwrap_or_else(|_| serde_json::json!(variable.value))
        };
        Ok(serde_json::to_string_pretty(&value).unwrap())
    }
    fn thread_stacks(
        &self,
        _: &str,
        revision: u64,
    ) -> CoreResult<Vec<(DebugThread, Vec<open_deveco_core::DebugStackFrame>)>> {
        let snapshot = self.0.lock().unwrap().clone();
        assert_eq!(snapshot.revision, revision);
        let mut threads = snapshot.threads.clone();
        if threads.is_empty() {
            threads.push(DebugThread {
                id: snapshot.active_thread_id.unwrap_or(0),
                name: "main".into(),
            });
        }
        Ok(threads
            .into_iter()
            .map(|thread| {
                let frames = if thread.id == 8 {
                    vec![open_deveco_core::DebugStackFrame {
                        origin: FrameOrigin::Native,
                        instruction_pointer: None,
                        module: None,
                        can_restart: false,
                        id: 99,
                        name: "worker_fn".into(),
                        file: Some("inactive.rs".into()),
                        line: 2,
                        column: 1,
                    }]
                } else {
                    snapshot.frames.clone()
                };
                (thread, frames)
            })
            .collect())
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
                .child(text(|| {
                    format!("points {}", store::all_breakpoints().len())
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

fn rich_long_text() -> String {
    format!("LONG_VALUE_{}_END", "x".repeat(300))
}

fn rich_json_data() -> String {
    format!(
        r#"{{"alpha":"{}","nested":{{"ok":true}},"count":42}}"#,
        "j".repeat(220)
    )
}

fn rich_paused_snapshot(revision: u64) -> DebugSessionSnapshot {
    let variable = |name: &str, value: String, var_type: &str, child| DebugVariable {
        name: name.into(),
        value,
        var_type: Some(var_type.into()),
        variables_reference: child,
        memory_reference: None,
    };
    let frame = |id: i64,
                 name: &str,
                 file: Option<&str>,
                 line: u32,
                 origin: FrameOrigin,
                 pointer: Option<&str>,
                 module: Option<&str>| {
        DebugStackFrame {
            id,
            origin,
            instruction_pointer: pointer.map(str::to_owned),
            name: name.into(),
            file: file.map(Into::into),
            line,
            column: 1,
            module: module.map(str::to_owned),
            can_restart: id == 0,
        }
    };
    DebugSessionSnapshot {
        session_id: "native".into(),
        backend: DebugBackendKind::LldbDap,
        status: Status::Paused {
            thread_id: 7,
            reason: "breakpoint".into(),
        },
        active_thread_id: Some(7),
        selected_frame_id: Some(0),
        threads: vec![
            DebugThread {
                id: 7,
                name: "main".into(),
            },
            DebugThread {
                id: 8,
                name: "worker".into(),
            },
        ],
        frames: vec![
            frame(
                0,
                "run(int)",
                Some("active.ets"),
                1,
                FrameOrigin::Native,
                Some("0x4000"),
                Some("core"),
            ),
            frame(
                1,
                "abort()",
                None,
                0,
                FrameOrigin::Native,
                None,
                Some("libc.so"),
            ),
            frame(
                2,
                "jsCall",
                Some("inactive.ets"),
                2,
                FrameOrigin::ArkTs,
                None,
                None,
            ),
            frame(
                3,
                "asyncFrame",
                Some("active.ets"),
                1,
                FrameOrigin::Async,
                None,
                None,
            ),
        ],
        capabilities: open_deveco_core::DebugCapabilities {
            restart_frame: true,
            supports_write_memory: true,
            supports_data_breakpoints: true,
            ..Default::default()
        },
        scopes: vec![DebugScope {
            name: "Locals".into(),
            variables_reference: 1,
            expensive: false,
        }],
        children: [
            (
                1,
                vec![
                    variable("count", "42".into(), "int", 0),
                    variable("ptr", "0x1000".into(), "void *", 0),
                    variable("long_text", rich_long_text(), "string", 0),
                    variable("json_data", rich_json_data(), "object", 0),
                    variable("this", "Page".into(), "Page", 2),
                ],
            ),
            (2, vec![variable("user", "User".into(), "User", 3)]),
            (3, vec![variable("items", "Array(1)".into(), "Array", 4)]),
            (4, vec![variable("0", "Item".into(), "Item", 0)]),
        ]
        .into(),
        watches: vec![variable("watch", "42".into(), "int", 0)],
        revision,
        ..Default::default()
    }
}

#[component]
fn RichPanel() -> impl IntoElement {
    crate::theme::apply_ide_theme();
    crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
    crate::plugins::initialize();
    store::seed_plugin_editor();
    store::seed_debug_snapshot(rich_paused_snapshot(1));
    let eval = DebugVariable {
        memory_reference: None,
        name: "evalPtr".into(),
        value: "0x2000".into(),
        var_type: Some("void *".into()),
        variables_reference: 0,
    };
    let hover = DebugVariable {
        memory_reference: None,
        name: "hoverPtr".into(),
        value: "0x3000".into(),
        var_type: Some("void *".into()),
        variables_reference: 0,
    };
    pane()
        .child(
            row()
                .child(text(|| format!("active {:?}", store::active_file_index())))
                .child(crate::controls::secondary_button("Other file", || {
                    store::select_file(1)
                })),
        )
        .child(debug_panel())
        .child(
            view()
                .test_id("debug-external-rows")
                .child(variable_tree_row(eval, 1, 0))
                .child(variable_tree_row(hover, 1, 0)),
        )
        .child(crate::windows::evaluate::dialog())
        .child(crate::windows::debug_values::dialog())
        .child(crate::windows::debug_threads::dialog())
        .child(crate::editor::compare::compare_modal())
        .child(
            row()
                .child(text(|| {
                    format!(
                        "Compare tab: {}",
                        crate::editor::compare::active_title().unwrap_or_default()
                    )
                }))
                .child(crate::controls::secondary_button("Close compare", || {
                    store::close_active_tab()
                })),
        )
        .child(crate::controls::floating_context_menu_layer())
}

fn rich_harness() -> (Restore, Headless) {
    let original = app_services();
    let restore = Restore(original.clone());
    set_app_services(AppServices {
        dap: Arc::new(Adapter(Mutex::new(rich_paused_snapshot(1)))),
        ..original
    });
    let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<RichPanel>());
    cfg.environment.os = nsh_core::platform::Os::MacOs;
    cfg.environment.idiom = nsh_core::platform::Idiom::Desktop;
    cfg.viewport = Size::new(px(1380.), px(820.));
    (restore, Headless::start(cfg).unwrap())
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

#[test]
fn variable_context_menu_copies_formats_viewers_and_evaluate_paths() -> Result<(), String> {
    let (_restore, mut ui) = rich_harness();
    let count = "id:debugger.variable-1-count";
    ui.wait_for(count)?;
    ui.right_click(count)?;
    for label in [
        "Set Value…",
        "Copy Value",
        "Copy Name",
        "Copy as JSON",
        "View Value...",
        "Compare Value with Clipboard",
        "Evaluate Expression...",
        "Jump to Source",
        "Jump to Type Source",
        "View as",
        "Mute Variables",
    ] {
        ui.wait_for(label)?;
    }
    ui.press("Copy Value")?;
    assert_eq!(ui.screen().clipboard(), Some("42"));
    ui.right_click(count)?;
    ui.press("Copy Name")?;
    assert_eq!(ui.screen().clipboard(), Some("count"));
    ui.right_click("id:debugger.variable-1-json_data")?;
    ui.press("Copy as JSON")?;
    let copied = ui.screen().clipboard().unwrap_or_default().to_owned();
    assert!(copied.contains("\"alpha\""), "{copied}");
    assert!(copied.contains("\"count\": 42"), "{copied}");

    ui.set_clipboard(Some("41".into()));
    ui.right_click(count)?;
    ui.press("Compare Value with Clipboard")?;
    ui.wait_for("Compare tab: count ↔ Clipboard")?;
    ui.press("Close compare")?;
    ui.wait_for("Compare tab:")?;

    let long = rich_long_text();
    ui.right_click("id:debugger.variable-1-long_text")?;
    ui.press("View Value...")?;
    ui.wait_for("id:debugger.value_viewer")?;
    ui.wait_for(&long)?;
    ui.press("id:debugger.value_mode_hex")?;
    ui.wait_for("id:debugger.value_hex")?;
    ui.press("id:debugger.value_copy")?;
    assert_eq!(ui.screen().clipboard(), Some(long.as_str()));
    ui.press("id:debugger.value_close")?;
    ui.wait_for_gone("id:debugger.value_viewer", Duration::from_secs(1))?;

    let json = rich_json_data();
    ui.right_click("id:debugger.variable-1-json_data")?;
    ui.press("View Value...")?;
    ui.wait_for("id:debugger.value_json")?;
    assert!(ui.screen().matches("text:/alpha/")?);
    ui.press("id:debugger.value_mode_text")?;
    ui.wait_for("id:debugger.value_text")?;
    ui.wait_for(&json)?;
    ui.press("id:debugger.value_close")?;
    ui.wait_for_gone("id:debugger.value_text", Duration::from_secs(1))?;

    ui.press("id:debugger.variable-1-this")?;
    ui.press_key("right")?;
    ui.wait_for("id:debugger.variable-2-user")?;
    ui.press("id:debugger.variable-2-user")?;
    ui.press_key("right")?;
    ui.wait_for("id:debugger.variable-3-items")?;
    ui.press("id:debugger.variable-3-items")?;
    ui.press_key("right")?;
    ui.wait_for("id:debugger.variable-4-0")?;
    ui.right_click("id:debugger.variable-4-0")?;
    ui.press("Evaluate Expression...")?;
    ui.wait_for("id:debugger.eval_dialog_input")?;
    assert_eq!(
        ui.screen().input_text("id:debugger.eval_dialog_input")?,
        Some("this.user.items[0]")
    );
    ui.press_key("escape")?;
    ui.wait_for_gone("id:debugger.eval_dialog_input", Duration::from_secs(1))?;

    ui.right_click(count)?;
    ui.press("View as")?;
    ui.wait_for("Hex")?;
    ui.press("Hex")?;
    ui.wait_for("id:debugger.variable-1-count >> = {int} 0x2a")
}

#[test]
fn inspect_memory_works_from_external_variable_rows_without_panel_context() -> Result<(), String> {
    let (_restore, mut ui) = rich_harness();
    ui.wait_for("id:debugger.variable-0-evalPtr")?;
    ui.right_click("id:debugger.variable-0-evalPtr")?;
    ui.wait_for("Inspect Memory")?;
    ui.press("Inspect Memory")?;
    ui.wait_for("id:debug.address")?;
    assert!(ui.screen().selected("id:debugger.memory")?);
    assert_eq!(ui.screen().input_text("id:debug.address")?, Some("0x2000"));
    ui.wait_for("id:debug.contents")?;

    ui.right_click("id:debugger.variable-0-hoverPtr")?;
    ui.wait_for("Inspect Memory")?;
    ui.press("Inspect Memory")?;
    ui.wait_until(
        "hover pointer address reaches memory pane",
        Duration::from_secs(2),
        |screen| screen.input_text("id:debug.address").ok().flatten() == Some("0x3000"),
    )?;
    Ok(())
}

#[test]
fn call_stack_menu_copies_stack_exports_threads_and_switches_views() -> Result<(), String> {
    let (_restore, mut ui) = rich_harness();
    ui.wait_for("id:debugger.frame-0")?;
    ui.wait_for("id:debugger.frame-1")?;
    ui.wait_for("id:debugger.frame-3")?;
    assert!(ui.screen().layout("id:debugger.frame-2")?.is_none());

    ui.right_click("id:debugger.frame-0")?;
    for label in [
        "Copy Stack",
        "Export Threads...",
        "Show ArkTS Stack Frame",
        "Hide Frames from Libraries",
        "Show Disassembly at Frame",
        "Jump to Source",
        "Show Parameter Types",
        "Show Module Name",
        "Show Source File Name",
    ] {
        ui.wait_for(label)?;
    }
    ui.press("Copy Stack")?;
    let stack = ui.screen().clipboard().unwrap_or_default().to_owned();
    assert!(stack.contains("Thread \"main\""), "{stack}");
    assert!(stack.contains("run(int)"), "{stack}");
    assert!(stack.contains("abort()"), "{stack}");
    assert!(!stack.contains("jsCall"), "{stack}");

    ui.right_click("id:debugger.frame-0")?;
    ui.press("Show ArkTS Stack Frame")?;
    ui.wait_for("id:debugger.frame-2")?;
    ui.right_click("id:debugger.frame-0")?;
    ui.press("Hide Frames from Libraries")?;
    ui.wait_for_gone("id:debugger.frame-1", Duration::from_secs(1))?;

    ui.right_click("id:debugger.frame-0")?;
    ui.press("Show Disassembly at Frame")?;
    ui.wait_for("id:debug.address")?;
    assert!(ui.screen().selected("id:debugger.disassembly")?);
    assert_eq!(ui.screen().input_text("id:debug.address")?, Some("0x4000"));
    ui.wait_for("0x4000   ret")?;

    ui.press("Other file")?;
    ui.wait_for("active Some(1)")?;
    ui.right_click("id:debugger.frame-0")?;
    ui.press("Jump to Source")?;
    ui.wait_for("active Some(0)")?;

    ui.right_click("id:debugger.frame-0")?;
    ui.press("Export Threads...")?;
    ui.wait_for("id:debugger.thread_dump_thread-0")?;
    ui.wait_for("main · 7")?;
    ui.wait_for("worker · 8")?;
    ui.wait_for("id:debugger.thread_dump_frame-1-0")?;
    ui.press("id:debugger.thread_dump_copy")?;
    let dump = ui.screen().clipboard().unwrap_or_default().to_owned();
    assert!(dump.contains("worker_fn"), "{dump}");
    assert!(dump.contains("Thread 8 \"worker\""), "{dump}");
    ui.press("id:debugger.thread_dump_frame-1-0")?;
    ui.wait_for("active Some(1)")?;
    ui.wait_for_gone("id:debugger.thread_dump_thread-1", Duration::from_secs(1))?;

    ui.press("Call Stack Options")?;
    ui.wait_for("Show Module Name")?;
    ui.press("Show Module Name")?;
    ui.wait_for("[Native] core!run(int)  active.ets:1")?;
    Ok(())
}

#[test]
fn inspect_context_menus_toggle_instruction_breakpoints_interleave_and_copy() -> Result<(), String>
{
    let (_restore, mut ui) = harness();
    ui.wait_for("id:debugger.memory")?;
    ui.press("id:debugger.memory")?;
    ui.wait_for("id:debug.address")?;
    ui.type_text("id:debug.address", "0x1000")?;
    ui.press("id:debug.read")?;
    ui.wait_for("id:debug.memory.row-0")?;
    ui.right_click("id:debug.memory.row-0")?;
    for label in [
        "Copy Address",
        "Copy Hex",
        "Copy ASCII",
        "Copy Bytes",
        "Follow Pointer Address",
        "Edit Memory…",
        "Copy Visible Output",
    ] {
        ui.wait_for(label)?;
    }
    ui.press("Copy Address")?;
    assert_eq!(ui.screen().clipboard(), Some("0x00001000"));
    ui.right_click("id:debug.memory.row-0")?;
    ui.press("Copy Hex")?;
    assert!(
        ui.screen()
            .clipboard()
            .unwrap_or_default()
            .starts_with("01 01 01")
    );
    ui.right_click("id:debug.memory.row-0")?;
    ui.press("Follow Pointer Address")?;
    ui.wait_until(
        "follow pointer address reaches memory pane",
        Duration::from_secs(2),
        |screen| {
            screen.input_text("id:debug.address").ok().flatten() == Some("0x1010101")
                && screen.enabled("id:debug.read").unwrap_or(false)
        },
    )?;

    ui.press("id:debugger.disassembly")?;
    ui.wait_for("id:debug.address")?;
    ui.type_text("id:debug.address", "0x1234")?;
    ui.press("id:debug.read")?;
    ui.wait_for("id:debug.assembly.row-0")?;
    ui.right_click("id:debug.assembly.row-0")?;
    for label in [
        "Copy Address",
        "Copy Instruction",
        "Toggle Instruction Breakpoint",
        "Set Execution Point to Cursor",
        "Interleave Source",
    ] {
        ui.wait_for(label)?;
    }
    ui.press("Copy Instruction")?;
    assert_eq!(ui.screen().clipboard(), Some("ret"));
    ui.right_click("id:debug.assembly.row-0")?;
    ui.press("Toggle Instruction Breakpoint")?;
    ui.wait_for("points 1")?;
    ui.right_click("id:debug.assembly.row-0")?;
    ui.press("Interleave Source")?;
    ui.wait_for("id:debug.source.header")?;
    Ok(())
}

struct PluginDapMockService {
    started: Mutex<Option<DebugSessionSnapshot>>,
    rejected_configs: Mutex<Vec<String>>,
    locator_adapters: Mutex<Vec<String>>,
    fail_locator: Mutex<bool>,
}

impl DapService for PluginDapMockService {
    fn name(&self) -> &'static str {
        "plugin-dap-mock"
    }
    fn start_session(&self, _: DebugSessionConfig) -> CoreResult<DebugSessionHandle> {
        unreachable!()
    }
    fn stop_session(&self, _: &DebugSessionHandle) -> CoreResult<()> {
        *self.started.lock().unwrap() = None;
        Ok(())
    }
    fn snapshot(&self, id: &str) -> Option<DebugSessionSnapshot> {
        self.started
            .lock()
            .unwrap()
            .clone()
            .filter(|s| s.session_id == id)
    }
    fn plugin_debug_adapters(&self) -> Vec<open_deveco_core::PluginDebugAdapterSpec> {
        vec![open_deveco_core::PluginDebugAdapterSpec {
            plugin_id: "zed.mock".into(),
            adapter_name: "mock-dap".into(),
            schema_path: Some("schemas/dap.json".into()),
        }]
    }
    fn plugin_debug_locators(&self) -> Vec<open_deveco_core::PluginDebugLocatorSpec> {
        vec![open_deveco_core::PluginDebugLocatorSpec {
            plugin_id: "zed.mock".into(),
            locator_name: "mock-loc".into(),
        }]
    }
    fn validate_debug_adapter_config(
        &self,
        _plugin_id: &str,
        _adapter_name: &str,
        config: &str,
    ) -> CoreResult<()> {
        let v: serde_json::Value = serde_json::from_str(config)
            .map_err(|e| open_deveco_core::CoreError::InvalidInput(e.to_string()))?;
        if v.get("program").and_then(|p| p.as_str()).is_none() {
            self.rejected_configs
                .lock()
                .unwrap()
                .push(config.to_owned());
            return Err(open_deveco_core::CoreError::InvalidInput(
                "Missing required field 'program'".into(),
            ));
        }
        Ok(())
    }
    fn plugin_dap_config_to_scenario(
        &self,
        plugin_id: &str,
        config: &open_deveco_core::PluginDebugConfig,
    ) -> CoreResult<open_deveco_core::PluginDebugScenario> {
        Ok(open_deveco_core::PluginDebugScenario {
            plugin_id: plugin_id.to_owned(),
            label: config.label.clone(),
            adapter: config.adapter.clone(),
            build: None,
            config: r#"{"program":"/bin/app"}"#.into(),
            tcp_connection: None,
        })
    }
    fn plugin_dap_locator_scenario(
        &self,
        plugin_id: &str,
        _locator_name: &str,
        _template: &open_deveco_core::PluginTaskTemplate,
        resolved_label: &str,
        debug_adapter_name: &str,
    ) -> CoreResult<Option<open_deveco_core::PluginDebugScenario>> {
        self.locator_adapters
            .lock()
            .unwrap()
            .push(debug_adapter_name.to_owned());
        if *self.fail_locator.lock().unwrap() {
            return Err(open_deveco_core::CoreError::ProcessFailed(
                "Mock locator failure".into(),
            ));
        }
        Ok(Some(open_deveco_core::PluginDebugScenario {
            plugin_id: plugin_id.to_owned(),
            label: resolved_label.to_owned(),
            adapter: debug_adapter_name.to_owned(),
            build: None,
            config: r#"{"program":"/bin/located"}"#.into(),
            tcp_connection: None,
        }))
    }
    fn start_plugin_debug_session(
        &self,
        request: &open_deveco_core::PluginDebugLaunchRequest,
        config: DebugSessionConfig,
    ) -> CoreResult<DebugSessionHandle> {
        let snap = DebugSessionSnapshot {
            session_id: "plugin-dap-1".into(),
            backend: DebugBackendKind::Plugin,
            status: Status::Running,
            breakpoints: config.initial_breakpoints,
            console_lines: vec![format!("[dap] started {}", request.adapter_name)],
            ..Default::default()
        };
        *self.started.lock().unwrap() = Some(snap);
        Ok(DebugSessionHandle {
            session_id: "plugin-dap-1".into(),
        })
    }
}

#[component]
fn PluginDapHarness() -> impl IntoElement {
    crate::theme::apply_ide_theme();
    crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
    crate::plugins::initialize();
    store::seed_plugin_editor();
    pane()
        .child(text(|| {
            store::read_debug(|s| format!("dap-state:{}:{:?}", s.session_id, s.backend))
                .unwrap_or_else(|| "dap-state:idle".into())
        }))
        .child(text(|| {
            store::debug_console_logs()
                .last()
                .map(|line| line.to_string())
                .unwrap_or_default()
        }))
        .child(debug_panel())
}

#[test]
fn plugin_adapters_menu_validates_schema_and_launches_zed_dap_session() -> Result<(), String> {
    let original = app_services();
    let _restore = Restore(original.clone());
    let mock_dap = Arc::new(PluginDapMockService {
        started: Mutex::new(None),
        rejected_configs: Mutex::new(Vec::new()),
        locator_adapters: Mutex::new(Vec::new()),
        fail_locator: Mutex::new(false),
    });
    set_app_services(AppServices {
        dap: mock_dap.clone(),
        ..original
    });

    // Schema validation strictly rejects empty/invalid configs without special-casing `{}`.
    assert!(store::validate_plugin_debug_config("zed.mock", "mock-dap", "{}").is_err());
    assert!(
        store::validate_plugin_debug_config("zed.mock", "mock-dap", r#"{"program":123}"#).is_err()
    );
    let scen = store::resolve_plugin_debug_scenario(
        "zed.mock",
        &open_deveco_core::PluginDebugConfig {
            label: "Run App".into(),
            adapter: "mock-dap".into(),
            request: open_deveco_core::PluginDebugRequest::Launch {
                program: "/bin/app".into(),
                cwd: None,
                args: vec![],
                envs: Default::default(),
            },
            stop_on_entry: None,
        },
    )
    .unwrap();
    assert_eq!(scen.adapter, "mock-dap");

    let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<PluginDapHarness>());
    cfg.environment.os = nsh_core::platform::Os::MacOs;
    cfg.viewport = Size::new(px(1080.), px(460.));
    let mut ui = Headless::start(cfg).unwrap();
    ui.wait_for("id:debugger.plugin_adapters")?;
    ui.press("id:debugger.plugin_adapters")?;
    ui.wait_for("mock-dap (zed.mock)")?;
    ui.wait_for("@locator: mock-loc (zed.mock)")?;
    ui.press("mock-dap (zed.mock)")?;
    ui.wait_for("text:dap-state:plugin-dap-1:Plugin")?;
    assert!(mock_dap.started.lock().unwrap().is_some());

    // Stop active session, then launch via @locator: verify it resolves the matching adapter
    // name ("mock-dap", NOT "mock-loc") off the UI thread.
    ui.press("Stop Debug")?;
    ui.wait_for("text:dap-state:idle")?;
    ui.press("id:debugger.plugin_adapters")?;
    ui.wait_for("@locator: mock-loc (zed.mock)")?;
    ui.press("@locator: mock-loc (zed.mock)")?;
    ui.wait_for("text:dap-state:plugin-dap-1:Plugin")?;
    assert_eq!(
        *mock_dap.locator_adapters.lock().unwrap(),
        vec!["mock-dap".to_owned()]
    );

    // Stop again and verify locator errors surface to UI state instead of being swallowed.
    ui.press("Stop Debug")?;
    ui.wait_for("text:dap-state:idle")?;
    *mock_dap.fail_locator.lock().unwrap() = true;
    ui.press("id:debugger.plugin_adapters")?;
    ui.wait_for("@locator: mock-loc (zed.mock)")?;
    ui.press("@locator: mock-loc (zed.mock)")?;
    ui.wait_for("text:/Mock locator failure/")?;
    Ok(())
}
