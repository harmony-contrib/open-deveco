use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use open_deveco_core::*;

use crate::services::app_services;

use super::configurations::WorkspaceView;
use super::*;
#[cfg(all(test, unix))]
mod tool_update_tests;

pub(crate) fn run_action_label(key: &'static str) -> SharedString {
    format!("{} ‘{}’", nsh_core::t!(key), selected_module_label()).into()
}

pub fn clear_output_logs() {
    build_output::clear(build_output::selected());
}

#[derive(Clone, Default, PartialEq, Eq)]
struct ToolInstallEntry {
    installing: bool,
    percent: u8,
    detail: SharedString,
}

/// One explicit-consent request to update a globally installed tool. The
/// prompt is shared by all tool kinds so future global updates do not need a
/// new dialog or another automatic install path.
#[derive(Clone, Debug, PartialEq, Eq)]
struct ToolUpdateConsent {
    kind: ToolInstallKind,
    current_version: String,
    required_version: String,
    command: String,
    target_dir: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ToolUpdateDismissal {
    Deferred,
    Cancelled,
}

#[derive(Clone, Default, PartialEq, Eq)]
struct ToolInstallState {
    arkdown: ToolInstallEntry,
    ohpm_rs: ToolInstallEntry,
    update: Option<ToolUpdateConsent>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ToolInstallKind {
    Arkdown,
    OhpmRs,
}

fn entry_ref(state: &ToolInstallState, kind: ToolInstallKind) -> &ToolInstallEntry {
    match kind {
        ToolInstallKind::Arkdown => &state.arkdown,
        ToolInstallKind::OhpmRs => &state.ohpm_rs,
    }
}

fn entry_mut(state: &mut ToolInstallState, kind: ToolInstallKind) -> &mut ToolInstallEntry {
    match kind {
        ToolInstallKind::Arkdown => &mut state.arkdown,
        ToolInstallKind::OhpmRs => &mut state.ohpm_rs,
    }
}

fn update_install_progress(kind: ToolInstallKind, line: &str, current: u8, steps: &mut u32) -> u8 {
    let lower = line.to_ascii_lowercase();
    let candidate = match kind {
        ToolInstallKind::Arkdown => {
            if lower.contains("installed at") || lower.contains("installation completed") {
                100
            } else if lower.contains("added ")
                || lower.contains("changed ")
                || lower.contains("up to date")
            {
                88
            } else if lower.contains("reify:") || lower.contains("http fetch") {
                *steps = steps.saturating_add(1);
                (30 + (*steps).min(52)) as u8
            } else if lower.contains("idealtree") || lower.contains("resolve") {
                20
            } else {
                *steps = steps.saturating_add(1);
                (10 + (*steps / 2).min(25)) as u8
            }
        }
        ToolInstallKind::OhpmRs => {
            if lower.contains("installed at") || lower.contains("installation completed") {
                100
            } else if lower.contains("installing ") || lower.contains("replacing ") {
                95
            } else if lower.contains("finished ") {
                92
            } else if lower.contains("compiling ") {
                *steps = steps.saturating_add(1);
                (40 + (*steps).min(50)) as u8
            } else if lower.contains("downloaded ") || lower.contains("downloading ") {
                *steps = steps.saturating_add(1);
                (25 + (*steps).min(15)) as u8
            } else if lower.contains("updating git repository") || lower.contains("fetching") {
                15
            } else if lower.contains("locking ") {
                30
            } else {
                *steps = steps.saturating_add(1);
                (10 + (*steps / 2).min(15)) as u8
            }
        }
    };
    current.max(candidate.min(99))
}

fn take_tool_update_consent(kind: ToolInstallKind) -> Option<ToolUpdateConsent> {
    let host = crate::projects::local::<ToolInstallState>();
    let mut taken = None;
    host.update(|s| {
        if s.update.as_ref().is_some_and(|offer| offer.kind == kind) {
            taken = s.update.take();
        }
    });
    taken
}

fn dismiss_tool_update(kind: ToolInstallKind, dismissal: ToolUpdateDismissal) {
    let Some(offer) = take_tool_update_consent(kind) else {
        return;
    };
    let (key, tag) = match (kind, dismissal) {
        (ToolInstallKind::Arkdown, ToolUpdateDismissal::Deferred) => {
            ("build_sync.arkdown_update_deferred", "arkdown")
        }
        (ToolInstallKind::Arkdown, ToolUpdateDismissal::Cancelled) => {
            ("build_sync.arkdown_update_cancelled", "arkdown")
        }
        (ToolInstallKind::OhpmRs, _) => return,
    };
    let message = nsh_core::t!(
        key,
        current = offer.current_version,
        min = offer.required_version
    );
    log::info!("{message}");
    state().update(|s| {
        s.status_message = StatusText::Custom(message.clone().into());
        push_log(s, format!("[{tag}] {message}"));
    });
}

fn approve_tool_update(kind: ToolInstallKind) {
    let Some(offer) = take_tool_update_consent(kind) else {
        return;
    };
    match kind {
        ToolInstallKind::Arkdown => {
            let notice = arkdown_upgrade_notice(&offer.current_version, &offer.required_version);
            log::info!(
                "User confirmed Arkdown update from {} to {} ({})",
                offer.current_version,
                offer.required_version,
                offer.command
            );
            spawn_tool_install_with_options(ToolInstallKind::Arkdown, false, Some(notice));
        }
        ToolInstallKind::OhpmRs => {
            spawn_tool_install_with_options(ToolInstallKind::OhpmRs, false, None);
        }
    }
}

/// Whether the startup Arkdown update consent prompt is visible.
pub fn arkdown_update_prompt_open() -> bool {
    crate::projects::local::<ToolInstallState>().with(|s| {
        s.update
            .as_ref()
            .is_some_and(|offer| offer.kind == ToolInstallKind::Arkdown)
    })
}

fn arkdown_update_field(field: impl Fn(&ToolUpdateConsent) -> String) -> SharedString {
    crate::projects::local::<ToolInstallState>()
        .with(|s| {
            s.update
                .as_ref()
                .filter(|offer| offer.kind == ToolInstallKind::Arkdown)
                .map(field)
                .unwrap_or_default()
        })
        .into()
}

/// Detected version shown by the Arkdown update consent prompt.
pub fn arkdown_update_current_version() -> SharedString {
    arkdown_update_field(|offer| offer.current_version.clone())
}

/// Minimum version required by the IDE.
pub fn arkdown_update_required_version() -> SharedString {
    arkdown_update_field(|offer| offer.required_version.clone())
}

/// Global command the user explicitly authorizes.
pub fn arkdown_update_command() -> SharedString {
    arkdown_update_field(|offer| offer.command.clone())
}

/// Directory receiving the global installation.
pub fn arkdown_update_target_dir() -> SharedString {
    arkdown_update_field(|offer| offer.target_dir.clone())
}

/// Close the prompt without installing and remember the deferral in status.
pub fn defer_arkdown_update() {
    dismiss_tool_update(ToolInstallKind::Arkdown, ToolUpdateDismissal::Deferred);
}

/// Close the prompt without installing.
pub fn cancel_arkdown_update() {
    dismiss_tool_update(ToolInstallKind::Arkdown, ToolUpdateDismissal::Cancelled);
}

/// Explicitly authorize the global Arkdown update. This is the only startup
/// path that spawns the npm installer.
pub fn confirm_arkdown_update() {
    approve_tool_update(ToolInstallKind::Arkdown);
}

fn format_install_button_label(
    kind: ToolInstallKind,
    installing_key: &'static str,
    idle_key: &'static str,
) -> SharedString {
    crate::projects::local::<ToolInstallState>().with(|s| {
        let entry = entry_ref(s, kind);
        if entry.installing {
            format!("{} {}%", nsh_core::t!(installing_key), entry.percent).into()
        } else {
            nsh_core::t!(idle_key).into()
        }
    })
}

pub fn arkdown_installing() -> bool {
    crate::projects::local::<ToolInstallState>().with(|s| s.arkdown.installing)
}

pub fn arkdown_install_percent() -> u8 {
    crate::projects::local::<ToolInstallState>().with(|s| s.arkdown.percent)
}

pub fn arkdown_install_detail() -> SharedString {
    crate::projects::local::<ToolInstallState>().with(|s| s.arkdown.detail.clone())
}

pub fn arkdown_install_label() -> SharedString {
    format_install_button_label(
        ToolInstallKind::Arkdown,
        "build_sync.installing_arkdown",
        "build_sync.repair_install_arkdown",
    )
}

pub fn ohpm_rs_installing() -> bool {
    crate::projects::local::<ToolInstallState>().with(|s| s.ohpm_rs.installing)
}

pub fn ohpm_rs_install_percent() -> u8 {
    crate::projects::local::<ToolInstallState>().with(|s| s.ohpm_rs.percent)
}

pub fn ohpm_rs_install_detail() -> SharedString {
    crate::projects::local::<ToolInstallState>().with(|s| s.ohpm_rs.detail.clone())
}

pub fn ohpm_rs_install_label() -> SharedString {
    format_install_button_label(
        ToolInstallKind::OhpmRs,
        "build_sync.installing_ohpm_rs",
        "build_sync.repair_install_ohpm_rs",
    )
}

enum ToolInstallEvent {
    Log(String),
    Done(Result<Option<PathBuf>, String>),
}

#[derive(Clone, Copy)]
struct ToolInstallKeys {
    tag: &'static str,
    installing: &'static str,
    installed: &'static str,
}

fn tool_install_keys(kind: ToolInstallKind) -> ToolInstallKeys {
    match kind {
        ToolInstallKind::Arkdown => ToolInstallKeys {
            tag: "arkdown",
            installing: "build_sync.installing_arkdown",
            installed: "build_sync.installed_arkdown",
        },
        ToolInstallKind::OhpmRs => ToolInstallKeys {
            tag: "ohpm-rs",
            installing: "build_sync.installing_ohpm_rs",
            installed: "build_sync.installed_ohpm_rs",
        },
    }
}

fn arkdown_upgrade_notice(current: &str, min: &str) -> String {
    nsh_core::t!("build_sync.upgrading_arkdown", current = current, min = min)
}

/// Shows the startup progress detail, status bar message and build log line
/// before the installer worker starts.
fn show_tool_install_startup(
    kind: ToolInstallKind,
    reveal_panel: bool,
    startup_notice: Option<&str>,
) {
    let keys = tool_install_keys(kind);
    let msg = startup_notice
        .map(str::to_owned)
        .unwrap_or_else(|| nsh_core::t!(keys.installing));
    let host = crate::projects::local::<ToolInstallState>();
    host.update(|s| {
        if s.update.as_ref().is_some_and(|offer| offer.kind == kind) {
            s.update = None;
        }
        let entry = entry_mut(s, kind);
        entry.installing = true;
        entry.percent = 5;
        entry.detail = msg.clone().into();
    });
    if reveal_panel {
        build_output::select(build_output::Page::Tools);
    }
    state().update(|s| {
        if reveal_panel {
            s.open_tool(BottomTab::BuildOutput);
        }
        push_log(s, format!("[{}] {msg}", keys.tag));
        if let Some(notice) = startup_notice {
            s.status_message = StatusText::Custom(notice.to_owned().into());
        }
    });
}

fn spawn_tool_install(kind: ToolInstallKind) {
    spawn_tool_install_with_options(kind, true, None);
}

fn spawn_tool_install_with_options(
    kind: ToolInstallKind,
    reveal_panel: bool,
    startup_notice: Option<String>,
) {
    let host = crate::projects::local::<ToolInstallState>();
    if host.with_untracked(|s| entry_ref(s, kind).installing) {
        return;
    }
    let keys = tool_install_keys(kind);
    show_tool_install_startup(kind, reveal_panel, startup_notice.as_deref());

    let services = app_services();
    let save_services = services.clone();
    let toolchain = state().with_untracked(|s| s.toolchain.clone());
    let (tx, rx) = mpsc::channel::<ToolInstallEvent>();

    std::thread::spawn(move || {
        let tx_log = tx.clone();
        let mut emit = move |line: String| {
            let _ = tx_log.send(ToolInstallEvent::Log(line));
        };
        let result = match kind {
            ToolInstallKind::Arkdown => services.build.install_arkdown(&toolchain, &mut emit),
            ToolInstallKind::OhpmRs => services.build.install_ohpm_rs(&toolchain, &mut emit),
        }
        .map_err(|e| e.to_string());
        let _ = tx.send(ToolInstallEvent::Done(result));
    });

    crate::plugins::app_owner().run(move || {
        spawn(async move {
            let mut progress = 5u8;
            let mut steps = 0u32;
            loop {
                let mut done = None;
                let mut new_lines = Vec::new();
                let mut latest_detail = None;
                loop {
                    match rx.try_recv() {
                        Ok(ToolInstallEvent::Log(line)) => {
                            let trimmed = line.trim();
                            if !trimmed.is_empty() {
                                progress =
                                    update_install_progress(kind, trimmed, progress, &mut steps);
                                latest_detail =
                                    Some(trimmed.chars().take(120).collect::<String>().into());
                            }
                            new_lines.push(line);
                        }
                        Ok(ToolInstallEvent::Done(res)) => {
                            done = Some(res);
                            break;
                        }
                        Err(mpsc::TryRecvError::Empty) => break,
                        Err(mpsc::TryRecvError::Disconnected) => {
                            done = Some(Err("installer channel disconnected".into()));
                            break;
                        }
                    }
                }
                if let Some(detail) = latest_detail {
                    host.update(|s| {
                        let entry = entry_mut(s, kind);
                        entry.percent = progress;
                        entry.detail = detail;
                    });
                }
                if !new_lines.is_empty() {
                    state().update(|s| {
                        for line in new_lines {
                            push_log(s, line);
                        }
                    });
                }
                if let Some(result) = done {
                    match result {
                        Ok(resolved) => {
                            host.update(|s| {
                                let entry = entry_mut(s, kind);
                                entry.installing = false;
                                entry.percent = 100;
                                entry.detail = nsh_core::t!(keys.installed).into();
                            });
                            state().update(|s| {
                                if let Some(ref path) = resolved {
                                    let value = path.display().to_string();
                                    match kind {
                                        ToolInstallKind::Arkdown => {
                                            s.toolchain.arkdown_path = Some(value.clone());
                                            s.toolchain_draft.arkdown_path = Some(value);
                                        }
                                        ToolInstallKind::OhpmRs => {
                                            s.toolchain.ohpm_path = Some(value.clone());
                                            s.toolchain_draft.ohpm_path = Some(value);
                                        }
                                    }
                                    let _ =
                                        save_services.project.save_toolchain_settings(&s.toolchain);
                                }
                                push_log(
                                    s,
                                    format!("[{}] {}", keys.tag, nsh_core::t!(keys.installed)),
                                );
                                s.status_message = StatusText::Key(keys.installed);
                            });
                        }
                        Err(err) => {
                            let msg = crate::i18n::localize_build_error(&err);
                            host.update(|s| {
                                let entry = entry_mut(s, kind);
                                entry.installing = false;
                                entry.percent = 0;
                                entry.detail = msg.clone().into();
                            });
                            state().update(|s| {
                                push_log(s, format!("[{}] {msg}", keys.tag));
                                s.status_message = StatusText::Custom(msg.into());
                            });
                        }
                    }
                    return;
                }
                nsh_core::element::timer(Duration::from_millis(80)).await;
            }
        });
    });
}

pub(crate) fn output_reports_missing_ohpm_rs(
    logs: &[SharedString],
    sync: Option<&BuildSyncReport>,
) -> bool {
    fn phase_missing(phase: &BuildSyncPhase) -> bool {
        phase.failure == Some(BuildSyncFailure::OhpmRsMissing)
            || phase
                .repairs
                .iter()
                .any(|a| a.kind == BuildSyncRepair::InstallOhpmRs)
            || phase.children.iter().any(phase_missing)
    }
    if sync.is_some_and(|report| report.phases.iter().any(phase_missing)) {
        return true;
    }
    logs.iter().any(|line| {
        let lower = line.to_ascii_lowercase();
        (lower.contains("ohpm-rs") || lower.contains("ohpmrs"))
            && (lower.contains("not found")
                || lower.contains("missing")
                || lower.contains("required")
                || lower.contains("invalid ohpm-rs path"))
    })
}

pub fn install_ohpm_rs() {
    spawn_tool_install(ToolInstallKind::OhpmRs);
}

pub(crate) fn output_reports_missing_arkdown(
    logs: &[SharedString],
    sync: Option<&BuildSyncReport>,
) -> bool {
    fn phase_missing(phase: &BuildSyncPhase) -> bool {
        phase.failure == Some(BuildSyncFailure::ArkdownMissing)
            || phase
                .repairs
                .iter()
                .any(|a| a.kind == BuildSyncRepair::InstallArkdown)
            || phase.children.iter().any(phase_missing)
    }
    if sync.is_some_and(|report| report.phases.iter().any(phase_missing)) {
        return true;
    }
    logs.iter().any(|line| {
        let lower = line.to_ascii_lowercase();
        lower.contains("arkdown")
            && (lower.contains("not found")
                || lower.contains("missing")
                || lower.contains("install arkdown"))
    })
}

pub fn install_arkdown() {
    spawn_tool_install(ToolInstallKind::Arkdown);
}

/// Cancel any active tool installation process trees on host exit. The build
/// service ignores the request when no installer is running, so this never
/// starts an install or touches the pending consent prompt.
pub(crate) fn shutdown_tool_installs() {
    if let Err(err) = app_services().build.cancel_tool_installs() {
        log::warn!("Failed to cancel active tool installation: {err}");
    }
}

static ARKDOWN_STARTUP_CHECKED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

#[derive(Clone, Default)]
struct ArkdownStartupCheck(bool);

fn claim_arkdown_startup_check() -> bool {
    if let Some(flag) = nsh_core::element::try_global::<ArkdownStartupCheck>() {
        if flag.with_untracked(|check| check.0) {
            return false;
        }
        flag.update(|check| check.0 = true);
        return true;
    }
    ARKDOWN_STARTUP_CHECKED
        .compare_exchange(
            false,
            true,
            std::sync::atomic::Ordering::SeqCst,
            std::sync::atomic::Ordering::SeqCst,
        )
        .is_ok()
}

/// Probes the installed `arkdown` CLI version once at startup on a background
/// thread. When the version is strictly older than [`MIN_ARKDOWN_VERSION`], a
/// consent prompt shows the detected version, required version, command and
/// target directory. The npm installer starts only after explicit approval;
/// detecting the version, opening a project and trusting it never spawn it.
pub(crate) fn check_arkdown_version_on_startup() {
    if !claim_arkdown_startup_check() {
        return;
    }
    let services = app_services();
    let toolchain = state().with_untracked(|s| s.toolchain.clone());
    let host = crate::projects::local::<ToolInstallState>();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let version = services.build.arkdown_version(&toolchain).ok().flatten();
        let plan = services.build.arkdown_install_plan(&toolchain);
        let _ = tx.send((version, plan));
    });
    spawn(async move {
        let (version, plan) = loop {
            match rx.try_recv() {
                Ok(result) => break result,
                Err(mpsc::TryRecvError::Empty) => {
                    nsh_core::element::timer(Duration::from_millis(80)).await;
                }
                Err(mpsc::TryRecvError::Disconnected) => return,
            }
        };
        let Some(current) = version else {
            return;
        };
        if !is_arkdown_version_outdated(&current, MIN_ARKDOWN_VERSION) {
            return;
        }
        log::info!(
            "Detected outdated arkdown {current} (minimum {MIN_ARKDOWN_VERSION}); awaiting explicit user consent"
        );
        host.update(|s| {
            if s.arkdown.installing {
                return;
            }
            s.update = Some(ToolUpdateConsent {
                kind: ToolInstallKind::Arkdown,
                current_version: current,
                required_version: MIN_ARKDOWN_VERSION.to_owned(),
                command: plan.command,
                target_dir: plan.target_dir.display().to_string(),
            });
        });
    });
}

pub fn device_summary() -> SharedString {
    state().with(|s| {
        if let Some(targets) = &s.run_devices
            && targets.len() > 1
        {
            return format!("{} ({})", nsh_core::t!("debugger.devices"), targets.len()).into();
        }
        s.devices
            .iter()
            .find(|dev| Some(&dev.id) == s.selected_device_id.as_ref())
            .map(|dev| {
                let label = device_label(&dev.name, &dev.id);
                if let Some(meta) = s.device_versions.get(&dev.id) {
                    let unknown = nsh_core::t!("inline.version_unknown");
                    let ver = device::format_device_version(Some(meta), &unknown);
                    format!("{label} · {ver}").into()
                } else {
                    label
                }
            })
            .unwrap_or_else(|| nsh_core::t!("status.no_device").into())
    })
}

pub fn device_summary_tooltip() -> SharedString {
    state().with(|s| {
        if let Some(targets) = &s.run_devices
            && targets.len() > 1
        {
            return format!("{} ({})", nsh_core::t!("debugger.devices"), targets.len()).into();
        }
        s.devices
            .iter()
            .find(|dev| Some(&dev.id) == s.selected_device_id.as_ref())
            .map(|dev| {
                let label = device_label(&dev.name, &dev.id);
                let unknown = nsh_core::t!("inline.version_unknown");
                let ver = device::format_device_version(s.device_versions.get(&dev.id), &unknown);
                format!("{label} · {ver}").into()
            })
            .unwrap_or_else(|| nsh_core::t!("status.no_device").into())
    })
}

pub fn status_message() -> SharedString {
    if build_busy() {
        return progress_label();
    }
    if let Some(message) = state().with(|s| match &s.status_message {
        StatusText::DebugNotice(text) => Some(text.clone()),
        _ => None,
    }) {
        return message;
    }
    match debug_controls() {
        DebugControls::Running => nsh_core::t!("status.debug_running").into(),
        DebugControls::Paused => nsh_core::t!("status.debug_paused").into(),
        DebugControls::Connecting => nsh_core::t!("status.debug_progress").into(),
        DebugControls::Idle => state().with(|s| s.status_message.resolve()),
    }
}

pub fn output_logs() -> Vec<SharedString> {
    build_output::lines(build_output::Page::Build)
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
    let _ = try_trigger_sync();
}

fn try_trigger_sync() -> bool {
    if super::trust::safe_mode_active() {
        super::trust::report_blocked();
        return false;
    }
    try_trigger_sync_inner()
}

/// Start the one-time sync reserved for an explicit trust grant.
pub(super) fn try_trigger_sync_initial() -> bool {
    if super::trust::safe_mode_active() {
        return false;
    }
    try_trigger_sync_inner()
}

fn try_trigger_sync_inner() -> bool {
    if crate::companion::needs_node() {
        return false;
    }
    let services = app_services();
    let req = state().with(|s| configurations::request(s, BuildTask::Build));
    if build_busy() {
        return false;
    }
    if super::module_is_unloaded(&req.module_name) {
        set_status_custom(nsh_core::t!("status.module_unloaded"));
        return false;
    }

    match services.project.needs_ohpm_migration(&req.workspace_root) {
        Ok(true) => {
            super::transfer::open(super::transfer::Mode::Migrate, None);
            return false;
        }
        Ok(false) => {}
        Err(e) => {
            set_status_custom(e.to_string());
            return false;
        }
    }
    let (job, tx) = execution::Job::channel(Activity::Sync);
    state().update(|s| {
        s.job = Some(job);
        if matches!(
            s.initial_sync_status,
            super::trust::InitialSyncStatus::Failed(_)
        ) {
            s.initial_sync_status = super::trust::InitialSyncStatus::Idle;
        }
        super::banners::sync_started(s);
        build_output::begin(s, Some(build_output::Rerun::Sync), OutputActivation::Show);
        s.status_message = StatusText::Key("status.syncing");
        push_log(
            s,
            format!(
                "[sync] {} {}",
                nsh_core::t!("status.syncing"),
                req.workspace_root.display()
            ),
        );
    });

    crate::plugins::build_started("sync");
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
    true
}

/// Chain the creation flow: OHPM/Hvigor Sync runs first and the CMake
/// configure follow-up is dispatched when that Sync job completes.
pub(crate) fn sync_after_create(root: &std::path::Path, configure_cpp: bool) {
    if configure_cpp {
        state().update(|s| s.sync_follow_up_cpp = Some(root.to_owned()));
    }
    if !try_trigger_sync() {
        let pending = state().with_untracked(|s| s.sync_follow_up_cpp.clone());
        if let Some(root) = pending {
            state().update(|s| s.sync_follow_up_cpp = None);
            super::native::configure_after_create(&root);
        }
    }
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
    start_task(BuildTask::HotReload, None);
}

pub fn build_as(target: BuildTarget) {
    start_task(BuildTask::Build, Some(target));
}

fn start_task(task: BuildTask, output: Option<BuildTarget>) {
    let mut req = state().with(|s| configurations::request(s, task));
    if let Some(target) = output {
        req.target = Some(target);
    }
    start_request(std::sync::Arc::new(req));
}

pub(super) fn start_request(req: std::sync::Arc<BuildRequest>) {
    if super::trust::safe_mode_active() {
        super::trust::report_blocked();
        return;
    }
    if build_busy()
        || req.workspace_root != current_project_root()
        || crate::companion::needs_node()
    {
        return;
    }
    if super::module_is_unloaded(&req.module_name) {
        state().update(|s| {
            s.status_message = StatusText::Key("status.module_unloaded");
        });
        return;
    }
    let services = app_services();
    let task = req.task;
    let target = req.target.unwrap_or_default();
    if target == BuildTarget::App
        && req.build_mode == open_deveco_core::BuildMode::Release
        && matches!(task, BuildTask::Build | BuildTask::Rebuild)
    {
        super::cloud::begin_release();
    }
    let operation = match task {
        BuildTask::HotReload => "hot-reload",
        BuildTask::Build => "build",
        BuildTask::Rebuild => "rebuild",
        BuildTask::Clean => "clean",
    };
    let (job, tx) = execution::Job::channel(Activity::Build(task));
    let cancel = job.token();
    state().update(|s| {
        s.job = Some(job);
        // A rebuild can replace the HAP or the symbol table backing this deployment.
        if task != BuildTask::HotReload {
            s.reload = None;
        }
        build_output::begin(
            s,
            Some(build_output::Rerun::Task(req.clone())),
            OutputActivation::Show,
        );
        s.status_message = match task {
            BuildTask::HotReload => StatusText::Key("run_config.hot_reload"),
            BuildTask::Clean => StatusText::Key("run_config.clean"),
            BuildTask::Rebuild => StatusText::Key("run_config.rebuild"),
            BuildTask::Build => StatusText::Custom(
                format!(
                    "{}{} ({})…",
                    nsh_core::t!("status.building"),
                    req.module_name,
                    super::arkui_x::label(target)
                )
                .into(),
            ),
        };
        push_log(
            s,
            format!(
                "[{operation}] {}@{} · {} · {} · {}",
                req.module_name,
                req.target_name,
                req.product_name,
                req.build_mode.as_str(),
                super::arkui_x::label(target)
            ),
        );
    });
    crate::plugins::build_started(operation);
    std::thread::spawn(move || {
        let report = if matches!(target, BuildTarget::ArkUiX(_)) {
            super::arkui_x::build(&services, &mut (*req).clone(), &cancel)
        } else {
            services
                .project
                .validate_syscap(&req, cancel.flag())
                .and_then(|_| cancel.check())
                .and_then(|_| services.build.run_build(&req))
        }
        .map_err(|e| e.to_string());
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
    if super::trust::safe_mode_active() {
        super::trust::report_blocked();
        return;
    }
    let active = state().with_untracked(|s| configurations::active(s).clone());
    if !super::run_output::conflicting_busy()
        && super::configurations::request_launch_confirmation(
            super::configurations::LaunchIntent::Run,
            &active,
        )
    {
        return;
    }
    dispatch_run_config(active);
}

/// Start the active configuration after its confirmation page was accepted.
pub(super) fn dispatch_run_confirmed() {
    if super::trust::safe_mode_active() {
        super::trust::report_blocked();
        return;
    }
    let active = state().with_untracked(|s| configurations::active(s).clone());
    dispatch_run_config(active);
}

fn dispatch_run_config(active: open_deveco_core::RunConfiguration) {
    match active.kind {
        open_deveco_core::RunConfigurationKind::HvigorTask => {
            let cmd = if active.hvigor_task.trim().is_empty() {
                "assembleApp".to_owned()
            } else {
                active.hvigor_task
            };
            super::hvigor::command(&cmd);
        }
        open_deveco_core::RunConfigurationKind::OhosTest
        | open_deveco_core::RunConfigurationKind::LocalTest => {
            let _ = super::testing::run_all_for(&active);
        }
        open_deveco_core::RunConfigurationKind::Attach => {
            crate::windows::attach::open_for_config(&active.attach_process);
        }
        open_deveco_core::RunConfigurationKind::Compound => {
            let _ = super::compound::start(&active);
        }
        open_deveco_core::RunConfigurationKind::App
        | open_deveco_core::RunConfigurationKind::Native => super::debug::deploy(false),
        open_deveco_core::RunConfigurationKind::Plugin => {
            let _ = trigger_plugin_execution(&active, false);
        }
    }
}

/// Ordered Before-Launch steps for a configuration.
///
/// Configurations saved before the ordered list existed can still carry the
/// legacy `sync_before_build` and `clean_before_build` flags. They run before
/// the listed steps unless an equivalent step is already listed, so the same
/// sync or clean never executes twice.
pub(super) fn before_launch_steps(
    cfg: &open_deveco_core::RunConfiguration,
) -> Vec<open_deveco_core::BeforeLaunchStep> {
    use open_deveco_core::BeforeLaunchStep;
    let mut steps = Vec::new();
    if cfg.sync_before_build
        && !cfg
            .before_launch
            .iter()
            .any(|step| matches!(step, BeforeLaunchStep::SyncProject))
    {
        steps.push(BeforeLaunchStep::SyncProject);
    }
    if cfg.clean_before_build
        && !cfg
            .before_launch
            .iter()
            .any(|step| matches!(step, BeforeLaunchStep::CleanBuild))
    {
        steps.push(BeforeLaunchStep::CleanBuild);
    }
    steps.extend(cfg.before_launch.iter().cloned());
    steps
}

/// Plain snapshot of engine-thread state needed to execute Before-Launch steps
/// and nested configurations on a worker thread.
#[derive(Clone)]
pub(super) struct BeforeLaunchSnapshot {
    workspace: configurations::WorkspaceSnapshot,
    all_configs: Vec<open_deveco_core::RunConfiguration>,
}

impl BeforeLaunchSnapshot {
    pub(super) fn capture(s: &IdeState) -> Self {
        Self {
            workspace: configurations::WorkspaceSnapshot::capture(s),
            all_configs: s.profiles.items.clone(),
        }
    }
    fn modules(&self) -> &[open_deveco_core::ModuleInfo] {
        &self.workspace.project().modules
    }
}

fn before_launch_base_request<S: configurations::WorkspaceView + ?Sized>(
    workspace: &S,
    root: &std::path::Path,
    cfg: &open_deveco_core::RunConfiguration,
) -> open_deveco_core::BuildRequest {
    let relevance = configurations::kind_relevance(cfg.kind);
    let mut toolchain = workspace.toolchain().clone();
    if relevance.build_backend
        && let Some(backend) = cfg.build_backend
    {
        toolchain.build_backend = backend;
    }
    let memory = workspace.memory().clone();
    open_deveco_core::BuildRequest {
        workspace_root: root.to_owned(),
        module_name: cfg.module_name.clone(),
        product_name: cfg.product_name.clone(),
        target_name: cfg.target_name.clone(),
        build_mode: cfg.build_mode.clone(),
        target: Some(cfg.target),
        sign: configurations::config_sign(cfg),
        extra_args: if relevance.build_flags {
            cfg.extra_args.clone()
        } else {
            Vec::new()
        },
        environment: if relevance.environment {
            cfg.environment.clone()
        } else {
            Vec::new()
        },
        toolchain,
        memory,
        ..Default::default()
    }
}

/// Execute an application configuration's ordered Before-Launch pipeline using
/// the exact build request snapshot that will be deployed.
pub(super) fn execute_app_before_launch_steps(
    services: &open_deveco_core::AppServices,
    req: &open_deveco_core::BuildRequest,
    cfg: &open_deveco_core::RunConfiguration,
    snapshot: &BeforeLaunchSnapshot,
    cancel: &execution::Cancellation,
) -> Result<Vec<String>, String> {
    execute_before_launch_steps_with_request(services, cfg, snapshot, cancel, req, 0)
}

fn execute_before_launch_steps(
    services: &open_deveco_core::AppServices,
    root: &std::path::Path,
    cfg: &open_deveco_core::RunConfiguration,
    snapshot: &BeforeLaunchSnapshot,
    cancel: &execution::Cancellation,
    depth: usize,
) -> Result<Vec<String>, String> {
    let base_req = before_launch_base_request(&snapshot.workspace, root, cfg);
    execute_before_launch_steps_with_request(services, cfg, snapshot, cancel, &base_req, depth)
}

fn execute_before_launch_steps_with_request(
    services: &open_deveco_core::AppServices,
    cfg: &open_deveco_core::RunConfiguration,
    snapshot: &BeforeLaunchSnapshot,
    cancel: &execution::Cancellation,
    base_req: &open_deveco_core::BuildRequest,
    depth: usize,
) -> Result<Vec<String>, String> {
    if depth > 4 {
        return Err("Before-Launch configuration nesting depth exceeded".into());
    }
    if cancel.requested() {
        return Err("Before-Launch cancelled".into());
    }
    let steps = before_launch_steps(cfg);
    if steps.is_empty() {
        return Ok(Vec::new());
    }
    let root = base_req.workspace_root.as_path();
    let all_configs = snapshot.all_configs.as_slice();
    let modules = snapshot.modules();
    let mut logs = Vec::new();
    for step in steps {
        if cancel.requested() {
            return Err("Before-Launch cancelled".into());
        }
        match &step {
            open_deveco_core::BeforeLaunchStep::SyncProject => {
                let rep = services
                    .build
                    .run_sync_for(base_req)
                    .map_err(|e| e.to_string())?;
                logs.extend(rep.logs);
                if !rep.success {
                    return Err("Before-Launch sync failed".into());
                }
            }
            open_deveco_core::BeforeLaunchStep::CleanBuild => {
                let mut req = base_req.clone();
                req.task = BuildTask::Clean;
                let rep = services.build.run_build(&req).map_err(|e| e.to_string())?;
                logs.extend(rep.logs);
                if !rep.success {
                    return Err("Before-Launch clean failed".into());
                }
            }
            open_deveco_core::BeforeLaunchStep::Build => {
                let mut req = base_req.clone();
                req.task = BuildTask::Build;
                let rep = services.build.run_build(&req).map_err(|e| e.to_string())?;
                logs.extend(rep.logs);
                if !rep.success {
                    return Err("Before-Launch build failed".into());
                }
            }
            open_deveco_core::BeforeLaunchStep::HvigorTask { name, module } => {
                let mut request = base_req.clone();
                let task_module = match module.as_deref() {
                    None => None,
                    Some(module_name) => {
                        let module = modules
                            .iter()
                            .find(|module| module.name == module_name)
                            .ok_or_else(|| {
                                format!("Before-Launch Hvigor module '{module_name}' was not found")
                            })?;
                        let targets = module
                            .targets
                            .iter()
                            .filter(|target| target.applies_to(&cfg.product_name))
                            .map(|target| target.name.clone())
                            .collect::<Vec<_>>();
                        let target_name = if module.name == cfg.module_name
                            && targets.contains(&cfg.target_name)
                        {
                            cfg.target_name.clone()
                        } else {
                            targets.into_iter().next().ok_or_else(|| {
                                format!(
                                    "Before-Launch Hvigor module '{module_name}' has no target for product '{}'",
                                    cfg.product_name
                                )
                            })?
                        };
                        request.module_name = module_name.to_owned();
                        request.target_name.clone_from(&target_name);
                        request.module_root = Some(module.root.clone());
                        request.target = Some(match module.kind {
                            open_deveco_core::ModuleKind::Har => open_deveco_core::BuildTarget::Har,
                            open_deveco_core::ModuleKind::Hsp => open_deveco_core::BuildTarget::Hsp,
                            _ => open_deveco_core::BuildTarget::Hap,
                        });
                        Some((module_name.to_owned(), target_name))
                    }
                };
                let task = open_deveco_core::HvigorTask {
                    name: name.clone(),
                    group: "plugin".into(),
                    description: String::new(),
                    module: task_module,
                };
                let rep = services
                    .build
                    .run_hvigor_task(&request, &task)
                    .map_err(|e| e.to_string())?;
                logs.extend(rep.logs);
                if !rep.success {
                    return Err(format!("Before-Launch Hvigor task '{name}' failed"));
                }
            }
            open_deveco_core::BeforeLaunchStep::RunConfiguration { name } => {
                let target = all_configs
                    .iter()
                    .find(|c| c.name == *name)
                    .cloned()
                    .ok_or_else(|| format!("Before-Launch configuration '{name}' not found"))?;
                if target.name == cfg.name {
                    return Err(format!(
                        "Before-Launch configuration '{name}' cannot run itself"
                    ));
                }
                if !super::configurations::before_launch_target_supported(target.kind) {
                    return Err(format!(
                        "Configuration '{}' ({:?}) cannot run as a Before-Launch step",
                        target.name, target.kind
                    ));
                }
                // Nested Before-Launch steps always run first; then the target
                // configuration itself runs exactly once so failures and
                // cancellation propagate to the caller.
                logs.extend(execute_before_launch_steps(
                    services,
                    root,
                    &target,
                    snapshot,
                    cancel,
                    depth + 1,
                )?);
                if cancel.requested() {
                    return Err("Before-Launch cancelled".into());
                }
                match target.kind {
                    open_deveco_core::RunConfigurationKind::Plugin => {
                        let out = open_deveco_core::plugin::execute_plugin_run_configuration(
                            &services.plugins,
                            &target,
                            root,
                            false,
                            Some(cancel.flag()),
                        )?;
                        logs.extend(out.logs);
                    }
                    open_deveco_core::RunConfigurationKind::HvigorTask => {
                        logs.extend(super::hvigor::run_configuration_blocking(
                            services,
                            root,
                            &target,
                            cancel,
                            &snapshot.workspace,
                        )?);
                    }
                    open_deveco_core::RunConfigurationKind::App
                    | open_deveco_core::RunConfigurationKind::Native => {
                        logs.extend(super::debug::run_configuration_blocking(
                            services,
                            root,
                            &target,
                            cancel,
                            &snapshot.workspace,
                        )?);
                    }
                    _ => {
                        return Err(format!(
                            "Configuration '{}' ({:?}) cannot run as a Before-Launch step",
                            target.name, target.kind
                        ));
                    }
                }
                if cancel.requested() {
                    return Err("Before-Launch cancelled".into());
                }
            }
            open_deveco_core::BeforeLaunchStep::ExternalTool { command } => {
                logs.extend(execute_external_tool_step(
                    services,
                    root,
                    command,
                    cancel.shared_flag(),
                )?);
            }
        }
    }
    if cancel.requested() {
        return Err("Before-Launch cancelled".into());
    }
    Ok(logs)
}

fn execute_external_tool_step(
    services: &open_deveco_core::AppServices,
    root: &std::path::Path,
    command: &str,
    cancelled: std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> Result<Vec<String>, String> {
    let cmd = command.trim();
    if cmd.is_empty() {
        return Err("Before-Launch external tool command is empty".into());
    }
    if cancelled.load(std::sync::atomic::Ordering::Acquire) {
        return Err("Before-Launch external tool cancelled".into());
    }
    let prefix = open_deveco_core::model::developer_tools::ExternalTool::PREFIX;
    let action = services
        .plugin_tools
        .actions(root)
        .into_iter()
        .find(|action| action.id.starts_with(prefix) && (action.id == cmd || action.title == cmd))
        .ok_or_else(|| {
            format!(
                "Unapproved Before-Launch external tool '{cmd}': it is not configured or was deleted; configure and approve it under External Tools"
            )
        })?;
    let request = open_deveco_core::plugin::ToolRequest {
        id: action.id,
        operation: open_deveco_core::plugin::TestRequest::Run,
        generation: action.generation,
        workspace: root.to_owned(),
        breakpoints: Vec::new(),
        cancelled,
    };
    match services.plugin_tools.run(request)? {
        open_deveco_core::plugin::ToolResult::External {
            stdout,
            stderr,
            success,
            status,
        } => {
            let mut logs = vec![format!("[external-tool] {cmd}")];
            logs.extend(
                stdout
                    .lines()
                    .chain(stderr.lines())
                    .filter(|l| !l.trim().is_empty())
                    .take(128)
                    .map(str::to_owned),
            );
            if !success {
                return Err(format!("External tool '{cmd}' failed ({status})"));
            }
            Ok(logs)
        }
        open_deveco_core::plugin::ToolResult::Output(text) => Ok(text
            .lines()
            .filter(|l| !l.trim().is_empty())
            .take(128)
            .map(str::to_owned)
            .collect()),
        _ => Err(format!("Unexpected result from external tool '{cmd}'")),
    }
}

pub(super) fn trigger_plugin_execution(
    active: &open_deveco_core::RunConfiguration,
    debug: bool,
) -> Result<(), String> {
    if build_busy() || run_output::conflicting_busy() {
        return Err(nsh_core::t!("run_anything.busy").to_string());
    }
    let services = app_services();
    if debug {
        let catalog = services.plugins.catalog();
        let supports_debug =
            open_deveco_core::plugin::find_run_configuration_type(&catalog, &active.plugin_type)
                .is_some_and(|spec| spec.supports_debug);
        if !supports_debug {
            let reason = format!(
                "Run configuration '{}' ({}) does not support Debug mode",
                active.name, active.plugin_type
            );
            state().update(|s| {
                s.status_message = StatusText::Custom(reason.clone().into());
                push_log(s, format!("[plugin] {reason}"));
                run_output::rejected(s, active, &reason);
            });
            return Err(reason);
        }
    }
    let root = current_project_root();
    let snapshot = state().with_untracked(BeforeLaunchSnapshot::capture);
    let cfg = active.clone();
    let (job, tx) = execution::Job::channel(if debug {
        Activity::Debug
    } else {
        Activity::Run
    });
    let cancel = job.token();
    let output = OutputActivation::from_config(&cfg);
    let output_tx = Some(run_output::begin(
        &cfg,
        &cfg.name,
        &cfg.module_name,
        &cfg.plugin_type,
        output,
        debug,
    ));
    state().update(|s| {
        s.job = Some(job);
        build_output::begin(s, None, output);
        s.status_message = StatusText::Custom(format!("[plugin] {}…", cfg.name).into());
        push_log(
            s,
            format!(
                "[plugin] {} '{}' ({})",
                if debug { "Debugging" } else { "Running" },
                cfg.name,
                cfg.plugin_type
            ),
        );
    });
    std::thread::spawn(move || {
        let mut collected_logs = Vec::new();
        let outcome = execute_before_launch_steps(&services, &root, &cfg, &snapshot, &cancel, 0)
            .and_then(|before_logs| {
                collected_logs.extend(before_logs);
                open_deveco_core::plugin::execute_plugin_run_configuration(
                    &services.plugins,
                    &cfg,
                    &root,
                    debug,
                    Some(cancel.flag()),
                )
            });
        let plugin_summary = outcome
            .as_ref()
            .map(|o| o.summary.clone())
            .unwrap_or_default();
        let report = match outcome {
            Ok(out) => {
                collected_logs.extend(out.logs);
                if !out.summary.is_empty() {
                    collected_logs.push(out.summary);
                }
                if let Some(sender) = output_tx {
                    for line in &collected_logs {
                        let _ =
                            sender.send(run_output::Event::Message(String::new(), line.clone()));
                    }
                    let _ = sender.send(run_output::Event::Launched("plugin".into(), None));
                }
                Ok(BuildReport {
                    success: true,
                    logs: collected_logs,
                    ..Default::default()
                })
            }
            Err(err) => {
                if let Some(sender) = output_tx {
                    for line in &collected_logs {
                        let _ =
                            sender.send(run_output::Event::Message(String::new(), line.clone()));
                    }
                    let _ = sender.send(run_output::Event::Message(
                        String::new(),
                        format!("[error] {err}"),
                    ));
                }
                Err(err)
            }
        };
        let deploy_note = match &report {
            Ok(_) => Some(Ok(plugin_summary)),
            Err(err) => Some(Err(err.clone())),
        };
        let request = open_deveco_core::BuildRequest {
            workspace_root: root,
            module_name: cfg.module_name.clone(),
            product_name: cfg.product_name,
            target_name: cfg.target_name,
            build_mode: cfg.build_mode,
            target: Some(cfg.target),
            ..Default::default()
        };
        let _ = tx.send(BuildJobOutcome {
            kind: BuildJobKind::Run {
                request,
                additional: Vec::new(),
                launch_pid: None,
                profile: cfg.name,
                device_id: String::new(),
                bundle_name: cfg.module_name,
                ability_name: cfg.plugin_type,
            },
            report,
            deploy_note,
            started_hilog: false,
            debug_session: None,
        });
    });
    Ok(())
}

/// 轮询后台构建流、HiLog 流、DAP 调试快照与异步任务完成状态（UI 线程定时调用）。
pub fn poll_runtime_streams() {
    super::tasks::poll();
    super::hilog::poll_streams();
    super::arkui_x::poll();
    poll_reload();
    super::testing::poll();
    super::cloud::poll();
    native::poll();
    super::ai::poll();
    super::mcp::poll();
    super::ohpm::poll_ohpm_streams();
    let services = app_services();
    debug_sessions::poll(&services.dap);
    let active_debug_sid = live_session_id();
    let live_debug_snap = active_debug_sid
        .as_deref()
        .and_then(|sid| services.dap.snapshot(sid));

    let mut disconnected = false;
    let finished = match state().with_untracked(|s| s.job.as_ref().and_then(execution::Job::result))
    {
        Some(Ok(outcome)) => Some(outcome),
        Some(Err(mpsc::TryRecvError::Disconnected)) => {
            disconnected = true;
            None
        }
        Some(Err(mpsc::TryRecvError::Empty)) | None => None,
    };

    // start_hilog replaces the device queue. Hand off its owner before
    // draining the first batch, so it cannot be tagged as the old device.
    let hilogs = if finished.as_ref().is_some_and(|o| o.started_hilog) {
        Vec::new()
    } else {
        super::hilog::drain(services.device.as_ref())
    };

    // A completed job has already sent its last line. Drain after reading the
    // outcome so it cannot turn up on a different tab in the next poll.
    let mut streamed = services.build.drain_output();
    if activity() == Some(Activity::Packages) && !streamed.is_empty() {
        super::ohpm_tools::progress(&streamed);
    }
    let messages = services.device.drain_launch_messages();
    let running = activity() == Some(Activity::Run);
    let launch_only = running && run_output::launch_only();
    let mut run_messages = Vec::new();
    if !messages.is_empty() {
        state().update(|s| {
            for message in messages {
                if let Err(line) = debug_sessions::route_message(s, message) {
                    run_messages.push(line);
                }
            }
        });
    }
    run_output::poll(run_messages, &hilogs);
    let run_finished = running && finished.is_some();
    let cancelled = cancelling();
    let cross = finished
        .as_ref()
        .filter(|_| running && !cancelled)
        .and_then(super::arkui_x::deployment);
    if let Some(outcome) = finished.as_ref()
        && let Some(result) = super::compound::outcome_from_job(outcome, cancelled)
    {
        super::compound::record_outcome(result);
    }
    if disconnected {
        super::compound::record_outcome(super::compound::ChildOutcome::Failed(
            nsh_core::t!("status.task_lost").to_string(),
        ));
    }
    let run_message = finished.as_ref().filter(|_| running).and_then(|outcome| {
        if cancelled {
            Some(nsh_core::t!("status.task_stopped"))
        } else {
            match &outcome.report {
                Err(e) => Some(e.clone()),
                Ok(report) if !report.success => Some(nsh_core::t!("status.build_failed")),
                _ if cross.is_some() => Some(nsh_core::t!("cross.deploying")),
                _ => outcome
                    .deploy_note
                    .as_ref()
                    .and_then(|n| n.as_ref().err())
                    .cloned(),
            }
        }
    });
    let mut completed = false;
    if let Some(outcome) = &finished {
        let success = !cancelled
            && outcome.report.as_ref().is_ok_and(|report| report.success)
            && !matches!(outcome.deploy_note, Some(Err(_)));
        let failed = matches!(&outcome.kind, BuildJobKind::Debug { peers, .. }
            if debug_sessions::failed(peers) || !matches!(outcome.debug_session, Some(Ok(_))));
        completed = success
            && !failed
            && (!matches!(outcome.kind, BuildJobKind::Run { .. })
                || matches!(outcome.deploy_note, Some(Ok(_))));
        if matches!(outcome.kind, BuildJobKind::Build) {
            let package = outcome
                .report
                .as_ref()
                .ok()
                .filter(|_| success)
                .and_then(|r| r.artifact.as_ref())
                .filter(|a| a.signed && a.target == BuildTarget::App);
            super::cloud::package_built(package);
        }
        crate::plugins::build_finished(success, failed);
        if !launch_only && outcome.report.is_ok() {
            native::prepare(true);
        }
    }
    let ohpm_op_done = {
        let inbox = ohpm_op_rx_slot();
        let mut guard = inbox.lock().unwrap_or_else(|e| e.into_inner());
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
    }
    .filter(|out| out.root == current_project_root());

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
            notices::job(false, false, s.status_message.resolve());
            s.output.stream(std::mem::take(&mut streamed));
            if !running {
                push_log(s, nsh_core::t!("status.task_lost"));
            }
            if !launch_only && lost != Some(Activity::Packages) {
                s.output.finish(false, false, None);
            }
        });
    }
    if disconnected && running {
        run_output::finish(Some(&nsh_core::t!("status.task_lost")));
    }
    let ohpm_op_result = ohpm_op_done.map(|mut op| {
        let mut refreshed_mods = None;
        if op.report.as_ref().is_ok_and(|r| r.success) {
            let root = current_project_root();
            let mods_result = services
                .project
                .list_ohpm_modules(&root)
                .map_err(|e| e.to_string());
            if let Some(before) = &op.before_deps {
                match mods_result {
                    Ok(mods) => {
                        match mods.iter().find(|m| {
                            super::ohpm::same_package_path(&m.oh_package_path, &op.manifest)
                        }) {
                            Some(after) => match super::ohpm::verify_preserved_dependencies(
                                before, after, &op.op,
                            ) {
                                Ok(()) => refreshed_mods = Some(mods),
                                Err(deps) => {
                                    op.report = Err(nsh_core::t!(
                                        "panels.ohpm_deps_changed",
                                        deps = deps.join(", ")
                                    ));
                                }
                            },
                            None => {
                                op.report = Err(nsh_core::t!(
                                    "panels.ohpm_deps_changed",
                                    deps = op.manifest.display().to_string()
                                ));
                            }
                        }
                    }
                    Err(e) => {
                        op.report = Err(e);
                    }
                }
            } else if let Ok(mods) = mods_result {
                refreshed_mods = Some(mods);
            }
        }
        if op.report.as_ref().is_ok_and(|r| r.success) {
            super::ohpm::sync_open_package_files(&op.dir, &op.manifest, op.project_scope);
            let root = current_project_root();
            if let Ok(project) = app_services().project.detect_project(&root) {
                super::project::refresh_structure(project);
            }
        }
        (op, refreshed_mods)
    });
    let debug_changed = active_debug_sid.is_some()
        && state().with_untracked(|s| s.debug_snapshot != live_debug_snap);

    if streamed.is_empty()
        && hilogs.is_empty()
        && finished.is_none()
        && ohpm_op_result.is_none()
        && !debug_changed
        && !super::compound::is_active()
    {
        return;
    }

    let mut jump_to_paused: Option<(PathBuf, u32, u32)> = None;
    let mut follow_up_cpp: Option<PathBuf> = None;

    super::hilog::append(hilogs);
    if let Some(outcome) = finished.as_ref().filter(|o| o.started_hilog)
        && let BuildJobKind::Run { device_id, .. } | BuildJobKind::Debug { device_id, .. } =
            &outcome.kind
    {
        super::hilog::started(
            device_id,
            matches!(outcome.kind, BuildJobKind::Debug { .. }),
        );
    }
    state().update(|s| {
        s.output.stream(streamed);
        if let Some(snap) = live_debug_snap.filter(|_| debug_changed) {
            let previous = s
                .debug_snapshot
                .as_ref()
                .map(|s| s.console_lines.as_slice())
                .unwrap_or_default();
            debug_sessions::append_delta(&mut s.debug_console_logs, previous, &snap.console_lines);
            if s.debug_snapshot
                .as_ref()
                .is_none_or(|old| old.revision != snap.revision)
            {
                s.hover_tooltip = None;
                if matches!(s.status_message, StatusText::DebugNotice(_)) {
                    s.status_message = StatusText::Key("status.ready");
                }
            }
            if matches!(snap.status, DebugSessionStatus::Paused { .. }) {
                if let Some(top) = snap
                    .frames
                    .iter()
                    .find(|f| Some(f.id) == snap.selected_frame_id)
                {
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
            s.clear_debug_session();
        }
        if let Some((op_out, refreshed_mods)) = ohpm_op_result {
            s.job = None;
            s.ohpm_busy = false;
            if let Some(mods) = refreshed_mods {
                s.ohpm_modules = mods;
                if s.ohpm_selected_module >= s.ohpm_modules.len() {
                    s.ohpm_selected_module = 0;
                }
            }
            let succeeded = op_out.report.as_ref().is_ok_and(|r| r.success);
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
            notices::job(succeeded, cancelled, msg.clone().into());
            s.ohpm_notice = Some(msg.clone().into());
            s.status_message = StatusText::Custom(msg.clone().into());
            push_log(s, msg);
        }
        if let Some(outcome) = finished {
            s.job = None;
            let sync_job = matches!(&outcome.kind, BuildJobKind::Sync);
            if sync_job {
                follow_up_cpp = s.sync_follow_up_cpp.take();
            }
            if cancelled {
                if let Some(Ok(snapshot)) = outcome.debug_session {
                    super::debug::release(snapshot.session_id);
                }
                if matches!(
                    s.initial_sync_status,
                    super::trust::InitialSyncStatus::Running
                ) {
                    s.initial_sync_status = super::trust::InitialSyncStatus::Idle;
                }
                s.status_message = StatusText::Key("status.task_stopped");
                notices::job(false, true, s.status_message.resolve());
                if !launch_only {
                    push_log(s, nsh_core::t!("status.task_stopped"));
                    s.output.finish(false, true, None);
                }
                return;
            }
            match outcome.report {
                Ok(rep) => {
                    if !launch_only {
                        // Device installation and startup have their own result.
                        let built = if running { rep.success } else { completed };
                        s.output.finish(built, false, Some(&rep));
                        if !matches!(outcome.kind, BuildJobKind::Sync) {
                            s.analysis.record(&rep);
                        }
                        s.diagnostics = rep.diagnostics;
                    }
                    let mut kind = outcome.kind;
                    let mut debug_reveal = None;
                    if let BuildJobKind::Debug { peers, output, .. } = &mut kind {
                        if !peers.is_empty() {
                            debug_reveal = Some(*output);
                        }
                        debug_sessions::register_peers(s, std::mem::take(peers));
                    }
                    match kind {
                        BuildJobKind::Sync => {
                            if rep.success {
                                super::banners::sync_started(s);
                                s.sync_error = None;
                                if matches!(
                                    s.initial_sync_status,
                                    super::trust::InitialSyncStatus::Running
                                ) {
                                    s.initial_sync_status = super::trust::InitialSyncStatus::Idle;
                                }
                                s.status_message = StatusText::Custom(
                                    format!(
                                        "{} ({} ms)",
                                        nsh_core::t!("status.sync_completed"),
                                        rep.elapsed_ms
                                    )
                                    .into(),
                                );
                            } else {
                                let detail = s
                                    .diagnostics
                                    .iter()
                                    .find(|d| d.severity == DiagnosticSeverity::Error)
                                    .map(|d| d.message.clone())
                                    .unwrap_or_default();
                                if matches!(
                                    s.initial_sync_status,
                                    super::trust::InitialSyncStatus::Running
                                ) {
                                    let message = if detail.trim().is_empty() {
                                        nsh_core::t!("trust.initial_sync_failed").to_string()
                                    } else {
                                        format!(
                                            "{}: {}",
                                            nsh_core::t!("trust.initial_sync_failed"),
                                            detail.trim()
                                        )
                                    };
                                    s.initial_sync_status =
                                        super::trust::InitialSyncStatus::Failed(message);
                                }
                                s.sync_error = Some(detail);
                                s.banner_dismissed.remove("sync-failed");
                                s.status_message = StatusText::Key("status.sync_failed");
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
                                    let mut line = format!(
                                        "[build] {}{}",
                                        nsh_core::t!("status.built_artifact"),
                                        art.output_path.display()
                                    );
                                    if !matches!(art.target, BuildTarget::ArkUiX(_)) {
                                        let status = nsh_core::t!(if art.signed {
                                            "build_log.signed"
                                        } else {
                                            "build_log.unsigned"
                                        });
                                        line.push_str(&format!(" ({status})"));
                                    }
                                    push_log(s, line);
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
                            }
                        }
                        BuildJobKind::Run {
                            device_id,
                            bundle_name,
                            ability_name,
                            request,
                            additional,
                            launch_pid,
                            profile,
                        } => match outcome.deploy_note {
                            Some(Ok(msg)) => {
                                s.reload = rep
                                    .artifact
                                    .filter(|a| rep.reload_ready && a.target == BuildTarget::Hap)
                                    .map(|a| ReloadTarget {
                                        device_id: device_id.clone(),
                                        request,
                                        additional,
                                        bundle: bundle_name.clone(),
                                        session: None,
                                        launch_pid,
                                        profile,
                                        pending: None,
                                        installed: a.output_path,
                                    });
                                s.status_message = StatusText::Custom(msg.into());
                            }
                            Some(Err(err)) => {
                                s.status_message =
                                    StatusText::Custom(format_err_detail(&err).into());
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
                                    s.open_tool(BottomTab::Problems);
                                }
                            }
                        },
                        BuildJobKind::Debug {
                            peers: _,
                            output,
                            device_id,
                            bundle_name,
                            ability_name,
                            request,
                            additional,
                            launch_pid,
                            profile,
                        } => match outcome.debug_session {
                            Some(Ok(snap)) => {
                                s.reload = rep
                                    .artifact
                                    .filter(|a| rep.reload_ready && a.target == BuildTarget::Hap)
                                    .map(|a| ReloadTarget {
                                        device_id,
                                        request,
                                        additional,
                                        bundle: bundle_name.clone(),
                                        session: Some(snap.session_id.clone()),
                                        launch_pid,
                                        profile,
                                        pending: None,
                                        installed: a.output_path,
                                    });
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
                                debug_reveal = Some(output);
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
                                s.debug_console_logs.push(
                                    format!("[dap] {}: {err}", nsh_core::t!("interaction.error"))
                                        .into(),
                                );
                                push_log(
                                    s,
                                    format!("[dap] {}: {err}", nsh_core::t!("status.debug_failed")),
                                );
                                debug_reveal = Some(output);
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
                                    s.open_tool(BottomTab::Problems);
                                }
                            }
                        },
                    }
                    if let Some(activation) = debug_reveal {
                        s.reveal_output(BottomTab::Debug, activation);
                    }
                }
                Err(err) => {
                    let msg = crate::i18n::localize_build_error(&format_err_detail(&err));
                    if sync_job
                        && matches!(
                            s.initial_sync_status,
                            super::trust::InitialSyncStatus::Running
                        )
                    {
                        let detail = if msg.trim().is_empty() {
                            nsh_core::t!("trust.initial_sync_failed").to_string()
                        } else {
                            format!(
                                "{}: {}",
                                nsh_core::t!("trust.initial_sync_failed"),
                                msg.trim()
                            )
                        };
                        s.initial_sync_status = super::trust::InitialSyncStatus::Failed(detail);
                        s.sync_error = Some(msg.clone());
                        s.banner_dismissed.remove("sync-failed");
                    }
                    s.status_message = StatusText::Custom(
                        format!("{}{}", nsh_core::t!("status.pipeline_error"), msg).into(),
                    );
                    if !launch_only {
                        push_log(
                            s,
                            format!("[build] {}: {msg}", nsh_core::t!("status.build_failed")),
                        );
                        s.output.finish(false, false, None);
                    }
                }
            }
            notices::job(completed, false, s.status_message.resolve());
        }
    });

    if run_finished {
        run_output::finish(run_message.as_deref());
        if let Some(run) = cross {
            super::arkui_x::launch(run);
        }
    }
    if let Some((file, line, col)) = jump_to_paused {
        open_diagnostic_location(file, line, col);
    }
    if let Some(root) = follow_up_cpp {
        super::native::configure_after_create(&root);
    }
    super::compound::tick();
}

pub fn trigger_preview() {
    let active = super::editor::active_file_snapshot().map(|(path, content)| (path, Some(content)));
    super::preview::request(active);
    open_previewer();
}

pub(crate) fn open_previewer() {
    state().update(|s| {
        s.open_tool(RightPanelTab::Previewer);
        s.preview_revision = s.preview_revision.wrapping_add(1);
    });
}

pub fn trigger_profiler() {
    state().update(|s| s.open_tool(BottomTab::Profiler));
}

pub fn set_status_custom(msg: impl Into<SharedString>) {
    let msg = msg.into();
    state().update(|s| {
        s.status_message = StatusText::Custom(msg);
    });
}

pub(crate) fn set_debug_notice(msg: impl Into<SharedString>) {
    let msg = msg.into();
    state().update(|s| {
        s.status_message = StatusText::DebugNotice(msg);
    });
}

pub fn diagnostics_counts() -> (usize, usize) {
    state().with(|s| {
        let mut errs = 0usize;
        let mut warns = 0usize;
        for d in s.native_diagnostics.iter().chain(&s.diagnostics) {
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

#[derive(Debug, Clone)]
pub(super) struct ReloadTarget {
    device_id: String,
    request: BuildRequest,
    bundle: String,
    installed: PathBuf,
    additional: Vec<(BuildRequest, PathBuf)>,
    session: Option<String>,
    launch_pid: Option<u32>,
    profile: String,
    pending: Option<Instant>,
}

impl ReloadTarget {
    fn active(&self, s: &IdeState) -> bool {
        let profile = configurations::active(s);
        s.project.root == self.request.workspace_root
            && s.selected_device_id.as_ref() == Some(&self.device_id)
            && self.profile == profile.name
            && profile.product_name == self.request.product_name
            && profile.module_name == self.request.module_name
            && profile.target_name == self.request.target_name
            && profile.build_mode == BuildMode::Debug
            && profile.target == BuildTarget::Hap
            && profile.build_backend.unwrap_or(s.toolchain.build_backend)
                == self.request.toolchain.build_backend
            && (self.additional.is_empty() && !profile.multi_deploy
                || configurations::deployment_requests(s).is_ok_and(|requests| {
                    requests
                        .iter()
                        .skip(1)
                        .eq(self.additional.iter().map(|(req, _)| req))
                }))
            && configurations::active_bundle(s) == self.bundle
            && self.session.as_deref() == s.live_session_id()
    }
    fn source(&self, path: &std::path::Path) -> bool {
        // The backend resolves the selected sourceRoots. Coalesce saves in
        // deployed modules only, including overlays and non-code resources.
        self.modules().any(|(req, _)| {
            let module = req
                .module_root
                .clone()
                .unwrap_or_else(|| req.workspace_root.join(&req.module_name));
            let Ok(name) = path.strip_prefix(module) else {
                return false;
            };
            !name.components().any(|part| {
                matches!(part, std::path::Component::ParentDir)
                    || matches!(
                        part.as_os_str().to_str(),
                        Some("build" | ".hvigor" | "oh_modules" | "node_modules")
                    )
            }) && (matches!(
                name.extension().and_then(|ext| ext.to_str()),
                Some("ets" | "ts" | "js" | "mjs" | "cjs")
            ) || name.iter().any(|part| part == "resources"))
        })
    }

    fn modules(&self) -> impl Iterator<Item = (&BuildRequest, &PathBuf)> {
        std::iter::once((&self.request, &self.installed))
            .chain(self.additional.iter().map(|(req, path)| (req, path)))
    }
}

pub(super) fn saved(s: &mut IdeState, path: &std::path::Path) {
    if automatic_updates(s)
        && s.reload
            .as_ref()
            .is_some_and(|d| d.launch_pid.is_some() && d.active(s) && d.source(path))
        && let Some(target) = s.reload.as_mut()
    {
        target.pending = Some(Instant::now());
    }
}

// Coalesce saves during a build. Only one signed HQF may be in flight. The
// existing runtime pump drives the queue, so closing a window drops its work.
pub(super) fn automatic_updates(s: &IdeState) -> bool {
    use open_deveco_core::model::developer_tools::HotSwap;
    match s.preferences.developer_tools.debugger.hot_swap {
        HotSwap::Configuration => configurations::active(s).auto_apply,
        HotSwap::Manual => false,
        HotSwap::OnSave => true,
    }
}

fn poll_reload() {
    let due = state().with_untracked(|s| {
        let d = s.reload.as_ref()?;
        let saved = d.pending?;
        if !d.active(s) || !automatic_updates(s) {
            return Some(false);
        }
        (s.activity().is_none()
            && saved.elapsed() >= Duration::from_millis(250)
            && !s.files.iter().any(|f| f.dirty))
        .then_some(true)
    });
    match due {
        Some(true) => apply(true, false),
        Some(false) => state().update(|s| {
            if let Some(d) = s.reload.as_mut() {
                d.pending = None
            }
        }),
        None => (),
    }
}

pub(super) fn stopped(device: &str, bundle: &str) {
    state().update(|s| {
        if s.reload
            .as_ref()
            .is_some_and(|r| r.session.is_none() && r.device_id == device && r.bundle == bundle)
        {
            s.reload = None;
        }
    });
}

pub(crate) fn can_reload() -> bool {
    !run_output::stopping()
        && state()
            .with(|s| s.activity().is_none() && s.reload.as_ref().is_some_and(|d| d.active(s)))
}

pub(crate) fn apply_changes() {
    apply(false, false)
}

pub(crate) fn apply_changes_and_restart() {
    apply(false, true)
}

fn apply(automatic: bool, restart: bool) {
    if !can_reload() {
        return;
    }
    if !automatic
        && state().with_untracked(|s| s.active_file_index.is_some_and(|i| s.files[i].dirty))
    {
        save_active_file();
    }
    if state().with_untracked(|s| s.files.iter().any(|f| f.dirty)) {
        state().update(|s| {
            s.status_message = StatusText::DebugNotice(nsh_core::t!("debugger.save_first").into())
        });
        return;
    }
    let Some(deploy) = state().with_untracked(|s| s.reload.clone()) else {
        return;
    };
    let ability = state().with_untracked(|s| {
        let name = configurations::active(s).ability_name.clone();
        if name.is_empty() {
            "EntryAbility".into()
        } else {
            name
        }
    });
    let job = execution::Job::new(Activity::Build(BuildTask::HotReload));
    let cancel = job.token();
    let owner = job.token();
    let started = deploy.pending.unwrap_or_else(Instant::now);
    state().update(|s| {
        if let Some(d) = s.reload.as_mut() {
            d.pending = None
        }
        s.job = Some(job);
        s.status_message = StatusText::Key("debugger.applying");
    });
    let services = app_services();
    crate::plugins::app_owner().run(move || {
        spawn(async move {
            let build = deploy.clone();
            let no_target = nsh_core::t!("failures.no_target");
            let restarted = nsh_core::t!("failures.restarted");
            let prepared = blocking(move || {
                let req = &build.request;
                services.device.configure_toolchain(&req.toolchain);
                let pid = services
                    .device
                    .resolve_pid(&build.device_id, &build.bundle)?
                    .ok_or(CoreError::ProcessFailed(no_target))?;
                if build.launch_pid.is_some_and(|launch| launch != pid) {
                    return Err(CoreError::ProcessFailed(restarted));
                }
                let mut patches = Vec::new();
                for (request, path) in build.modules() {
                    cancel.check()?;
                    services.project.validate_syscap(request, cancel.flag())?;
                    cancel.check()?;
                    if let Some(patch) = services.build.build_update(request, path)? {
                        patches.push((request.clone(), patch));
                    }
                }
                cancel.check()?;
                Ok((pid, patches, cancel))
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|res| res.map_err(|e| e.to_string()));
            if !owner.owns_job() {
                return;
            }
            let outcome = match prepared {
                Err(error) => Err(error),
                Ok(_)
                    if !state().with_untracked(|s| {
                        s.reload.is_some()
                            && deploy.active(s)
                            && (!automatic || automatic_updates(s))
                    }) =>
                {
                    Err(nsh_core::t!("hvigor.changed"))
                }
                Ok((pid, patches, cancel)) => {
                    let services = app_services();
                    let changed = nsh_core::t!("failures.changed");
                    blocking(move || {
                        let applied = !patches.is_empty();
                        for (request, patch) in patches {
                            if services
                                .device
                                .resolve_pid(&deploy.device_id, &deploy.bundle)?
                                != Some(pid)
                            {
                                return Err(CoreError::ProcessFailed(changed));
                            }
                            cancel.check()?;
                            services
                                .device
                                .apply_patch(&deploy.device_id, &patch.package)?;
                            // Once accepted, the device has this module's code even
                            // if another module or the debugger subsequently fails.
                            services.build.patch_applied(&request, &patch)?;
                            if let (Some(id), Some(map)) = (&deploy.session, patch.source_map) {
                                services.dap.update_source_map(id, &map)?;
                            }
                        }
                        if restart {
                            cancel.check()?;
                            let _ = services
                                .device
                                .force_stop_bundle(&deploy.device_id, &deploy.bundle);
                            services
                                .device
                                .launch_ability(&open_deveco_core::LaunchConfig {
                                    device_id: deploy.device_id.clone(),
                                    bundle_name: deploy.bundle.clone(),
                                    ability_name: ability,
                                    ..Default::default()
                                })?;
                        }
                        Ok::<bool, CoreError>(applied)
                    })
                    .await
                    .map_err(|e| e.to_string())
                    .and_then(|v| v.map_err(|e| e.to_string()))
                }
            };
            if !owner.owns_job() {
                return;
            }
            state().update(|s| {
                s.job = None;
                let message = outcome
                    .map(|applied| {
                        if applied {
                            nsh_core::t!("debugger.applied")
                        } else {
                            nsh_core::t!("debugger.unchanged")
                        }
                    })
                    .unwrap_or_else(|error| error);
                let text = format!("{message} ({} ms)", started.elapsed().as_millis());
                push_log(s, format!("[quickfix] {text}"));
                s.debug_console_logs.push(text.clone().into());
                s.status_message = StatusText::DebugNotice(text.into());
            });
        });
    });
}

pub(crate) fn release_modules() -> Vec<ModuleInfo> {
    state().with(|s| {
        s.project
            .modules
            .iter()
            .filter(|module| !super::tree_view::module_unloaded(s, &module.name))
            .cloned()
            .collect()
    })
}

// A release may contain several products with distinct API levels and
// module directories. Check the complete batch before the first build.
fn validate_release_modules(
    root: &std::path::Path,
    tools: &ToolchainSettings,
    plans: &[ReleasePlan],
    mut validate: impl FnMut(&BuildRequest) -> CoreResult<()>,
) -> CoreResult<()> {
    for plan in plans {
        for module in &plan.modules {
            validate(&BuildRequest {
                workspace_root: root.to_owned(),
                module_root: Some(module.directory.clone()),
                module_name: module.name.clone(),
                product_name: plan.product.clone(),
                target_name: module.target.clone(),
                target: Some(match module.kind {
                    ModuleKind::Har => BuildTarget::Har,
                    ModuleKind::Hsp => BuildTarget::Hsp,
                    _ => BuildTarget::App,
                }),
                build_mode: BuildMode::from(plan.build_mode.as_str()),
                toolchain: tools.clone(),
                ..Default::default()
            })?;
        }
    }
    Ok(())
}

/// Share Build output, activity tracking and cancellation with normal tasks.
pub(crate) fn release_products(
    products: Vec<String>,
    mode: String,
    done: impl FnOnce(Result<Vec<ReleaseArchive>, String>) + 'static,
) {
    if build_busy() || has_dirty_path(|_| true) {
        done(Err(nsh_core::t!("release.save_first")));
        return;
    }
    let root = current_project_root();
    let tools = current_toolchain();
    let memory = state().with(|s| s.preferences.developer_tools.memory.clone());
    let services = app_services();
    super::cloud::begin_release();
    let job = execution::Job::new(Activity::Build(BuildTask::Build));
    let owner = job.token();
    let cancel = job.token();
    state().update(|s| {
        s.job = Some(job);
        build_output::begin(s, None, OutputActivation::Show);
        s.status_message = StatusText::Key("release.running");
        push_log(s, format!("[release] {}", products.join(", ")));
    });
    crate::plugins::app_owner().run(move || {
        spawn(async move {
            let result = blocking(move || {
                let plans = products
                    .iter()
                    .map(|p| services.project.release_plan_for_mode(&root, p, &mode))
                    .collect::<CoreResult<Vec<_>>>()?;
                validate_release_modules(&root, &tools, &plans, |request| {
                    cancel.check()?;
                    services.project.validate_syscap(request, cancel.flag())
                })?;
                cancel.check()?;
                services
                    .build
                    .release_with_memory(&root, &tools, &plans, &memory)
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|v| v.map_err(|e| e.to_string()));
            if !owner.owns_job() {
                return;
            }
            let cancelled = owner.requested();
            let result = if cancelled {
                Err(nsh_core::t!("status.task_stopped"))
            } else {
                result
            };
            state().update(|s| {
                s.output.finish(result.is_ok(), cancelled, None);
                s.job = None;
                s.status_message = match &result {
                    Ok(_) => StatusText::Key("release.success"),
                    Err(e) => {
                        push_log(s, e.clone());
                        StatusText::DebugNotice(e.clone().into())
                    }
                }
            });
            if let Ok(archives) = &result {
                super::cloud::archives_built(archives);
            } else {
                super::cloud::discard_release();
            }
            done(result);
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[component]
    fn BaseRequestRelevanceHarness() -> impl IntoElement {
        let state = state();
        let current = state.with_untracked(|s| s.toolchain.build_backend);
        let mut config = RunConfiguration {
            name: "entry".into(),
            kind: RunConfigurationKind::App,
            module_name: "entry".into(),
            product_name: "default".into(),
            target_name: "default".into(),
            build_mode: BuildMode::Release,
            sign: true,
            extra_args: vec!["--flag".into()],
            environment: vec![("APP_ENV".into(), "1".into())],
            build_backend: Some(BuildBackend::Arkdown),
            ..Default::default()
        };
        let root = std::path::Path::new("demo");
        let app = state.with_untracked(|s| before_launch_base_request(s, root, &config));
        assert!(app.sign);
        assert_eq!(app.extra_args, vec!["--flag"]);
        assert_eq!(app.environment, vec![("APP_ENV".into(), "1".into())]);
        assert_eq!(app.toolchain.build_backend, BuildBackend::Arkdown);
        assert_eq!(app.build_mode, BuildMode::Release);

        for kind in [
            RunConfigurationKind::HvigorTask,
            RunConfigurationKind::Plugin,
        ] {
            config.kind = kind;
            let req = state.with_untracked(|s| before_launch_base_request(s, root, &config));
            assert!(!req.sign, "{kind:?}");
            assert_eq!(req.extra_args, vec!["--flag"], "{kind:?}");
            assert_eq!(
                req.environment,
                vec![("APP_ENV".into(), "1".into())],
                "{kind:?}"
            );
            assert_eq!(req.toolchain.build_backend, current, "{kind:?}");
            assert_eq!(req.module_name, "entry", "{kind:?}");
            assert_eq!(req.product_name, "default", "{kind:?}");
            assert_eq!(req.target_name, "default", "{kind:?}");
            assert_eq!(req.build_mode, BuildMode::Release, "{kind:?}");
        }

        for kind in [
            RunConfigurationKind::Attach,
            RunConfigurationKind::Compound,
            RunConfigurationKind::LocalTest,
            RunConfigurationKind::OhosTest,
        ] {
            config.kind = kind;
            let req = state.with_untracked(|s| before_launch_base_request(s, root, &config));
            assert!(!req.sign, "{kind:?}");
            assert!(req.extra_args.is_empty(), "{kind:?}");
            assert!(req.environment.is_empty(), "{kind:?}");
            assert_eq!(req.toolchain.build_backend, current, "{kind:?}");
        }
        text("verified")
    }

    #[test]
    fn before_launch_base_request_ignores_hidden_kind_fields() -> Result<(), String> {
        let mut app = nsh_testing::Headless::start(nsh_engine::EngineConfig::new(
            nsh_testing::windowed_root::<BaseRequestRelevanceHarness>(),
        ))
        .unwrap();
        app.wait_for("verified")
    }

    #[component]
    fn DiagnosticCounts() -> impl IntoElement {
        let diagnostic = |severity, file: &str| Diagnostic {
            file: file.into(),
            line: 1,
            column: 1,
            severity,
            message: String::new(),
            code: None,
            range: None,
        };
        state().update(|s| {
            use DiagnosticSeverity::*;
            s.diagnostics = vec![diagnostic(Error, "Index.ets"), diagnostic(Hint, "App.ets")];
            s.native_diagnostics = vec![
                diagnostic(Error, "app.cpp"),
                diagnostic(Error, "main.rs"),
                diagnostic(Warning, "lib.cj"),
                diagnostic(Information, "main.cpp"),
            ];
        });
        text(|| {
            let (errors, warnings) = diagnostics_counts();
            format!("errors={errors} warnings={warnings}")
        })
    }

    #[test]
    fn status_counts_include_native_and_source_errors_and_warnings() -> Result<(), String> {
        let config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<DiagnosticCounts>());
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("errors=3 warnings=1")
    }

    #[test]
    fn release_preflight_checks_each_product_and_stops_on_invalid_module() {
        let root = std::path::Path::new("workspace");
        let tools = ToolchainSettings {
            sdk_path: Some("sdk".into()),
            ..Default::default()
        };
        let plans = ["default", "watch", "other"].map(|product| ReleasePlan {
            product: product.into(),
            build_mode: "release".into(),
            modules: ["entry", "shared"]
                .map(|name| ReleaseModule {
                    name: name.into(),
                    kind: if name == "shared" {
                        ModuleKind::Hsp
                    } else {
                        ModuleKind::Entry
                    },
                    obfuscated: false,
                    directory: root.join("modules").join(name),
                    target: format!("{name}-{product}"),
                })
                .into(),
        });
        let mut seen = Vec::new();
        let result = validate_release_modules(root, &tools, &plans, |req| {
            assert_eq!(req.workspace_root, root);
            assert_eq!(req.toolchain, tools);
            assert_eq!(req.build_mode, BuildMode::Release);
            assert_eq!(
                req.target,
                Some(if req.module_name == "shared" {
                    BuildTarget::Hsp
                } else {
                    BuildTarget::App
                })
            );
            assert_eq!(
                req.module_root,
                Some(root.join("modules").join(&req.module_name))
            );
            seen.push(req.target_name.clone());
            if req.product_name == "watch" && req.module_name == "shared" {
                return Err(CoreError::InvalidInput("invalid SysCap".into()));
            }
            Ok(())
        });
        assert!(result.is_err());
        assert_eq!(
            seen,
            [
                "entry-default",
                "shared-default",
                "entry-watch",
                "shared-watch"
            ]
        );
    }
}

#[cfg(test)]
mod reload_tests {
    use super::*;
    #[test]
    fn only_saved_sources_in_the_running_module_qualify() {
        let target = ReloadTarget {
            request: BuildRequest {
                workspace_root: "demo".into(),
                module_name: "entry".into(),
                module_root: Some("demo/apps/mobile".into()),
                ..Default::default()
            },
            profile: "entry".into(),
            bundle: "org.demo".into(),
            device_id: "test".into(),
            installed: "demo.hap".into(),
            additional: Vec::new(),
            session: None,
            launch_pid: Some(1),
            pending: None,
        };
        assert!(target.source("demo/apps/mobile/src/main/ets/pages/Index.ets".as_ref()));
        for file in [
            "demo/entry/src/main/ets/Index.ets",
            "demo/apps/mobile/src/main/ets/../Index.ets",
            "demo/apps/mobile/src/main/ets/module.json5",
            "demo/apps/mobile/build/out.ts",
        ] {
            assert!(!target.source(file.as_ref()));
        }
    }
}

#[cfg(test)]
mod before_launch_tests;
#[cfg(test)]
mod workflow_tests;

#[cfg(test)]
mod sync_after_create_tests {
    use super::*;
    use crate::services::set_app_services;
    use open_deveco_core::cpp::{CMakeTarget, CppAssistant, CppClassTemplate};
    use open_deveco_core::{
        AppServices, BuildArtifact, BuildService, BuildTarget, LanguageBuildReport,
        LanguageBuildRequest, LanguageToolchainReport, LanguageToolchainService, ModuleInfo,
        ModuleKind, ModuleTargetInfo, ProductInfo, ProjectInfo, TextPosition, WorkspaceEdit,
    };
    use std::path::Path;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    #[derive(Default)]
    struct SyncMock {
        syncs: AtomicUsize,
    }

    impl BuildService for SyncMock {
        fn name(&self) -> &'static str {
            "sync-mock"
        }
        fn sync_project(&self, _: &Path) -> CoreResult<()> {
            unreachable!()
        }
        fn run_sync_for(&self, _: &BuildRequest) -> CoreResult<BuildReport> {
            self.syncs.fetch_add(1, Ordering::SeqCst);
            Ok(BuildReport {
                success: true,
                ..Default::default()
            })
        }
        fn build(&self, _: &Path, _: BuildTarget, _: bool) -> CoreResult<BuildArtifact> {
            unreachable!()
        }
    }

    #[derive(Default)]
    struct CppMock {
        refreshes: AtomicUsize,
    }

    impl CppAssistant for CppMock {
        fn targets(&self, _: &Path, _: &Path) -> CoreResult<Vec<CMakeTarget>> {
            Ok(Vec::new())
        }
        fn create(&self, _: &Path, _: &CppClassTemplate) -> CoreResult<WorkspaceEdit> {
            Err(CoreError::NotImplemented("create"))
        }
        fn insert_path(&self, _: &Path, _: &Path, _: TextPosition) -> CoreResult<WorkspaceEdit> {
            Err(CoreError::NotImplemented("insert"))
        }
        fn refresh(&self, _: &mut LanguageBuildRequest<'_>) -> CoreResult<LanguageBuildReport> {
            self.refreshes.fetch_add(1, Ordering::SeqCst);
            Ok(LanguageBuildReport {
                success: true,
                ..Default::default()
            })
        }
    }

    struct CppService(Arc<CppMock>);

    impl LanguageToolchainService for CppService {
        fn cpp_assistant(&self) -> Option<&dyn CppAssistant> {
            Some(self.0.as_ref())
        }
        fn name(&self) -> &'static str {
            "cpp-mock"
        }
        fn language(&self) -> LanguageId {
            LanguageId::Cpp
        }
        fn detect_toolchain(
            &self,
            _: Option<&Path>,
            _: &ToolchainSettings,
        ) -> LanguageToolchainReport {
            unreachable!()
        }
        fn build_command_preview(
            &self,
            _: &Path,
            _: &ToolchainSettings,
        ) -> CoreResult<Vec<String>> {
            Ok(Vec::new())
        }
    }

    struct Restore(AppServices);
    impl Drop for Restore {
        fn drop(&mut self) {
            set_app_services(self.0.clone())
        }
    }

    #[component]
    fn SyncHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        crate::store::seed_plugin_editor();
        let _timer = set_interval(Duration::from_millis(20), poll_runtime_streams);
        view().size_full().flex_col().child(
            nsh_base::button()
                .test_id("sync-create")
                .on_press(|| {
                    let root = std::env::temp_dir().join("open_deveco_sync_after_create");
                    state().update(|s| {
                        s.screen = AppScreen::Workspace;
                        s.project = ProjectInfo {
                            arkui_x: None,
                            name: "SyncApp".into(),
                            root: root.clone(),
                            bundle_name: Some("org.example.sync".into()),
                            modules: vec![ModuleInfo {
                                name: "entry".into(),
                                kind: ModuleKind::Entry,
                                root: root.join("entry"),
                                targets: vec![ModuleTargetInfo {
                                    name: "default".into(),
                                    apply_to_products: Vec::new(),
                                }],
                                abilities: Vec::new(),
                                device_types: vec!["phone".into()],
                            }],
                            products: vec![ProductInfo {
                                name: "default".into(),
                                ..Default::default()
                            }],
                            build_modes: vec!["debug".into()],
                        };
                        s.profiles = configurations::defaults(&s.project);
                        s.native_projects = vec![crate::store::native::test_cpp_project(
                            root.join("entry/src/main/cpp"),
                        )];
                        s.files.clear();
                    });
                    crate::store::scaffold::sync_after_create(&root, true);
                })
                .child(text("Sync after create")),
        )
    }

    #[test]
    fn creation_sync_chains_into_cmake_configuration() -> Result<(), String> {
        let original = app_services();
        let _restore = Restore(original.clone());
        let sync = Arc::new(SyncMock::default());
        let cpp = Arc::new(CppMock::default());
        let cpp_service: Arc<dyn LanguageToolchainService> = Arc::new(CppService(cpp.clone()));
        let build_service: Arc<dyn BuildService> = sync.clone();
        set_app_services(AppServices {
            build: build_service,
            cpp: cpp_service,
            ..crate::services::test_services()
        });
        let mut app = nsh_testing::Headless::start(nsh_engine::EngineConfig::new(
            nsh_testing::windowed_root::<SyncHarness>(),
        ))
        .unwrap();
        app.wait_for("id:sync-create")?;
        app.press("id:sync-create")?;
        app.wait_until("sync and cmake", Duration::from_secs(3), |_| {
            sync.syncs.load(Ordering::SeqCst) >= 1 && cpp.refreshes.load(Ordering::SeqCst) >= 1
        })
    }

    #[test]
    fn external_tool_before_launch_requires_approved_tool_and_routes_via_tool_service() {
        use open_deveco_core::plugin::{
            TestRequest, ToolAction, ToolRequest, ToolResult, ToolService,
        };
        struct MockToolHost {
            ran: std::sync::Mutex<Vec<ToolRequest>>,
            succeed: std::sync::atomic::AtomicBool,
        }
        impl ToolService for MockToolHost {
            fn actions(&self, _workspace: &std::path::Path) -> Vec<ToolAction> {
                vec![ToolAction {
                    id: format!(
                        "{}LintCheck",
                        open_deveco_core::model::developer_tools::ExternalTool::PREFIX
                    ),
                    title: "LintCheck".into(),
                    point: "run.task".into(),
                    generation: 7,
                    debugger: false,
                    test_cases: false,
                    test_coverage: false,
                    coverage_only: false,
                    test_debug: None,
                    discovery_events: Vec::new(),
                }]
            }
            fn run(&self, request: ToolRequest) -> Result<ToolResult, String> {
                self.ran.lock().unwrap().push(request);
                Ok(ToolResult::External {
                    stdout: "lint ok\n".into(),
                    stderr: String::new(),
                    success: self.succeed.load(Ordering::Acquire),
                    status: "exit status: 0".into(),
                })
            }
        }
        let host = Arc::new(MockToolHost {
            ran: std::sync::Mutex::new(Vec::new()),
            succeed: std::sync::atomic::AtomicBool::new(true),
        });
        let services = AppServices {
            plugin_tools: host.clone(),
            ..crate::services::test_services()
        };
        let dir = tempfile::tempdir().unwrap();
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));

        // Unapproved raw commands must fail closed without invoking host ToolService.
        let empty_err =
            execute_external_tool_step(&services, dir.path(), "   ", cancel.clone()).unwrap_err();
        assert!(empty_err.contains("empty"));
        let raw_err = execute_external_tool_step(&services, dir.path(), "rm -rf /", cancel.clone())
            .unwrap_err();
        assert!(raw_err.contains("Unapproved Before-Launch external tool"));
        assert!(raw_err.contains("not configured or was deleted"));
        assert!(host.ran.lock().unwrap().is_empty());

        // Approved host ExternalTool action executes cleanly via ToolService.
        let logs =
            execute_external_tool_step(&services, dir.path(), "LintCheck", cancel.clone()).unwrap();
        assert_eq!(logs, vec!["[external-tool] LintCheck", "lint ok"]);
        let calls = host.ran.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].operation, TestRequest::Run);
        assert_eq!(calls[0].generation, 7);
        assert_eq!(calls[0].workspace, dir.path());
        drop(calls);

        host.succeed.store(false, Ordering::Release);
        let fail_err =
            execute_external_tool_step(&services, dir.path(), "ide.external:LintCheck", cancel)
                .unwrap_err();
        assert!(fail_err.contains("failed"));
    }

    struct BeforeLaunchHvigorMock {
        calls: std::sync::Mutex<Vec<(BuildRequest, open_deveco_core::HvigorTask)>>,
    }

    impl BuildService for BeforeLaunchHvigorMock {
        fn name(&self) -> &'static str {
            "before-launch-hvigor-mock"
        }
        fn sync_project(&self, _: &std::path::Path) -> CoreResult<()> {
            Ok(())
        }
        fn build(&self, _: &std::path::Path, _: BuildTarget, _: bool) -> CoreResult<BuildArtifact> {
            unreachable!()
        }
        fn run_hvigor_task(
            &self,
            req: &BuildRequest,
            task: &open_deveco_core::HvigorTask,
        ) -> CoreResult<BuildReport> {
            self.calls.lock().unwrap().push((req.clone(), task.clone()));
            Ok(BuildReport {
                success: true,
                ..Default::default()
            })
        }
    }

    #[component]
    fn HvigorBeforeLaunchHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        let status = signal(String::new());
        view()
            .size_full()
            .flex_col()
            .child(
                nsh_base::button()
                    .test_id("run-hvigor-before-launch")
                    .on_press(move || {
                        let root = PathBuf::from("demo");
                        let module = |name: &str, target: &str| open_deveco_core::ModuleInfo {
                            name: name.into(),
                            kind: open_deveco_core::ModuleKind::Entry,
                            root: root.join(name),
                            targets: vec![open_deveco_core::ModuleTargetInfo {
                                name: target.into(),
                                apply_to_products: vec!["default".into()],
                            }],
                            abilities: Vec::new(),
                            device_types: Vec::new(),
                        };
                        let modules = vec![
                            module("entry", "entryTarget"),
                            module("feature", "featureTarget"),
                        ];
                        let original = state().with_untracked(|s| s.project.clone());
                        state().update(|s| {
                            s.project = open_deveco_core::ProjectInfo {
                                arkui_x: None,
                                name: "Demo".into(),
                                root: root.clone(),
                                bundle_name: Some("com.example.demo".into()),
                                modules: modules.clone(),
                                products: vec![open_deveco_core::ProductInfo {
                                    name: "default".into(),
                                    ..Default::default()
                                }],
                                build_modes: vec!["debug".into(), "release".into()],
                            };
                        });
                        let mock = Arc::new(BeforeLaunchHvigorMock {
                            calls: std::sync::Mutex::new(Vec::new()),
                        });
                        let services = AppServices {
                            build: mock.clone(),
                            ..crate::services::test_services()
                        };
                        let cfg = open_deveco_core::RunConfiguration {
                            name: "entry".into(),
                            module_name: "entry".into(),
                            product_name: "default".into(),
                            target_name: "entryTarget".into(),
                            before_launch: vec![
                                open_deveco_core::BeforeLaunchStep::HvigorTask {
                                    name: "assembleHap".into(),
                                    module: Some("feature".into()),
                                },
                                open_deveco_core::BeforeLaunchStep::HvigorTask {
                                    name: "assembleHap".into(),
                                    module: Some("entry".into()),
                                },
                                open_deveco_core::BeforeLaunchStep::HvigorTask {
                                    name: "assembleApp".into(),
                                    module: None,
                                },
                            ],
                            ..Default::default()
                        };
                        let job = execution::Job::new(Activity::Build(BuildTask::Build));
                        let cancel = job.token();
                        let snapshot = state().with_untracked(BeforeLaunchSnapshot::capture);
                        let logs = execute_before_launch_steps(
                            &services, &root, &cfg, &snapshot, &cancel, 0,
                        )
                        .expect("before-launch tasks should run");
                        state().update(|s| s.project = original);
                        assert!(logs.is_empty());
                        let calls = mock.calls.lock().unwrap();
                        assert_eq!(calls.len(), 3);

                        // Same-named module tasks must run on the module chosen in the step,
                        // with that module's applicable target rather than the config target.
                        assert_eq!(calls[0].0.module_name, "feature");
                        assert_eq!(calls[0].0.target_name, "featureTarget");
                        assert_eq!(
                            calls[0].0.module_root.as_deref(),
                            Some(root.join("feature").as_path())
                        );
                        assert_eq!(calls[0].0.target, Some(BuildTarget::Hap));
                        assert_eq!(
                            calls[0].1.module,
                            Some(("feature".into(), "featureTarget".into()))
                        );
                        assert_eq!(calls[0].1.name, "assembleHap");

                        assert_eq!(calls[1].0.module_name, "entry");
                        assert_eq!(calls[1].0.target_name, "entryTarget");
                        assert_eq!(
                            calls[1].1.module,
                            Some(("entry".into(), "entryTarget".into()))
                        );
                        assert_eq!(calls[1].1.name, "assembleHap");

                        assert_eq!(calls[2].1.module, None);
                        assert_eq!(calls[2].1.name, "assembleApp");
                        status.set("verified".into());
                    })
                    .child(text("Run before-launch")),
            )
            .child(text(move || status.get()))
    }

    #[test]
    fn hvigor_before_launch_executes_the_selected_module_and_target() -> Result<(), String> {
        let mut app = nsh_testing::Headless::start(nsh_engine::EngineConfig::new(
            nsh_testing::windowed_root::<HvigorBeforeLaunchHarness>(),
        ))
        .unwrap();
        app.wait_for("id:run-hvigor-before-launch")?;
        app.press("id:run-hvigor-before-launch")?;
        app.wait_for("verified")
    }
}

#[cfg(test)]
mod arkdown_upgrade_tests {
    use super::*;
    use crate::i18n::{LanguageOption, init_i18n};
    use std::sync::Mutex;

    const CURRENT: &str = "0.1.9";
    const MINIMUM: &str = "0.1.10";

    static TEST_LANGUAGE: Mutex<Option<LanguageOption>> = Mutex::new(None);

    fn text_for(screen: &nsh_testing::Screen, id: &str) -> Option<String> {
        screen
            .layout_nodes()
            .into_iter()
            .find(|node| node.test_id.as_deref() == Some(id))
            .and_then(|node| node.text)
            .map(|text| text.text.text.clone())
    }

    #[component]
    fn ArkdownUpgradeHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        let lang = TEST_LANGUAGE.lock().unwrap().unwrap_or(LanguageOption::En);
        init_i18n(lang);
        view()
            .size_full()
            .flex_col()
            .child(
                nsh_base::button()
                    .test_id("arkdown-upgrade-start")
                    .on_press(|| {
                        let notice = arkdown_upgrade_notice(CURRENT, MINIMUM);
                        show_tool_install_startup(ToolInstallKind::Arkdown, false, Some(&notice));
                    })
                    .child(text("start")),
            )
            .child(text(arkdown_install_detail).test_id("arkdown-upgrade-progress"))
            .child(text(status_message).test_id("arkdown-upgrade-status"))
            .child(
                text(|| output_logs().last().cloned().unwrap_or_default())
                    .test_id("arkdown-upgrade-log"),
            )
    }

    #[test]
    fn arkdown_upgrade_notice_renders_versions_in_status_progress_and_log() -> Result<(), String> {
        for lang in LanguageOption::ALL {
            *TEST_LANGUAGE.lock().unwrap() = Some(lang);
            let mut app = nsh_testing::Headless::start(nsh_engine::EngineConfig::new(
                nsh_testing::windowed_root::<ArkdownUpgradeHarness>(),
            ))
            .unwrap();
            app.wait_for("id:arkdown-upgrade-start")?;
            app.press("id:arkdown-upgrade-start")?;
            let ids = [
                "arkdown-upgrade-progress",
                "arkdown-upgrade-status",
                "arkdown-upgrade-log",
            ];
            app.wait_until(
                &format!("{} Arkdown upgrade strings", lang.tag()),
                Duration::from_secs(2),
                |screen| {
                    ids.iter().copied().all(|id| {
                        text_for(screen, id)
                            .is_some_and(|text| text.contains(CURRENT) && text.contains(MINIMUM))
                    })
                },
            )?;
            for id in ids {
                let text = text_for(app.screen(), id)
                    .unwrap_or_else(|| panic!("{}: missing {id}", lang.tag()));
                assert!(text.contains(CURRENT), "{}: {id}: {text}", lang.tag());
                assert!(text.contains(MINIMUM), "{}: {id}: {text}", lang.tag());
                assert!(
                    !text.contains('{') && !text.contains('}'),
                    "{}: {id}: unresolved placeholder in {text}",
                    lang.tag()
                );
            }
        }
        Ok(())
    }
}
