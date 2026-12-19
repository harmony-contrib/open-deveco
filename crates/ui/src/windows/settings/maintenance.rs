//! Settings > Maintenance: update checks, memory indicator, crash marker and
//! diagnostic bundle export.
use super::group;
use crate::controls::{option_checkbox, primary_button, scope_chip, secondary_button};
use crate::i18n::{tr, tr_string};
use crate::store;
use nsh_base::theme;
use nsh_core::file_dialog::SaveDialog;
use nsh_core::prelude::*;
use open_deveco_core::UpdateChannel;

fn channel_chip(channel: UpdateChannel) -> impl IntoElement {
    let label = match channel {
        UpdateChannel::Stable => tr("maintenance.channel_stable")(),
        UpdateChannel::Preview => tr("maintenance.channel_preview")(),
    };
    scope_chip(
        label,
        move || store::maintenance::settings().channel == channel,
        move || {
            let mut next = store::maintenance::settings();
            if next.channel != channel {
                next.channel = channel;
                store::maintenance::save_settings(next);
            }
        },
    )
}

pub(super) fn maintenance_page() -> impl IntoElement {
    view()
        .w_full()
        .flex_col()
        .gap_5()
        .child(group(
            "maintenance.updates",
            view()
                .w_full()
                .flex_col()
                .gap_3()
                .child(option_checkbox(
                    "maintenance.auto_check",
                    || store::maintenance::settings().auto_check,
                    |value| {
                        let mut next = store::maintenance::settings();
                        next.auto_check = value;
                        store::maintenance::save_settings(next);
                    },
                ))
                .child(
                    text(tr("maintenance.channel_desc"))
                        .text_size(px(12.5))
                        .text_color(|| theme().muted_foreground),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(channel_chip(UpdateChannel::Stable))
                        .child(channel_chip(UpdateChannel::Preview)),
                )
                .child(
                    view()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(
                            primary_button(tr("maintenance.check_now"), || {
                                store::maintenance::check_update(false)
                            })
                            .disabled(store::maintenance::checking),
                        )
                        .child(
                            text(|| {
                                let state = store::maintenance::maintenance();
                                let s = state.get();
                                if s.checking {
                                    tr_string("maintenance.checking")()
                                } else if let Some(info) = s.update {
                                    if info.available {
                                        format!(
                                            "v{} → v{}",
                                            info.current_version, info.latest_version
                                        )
                                    } else {
                                        tr_string("maintenance.up_to_date")()
                                    }
                                } else {
                                    String::new()
                                }
                            })
                            .text_size(px(12.5))
                            .text_color(|| theme().muted_foreground),
                        ),
                )
                .child(when(
                    || store::maintenance::update().is_some_and(|u| u.available),
                    || {
                        let info = store::maintenance::update().expect("update present");
                        let version = info.latest_version.clone();
                        let url = info.download_url.clone();
                        let url_check = url.clone();
                        view()
                            .w_full()
                            .min_w(px(0.))
                            .p_2p5()
                            .rounded(|| theme().radius)
                            .bg(|| theme().card)
                            .border_1()
                            .border_color(|| theme().border)
                            .flex_col()
                            .gap_2()
                            .child(
                                view()
                                    .flex_row()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        text(SharedString::from(format!(
                                            "{} v{}",
                                            nsh_core::t!("maintenance.update_available"),
                                            info.latest_version
                                        )))
                                        .text_size(px(13.))
                                        .font_weight(FontWeight::SEMIBOLD),
                                    )
                                    .child(when(
                                        move || !url_check.is_empty(),
                                        move || {
                                            let url = url.clone();
                                            primary_button(
                                                tr("maintenance.open_download"),
                                                move || store::maintenance::open_download_url(&url),
                                            )
                                        },
                                    ))
                                    .child(secondary_button(tr("maintenance.ignore_version"), {
                                        let version = version.clone();
                                        move || store::maintenance::ignore_version(&version)
                                    })),
                            )
                            .child(
                                text(SharedString::from(info.notes.clone()))
                                    .max_h(px(140.))
                                    .overflow_hidden()
                                    .text_size(px(12.))
                                    .text_color(|| theme().muted_foreground),
                            )
                    },
                )),
        ))
        .child(group(
            "maintenance.diagnostics",
            view()
                .w_full()
                .flex_col()
                .gap_3()
                .child(
                    text(tr("maintenance.diagnostics_desc"))
                        .text_size(px(12.5))
                        .text_color(|| theme().muted_foreground),
                )
                .child(
                    view()
                        .flex_row()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            primary_button(tr("maintenance.export_bundle"), || {
                                let state = store::maintenance::maintenance();
                                spawn(async move {
                                    let dialog = SaveDialog::new()
                                        .file_name("open-deveco-diagnostics.zip")
                                        .title(tr_string("maintenance.export_bundle")());
                                    if let Ok(Some(path)) = pick_save_path(dialog).await {
                                        store::maintenance::export_bundle(path);
                                    }
                                });
                                let _ = state;
                            })
                            .disabled(store::maintenance::exporting),
                        )
                        .child(secondary_button(tr("maintenance.open_logs"), || {
                            store::maintenance::open_log_dir()
                        }))
                        .child(secondary_button(tr("maintenance.report_issue"), || {
                            let crash = store::maintenance::crash_report();
                            let url = store::maintenance::report_issue_url(crash.as_ref());
                            drop(nsh_core::element::open_url(url));
                        })),
                )
                .child(
                    text(|| {
                        let state = store::maintenance::maintenance().get();
                        if let Some(error) = state.bundle_error {
                            format!("{}: {error}", nsh_core::t!("maintenance.export_failed"))
                        } else if let Some(bundle) = state.bundle_result {
                            format!(
                                "{} {}",
                                nsh_core::t!("maintenance.bundle_exported"),
                                bundle.archive.display()
                            )
                        } else {
                            String::new()
                        }
                    })
                    .text_size(px(12.5))
                    .text_color(|| theme().muted_foreground),
                ),
        ))
        .child(group(
            "maintenance.memory",
            view()
                .w_full()
                .flex_col()
                .gap_2()
                .child(option_checkbox(
                    "maintenance.show_memory",
                    || store::maintenance::settings().show_memory,
                    |value| {
                        let mut next = store::maintenance::settings();
                        next.show_memory = value;
                        store::maintenance::save_settings(next);
                        store::maintenance::poll_memory();
                    },
                ))
                .child(
                    text(tr("maintenance.memory_desc"))
                        .text_size(px(12.5))
                        .text_color(|| theme().muted_foreground),
                )
                .child(
                    text(|| {
                        store::maintenance::poll_memory();
                        store::maintenance::memory()
                            .map(|m| {
                                let rss = store::maintenance::format_bytes(m.rss_bytes);
                                match m.total_bytes {
                                    Some(total) => {
                                        let warn = if store::maintenance::memory_high(&m) {
                                            format!(
                                                " · {}",
                                                nsh_core::t!("maintenance.memory_high")
                                            )
                                        } else {
                                            String::new()
                                        };
                                        format!(
                                            "{rss} / {}{warn}",
                                            store::maintenance::format_bytes(total)
                                        )
                                    }
                                    None => rss,
                                }
                            })
                            .unwrap_or_default()
                    })
                    .text_size(px(12.5))
                    .text_color(|| theme().muted_foreground),
                ),
        ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::LanguageOption;
    use crate::services::{app_services, set_app_services};
    use nsh_engine::{EngineConfig, Size};
    use nsh_testing::Headless;
    use open_deveco_core::{
        AppMaintenanceService, AppServices, AppUpdateInfo, CoreResult, CrashReport,
        DiagnosticBundle, DiagnosticBundleRequest, MaintenanceSettings, MemoryUsage,
        PluginDiagnosticEntry, UpdateChannel,
    };
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    struct Fixture {
        settings: Mutex<MaintenanceSettings>,
        update: Mutex<Option<AppUpdateInfo>>,
        exported: Mutex<Vec<DiagnosticBundleRequest>>,
        crash: Mutex<Option<CrashReport>>,
        diagnostics: Mutex<Vec<PluginDiagnosticEntry>>,
    }

    impl AppMaintenanceService for Fixture {
        fn name(&self) -> &'static str {
            "fixture"
        }
        fn settings(&self) -> MaintenanceSettings {
            self.settings.lock().unwrap().clone()
        }
        fn save_settings(&self, settings: &MaintenanceSettings) -> CoreResult<()> {
            *self.settings.lock().unwrap() = settings.clone();
            Ok(())
        }
        fn check_update(&self, _settings: &MaintenanceSettings) -> CoreResult<AppUpdateInfo> {
            Ok(self.update.lock().unwrap().clone().unwrap_or_default())
        }
        fn export_diagnostic_bundle(
            &self,
            request: &DiagnosticBundleRequest,
        ) -> CoreResult<DiagnosticBundle> {
            self.exported.lock().unwrap().push(request.clone());
            Ok(DiagnosticBundle {
                archive: request.archive.clone(),
                entries: vec!["manifest.json".into()],
                bytes: 10,
            })
        }
        fn last_crash(&self) -> CoreResult<Option<CrashReport>> {
            Ok(self.crash.lock().unwrap().clone())
        }
        fn dismiss_crash(&self) -> CoreResult<()> {
            *self.crash.lock().unwrap() = None;
            Ok(())
        }
        fn plugin_diagnostics(&self) -> Vec<PluginDiagnosticEntry> {
            self.diagnostics.lock().unwrap().clone()
        }
        fn memory_usage(&self) -> Option<MemoryUsage> {
            Some(MemoryUsage {
                rss_bytes: 128 * 1024 * 1024,
                total_bytes: Some(8 * 1024 * 1024 * 1024),
            })
        }
    }

    struct Restore(AppServices);
    impl Drop for Restore {
        fn drop(&mut self) {
            set_app_services(self.0.clone());
        }
    }

    #[component]
    fn Harness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        view()
            .w_full()
            .h_full()
            .flex_col()
            .child(crate::controls::primary_button("Open Maintenance", || {
                store::select_settings_page(store::SettingsPage::Maintenance)
            }))
            .child(crate::windows::settings_window())
    }

    fn start(fixture: Arc<Fixture>) -> (Headless, Restore) {
        let previous = app_services();
        let restore = Restore(previous.clone());
        set_app_services(AppServices {
            maintenance: fixture,
            ..previous
        });
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<Harness>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = Size::new(px(1000.), px(720.));
        let mut app = Headless::start(config).expect("settings maintenance");
        app.wait_for("Open Maintenance")
            .expect("harness button rendered");
        app.press("Open Maintenance")
            .expect("open maintenance page");
        (app, restore)
    }

    #[test]
    fn maintenance_page_shows_update_memory_and_plugin_diagnostics() -> Result<(), String> {
        let fixture = Arc::new(Fixture::default());
        fixture.update.lock().unwrap().replace(AppUpdateInfo {
            current_version: "0.1.0".into(),
            latest_version: "0.2.0".into(),
            available: true,
            notes: "Notes".into(),
            download_url: "https://example.invalid/release".into(),
            prerelease: false,
        });
        fixture
            .diagnostics
            .lock()
            .unwrap()
            .push(PluginDiagnosticEntry {
                id: "demo".into(),
                name: "Demo".into(),
                version: "1.0.0".into(),
                enabled: true,
                load_ms: Some(12),
                last_error: None,
                timeouts: 0,
                traps: 1,
            });
        let (mut app, _restore) = start(fixture.clone());
        app.wait_for("Maintenance")?;
        app.wait_for("Diagnostics & Crashes")?;
        app.wait_for("Check for Updates")?;
        app.wait_for("128 MB / 8.0 GB")?;
        app.press("Check for Updates")?;
        app.wait_for("New version available v0.2.0")?;
        app.wait_for("Open Download Page")?;
        app.press("Ignore This Version")?;
        assert_eq!(
            fixture.settings.lock().unwrap().ignored_version.as_deref(),
            Some("0.2.0")
        );
        Ok(())
    }

    #[test]
    fn update_channel_chip_saves_settings() -> Result<(), String> {
        let fixture = Arc::new(Fixture::default());
        let (mut app, _restore) = start(fixture.clone());
        app.wait_for("Preview")?;
        app.press("Preview")?;
        assert_eq!(
            fixture.settings.lock().unwrap().channel,
            UpdateChannel::Preview
        );
        Ok(())
    }
}
