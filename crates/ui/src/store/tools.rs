//! UI lifecycle of a user-initiated tool. Processes and protocols live in the host.
pub(super) mod coverage;
mod results;
use super::*;
pub(crate) use coverage::coverage_decorations;
pub(super) use coverage::invalidate_coverage;
use open_deveco_core::{
    DebugSessionHandle,
    plugin::{TestRequest, ToolAction, ToolRequest, ToolResult},
};
pub(crate) use results::{has_report, report_panel, test_document_saved};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

#[derive(Default, Clone)]
struct ActiveTool(Option<Arc<AtomicBool>>);

pub(crate) fn tool_running() -> bool {
    crate::projects::local::<ActiveTool>().with(|s| s.0.is_some())
}

pub(crate) fn cancel_tool() {
    crate::projects::local::<ActiveTool>().with(|s| {
        if let Some(token) = &s.0 {
            token.store(true, Ordering::Release);
        }
    });
}

pub(super) fn reset_workspace() {
    cancel_tool();
    crate::projects::local::<ActiveTool>().set(ActiveTool(None));
    results::stop_watch();
}

pub(crate) fn launch_tool(action: ToolAction) {
    launch_operation(action, TestRequest::Run);
}

pub(crate) fn run_coverage(action: ToolAction) {
    launch_operation(action, TestRequest::Coverage);
}

pub(crate) fn discover_tests(action: ToolAction) {
    launch_operation(action, TestRequest::Discover);
}

fn launch_operation(action: ToolAction, operation: TestRequest) {
    start(action, operation, false);
}

fn start(action: ToolAction, operation: TestRequest, refresh: bool) {
    if tool_running() {
        return;
    }
    if action.debugger && state().with(|s| s.live_session_id().is_some() || s.activity().is_some())
    {
        set_status_custom(nsh_core::t!("plugin_tools.stop_first"));
        return;
    }
    if operation == TestRequest::Coverage {
        coverage::begin();
    }
    let services = app_services();
    let workspace = current_project_root();
    let token = Arc::new(AtomicBool::new(false));
    crate::projects::local::<ActiveTool>().set(ActiveTool(Some(token.clone())));
    let request = ToolRequest {
        id: action.id.clone(),
        operation: operation.clone(),
        generation: action.generation,
        workspace: workspace.clone(),
        breakpoints: if action.debugger {
            all_breakpoints()
        } else {
            Vec::new()
        },
        cancelled: token.clone(),
    };
    if action.debugger {
        crate::plugins::debug_event("starting");
    }
    let title = action.title.clone();
    if !refresh {
        set_status_custom(format!(
            "{} · {title}",
            nsh_core::t!("plugin_tools.running")
        ));
    }
    crate::plugins::background_task(
        move |_| services.plugin_tools.run(request),
        move |result| {
            let slot = crate::projects::local::<ActiveTool>();
            let owns_slot = slot.with_untracked(|s| {
                s.0.as_ref()
                    .is_some_and(|running| Arc::ptr_eq(running, &token))
            });
            if owns_slot {
                slot.set(ActiveTool(None));
            }
            let current = owns_slot
                && workspace == current_project_root()
                && current_screen() == AppScreen::Workspace;
            if !current
                || token.load(Ordering::Acquire)
                || app_services().plugins.catalog().generation != action.generation
                || (action.debugger
                    && state().with(|s| s.live_session_id().is_some() || s.activity().is_some()))
            {
                if let Ok(ToolResult::Debug(snapshot)) = result {
                    let dap = app_services().dap;
                    std::thread::spawn(move || {
                        if let Err(error) = dap.stop_session(&DebugSessionHandle {
                            session_id: snapshot.session_id,
                        }) {
                            log::warn!("Cannot release stale debug session: {error}");
                        }
                    });
                }
                if current && action.debugger && state().with(|s| s.live_session_id().is_none()) {
                    crate::plugins::debug_event("stopped");
                }
                if current {
                    results::stop_watch();
                }
                if current && !refresh {
                    set_status_custom(nsh_core::t!("plugin_tools.cancelled"));
                }
                return;
            }
            if refresh {
                // A save must not steal focus or replace another provider's report.
                if results::watching(&action) {
                    match result {
                        Ok(ToolResult::Report(report)) => {
                            results::publish(action, &operation, report)
                        }
                        Err(error) => {
                            results::stop_watch();
                            log::warn!("Test discovery stopped: {error}");
                            set_status_custom(format!(
                                "{} · {error}",
                                nsh_core::t!("plugin_tools.failed")
                            ));
                        }
                        _ => unreachable!("Only Wasm test runners have discovery events"),
                    }
                }
                results::flush_watch();
                return;
            }
            if action.debugger && result.is_err() {
                crate::plugins::debug_event("failed");
            }
            if let Ok(ToolResult::Report(report)) = &result {
                results::publish(action.clone(), &operation, report.clone());
            }
            state().update(|s| {
                let status = if result.is_err() {
                    "plugin_tools.failed"
                } else {
                    "plugins.done"
                };
                s.status_message =
                    StatusText::Custom(format!("{} · {title}", nsh_core::t!(status)).into());
                match result {
                    Ok(ToolResult::Debug(snap)) => {
                        s.open_tool(BottomTab::Debug);
                        s.debug_console_logs =
                            snap.console_lines.iter().cloned().map(Into::into).collect();
                        s.last_paused_location = None;
                        s.record_session(*snap);
                    }
                    Ok(ToolResult::Report(_)) => s.open_tool(BottomTab::Reports),
                    Ok(ToolResult::Output(text)) | Err(text) => {
                        s.open_tool(BottomTab::BuildOutput);
                        push_log(s, format!("[{}] {title}", action.point));
                        for line in text.lines().take(200) {
                            push_log(s, line.chars().take(4096).collect::<String>());
                        }
                    }
                }
            });
            results::flush_watch();
        },
    );
}
