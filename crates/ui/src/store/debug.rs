use std::path::{Path, PathBuf};

use open_deveco_core::*;

use crate::services::app_services;

use super::*;

#[cfg(test)]
mod capability_tests;
#[cfg(test)]
mod migration_tests;

#[cfg(test)]
pub(crate) fn seed_debug_snapshot(snapshot: DebugSessionSnapshot) {
    state().update(|s| {
        s.watches = snapshot.watches.iter().map(|w| w.name.clone()).collect();
        s.debug_snapshot = Some(snapshot);
    });
}

#[cfg(test)]
pub(crate) fn test_session_config() -> DebugSessionConfig {
    state().with_untracked(|s| {
        debug_config(
            s,
            "dev".into(),
            "com.example.app".into(),
            DebuggerType::ArkTs,
        )
    })
}

#[cfg(test)]
pub(crate) fn seed_breakpoint_migration_fixture(
    root: PathBuf,
    files: Vec<(PathBuf, &str)>,
    points: Vec<SourceBreakpoint>,
    session: Option<DebugSessionSnapshot>,
) {
    let entries: Vec<FileEntry> = files
        .into_iter()
        .map(|(path, content)| FileEntry {
            path: path
                .strip_prefix(&root)
                .unwrap_or(&path)
                .to_string_lossy()
                .into_owned()
                .into(),
            display_name: path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("file.ets")
                .to_owned()
                .into(),
            full_path: path,
            content: Some(content.to_owned().into()),
            language: LanguageId::ArkTs,
            dirty: false,
            pinned: false,
        })
        .collect();
    state().update(|s| {
        *s = IdeState::default();
        s.screen = AppScreen::Workspace;
        s.project.root = root;
        s.preferences.editor_options.smart_keys.smart_indent = false;
        s.preferences.editor_options.smart_keys.paired_brackets = false;
        s.preferences.editor_options.smart_keys.paired_quotes = false;
        s.preferences.editor_options.smart_keys.documentation_stub = false;
        s.open_tabs = (0..entries.len()).collect();
        s.active_file_index = (!entries.is_empty()).then_some(0);
        s.files = entries;
        s.breakpoints = points;
        s.debug_snapshot = session;
    });
}

#[cfg(test)]
pub(crate) fn record_test_session(snapshot: DebugSessionSnapshot) {
    state().update(|s| s.record_session(snapshot));
}
pub(crate) mod sessions;
pub(crate) use sessions as debug_sessions;
mod controls;
pub(crate) use controls::*;

mod view;
pub(crate) use view::*;

fn debug_config(
    s: &IdeState,
    device_id: String,
    bundle_name: String,
    mode: DebuggerType,
) -> DebugSessionConfig {
    let profile = configurations::active(s);
    DebugSessionConfig {
        device_id,
        bundle_name,
        enable_native_lldb: mode == DebuggerType::Native,
        dual_mode: mode == DebuggerType::Dual,
        lldb_remote_port: Some(
            s.preferences
                .developer_tools
                .debugger
                .lldb_port
                .unwrap_or(profile.lldb_port),
        ),
        skip_sdk_scripts: s.preferences.developer_tools.debugger.skip_sdk,
        native_symbol_dirs: profile
            .symbol_directories
            .iter()
            .map(PathBuf::from)
            .collect(),
        show_globals: profile.show_globals,
        lldb_log_packets: profile.lldb_log_packets
            || s.preferences.developer_tools.debugger.log_packets,
        workspace_root: Some(s.project.root.clone()),
        product: Some(profile.product_name.clone()),
        toolchain: Some(s.toolchain.clone()),
        initial_breakpoints: s.breakpoints.clone(),
        native_exceptions: native_exceptions(),
        watches: s.watches.clone(),
        exceptions: s.exceptions,
        ..Default::default()
    }
}

fn start(
    services: &AppServices,
    cfg: DebugSessionConfig,
    missing: &str,
) -> CoreResult<DebugSessionSnapshot> {
    let handle = services.dap.start_session(cfg)?;
    if let Some(snap) = services.dap.snapshot(&handle.session_id) {
        return Ok(snap);
    }
    services.dap.stop_session(&handle)?;
    Err(CoreError::ProcessFailed(missing.into()))
}

pub(crate) fn attach_defaults() -> (String, DebuggerType) {
    state().with(|s| {
        (
            configurations::active_bundle(s),
            configurations::active(s).debugger,
        )
    })
}

pub(crate) fn open_dump(file: PathBuf, symbols: Option<PathBuf>) {
    let mut cfg =
        state().with(|s| debug_config(s, String::new(), String::new(), DebuggerType::Native));
    cfg.core_dump = Some(file);
    cfg.initial_breakpoints.clear();
    cfg.exceptions = ExceptionBreakpoints::None;
    cfg.watches.clear();
    cfg.native_symbol_dirs = symbols.into_iter().collect();
    attach(cfg, None)
}

pub(crate) fn attach_process(device: String, process: DeviceProcessInfo, mode: DebuggerType) {
    let bundle = process
        .bundle_name
        .split(':')
        .next()
        .unwrap_or_default()
        .to_owned();
    let mut cfg = state().with(|s| debug_config(s, device.clone(), bundle, mode));
    cfg.pid = Some(process.pid);
    attach(cfg, Some((device, process)))
}
fn attach(cfg: DebugSessionConfig, target: Option<(String, DeviceProcessInfo)>) {
    if build_busy() || debug_active() {
        return;
    }
    let root = current_project_root();
    let services = app_services();

    let missing = nsh_core::t!("failures.snapshot");
    let job = execution::Job::new(Activity::Debug);
    let owner = job.token();
    let cancel = job.token();
    state().update(|s| {
        sessions::attaching(s, &cfg);
        s.job = Some(job);
        s.debug_snapshot = None;
        s.debug_console_logs.clear();
        s.last_paused_location = None;
        s.reload = None;
        s.open_tool(BottomTab::Debug);
        s.status_message = StatusText::Key("status.debug_progress");
    });
    let stale = nsh_core::t!("attach.stale");
    crate::plugins::background_task(
        move |_| {
            if let Some((device, process)) = target {
                services
                    .device
                    .configure_toolchain(cfg.toolchain.as_ref().unwrap());
                let processes = services
                    .device
                    .list_processes(&device)
                    .map_err(|e| e.to_string())?;
                if !processes.contains(&process) {
                    return Err(stale);
                }
            }
            cancel.check().map_err(|e| e.to_string())?;
            start(&services, cfg, &missing).map_err(|e| e.to_string())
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
                    s.debug_console_logs
                        .extend(snap.console_lines.iter().cloned().map(SharedString::from));
                    s.status_message = StatusText::Custom(
                        format!(
                            "{}{}",
                            nsh_core::t!("status.debug_started"),
                            snap.session_id
                        )
                        .into(),
                    );
                    s.record_session(snap);
                }),
                Err(e) => report_error(e),
            }
        },
    )
}

pub(crate) fn select_debug_engine(native: bool) {
    dispatch(move |d, id| d.select_debug_engine(id, native));
}

pub fn trigger_debug() {
    deploy(true);
}

pub(super) fn deploy(debug: bool) {
    if crate::companion::needs_node() {
        return;
    }
    if super::arkui_x::running() {
        set_status_custom(nsh_core::t!("cross.stop_first"));
        return;
    }
    if build_busy() || run_output::stopping() || (debug && !sessions::can_launch()) {
        return;
    }
    let services = app_services();
    let (req, config, device_id, bundle_name) = state().with(|s| {
        (
            configurations::request(s, BuildTask::Build),
            configurations::active(s).clone(),
            s.selected_device_id.clone().unwrap_or_default(),
            configurations::active_bundle(s),
        )
    });
    if let BuildTarget::ArkUiX(target) = config.target {
        super::arkui_x::run(req, config, target, debug);
        return;
    }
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
        notices::post_in(
            notices::NotificationGroup::Debug,
            notices::Level::Warning,
            nsh_core::t!(key),
            Some(notices::Action::Toolchain),
        );
        state().update(|s| {
            s.status_message = StatusText::Key(key);
            if debug {
                push_log(s, nsh_core::t!(key));
            } else {
                run_output::rejected(s, &config, &nsh_core::t!(key));
            }
        });
        return;
    }
    let mut settings =
        state().with(|s| debug_config(s, device_id.clone(), bundle_name.clone(), config.debugger));
    settings.ability_name = Some(ability_name.clone());
    let requests = if install {
        match state().with(configurations::deployment_requests) {
            Ok(reqs) => reqs,
            Err(error) => {
                notices::post_in(
                    notices::NotificationGroup::Debug,
                    notices::Level::Error,
                    error.clone(),
                    debug.then_some(notices::Action::Output),
                );
                state().update(|s| {
                    s.status_message = StatusText::DebugNotice(error.clone().into());
                    if debug {
                        push_log(s, error);
                    } else {
                        run_output::rejected(s, &config, &error);
                    }
                });
                return;
            }
        }
    } else {
        Vec::new()
    };
    let targets = run_targets();
    if sessions::conflicts(&targets, &bundle_name) {
        let message = nsh_core::t!("run_tabs.debug_conflict");
        notices::post_in(
            notices::NotificationGroup::Debug,
            notices::Level::Warning,
            message.clone(),
            None,
        );
        set_status_custom(message);
        return;
    }
    let reloadable = targets.len() == 1
        && launch
        && install
        && req.build_mode == BuildMode::Debug
        && (!debug || config.debugger != DebuggerType::Native);
    let (job, tx) = execution::Job::channel(if debug {
        Activity::Debug
    } else {
        Activity::Run
    });
    let cancel = job.token();
    let operation = if debug { "debug" } else { "run" };
    let events = (!debug).then(|| {
        run_output::begin(
            &config.name,
            &bundle_name,
            &ability_name,
            config.activate_output,
            !install,
        )
    });
    state().update(|s| {
        if debug {
            sessions::deploying(s, &config, &device_id, &bundle_name);
        }
        s.job = Some(job);
        s.reload = None;
        if debug || install {
            build_output::begin(s, None, config.activate_output);
        }
        if debug {
            s.debug_snapshot = None;
            s.last_paused_location = None;
            s.debug_console_logs.clear();
            push_log(
                s,
                format!(
                    "[debug] {} · {} · {bundle_name}/{ability_name}",
                    config.name,
                    config.build_mode.as_str()
                ),
            );
        }
        s.status_message = StatusText::Custom(
            format!("{}{}…", nsh_core::t!("status.running_deploy"), config.name).into(),
        );
    });
    let missing = nsh_core::t!("failures.snapshot");
    let output = nsh_core::t!("failures.output");
    let no_process = nsh_core::t!("failures.no_process");
    let installed = nsh_core::t!("run_config.installed");
    let launched = nsh_core::t!("run_config.launched");
    let auto_apply = state().with_untracked(super::build::automatic_updates);
    crate::plugins::build_started(operation);
    std::thread::spawn(move || {
        services.device.configure_toolchain(&req.toolchain);
        let mut packages = Vec::new();
        let mut additional = Vec::new();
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
            for (index, request) in requests.into_iter().enumerate() {
                cancel.check()?;
                services.project.validate_syscap(&request, cancel.flag())?;
                cancel.check()?;
                let result = if reloadable {
                    services.build.run_reloadable(&request)?
                } else {
                    services.build.run_build(&request)?
                };
                if index == 0 {
                    combined.reload_ready = result.reload_ready;
                } else {
                    combined.reload_ready &= result.reload_ready;
                }
                combined.append_timings(result.task_timings, result.elapsed_ms);
                combined.logs.extend(result.logs);
                combined.diagnostics.extend(result.diagnostics);
                if !result.success {
                    combined.success = false;
                    combined.artifact = None;
                    break;
                }
                let artifact = result.artifact.ok_or_else(|| {
                    CoreError::ProcessFailed(format!("{output}: {}", request.module_name))
                })?;
                if index != 0 && result.reload_ready {
                    additional.push((request, artifact.output_path.clone()));
                }
                packages.push(artifact.output_path.clone());
                combined.artifact.get_or_insert(artifact);
            }
            Ok(combined)
        })()
        .map_err(|e| e.to_string());
        let mut started_hilog = false;
        let mut launch_pid = None;
        let mut debug_session = None;
        let mut peers = Vec::new();
        let deploy_note =
            report
                .as_ref()
                .ok()
                .filter(|rep| rep.success)
                .map(|_| -> Result<String, String> {
                    let send = |event| {
                        if let Some(tx) = &events {
                            let _ = tx.send(event);
                        }
                    };
                    let message = |id: &str, text: String| {
                        send(run_output::Event::Message(id.to_owned(), text))
                    };
                    let deploy_one = |device_id: &str| -> Result<String, String> {
                        cancel.check().map_err(|e| e.to_string())?;
                        if install {
                            message(device_id, format!("hdc install · {selected_module}"));
                            services
                                .device
                                .install_packages(
                                    device_id,
                                    &packages,
                                    config.replace,
                                    &config.install_args,
                                )
                                .map_err(|e| e.to_string())?;
                            message(device_id, format!("{installed} {selected_module}"));
                        }
                        if !launch {
                            return Ok(format!("{installed} {selected_module}"));
                        }
                        cancel.check().map_err(|e| e.to_string())?;
                        let mut launch_args = config.launch_args.clone();
                        for (enabled, flag) in [
                            (config.multi_thread_check, "-R"),
                            (config.enhanced_error, "-E"),
                            (req.sanitizer == Some(Sanitizer::Address), "-C"),
                        ] {
                            if enabled && !launch_args.iter().any(|a| a == flag) {
                                launch_args.push(flag.into());
                            }
                        }
                        let native = config.debugger == DebuggerType::Native;
                        message(
                            device_id,
                            format!("aa start · {bundle_name}/{ability_name}"),
                        );
                        let output = services
                            .device
                            .launch_ability(&LaunchConfig {
                                device_id: device_id.to_owned(),
                                bundle_name: bundle_name.clone(),
                                ability_name: ability_name.clone(),
                                module_name: Some(selected_module.clone()),
                                debug_mode: debug && !native,
                                auto_webview: config.effective_auto_webview(),
                                allow_multiple: config.allow_multiple,
                                launch_args,
                            })
                            .map_err(|e| e.to_string())?;
                        let note = format!("{launched} {bundle_name}/{ability_name}");
                        if !debug {
                            // aa start succeeded. A PID lookup or HiLog subscription
                            // failure cannot undo a successful device launch.
                            let pid = if targets.len() > 1 {
                                services
                                    .device
                                    .resolve_pid(device_id, &bundle_name)
                                    .inspect_err(|e| message(device_id, e.to_string()))
                                    .ok()
                                    .flatten()
                            } else {
                                None
                            };
                            send(run_output::Event::Launched(device_id.into(), pid));
                            if !output.trim().is_empty() {
                                message(device_id, output.trim().into());
                            }
                            message(device_id, note.clone());
                        }
                        Ok(note)
                    };
                    let deploy_one =
                        |id: &str| deploy_one(id).inspect_err(|e| message(id, e.clone()));
                    if debug && targets.len() > 1 {
                        peers = sessions::deploy_peers(
                            &services,
                            &targets,
                            &settings,
                            &cancel,
                            &deploy_one,
                            &missing,
                            &no_process,
                        );
                    }
                    if !debug && targets.len() > 1 {
                        let mut failed = false;
                        let mut primary_started = false;
                        let mut notes = vec![];
                        // Build and sign once. The checked targets have independent
                        // installation and launch outcomes, even after a peer fails.
                        for group in targets.chunks(8) {
                            std::thread::scope(|scope| {
                                let jobs = group
                                    .iter()
                                    .map(|target| (target, scope.spawn(|| deploy_one(target))))
                                    .collect::<Vec<_>>();
                                for (target, job) in jobs {
                                    let result = job
                                        .join()
                                        .unwrap_or_else(|_| Err(format!("{operation} {target}")));
                                    failed |= result.is_err();
                                    primary_started |=
                                        launch && target == &device_id && result.is_ok();
                                    notes.push(format!(
                                        "{target}: {}",
                                        result.unwrap_or_else(|e| e)
                                    ));
                                }
                            });
                        }
                        // A device-wide HiLog subscription belongs to the primary
                        // device even when another selected target failed.
                        if primary_started && !cancel.requested() {
                            started_hilog = services.device.supports_hilog_sessions()
                                || services
                                    .device
                                    .start_hilog(&device_id, None)
                                    .inspect_err(|e| message(&device_id, format!("[HiLog] {e}")))
                                    .is_ok();
                        }
                        let summary = notes.join("\n");
                        return if failed { Err(summary) } else { Ok(summary) };
                    }
                    let note = deploy_one(&device_id)?;
                    if !launch {
                        return Ok(note);
                    }
                    {
                        let wait = debug || (reloadable && auto_apply);
                        let deadline =
                            std::time::Instant::now() + std::time::Duration::from_secs(5);
                        let pid = loop {
                            cancel.check().map_err(|e| e.to_string())?;
                            match services.device.resolve_pid(&device_id, &bundle_name) {
                                Ok(Some(found)) => break Some(found),
                                Err(e) if debug => return Err(e.to_string()),
                                Err(e) => {
                                    message(&device_id, e.to_string());
                                    break None;
                                }
                                Ok(None) => {}
                            }
                            if !wait || std::time::Instant::now() >= deadline {
                                if debug {
                                    return Err(format!("{no_process}: {bundle_name}"));
                                }
                                break None;
                            }
                            std::thread::sleep(std::time::Duration::from_millis(150));
                        };
                        if let Some(pid) = pid {
                            send(run_output::Event::Launched(device_id.clone(), Some(pid)));
                        }
                        settings.pid = pid;
                        launch_pid = pid;
                    }
                    if debug {
                        cancel.check().map_err(|e| e.to_string())?;
                        let session =
                            start(&services, settings, &missing).map_err(|e| e.to_string());
                        if session.is_ok() && !cancel.requested() {
                            started_hilog = services.device.supports_hilog_sessions()
                                || services.device.start_hilog(&device_id, None).is_ok();
                        }
                        debug_session = Some(session);
                    } else {
                        started_hilog = services.device.supports_hilog_sessions()
                            || services
                                .device
                                .start_hilog(&device_id, None)
                                .inspect_err(|e| message(&device_id, format!("[HiLog] {e}")))
                                .is_ok();
                    }
                    Ok(format!("{launched} {bundle_name}/{ability_name}"))
                });
        let kind = if debug {
            BuildJobKind::Debug {
                peers,
                device_id,
                bundle_name,
                ability_name,
                request: req,
                additional,
                launch_pid,
                profile: config.name,
            }
        } else {
            BuildJobKind::Run {
                device_id,
                bundle_name,
                ability_name,
                request: req,
                additional,
                launch_pid,
                profile: config.name,
            }
        };
        if let Err(orphan) = tx.send(BuildJobOutcome {
            kind,
            report,
            deploy_note,
            started_hilog,
            debug_session,
        }) && let Some(Ok(snapshot)) = orphan.0.debug_session
            && let Err(error) = services.dap.stop_session(&DebugSessionHandle {
                session_id: snapshot.session_id,
            })
        {
            log::warn!("Stopping a detached debug session: {error}");
        }
    });
}

fn normalized_instruction_address(raw: &str) -> Option<String> {
    let raw = raw.trim();
    let digits = raw
        .strip_prefix("0x")
        .or_else(|| raw.strip_prefix("0X"))
        .unwrap_or(raw);
    let value = u64::from_str_radix(digits, 16)
        .ok()
        .filter(|&value| value != 0 && digits.bytes().all(|b| b.is_ascii_hexdigit()))?;
    Some(format!("0x{value:x}"))
}

pub(crate) fn instruction_breakpoint_exists(address: &str) -> bool {
    let Some(address) = normalized_instruction_address(address) else {
        return false;
    };
    all_breakpoints().iter().any(|point| {
        matches!(&point.target, open_deveco_core::BreakpointTarget::Instruction { address: current }
            if normalized_instruction_address(current).as_deref() == Some(address.as_str()))
    })
}

pub(crate) fn toggle_instruction_breakpoint(address: &str) {
    let Some(address) = normalized_instruction_address(address) else {
        return;
    };
    let mut points = all_breakpoints();
    let existing = points.iter().position(|point| {
        matches!(&point.target, open_deveco_core::BreakpointTarget::Instruction { address: current }
            if normalized_instruction_address(current).as_deref() == Some(address.as_str()))
    });
    if let Some(index) = existing {
        points.remove(index);
    } else {
        points.push(SourceBreakpoint {
            target: open_deveco_core::BreakpointTarget::Instruction {
                address: address.clone(),
            },
            line: 0,
            enabled: true,
            ..Default::default()
        });
    }
    update_breakpoints(points, None);
}

pub fn toggle_breakpoint_at_line(line0: u32) {
    let Some(point) = line_breakpoint(line0) else {
        return;
    };
    let mut points = all_breakpoints();
    let removed = points.iter().any(|p| p.same_location(&point));
    if removed {
        points.retain(|p| !p.same_location(&point))
    } else {
        points.push(point.clone())
    }
    update_breakpoints(points, None);
    let msg = if removed {
        nsh_core::t!("status.bp_removed")
    } else {
        nsh_core::t!("status.bp_added")
    };
    state().update(|s| {
        s.status_message =
            StatusText::Custom(format!("{msg} {}:{}", point.file.display(), point.line).into())
    });
}

pub(super) fn same_source_path(a: &Path, b: &Path) -> bool {
    a == b
        || open_deveco_core::path::normalize_workspace_path(a)
            == open_deveco_core::path::normalize_workspace_path(b)
}

pub(crate) fn line_breakpoint(line0: u32) -> Option<SourceBreakpoint> {
    state().with(|s| {
        let file = &s.files.get(s.active_file_index?)?.full_path;
        let line = line0.saturating_add(1);
        Some(
            s.breakpoints
                .iter()
                .find(|p| {
                    same_source_path(&p.file, file)
                        && p.line == line
                        && p.column.is_none()
                        && matches!(p.target, open_deveco_core::BreakpointTarget::Source)
                })
                .cloned()
                .unwrap_or_else(|| SourceBreakpoint {
                    file: file.clone(),
                    line,
                    ..Default::default()
                }),
        )
    })
}

// A paused adapter can publish its capabilities before stackTrace has
// returned a usable frame. Frame IDs and thread IDs may legitimately be 0.
fn frame_supports(check: impl FnOnce(&DebugCapabilities) -> bool) -> bool {
    can_resume()
        && read_debug(|s| {
            s.active_thread_id.is_some() && s.selected_frame_id.is_some() && check(&s.capabilities)
        })
        .unwrap_or(false)
}

pub(crate) fn can_smart_step() -> bool {
    frame_supports(|caps| caps.supports_step_in_targets)
}

pub(crate) fn can_watch_data() -> bool {
    frame_supports(|caps| caps.supports_data_breakpoints)
}

/// Outside a session the dialog edits preferences for the next launch.
pub(crate) fn supports_exceptions(mode: ExceptionBreakpoints) -> bool {
    mode == ExceptionBreakpoints::None
        || !debug_active()
        || read_debug(|s| !s.offline && s.capabilities.supports_exceptions(mode)).unwrap_or(false)
}

pub(crate) fn displayed_exceptions() -> ExceptionBreakpoints {
    if debug_active() {
        read_debug(|s| s.exception_mode).unwrap_or_default()
    } else {
        exceptions()
    }
}

pub(crate) fn exceptions() -> ExceptionBreakpoints {
    state().with(|s| s.exceptions)
}

pub(crate) fn native_exceptions() -> (bool, bool) {
    state().with(|s| s.native_exceptions)
}

pub(super) fn snapshot_from_state(s: &IdeState) -> DebugBreakpoints {
    DebugBreakpoints {
        breakpoints: s.breakpoints.clone(),
        exceptions: s.exceptions,
        native_exceptions: s.native_exceptions,
    }
}

pub(super) fn clear_dangling_dependencies(points: &mut [SourceBreakpoint]) -> bool {
    let mut changed = false;
    let valid_lines: std::collections::HashSet<(PathBuf, u32)> = points
        .iter()
        .filter(|p| matches!(p.target, BreakpointTarget::Source) && p.column.is_none())
        .map(|p| {
            (
                open_deveco_core::path::normalize_workspace_path(&p.file),
                p.line,
            )
        })
        .collect();
    for point in points {
        if let Some((dep_file, dep_line)) = &point.after
            && !valid_lines.contains(&(
                open_deveco_core::path::normalize_workspace_path(dep_file),
                *dep_line,
            ))
        {
            point.after = None;
            changed = true;
        }
    }
    changed
}

pub(super) fn source_file_exists_in(files: &[FileEntry], path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && (files.iter().any(|f| same_source_path(&f.full_path, path))
            || (path.is_absolute() && path.is_file()))
}

pub(crate) fn source_file_present(path: &Path) -> bool {
    state().with_untracked(|s| source_file_exists_in(&s.files, path))
}

fn reconcile_breakpoints(
    files: &[FileEntry],
    points: &mut Vec<SourceBreakpoint>,
) -> (Vec<PathBuf>, bool) {
    let mut missing = Vec::new();
    points.retain(|bp| {
        if !matches!(bp.target, BreakpointTarget::Source) {
            return true;
        }
        if source_file_exists_in(files, &bp.file) {
            return true;
        }
        if !missing.contains(&bp.file) {
            missing.push(bp.file.clone());
        }
        false
    });
    let deps_cleared = clear_dangling_dependencies(points);
    let changed = !missing.is_empty() || deps_cleared;
    (missing, changed)
}

pub(super) fn reconcile_loaded_breakpoints(
    files: &[FileEntry],
    data: &mut DebugBreakpoints,
) -> (Vec<PathBuf>, bool) {
    let mut deduped = Vec::with_capacity(data.breakpoints.len());
    let mut normalized = false;
    for mut bp in std::mem::take(&mut data.breakpoints) {
        if bp.verified {
            bp.verified = false;
        }
        if deduped
            .iter()
            .any(|existing: &SourceBreakpoint| existing.same_location(&bp))
        {
            normalized = true;
            continue;
        }
        deduped.push(bp);
    }
    data.breakpoints = deduped;
    let (missing, pruned) = reconcile_breakpoints(files, &mut data.breakpoints);
    (missing, pruned || normalized)
}

pub(super) fn missing_breakpoints_message(root: &Path, missing_files: &[PathBuf]) -> String {
    let names: Vec<String> = missing_files
        .iter()
        .map(|path| {
            open_deveco_core::path::to_posix_rel_path(root, path)
                .unwrap_or_else(|| path.display().to_string())
        })
        .collect();
    let files = if names.len() > 5 {
        format!("{}, … (+{})", names[..5].join(", "), names.len() - 5)
    } else {
        names.join(", ")
    };
    nsh_core::t!(
        "debugger.pruned_missing_files",
        count = missing_files.len(),
        files = files
    )
}

pub(super) fn reconcile_live_breakpoints(
    s: &mut IdeState,
) -> Option<(Vec<PathBuf>, DebugBreakpoints)> {
    let (missing, _) = reconcile_breakpoints(&s.files, &mut s.breakpoints);
    if missing.is_empty() {
        return None;
    }
    let msg = missing_breakpoints_message(&s.project.root, &missing);
    push_log(s, format!("[dap] {msg}"));
    Some((missing, snapshot_from_state(s)))
}

pub(super) fn notify_pruned_breakpoints(root: &Path, missing_files: &[PathBuf]) {
    if missing_files.is_empty() || nsh_core::element::try_global::<()>().is_none() {
        return;
    }
    let msg = missing_breakpoints_message(root, missing_files);
    notices::post_in(
        notices::NotificationGroup::Debug,
        notices::Level::Warning,
        msg,
        None,
    );
}

pub(super) fn clear_removed_file_breakpoints_in_session(removed_files: Vec<PathBuf>) {
    if removed_files.is_empty() {
        return;
    }
    dispatch(move |dap, sid| {
        for path in &removed_files {
            dap.set_source_breakpoints(sid, path, &[])?;
        }
        Ok(())
    });
}

pub(super) fn persist_breakpoints_result(
    root: &std::path::Path,
    data: &DebugBreakpoints,
) -> Option<String> {
    if root.as_os_str().is_empty() {
        return None;
    }
    match app_services().project.save_breakpoints(root, data) {
        Ok(()) | Err(CoreError::NotImplemented(_)) => None,
        Err(err) => {
            log::warn!("Could not save breakpoints: {err}");
            Some(err.to_string())
        }
    }
}

pub(super) fn persist_breakpoints_for(root: &std::path::Path, data: &DebugBreakpoints) {
    if let Some(err) = persist_breakpoints_result(root, data) {
        report_error(err);
    }
}

/// A line-only edit must not apply a preference from a different engine.
/// An explicit choice may retry a mode already saved but rejected on the wire.
pub(crate) fn update_breakpoints(
    points: Vec<SourceBreakpoint>,
    mode: Option<ExceptionBreakpoints>,
) {
    commit_breakpoints(points, mode, None);
}

fn sync_dap_source_breakpoints(
    dap: &dyn DapService,
    sid: &str,
    old: &[SourceBreakpoint],
    new: &[SourceBreakpoint],
) -> CoreResult<()> {
    let paths: std::collections::BTreeSet<&Path> =
        old.iter().chain(new).map(|p| p.file.as_path()).collect();
    for path in paths {
        let group: Vec<SourceBreakpoint> = new
            .iter()
            .filter(|p| p.file.as_path() == path)
            .cloned()
            .collect();
        if !old
            .iter()
            .filter(|p| p.file.as_path() == path)
            .eq(group.iter())
        {
            dap.set_source_breakpoints(sid, path, &group)?;
        }
    }
    Ok(())
}

pub(crate) fn commit_breakpoints(
    points: Vec<SourceBreakpoint>,
    mode: Option<ExceptionBreakpoints>,
    native: Option<(bool, bool)>,
) {
    let mode = mode.filter(|&value| supports_exceptions(value));
    let old = all_breakpoints();
    let old_native = native_exceptions();
    let native_change = native.filter(|&value| value != old_native);
    if old == points && mode.is_none() && native_change.is_none() {
        return;
    }
    let change = mode.filter(|&value| value != displayed_exceptions());
    let mut to_save = None;
    state().update(|s| {
        s.breakpoints = points.clone();
        if let Some(mode) = mode {
            s.exceptions = mode;
        }
        if let Some(filters) = native_change {
            s.native_exceptions = filters;
        }
        to_save = Some((s.project.root.clone(), snapshot_from_state(s)));
    });
    if let Some((root, data)) = to_save {
        persist_breakpoints_for(&root, &data);
    }
    let has_native_session = native_change.is_some()
        && read_debug(|s| s.backend == DebugBackendKind::LldbDap || s.peer_status.is_some())
            .unwrap_or(false);
    dispatch(move |dap, sid| {
        sync_dap_source_breakpoints(dap, sid, &old, &points)?;
        if let Some(mode) = change {
            dap.set_exception_breakpoints(sid, mode)?;
        }
        if has_native_session && let Some((caught, thrown)) = native_change {
            dap.set_native_exceptions(sid, caught, thrown)?;
        }
        Ok(())
    });
}

#[derive(Clone)]
pub(super) struct BreakpointEditSync {
    root: PathBuf,
    data: DebugBreakpoints,
    before: Vec<SourceBreakpoint>,
    after: Vec<SourceBreakpoint>,
    removed_notice: Option<String>,
}

const LINE_MATCH_MIN_PERMILLE: u32 = 600;
const LINE_SIMILARITY_MAX_CHARS: usize = 160;
const HUNK_ALIGN_MAX_CELLS: usize = 1024;
const MAX_REMOVED_LINE_SNAPSHOTS: usize = 32;

struct MigrationHunk {
    before_start: u32,
    before_end: u32,
    after_start: u32,
    after_len: u32,
    line_map: Option<Vec<Option<u32>>>,
}

struct LineMigration {
    whole_cleared: bool,
    hunks: Vec<MigrationHunk>,
}

fn normalized_line_tokens(line: &str) -> Vec<char> {
    let alnum: Vec<char> = line
        .chars()
        .filter(|c| c.is_alphanumeric() || *c == '_')
        .take(LINE_SIMILARITY_MAX_CHARS)
        .collect();
    if !alnum.is_empty() {
        return alnum;
    }
    line.chars()
        .filter(|c| !c.is_whitespace())
        .take(LINE_SIMILARITY_MAX_CHARS)
        .collect()
}

fn line_similarity_permille(a: &str, b: &str) -> u32 {
    let has_alnum_a = a.chars().any(|c| c.is_alphanumeric() || c == '_');
    let has_alnum_b = b.chars().any(|c| c.is_alphanumeric() || c == '_');
    if has_alnum_a != has_alnum_b {
        return 0;
    }
    let lhs = normalized_line_tokens(a);
    let rhs = normalized_line_tokens(b);
    if lhs.is_empty() || rhs.is_empty() {
        return 0;
    }
    let mut prev = vec![0usize; rhs.len() + 1];
    let mut curr = vec![0usize; rhs.len() + 1];
    for &ch_a in &lhs {
        curr.fill(0);
        for (j, &ch_b) in rhs.iter().enumerate() {
            curr[j + 1] = if ch_a == ch_b {
                prev[j] + 1
            } else {
                prev[j + 1].max(curr[j])
            };
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    let lcs = prev[rhs.len()];
    ((lcs * 2000) / (lhs.len() + rhs.len())) as u32
}

fn align_replace_hunk(before_lines: &[&str], after_lines: &[&str]) -> Vec<Option<u32>> {
    let m = before_lines.len();
    let n = after_lines.len();
    if m * n > HUNK_ALIGN_MAX_CELLS {
        return (0..m)
            .map(|i| if i < n { Some(i as u32) } else { None })
            .collect();
    }
    let cols = n + 1;
    let mut dp = vec![0u64; (m + 1) * cols];
    for i in (0..m).rev() {
        for j in (0..n).rev() {
            let skip = dp[(i + 1) * cols + j].max(dp[i * cols + (j + 1)]);
            let sim = line_similarity_permille(before_lines[i], after_lines[j]);
            let best = if sim >= LINE_MATCH_MIN_PERMILLE {
                skip.max(u64::from(sim) + dp[(i + 1) * cols + (j + 1)])
            } else {
                skip
            };
            dp[i * cols + j] = best;
        }
    }
    let mut mapping = vec![None; m];
    let mut i = 0usize;
    let mut j = 0usize;
    while i < m && j < n {
        let cur = dp[i * cols + j];
        let sim = line_similarity_permille(before_lines[i], after_lines[j]);
        if sim >= LINE_MATCH_MIN_PERMILLE && cur == u64::from(sim) + dp[(i + 1) * cols + (j + 1)] {
            mapping[i] = Some(j as u32);
            i += 1;
            j += 1;
        } else if dp[(i + 1) * cols + j] >= dp[i * cols + (j + 1)] {
            i += 1;
        } else {
            j += 1;
        }
    }
    mapping
}

impl LineMigration {
    fn new(old: &str, new: &str) -> Self {
        if new.is_empty() && !old.is_empty() {
            return Self {
                whole_cleared: true,
                hunks: Vec::new(),
            };
        }
        let old_lines: Vec<&str> = old
            .split('\n')
            .map(|l| l.strip_suffix('\r').unwrap_or(l))
            .collect();
        let new_lines: Vec<&str> = new
            .split('\n')
            .map(|l| l.strip_suffix('\r').unwrap_or(l))
            .collect();
        let mut input = imara_diff::InternedInput::default();
        input.update_before(old_lines.iter().copied());
        input.update_after(new_lines.iter().copied());
        let mut diff = imara_diff::Diff::compute(imara_diff::Algorithm::Histogram, &input);
        diff.postprocess_lines(&input);
        let hunks = diff
            .hunks()
            .map(|hunk| {
                let len_b = hunk.before.end.saturating_sub(hunk.before.start);
                let len_a = hunk.after.end.saturating_sub(hunk.after.start);
                let line_map = if len_b > 1 && len_a > 0 {
                    let map = align_replace_hunk(
                        &old_lines[hunk.before.start as usize..hunk.before.end as usize],
                        &new_lines[hunk.after.start as usize..hunk.after.end as usize],
                    );
                    if len_b != len_a || map.iter().any(Option::is_some) {
                        Some(map)
                    } else {
                        None
                    }
                } else {
                    None
                };
                MigrationHunk {
                    before_start: hunk.before.start,
                    before_end: hunk.before.end,
                    after_start: hunk.after.start,
                    after_len: len_a,
                    line_map,
                }
            })
            .collect();
        Self {
            whole_cleared: false,
            hunks,
        }
    }

    fn remap(&self, line1: u32) -> Option<u32> {
        if self.whole_cleared {
            return None;
        }
        let line0 = line1.saturating_sub(1);
        let mut delta: i64 = 0;
        for hunk in &self.hunks {
            if line0 < hunk.before_start {
                return Some(((i64::from(line0) + delta).max(0) as u32) + 1);
            }
            let before_len = hunk.before_end.saturating_sub(hunk.before_start);
            if line0 < hunk.before_end {
                if hunk.after_len == 0 {
                    return None;
                }
                if before_len == 1 {
                    return Some(hunk.after_start + 1);
                }
                let offset = (line0 - hunk.before_start) as usize;
                if let Some(map) = &hunk.line_map {
                    return map
                        .get(offset)
                        .copied()
                        .flatten()
                        .map(|mapped| hunk.after_start + mapped + 1);
                }
                return Some(hunk.after_start + offset as u32 + 1);
            }
            delta += i64::from(hunk.after_len) - i64::from(before_len);
        }
        Some(((i64::from(line0) + delta).max(0) as u32) + 1)
    }
}

fn has_breakpoints_for_path(s: &IdeState, path: &Path) -> bool {
    s.breakpoints.iter().any(|bp| {
        (matches!(bp.target, BreakpointTarget::Source) && same_source_path(&bp.file, path))
            || bp
                .after
                .as_ref()
                .is_some_and(|(dep_file, _)| same_source_path(dep_file, path))
    }) || s
        .removed_line_breakpoints
        .iter()
        .any(|snap| same_source_path(&snap.path, path))
}

fn deleted_line_breakpoints_message(path: &Path, count: usize) -> String {
    let file = path
        .file_name()
        .and_then(|name| name.to_str())
        .map(str::to_owned)
        .unwrap_or_else(|| path.display().to_string());
    if nsh_core::element::try_global::<()>().is_some() {
        nsh_core::t!("debugger.removed_deleted_lines", count = count, file = file)
    } else {
        crate::i18n::startup_message(
            crate::i18n::LanguageOption::En,
            "debugger.removed_deleted_lines",
        )
        .replace("%{count}", &count.to_string())
        .replace("%{file}", &file)
    }
}

pub(super) fn migrate_breakpoints_on_edit(
    s: &mut IdeState,
    path: &Path,
    old: &str,
    new: &str,
    allow_tombstones: bool,
) -> Option<BreakpointEditSync> {
    if !allow_tombstones {
        s.removed_line_breakpoints
            .retain(|snap| !same_source_path(&snap.path, path));
    }
    if old == new || !has_breakpoints_for_path(s, path) {
        return None;
    }
    let restored = if allow_tombstones {
        s.removed_line_breakpoints
            .iter()
            .rposition(|snap| {
                same_source_path(&snap.path, path) && snap.restores_to.as_str() == new
            })
            .map(|idx| s.removed_line_breakpoints.remove(idx))
    } else {
        None
    };

    let migration = LineMigration::new(old, new);
    let mut next = Vec::with_capacity(
        s.breakpoints.len() + restored.as_ref().map_or(0, |snap| snap.points.len()),
    );
    let mut removed_now = Vec::new();
    for bp in &s.breakpoints {
        let mut updated = bp.clone();
        let is_target_source = matches!(updated.target, BreakpointTarget::Source)
            && same_source_path(&updated.file, path);
        if is_target_source {
            let Some(new_line) = migration.remap(updated.line) else {
                removed_now.push(bp.clone());
                continue;
            };
            if new_line != updated.line {
                updated.line = new_line;
                updated.verified = false;
            }
        }
        if let Some((dep_file, dep_line)) = updated.after.as_mut()
            && same_source_path(dep_file, path)
        {
            if let Some(new_dep) = migration.remap(*dep_line) {
                *dep_line = new_dep;
            } else {
                updated.after = None;
            }
        }
        next.push(updated);
    }
    if let Some(snap) = restored {
        for point in snap.points {
            if !next.iter().any(|existing| existing.same_location(&point)) {
                next.push(point);
            }
        }
    }
    clear_dangling_dependencies(&mut next);

    if allow_tombstones && !removed_now.is_empty() {
        s.removed_line_breakpoints.push(RemovedBreakpointSnapshot {
            path: path.to_path_buf(),
            restores_to: SharedString::from(old.to_owned()),
            points: removed_now.clone(),
        });
        if s.removed_line_breakpoints.len() > MAX_REMOVED_LINE_SNAPSHOTS {
            s.removed_line_breakpoints.remove(0);
        }
    }

    if next == s.breakpoints {
        return None;
    }

    let before = std::mem::replace(&mut s.breakpoints, next);
    let after = s.breakpoints.clone();
    let removed_notice = if removed_now.is_empty() {
        None
    } else {
        let msg = deleted_line_breakpoints_message(path, removed_now.len());
        let prefixed = format!("[dap] {msg}");
        push_log(s, prefixed.clone());
        s.debug_console_logs.push(prefixed.into());
        s.status_message = StatusText::DebugNotice(msg.clone().into());
        Some(msg)
    };
    Some(BreakpointEditSync {
        root: s.project.root.clone(),
        data: snapshot_from_state(s),
        before,
        after,
        removed_notice,
    })
}

pub(super) fn apply_breakpoint_edit_sync(sync: Option<BreakpointEditSync>) {
    if let Some(sync) = sync {
        apply_breakpoint_edit_syncs(vec![sync]);
    }
}

pub(super) fn apply_breakpoint_edit_syncs(mut syncs: Vec<BreakpointEditSync>) {
    if syncs.is_empty() {
        return;
    }
    let has_runtime = nsh_core::element::try_global::<()>().is_some();
    for sync in &syncs {
        if let Some(msg) = &sync.removed_notice
            && has_runtime
        {
            notices::post_in(
                notices::NotificationGroup::Debug,
                notices::Level::Info,
                msg.clone(),
                None,
            );
        }
    }
    let Some(last) = syncs.pop() else {
        return;
    };
    let before = syncs
        .into_iter()
        .next()
        .map_or_else(|| last.before.clone(), |first| first.before);
    persist_breakpoints_for(&last.root, &last.data);
    let after = last.after;
    dispatch(move |dap, sid| sync_dap_source_breakpoints(dap, sid, &before, &after));
}

pub(crate) fn watches() -> Vec<String> {
    state().with(|s| s.watches.clone())
}

pub(crate) fn update_watches(items: Vec<String>) {
    if let Err(e) = app_services()
        .project
        .save_watches(&current_project_root(), &items)
    {
        report_error(e.to_string());
        return;
    }
    state().update(|s| s.watches = items.clone());
    dispatch(move |dap, sid| dap.set_watches(sid, &items));
}

pub fn all_breakpoints() -> Vec<SourceBreakpoint> {
    state().with(|s| s.breakpoints.clone())
}

pub(crate) fn active_points() -> Vec<SourceBreakpoint> {
    pane_points(super::focused_group())
}
pub(crate) fn pane_points(split: impl Into<GroupId>) -> Vec<SourceBreakpoint> {
    let split = split.into();
    state().with(|s| {
        let Some(idx) = s.pane_index(split) else {
            return Vec::new();
        };
        let Some(file) = s.files.get(idx) else {
            return Vec::new();
        };
        s.breakpoints
            .iter()
            .filter(|bp| same_source_path(&bp.file, &file.full_path))
            .cloned()
            .collect()
    })
}

pub(crate) fn pane_debug_paused_line(split: impl Into<GroupId>) -> Option<u32> {
    let split = split.into();
    state().with(|s| {
        let snap = s.debug_snapshot.as_ref()?;
        if !matches!(snap.status, DebugSessionStatus::Paused { .. }) {
            return None;
        }
        let idx = s.pane_index(split)?;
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

pub(crate) fn read_debug<T>(select: impl FnOnce(&DebugSessionSnapshot) -> T) -> Option<T> {
    state().with(|s| s.debug_snapshot.as_ref().map(select))
}

pub(crate) fn clear_debug_console() {
    state().update(|s| s.debug_console_logs.clear());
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

fn report_error(error: String) {
    state().update(|s| {
        s.status_message = StatusText::DebugNotice(error.clone().into());
        s.debug_console_logs.push(format!("[dap] {error}").into());
    });
}

pub(super) fn live_session_id() -> Option<String> {
    state().with(|s| s.live_session_id().map(str::to_owned))
}

type Command = Box<dyn FnOnce(&dyn DapService, &str) -> CoreResult<()> + Send>;
#[derive(Default)]
struct Queue {
    running: bool,
    jobs: std::collections::VecDeque<(String, Command)>,
}

// Preserve edit and step order without blocking the desktop event loop.
fn dispatch(run: impl FnOnce(&dyn DapService, &str) -> CoreResult<()> + Send + 'static) {
    if nsh_core::element::try_global::<()>().is_none() {
        return;
    }
    let Some(sid) = live_session_id() else {
        return;
    };
    let jobs = crate::projects::local::<std::rc::Rc<std::cell::RefCell<Queue>>>()
        .with_untracked(Clone::clone);
    let running = jobs.borrow().running;
    {
        let mut q = jobs.borrow_mut();
        q.jobs.push_back((sid, Box::new(run)));
        q.running = true;
    }
    if running {
        return;
    }
    crate::plugins::app_owner().run(move || {
        spawn(async move {
            loop {
                let next = {
                    let mut q = jobs.borrow_mut();
                    let next = q.jobs.pop_front();
                    q.running = next.is_some();
                    next
                };
                let Some((sid, job)) = next else { break };
                let dap = app_services().dap;
                let id = sid.clone();
                let result = blocking(move || job(dap.as_ref(), &id))
                    .await
                    .map_err(|e| e.to_string())
                    .and_then(|out| out.map_err(|e| e.to_string()));
                if state().with_untracked(|s| s.live_session_id() == Some(sid.as_str())) {
                    if let Err(e) = result {
                        report_error(e.to_string());
                    }
                    poll_runtime_streams();
                }
            }
        });
    });
}

pub fn debug_continue() {
    dispatch(|d, id| d.continue_execution(id))
}
pub fn debug_pause() {
    dispatch(|d, id| d.pause_execution(id))
}
pub fn debug_step_over() {
    dispatch(|d, id| d.step_over(id))
}
pub fn debug_step_into() {
    if editor_pref(|p| p.developer_tools.debugger.smart_step) && can_smart_step() {
        smart_step();
        return;
    }
    dispatch(|d, id| d.step_into(id))
}
pub(crate) fn can_force_step_into() -> bool {
    can_resume() && !sessions::stopping()
}

pub(crate) fn force_step_into() {
    if can_force_step_into() {
        // Force Step Into bypasses Smart Step selection and stepping filters.
        dispatch(|dap, id| dap.force_step_into(id));
    }
}

pub(crate) fn breakpoints_muted() -> bool {
    read_debug(|s| s.breakpoints_muted).unwrap_or(false)
}

pub(crate) fn can_mute_breakpoints() -> bool {
    !sessions::stopping()
        && read_debug(|s| {
            !s.offline
                && matches!(
                    s.status,
                    DebugSessionStatus::Paused { .. } | DebugSessionStatus::Running
                )
        })
        .unwrap_or(false)
}

pub(crate) fn mute_breakpoints() {
    if can_mute_breakpoints() {
        // Read the committed state on the serial dispatch queue so consecutive
        // toggles mirror the adapter even if the toolbar hasn't repainted yet.
        dispatch(|dap, id| {
            if let Some(snap) = dap.snapshot(id)
                && !snap.offline
                && matches!(
                    snap.status,
                    DebugSessionStatus::Paused { .. } | DebugSessionStatus::Running
                )
            {
                dap.mute_breakpoints(id, !snap.breakpoints_muted)?;
            }
            Ok(())
        });
    }
}

pub fn debug_step_out() {
    dispatch(|d, id| d.step_out(id))
}
pub(crate) fn switch_thread(thread: i64) {
    dispatch(move |d, id| d.switch_thread(id, thread))
}
pub(crate) fn expand_variables(parent: i64, revision: u64) {
    dispatch(move |d, id| {
        if d.snapshot(id).is_some_and(|s| s.revision == revision) {
            d.expand_variables(id, parent)?;
        }
        Ok(())
    })
}
pub(crate) fn set_variable(parent: i64, revision: u64, name: String, value: String) {
    dispatch(move |d, id| {
        if d.snapshot(id).is_some_and(|s| s.revision == revision) {
            d.set_variable(id, parent, &name, &value)?;
        }
        Ok(())
    })
}

pub(super) fn release(sid: String) {
    let dap = app_services().dap;
    crate::plugins::background_task(
        move |_| {
            dap.stop_session(&DebugSessionHandle { session_id: sid })
                .map_err(|e| e.to_string())
        },
        |result| {
            if let Err(e) = result {
                report_error(e)
            }
        },
    );
}

pub fn debug_stop() {
    if sessions::stop_selected() {
        return;
    }
    super::cloud::cancel_debug();
    if let Some(sid) = live_session_id() {
        let service = app_services().preview;
        if service
            .preview_debug_target()
            .is_some_and(|t| t.handle.session_id == sid)
        {
            if let Err(e) = service.stop_preview() {
                report_error(e.to_string());
            }
        } else {
            release(sid)
        }
    }
    state().update(|s| {
        s.reload = None;
        s.debug_snapshot = None;
        s.last_paused_location = None;
        s.status_message = StatusText::Key("status.debug_stopped");
        s.debug_console_logs
            .push(format!("[dap] {}", nsh_core::t!("status.debug_stopped")).into());
    });
}

pub fn debug_select_frame(frame_id: i64, file: Option<PathBuf>, line: u32, column: u32) {
    let asynchronous = read_debug(|s| {
        s.frames
            .iter()
            .any(|f| f.id == frame_id && f.origin == FrameOrigin::Async)
    })
    .unwrap_or(false);
    if let Some(path) = file
        && line > 0
    {
        // A second click on the selected frame still navigates, even if
        // the adapter won't publish a new snapshot for it.
        open_diagnostic_location(path.clone(), line, column);
        if !asynchronous {
            state().update(|s| s.last_paused_location = Some((Some(path), line)));
        }
    }
    // Async frames describe a captured stack, not a live adapter frame.
    if !asynchronous {
        dispatch(move |d, id| {
            if d.snapshot(id).is_some_and(|s| {
                matches!(s.status, DebugSessionStatus::Paused { .. })
                    && s.selected_frame_id != Some(frame_id)
                    && s.frames
                        .iter()
                        .any(|f| f.id == frame_id && f.origin != FrameOrigin::Async)
            }) {
                d.select_frame(id, frame_id)?;
            }
            Ok(())
        });
    }
}

#[derive(Clone)]
struct FramePreview {
    session: String,
    frame: i64,
    file: PathBuf,
    binding: u64,
    target: (u32, u32),
    focused: Signal<bool>,
}

pub(crate) fn preview_stack_frame(frame: &DebugStackFrame, focused: Signal<bool>) {
    let pending = crate::projects::local::<Option<FramePreview>>();
    pending.set(None);
    debug_select_frame(frame.id, frame.file.clone(), frame.line, frame.column);
    let Some(file) = &frame.file else { return };
    if frame.line == 0 {
        return;
    }
    let target = (frame.line - 1, frame.column.saturating_sub(1));
    // Extract only this request. An ordinary editor navigation issued
    // before the editor's next update always takes precedence.
    state().update(|s| {
        let Some(snapshot) = &s.debug_snapshot else {
            return;
        };
        if s.pending_jump == Some(target)
            && s.active_file_index
                .and_then(|i| s.files.get(i))
                .is_some_and(|entry| &entry.full_path == file)
        {
            pending.set(Some(FramePreview {
                session: snapshot.session_id.clone(),
                frame: frame.id,
                file: file.clone(),
                binding: s.binding_revision,
                target,
                focused,
            }));
            s.pending_jump = None;
        }
    });
}

pub(crate) fn take_editor_jump() -> Option<(u32, u32, bool)> {
    let pending = crate::projects::local::<Option<FramePreview>>();
    let preview = pending.get_untracked();
    if preview.is_some() {
        pending.set(None);
    }
    if let Some((line, column)) = take_pending_jump() {
        return Some((line, column, true));
    }
    let preview = preview?;
    let (line, column) = preview.target;
    let current = state().with_untracked(|s| {
        s.binding_revision == preview.binding
            && s.active_file_index
                .and_then(|i| s.files.get(i))
                .is_some_and(|entry| entry.full_path == preview.file)
            && s.debug_snapshot.as_ref().is_some_and(|snapshot| {
                snapshot.session_id == preview.session
                    && matches!(snapshot.status, DebugSessionStatus::Paused { .. })
                    && snapshot.frames.iter().any(|f| {
                        f.id == preview.frame
                            && f.file.as_ref() == Some(&preview.file)
                            && f.line == line + 1
                            && f.column.saturating_sub(1) == column
                    })
            })
    });
    current.then(|| (line, column, preview.focused.try_get() != Some(true)))
}

pub(crate) fn toggle_breakpoint_enabled_at_line(line0: u32) {
    let Some(point) = line_breakpoint(line0) else {
        return;
    };
    let mut items = all_breakpoints();
    if let Some(p) = items.iter_mut().find(|p| p.same_location(&point)) {
        p.enabled = !p.enabled;
        update_breakpoints(items, None);
    }
}

pub(crate) fn update_single_breakpoint(updated: SourceBreakpoint) {
    let mut items = all_breakpoints();
    if let Some(p) = items.iter_mut().find(|p| p.same_location(&updated)) {
        *p = updated;
    } else {
        items.push(updated);
    }
    update_breakpoints(items, None);
}

pub(crate) fn add_watch(expr: impl Into<String>) {
    let text = expr.into().trim().to_owned();
    if text.is_empty() {
        return;
    }
    let mut items = watches();
    if !items.contains(&text) {
        items.push(text);
        update_watches(items);
    }
}

pub(crate) fn rename_watch(old: &str, new: impl Into<String>) {
    let next = new.into().trim().to_owned();
    if next.is_empty() || next == old {
        return;
    }
    let mut items = watches();
    if let Some(pos) = items.iter().position(|v| v == old) {
        if items
            .iter()
            .enumerate()
            .any(|(i, v)| i != pos && v == &next)
        {
            items.remove(pos);
        } else {
            items[pos] = next;
        }
        update_watches(items);
    }
}

pub(crate) fn toggle_inline_debug_values() {
    let mut next = state().with(|s| s.preferences.clone());
    next.inline_debug_values = !next.inline_debug_values;
    if let Err(err) = app_services().project.save_preferences(&next) {
        report_error(err.to_string());
        return;
    }
    state().update(|s| {
        s.preferences.inline_debug_values = next.inline_debug_values;
        s.pref_draft.inline_debug_values = next.inline_debug_values;
    });
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct InlineDebugValue {
    pub line0: u32,
    pub col_utf16: u32,
    pub label: String,
}

fn format_inline_value(var: &DebugVariable, display: VariableDisplayOptions) -> String {
    let mut value = var.value.trim().replace('\n', " ");
    if display.hex
        && !matches!(
            var.var_type.as_deref(),
            Some("string" | "String" | "std::string")
        )
        && let Ok(n) = value.parse::<i128>()
    {
        value = format!("{}0x{:x}", if n < 0 { "-" } else { "" }, n.unsigned_abs());
    }
    const MAX_VAL: usize = 40;
    if value.chars().count() > MAX_VAL {
        let mut s: String = value.chars().take(MAX_VAL.saturating_sub(1)).collect();
        s.push('…');
        value = s;
    }
    format!("{}: {value}", var.name)
}

fn contains_identifier(line: &str, ident: &str) -> bool {
    if ident.is_empty() {
        return false;
    }
    let is_ident = |ch: char| ch.is_alphanumeric() || matches!(ch, '_' | '$');
    let mut offset = 0;
    while let Some(rel) = line[offset..].find(ident) {
        let start = offset + rel;
        let end = start + ident.len();
        let before_ok = line[..start]
            .chars()
            .next_back()
            .is_none_or(|c| !is_ident(c));
        let after_ok = line[end..].chars().next().is_none_or(|c| !is_ident(c));
        // Skip field accesses like `obj.ident` so we don't mislabel unrelated properties.
        let dot_before = line[..start].ends_with('.');
        if before_ok && after_ok && !dot_before {
            return true;
        }
        offset = start + line[start..].chars().next().map_or(1, char::len_utf8);
    }
    false
}

/// Map current paused frame variables to end-of-line inline debugger labels.
pub(crate) fn compute_inline_debug_values(
    source: &str,
    paused_line1: Option<u32>,
    variables: &[DebugVariable],
    display: VariableDisplayOptions,
    visible: Option<(u32, u32)>,
) -> Vec<InlineDebugValue> {
    let Some(paused_line1) = paused_line1 else {
        return Vec::new();
    };
    if display.mute || variables.is_empty() {
        return Vec::new();
    }
    let paused_line0 = paused_line1.saturating_sub(1);
    let min_line = paused_line0.saturating_sub(120);
    let max_line = paused_line0.saturating_add(40);
    let (vis_start, vis_end) = visible.unwrap_or((min_line, max_line));
    let start = min_line.max(vis_start);
    let end = max_line.min(vis_end);

    let candidates: Vec<&DebugVariable> = variables
        .iter()
        .filter(|v| {
            let name = v.name.as_str();
            !name.is_empty()
                && !v.value.trim().is_empty()
                && !matches!(name, "this" | "__proto__" | "arguments")
                && name
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_alphabetic() || matches!(c, '_' | '$'))
                && name
                    .chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, '_' | '$'))
        })
        .collect();
    if candidates.is_empty() {
        return Vec::new();
    }

    let mut out = Vec::new();
    for (idx, line) in source.lines().enumerate() {
        let line0 = idx as u32;
        if line0 < start || line0 > end {
            continue;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with("//") || trimmed.starts_with("/*") {
            continue;
        }
        let mut parts = Vec::new();
        for var in &candidates {
            if contains_identifier(line, &var.name) {
                parts.push(format_inline_value(var, display));
                if parts.len() >= 4 {
                    break;
                }
            }
        }
        if !parts.is_empty() {
            let col_utf16 = line.trim_end().encode_utf16().count() as u32;
            out.push(InlineDebugValue {
                line0,
                col_utf16,
                label: parts.join(", "),
            });
        }
    }
    out
}

pub(crate) fn active_inline_debug_values(split: impl Into<GroupId>) -> Vec<InlineDebugValue> {
    let split = split.into();
    let enabled = state().with(|s| s.preferences.inline_debug_values);
    if !enabled {
        return Vec::new();
    }
    let paused = pane_debug_paused_line(split);
    let Some(paused_line) = paused else {
        return Vec::new();
    };
    let (source, vars, display) = state().with(|s| {
        let source = pane_file_index(split)
            .and_then(|i| s.files.get(i))
            .and_then(|f| f.content.as_deref().map(str::to_owned))
            .unwrap_or_default();
        let Some(snap) = s.debug_snapshot.as_ref() else {
            return (source, Vec::new(), VariableDisplayOptions::default());
        };
        let mut vars = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        for scope in snap.scopes.iter().filter(|sc| !sc.expensive) {
            if let Some(list) = snap.children.get(&scope.variables_reference) {
                for v in list {
                    if seen.insert(v.name.clone()) {
                        vars.push(v.clone());
                    }
                }
            }
        }
        if vars.is_empty() {
            for v in &snap.variables {
                if seen.insert(v.name.clone()) {
                    vars.push(v.clone());
                }
            }
        }
        (source, vars, snap.display)
    });
    compute_inline_debug_values(&source, Some(paused_line), &vars, display, None)
}

pub fn debug_evaluate_expr() {
    let expr = debug_eval_input().trim().to_string();
    if expr.is_empty() {
        return;
    }
    dispatch(move |d, id| d.evaluate(id, None, &expr).map(|_| ()))
}

fn evaluate_expression_async(
    expr: String,
    code_fragment: bool,
    on_done: impl FnOnce(Result<(DebugVariable, u64), String>) + 'static,
) {
    let trimmed = expr.trim().to_owned();
    if trimmed.is_empty() {
        on_done(Err(nsh_core::t!("debugger.eval_empty")));
        return;
    }
    let Some((sid, frame_id, revision)) =
        read_debug(|s| (s.session_id.clone(), s.selected_frame_id, s.revision))
    else {
        on_done(Err(nsh_core::t!("panels.debug_idle")));
        return;
    };
    let dap = app_services().dap;
    let id = sid.clone();
    crate::plugins::background_task(
        move |_| {
            let result = if code_fragment {
                dap.evaluate_code_fragment(&id, frame_id, &trimmed)
            } else {
                dap.evaluate_variable(&id, frame_id, &trimmed)
            };
            let var = result.map_err(|e| e.to_string())?;
            Ok((var, revision))
        },
        move |result| {
            poll_runtime_streams();
            if live_session_id().as_ref() == Some(&sid) {
                on_done(result);
            } else {
                on_done(Err(nsh_core::t!("status.debug_stopped")));
            }
        },
    );
}

pub(crate) fn evaluate_variable_async(
    expr: String,
    on_done: impl FnOnce(Result<(DebugVariable, u64), String>) + 'static,
) {
    evaluate_expression_async(expr, false, on_done);
}

pub(crate) fn evaluate_code_fragment_async(
    code: String,
    on_done: impl FnOnce(Result<(DebugVariable, u64), String>) + 'static,
) {
    evaluate_expression_async(code, true, on_done);
}

#[derive(Clone, Default, PartialEq, Eq)]
pub(crate) struct Inspection {
    request: u64,
    session: String,
    revision: u64,
    pub pending: bool,
    pub response: Option<DebugResponse>,
    pub error: String,
}
pub(crate) fn inspection() -> Inspection {
    let value = crate::projects::local::<Inspection>().get();
    if read_debug(|s| {
        s.session_id == value.session
            && s.revision == value.revision
            && matches!(s.status, DebugSessionStatus::Paused { .. })
    }) == Some(true)
    {
        value
    } else {
        Inspection::default()
    }
}
pub(crate) fn dismiss_inspection() {
    crate::projects::local::<Inspection>().update(|state| {
        *state = Inspection {
            request: state.request,
            ..Default::default()
        };
    });
}
pub(crate) fn inspect(command: DebugCommand) {
    match &command {
        DebugCommand::Watch { .. } | DebugCommand::RemoveWatch(_) if !can_watch_data() => return,
        DebugCommand::StepTargets | DebugCommand::StepInto(_) if !can_smart_step() => return,
        _ => {}
    }
    let Some((id, revision)) = read_debug(|s| {
        matches!(s.status, DebugSessionStatus::Paused { .. })
            .then(|| (s.session_id.clone(), s.revision))
    })
    .flatten() else {
        return;
    };
    if inspection().pending {
        return;
    }
    let mut value = Inspection {
        request: crate::projects::local::<Inspection>()
            .with_untracked(|i| i.request.wrapping_add(1)),
        session: id.clone(),
        revision,
        pending: true,
        ..Default::default()
    };
    crate::projects::local::<Inspection>().set(value.clone());
    let dap = app_services().dap;
    crate::plugins::background_task(
        move |_| {
            dap.debug_command(&id, revision, command)
                .map_err(|e| e.to_string())
        },
        move |reply| {
            if inspection() != value {
                return;
            }
            value.pending = false;
            match reply {
                Ok(DebugResponse::Done) => {
                    dismiss_inspection();
                    poll_runtime_streams();
                    return;
                }
                Ok(response) => value.response = Some(response),
                Err(e) => {
                    report_error(e.clone());
                    value.error = e;
                }
            }
            crate::projects::local::<Inspection>().set(value);
        },
    )
}
pub(crate) fn smart_step() {
    if !can_smart_step() {
        return;
    }
    if !BottomTab::Debug.visible() {
        select_bottom_stripe_tab(BottomTab::Debug);
    }
    inspect(DebugCommand::StepTargets);
}
