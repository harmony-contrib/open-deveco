use std::path::PathBuf;
use std::sync::mpsc;

use open_deveco_core::*;

use crate::services::app_services;

use super::*;

pub fn trigger_debug() {
    let services = app_services();
    let (
        busy,
        root,
        selected_module,
        target,
        toolchain,
        device_id,
        bundle_name,
        ability_name,
        breakpoints,
        existing_sid,
    ) = state().with(|s| {
        let module_name = active_module_name(s.selected_module.as_str());
        let ability = s
            .project
            .modules
            .iter()
            .find(|m| m.name == module_name)
            .and_then(|m| m.abilities.first().cloned())
            .unwrap_or_else(|| "EntryAbility".to_owned());
        let bundle = s
            .project
            .bundle_name
            .clone()
            .unwrap_or_else(|| "com.opendeveco.sample".to_owned());
        (
            s.build_busy,
            s.project.root.clone(),
            module_name,
            s.selected_target,
            s.toolchain.clone(),
            s.selected_device_id.clone().unwrap_or_default(),
            bundle,
            ability,
            s.breakpoints.clone(),
            s.debug_session_id.clone(),
        )
    });
    if busy {
        return;
    }
    if let Some(old_sid) = existing_sid {
        let _ = services.dap.stop_session(&DebugSessionHandle {
            session_id: old_sid,
        });
    }

    if device_id.is_empty() {
        state().update(|s| {
            s.show_bottom_panel = true;
            s.active_bottom_tab = BottomTab::Debug;
            s.status_message = StatusText::Key("status.no_hdc_device");
            s.debug_console_logs
                .push("[dap] Aborted: no connected HDC device selected".into());
            push_log(s, "[dap] Aborted: no connected HDC device");
        });
        return;
    }

    state().update(|s| {
        s.build_busy = true;
        s.show_bottom_panel = true;
        s.active_bottom_tab = BottomTab::Debug;
        s.debug_session_id = None;
        s.debug_snapshot = None;
        s.last_paused_location = None;
        s.debug_console_logs.clear();
        s.debug_console_logs.push(
            format!(
                "[dap] Starting debug pipeline ({bundle_name}/{ability_name}, bps={})...",
                breakpoints.len()
            )
            .into(),
        );
        s.status_message = StatusText::Custom(
            format!(
                "{}{selected_module}...",
                nsh_core::t!("status.running_deploy")
            )
            .into(),
        );
    });

    crate::plugins::build_started("debug");
    let (tx, rx) = mpsc::channel();
    *build_rx_slot().lock().unwrap_or_else(|e| e.into_inner()) = Some(rx);
    std::thread::spawn(move || {
        services.device.configure_toolchain(&toolchain);
        let req = BuildRequest {
            workspace_root: root.clone(),
            module_name: selected_module.clone(),
            product_name: "default".to_owned(),
            target: Some(target),
            sign: true,
            toolchain: toolchain.clone(),
        };
        let report = services.build.run_build(&req).map_err(|e| e.to_string());
        let mut deploy_note = None;
        let mut started_hilog = false;
        let mut debug_session = None;

        if let Ok(ref rep) = report {
            if rep.success {
                if let Some(ref artifact) = rep.artifact {
                    match services
                        .device
                        .install_package(&device_id, &artifact.output_path)
                    {
                        Ok(()) => {
                            let launch_res = services.device.launch_ability(&LaunchConfig {
                                device_id: device_id.clone(),
                                bundle_name: bundle_name.clone(),
                                ability_name: ability_name.clone(),
                                module_name: Some(selected_module.clone()),
                                debug_mode: true,
                            });
                            match launch_res {
                                Ok(_) => {
                                    let mut pid = None;
                                    for _ in 0..5 {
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

                                    let local_port = if let Some(p) = pid {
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
                                        enable_native_lldb: false,
                                        workspace_root: Some(root),
                                        pid,
                                        local_debug_port: local_port,
                                        toolchain: Some(toolchain),
                                        initial_breakpoints: breakpoints,
                                    };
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
                                }
                                Err(err) => {
                                    deploy_note = Some(Err(format!("Debug launch failed: {err}")));
                                }
                            }
                        }
                        Err(err) => {
                            deploy_note = Some(Err(format!("Install failed: {err}")));
                        }
                    }
                } else {
                    deploy_note = Some(Err("No artifact found to install".to_owned()));
                }
            }
        }

        let _ = tx.send(BuildJobOutcome {
            kind: BuildJobKind::Debug {
                device_id,
                bundle_name,
                ability_name,
                module_name: selected_module,
            },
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

        if let Some(ref sid) = s.debug_session_id {
            if let Ok(applied) = services
                .dap
                .set_breakpoints(sid, &file.full_path, &file_lines)
            {
                s.breakpoints.retain(|bp| bp.file != file.full_path);
                s.breakpoints.extend(applied);
            }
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

pub fn debug_continue() {
    let services = app_services();
    if let Some(sid) = state().with(|s| s.debug_session_id.clone()) {
        if let Err(err) = services.dap.continue_execution(&sid) {
            state().update(|s| s.debug_console_logs.push(format!("[dap] {err}").into()));
        } else {
            poll_runtime_streams();
        }
    }
}

pub fn debug_pause() {
    let services = app_services();
    if let Some(sid) = state().with(|s| s.debug_session_id.clone()) {
        if let Err(err) = services.dap.pause_execution(&sid) {
            state().update(|s| s.debug_console_logs.push(format!("[dap] {err}").into()));
        } else {
            poll_runtime_streams();
        }
    }
}

pub fn debug_step_over() {
    let services = app_services();
    if let Some(sid) = state().with(|s| s.debug_session_id.clone()) {
        if let Err(err) = services.dap.step_over(&sid) {
            state().update(|s| s.debug_console_logs.push(format!("[dap] {err}").into()));
        } else {
            poll_runtime_streams();
        }
    }
}

pub fn debug_step_into() {
    let services = app_services();
    if let Some(sid) = state().with(|s| s.debug_session_id.clone()) {
        if let Err(err) = services.dap.step_into(&sid) {
            state().update(|s| s.debug_console_logs.push(format!("[dap] {err}").into()));
        } else {
            poll_runtime_streams();
        }
    }
}

pub fn debug_step_out() {
    let services = app_services();
    if let Some(sid) = state().with(|s| s.debug_session_id.clone()) {
        if let Err(err) = services.dap.step_out(&sid) {
            state().update(|s| s.debug_console_logs.push(format!("[dap] {err}").into()));
        } else {
            poll_runtime_streams();
        }
    }
}

pub fn debug_stop() {
    let services = app_services();
    if let Some(sid) = state().with(|s| s.debug_session_id.clone()) {
        let _ = services
            .dap
            .stop_session(&DebugSessionHandle { session_id: sid });
    }
    state().update(|s| {
        s.debug_session_id = None;
        s.debug_snapshot = None;
        s.last_paused_location = None;
        s.status_message = StatusText::Key("status.debug_stopped");
        s.debug_console_logs
            .push("[dap] Debug session stopped".into());
    });
}

pub fn debug_select_frame(frame_id: i64, file: Option<PathBuf>, line: u32, column: u32) {
    let services = app_services();
    if let Some(sid) = state().with(|s| s.debug_session_id.clone()) {
        let _ = services.dap.select_frame(&sid, frame_id);
        if let Some(snap) = services.dap.snapshot(&sid) {
            state().update(|s| s.debug_snapshot = Some(snap));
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
            s.debug_session_id.clone(),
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
