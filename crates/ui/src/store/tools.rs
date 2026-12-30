//! UI lifecycle of a user-initiated tool. Processes and protocols live in the host.
pub(super) mod coverage;
mod results;
use super::*;
pub(super) use coverage::invalidate_coverage;
pub(crate) use coverage::{coverage_decorations, import_report, importing as coverage_importing};
use open_deveco_core::{
    DebugSessionHandle,
    model::developer_tools::ToolConsole,
    plugin::{TestRequest, ToolAction, ToolRequest, ToolResult},
};
pub(crate) use results::{
    coverage_view_visible, has_report, open_coverage_report, report_panel, test_document_saved,
};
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
    results::reset_coverage_view();
    coverage::reset();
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
            let local = action
                .id
                .starts_with(open_deveco_core::model::developer_tools::ExternalTool::PREFIX);
            let grant = local.then(external_tools).and_then(|tools| {
                tools.into_iter().find(|t| {
                    let a = t.action();
                    a.id == action.id && a.generation == action.generation
                })
            });
            if !current
                || token.load(Ordering::Acquire)
                || (local && grant.is_none())
                || (!local && app_services().plugins.catalog().generation != action.generation)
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
            let failed = result.is_err()
                || matches!(&result, Ok(ToolResult::External { success: false, .. }));
            if !failed && grant.as_ref().is_some_and(|tool| tool.synchronize) {
                refresh_workspace_tree();
            }
            if action.debugger && result.is_err() {
                crate::plugins::debug_event("failed");
            }
            if let Ok(ToolResult::Report(report)) = &result {
                results::publish(action.clone(), &operation, report.clone());
            }
            state().update(|s| {
                let status = if failed {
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
                    Ok(ToolResult::External {
                        stdout,
                        stderr,
                        status,
                        ..
                    }) => {
                        if let Some(tool) = grant {
                            external_output(s, tool.console, &title, &status, &stdout, &stderr);
                        }
                    }
                    Err(error) if grant.is_some() => {
                        s.status_message = StatusText::Custom(format!("{title} · {error}").into());
                        if let Some(tool) = grant {
                            external_output(s, tool.console, &title, &error, "", "");
                        }
                    }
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

fn external_output(
    s: &mut IdeState,
    console: ToolConsole,
    title: &str,
    status: &str,
    stdout: &str,
    stderr: &str,
) {
    if !console.show_output {
        return;
    }
    let activate = (console.activate_stdout && !stdout.is_empty())
        || (console.activate_stderr && !stderr.is_empty());
    let lines = std::iter::once(format!("[{title}] {status}")).chain(
        [("stdout", stdout), ("stderr", stderr)]
            .into_iter()
            .flat_map(|(name, stream)| {
                stream.lines().take(200).map(move |line| {
                    format!("[{name}] {}", line.chars().take(4096).collect::<String>())
                })
            }),
    );
    build_output::append_tool(s, lines, activate);
}

#[cfg(test)]
mod external_tests {
    use super::*;
    use build_output::{Page, Rerun, Status};

    #[component]
    fn ExternalStreams() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        let mut policy = ToolConsole {
            show_output: false,
            activate_stdout: false,
            activate_stderr: true,
        };
        state().update(|s| {
            build_output::begin(s, Some(Rerun::Sync), OutputActivation::Show);
            push_log(s, "before");
            external_output(s, policy, "Hidden", "failed", "", "private");
        });
        assert!(!build_output::opened(Page::Tools));
        assert_eq!(build_output::selected(), Page::Sync);
        policy.show_output = true;
        state().update(|s| external_output(s, policy, "Inspect", "ok", "one", ""));
        assert!(build_output::opened(Page::Tools));
        assert_eq!(build_output::selected(), Page::Sync);
        state().update(|s| {
            external_output(s, policy, "Inspect", "failed", "two", "three");
            push_log(s, "after");
        });
        assert_eq!(build_output::selected(), Page::Tools);
        assert_eq!(build_output::summary(Page::Sync).status, Status::Running);
        let lines = |page| {
            build_output::lines(page)
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
        };
        assert_eq!(lines(Page::Sync), ["before", "after"]);
        assert_eq!(
            lines(Page::Tools),
            [
                "[Inspect] ok",
                "[stdout] one",
                "[Inspect] failed",
                "[stdout] two",
                "[stderr] three"
            ]
        );
        build_output::close(Page::Tools);
        assert_eq!(build_output::selected(), Page::Sync);
        policy.activate_stdout = true;
        policy.activate_stderr = false;
        state().update(|s| {
            s.output.finish(true, false, None);
            build_output::begin(s, None, OutputActivation::Show);
            push_log(s, "compiling");
            external_output(s, policy, "Inspect", "ok", "", "warning");
        });
        assert_eq!(build_output::selected(), Page::Build);
        state().update(|s| external_output(s, policy, "Inspect", "ok", "done", ""));
        assert_eq!(build_output::selected(), Page::Tools);
        assert_eq!(build_output::summary(Page::Build).status, Status::Running);
        assert_eq!(lines(Page::Build), ["compiling"]);
        crate::panels::logs_panel()
    }

    #[test]
    fn external_stream_choices_do_not_overwrite_live_build_or_sync() -> Result<(), String> {
        let mut app = nsh_testing::Headless::start(nsh_engine::EngineConfig::new(
            nsh_testing::windowed_root::<ExternalStreams>(),
        ))
        .unwrap();
        app.wait_for("id:build-tab-settings_categories.external_tools")?;
        app.press("id:build-copy")?;
        assert_eq!(
            app.screen().clipboard(),
            Some("[Inspect] ok\n[stderr] warning\n[Inspect] ok\n[stdout] done")
        );
        app.press("id:close-settings_categories.external_tools")?;
        app.wait_for("id:build-tab-toolbar.sync")
    }
}
