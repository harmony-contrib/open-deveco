use std::path::PathBuf;
use std::sync::mpsc;

use open_deveco_core::*;

use crate::services::app_services;

use super::*;

pub fn trigger_debug() {
    deploy(true);
}

pub(super) fn deploy(debug: bool) {
    if build_busy() || (debug && debug_active()) {
        return;
    }
    let services = app_services();
    let (req, config, device_id, bundle_name, breakpoints) = state().with(|s| {
        (
            configurations::request(s, BuildTask::Build),
            configurations::active(s).clone(),
            s.selected_device_id.clone().unwrap_or_default(),
            s.project.bundle_name.clone().unwrap_or_default(),
            s.breakpoints.clone(),
        )
    });
    let ability_name = if config.specified_ability {
        config.ability_name.clone()
    } else {
        state()
            .with(|s| {
                s.project
                    .modules
                    .iter()
                    .find(|m| m.name == config.module_name)
                    .and_then(|m| m.abilities.first())
                    .cloned()
            })
            .unwrap_or_else(|| config.ability_name.clone())
    };
    let selected_module = config.module_name.clone();
    let install = config.deployment != Deployment::LaunchOnly;
    let launch = config.deployment != Deployment::InstallOnly;
    let error = if install && config.target != BuildTarget::Hap {
        Some("run_config.hap_required")
    } else if debug && !launch {
        Some("run_config.debug_launch")
    } else if launch && (ability_name.trim().is_empty() || bundle_name.is_empty()) {
        Some("run_config.no_ability")
    } else if device_id.is_empty() {
        Some("status.no_hdc_device")
    } else {
        None
    };
    if let Some(key) = error {
        state().update(|s| {
            s.status_message = StatusText::Key(key);
            push_log(s, nsh_core::t!(key));
        });
        return;
    }
    let requests = if install {
        match state().with(configurations::deployment_requests) {
            Ok(reqs) => reqs,
            Err(error) => {
                state().update(|s| {
                    s.status_message = StatusText::Custom(error.clone().into());
                    push_log(s, error);
                });
                return;
            }
        }
    } else {
        Vec::new()
    };
    let job = execution::Job::new(if debug {
        Activity::Debug
    } else {
        Activity::Run
    });
    let cancel = job.token();
    let operation = if debug { "debug" } else { "run" };
    state().update(|s| {
        s.job = Some(job);
        if config.activate_output {
            s.show_bottom_panel = true;
            s.active_bottom_tab = BottomTab::BuildOutput;
        }
        if debug {
            s.debug_snapshot = None;
            s.last_paused_location = None;
            s.debug_console_logs.clear();
        }
        push_log(
            s,
            format!(
                "[{operation}] {} · {} · {bundle_name}/{ability_name}",
                config.name,
                config.build_mode.as_str()
            ),
        );
        s.status_message = StatusText::Custom(
            format!("{}{}…", nsh_core::t!("status.running_deploy"), config.name).into(),
        );
    });
    let installed = nsh_core::t!("run_config.installed");
    let launched = nsh_core::t!("run_config.launched");
    crate::plugins::build_started(operation);
    let (tx, rx) = mpsc::channel();
    *build_rx_slot().lock().unwrap_or_else(|e| e.into_inner()) = Some(rx);
    std::thread::spawn(move || {
        services.device.configure_toolchain(&req.toolchain);
        let mut packages = Vec::new();
        let report = (|| -> CoreResult<BuildReport> {
            let mut combined = BuildReport {
                success: true,
                ..Default::default()
            };
            cancel.check()?;
            if config.sync_before_build && install {
                combined = services.build.run_sync_for(&req)?;
                if !combined.success {
                    return Ok(combined);
                }
            }
            for request in requests {
                cancel.check()?;
                let result = services.build.run_build(&request)?;
                combined.elapsed_ms += result.elapsed_ms;
                combined.logs.extend(result.logs);
                combined.diagnostics.extend(result.diagnostics);
                if !result.success {
                    combined.success = false;
                    combined.artifact = None;
                    break;
                }
                let artifact = result.artifact.ok_or_else(|| {
                    CoreError::ProcessFailed(format!("Missing output for {}", request.module_name))
                })?;
                packages.push(artifact.output_path.clone());
                combined.artifact.get_or_insert(artifact);
            }
            Ok(combined)
        })()
        .map_err(|e| e.to_string());
        let mut started_hilog = false;
        let mut debug_session = None;
        let deploy_note =
            report
                .as_ref()
                .ok()
                .filter(|rep| rep.success)
                .map(|_| -> Result<String, String> {
                    cancel.check().map_err(|e| e.to_string())?;
                    if install {
                        services
                            .device
                            .install_packages(
                                &device_id,
                                &packages,
                                config.replace,
                                &config.install_args,
                            )
                            .map_err(|e| e.to_string())?;
                    }
                    if !launch {
                        return Ok(format!("{installed} {selected_module}"));
                    }
                    cancel.check().map_err(|e| e.to_string())?;
                    let mut launch_args = config.launch_args;
                    for (enabled, flag) in [
                        (config.multi_thread_check, "-R"),
                        (config.enhanced_error, "-E"),
                        (config.sanitizer == Some(Sanitizer::Address), "-C"),
                    ] {
                        if enabled && !launch_args.iter().any(|a| a == flag) {
                            launch_args.push(flag.into());
                        }
                    }
                    let native = config.debugger == DebuggerType::Native;
                    services
                        .device
                        .launch_ability(&LaunchConfig {
                            device_id: device_id.clone(),
                            bundle_name: bundle_name.clone(),
                            ability_name: ability_name.clone(),
                            module_name: Some(selected_module.clone()),
                            debug_mode: debug && !native,
                            auto_webview: config.auto_webview,
                            allow_multiple: config.allow_multiple,
                            launch_args,
                        })
                        .map_err(|e| e.to_string())?;
                    if debug {
                        let root = req.workspace_root;
                        let toolchain = req.toolchain;
                        let mut pid = None;
                        for _ in 0..5 {
                            cancel.check().map_err(|e| e.to_string())?;
                            if let Ok(Some(found)) =
                                services.device.resolve_pid(&device_id, &bundle_name)
                            {
                                pid = Some(found);
                                break;
                            }
                            std::thread::sleep(std::time::Duration::from_millis(350));
                        }
                        let pid_str = pid.map(|p| p.to_string());
                        started_hilog = services
                            .device
                            .start_hilog(&device_id, pid_str.as_deref())
                            .is_ok();

                        let local_port = if native {
                            let port = allocate_free_local_port();
                            services
                                .device
                                .port_forward(
                                    &device_id,
                                    &format!("tcp:{port}"),
                                    &format!("tcp:{}", config.lldb_port),
                                )
                                .map_err(|e| e.to_string())?;
                            Some(port)
                        } else if let Some(p) = pid {
                            let port = allocate_free_local_port();
                            let _ = services.device.port_forward(
                                &device_id,
                                &format!("tcp:{port}"),
                                &format!("ark:{p}@Debugger"),
                            );
                            Some(port)
                        } else {
                            None
                        };

                        let cfg = DebugSessionConfig {
                            device_id: device_id.clone(),
                            bundle_name: bundle_name.clone(),
                            ability_name: Some(ability_name.clone()),
                            enable_native_lldb: native,
                            show_globals: config.show_globals,
                            symbol_directories: config.symbol_directories,
                            lldb_log_packets: config.lldb_log_packets,
                            workspace_root: Some(root),
                            pid,
                            local_debug_port: local_port,
                            toolchain: Some(toolchain),
                            initial_breakpoints: breakpoints,
                        };
                        cancel.check().map_err(|e| e.to_string())?;
                        debug_session = Some(match services.dap.start_session(cfg) {
                            Ok(handle) => Ok(services
                                .dap
                                .snapshot(&handle.session_id)
                                .unwrap_or_else(|| DebugSessionSnapshot {
                                    session_id: handle.session_id,
                                    backend: DebugBackendKind::ArktsDap,
                                    status: DebugSessionStatus::Running,
                                    ..DebugSessionSnapshot::default()
                                })),
                            Err(err) => Err(err.to_string()),
                        });
                    } else {
                        started_hilog = services.device.start_hilog(&device_id, None).is_ok();
                    }
                    Ok(format!("{launched} {bundle_name}/{ability_name}"))
                });
        let kind = if debug {
            BuildJobKind::Debug {
                device_id,
                bundle_name,
                ability_name,
                module_name: selected_module,
            }
        } else {
            BuildJobKind::Run {
                device_id,
                bundle_name,
                ability_name,
                module_name: selected_module,
            }
        };
        let _ = tx.send(BuildJobOutcome {
            kind,
            report,
            deploy_note,
            started_hilog,
            debug_session,
        });
    });
}

pub fn toggle_breakpoint_at_line(line0: u32) {
    let services = app_services();
    let line1 = line0.saturating_add(1);
    state().update(|s| {
        let Some(idx) = s.active_file_index else {
            return;
        };
        let Some(file) = s.files.get(idx).cloned() else {
            return;
        };
        let removed = if let Some(pos) = s
            .breakpoints
            .iter()
            .position(|bp| bp.file == file.full_path && bp.line == line1)
        {
            s.breakpoints.remove(pos);
            true
        } else {
            s.breakpoints.push(SourceBreakpoint {
                file: file.full_path.clone(),
                line: line1,
                condition: None,
                verified: false,
            });
            false
        };

        let file_lines: Vec<u32> = s
            .breakpoints
            .iter()
            .filter(|bp| bp.file == file.full_path)
            .map(|bp| bp.line)
            .collect();

        if let Some(sid) = s.live_session_id()
            && let Ok(applied) = services
                .dap
                .set_breakpoints(sid, &file.full_path, &file_lines)
        {
            s.breakpoints.retain(|bp| bp.file != file.full_path);
            s.breakpoints.extend(applied);
        }

        let msg = if removed {
            format!(
                "{} {}:{line1}",
                nsh_core::t!("status.bp_removed"),
                file.display_name
            )
        } else {
            format!(
                "{} {}:{line1}",
                nsh_core::t!("status.bp_added"),
                file.display_name
            )
        };
        s.status_message = StatusText::Custom(msg.into());
    });
}

pub fn all_breakpoints() -> Vec<SourceBreakpoint> {
    state().with(|s| s.breakpoints.clone())
}

pub fn active_file_breakpoints() -> Vec<u32> {
    state().with(|s| {
        let Some(idx) = s.active_file_index else {
            return Vec::new();
        };
        let Some(file) = s.files.get(idx) else {
            return Vec::new();
        };
        s.breakpoints
            .iter()
            .filter(|bp| bp.file == file.full_path)
            .map(|bp| bp.line)
            .collect()
    })
}

pub fn active_debug_paused_line() -> Option<u32> {
    state().with(|s| {
        let snap = s.debug_snapshot.as_ref()?;
        if !matches!(snap.status, DebugSessionStatus::Paused { .. }) {
            return None;
        }
        let idx = s.active_file_index?;
        let file = s.files.get(idx)?;
        let selected = snap
            .selected_frame_id
            .and_then(|fid| snap.frames.iter().find(|f| f.id == fid))
            .or_else(|| snap.frames.first())?;
        if selected
            .file
            .as_ref()
            .is_some_and(|p| p == &file.full_path || p.ends_with(file.path.as_str()))
        {
            Some(selected.line)
        } else {
            None
        }
    })
}

pub(crate) fn debug_phase() -> Option<&'static str> {
    state().with(|s| {
        Some(match &s.debug_snapshot.as_ref()?.status {
            DebugSessionStatus::Starting => "starting",
            DebugSessionStatus::Running => "running",
            DebugSessionStatus::Paused { .. } => "paused",
            DebugSessionStatus::Stopped => "stopped",
            DebugSessionStatus::Error(_) => "failed",
        })
    })
}

pub fn debug_snapshot() -> Option<DebugSessionSnapshot> {
    state().with(|s| s.debug_snapshot.clone())
}

pub fn debug_console_logs() -> Vec<SharedString> {
    state().with(|s| s.debug_console_logs.clone())
}

pub fn debug_eval_input() -> String {
    state().with(|s| s.debug_eval_input.clone())
}

pub fn set_debug_eval_input(value: String) {
    state().update(|s| s.debug_eval_input = value);
}

pub fn debug_eval_result() -> Option<SharedString> {
    state().with(|s| s.debug_eval_result.clone())
}

pub(super) fn live_session_id() -> Option<String> {
    state().with(|s| s.live_session_id().map(str::to_owned))
}

pub fn debug_continue() {
    let services = app_services();
    if let Some(sid) = live_session_id() {
        if let Err(err) = services.dap.continue_execution(&sid) {
            state().update(|s| s.debug_console_logs.push(format!("[dap] {err}").into()));
        } else {
            poll_runtime_streams();
        }
    }
}

pub fn debug_pause() {
    let services = app_services();
    if let Some(sid) = live_session_id() {
        if let Err(err) = services.dap.pause_execution(&sid) {
            state().update(|s| s.debug_console_logs.push(format!("[dap] {err}").into()));
        } else {
            poll_runtime_streams();
        }
    }
}

pub fn debug_step_over() {
    let services = app_services();
    if let Some(sid) = live_session_id() {
        if let Err(err) = services.dap.step_over(&sid) {
            state().update(|s| s.debug_console_logs.push(format!("[dap] {err}").into()));
        } else {
            poll_runtime_streams();
        }
    }
}

pub fn debug_step_into() {
    let services = app_services();
    if let Some(sid) = live_session_id() {
        if let Err(err) = services.dap.step_into(&sid) {
            state().update(|s| s.debug_console_logs.push(format!("[dap] {err}").into()));
        } else {
            poll_runtime_streams();
        }
    }
}

pub fn debug_step_out() {
    let services = app_services();
    if let Some(sid) = live_session_id() {
        if let Err(err) = services.dap.step_out(&sid) {
            state().update(|s| s.debug_console_logs.push(format!("[dap] {err}").into()));
        } else {
            poll_runtime_streams();
        }
    }
}

pub fn debug_stop() {
    let services = app_services();
    if let Some(sid) = live_session_id()
        && let Err(err) = services
            .dap
            .stop_session(&DebugSessionHandle { session_id: sid })
    {
        state().update(|s| {
            s.status_message = StatusText::Custom(err.to_string().into());
            s.debug_console_logs.push(format!("[dap] {err}").into());
        });
        return;
    }
    state().update(|s| {
        s.debug_snapshot = None;
        s.last_paused_location = None;
        s.status_message = StatusText::Key("status.debug_stopped");
        s.debug_console_logs
            .push("[dap] Debug session stopped".into());
    });
}

pub fn debug_select_frame(frame_id: i64, file: Option<PathBuf>, line: u32, column: u32) {
    let services = app_services();
    if let Some(sid) = live_session_id() {
        let _ = services.dap.select_frame(&sid, frame_id);
        if let Some(snap) = services.dap.snapshot(&sid) {
            state().update(|s| s.record_session(snap));
        }
    }
    if let Some(path) = file {
        open_diagnostic_location(path, line.max(1), column.max(1));
    }
}

pub fn debug_evaluate_expr() {
    let services = app_services();
    let (sid, expr, frame_id) = state().with(|s| {
        (
            s.live_session_id().map(str::to_owned),
            s.debug_eval_input.trim().to_owned(),
            s.debug_snapshot
                .as_ref()
                .and_then(|snap| snap.selected_frame_id),
        )
    });
    if expr.is_empty() {
        return;
    }
    let Some(sid) = sid else {
        state().update(|s| {
            s.debug_eval_result = Some(nsh_core::t!("panels.debug_no_session").into());
        });
        return;
    };
    match services.dap.evaluate(&sid, frame_id, &expr) {
        Ok(res) => {
            state().update(|s| {
                s.debug_eval_result = Some(res.clone().into());
                s.debug_console_logs
                    .push(format!("> {expr} => {res}").into());
            });
        }
        Err(err) => {
            state().update(|s| {
                s.debug_eval_result = Some(format!("{err}").into());
                s.debug_console_logs
                    .push(format!("> {expr} [err] {err}").into());
            });
        }
    }
}
