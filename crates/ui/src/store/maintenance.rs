//! Maintenance state: update check, diagnostic bundles, crash notices and
//! plugin diagnostics. All host work is dispatched through `AppMaintenanceService`.
use std::path::PathBuf;

use nsh_core::prelude::*;
use open_deveco_core::{
    AppUpdateInfo, CrashReport, DiagnosticBundle, DiagnosticBundleRequest, MaintenanceSettings,
    MemoryUsage, PluginDiagnosticEntry, UpdateChannel,
};

use super::{StatusText, notices, state};
use crate::services::app_services;

#[derive(Clone, Default)]
pub(crate) struct MaintenanceState {
    pub settings: MaintenanceSettings,
    pub checking: bool,
    pub update: Option<AppUpdateInfo>,
    pub update_error: Option<SharedString>,
    pub exporting: bool,
    pub bundle_result: Option<DiagnosticBundle>,
    pub bundle_error: Option<SharedString>,
    pub crash: Option<CrashReport>,
    pub crash_dismissed: bool,
    pub plugin_diagnostics: Vec<PluginDiagnosticEntry>,
    pub memory: Option<MemoryUsage>,
}

pub(crate) fn maintenance() -> Signal<MaintenanceState> {
    crate::projects::local::<MaintenanceState>()
}

pub(crate) fn settings() -> MaintenanceSettings {
    maintenance().with(|s| s.settings.clone())
}

pub(crate) fn update() -> Option<AppUpdateInfo> {
    maintenance().with(|s| s.update.clone())
}

pub(crate) fn checking() -> bool {
    maintenance().with(|s| s.checking)
}

pub(crate) fn exporting() -> bool {
    maintenance().with(|s| s.exporting)
}

pub(crate) fn memory() -> Option<MemoryUsage> {
    maintenance().with(|s| s.memory)
}

pub(crate) fn plugin_diagnostics() -> Vec<PluginDiagnosticEntry> {
    maintenance().with(|s| s.plugin_diagnostics.clone())
}

pub(crate) fn crash_report() -> Option<CrashReport> {
    maintenance().with(|s| {
        if s.crash_dismissed {
            None
        } else {
            s.crash.clone()
        }
    })
}

pub(crate) fn load() {
    let service = app_services().maintenance;
    let settings = service.settings();
    let crash = service.last_crash().ok().flatten();
    let diagnostics = service.plugin_diagnostics();
    let changed = maintenance().with(|s| {
        s.settings != settings || s.crash != crash || s.plugin_diagnostics != diagnostics
    });
    if changed {
        maintenance().update(|s| {
            s.settings = settings;
            s.crash = crash;
            s.plugin_diagnostics = diagnostics;
        });
    }
}

pub(crate) fn refresh_diagnostics() {
    let diagnostics = app_services().maintenance.plugin_diagnostics();
    let changed = maintenance().with(|s| s.plugin_diagnostics != diagnostics);
    if changed {
        maintenance().update(|s| s.plugin_diagnostics = diagnostics);
    }
}

pub(crate) fn save_settings(next: MaintenanceSettings) {
    let service = app_services().maintenance;
    match service.save_settings(&next) {
        Ok(()) => {
            maintenance().update(|s| s.settings = next);
        }
        Err(error) => {
            log::error!("Failed to save maintenance settings: {error}");
            notices::post(
                notices::Level::Error,
                format!("{}: {error}", nsh_core::t!("settings.save_failed")),
                None,
            );
        }
    }
}

static AUTO_CHECK_STARTED: std::sync::Once = std::sync::Once::new();

pub(crate) fn auto_check_once() {
    if !settings().auto_check {
        return;
    }
    AUTO_CHECK_STARTED.call_once(|| check_update(true));
}

pub(crate) fn check_update(silent: bool) {
    if checking() {
        return;
    }
    let service = app_services().maintenance;
    let settings = maintenance().with(|s| s.settings.clone());
    maintenance().update(|s| {
        s.checking = true;
        s.update_error = None;
    });
    crate::plugins::background_task(
        move |_| service.check_update(&settings).map_err(|e| e.to_string()),
        move |result| {
            maintenance().update(|s| s.checking = false);
            match result {
                Ok(info) => {
                    let ignored = maintenance().with(|s| {
                        s.settings.ignored_version.as_deref() == Some(info.latest_version.as_str())
                    });
                    if info.available && !ignored {
                        notices::post(
                            notices::Level::Info,
                            format!(
                                "{} {} → {}",
                                nsh_core::t!("maintenance.update_available"),
                                info.current_version,
                                info.latest_version
                            ),
                            None,
                        );
                    } else if !silent && !info.available {
                        notices::post(
                            notices::Level::Info,
                            nsh_core::t!("maintenance.up_to_date"),
                            None,
                        );
                    }
                    if !silent {
                        state().update(|s| {
                            s.status_message = StatusText::Key("maintenance.update_checked");
                        });
                    }
                    maintenance().update(|s| s.update = Some(info));
                }
                Err(error) => {
                    log::info!("Update check failed: {error}");
                    if !silent {
                        maintenance().update(|s| s.update_error = Some(error.clone().into()));
                        notices::post(notices::Level::Warning, error, None);
                    }
                }
            }
        },
    );
}

pub(crate) fn open_download_url(url: &str) {
    if url.starts_with("https://") || url.starts_with("http://") {
        drop(nsh_core::element::open_url(url.to_owned()));
    }
}

pub(crate) fn ignore_version(version: &str) {
    let mut next = settings();
    next.ignored_version = Some(version.to_owned());
    save_settings(next);
    notices::post(
        notices::Level::Info,
        nsh_core::t!("maintenance.update_ignored"),
        None,
    );
}

pub(crate) fn open_log_dir() {
    let dir = app_services().log.log_dir();
    drop(nsh_core::element::reveal_path(dir));
}

pub(crate) fn export_bundle(archive: PathBuf) {
    if exporting() {
        return;
    }
    let service = app_services().maintenance;
    maintenance().update(|s| {
        s.exporting = true;
        s.bundle_error = None;
        s.bundle_result = None;
    });
    crate::plugins::background_task(
        move |_| {
            let request = DiagnosticBundleRequest {
                archive,
                app_version: service.current_version(),
                log_files: Vec::new(),
                plugins: Vec::new(),
                home_dir: None,
            };
            service
                .export_diagnostic_bundle(&request)
                .map_err(|e| e.to_string())
        },
        |result| {
            maintenance().update(|s| s.exporting = false);
            match result {
                Ok(bundle) => {
                    state().update(|s| {
                        s.status_message = StatusText::Custom(
                            format!(
                                "{} {}",
                                nsh_core::t!("maintenance.bundle_exported"),
                                bundle.archive.display()
                            )
                            .into(),
                        );
                    });
                    notices::post(
                        notices::Level::Success,
                        format!(
                            "{} {}",
                            nsh_core::t!("maintenance.bundle_exported"),
                            bundle.archive.display()
                        ),
                        None,
                    );
                    drop(nsh_core::element::reveal_path(bundle.archive.clone()));
                    maintenance().update(|s| s.bundle_result = Some(bundle));
                }
                Err(error) => {
                    maintenance().update(|s| s.bundle_error = Some(error.clone().into()));
                    notices::post(notices::Level::Error, error, None);
                }
            }
        },
    );
}

pub(crate) fn dismiss_crash() {
    let service = app_services().maintenance;
    let _ = service.dismiss_crash();
    maintenance().update(|s| s.crash_dismissed = true);
}

pub(crate) fn poll_memory() {
    let usage = app_services().maintenance.memory_usage();
    let changed = maintenance().with(|s| s.memory != usage);
    if changed {
        maintenance().update(|s| s.memory = usage);
    }
}

pub(crate) fn report_issue_url(crash: Option<&CrashReport>) -> String {
    let title = match crash {
        Some(c) => format!("[crash] {}: {}", c.os, first_line(&c.message, 60)),
        None => "[bug] ".to_owned(),
    };
    let body = match crash {
        Some(c) => format!(
            "### Summary\n{title}\n\n### Version\n{}\n\n### OS\n{}\n\n### Crash\n```\n{}\n{}\n```\n\n<!-- Attach a diagnostic bundle exported from Help > Export Diagnostic Bundle. -->",
            c.app_version,
            c.os,
            c.message,
            c.location.as_deref().unwrap_or("")
        ),
        None => "### Summary\n\n### Steps to reproduce\n1. \n\n### Version\n".to_owned(),
    };
    format!(
        "https://github.com/harmony-contrib/open-deveco/issues/new?title={}&body={}",
        encode(&title),
        encode(&body)
    )
}

fn first_line(text: &str, max: usize) -> String {
    let line = text.lines().next().unwrap_or("").trim();
    if line.chars().count() > max {
        format!("{}…", line.chars().take(max).collect::<String>())
    } else {
        line.to_owned()
    }
}

fn encode(value: &str) -> String {
    let mut out = String::new();
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            b' ' => out.push_str("%20"),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

pub(crate) fn format_bytes(bytes: u64) -> String {
    const MIB: f64 = 1024.0 * 1024.0;
    let mib = bytes as f64 / MIB;
    if mib >= 1024.0 {
        format!("{:.1} GB", mib / 1024.0)
    } else {
        format!("{mib:.0} MB")
    }
}

/// Memory warning threshold: two thirds of physical RAM when known, else 6 GiB.
pub(crate) fn memory_high(usage: &MemoryUsage) -> bool {
    let limit = usage
        .total_bytes
        .map(|t| t / 3 * 2)
        .unwrap_or(6 * 1024 * 1024 * 1024);
    usage.rss_bytes >= limit
}

#[allow(dead_code)]
pub(crate) fn update_available() -> bool {
    maintenance().with(|s| {
        s.update.as_ref().is_some_and(|u| {
            u.available && s.settings.ignored_version.as_deref() != Some(u.latest_version.as_str())
        })
    })
}

#[allow(dead_code)]
pub(crate) fn channel_label(channel: UpdateChannel) -> &'static str {
    match channel {
        UpdateChannel::Stable => "Stable",
        UpdateChannel::Preview => "Preview",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_issue_url_with_encoded_crash_details() {
        let crash = CrashReport {
            timestamp: 1,
            app_version: "0.1.0".into(),
            os: "linux x86_64".into(),
            message: "index out of bounds\nbacktrace".into(),
            location: Some("main.rs:42".into()),
        };
        let url = report_issue_url(Some(&crash));
        assert!(url.starts_with("https://github.com/harmony-contrib/open-deveco/issues/new?"));
        assert!(url.contains("index%20out%20of%20bounds"));
        assert!(url.contains("main.rs%3A42"));
    }

    #[test]
    fn memory_threshold_and_formatting() {
        let usage = MemoryUsage {
            rss_bytes: 2 * 1024 * 1024 * 1024,
            total_bytes: Some(3 * 1024 * 1024 * 1024),
        };
        assert!(memory_high(&usage));
        assert_eq!(format_bytes(usage.rss_bytes), "2.0 GB");
        let small = MemoryUsage {
            rss_bytes: 200 * 1024 * 1024,
            total_bytes: Some(8 * 1024 * 1024 * 1024),
        };
        assert!(!memory_high(&small));
        assert_eq!(format_bytes(small.rss_bytes), "200 MB");
    }
}
