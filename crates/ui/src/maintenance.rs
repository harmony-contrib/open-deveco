//! Host maintenance actions shared by the desktop menu, settings and status bar.
mod about;
mod ide;
pub(crate) use ide::{export_settings, import_settings, restore_settings};
mod notices;
mod snapshot;
mod survey;
pub(crate) use about::{about_window, show_about};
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
        config_menu, hint_tooltip, lucide_icon, menu_action, option_checkbox, secondary_button,
        secondary_icon_button,
    },
    i18n::tr,
    icons::Lucide,
    plugins, projects,
    services::app_services,
    store,
};
use nsh_base::theme;
use nsh_core::{LineHeight, prelude::*};
use open_deveco_core::{AppMaintenanceService, CoreError, MaintenanceSettings, UpdateChannel};
use std::{
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

static SERVICE: OnceLock<Arc<dyn AppMaintenanceService>> = OnceLock::new();
static STARTED: AtomicBool = AtomicBool::new(false);

/// Register the host once before starting a standalone desktop surface.
pub fn set_maintenance(service: Arc<dyn AppMaintenanceService>) {
    if SERVICE.set(service).is_err() {
        log::warn!("The maintenance service is already registered");
    }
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
    let Some(service) = SERVICE.get() else { return };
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
    sample();
    let _timer = set_interval(Duration::from_secs(15), sample);
}

fn sample() {
    let settings = store::editor_pref(|p| p.maintenance.clone());
    if !projects::active() || (!settings.show_memory && settings.memory_warning_mb == 0) {
        return;
    }
    let Some(service) = SERVICE.get() else { return };
    plugins::background_task(
        move |_| Ok(service.memory_bytes()),
        move |result| {
            let Ok(value) = result else { return };
            let mb = value.map(|v| v / (1024 * 1024));
            let warn = mb.is_some_and(|n| {
                settings.memory_warning_mb > 0 && n >= u64::from(settings.memory_warning_mb)
            });
            let alert = warn && !state().with_untracked(|s| s.warned);
            state().update(|s| {
                s.memory = mb;
                s.warned = warn;
            });
            if alert && projects::active() {
                show(Notice::Memory(mb.unwrap_or_default()));
            }
        },
    );
}

pub(super) fn status() -> impl IntoElement {
    when(
        || store::editor_pref(|p| p.maintenance.show_memory),
        || {
            sample();
            nsh_base::button()
                .test_id("maintenance-memory")
                .on_press(open_system)
                .h(px(22.))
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

pub(super) fn open_system() {
    store::select_settings_page(store::SettingsPage::System)
}

pub(super) fn system_settings() -> impl IntoElement {
    view()
        .w_full()
        .flex_col()
        .gap_3()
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
                                move || store::edit_pref(|p| p.maintenance.memory_warning_mb = n),
                            )
                            .into_element()
                        })
                        .collect(),
                )),
        )
        .child(note("maintenance.advice"))
}

fn limit_label(mb: u32) -> SharedString {
    if mb == 0 {
        tr("plugins.disabled")()
    } else {
        format!("{mb} MB").into()
    }
}

fn row() -> View {
    view().w_full().flex_row().items_center().gap_2()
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
    view()
        .w_full()
        .flex_col()
        .gap_4()
        .child(
            row()
                .child(option_checkbox(
                    "maintenance.automatic",
                    || store::draft_pref(|p| p.maintenance.automatic),
                    |on| store::edit_pref(|p| p.maintenance.automatic = on),
                ))
                .child(config_menu(
                    Lucide::RefreshCw,
                    || tr(channel_name(store::draft_pref(|p| p.maintenance.channel)))(),
                    || px(200.),
                    [UpdateChannel::Preview, UpdateChannel::Stable]
                        .into_iter()
                        .map(|channel| {
                            menu_action(tr(channel_name(channel)), move || {
                                store::edit_pref(|p| p.maintenance.channel = channel)
                            })
                            .into_element()
                        })
                        .collect(),
                )),
        )
        .child(note("maintenance.network"))
        .child(
            text(|| {
                format!(
                    "{}  {}",
                    nsh_core::t!("maintenance.last"),
                    state()
                        .with(|s| s.checked.clone())
                        .unwrap_or_else(|| "—".into())
                )
            })
            .text_size(px(12.5))
            .text_color(|| theme().muted_foreground),
        )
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
                .disabled(|| state().with(|s| s.checking)),
            ),
        )
        .child(when(
            || store::draft_pref(|p| p.maintenance.ignored_version.is_some()),
            || {
                row().child(secondary_button(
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
                ))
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
    let Some(service) = SERVICE.get() else { return };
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

pub(super) fn export() {
    let Some(service) = SERVICE.get() else { return };
    if state().with_untracked(|s| s.exporting) {
        return;
    }
    state().update(|s| s.exporting = true);
    plugins::background_task(
        move |host| {
            let enabled = host
                .catalog()
                .plugins
                .iter()
                .filter(|p| p.enabled)
                .map(|p| (p.id.clone(), p.version.clone()))
                .collect::<Vec<_>>();
            service.export_bundle(&enabled).map_err(|e| e.to_string())
        },
        |outcome| {
            state().update(|s| s.exporting = false);
            match outcome {
                Ok(bundle) => {
                    store::set_status_custom(format!(
                        "{}  {}",
                        nsh_core::t!("maintenance.export"),
                        bundle.path.display()
                    ));
                    drop(nsh_core::element::reveal_path(&bundle.path));
                }
                Err(e) => show(Notice::Message("maintenance.export", e)),
            }
        },
    );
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
                        .disabled(|| state().with(|s| s.exporting)),
                ),
        )
        .child(note("maintenance.redaction"))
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
    use open_deveco_core::{AppServices, CoreError, CoreResult, LogRecordLevel, LogService};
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
}
