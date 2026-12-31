//! Host maintenance actions shared by the desktop menu, settings and status bar.
mod about;
mod ide;
pub(crate) use ide::{export_settings, import_settings, restore_settings};
mod notices;
mod snapshot;
mod survey;
pub(crate) use about::{about_window, copy_about, show_about};
use notices::{Notice, show};
pub(super) use notices::{feedback_open, notice_window, open_feedback, report};
pub(crate) use snapshot::{show_snapshot, snapshot_window};
pub(crate) use survey::{
    available as survey_available, open as open_survey, window as survey_window,
};

pub(crate) fn notice_open() -> bool {
    about::is_open() || notices::is_open() || ide::is_open() || snapshot::is_open()
}

pub(crate) fn settings_transfer() -> impl IntoElement {
    ide::windows()
}

use crate::{
    controls::{
        config_menu, config_menu_with_state, hint_tooltip, lucide_icon, menu_action,
        option_checkbox, secondary_button, secondary_icon_button,
    },
    i18n::tr,
    icons::Lucide,
    plugins, projects,
    services::app_services,
    store,
};
use nsh_base::theme;
use nsh_core::{LineHeight, prelude::*};
use open_deveco_core::{
    AppMaintenanceService, CoreError, MaintenanceSettings, MemorySamplingCapability,
    MemorySamplingUnavailableReason, UpdateChannel,
};
use std::{
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

static SERVICE: OnceLock<Arc<dyn AppMaintenanceService>> = OnceLock::new();
#[cfg(test)]
#[derive(Clone)]
enum TestService {
    NoService,
    Service(Arc<dyn AppMaintenanceService>),
}
#[cfg(test)]
static TEST_SERVICE: std::sync::RwLock<Option<TestService>> = std::sync::RwLock::new(None);
#[cfg(test)]
pub(crate) static SERVICE_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
static STARTED: AtomicBool = AtomicBool::new(false);

/// Register the host once before starting a standalone desktop surface.
pub fn set_maintenance(service: Arc<dyn AppMaintenanceService>) {
    if SERVICE.set(service).is_err() {
        log::warn!("The maintenance service is already registered");
    }
}

fn service() -> Option<Arc<dyn AppMaintenanceService>> {
    #[cfg(test)]
    if let Some(override_service) = TEST_SERVICE
        .read()
        .unwrap_or_else(|error| error.into_inner())
        .clone()
    {
        return match override_service {
            TestService::NoService => None,
            TestService::Service(service) => Some(service),
        };
    }
    SERVICE.get().cloned()
}

fn memory_sampling_capability() -> MemorySamplingCapability {
    service().map_or(
        MemorySamplingCapability::Unsupported(
            MemorySamplingUnavailableReason::NoMaintenanceService,
        ),
        |service| service.memory_sampling(),
    )
}

#[cfg(test)]
pub(crate) struct TestServiceGuard {
    previous: Option<TestService>,
}

#[cfg(test)]
impl Drop for TestServiceGuard {
    fn drop(&mut self) {
        *TEST_SERVICE
            .write()
            .unwrap_or_else(|error| error.into_inner()) = self.previous.take();
    }
}

#[cfg(test)]
pub(crate) fn set_test_service(
    service: Option<Arc<dyn AppMaintenanceService>>,
) -> TestServiceGuard {
    let service = match service {
        Some(service) => TestService::Service(service),
        None => TestService::NoService,
    };
    let previous = TEST_SERVICE
        .write()
        .unwrap_or_else(|error| error.into_inner())
        .replace(service);
    TestServiceGuard { previous }
}

pub(crate) fn memory_monitoring_supported() -> bool {
    memory_sampling_capability().is_supported()
}

pub(crate) fn update_check_supported() -> bool {
    service().is_some()
}

pub(crate) fn export_diagnostics_supported() -> bool {
    service().is_some()
}

#[derive(Clone, Default, PartialEq, Eq)]
enum RecentErrors {
    #[default]
    Idle,
    Loading,
    Loaded(Vec<String>),
    Failed(String),
    Unavailable,
}

#[derive(Clone, Default)]
struct State {
    checking: bool,
    checked: Option<String>,
    exporting: bool,
    errors: RecentErrors,
    memory: Option<u64>,
    warned: bool,
}

enum ReadOutcome {
    Loaded(Vec<String>),
    Failed(String),
    Unavailable,
}

fn state() -> Signal<State> {
    projects::local()
}

pub(super) fn start() {
    let Some(service) = service() else { return };
    if !STARTED.swap(true, Ordering::Relaxed) {
        if let Some(path) = service.take_crash_report() {
            show(Notice::Crash(path));
        }
        let settings = store::preferences();
        if settings.maintenance.show_tips_on_startup && !notice_open() {
            crate::tips::show();
        }
        check(settings.maintenance, settings.http_proxy, true);
    }
}

/// Start status-bar sampling for hosts which opted into memory monitoring.
/// Embedded surfaces use the same entry as desktop windows.
pub(super) fn start_monitor() {
    if !memory_monitoring_supported() {
        return;
    }
    sample();
    let _timer = set_interval(Duration::from_secs(15), sample);
}

fn sample() {
    if !memory_monitoring_supported() {
        return;
    }
    let settings = store::editor_pref(|p| p.maintenance.clone());
    if !projects::active() || (!settings.show_memory && settings.memory_warning_mb == 0) {
        return;
    }
    let Some(service) = service() else { return };
    plugins::background_task(
        move |_| Ok(service.memory_bytes()),
        move |result| {
            let Ok(value) = result else { return };
            let mb = value.map(|v| v / (1024 * 1024));
            let warn = mb.is_some_and(|n| memory_alert(&settings, n));
            let (alert, changed) =
                state().with_untracked(|s| (warn && !s.warned, s.memory != mb || s.warned != warn));
            if changed {
                state().update(|s| {
                    s.memory = mb;
                    s.warned = warn;
                });
            }
            if alert && projects::active() {
                show(Notice::Memory(mb.unwrap_or_default()));
            }
        },
    );
}

pub(super) fn status() -> impl IntoElement {
    when(
        || memory_monitoring_supported() && store::editor_pref(|p| p.maintenance.show_memory),
        || {
            sample();
            nsh_base::button()
                .test_id("maintenance-memory")
                .on_press(open_system)
                .min_h(px(22.))
                .py_0p5()
                .px_1p5()
                .flex_row()
                .items_center()
                .gap_1()
                .rounded(px(3.))
                .hover(|s| s.bg(|| theme().accent))
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                .cursor_pointer()
                .tooltip(hint_tooltip(tr("maintenance.memory_settings")))
                .child(lucide_icon(Lucide::Activity, 12., || {
                    color(if state().with(|s| s.warned) {
                        theme().destructive
                    } else {
                        theme().muted_foreground
                    })
                }))
                .child(
                    text(|| {
                        state().with(|s| {
                            s.memory
                                .map(|n| format!("{n} MB"))
                                .unwrap_or_else(|| "— MB".into())
                        })
                    })
                    .text_size(px(11.5))
                    .text_color(|| {
                        if state().with(|s| s.warned) {
                            theme().destructive
                        } else {
                            theme().muted_foreground
                        }
                    }),
                )
        },
    )
}

fn memory_alert(settings: &MaintenanceSettings, mb: u64) -> bool {
    settings.memory_warning_mb > 0 && mb >= u64::from(settings.memory_warning_mb)
}

pub(super) fn open_system() {
    store::select_settings_page(store::SettingsPage::System)
}

fn memory_unavailable_key() -> &'static str {
    match memory_sampling_capability() {
        MemorySamplingCapability::Supported => "maintenance.memory",
        MemorySamplingCapability::Unsupported(
            MemorySamplingUnavailableReason::NoMaintenanceService,
        ) => "maintenance.memory_unavailable",
        MemorySamplingCapability::Unsupported(
            MemorySamplingUnavailableReason::ServiceUnsupported,
        ) => "maintenance.memory_unsupported",
    }
}

pub(super) fn system_settings() -> impl IntoElement {
    let mut content = view().w_full().flex_col().gap_3();
    if memory_monitoring_supported() {
        content = content
            .child(option_checkbox(
                "maintenance.memory",
                || store::draft_pref(|p| p.maintenance.show_memory),
                |on| store::edit_pref(|p| p.maintenance.show_memory = on),
            ))
            .child(
                row()
                    .child(text(tr("maintenance.threshold")))
                    .child(config_menu(
                        Lucide::Settings,
                        || limit_label(store::draft_pref(|p| p.maintenance.memory_warning_mb)),
                        || px(142.),
                        [0, 256, 512, 1024, 2048, 4096, 8192, 16384]
                            .into_iter()
                            .map(|n| {
                                menu_action(
                                    move || limit_label(n),
                                    move || {
                                        store::edit_pref(|p| p.maintenance.memory_warning_mb = n)
                                    },
                                )
                                .into_element()
                            })
                            .collect(),
                    )),
            )
            .child(note("maintenance.advice"));
    } else {
        content = content.child(
            view()
                .test_id("maintenance.memory-unavailable")
                .w_full()
                .child(note(memory_unavailable_key())),
        );
    }
    content
}

fn limit_label(mb: u32) -> SharedString {
    if mb == 0 {
        tr("plugins.disabled")()
    } else {
        format!("{mb} MB").into()
    }
}

fn row() -> View {
    view()
        .w_full()
        .min_w(px(0.))
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap_2()
}
fn note(key: &'static str) -> impl IntoElement {
    text(tr(key))
        .text_size(px(12.5))
        .text_color(|| theme().muted_foreground)
}

fn channel_name(channel: UpdateChannel) -> &'static str {
    match channel {
        UpdateChannel::Stable => "maintenance.stable",
        UpdateChannel::Preview => "maintenance.preview",
    }
}

pub(super) fn update_settings() -> impl IntoElement {
    let supported = update_check_supported();
    let mut content = view().w_full().flex_col().gap_4().child(
        row()
            .child(
                option_checkbox(
                    "maintenance.automatic",
                    || store::draft_pref(|p| p.maintenance.automatic),
                    |on| store::edit_pref(|p| p.maintenance.automatic = on),
                )
                .test_id("maintenance.automatic")
                .min_w(px(0.))
                .max_w(relative(1.0))
                .flex_shrink(1.)
                .disabled(move || !supported),
            )
            .child(config_menu_with_state(
                Lucide::RefreshCw,
                || tr(channel_name(store::draft_pref(|p| p.maintenance.channel)))(),
                || px(200.),
                Some("maintenance.channel"),
                move || !supported,
                if supported {
                    [UpdateChannel::Preview, UpdateChannel::Stable]
                        .into_iter()
                        .map(|channel| {
                            menu_action(tr(channel_name(channel)), move || {
                                store::edit_pref(|p| p.maintenance.channel = channel)
                            })
                            .into_element()
                        })
                        .collect()
                } else {
                    Vec::new()
                },
            )),
    );
    if supported {
        content = content.child(note("maintenance.network")).child(
            text(|| {
                format!(
                    "{}  {}",
                    nsh_core::t!("maintenance.last"),
                    state()
                        .with(|s| s.checked.clone())
                        .unwrap_or_else(|| "—".into())
                )
            })
            .test_id("maintenance.last-checked")
            .text_size(px(12.5))
            .text_color(|| theme().muted_foreground),
        );
    }
    content = content
        .child(view().w_full().h(px(1.)).bg(|| theme().border))
        .child(
            text(concat!("Open-DevEco ", env!("CARGO_PKG_VERSION")))
                .font_weight(FontWeight::SEMIBOLD),
        )
        .child(
            row().child(
                secondary_button(
                    || {
                        if state().with(|s| s.checking) {
                            tr("maintenance.checking")()
                        } else {
                            tr("maintenance.check")()
                        }
                    },
                    || {
                        let (options, proxy) =
                            store::draft_pref(|p| (p.maintenance.clone(), p.http_proxy.clone()));
                        check(options, proxy, false);
                    },
                )
                .test_id("maintenance.check")
                .focusable(true)
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                .tooltip(hint_tooltip(tr(if supported {
                    "maintenance.check"
                } else {
                    "maintenance.check_unavailable"
                })))
                .busy(move || supported && state().with(|s| s.checking))
                .disabled(move || !supported || state().with(|s| s.checking)),
            ),
        );
    if !supported {
        content = content.child(
            view()
                .test_id("maintenance.updates-unavailable")
                .w_full()
                .child(note("maintenance.check_unavailable")),
        );
    }
    content.child(when(
        || store::draft_pref(|p| p.maintenance.ignored_version.is_some()),
        || {
            row().child(
                secondary_button(
                    || -> SharedString {
                        format!(
                            "{} {}",
                            nsh_core::t!("maintenance.reset"),
                            store::draft_pref(|p| p.maintenance.ignored_version.clone())
                                .unwrap_or_default()
                        )
                        .into()
                    },
                    || store::edit_pref(|p| p.maintenance.ignored_version = None),
                )
                .focusable(true)
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring)),
            )
        },
    ))
}

pub(super) fn manual_check() {
    let prefs = store::preferences();
    check(prefs.maintenance, prefs.http_proxy, false);
}

fn should_check(options: &MaintenanceSettings, automatic: bool) -> bool {
    !automatic || options.automatic
}

fn should_notify(
    options: &MaintenanceSettings,
    channel: UpdateChannel,
    version: &str,
    automatic: bool,
) -> bool {
    !automatic
        || (options.automatic
            && options.channel == channel
            && options.ignored_version.as_deref() != Some(version))
}

fn check(options: MaintenanceSettings, proxy: String, automatic: bool) {
    if !should_check(&options, automatic) {
        return;
    }
    let Some(service) = service() else {
        if !automatic {
            show(Notice::Message(
                "maintenance.check",
                nsh_core::t!("maintenance.check_unavailable"),
            ));
        }
        return;
    };
    if state().with_untracked(|s| s.checking) {
        return;
    }
    state().update(|s| s.checking = true);
    plugins::background_task(
        move |_| {
            service
                .check_update(options.channel, &proxy)
                .map_err(|e| e.to_string())
        },
        move |outcome| {
            state().update(|s| {
                s.checking = false;
                if outcome.is_ok() {
                    let now = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_secs()
                        % 86400;
                    s.checked = Some(format!(
                        "{:02}:{:02}:{:02} UTC",
                        now / 3600,
                        now / 60 % 60,
                        now % 60
                    ));
                }
            });
            let prefs = store::editor_pref(|p| p.maintenance.clone());
            match outcome {
                Ok(Some(info))
                    if should_notify(&prefs, options.channel, &info.version, automatic) =>
                {
                    show(Notice::Release(info))
                }
                Ok(None) if !automatic => {
                    show(Notice::Message("maintenance.current", String::new()))
                }
                Err(e) if !automatic => show(Notice::Message("maintenance.offline", e)),
                _ => {}
            }
        },
    );
}

pub(super) fn logs() {
    drop(nsh_core::element::open_path(app_services().log.log_dir()));
}

fn move_diagnostic_bundle(
    source: &std::path::Path,
    target: &std::path::Path,
) -> std::io::Result<()> {
    if source == target {
        return Ok(());
    }
    if let Some(parent) = target.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    if std::fs::rename(source, target).is_err() {
        std::fs::copy(source, target)?;
        let _ = std::fs::remove_file(source);
    }
    Ok(())
}

pub(super) fn export() {
    let Some(service) = service() else {
        show(Notice::Message(
            "maintenance.export",
            nsh_core::t!("maintenance.export_unavailable"),
        ));
        return;
    };
    if state().with_untracked(|s| s.exporting) {
        return;
    }
    state().update(|s| s.exporting = true);
    let picker = nsh_core::file_dialog::SaveDialog::new()
        .file_name("open-deveco-diagnostics.zip")
        .filter(nsh_core::file_dialog::FileFilter::new("ZIP", ["zip"]))
        .title(nsh_core::t!("maintenance.export"));
    plugins::app_owner().run(|| {
        spawn(async move {
            let target = match pick_save_path(picker).await {
                Ok(Some(path)) => path,
                Ok(None) => {
                    state().update(|s| s.exporting = false);
                    return;
                }
                Err(error) => {
                    state().update(|s| s.exporting = false);
                    show(Notice::Message("maintenance.export", error.to_string()));
                    return;
                }
            };
            plugins::background_task(
                move |host| {
                    let enabled = host
                        .catalog()
                        .plugins
                        .iter()
                        .filter(|p| p.enabled)
                        .map(|p| (p.id.clone(), p.version.clone()))
                        .collect::<Vec<_>>();
                    let bundle = service.export_bundle(&enabled).map_err(|e| e.to_string())?;
                    move_diagnostic_bundle(&bundle.path, &target).map_err(|e| e.to_string())?;
                    Ok(target)
                },
                |outcome| {
                    state().update(|s| s.exporting = false);
                    match outcome {
                        Ok(path) => {
                            store::set_status_custom(format!(
                                "{}  {}",
                                nsh_core::t!("maintenance.export"),
                                path.display()
                            ));
                            drop(nsh_core::element::reveal_path(&path));
                        }
                        Err(e) => show(Notice::Message("maintenance.export", e)),
                    }
                },
            );
        });
    });
}

fn recent_errors_supported() -> bool {
    app_services().log.supports_recent_errors()
}

fn errors_idle() -> bool {
    state().with(|s| matches!(s.errors, RecentErrors::Idle))
}

fn errors_loading() -> bool {
    state().with(|s| matches!(s.errors, RecentErrors::Idle | RecentErrors::Loading))
}

fn errors_unavailable() -> bool {
    state().with(|s| matches!(s.errors, RecentErrors::Unavailable))
}

fn errors_empty() -> bool {
    state().with(|s| matches!(s.errors, RecentErrors::Loaded(ref rows) if rows.is_empty()))
}

fn errors_failed() -> bool {
    state().with(|s| matches!(s.errors, RecentErrors::Failed(_)))
}

fn errors_recorded() -> bool {
    state().with(|s| matches!(s.errors, RecentErrors::Loaded(ref rows) if !rows.is_empty()))
}

fn load_recent_errors() {
    if !recent_errors_supported() || !errors_idle() {
        return;
    }
    refresh_recent_errors();
}

fn refresh_recent_errors() {
    let log = app_services().log;
    if !log.supports_recent_errors() {
        state().update(|s| s.errors = RecentErrors::Unavailable);
        return;
    }
    if state().with_untracked(|s| matches!(s.errors, RecentErrors::Loading)) {
        return;
    }
    state().update(|s| s.errors = RecentErrors::Loading);
    plugins::background_task(
        move |_| {
            Ok(match log.recent_errors(30) {
                Ok(records) => ReadOutcome::Loaded(records),
                Err(CoreError::NotImplemented(_)) => ReadOutcome::Unavailable,
                Err(error) => ReadOutcome::Failed(error.to_string()),
            })
        },
        |result| {
            state().update(|s| {
                s.errors = match result {
                    Ok(ReadOutcome::Loaded(records)) => RecentErrors::Loaded(records),
                    Ok(ReadOutcome::Failed(error)) => RecentErrors::Failed(error),
                    Ok(ReadOutcome::Unavailable) => RecentErrors::Unavailable,
                    Err(error) => RecentErrors::Failed(error),
                };
            });
        },
    );
}

fn unavailable_errors() -> impl IntoElement {
    view()
        .test_id("maintenance.errors-unavailable")
        .w_full()
        .child(note("maintenance.errors_unavailable"))
}

fn loading_errors() -> impl IntoElement {
    view()
        .test_id("maintenance.errors-loading")
        .w_full()
        .flex_row()
        .items_center()
        .gap_2()
        .child(lucide_icon(Lucide::LoaderCircle, 14., || {
            color(theme().muted_foreground)
        }))
        .child(
            text(tr("maintenance.errors_loading"))
                .text_size(px(12.5))
                .text_color(|| theme().muted_foreground),
        )
}

fn empty_errors() -> impl IntoElement {
    view()
        .test_id("maintenance.errors-empty")
        .w_full()
        .child(note("maintenance.errors_empty"))
}

fn failed_errors() -> impl IntoElement {
    view()
        .test_id("maintenance.errors-failed")
        .w_full()
        .flex_col()
        .gap_1()
        .child(
            text(tr("maintenance.errors_failed"))
                .text_size(px(12.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(|| theme().destructive),
        )
        .child(
            text(|| {
                state().with(|s| match &s.errors {
                    RecentErrors::Failed(error) => error.clone(),
                    _ => String::new(),
                })
            })
            .text_size(px(12.))
            .text_color(|| theme().destructive),
        )
}

fn recorded_errors() -> impl IntoElement {
    scroll()
        .test_id("maintenance.errors-list")
        .w_full()
        .min_w(px(0.))
        .max_h(px(240.))
        .rounded(px(4.))
        .border_1()
        .border_color(|| theme().border)
        .bg(|| theme().background)
        .child(
            view()
                .w_full()
                .min_w(px(0.))
                .flex_col()
                .p_1()
                .selectable(true)
                .child(each(
                    || {
                        state().with(|s| match &s.errors {
                            RecentErrors::Loaded(rows) => {
                                rows.iter().cloned().enumerate().collect::<Vec<_>>()
                            }
                            _ => Vec::new(),
                        })
                    },
                    |(index, _)| *index,
                    |item, _| {
                        view()
                            .w_full()
                            .min_w(px(0.))
                            .px_2()
                            .py_1p5()
                            .rounded(px(3.))
                            .hover(|s| s.bg(|| theme().accent))
                            .child(
                                text(move || item.get().1)
                                    .font_family("monospace")
                                    .text_size(px(11.5))
                                    .line_height(LineHeight::Normal)
                                    .text_color(|| theme().foreground),
                            )
                    },
                )),
        )
}

pub(super) fn logging() -> impl IntoElement {
    let supported = recent_errors_supported();
    let export_supported = export_diagnostics_supported();
    if supported {
        projects::after_render(load_recent_errors);
    }
    let loading = move || supported && errors_loading();
    let mut content = view()
        .w_full()
        .min_w(px(0.))
        .flex_col()
        .gap_3()
        .child(
            row()
                .child(secondary_button(tr("maintenance.logs"), logs).test_id("maintenance.logs"))
                .child(
                    secondary_button(tr("maintenance.export"), export)
                        .test_id("maintenance.export")
                        .focusable(true)
                        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                        .tooltip(hint_tooltip(tr(if export_supported {
                            "maintenance.export"
                        } else {
                            "maintenance.export_unavailable"
                        })))
                        .busy(move || export_supported && state().with(|s| s.exporting))
                        .disabled(move || !export_supported || state().with(|s| s.exporting)),
                ),
        )
        .child(note("maintenance.redaction"));
    if !export_supported {
        content = content.child(
            view()
                .test_id("maintenance.export-unavailable")
                .w_full()
                .child(note("maintenance.export_unavailable")),
        );
    }
    content = content
        .child(view().w_full().h(px(1.)).bg(|| theme().border))
        .child(
            row()
                .child(
                    text(tr("maintenance.recent"))
                        .flex_1()
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(
                    secondary_icon_button(
                        move || {
                            if loading() {
                                Lucide::LoaderCircle
                            } else {
                                Lucide::RefreshCw
                            }
                        },
                        tr("maintenance.refresh"),
                        refresh_recent_errors,
                    )
                    .test_id("maintenance.refresh")
                    .accessibility_label(tr("maintenance.refresh"))
                    .focusable(true)
                    .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                    .busy(loading)
                    .disabled(move || !supported || loading() || errors_unavailable()),
                ),
        );
    if !supported {
        content = content.child(unavailable_errors());
    } else {
        content = content
            .child(when(errors_loading, loading_errors))
            .child(when(errors_unavailable, unavailable_errors))
            .child(when(errors_empty, empty_errors))
            .child(when(errors_failed, failed_errors))
            .child(when(errors_recorded, recorded_errors));
    }
    content
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::{set_app_services, test_services};
    use nsh_engine::{EngineConfig, Size};
    use nsh_testing::Headless;
    use open_deveco_core::{
        AppMaintenanceService, AppServices, AppUpdateInfo, CoreError, CoreResult, DiagnosticBundle,
        LogRecordLevel, LogService,
    };
    use std::{
        path::PathBuf,
        sync::{
            Arc, Condvar, Mutex,
            atomic::{AtomicUsize, Ordering},
        },
        time::Duration,
    };

    struct Restore(AppServices);
    impl Drop for Restore {
        fn drop(&mut self) {
            set_app_services(self.0.clone());
        }
    }

    #[derive(Clone)]
    struct MockLog {
        supported: bool,
        outcome: Arc<Mutex<Result<Vec<String>, String>>>,
        calls: Arc<AtomicUsize>,
        level: Arc<Mutex<LogRecordLevel>>,
        gate: Option<Arc<(Mutex<bool>, Condvar)>>,
    }

    impl MockLog {
        fn gated(outcome: Result<Vec<String>, String>) -> Self {
            Self {
                supported: true,
                outcome: Arc::new(Mutex::new(outcome)),
                calls: Arc::new(AtomicUsize::new(0)),
                level: Arc::new(Mutex::new(LogRecordLevel::Error)),
                gate: Some(Arc::new((Mutex::new(false), Condvar::new()))),
            }
        }

        fn set(&self, outcome: Result<Vec<String>, String>) {
            *self.outcome.lock().unwrap() = outcome;
        }

        fn calls(&self) -> usize {
            self.calls.load(Ordering::SeqCst)
        }

        fn release(&self) {
            if let Some(gate) = &self.gate {
                let (lock, wake) = &**gate;
                *lock.lock().unwrap() = true;
                wake.notify_all();
            }
        }
    }

    impl LogService for MockLog {
        fn name(&self) -> &'static str {
            "mock-log"
        }

        fn level(&self) -> LogRecordLevel {
            *self.level.lock().unwrap()
        }

        fn set_level(&self, level: LogRecordLevel) {
            *self.level.lock().unwrap() = level;
        }

        fn log_dir(&self) -> PathBuf {
            PathBuf::new()
        }

        fn current_log_file(&self) -> PathBuf {
            PathBuf::new()
        }

        fn write(&self, _: LogRecordLevel, _: &str, _: &str) -> CoreResult<bool> {
            Ok(false)
        }

        fn recent_lines(&self, _: usize) -> CoreResult<Vec<String>> {
            Ok(Vec::new())
        }

        fn supports_recent_errors(&self) -> bool {
            self.supported
        }

        fn recent_errors(&self, _: usize) -> CoreResult<Vec<String>> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            if let Some(gate) = &self.gate {
                let (lock, wake) = &**gate;
                let mut open = lock.lock().unwrap();
                while !*open {
                    let (next, timeout) = wake
                        .wait_timeout(open, Duration::from_secs(5))
                        .expect("mock gate");
                    open = next;
                    if timeout.timed_out() {
                        break;
                    }
                }
            }
            match self.outcome.lock().unwrap().clone() {
                Ok(rows) => Ok(rows),
                Err(error) => Err(CoreError::Internal(error)),
            }
        }
    }

    #[component]
    fn LoggingHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        view()
            .size_full()
            .flex_col()
            .gap_3()
            .p_5()
            .child(crate::controls::text_field().test_id("maintenance.harness-input"))
            .child(crate::maintenance::logging())
            .child(text(|| format!("level={}", store::log_level().as_str())))
            .child(crate::controls::log_choices())
    }

    fn logging_app() -> Result<Headless, String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<LoggingHarness>());
        config.viewport = Size::new(px(620.), px(720.));
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        Headless::start(config).map_err(|error| error.to_string())
    }

    #[test]
    fn logging_reports_unavailable_host_and_keeps_log_level_setting_usable() -> Result<(), String> {
        let _lock = SERVICE_TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let _service = set_test_service(None);
        let _restore = Restore(app_services());
        set_app_services(test_services());
        let mut app = logging_app()?;
        app.wait_for("Recent Errors")?;
        app.wait_for(
            "This host cannot read recent errors. File logging settings remain available.",
        )?;
        let refresh = app
            .screen()
            .accessibility(Some("id:maintenance.refresh"))?
            .ok_or_else(|| "refresh button should have accessibility state".to_owned())?;
        assert!(refresh.disabled, "unavailable host must disable refresh");
        assert!(!refresh.busy, "unavailable host is not loading");
        for hidden in [
            "No recent errors",
            "Could not read recent errors",
            "Reading recent errors…",
        ] {
            assert!(
                app.screen().layout(hidden)?.is_none(),
                "unavailable host must not show `{hidden}`"
            );
        }
        app.wait_for("Error (Default)")?;
        app.press("Info")?;
        app.wait_for("level=info")?;
        Ok(())
    }

    #[test]
    fn logging_shows_loading_failure_empty_records_and_keyboard_refresh() -> Result<(), String> {
        let _lock = SERVICE_TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let _service = set_test_service(None);
        let _restore = Restore(app_services());
        let log = MockLog::gated(Ok(vec!["first failure".into()]));
        let mut services = test_services();
        services.log = Arc::new(log.clone());
        set_app_services(services);
        let mut app = logging_app()?;

        app.wait_for("Reading recent errors…")?;
        let refresh = app
            .screen()
            .accessibility(Some("id:maintenance.refresh"))?
            .ok_or_else(|| "refresh button should have accessibility state".to_owned())?;
        assert!(refresh.disabled && refresh.busy, "loading disables refresh");
        assert!(app.screen().layout("No recent errors")?.is_none());

        log.release();
        app.wait_for("first failure")?;
        assert!(!app.screen().layout("first failure")?.unwrap().hidden);
        let refresh = app
            .screen()
            .accessibility(Some("id:maintenance.refresh"))?
            .ok_or_else(|| "refresh button should have accessibility state".to_owned())?;
        assert!(!refresh.disabled && !refresh.busy);
        assert!(app.screen().layout("No recent errors")?.is_none());
        let calls = log.calls();

        log.set(Err("Permission denied".into()));
        app.press("id:maintenance.refresh")?;
        app.wait_for("Could not read recent errors")?;
        app.wait_for("text:/Permission denied/")?;
        assert!(app.screen().layout("first failure")?.is_none());
        assert!(app.screen().layout("No recent errors")?.is_none());
        assert_eq!(log.calls(), calls + 1);

        log.set(Ok(Vec::new()));
        app.press("id:maintenance.refresh")?;
        app.wait_for("No recent errors")?;
        assert!(
            app.screen()
                .layout("Could not read recent errors")?
                .is_none()
        );
        assert!(app.screen().layout("first failure")?.is_none());

        log.set(Ok(vec!["newest failure".into(), "older failure".into()]));
        app.press("id:maintenance.refresh")?;
        app.wait_for("newest failure")?;
        app.wait_for("older failure")?;
        assert!(app.screen().layout("No recent errors")?.is_none());

        log.set(Ok(vec!["keyboard failure".into()]));
        app.type_text("id:maintenance.harness-input", "x")?;
        app.press_key("tab")?;
        app.press_key("tab")?;
        app.press_key("return")?;
        app.wait_for("keyboard failure")?;
        assert_eq!(log.calls(), calls + 4);
        Ok(())
    }

    #[test]
    fn automatic_checks_require_opt_in_and_respect_current_settings() {
        let settings = MaintenanceSettings::default();
        assert!(!should_check(&settings, true));
        assert!(should_check(&settings, false));
        let settings = MaintenanceSettings {
            automatic: true,
            ignored_version: Some("2.0.0".into()),
            ..settings
        };
        assert!(should_check(&settings, true));
        assert!(!should_notify(
            &settings,
            UpdateChannel::Stable,
            "2.0.0",
            true
        ));
        assert!(should_notify(
            &settings,
            UpdateChannel::Stable,
            "2.0.0",
            false
        ));
        assert!(should_notify(
            &settings,
            UpdateChannel::Stable,
            "2.0.1",
            true
        ));
        assert!(!should_notify(
            &settings,
            UpdateChannel::Preview,
            "2.1.0-beta",
            true
        ));
    }

    struct MockMaintenance {
        capability: MemorySamplingCapability,
        bytes: Option<u64>,
    }

    impl AppMaintenanceService for MockMaintenance {
        fn check_update(&self, _: UpdateChannel, _: &str) -> CoreResult<Option<AppUpdateInfo>> {
            Ok(None)
        }
        fn export_bundle(&self, _: &[(String, String)]) -> CoreResult<DiagnosticBundle> {
            Err(CoreError::NotImplemented("diagnostic bundle"))
        }
        fn take_crash_report(&self) -> Option<PathBuf> {
            None
        }
        fn memory_sampling(&self) -> MemorySamplingCapability {
            self.capability
        }
        fn memory_bytes(&self) -> Option<u64> {
            self.bytes
        }
    }

    #[test]
    fn memory_capability_distinguishes_missing_service_and_unsupported_service() {
        let _lock = SERVICE_TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        {
            let _service = set_test_service(None);
            assert!(!memory_monitoring_supported());
            assert_eq!(memory_unavailable_key(), "maintenance.memory_unavailable");
        }
        {
            let _service = set_test_service(Some(Arc::new(MockMaintenance {
                capability: MemorySamplingCapability::Unsupported(
                    MemorySamplingUnavailableReason::ServiceUnsupported,
                ),
                bytes: None,
            })));
            assert!(!memory_monitoring_supported());
            assert_eq!(memory_unavailable_key(), "maintenance.memory_unsupported");
        }
        {
            let _service = set_test_service(Some(Arc::new(MockMaintenance {
                capability: MemorySamplingCapability::Supported,
                bytes: Some(0),
            })));
            assert!(memory_monitoring_supported());
            assert_eq!(memory_unavailable_key(), "maintenance.memory");
        }
    }

    #[test]
    fn memory_alert_respects_threshold_and_disabled_setting() {
        let settings = MaintenanceSettings {
            memory_warning_mb: 256,
            ..Default::default()
        };
        assert!(!memory_alert(&settings, 255));
        assert!(memory_alert(&settings, 256));
        let disabled = MaintenanceSettings {
            memory_warning_mb: 0,
            ..settings
        };
        assert!(!memory_alert(&disabled, 4096));
    }

    #[component]
    fn UnsupportedMemoryHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        store::open_preferences();
        store::select_settings_page(store::SettingsPage::System);
        store::quick_preference(|p| {
            p.maintenance.show_memory = true;
            p.maintenance.memory_warning_mb = 512;
        });
        store::edit_pref(|p| {
            p.maintenance.show_memory = false;
            p.maintenance.memory_warning_mb = 0;
        });
        let modified = store::settings_page_modified(store::SettingsPage::System);
        store::apply_toolchain_draft();
        let saved = store::editor_pref(|p| p.maintenance.clone());
        let draft = store::draft_pref(|p| p.maintenance.clone());
        view()
            .size_full()
            .flex_col()
            .child(text(format!(
                "preserved={}/{} draft={}/{} modified={}",
                saved.show_memory,
                saved.memory_warning_mb,
                draft.show_memory,
                draft.memory_warning_mb,
                modified
            )))
            .child(crate::maintenance::status())
            .child(crate::windows::settings_window())
    }

    #[test]
    fn unsupported_host_explains_missing_memory_sampling_and_preserves_settings()
    -> Result<(), String> {
        let _lock = SERVICE_TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let _restore = Restore(app_services());
        set_app_services(test_services());
        let _service = set_test_service(None);
        let mut config =
            EngineConfig::new(nsh_testing::windowed_root::<UnsupportedMemoryHarness>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = Size::new(px(1060.), px(720.));
        let mut app = Headless::start(config).map_err(|error| error.to_string())?;
        app.wait_for("preserved=true/512 draft=true/512 modified=false")?;
        app.wait_for("id:maintenance.memory-unavailable")?;
        app.wait_for(
            "This host does not provide memory sampling, so status-bar memory monitoring and warning thresholds are unavailable.",
        )?;
        for hidden in [
            "Show memory usage in the status bar",
            "Memory warning threshold",
            "— MB",
        ] {
            assert!(
                app.screen().layout(hidden)?.is_none(),
                "unsupported host must not show `{hidden}`"
            );
        }
        assert_eq!(app.screen().count("id:maintenance-memory")?, 0);
        Ok(())
    }

    #[component]
    fn SupportedMemoryHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::projects::test_focus_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        store::quick_preference(|p| {
            p.maintenance.show_memory = true;
            p.maintenance.memory_warning_mb = 256;
        });
        view()
            .size_full()
            .flex_col()
            .gap_2()
            .child(crate::maintenance::status())
            .child(crate::maintenance::system_settings())
            .child(crate::maintenance::notice_window())
    }

    #[test]
    fn supported_host_samples_memory_and_warns_at_threshold() -> Result<(), String> {
        let _lock = SERVICE_TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let _restore = Restore(app_services());
        set_app_services(test_services());
        let _service = set_test_service(Some(Arc::new(MockMaintenance {
            capability: MemorySamplingCapability::Supported,
            bytes: Some(300 * 1024 * 1024),
        })));
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<SupportedMemoryHarness>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = Size::new(px(1000.), px(760.));
        let mut app = Headless::start(config).map_err(|error| error.to_string())?;
        app.wait_for("300 MB")?;
        app.wait_for("High memory usage")?;
        app.wait_for("Show memory usage in the status bar")?;
        app.wait_for("Memory warning threshold")?;
        assert_eq!(app.screen().count("id:maintenance-memory")?, 1);
        Ok(())
    }

    type UpdateCheckOutcome = Arc<Mutex<CoreResult<Option<AppUpdateInfo>>>>;
    type UpdateCheckCalls = Arc<Mutex<Vec<(UpdateChannel, String)>>>;

    #[derive(Clone)]
    struct MockUpdateService {
        outcome: UpdateCheckOutcome,
        calls: UpdateCheckCalls,
    }

    impl MockUpdateService {
        fn new(outcome: CoreResult<Option<AppUpdateInfo>>) -> Self {
            Self {
                outcome: Arc::new(Mutex::new(outcome)),
                calls: Arc::new(Mutex::new(Vec::new())),
            }
        }

        fn set(&self, outcome: CoreResult<Option<AppUpdateInfo>>) {
            *self.outcome.lock().unwrap() = outcome;
        }

        fn calls(&self) -> Vec<(UpdateChannel, String)> {
            self.calls.lock().unwrap().clone()
        }
    }

    impl AppMaintenanceService for MockUpdateService {
        fn check_update(
            &self,
            channel: UpdateChannel,
            http_proxy: &str,
        ) -> CoreResult<Option<AppUpdateInfo>> {
            self.calls
                .lock()
                .unwrap()
                .push((channel, http_proxy.to_owned()));
            self.outcome.lock().unwrap().clone()
        }

        fn export_bundle(&self, _: &[(String, String)]) -> CoreResult<DiagnosticBundle> {
            Err(CoreError::NotImplemented("diagnostic bundle"))
        }

        fn take_crash_report(&self) -> Option<PathBuf> {
            None
        }

        fn memory_sampling(&self) -> MemorySamplingCapability {
            MemorySamplingCapability::Supported
        }

        fn memory_bytes(&self) -> Option<u64> {
            Some(0)
        }
    }

    #[component]
    fn UpdateSettingsHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::projects::test_focus_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        store::quick_preference(|p| {
            p.maintenance.automatic = false;
            p.maintenance.channel = UpdateChannel::Stable;
            p.maintenance.ignored_version = Some("2.0.0".into());
        });
        store::open_preferences();
        store::select_settings_page(store::SettingsPage::Updates);
        view()
            .size_full()
            .flex_col()
            .gap_3()
            .p_4()
            .child(
                view()
                    .flex_row()
                    .gap_2()
                    .child(
                        secondary_button("Direct manual check", manual_check)
                            .test_id("maintenance.test-direct"),
                    )
                    .child(
                        secondary_button("Run startup auto-check", || {
                            let prefs = store::preferences();
                            check(prefs.maintenance, prefs.http_proxy, true);
                        })
                        .test_id("maintenance.test-auto"),
                    )
                    .child(
                        secondary_button("Apply draft", store::apply_toolchain_draft)
                            .test_id("maintenance.test-apply"),
                    ),
            )
            .child(update_settings())
            .child(notice_window())
    }

    fn update_harness_config(scheme: nsh_core::platform::ColorScheme) -> EngineConfig {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<UpdateSettingsHarness>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.environment.color_scheme = scheme;
        config.viewport = Size::new(px(960.), px(720.));
        config
    }

    #[test]
    fn update_settings_and_manual_check_gate_on_service_and_preserve_check_modes()
    -> Result<(), String> {
        let _lock = SERVICE_TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let unavailable_text = "This host cannot check for updates directly. Update through your app store or use the desktop build.";

        for scheme in [
            nsh_core::platform::ColorScheme::Light,
            nsh_core::platform::ColorScheme::Dark,
        ] {
            let _restore = Restore(app_services());
            set_app_services(test_services());

            {
                let _service = set_test_service(None);
                assert!(!update_check_supported());
                let mut app = Headless::start(update_harness_config(scheme))
                    .map_err(|error| error.to_string())?;
                app.wait_for("id:maintenance.check")?;
                app.wait_for("id:maintenance.updates-unavailable")?;
                app.wait_for(unavailable_text)?;
                assert!(!app.screen().enabled("id:maintenance.check")?);
                assert!(!app.screen().enabled("id:maintenance.automatic")?);
                assert!(!app.screen().enabled("id:maintenance.channel")?);
                let check_a11y = app
                    .screen()
                    .accessibility(Some("id:maintenance.check"))?
                    .ok_or_else(|| "check button should expose accessibility".to_owned())?;
                assert!(check_a11y.disabled && !check_a11y.busy);
                assert_eq!(app.screen().count("id:maintenance.last-checked")?, 0);
                assert!(
                    app.screen()
                        .layout(
                            "Checks GitHub Releases at startup using your HTTP proxy settings. You choose when to download."
                        )?
                        .is_none()
                );

                // Direct manual check reports the supported update path instead of silently no-op returning.
                app.press("id:maintenance.test-direct")?;
                app.wait_for("OK")?;
                app.wait_for(unavailable_text)?;
                app.press_key("escape")?;
                app.wait_for_gone("OK", Duration::from_secs(1))?;
                // Notice closed, inline settings explanation stays visible.
                app.wait_for("id:maintenance.updates-unavailable")?;
            }

            let mock = MockUpdateService::new(Ok(Some(AppUpdateInfo {
                version: "2.0.0".into(),
                notes: "Stability fixes".into(),
                url: "https://example.invalid/releases/v2.0.0".into(),
            })));
            {
                let _service = set_test_service(Some(Arc::new(mock.clone())));
                assert!(update_check_supported());
                let mut app = Headless::start(update_harness_config(scheme))
                    .map_err(|error| error.to_string())?;
                app.wait_for("id:maintenance.check")?;
                app.wait_for("id:maintenance.last-checked")?;
                assert!(app.screen().enabled("id:maintenance.check")?);
                assert!(app.screen().enabled("id:maintenance.automatic")?);
                assert!(app.screen().enabled("id:maintenance.channel")?);
                assert_eq!(app.screen().count("id:maintenance.updates-unavailable")?, 0);

                // Startup auto-check respects automatic=false and skips calling the service.
                app.press("id:maintenance.test-auto")?;
                assert!(mock.calls().is_empty());

                // Manual check runs even when automatic=false and shows ignored_version=2.0.0.
                app.press("id:maintenance.check")?;
                app.wait_for("Update available")?;
                app.wait_for("text:/Open-DevEco .* → 2\\.0\\.0/")?;
                assert_eq!(mock.calls(), vec![(UpdateChannel::Stable, String::new())]);
                app.press("OK")?;
                app.wait_for_gone("Update available", Duration::from_secs(1))?;
                app.wait_for("text:/Last checked  \\d{2}:\\d{2}:\\d{2} UTC/")?;

                // Enable auto-checks and switch channel to Preview.
                app.press("id:maintenance.automatic")?;
                app.press("id:maintenance.channel")?;
                app.wait_for("Beta Channel")?;
                app.press("Beta Channel")?;
                app.press("id:maintenance.test-apply")?;

                // Automatic check now runs, but respects ignored_version=2.0.0 silently.
                app.press("id:maintenance.test-auto")?;
                assert_eq!(mock.calls().len(), 2);
                assert_eq!(mock.calls()[1].0, UpdateChannel::Preview);
                assert!(app.screen().layout("Update available")?.is_none());

                // Newer version than ignored_version pops on automatic check.
                mock.set(Ok(Some(AppUpdateInfo {
                    version: "2.1.0".into(),
                    notes: "New release".into(),
                    url: "https://example.invalid/releases/v2.1.0".into(),
                })));
                app.press("id:maintenance.test-auto")?;
                app.wait_for("text:/2\\.1\\.0/")?;
                app.press("OK")?;
                app.wait_for_gone("Update available", Duration::from_secs(1))?;

                // Manual check when up to date notifies explicitly.
                mock.set(Ok(None));
                app.press("id:maintenance.check")?;
                app.wait_for("Open-DevEco is up to date.")?;
                app.press("OK")?;
                app.wait_for_gone("Open-DevEco is up to date.", Duration::from_secs(1))?;
            }
        }
        Ok(())
    }

    type ExportOutcomeFn = Arc<Mutex<Option<String>>>;

    #[derive(Clone)]
    struct MockExportService {
        temp_dir: PathBuf,
        error: ExportOutcomeFn,
        calls: Arc<AtomicUsize>,
    }

    impl MockExportService {
        fn new(temp_dir: PathBuf) -> Self {
            Self {
                temp_dir,
                error: Arc::new(Mutex::new(None)),
                calls: Arc::new(AtomicUsize::new(0)),
            }
        }

        fn set_error(&self, message: Option<&str>) {
            *self.error.lock().unwrap() = message.map(str::to_owned);
        }

        fn calls(&self) -> usize {
            self.calls.load(Ordering::SeqCst)
        }
    }

    impl AppMaintenanceService for MockExportService {
        fn check_update(&self, _: UpdateChannel, _: &str) -> CoreResult<Option<AppUpdateInfo>> {
            Ok(None)
        }

        fn export_bundle(&self, _: &[(String, String)]) -> CoreResult<DiagnosticBundle> {
            let n = self.calls.fetch_add(1, Ordering::SeqCst);
            if let Some(message) = self.error.lock().unwrap().clone() {
                return Err(CoreError::Internal(message));
            }
            let staged = self.temp_dir.join(format!("staged-{n}.zip"));
            std::fs::write(&staged, b"PK-mock-diagnostics")
                .map_err(|e| CoreError::Internal(e.to_string()))?;
            Ok(DiagnosticBundle {
                path: staged,
                files: 2,
                bytes: 19,
            })
        }

        fn take_crash_report(&self) -> Option<PathBuf> {
            None
        }

        fn memory_sampling(&self) -> MemorySamplingCapability {
            MemorySamplingCapability::Supported
        }

        fn memory_bytes(&self) -> Option<u64> {
            Some(0)
        }
    }

    #[component]
    fn ExportLoggingHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::projects::test_focus_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        view()
            .size_full()
            .flex_col()
            .gap_3()
            .p_4()
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(crate::controls::text_field().test_id("maintenance.export-focus"))
                    .child(
                        secondary_button("Direct export", export)
                            .test_id("maintenance.export-direct"),
                    ),
            )
            .child(logging())
            .child(text(|| format!("status={}", store::status_message())))
            .child(notice_window())
    }

    #[test]
    fn logging_export_diagnostics_gates_on_service_and_skips_status_on_cancel() -> Result<(), String>
    {
        let _lock = SERVICE_TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let unavailable_text = "This host cannot collect diagnostic bundles directly. Open the log directory or use the desktop build.";

        for scheme in [
            nsh_core::platform::ColorScheme::Light,
            nsh_core::platform::ColorScheme::Dark,
        ] {
            let _restore = Restore(app_services());
            set_app_services(test_services());

            {
                let _service = set_test_service(None);
                assert!(!export_diagnostics_supported());
                let mut config =
                    EngineConfig::new(nsh_testing::windowed_root::<ExportLoggingHarness>());
                config.environment.os = nsh_core::platform::Os::MacOs;
                config.environment.idiom = nsh_core::platform::Idiom::Desktop;
                config.environment.color_scheme = scheme;
                config.viewport = Size::new(px(960.), px(720.));
                let mut app = Headless::start(config).map_err(|error| error.to_string())?;

                app.wait_for("id:maintenance.export")?;
                app.wait_for("id:maintenance.export-unavailable")?;
                app.wait_for(unavailable_text)?;
                let button = app
                    .screen()
                    .accessibility(Some("id:maintenance.export"))?
                    .ok_or_else(|| "export button should expose accessibility".to_owned())?;
                assert!(button.disabled && !button.busy);
                app.wait_for("status=Ready")?;

                // Programmatic invocation without maintenance service surfaces explicit feedback and never queues a save dialog or fakes success.
                app.press("id:maintenance.export-direct")?;
                app.wait_for("OK")?;
                app.wait_for(unavailable_text)?;
                assert!(app.screen().file_requests().is_empty());
                app.wait_for("status=Ready")?;
                app.press_key("escape")?;
                app.wait_for_gone("OK", Duration::from_secs(1))?;
                app.wait_for("id:maintenance.export-unavailable")?;
            }

            let temp = tempfile::tempdir().map_err(|error| error.to_string())?;
            let service = MockExportService::new(temp.path().to_path_buf());
            {
                let _service = set_test_service(Some(Arc::new(service.clone())));
                assert!(export_diagnostics_supported());
                let mut config =
                    EngineConfig::new(nsh_testing::windowed_root::<ExportLoggingHarness>());
                config.environment.os = nsh_core::platform::Os::MacOs;
                config.environment.idiom = nsh_core::platform::Idiom::Desktop;
                config.environment.color_scheme = scheme;
                config.viewport = Size::new(px(960.), px(720.));
                let mut app = Headless::start(config).map_err(|error| error.to_string())?;

                app.wait_for("id:maintenance.export")?;
                assert_eq!(app.screen().count("id:maintenance.export-unavailable")?, 0);
                let button = app
                    .screen()
                    .accessibility(Some("id:maintenance.export"))?
                    .ok_or_else(|| "export button should expose accessibility".to_owned())?;
                assert!(!button.disabled && !button.busy);
                app.wait_for("status=Ready")?;

                // Cancelling the Save dialog emits no success status or error dialog and invokes zero exports.
                app.on_pick_save_path(None)?;
                app.type_text("id:maintenance.export-focus", "x")?;
                app.press_key("tab")?;
                app.press_key("tab")?;
                app.press_key("tab")?;
                app.press_key("return")?;
                app.wait_for("status=Ready")?;
                assert_eq!(app.screen().file_requests().len(), 1);
                assert_eq!(service.calls(), 0);
                assert!(app.screen().layout("OK")?.is_none());
                let button = app
                    .screen()
                    .accessibility(Some("id:maintenance.export"))?
                    .ok_or_else(|| "export button should re-enable after cancel".to_owned())?;
                assert!(!button.disabled && !button.busy);

                // Export failure opens error notice cleanly and never emits false success status.
                let failed_target = temp.path().join("failed-diagnostics.zip");
                service.set_error(Some("Disk full"));
                app.on_pick_save_path(Some(failed_target.clone()))?;
                app.press("id:maintenance.export")?;
                app.wait_for("internal error: Disk full")?;
                app.wait_for("status=Ready")?;
                assert!(!failed_target.exists());
                app.press("OK")?;
                app.wait_for_gone("internal error: Disk full", Duration::from_secs(1))?;
                assert_eq!(service.calls(), 1);

                // Confirmed Save destination exports the bundle to target path and reports completion.
                let target = temp.path().join("exported-diagnostics.zip");
                service.set_error(None);
                app.on_pick_save_path(Some(target.clone()))?;
                app.press("id:maintenance.export")?;
                let expected_status = format!(
                    "status=Collect Logs and Diagnostic Data  {}",
                    target.display()
                );
                app.wait_for(&expected_status)?;
                assert_eq!(service.calls(), 2);
                assert_eq!(
                    std::fs::read(&target).map_err(|error| error.to_string())?,
                    b"PK-mock-diagnostics"
                );
                let button = app
                    .screen()
                    .accessibility(Some("id:maintenance.export"))?
                    .ok_or_else(|| "export button should re-enable after export".to_owned())?;
                assert!(!button.disabled && !button.busy);
            }
        }
        Ok(())
    }
}
