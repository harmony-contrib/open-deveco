use std::path::PathBuf;
use std::sync::mpsc;

use open_deveco_core::*;

use crate::services::app_services;

use super::*;

pub(crate) fn run_action_label(key: &'static str) -> SharedString {
    format!("{} ‘{}’", nsh_core::t!(key), selected_module_label()).into()
}

pub fn clear_output_logs() {
    state().update(|s| s.output_logs.clear());
}

pub fn device_summary() -> SharedString {
    state().with(|s| {
        s.devices
            .iter()
            .find(|dev| Some(&dev.id) == s.selected_device_id.as_ref())
            .map(|dev| device_label(&dev.name, &dev.id))
            .unwrap_or_else(|| nsh_core::t!("status.no_device").into())
    })
}

pub fn status_message() -> SharedString {
    if build_busy() {
        return progress_label();
    }
    match debug_controls() {
        DebugControls::Running => nsh_core::t!("status.debug_running").into(),
        DebugControls::Paused => nsh_core::t!("status.debug_paused").into(),
        DebugControls::Connecting => nsh_core::t!("status.debug_progress").into(),
        DebugControls::Idle => state().with(|s| s.status_message.resolve()),
    }
}

pub fn output_logs() -> Vec<SharedString> {
    state().with(|s| s.output_logs.clone())
}

pub fn diagnostics() -> Vec<Diagnostic> {
    state().with(|s| {
        s.native_diagnostics
            .iter()
            .chain(&s.diagnostics)
            .cloned()
            .collect()
    })
}

pub fn preview_state_label() -> SharedString {
    match app_services().preview.state() {
        PreviewState::Stopped => nsh_core::t!("panels.preview_state_stopped").into(),
        PreviewState::Starting => nsh_core::t!("panels.preview_state_starting").into(),
        PreviewState::Running => nsh_core::t!("panels.preview_state_running").into(),
    }
}

pub fn trigger_sync() {
    let services = app_services();
    let req = state().with(|s| configurations::request(s, BuildTask::Build));
    if build_busy() {
        return;
    }

    state().update(|s| {
        s.job = Some(execution::Job::new(Activity::Sync));
        s.show_bottom_panel = true;
        s.active_bottom_tab = BottomTab::BuildOutput;
        s.status_message = StatusText::Key("status.syncing");
        push_log(
            s,
            format!(
                "[sync] Starting project sync at {}",
                req.workspace_root.display()
            ),
        );
    });

    crate::plugins::build_started("sync");
    let (tx, rx) = mpsc::channel();
    *build_rx_slot().lock().unwrap_or_else(|e| e.into_inner()) = Some(rx);
    std::thread::spawn(move || {
        let report = services.build.run_sync_for(&req).map_err(|e| e.to_string());
        let _ = tx.send(BuildJobOutcome {
            kind: BuildJobKind::Sync,
            report,
            deploy_note: None,
            started_hilog: false,
            debug_session: None,
        });
    });
}

pub fn trigger_build() {
    start_task(BuildTask::Build, None);
}
pub fn clean() {
    start_task(BuildTask::Clean, None);
}
pub fn rebuild() {
    start_task(BuildTask::Rebuild, None);
}
pub(crate) fn hot_reload() {
    start_task(BuildTask::HotReload, Some(BuildTarget::Hap));
}

pub fn build_as(target: BuildTarget) {
    start_task(BuildTask::Build, Some(target));
}

fn start_task(task: BuildTask, output: Option<BuildTarget>) {
    if build_busy() {
        return;
    }
    let services = app_services();
    let mut req = state().with(|s| configurations::request(s, task));
    if let Some(target) = output {
        req.target = Some(target);
    }
    let target = req.target.unwrap_or_default();
    let operation = match task {
        BuildTask::HotReload => "hot-reload",
        BuildTask::Build => "build",
        BuildTask::Rebuild => "rebuild",
        BuildTask::Clean => "clean",
    };
    state().update(|s| {
        s.job = Some(execution::Job::new(Activity::Build(task)));
        s.show_bottom_panel = true;
        s.active_bottom_tab = BottomTab::BuildOutput;
        s.status_message = match task {
            BuildTask::HotReload => StatusText::Key("run_config.hot_reload"),
            BuildTask::Clean => StatusText::Key("run_config.clean"),
            BuildTask::Rebuild => StatusText::Key("run_config.rebuild"),
            BuildTask::Build => StatusText::Custom(
                format!(
                    "{}{} ({target:?})…",
                    nsh_core::t!("status.building"),
                    req.module_name
                )
                .into(),
            ),
        };
        push_log(
            s,
            format!(
                "[{operation}] {}@{} · {} · {} · {target:?}",
                req.module_name,
                req.target_name,
                req.product_name,
                req.build_mode.as_str()
            ),
        );
    });
    crate::plugins::build_started(operation);
    let (tx, rx) = mpsc::channel();
    *build_rx_slot().lock().unwrap_or_else(|e| e.into_inner()) = Some(rx);
    std::thread::spawn(move || {
        let report = services.build.run_build(&req).map_err(|e| e.to_string());
        let _ = tx.send(BuildJobOutcome {
            kind: BuildJobKind::Build,
            report,
            deploy_note: None,
            started_hilog: false,
            debug_session: None,
        });
    });
}

pub fn trigger_run() {
    super::debug::deploy(false);
}

pub(super) fn allocate_free_local_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .and_then(|l| l.local_addr())
        .map(|a| a.port())
        .unwrap_or(18765)
}

/// 轮询后台构建流、HiLog 流、DAP 调试快照与异步任务完成状态（UI 线程定时调用）。
pub fn poll_runtime_streams() {
    super::sdk::poll_sdk_events();
    native::poll();
    let services = app_services();
    let mut streamed = services.build.drain_output();
    streamed.extend(services.device.drain_launch_messages());
    let hilogs = services.device.drain_hilog();
    let active_debug_sid = live_session_id();
    let live_debug_snap = active_debug_sid
        .as_deref()
        .and_then(|sid| services.dap.snapshot(sid));

    let mut disconnected = false;
    let finished = {
        let mut guard = build_rx_slot().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(rx) = guard.as_ref() {
            match rx.try_recv() {
                Ok(outcome) => {
                    *guard = None;
                    Some(outcome)
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    disconnected = true;
                    *guard = None;
                    None
                }
                Err(mpsc::TryRecvError::Empty) => None,
            }
        } else {
            None
        }
    };

    let cancelled = cancelling();
    if let Some(outcome) = &finished {
        let success = !cancelled
            && outcome.report.as_ref().is_ok_and(|report| report.success)
            && !matches!(outcome.deploy_note, Some(Err(_)));
        let failed = matches!(outcome.kind, BuildJobKind::Debug { .. })
            && !matches!(outcome.debug_session, Some(Ok(_)));
        crate::plugins::build_finished(success, failed);
        if outcome.report.is_ok() {
            native::prepare(true);
        }
    }
    let ohpm_search_done = {
        let mut guard = ohpm_search_rx_slot()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(rx) = guard.as_ref() {
            match rx.try_recv() {
                Ok(out) => {
                    *guard = None;
                    Some(out)
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    *guard = None;
                    Some(OhpmSearchOutcome {
                        append: false,
                        result: Err(nsh_core::t!("status.task_lost")),
                    })
                }
                Err(mpsc::TryRecvError::Empty) => None,
            }
        } else {
            None
        }
    };

    let ohpm_op_done = {
        let mut guard = ohpm_op_rx_slot().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(rx) = guard.as_ref() {
            match rx.try_recv() {
                Ok(out) => {
                    *guard = None;
                    Some(out)
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    disconnected = true;
                    *guard = None;
                    None
                }
                Err(mpsc::TryRecvError::Empty) => None,
            }
        } else {
            None
        }
    };

    if disconnected {
        let lost = activity();
        if lost != Some(Activity::Packages) {
            crate::plugins::build_finished(false, lost == Some(Activity::Debug));
        }
        state().update(|s| {
            if lost == Some(Activity::Packages) {
                s.ohpm_busy = false;
                s.ohpm_notice = Some(nsh_core::t!("status.task_lost").into());
            }
            s.job = None;
            s.status_message = StatusText::Key("status.task_lost");
            push_log(s, nsh_core::t!("status.task_lost"));
        });
    }
    if let Some(op) = &ohpm_op_done {
        ohpm::sync_open_file_from_disk(&op.manifest);
    }
    let debug_changed =
        active_debug_sid.is_some() && state().with(|s| s.debug_snapshot != live_debug_snap);

    if streamed.is_empty()
        && hilogs.is_empty()
        && finished.is_none()
        && ohpm_search_done.is_none()
        && ohpm_op_done.is_none()
        && !debug_changed
    {
        return;
    }

    let mut jump_to_paused: Option<(PathBuf, u32, u32)> = None;

    state().update(|s| {
        for line in streamed {
            push_log(s, line);
        }
        if !hilogs.is_empty() {
            s.hilog_entries.extend(hilogs);
            if s.hilog_entries.len() > 2000 {
                let overflow = s.hilog_entries.len() - 2000;
                s.hilog_entries.drain(0..overflow);
            }
        }
        if let Some(snap) = live_debug_snap.filter(|_| debug_changed) {
            for line in &snap.console_lines {
                let shared: SharedString = line.clone().into();
                if !s.debug_console_logs.contains(&shared) {
                    s.debug_console_logs.push(shared);
                }
            }
            if matches!(snap.status, DebugSessionStatus::Paused { .. }) {
                if let Some(top) = snap.frames.first() {
                    let loc = (top.file.clone(), top.line);
                    if s.last_paused_location.as_ref() != Some(&loc) {
                        s.last_paused_location = Some(loc);
                        if let Some(ref f) = top.file {
                            jump_to_paused = Some((f.clone(), top.line, top.column));
                        }
                    }
                }
            } else {
                s.last_paused_location = None;
            }
            s.record_session(snap);
        } else if debug_changed && s.live_session_id() == active_debug_sid.as_deref() {
            s.status_message = StatusText::Key("status.debug_stopped");
            s.debug_snapshot = None;
            s.last_paused_location = None;
        }
        if let Some(search_out) = ohpm_search_done {
            s.ohpm_busy = false;
            match search_out.result {
                Ok(res) => {
                    s.ohpm_page = res.page;
                    s.ohpm_pages = res.pages;
                    s.ohpm_total = res.total;
                    if search_out.append {
                        for row in res.rows {
                            if !s.ohpm_results.iter().any(|r| r.name == row.name) {
                                s.ohpm_results.push(row);
                            }
                        }
                    } else {
                        s.ohpm_results = res.rows;
                    }
                    let msg = format!(
                        "{}{} ({}/{})",
                        nsh_core::t!("status.ohpm_search_done"),
                        s.ohpm_total,
                        s.ohpm_page,
                        s.ohpm_pages
                    );
                    s.ohpm_notice = Some(msg.clone().into());
                    s.status_message = StatusText::Custom(msg.into());
                }
                Err(err) => {
                    s.ohpm_notice = Some(err.clone().into());
                    s.status_message = StatusText::Custom(err.into());
                }
            }
        }
        if let Some(op_out) = ohpm_op_done {
            s.job = None;
            s.ohpm_busy = false;
            if let Ok(mods) = services.project.list_ohpm_modules(&s.project.root) {
                s.ohpm_modules = mods;
                if s.ohpm_selected_module >= s.ohpm_modules.len() {
                    s.ohpm_selected_module = 0;
                }
            }
            let msg = if cancelled {
                nsh_core::t!("status.task_stopped")
            } else {
                match op_out.report {
                    Ok(rep) if rep.success => format!(
                        "{}{}",
                        nsh_core::t!("status.ohpm_install_done"),
                        op_out.pkg_name
                    ),
                    result => format!(
                        "{}{} {}",
                        nsh_core::t!("status.ohpm_install_failed"),
                        op_out.pkg_name,
                        result.err().unwrap_or_default()
                    ),
                }
            };
            s.ohpm_notice = Some(msg.clone().into());
            s.status_message = StatusText::Custom(msg.clone().into());
            push_log(s, msg);
        }
        if let Some(outcome) = finished {
            s.job = None;
            if cancelled {
                if let Some(Ok(snapshot)) = outcome.debug_session {
                    let _ = services.dap.stop_session(&DebugSessionHandle {
                        session_id: snapshot.session_id,
                    });
                }
                s.status_message = StatusText::Key("status.task_stopped");
                push_log(s, nsh_core::t!("status.task_stopped"));
                return;
            }
            match outcome.report {
                Ok(rep) => {
                    s.diagnostics = rep.diagnostics;
                    match outcome.kind {
                        BuildJobKind::Sync => {
                            if rep.success {
                                s.status_message = StatusText::Custom(
                                    format!(
                                        "{} ({} ms)",
                                        nsh_core::t!("status.sync_completed"),
                                        rep.elapsed_ms
                                    )
                                    .into(),
                                );
                                push_log(s, format!("[sync] Completed in {} ms", rep.elapsed_ms));
                            } else {
                                s.status_message = StatusText::Key("status.sync_failed");
                                if !s.diagnostics.is_empty() {
                                    s.active_bottom_tab = BottomTab::Problems;
                                }
                            }
                        }
                        BuildJobKind::Build => {
                            if rep.success {
                                if let Some(art) = rep.artifact {
                                    s.status_message = StatusText::Custom(
                                        format!(
                                            "{}{}",
                                            nsh_core::t!("status.built_artifact"),
                                            art.output_path.display()
                                        )
                                        .into(),
                                    );
                                    push_log(
                                        s,
                                        format!(
                                            "[build] Artifact ready (signed={}): {}",
                                            art.signed,
                                            art.output_path.display()
                                        ),
                                    );
                                } else {
                                    s.status_message = StatusText::Custom(
                                        format!(
                                            "{} ({} ms)",
                                            nsh_core::t!("status.build_finished"),
                                            rep.elapsed_ms
                                        )
                                        .into(),
                                    );
                                }
                            } else {
                                s.status_message = StatusText::Key("status.build_failed");
                                if !s.diagnostics.is_empty() {
                                    s.active_bottom_tab = BottomTab::Problems;
                                }
                            }
                        }
                        BuildJobKind::Run {
                            device_id,
                            bundle_name,
                            ability_name,
                            module_name,
                        } => {
                            let _ = (device_id, module_name);
                            match outcome.deploy_note {
                                Some(Ok(msg)) => {
                                    s.status_message = StatusText::Custom(msg.clone().into());
                                    push_log(s, format!("[run] {msg}"));
                                    if outcome.started_hilog {
                                        s.hilog_running = true;
                                        s.active_bottom_tab = BottomTab::HiLog;
                                    }
                                }
                                Some(Err(err)) => {
                                    s.status_message =
                                        StatusText::Custom(format_err_detail(&err).into());
                                    push_log(s, format!("[run] {err}"));
                                }
                                None => {
                                    s.status_message = StatusText::Custom(
                                        format!(
                                            "{}{bundle_name}/{ability_name}",
                                            nsh_core::t!("status.run_aborted")
                                        )
                                        .into(),
                                    );
                                    if !s.diagnostics.is_empty() {
                                        s.active_bottom_tab = BottomTab::Problems;
                                    }
                                }
                            }
                        }
                        BuildJobKind::Debug {
                            device_id,
                            bundle_name,
                            ability_name,
                            module_name,
                        } => {
                            let _ = (device_id, module_name);
                            if outcome.started_hilog {
                                s.hilog_running = true;
                            }
                            match outcome.debug_session {
                                Some(Ok(snap)) => {
                                    for line in &snap.console_lines {
                                        s.debug_console_logs.push(line.clone().into());
                                    }
                                    s.status_message = StatusText::Custom(
                                        format!(
                                            "{}{}",
                                            nsh_core::t!("status.debug_started"),
                                            snap.session_id
                                        )
                                        .into(),
                                    );
                                    s.record_session(snap);
                                    s.active_bottom_tab = BottomTab::Debug;
                                }
                                Some(Err(err)) => {
                                    s.status_message = StatusText::Custom(
                                        format!(
                                            "{}: {}",
                                            nsh_core::t!("status.debug_prefix"),
                                            format_err_detail(&err)
                                        )
                                        .into(),
                                    );
                                    s.debug_console_logs
                                        .push(format!("[dap] Error: {err}").into());
                                    push_log(s, format!("[dap] Debug failed: {err}"));
                                    s.active_bottom_tab = BottomTab::Debug;
                                }
                                None => {
                                    let note = outcome
                                        .deploy_note
                                        .and_then(|r| r.err())
                                        .unwrap_or_else(|| {
                                            format!(
                                                "{}{bundle_name}/{ability_name}",
                                                nsh_core::t!("status.run_aborted")
                                            )
                                        });
                                    s.status_message = StatusText::Custom(note.clone().into());
                                    s.debug_console_logs.push(format!("[dap] {note}").into());
                                    if !s.diagnostics.is_empty() {
                                        s.active_bottom_tab = BottomTab::Problems;
                                    }
                                }
                            }
                        }
                    }
                }
                Err(err) => {
                    s.status_message = StatusText::Custom(
                        format!(
                            "{}{}",
                            nsh_core::t!("status.pipeline_error"),
                            format_err_detail(&err)
                        )
                        .into(),
                    );
                    push_log(s, format!("[build] Error: {err}"));
                }
            }
        }
    });

    if let Some((file, line, col)) = jump_to_paused {
        open_diagnostic_location(file, line, col);
    }
}

pub fn trigger_preview() {
    state().update(|s| {
        s.show_right_panel = true;
        s.active_right_tab = RightPanelTab::Previewer;
        s.preview_revision = s.preview_revision.wrapping_add(1);
    });
}

pub fn trigger_profiler() {
    let services = app_services();
    state().update(|s| {
        s.show_right_panel = true;
        s.active_right_tab = RightPanelTab::Profiler;
        match services.profiler.start_capture(
            s.selected_device_id.as_deref().unwrap_or_default(),
            ProfileSampleKind::Cpu,
        ) {
            Ok(()) => {
                s.status_message = StatusText::Key("status.profiler_capturing");
                push_log(s, "[profiler] CPU capture started");
            }
            Err(err) => {
                s.status_message = StatusText::Custom(
                    format!(
                        "{}: {}",
                        nsh_core::t!("status.profiler_prefix"),
                        format_err_detail(&err)
                    )
                    .into(),
                );
                push_log(s, format!("[profiler] Placeholder: {err}"));
            }
        }
    });
}

pub fn set_status_custom(msg: impl Into<SharedString>) {
    let msg = msg.into();
    state().update(|s| {
        s.status_message = StatusText::Custom(msg);
    });
}

pub fn push_workspace_log(line: impl Into<String>) {
    let line = line.into();
    state().update(|s| push_log(s, line));
}

pub fn diagnostics_counts() -> (usize, usize) {
    state().with(|s| {
        let mut errs = 0usize;
        let mut warns = 0usize;
        for d in &s.diagnostics {
            match d.severity {
                DiagnosticSeverity::Error => errs += 1,
                DiagnosticSeverity::Warning => warns += 1,
                _ => {}
            }
        }
        (errs, warns)
    })
}

pub fn preview_revision() -> u64 {
    state().with(|s| s.preview_revision)
}

pub fn bump_preview_revision() {
    state().update(|s| s.preview_revision = s.preview_revision.wrapping_add(1));
}
