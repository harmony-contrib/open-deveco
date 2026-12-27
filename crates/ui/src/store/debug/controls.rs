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
            s.clear_debug_session();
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
        s.clear_debug_session();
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

pub(crate) fn plugin_debug_adapters() -> Vec<PluginDebugAdapterSpec> {
    app_services().dap.plugin_debug_adapters()
}

pub(crate) fn plugin_debug_locators() -> Vec<PluginDebugLocatorSpec> {
    app_services().dap.plugin_debug_locators()
}

#[cfg(test)]
pub(crate) fn validate_plugin_debug_config(
    plugin_id: &str,
    adapter_name: &str,
    config_json: &str,
) -> CoreResult<()> {
    app_services()
        .dap
        .validate_debug_adapter_config(plugin_id, adapter_name, config_json)
}

#[cfg(test)]
pub(crate) fn resolve_plugin_debug_scenario(
    plugin_id: &str,
    config: &PluginDebugConfig,
) -> CoreResult<PluginDebugScenario> {
    app_services()
        .dap
        .plugin_dap_config_to_scenario(plugin_id, config)
}

fn merge_locator_into_request(
    api: &dyn open_deveco_core::DapService,
    build: Option<PluginBuildTaskDefinition>,
    request: &mut PluginDebugLaunchRequest,
) -> CoreResult<()> {
    let Some(PluginBuildTaskDefinition::Template {
        locator_name: Some(locator),
        template,
    }) = build
    else {
        return Ok(());
    };
    let resolved_req = api.plugin_run_dap_locator(&request.plugin_id, &locator, &template)?;
    let raw = if request.config.trim().is_empty() {
        "{}"
    } else {
        &request.config
    };
    let mut parsed: serde_json::Value = serde_json::from_str(raw).map_err(|e| {
        CoreError::InvalidInput(nsh_core::t!("debugger.plugin_scenario_json", error = e))
    })?;
    let Some(obj) = parsed.as_object_mut() else {
        return Err(CoreError::InvalidInput(nsh_core::t!(
            "debugger.plugin_scenario_object"
        )));
    };
    match resolved_req {
        PluginDebugRequest::Launch {
            program,
            cwd,
            args,
            envs,
        } => {
            obj.entry("program".to_owned())
                .or_insert_with(|| serde_json::Value::String(program));
            if let Some(cwd) = cwd {
                obj.entry("cwd".to_owned())
                    .or_insert_with(|| serde_json::Value::String(cwd));
            }
            if !args.is_empty() {
                obj.entry("args".to_owned()).or_insert_with(|| {
                    serde_json::Value::Array(
                        args.into_iter().map(serde_json::Value::String).collect(),
                    )
                });
            }
            if !envs.is_empty() {
                obj.entry("env".to_owned())
                    .or_insert_with(|| serde_json::json!(envs));
            }
        }
        PluginDebugRequest::Attach { process_id } => {
            if let Some(pid) = process_id {
                obj.entry("processId".to_owned())
                    .or_insert_with(|| serde_json::json!(pid));
            }
        }
    }
    request.config = serde_json::to_string(&parsed).map_err(|e| {
        CoreError::InvalidInput(nsh_core::t!("debugger.plugin_config_encode", error = e))
    })?;
    Ok(())
}

fn scenario_to_launch_request(
    api: &dyn open_deveco_core::DapService,
    plugin_id: &str,
    scenario: PluginDebugScenario,
) -> CoreResult<PluginDebugLaunchRequest> {
    let mut request = PluginDebugLaunchRequest {
        plugin_id: plugin_id.to_owned(),
        adapter_name: scenario.adapter,
        label: scenario.label,
        config: scenario.config,
        tcp_connection: scenario.tcp_connection,
        user_installed_path: None,
    };
    merge_locator_into_request(api, scenario.build, &mut request)?;
    Ok(request)
}

fn is_empty_json_object(raw: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(raw)
        .ok()
        .is_some_and(|v| v.as_object().is_some_and(|o| o.is_empty()))
}

fn run_plugin_debug_job<F>(resolve: F)
where
    F: FnOnce(
            &dyn open_deveco_core::DapService,
            &std::path::Path,
        ) -> CoreResult<PluginDebugLaunchRequest>
        + Send
        + 'static,
{
    if debug_active() || build_busy() {
        return;
    }
    let api = app_services().dap;
    let root = current_project_root();
    let config =
        state().with(|s| debug_config(s, String::new(), String::new(), DebuggerType::ArkTs));
    let job = execution::Job::new(Activity::Debug);
    let owner = job.token();
    let cancel = job.token();
    state().update(|s| {
        s.job = Some(job);
        s.open_tool(BottomTab::Debug);
        s.clear_debug_session();
        s.debug_console_logs.clear();
        s.status_message = StatusText::Key("status.debug_progress");
    });
    let job_root = root.clone();
    crate::plugins::background_task(
        move |_| {
            cancel.check().map_err(|e| e.to_string())?;
            let request = resolve(api.as_ref(), &job_root).map_err(|e| e.to_string())?;
            // Skip pre-check only when raw config is `{}` because adapters without
            // `dap-config-to-scenario` synthesize launch params inside `get_dap_binary`,
            // where `start_plugin_debug_session` validates final params against schema.
            if !is_empty_json_object(&request.config) {
                api.validate_debug_adapter_config(
                    &request.plugin_id,
                    &request.adapter_name,
                    &request.config,
                )
                .map_err(|e| e.to_string())?;
            }
            let mut session_config = config;
            session_config.plugin_adapter = Some(request.clone());
            let handle = api
                .start_plugin_debug_session(&request, session_config)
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

pub(crate) fn start_plugin_debug_adapter(plugin_id: &str, adapter_name: &str, label: &str) {
    let plugin_id = plugin_id.to_owned();
    let adapter_name = adapter_name.to_owned();
    let label = label.to_owned();
    let active_file = state().with(|s| {
        s.active_file_index
            .and_then(|idx| s.files.get(idx))
            .map(|f| f.full_path.clone())
    });
    run_plugin_debug_job(move |api, root| {
        let cwd = (!root.as_os_str().is_empty()).then(|| root.to_string_lossy().into_owned());
        let program = active_file
            .as_deref()
            .map(|p| p.to_string_lossy().into_owned())
            .or_else(|| cwd.clone())
            .unwrap_or_default();
        let cfg = PluginDebugConfig {
            label: label.clone(),
            adapter: adapter_name.clone(),
            request: PluginDebugRequest::Launch {
                program,
                cwd,
                args: Vec::new(),
                envs: Default::default(),
            },
            stop_on_entry: None,
        };
        match api.plugin_dap_config_to_scenario(&plugin_id, &cfg) {
            Ok(scenario) => scenario_to_launch_request(api, &plugin_id, scenario),
            Err(CoreError::NotImplemented(_)) => Ok(PluginDebugLaunchRequest {
                plugin_id,
                adapter_name,
                label,
                config: "{}".into(),
                tcp_connection: None,
                user_installed_path: None,
            }),
            Err(CoreError::ProcessFailed(msg))
                if msg.contains("does not export 'dap-config-to-scenario'") =>
            {
                Ok(PluginDebugLaunchRequest {
                    plugin_id,
                    adapter_name,
                    label,
                    config: "{}".into(),
                    tcp_connection: None,
                    user_installed_path: None,
                })
            }
            Err(err) => Err(err),
        }
    });
}

pub(crate) fn start_plugin_debug_locator(plugin_id: &str, locator_name: &str, label: &str) {
    let plugin_id = plugin_id.to_owned();
    let locator_name = locator_name.to_owned();
    let label = label.to_owned();
    run_plugin_debug_job(move |api, root| {
        let template = PluginTaskTemplate {
            label: label.clone(),
            command: String::new(),
            args: Vec::new(),
            env: Default::default(),
            cwd: (!root.as_os_str().is_empty()).then(|| root.to_string_lossy().into_owned()),
        };
        let adapters = api.plugin_debug_adapters();
        let mut candidates = Vec::new();
        for spec in adapters.iter().filter(|a| a.plugin_id == plugin_id) {
            if !candidates.contains(&spec.adapter_name) {
                candidates.push(spec.adapter_name.clone());
            }
        }
        for spec in adapters.iter().filter(|a| a.plugin_id != plugin_id) {
            if !candidates.contains(&spec.adapter_name) {
                candidates.push(spec.adapter_name.clone());
            }
        }
        if candidates.is_empty() {
            return Err(CoreError::InvalidInput(nsh_core::t!(
                "debugger.plugin_locator_no_adapter",
                locator = locator_name
            )));
        }
        let mut last_err = None;
        for adapter_name in candidates {
            match api.plugin_dap_locator_scenario(
                &plugin_id,
                &locator_name,
                &template,
                &label,
                &adapter_name,
            ) {
                Ok(Some(scenario)) => {
                    return scenario_to_launch_request(api, &plugin_id, scenario);
                }
                Ok(None) => {}
                Err(err) => last_err = Some(err),
            }
        }
        Err(last_err.unwrap_or_else(|| {
            CoreError::InvalidInput(nsh_core::t!(
                "debugger.plugin_locator_no_scenario",
                locator = locator_name
            ))
        }))
    });
}
