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
    format!("{}{}", nsh_core::t!("welcome.log_dir_prefix"), dir.display()).into()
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
        let ohpm = s.toolchain.ohpm_path.as_deref().unwrap_or(&not_detected);
        let hdc = s.toolchain.hdc_path.as_deref().unwrap_or(&not_detected);
        format!("SDK: {sdk} · ohpm: {ohpm} · hdc: {hdc}").into()
    })
}

pub fn draft_sdk_path() -> String {
    state().with(|s| s.toolchain_draft.sdk_path.clone().unwrap_or_default())
}
pub fn set_draft_sdk_path(v: String) {
    state().update(|s| s.toolchain_draft.sdk_path = (!v.trim().is_empty()).then_some(v));
}

pub fn draft_ohpm_path() -> String {
    state().with(|s| s.toolchain_draft.ohpm_path.clone().unwrap_or_default())
}
pub fn set_draft_ohpm_path(v: String) {
    state().update(|s| s.toolchain_draft.ohpm_path = (!v.trim().is_empty()).then_some(v));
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

pub fn detect_toolchain_draft() {
    let services = app_services();
    if let Ok(detected) = services.project.detect_toolchain_settings() {
        state().update(|s| {
            s.toolchain_draft = detected;
            s.status_message = StatusText::Key("status.detected_toolchain");
        });
    }
}

pub fn save_toolchain_modal() {
    let services = app_services();
    let draft = state().with(|s| s.toolchain_draft.clone());
    match services.project.save_toolchain_settings(&draft) {
        Ok(()) => {
            services.device.configure_toolchain(&draft);
            let root = state().with(|s| s.project.root.clone());
            services.lsp.configure_workspace(&root, &draft);
            state().update(|s| {
                s.toolchain = draft;
                s.show_settings_modal = false;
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

pub fn ensure_terminal_session(cols: u16, rows: u16) -> Option<u64> {
    if let Some(existing) = state().with(|s| s.terminal_session_id) {
        return Some(existing);
    }
    let services = app_services();
    let (cwd, pending_cd) = state().with(|s| (s.project.root.clone(), s.pending_terminal_cd.clone()));
    match services.terminal.open_session(&cwd, cols, rows) {
        Ok(sid) => {
            if let Some(cmd) = pending_cd {
                let _ = services.terminal.write_input(sid, cmd.as_bytes());
            }
            state().update(|s| {
                s.terminal_session_id = Some(sid);
                s.pending_terminal_cd = None;
                s.terminal_status =
                    StatusText::Custom(format!("PTY #{sid} ({})", cwd.display()).into());
            });
            Some(sid)
        }
        Err(err) => {
            log::error!("Failed to initialize embedded PTY terminal: {err}");
            state().update(|s| {
                s.terminal_status = StatusText::Custom(
                    format!("{}: {err}", nsh_core::t!("status.pty_unavailable")).into(),
                );
            });
            None
        }
    }
}

pub fn write_terminal_input(data: &[u8]) {
    let Some(sid) = ensure_terminal_session(80, 24) else {
        return;
    };
    let _ = app_services().terminal.write_input(sid, data);
}

pub fn resize_terminal(cols: u16, rows: u16) {
    if let Some(sid) = state().with(|s| s.terminal_session_id) {
        let _ = app_services().terminal.resize_session(sid, cols, rows);
    }
}

pub fn drain_terminal_output() -> Vec<u8> {
    let Some(sid) = state().with(|s| s.terminal_session_id) else {
        return Vec::new();
    };
    app_services()
        .terminal
        .drain_output(sid)
        .unwrap_or_default()
}

pub fn restart_terminal_session() {
    let services = app_services();
    let old = state().with(|s| s.terminal_session_id);
    if let Some(sid) = old {
        let _ = services.terminal.close_session(sid);
    }
    state().update(|s| {
        s.terminal_session_id = None;
        s.terminal_status = StatusText::Key("status.terminal_restarting");
    });
    let _ = ensure_terminal_session(80, 24);
}

pub fn terminal_status() -> SharedString {
    state().with(|s| s.terminal_status.resolve())
}
