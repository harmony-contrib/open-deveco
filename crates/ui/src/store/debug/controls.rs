use super::*;
use crate::{controls::FloatingMenuItem, icons::Lucide};

pub(crate) fn can_restart() -> bool {
    read_debug(|s| {
        s.capabilities.restart_frame
            && s.frames
                .iter()
                .any(|f| f.can_restart && Some(f.id) == s.selected_frame_id)
    })
    .unwrap_or(false)
}
pub(crate) fn can_jump() -> bool {
    can_resume() && read_debug(|s| s.capabilities.goto_targets).unwrap_or(false)
}
pub(crate) fn restart_frame(frame: i64) {
    dispatch(move |api, id| api.execution_control(id, DebugExecutionControl::RestartFrame(frame)));
}
pub(crate) fn restart_current() {
    if let Some(frame) = read_debug(|s| s.selected_frame_id).flatten() {
        restart_frame(frame)
    }
}
fn run_at(line0: u32, force: Option<bool>) {
    let Some(SourceBreakpoint { file, line, .. }) = line_breakpoint(line0) else {
        return;
    };
    let Some(revision) = read_debug(|s| s.revision) else {
        return;
    };
    let action = match force {
        Some(force) => DebugExecutionControl::RunToCursor { file, line, force },
        None => DebugExecutionControl::SetExecutionPoint { file, line },
    };
    dispatch(move |api, id| {
        if api.snapshot(id).is_some_and(|s| s.revision == revision) {
            api.execution_control(id, action)?;
        }
        Ok(())
    });
}
pub(crate) fn run_to_cursor() {
    run_at(editor_cursor_pos().0.saturating_sub(1), Some(false))
}
pub(crate) fn force_to_cursor() {
    run_at(editor_cursor_pos().0.saturating_sub(1), Some(true))
}
pub(crate) fn jump_to_cursor() {
    run_at(editor_cursor_pos().0.saturating_sub(1), None)
}

pub(crate) fn set_execution_point_to_address(address: String) {
    let address = address.trim().to_owned();
    if address.is_empty() || !can_resume() {
        return;
    }
    let Some(revision) = read_debug(|s| s.revision) else {
        return;
    };
    dispatch(move |api, id| {
        if api.snapshot(id).is_some_and(|s| s.revision == revision) {
            api.execution_control(
                id,
                DebugExecutionControl::SetExecutionPointToAddress {
                    address: address.clone(),
                },
            )?;
        }
        Ok(())
    });
}

pub(crate) fn jump_to_execution_point() -> bool {
    if let Some((file, line, column)) = selected_frame_location() {
        crate::store::open_diagnostic_location(file, line, column);
        return true;
    }
    set_status_custom(nsh_core::t!("debugger.no_source"));
    false
}

pub(crate) fn cursor_floating_menu(line0: u32) -> Vec<FloatingMenuItem> {
    if !can_resume() {
        return vec![];
    }
    let mut items = vec![
        FloatingMenuItem::action(
            Some(Lucide::LocateFixed),
            nsh_core::t!("debugger.cursor"),
            None,
            false,
            move || run_at(line0, Some(false)),
        ),
        FloatingMenuItem::action(
            Some(Lucide::Zap),
            nsh_core::t!("debugger.force_cursor"),
            None,
            false,
            move || run_at(line0, Some(true)),
        ),
    ];
    if can_jump() {
        items.push(FloatingMenuItem::action(
            Some(Lucide::ArrowUpRight),
            nsh_core::t!("debugger.goto"),
            None,
            false,
            move || run_at(line0, None),
        ));
    }
    items
}

pub(crate) fn variable_display() -> VariableDisplayOptions {
    read_debug(|s| s.display).unwrap_or_default()
}
pub(crate) fn toggle_display(field: fn(&mut VariableDisplayOptions) -> &mut bool) {
    dispatch(move |api, id| {
        if let Some(s) = api.snapshot(id) {
            let mut options = s.display;
            let flag = field(&mut options);
            *flag = !*flag;
            api.variable_display(id, options)?;
        }
        Ok(())
    });
}
pub(crate) fn copy_variable_json(parent: i64, variable: DebugVariable, revision: u64) {
    let Some(sid) = live_session_id() else {
        return;
    };
    if variable.variables_reference <= 0 {
        let string = matches!(
            variable.var_type.as_deref(),
            Some("string" | "String" | "std::string")
        ) && !variable.value.starts_with('"');
        let value = if string {
            serde_json::json!(variable.value)
        } else {
            serde_json::from_str(&variable.value)
                .unwrap_or_else(|_| serde_json::json!(variable.value))
        };
        let text = serde_json::to_string_pretty(&value).expect("JSON value");
        crate::store::copy_text_to_clipboard("JSON", text);
        return;
    }
    let api = app_services().dap;
    let id = sid.clone();
    crate::plugins::background_task(
        move |_| {
            if api.snapshot(&id).is_some_and(|s| s.revision == revision) {
                api.variable_json_at(&id, parent, &variable)
                    .map(Some)
                    .map_err(|e| e.to_string())
            } else {
                Ok(None)
            }
        },
        move |result| {
            if live_session_id().as_ref() != Some(&sid) {
                return;
            }
            match result {
                Ok(Some(value)) => crate::store::editor::write_clipboard(value, None),
                Ok(None) => {}
                Err(e) => report_error(e),
            }
        },
    )
}

pub(crate) fn start_preview_debug(request: PreviewRequest) -> CoreResult<()> {
    if debug_active() || build_busy() {
        return Err(CoreError::InvalidInput(nsh_core::t!("debugger.active")));
    }
    let config =
        state().with(|s| debug_config(s, String::new(), String::new(), DebuggerType::ArkTs));
    app_services().preview.start_debug_preview(request, config)
}
pub(crate) fn show_preview_session(target: PreviewDebugTarget) {
    if debug_active() {
        return;
    }
    if let Some(snap) = app_services().dap.snapshot(&target.handle.session_id) {
        state().update(|s| {
            s.open_tool(BottomTab::Debug);
            s.last_paused_location = None;
            s.debug_console_logs.clear();
            s.record_session(snap);
        });
    }
}
pub(crate) fn forget_preview_session(target: PreviewDebugTarget) {
    if live_session_id().as_ref() == Some(&target.handle.session_id) {
        state().update(|s| {
            s.last_paused_location = None;
            s.debug_snapshot = None;
            s.status_message = StatusText::Key("status.debug_stopped");
        });
    }
}

pub(crate) fn launch_native(launch: LaunchJsonImport) {
    if debug_active() || build_busy() {
        return;
    }
    let api = app_services().dap;
    let root = current_project_root();
    let mut config =
        state().with(|s| debug_config(s, String::new(), String::new(), DebuggerType::Native));
    config.initial_breakpoints.retain(|b| {
        matches!(
            b.file.extension().and_then(|s| s.to_str()),
            Some("c" | "cc" | "cxx" | "cpp" | "h" | "hpp" | "hh" | "hxx")
        )
    });
    let job = execution::Job::new(Activity::Debug);
    let owner = job.token();
    let cancel = job.token();
    state().update(|s| {
        s.job = Some(job);
        s.open_tool(BottomTab::Debug);
        s.debug_snapshot = None;
        s.last_paused_location = None;
        s.debug_console_logs.clear();
        s.status_message = StatusText::Key("status.debug_progress");
    });
    crate::plugins::background_task(
        move |_| {
            cancel.check().map_err(|e| e.to_string())?;
            let handle = api
                .launch_native(&launch, config)
                .map_err(|e| e.to_string())?;
            api.snapshot(&handle.session_id)
                .ok_or_else(|| nsh_core::t!("debugger.stopped"))
        },
        move |result| {
            if !owner.owns_job() {
                if let Ok(snap) = result {
                    release(snap.session_id);
                }
                return;
            }
            let cancelled = owner.requested()
                || root != current_project_root()
                || current_screen() != AppScreen::Workspace;
            state().update(|s| s.job = None);
            if cancelled {
                if let Ok(snap) = result {
                    release(snap.session_id);
                }
                set_status_custom(nsh_core::t!("status.task_stopped"));
                return;
            }
            match result {
                Ok(snap) => state().update(|s| {
                    s.status_message = StatusText::Key("status.debug_running");
                    s.record_session(snap);
                }),
                Err(e) => report_error(e),
            }
        },
    );
}
