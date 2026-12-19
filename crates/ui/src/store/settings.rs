use crate::i18n::{self, LanguageOption};
use crate::services::app_services;

use super::*;

pub fn ui_language() -> LanguageOption {
    state().with(|s| s.ui_language)
}

pub fn set_ui_language(lang: LanguageOption) {
    i18n::apply_locale(lang);
    let _ = app_services().project.save_ui_locale(Some(lang.tag()));
    log::info!("Switched UI language to {}", lang.tag());
    state().update(|s| {
        s.ui_language = lang;
        s.status_message = StatusText::Key("status.language_switched");
    });
}

pub fn log_level() -> LogRecordLevel {
    state().with(|s| s.log_level)
}

pub fn log_dir_summary() -> SharedString {
    let dir = app_services().log.log_dir();
    format!(
        "{}{}",
        nsh_core::t!("welcome.log_dir_prefix"),
        dir.display()
    )
    .into()
}

pub fn set_log_level(level: LogRecordLevel) {
    let services = app_services();
    services.log.set_level(level);
    if let Err(err) = services.project.save_log_level(level) {
        log::error!("Failed to persist log level '{}': {err}", level.as_str());
    } else {
        log::info!("Switched log level mode to {}", level.as_str());
    }
    state().update(|s| {
        s.log_level = level;
        s.status_message = StatusText::Key("status.log_level_switched");
        push_log(s, format!("[log] Level switched to {}", level.as_str()));
    });
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsPage {
    Appearance,
    Keymap,
    Plugins,
    Toolchains,
    Sdk,
    Logging,
}

pub fn settings_page() -> SettingsPage {
    state().with(|s| s.settings_page)
}

pub fn select_settings_page(page: SettingsPage) {
    state().update(|s| {
        if !s.show_settings_modal {
            s.toolchain_draft = s.toolchain.clone();
        }
        s.settings_page = page;
        s.show_settings_modal = true;
    });
}

pub fn open_preferences() {
    select_settings_page(SettingsPage::Appearance);
}

pub fn open_plugin_settings() {
    select_settings_page(SettingsPage::Plugins);
}

pub fn open_toolchain_settings() {
    select_settings_page(SettingsPage::Toolchains);
}

pub fn open_sdk_settings() {
    super::sdk::open_sdk_manager();
}

pub fn toolchain_changed() -> bool {
    state().with(|s| s.toolchain_draft != s.toolchain)
}

pub fn close_settings_modal() {
    state().update(|s| {
        s.show_settings_modal = false;
    });
}

pub fn show_settings_modal() -> bool {
    state().with(|s| s.show_settings_modal)
}

pub fn set_settings_window_open(open: bool) {
    if open && !show_settings_modal() {
        open_preferences();
    } else if !open {
        close_settings_modal();
    }
}

pub fn current_toolchain() -> ToolchainSettings {
    state().with(|s| s.toolchain.clone())
}

pub fn toolchain_summary() -> SharedString {
    state().with(|s| {
        let not_configured = nsh_core::t!("settings.not_configured");
        let not_detected = nsh_core::t!("settings.not_detected");
        let sdk = s.toolchain.sdk_path.as_deref().unwrap_or(&not_configured);
        let arkdown = s.toolchain.arkdown_path.as_deref().unwrap_or(&not_detected);
        let hdc = s.toolchain.hdc_path.as_deref().unwrap_or(&not_detected);
        format!("SDK: {sdk} · Arkdown: {arkdown} · hdc: {hdc}").into()
    })
}

pub fn draft_sdk_path() -> String {
    state().with(|s| s.toolchain_draft.sdk_path.clone().unwrap_or_default())
}
pub fn set_draft_sdk_path(v: String) {
    state().update(|s| s.toolchain_draft.sdk_path = (!v.trim().is_empty()).then_some(v));
}

pub fn draft_arkdown_path() -> String {
    state().with(|s| s.toolchain_draft.arkdown_path.clone().unwrap_or_default())
}
pub fn set_draft_arkdown_path(v: String) {
    state().update(|s| s.toolchain_draft.arkdown_path = (!v.trim().is_empty()).then_some(v));
}

pub fn draft_ohpm_path() -> String {
    state().with(|s| s.toolchain_draft.ohpm_path.clone().unwrap_or_default())
}
pub fn set_draft_ohpm_path(v: String) {
    state().update(|s| s.toolchain_draft.ohpm_path = (!v.trim().is_empty()).then_some(v));
}

pub(crate) fn draft_backend() -> open_deveco_core::BuildBackend {
    state().with(|s| s.toolchain_draft.build_backend)
}
pub(crate) fn set_draft_backend(backend: open_deveco_core::BuildBackend) {
    state().update(|s| s.toolchain_draft.build_backend = backend);
}

pub fn draft_hvigorw_path() -> String {
    state().with(|s| s.toolchain_draft.hvigorw_path.clone().unwrap_or_default())
}
pub fn set_draft_hvigorw_path(v: String) {
    state().update(|s| s.toolchain_draft.hvigorw_path = (!v.trim().is_empty()).then_some(v));
}

pub fn draft_hdc_path() -> String {
    state().with(|s| s.toolchain_draft.hdc_path.clone().unwrap_or_default())
}
pub fn set_draft_hdc_path(v: String) {
    state().update(|s| s.toolchain_draft.hdc_path = (!v.trim().is_empty()).then_some(v));
}

pub fn draft_node_path() -> String {
    state().with(|s| s.toolchain_draft.node_path.clone().unwrap_or_default())
}
pub fn set_draft_node_path(v: String) {
    state().update(|s| s.toolchain_draft.node_path = (!v.trim().is_empty()).then_some(v));
}

pub fn draft_java_home() -> String {
    state().with(|s| s.toolchain_draft.java_home.clone().unwrap_or_default())
}
pub fn set_draft_java_home(v: String) {
    state().update(|s| s.toolchain_draft.java_home = (!v.trim().is_empty()).then_some(v));
}

pub(crate) fn build_cache() -> bool {
    state().with(|s| !s.toolchain_draft.disable_build_cache)
}

pub(crate) fn set_build_cache(value: bool) {
    state().update(|s| s.toolchain_draft.disable_build_cache = !value);
}

pub(crate) fn build_jobs() -> SharedString {
    state().with(|s| {
        s.toolchain_draft
            .build_jobs
            .map(|n| n.to_string())
            .unwrap_or_else(|| nsh_core::t!("run_config.auto"))
            .into()
    })
}

pub(crate) fn set_build_jobs(value: u16) {
    state().update(|s| s.toolchain_draft.build_jobs = std::num::NonZeroU16::new(value));
}

pub fn detect_toolchain_draft() {
    let services = app_services();
    if let Ok(detected) = services.project.detect_toolchain_settings() {
        state().update(|s| {
            s.toolchain_draft = ToolchainSettings {
                build_backend: s.toolchain_draft.build_backend,
                build_jobs: s.toolchain_draft.build_jobs,
                disable_build_cache: s.toolchain_draft.disable_build_cache,
                ..detected
            };
            s.status_message = StatusText::Key("status.detected_toolchain");
        });
    }
}

pub fn save_toolchain_modal() {
    persist_toolchain(true);
}

pub(crate) fn apply_toolchain_draft() {
    persist_toolchain(false);
}

fn persist_toolchain(close: bool) {
    let services = app_services();
    let draft = state().with(|s| s.toolchain_draft.clone());
    match services.project.save_toolchain_settings(&draft) {
        Ok(()) => {
            services.device.configure_toolchain(&draft);
            let root = state().with(|s| s.project.root.clone());
            services.lsp.configure_workspace(&root, &draft);
            native::prepare(false);
            state().update(|s| {
                s.toolchain = draft;
                s.show_settings_modal = !close;
                s.status_message = StatusText::Key("status.saved_toolchain");
                push_log(s, "[settings] Saved toolchain settings to sqlite");
            });
            refresh_devices();
        }
        Err(err) => {
            log::error!("Failed to save toolchain settings modal: {err}");
            state().update(|s| {
                s.status_message = StatusText::Custom(
                    format!("{}: {err}", nsh_core::t!("status.save_failed")).into(),
                );
                push_log(s, format!("[settings] Save error: {err}"));
            });
        }
    }
}
