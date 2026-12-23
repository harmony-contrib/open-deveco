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
    },
    i18n::tr,
    icons::Lucide,
    plugins, projects,
    services::app_services,
    store,
};
use nsh_base::theme;
use nsh_core::prelude::*;
use open_deveco_core::{AppMaintenanceService, MaintenanceSettings, UpdateChannel};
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

#[derive(Clone, Default)]
struct State {
    checking: bool,
    checked: Option<String>,
    exporting: bool,
    reading: bool,
    errors: Vec<String>,
    memory: Option<u64>,
    warned: bool,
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

fn refresh() {
    let Some(service) = SERVICE.get() else { return };
    if state().with_untracked(|s| s.reading) {
        return;
    }
    state().update(|s| s.reading = true);
    plugins::background_task(
        move |_| service.recent_errors(30).map_err(|e| e.to_string()),
        |result| {
            state().update(|s| {
                s.reading = false;
                s.errors = result.unwrap_or_else(|e| vec![e]);
            });
        },
    )
}

pub(super) fn logging() -> impl IntoElement {
    refresh();
    view()
        .w_full()
        .flex_col()
        .gap_3()
        .child(
            row()
                .child(secondary_button(tr("maintenance.logs"), logs))
                .child(
                    secondary_button(tr("maintenance.export"), export)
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
                    secondary_button(tr("maintenance.refresh"), refresh)
                        .disabled(|| state().with(|s| s.reading)),
                ),
        )
        .child(when(
            || state().with(|s| !s.reading && s.errors.is_empty()),
            || note("maintenance.empty"),
        ))
        .child(each(
            || state().with(|s| s.errors.iter().cloned().enumerate().collect::<Vec<_>>()),
            |(i, _)| *i,
            |item, _| {
                text(move || item.get().1)
                    .text_size(px(12.))
                    .text_color(|| theme().foreground)
            },
        ))
}

#[cfg(test)]
mod tests {
    use super::*;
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
