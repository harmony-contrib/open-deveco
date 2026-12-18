use std::path::PathBuf;
use std::sync::mpsc;

use open_deveco_core::*;

use crate::services::app_services;

use super::*;

pub(crate) fn products() -> Vec<open_deveco_core::ProductSigning> {
    state().with(|s| s.products.clone())
}
pub(crate) fn active_product() -> String {
    state().with(|s| s.product.clone())
}
pub(crate) fn select_product(product: String) {
    state().update(|s| s.product = product);
}
pub(crate) fn apply_signing(settings: &SigningSettings) {
    state().update(|s| {
        s.products = settings.products.clone();
        s.product = settings.selected_product.clone();
    });
}
pub(super) fn active_bundle(s: &IdeState) -> String {
    s.products
        .iter()
        .find(|p| p.name == s.product && !p.bundle.is_empty())
        .map(|p| p.bundle.clone())
        .or_else(|| s.project.bundle_name.clone())
        .unwrap_or_else(|| "com.opendeveco.sample".into())
}

pub fn selected_module_label() -> SharedString {
    state().with(|s| {
        if s.products.len() > 1 {
            format!("{} · {}", active_module_name(&s.selected_module), s.product).into()
        } else {
            s.selected_module.clone()
        }
    })
}

pub(crate) fn run_action_label(key: &'static str) -> SharedString {
    let selected = state().with(|s| s.selected_module.clone());
    let target = active_module_name(&selected);
    format!("{} ‘{target}’", nsh_core::t!(key)).into()
}

fn target_name(target: BuildTarget) -> &'static str {
    match target {
        BuildTarget::Hap => "HAP",
        BuildTarget::Hsp => "HSP",
        BuildTarget::App => "APP",
    }
}

pub fn build_target_label() -> &'static str {
    state().with(|s| target_name(s.selected_target))
}

pub fn cycle_build_target() {
    state().update(|s| {
        s.selected_target = match s.selected_target {
            BuildTarget::Hap => BuildTarget::Hsp,
            _ => BuildTarget::Hap,
        };
        s.status_message = StatusText::Custom(
            format!(
                "{}{}",
                nsh_core::t!("status.target_switched"),
                target_name(s.selected_target)
            )
            .into(),
        );
    });
}

pub fn build_busy() -> bool {
    state().with(|s| s.build_busy)
}

pub fn clear_output_logs() {
    state().update(|s| s.output_logs.clear());
}

pub fn cancel_active_build() {
    if !native::cancel() {
        let _ = app_services().build.cancel_active();
    }
    state().update(|s| {
        s.status_message = StatusText::Key("status.build_cancelling");
    });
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
    state().with(|s| s.status_message.resolve())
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
    let (busy, root, toolchain) =
        state().with(|s| (s.build_busy, s.project.root.clone(), s.toolchain.clone()));
    if busy {
        return;
    }

    state().update(|s| {
        s.build_busy = true;
        s.show_bottom_panel = true;
        s.active_bottom_tab = BottomTab::BuildOutput;
        s.status_message = StatusText::Key("status.syncing");
        push_log(
            s,
            format!("[sync] Starting project sync at {}", root.display()),
        );
    });

    crate::plugins::build_started("sync");
    let (tx, rx) = mpsc::channel();
    *build_rx_slot().lock().unwrap_or_else(|e| e.into_inner()) = Some(rx);
    std::thread::spawn(move || {
        let report = services
            .build
            .run_sync(&root, &toolchain)
            .map_err(|e| e.to_string());
        let _ = tx.send(BuildJobOutcome {
            kind: BuildJobKind::Sync,
            report,
            deploy_note: None,
            started_hilog: false,
            debug_session: None,
        });
    });
}

pub(super) fn active_module_name(selected_module: &str) -> String {
    selected_module
        .split('|')
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("entry")
        .to_owned()
}

pub fn trigger_build() {
    let services = app_services();
    let (busy, root, selected_module, target, toolchain) = state().with(|s| {
        (
            s.build_busy,
            s.project.root.clone(),
            s.selected_module.to_string(),
            s.selected_target,
            s.toolchain.clone(),
        )
    });
    if busy {
        return;
    }

    let module_name = active_module_name(&selected_module);
    state().update(|s| {
        s.build_busy = true;
        s.show_bottom_panel = true;
        s.active_bottom_tab = BottomTab::BuildOutput;
        s.status_message = StatusText::Custom(
            format!(
                "{}{module_name} ({target:?})...",
                nsh_core::t!("status.building")
            )
            .into(),
        );
        push_log(
            s,
            format!("[build] Starting {target:?} build for module '{module_name}'"),
        );
    });

    let product_name = active_product();
    let sign = products()
        .iter()
        .any(|p| p.name == product_name && p.sign_on_build);
    crate::plugins::build_started("build");
    let (tx, rx) = mpsc::channel();
    *build_rx_slot().lock().unwrap_or_else(|e| e.into_inner()) = Some(rx);
    std::thread::spawn(move || {
        let req = BuildRequest {
            workspace_root: root,
            module_name,
            product_name,
            target: Some(target),
            sign,
            toolchain,
        };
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
    let services = app_services();
    let (busy, root, selected_module, target, toolchain, device_id, bundle_name, ability_name) =
        state().with(|s| {
            let module_name = active_module_name(s.selected_module.as_str());
            let ability = s
                .project
                .modules
                .iter()
                .find(|m| m.name == module_name)
                .and_then(|m| m.abilities.first().cloned())
                .unwrap_or_else(|| "EntryAbility".to_owned());
            let bundle = active_bundle(s);
            (
                s.build_busy,
                s.project.root.clone(),
                module_name,
                s.selected_target,
                s.toolchain.clone(),
                s.selected_device_id.clone().unwrap_or_default(),
                bundle,
                ability,
            )
        });
    if busy {
        return;
    }

    state().update(|s| {
        s.build_busy = true;
        s.show_bottom_panel = true;
        s.active_bottom_tab = BottomTab::BuildOutput;
        s.status_message = StatusText::Custom(
            format!(
                "{}{selected_module}...",
                nsh_core::t!("status.running_deploy")
            )
            .into(),
        );
        push_log(
            s,
            format!(
                "[run] Pipeline: build + sign + install + launch ({bundle_name}/{ability_name})"
            ),
        );
    });

    let product_name = active_product();
    crate::plugins::build_started("run");
    let (tx, rx) = mpsc::channel();
    *build_rx_slot().lock().unwrap_or_else(|e| e.into_inner()) = Some(rx);
    std::thread::spawn(move || {
        services.device.configure_toolchain(&toolchain);
        let req = BuildRequest {
            workspace_root: root,
            module_name: selected_module.clone(),
            product_name,
            target: Some(target),
            sign: true,
            toolchain,
        };
        let report = services.build.run_build(&req).map_err(|e| e.to_string());
        let mut deploy_note = None;
        let mut started_hilog = false;

        if let Ok(ref rep) = report
            && rep.success
        {
            if let Some(ref artifact) = rep.artifact {
                let install_res = services
                    .device
                    .install_package(&device_id, &artifact.output_path);
                match install_res {
                    Ok(()) => {
                        let launch_res = services.device.launch_ability(&LaunchConfig {
                            device_id: device_id.clone(),
                            bundle_name: bundle_name.clone(),
                            ability_name: ability_name.clone(),
                            module_name: Some(selected_module.clone()),
                            debug_mode: false,
                        });
                        match launch_res {
                            Ok(_) => {
                                started_hilog =
                                    services.device.start_hilog(&device_id, None).is_ok();
                                deploy_note = Some(Ok(format!(
                                    "Installed & launched {bundle_name}/{ability_name}"
                                )));
                            }
                            Err(err) => {
                                deploy_note = Some(Err(format!("Launch failed: {err}")));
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

        let _ = tx.send(BuildJobOutcome {
            kind: BuildJobKind::Run {
                device_id,
                bundle_name,
                ability_name,
                module_name: selected_module,
            },
            report,
            deploy_note,
            started_hilog,
            debug_session: None,
        });
    });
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
    let streamed = services.build.drain_output();
    let hilogs = services.device.drain_hilog();
    let active_debug_sid = state().with(|s| s.debug_session_id.clone());
    let live_debug_snap = active_debug_sid
        .as_deref()
        .and_then(|sid| services.dap.snapshot(sid));

    let finished = {
        let mut guard = build_rx_slot().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(rx) = guard.as_ref() {
            match rx.try_recv() {
                Ok(outcome) => {
                    *guard = None;
                    Some(outcome)
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    *guard = None;
                    None
                }
                Err(mpsc::TryRecvError::Empty) => None,
            }
        } else {
            None
        }
    };

    if let Some(outcome) = &finished {
        let success = outcome.report.as_ref().is_ok_and(|report| report.success);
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
                    None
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
                    *guard = None;
                    None
                }
                Err(mpsc::TryRecvError::Empty) => None,
            }
        } else {
            None
        }
    };

    let debug_changed = match (&live_debug_snap, state().with(|s| s.debug_snapshot.clone())) {
        (Some(new_s), Some(old_s)) => new_s != &old_s,
        (Some(_), None) => true,
        (None, Some(_)) if active_debug_sid.is_some() => true,
        _ => false,
    };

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
        if let Some(snap) = live_debug_snap {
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
            s.debug_snapshot = Some(snap);
        } else if active_debug_sid.is_some() && s.debug_session_id == active_debug_sid {
            s.debug_session_id = None;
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
            s.ohpm_busy = false;
            if let Ok(mods) = services.project.list_ohpm_modules(&s.project.root) {
                s.ohpm_modules = mods;
                if s.ohpm_selected_module >= s.ohpm_modules.len() {
                    s.ohpm_selected_module = 0;
                }
            }
            match op_out.report {
                Ok(rep) if rep.success => {
                    let msg = format!(
                        "{}: {}",
                        nsh_core::t!("status.ohpm_install_done"),
                        op_out.pkg_name
                    );
                    s.ohpm_notice = Some(msg.clone().into());
                    s.status_message = StatusText::Custom(msg.into());
                    push_log(s, format!("[ohpm] Installed/synced {}", op_out.pkg_name));
                }
                Ok(_) => {
                    let msg = format!(
                        "{}: {}",
                        nsh_core::t!("status.ohpm_install_failed"),
                        op_out.pkg_name
                    );
                    s.ohpm_notice = Some(msg.clone().into());
                    s.status_message = StatusText::Custom(msg.into());
                }
                Err(err) => {
                    let msg = format!(
                        "{}{}",
                        nsh_core::t!("status.ohpm_updated_manifest"),
                        op_out.pkg_name
                    );
                    s.ohpm_notice = Some(format!("{msg} ({err})").into());
                    s.status_message = StatusText::Custom(msg.into());
                    push_log(
                        s,
                        format!("[ohpm] CLI sync note ({}): {err}", op_out.pkg_name),
                    );
                }
            }
        }
        if let Some(outcome) = finished {
            s.build_busy = false;
            match outcome.report {
                Ok(rep) => {
                    if !rep.diagnostics.is_empty() || !rep.success {
                        s.diagnostics = rep.diagnostics;
                    }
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
                                    s.debug_session_id = Some(snap.session_id.clone());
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
                                    s.debug_snapshot = Some(snap);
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
