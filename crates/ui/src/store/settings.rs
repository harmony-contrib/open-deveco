use crate::i18n::{self, LanguageOption};
use crate::services::app_services;
use open_deveco_core::model::InterfacePreferences;

use super::*;

pub fn ui_language() -> LanguageOption {
    if nsh_core::element::try_os().is_none() {
        return LanguageOption::ZhCn;
    }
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
    sync_settings();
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
        let label = match level {
            LogRecordLevel::Error => "welcome.log_error",
            LogRecordLevel::Warning => "welcome.log_warning",
            LogRecordLevel::Info => "welcome.log_info",
        };
        push_log(
            s,
            format!(
                "[log] {}: {}",
                s.status_message.resolve(),
                nsh_core::t!(label)
            ),
        );
    });
    sync_settings();
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsPage {
    Tools,
    Mcp,
    Exposed,
    Assistant,
    ArkUiX,
    Appearance,
    Keymap,
    Plugins,
    PluginConfig,
    Toolchains,
    Sdk,
    Logging,
    System,
    Updates,
    Editor,
    EditorGeneral,
    AutoImport,
    Folding,
    SmartKeys,
    EditorTabs,
    ColorScheme,
    LiveTemplates,
    FileTemplates,
    Todo,
    Debugger,
    Ohpm,
    ExternalTools,
    GraphicsProfiler,
    Hvigor,
    AutoSync,
    Font,
    CodeStyle,
    Inspections,
    Languages,
    Git,
    Terminal,
    ActionsOnSave,
    Network,
    Build,
    FileTypes,
    FileEncodings,
    InlayHints,
    HotReload,
    Clangd,
    MemorySettings,
}

/// One entry in the settings window back/forward history, including the
/// dynamic plugin settings target (plugin ID and optional Configurable section).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SettingsLocation {
    page: SettingsPage,
    plugin: Option<String>,
    section: Option<String>,
}

impl SettingsLocation {
    pub(super) fn page(page: SettingsPage) -> Self {
        Self {
            page,
            plugin: None,
            section: None,
        }
    }
}

pub fn settings_page() -> SettingsPage {
    state().with(|s| s.settings_page)
}

pub fn plugin_settings_target() -> (Option<String>, Option<String>) {
    state().with(|s| {
        (
            s.plugin_settings_plugin.clone(),
            s.plugin_settings_section.clone(),
        )
    })
}

fn current_location(s: &IdeState) -> SettingsLocation {
    SettingsLocation {
        page: s.settings_page,
        plugin: s.plugin_settings_plugin.clone(),
        section: s.plugin_settings_section.clone(),
    }
}

fn apply_location(s: &mut IdeState, location: SettingsLocation) {
    s.settings_page = location.page;
    s.plugin_settings_plugin = location.plugin;
    s.plugin_settings_section = location.section;
}

pub fn select_settings_page(page: SettingsPage) {
    select_location(SettingsLocation::page(page));
}

/// Select a plugin's dedicated Configurable page. `section` narrows the page
/// to one registered section node in the Settings tree.
pub fn select_plugin_settings(plugin: impl Into<String>, section: Option<String>) {
    select_location(SettingsLocation {
        page: SettingsPage::PluginConfig,
        plugin: Some(plugin.into()),
        section,
    });
}

fn select_location(location: SettingsLocation) {
    let was_closed = !show_settings_modal();
    if was_closed {
        quality_settings::begin();
        pending().set(Pending::default());
    }
    let page = location.page;
    state().update(|s| {
        let next = location.clone();
        if was_closed {
            s.toolchain_draft = s.toolchain.clone();
            s.pref_draft = s.preferences.clone();
            s.preference_error = None;
            s.settings_history = vec![location];
            s.settings_history_pos = 0;
        } else if current_location(s) != location {
            if s.settings_history_pos + 1 < s.settings_history.len() {
                s.settings_history.truncate(s.settings_history_pos + 1);
            }
            s.settings_history.push(location);
            s.settings_history_pos = s.settings_history.len() - 1;
        }
        apply_location(s, next);
        s.show_settings_modal = true;
    });
    if page == SettingsPage::Sdk {
        super::sdk::load_sdk_config(was_closed);
        super::sdk::refresh_sdk_installed();
    }
}

pub fn settings_can_back() -> bool {
    state().with(|s| s.settings_history_pos > 0)
}

pub fn settings_can_forward() -> bool {
    state().with(|s| s.settings_history_pos + 1 < s.settings_history.len())
}

pub fn settings_back() {
    let target = state().with_untracked(|s| {
        if s.settings_history_pos > 0 {
            Some(s.settings_history_pos - 1)
        } else {
            None
        }
    });
    if let Some(pos) = target {
        let location = state().with_untracked(|s| s.settings_history[pos].clone());
        state().update(|s| {
            s.settings_history_pos = pos;
            apply_location(s, location.clone());
        });
        if location.page == SettingsPage::Sdk {
            super::sdk::load_sdk_config(false);
        }
    }
}

pub fn settings_forward() {
    let target = state().with_untracked(|s| {
        if s.settings_history_pos + 1 < s.settings_history.len() {
            Some(s.settings_history_pos + 1)
        } else {
            None
        }
    });
    if let Some(pos) = target {
        let location = state().with_untracked(|s| s.settings_history[pos].clone());
        state().update(|s| {
            s.settings_history_pos = pos;
            apply_location(s, location.clone());
        });
        if location.page == SettingsPage::Sdk {
            super::sdk::load_sdk_config(false);
        }
    }
}

fn maintenance_modified(
    page: SettingsPage,
    draft: &open_deveco_core::MaintenanceSettings,
    saved: &open_deveco_core::MaintenanceSettings,
    memory_supported: bool,
) -> bool {
    match page {
        SettingsPage::System => {
            memory_supported
                && (draft.show_memory != saved.show_memory
                    || draft.memory_warning_mb != saved.memory_warning_mb)
        }
        SettingsPage::Updates => {
            draft.channel != saved.channel
                || draft.automatic != saved.automatic
                || draft.ignored_version != saved.ignored_version
        }
        _ => false,
    }
}

/// A host without memory sampling must not erase or rewrite memory-specific
/// preferences owned by another host sharing the same profile.
fn preserve_unavailable_memory_settings(
    prefs: &mut IdePreferences,
    saved: &IdePreferences,
    memory_supported: bool,
) {
    if !memory_supported {
        prefs.maintenance.show_memory = saved.maintenance.show_memory;
        prefs.maintenance.memory_warning_mb = saved.maintenance.memory_warning_mb;
    }
}

pub fn settings_page_modified(page: SettingsPage) -> bool {
    use SettingsPage::*;
    if matches!(page, Editor | Inspections | Terminal) && quality_settings::changed(page) {
        return true;
    }
    let build_modified = || {
        state().with(|s| {
            s.toolchain_draft.build_backend != s.toolchain.build_backend
                || s.toolchain_draft.build_jobs != s.toolchain.build_jobs
                || s.toolchain_draft.disable_hvigor_daemon != s.toolchain.disable_hvigor_daemon
                || s.toolchain_draft.disable_build_cache != s.toolchain.disable_build_cache
        })
    };
    match page {
        Appearance => {
            pending().with(|p| p.theme.is_some() || p.appearance.is_some() || p.language.is_some())
                || state().with(|s| s.pref_draft.interface != s.preferences.interface)
        }
        Logging => pending().with(|p| p.log.is_some()),
        Keymap => pending().with(|p| p.keys.is_some()),
        Mcp | Exposed => mcp::changed(),
        System | Updates => {
            let memory_supported = crate::maintenance::memory_monitoring_supported();
            state().with(|s| {
                maintenance_modified(
                    page,
                    &s.pref_draft.maintenance,
                    &s.preferences.maintenance,
                    memory_supported,
                )
            })
        }
        Editor => state().with(|s| {
            s.pref_draft.spell_enabled != s.preferences.spell_enabled
                || s.pref_draft.tab_width != s.preferences.tab_width
                || s.pref_draft.spaces != s.preferences.spaces
                || s.pref_draft.wrap != s.preferences.wrap
                || s.pref_draft.breadcrumbs != s.preferences.breadcrumbs
                || s.pref_draft.breadcrumb_members != s.preferences.breadcrumb_members
                || s.pref_draft.format_on_save != s.preferences.format_on_save
                || s.pref_draft.inlay_hints != s.preferences.inlay_hints
                || s.pref_draft.inline_debug_values != s.preferences.inline_debug_values
        }),
        Font => state().with(|s| {
            s.pref_draft.editor_font != s.preferences.editor_font
                || s.pref_draft.font_size != s.preferences.font_size
                || s.pref_draft.line_height_percent != s.preferences.line_height_percent
                || s.pref_draft.ligatures != s.preferences.ligatures
        }),
        EditorGeneral => state().with(|s| {
            s.pref_draft.editor_options.general != s.preferences.editor_options.general
                || s.pref_draft.editor_options.sticky_lines
                    != s.preferences.editor_options.sticky_lines
        }),
        AutoImport => state().with(|s| {
            s.pref_draft.editor_options.auto_import != s.preferences.editor_options.auto_import
        }),
        Folding => state()
            .with(|s| s.pref_draft.editor_options.folding != s.preferences.editor_options.folding),
        SmartKeys => state().with(|s| {
            s.pref_draft.editor_options.smart_keys != s.preferences.editor_options.smart_keys
        }),
        EditorTabs => state().with(|s| {
            s.pref_draft.editor_options.editor_tabs != s.preferences.editor_options.editor_tabs
        }),
        ColorScheme => {
            state()
                .with(|s| s.pref_draft.customization.colors != s.preferences.customization.colors)
                || draft_appearance().editor != crate::theme::saved().editor
        }
        LiveTemplates => state().with(|s| {
            s.pref_draft.customization.live_templates != s.preferences.customization.live_templates
        }),
        FileTemplates => state().with(|s| {
            s.pref_draft.customization.file_templates != s.preferences.customization.file_templates
        }),
        Todo => {
            state().with(|s| s.pref_draft.customization.todo != s.preferences.customization.todo)
        }
        Debugger => state().with(|s| {
            s.pref_draft.developer_tools.debugger != s.preferences.developer_tools.debugger
        }),
        Ohpm => {
            pending().with(|p| p.ohpm_registry.is_some())
                || state().with(|s| {
                    s.pref_draft.developer_tools.ohpm != s.preferences.developer_tools.ohpm
                        || s.toolchain_draft.ohpm_path != s.toolchain.ohpm_path
                })
        }
        ExternalTools => state().with(|s| {
            s.pref_draft.developer_tools.external_tools
                != s.preferences.developer_tools.external_tools
        }),
        GraphicsProfiler => state().with(|s| {
            s.pref_draft.developer_tools.graphics_profiler
                != s.preferences.developer_tools.graphics_profiler
        }),
        Hvigor => state().with(|s| {
            s.pref_draft.developer_tools.hvigor != s.preferences.developer_tools.hvigor
                || s.toolchain_draft.hvigorw_path != s.toolchain.hvigorw_path
                || s.toolchain_draft.disable_hvigor_daemon != s.toolchain.disable_hvigor_daemon
        }),
        AutoSync => state().with(|s| {
            s.pref_draft.developer_tools.auto_sync != s.preferences.developer_tools.auto_sync
                || s.pref_draft.developer_tools.cmake_sync
                    != s.preferences.developer_tools.cmake_sync
        }),
        CodeStyle => state().with(|s| {
            s.pref_draft.editor_options.code_style != s.preferences.editor_options.code_style
                || s.pref_draft.editor_options.editorconfig
                    != s.preferences.editor_options.editorconfig
                || s.pref_draft.tab_width != s.preferences.tab_width
                || s.pref_draft.spaces != s.preferences.spaces
                || s.pref_draft.wrap != s.preferences.wrap
        }),
        FileTypes => state().with(|s| {
            s.pref_draft.editor_options.file_types != s.preferences.editor_options.file_types
        }),
        FileEncodings => state().with(|s| {
            s.pref_draft.editor_options.file_encodings
                != s.preferences.editor_options.file_encodings
        }),
        InlayHints => state().with(|s| {
            s.pref_draft.inlay_hints != s.preferences.inlay_hints
                || s.pref_draft.editor_options.inlay_hint_languages
                    != s.preferences.editor_options.inlay_hint_languages
        }),
        HotReload => state().with(|s| {
            s.pref_draft.developer_tools.debugger.hot_swap
                != s.preferences.developer_tools.debugger.hot_swap
        }),
        Clangd => state().with(|s| {
            s.pref_draft.developer_tools.clangd_index != s.preferences.developer_tools.clangd_index
                || s.toolchain_draft.clangd != s.toolchain.clangd
        }),
        MemorySettings => state()
            .with(|s| s.pref_draft.developer_tools.memory != s.preferences.developer_tools.memory),
        ActionsOnSave => state().with(|s| s.pref_draft.save_actions != s.preferences.save_actions),
        Git => state().with(|s| {
            s.pref_draft.git != s.preferences.git || s.pref_draft.pull != s.preferences.pull
        }),
        Terminal => state().with(|s| {
            s.pref_draft.terminal_shell != s.preferences.terminal_shell
                || s.pref_draft.terminal_env != s.preferences.terminal_env
        }),
        Network => state().with(|s| s.pref_draft.http_proxy != s.preferences.http_proxy),
        Build => agc_changed() || build_modified(),
        ArkUiX => state().with(|s| s.toolchain_draft.arkui_x != s.toolchain.arkui_x),
        Toolchains => {
            build_modified()
                || state().with(|s| {
                    s.toolchain_draft.sdk_path != s.toolchain.sdk_path
                        || s.toolchain_draft.arkdown_path != s.toolchain.arkdown_path
                        || s.toolchain_draft.hdc_path != s.toolchain.hdc_path
                        || s.toolchain_draft.node_path != s.toolchain.node_path
                        || s.toolchain_draft.java_home != s.toolchain.java_home
                        || s.toolchain_draft.ohpm_path != s.toolchain.ohpm_path
                        || s.toolchain_draft.hvigorw_path != s.toolchain.hvigorw_path
                })
        }
        Languages => state().with(|s| {
            s.toolchain_draft.cangjie_home != s.toolchain.cangjie_home
                || s.toolchain_draft.cargo_home != s.toolchain.cargo_home
                || s.toolchain_draft.ndk_path != s.toolchain.ndk_path
                || s.toolchain_draft.cmake != s.toolchain.cmake
                || s.toolchain_draft.clangd != s.toolchain.clangd
        }),
        Sdk => {
            super::sdk::sdk_config_changed()
                || state().with(|s| s.pref_draft.http_proxy != s.preferences.http_proxy)
        }
        Tools | Plugins | PluginConfig | Assistant | Inspections => false,
    }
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

#[derive(Default, Clone)]
struct Pending {
    ohpm_registry: Option<String>,
    retry_agc: bool,
    theme: Option<Option<String>>,
    appearance: Option<open_deveco_core::ThemeSettings>,
    language: Option<LanguageOption>,
    log: Option<LogRecordLevel>,
    keys: Option<open_deveco_core::KeymapSettings>,
}
fn pending() -> Signal<Pending> {
    crate::projects::local::<Pending>()
}

pub(crate) fn draft_ohpm_registry() -> String {
    pending()
        .with(|p| p.ohpm_registry.clone())
        .unwrap_or_else(|| state().with(|s| super::ohpm::registry(s).unwrap_or_default()))
}

pub(crate) fn set_draft_ohpm_registry(url: String) {
    let saved = state().with_untracked(|s| super::ohpm::registry(s).unwrap_or_default());
    pending().update(|p| p.ohpm_registry = (url != saved).then_some(url));
}

pub(crate) fn agc_changed() -> bool {
    pending().with(|p| p.retry_agc)
        || state().with(|s| s.pref_draft.agc_cli != s.preferences.agc_cli)
}

pub(crate) fn set_draft_agc(path: String, browsed: bool) {
    // The saved tool may have been unavailable at startup and reinstalled
    // since. Only a fresh picker confirmation should retry that same path.
    let retry = browsed
        && !path.is_empty()
        && state().with_untracked(|s| path == s.preferences.agc_cli)
        && app_services()
            .build
            .agc_adapter()
            .is_some_and(|adapter| adapter.active_path().is_none());
    pending().update(|p| p.retry_agc = retry);
    edit_pref(|p| p.agc_cli = path);
}

pub(crate) fn draft_theme() -> Option<String> {
    pending()
        .with(|p| p.theme.clone())
        .unwrap_or_else(|| crate::plugins::catalog().active_theme.clone())
}
pub(crate) fn draft_appearance() -> open_deveco_core::ThemeSettings {
    pending()
        .with(|p| p.appearance.clone())
        .unwrap_or_else(crate::theme::saved)
}
pub(crate) fn choose_appearance(value: open_deveco_core::ThemeSettings, id: Option<String>) {
    let saved = crate::theme::saved();
    pending().update(|p| p.appearance = (value != saved).then_some(value));
    let current = crate::plugins::catalog().active_theme.clone();
    pending().update(|p| p.theme = (id != current).then_some(id.clone()));
    if show_settings_modal() {
        crate::theme::preview(draft_appearance(), id)
    }
}
pub(crate) fn choose_theme(value: Option<String>) {
    let mut prefs = draft_appearance();
    if value.is_some() {
        prefs = crate::theme::select_external(prefs, None);
    } else {
        prefs.custom = None;
    }
    choose_appearance(prefs, value);
}
pub(crate) fn draft_language() -> LanguageOption {
    pending().with(|p| p.language).unwrap_or_else(ui_language)
}
pub(crate) fn draft_log() -> LogRecordLevel {
    pending().with(|p| p.log).unwrap_or_else(log_level)
}
pub(crate) fn choose_language(value: LanguageOption) {
    if show_settings_modal() {
        pending().update(|p| p.language = (value != ui_language()).then_some(value));
    } else {
        set_ui_language(value);
    }
}
pub(crate) fn choose_log(value: LogRecordLevel) {
    if show_settings_modal() {
        pending().update(|p| p.log = (value != log_level()).then_some(value));
    } else {
        set_log_level(value);
    }
}
pub(crate) fn draft_keymap() -> open_deveco_core::KeymapSettings {
    pending()
        .with(|p| p.keys.clone())
        .unwrap_or_else(crate::workbench::settings)
}
pub(crate) fn choose_keymap(value: open_deveco_core::KeymapSettings) {
    pending().update(|p| p.keys = (value != crate::workbench::settings()).then_some(value));
}

pub(crate) fn external_tools() -> Vec<open_deveco_core::model::developer_tools::ExternalTool> {
    state().with(|s| {
        s.preferences
            .developer_tools
            .external_tools
            .iter()
            .filter(|tool| tool.workspace == s.project.root)
            .cloned()
            .collect()
    })
}

pub(crate) fn preferences() -> IdePreferences {
    state().with(|s| s.preferences.clone())
}
pub(crate) fn editor_pref<T>(get: impl FnOnce(&IdePreferences) -> T) -> T {
    state().with(|s| get(&s.preferences))
}
pub(crate) fn draft_pref<T>(get: impl FnOnce(&IdePreferences) -> T) -> T {
    state().with(|s| get(&s.pref_draft))
}
pub(crate) fn edit_pref(f: impl FnOnce(&mut IdePreferences)) {
    state().update(|s| {
        f(&mut s.pref_draft);
        s.preference_error = None;
    })
}
pub(crate) fn preference_error() -> Option<SharedString> {
    state().with(|s| s.preference_error.clone())
}
pub(crate) fn settings_changed() -> bool {
    [
        SettingsPage::Editor,
        SettingsPage::Inspections,
        SettingsPage::Terminal,
    ]
    .into_iter()
    .any(quality_settings::changed)
        || mcp::changed()
        || super::sdk::sdk_config_changed()
        || pending().with(|p| {
            p.retry_agc
                || p.ohpm_registry.is_some()
                || p.theme.is_some()
                || p.appearance.is_some()
                || p.language.is_some()
                || p.log.is_some()
                || p.keys.is_some()
        })
        || state().with(|s| s.pref_draft != s.preferences || s.toolchain_draft != s.toolchain)
}

pub fn toolchain_changed() -> bool {
    state().with(|s| s.toolchain_draft != s.toolchain)
}

pub fn close_settings_modal() {
    let sdk_changed = super::sdk::sdk_location_changed();
    quality_settings::cancel();
    crate::theme::restore();
    pending().set(Pending::default());
    super::sdk::revert_sdk_config();
    state().update(|s| {
        mcp::discard(s);
        s.show_settings_modal = false;
        s.preference_error = None;
        s.pref_draft = s.preferences.clone();
        s.toolchain_draft = s.toolchain.clone();
    });
    if sdk_changed {
        super::sdk::refresh_sdk_installed();
    }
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

pub fn draft_sdk_path() -> String {
    state().with(|s| s.toolchain_draft.sdk_path.clone().unwrap_or_default())
}
pub fn set_draft_sdk_path(v: String) {
    super::sdk::edit_location(v);
}

pub fn draft_arkdown_path() -> String {
    state().with(|s| s.toolchain_draft.arkdown_path.clone().unwrap_or_default())
}
pub fn set_draft_arkdown_path(v: String) {
    state().update(|s| s.toolchain_draft.arkdown_path = (!v.trim().is_empty()).then_some(v));
}

pub fn draft_cargo_home() -> String {
    state().with(|s| s.toolchain_draft.cargo_home.clone().unwrap_or_default())
}
pub fn set_draft_cargo_home(v: String) {
    state().update(|s| s.toolchain_draft.cargo_home = (!v.trim().is_empty()).then_some(v));
}
pub fn draft_cangjie_home() -> String {
    state().with(|s| s.toolchain_draft.cangjie_home.clone().unwrap_or_default())
}
pub fn set_draft_cangjie_home(v: String) {
    state().update(|s| s.toolchain_draft.cangjie_home = (!v.trim().is_empty()).then_some(v));
}
pub fn draft_cmake() -> String {
    state().with(|s| s.toolchain_draft.cmake.clone().unwrap_or_default())
}
pub fn set_draft_cmake(v: String) {
    state().update(|s| s.toolchain_draft.cmake = (!v.trim().is_empty()).then_some(v));
}
pub fn draft_clangd() -> String {
    state().with(|s| s.toolchain_draft.clangd.clone().unwrap_or_default())
}
pub fn set_draft_clangd(v: String) {
    state().update(|s| s.toolchain_draft.clangd = (!v.trim().is_empty()).then_some(v));
}
pub fn draft_ndk_path() -> String {
    state().with(|s| s.toolchain_draft.ndk_path.clone().unwrap_or_default())
}
pub fn set_draft_ndk_path(v: String) {
    state().update(|s| s.toolchain_draft.ndk_path = (!v.trim().is_empty()).then_some(v));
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

pub(crate) fn hvigor_daemon_enabled() -> bool {
    state().with(|s| !s.toolchain_draft.disable_hvigor_daemon)
}
pub(crate) fn set_hvigor_daemon_enabled(value: bool) {
    state().update(|s| s.toolchain_draft.disable_hvigor_daemon = !value);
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
                ndk_path: s.toolchain_draft.ndk_path.clone(),
                arkui_x: s.toolchain_draft.arkui_x.clone(),
                cargo_home: s.toolchain_draft.cargo_home.clone(),
                cangjie_home: s.toolchain_draft.cangjie_home.clone(),
                cmake: s.toolchain_draft.cmake.clone(),
                clangd: s.toolchain_draft.clangd.clone(),
                build_backend: s.toolchain_draft.build_backend,
                build_jobs: s.toolchain_draft.build_jobs,
                disable_hvigor_daemon: s.toolchain_draft.disable_hvigor_daemon,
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
    quality_settings::stage_terminal();
    let services = app_services();
    let draft = services
        .project
        .normalize_toolchain_settings(state().with(|s| s.toolchain_draft.clone()));
    let mut prefs = draft_pref(Clone::clone);
    let previous = preferences();
    let memory_supported = crate::maintenance::memory_monitoring_supported();
    preserve_unavailable_memory_settings(&mut prefs, &previous, memory_supported);
    let update_agc = agc_changed();
    let changes = pending().get_untracked();
    let tools_changed = toolchain_changed();
    let cross_changed = state().with_untracked(|s| s.toolchain.arkui_x != draft.arkui_x);
    let sdk_changed = super::sdk::sdk_location_changed();
    let sdk_cfg_changed =
        super::sdk::sdk_config_changed() || sdk_changed || prefs.http_proxy != previous.http_proxy;
    let persist = || -> open_deveco_core::CoreResult<()> {
        // Finish validating every draft before making changes to any page.
        crate::windows::settings::validate(&prefs)
            .map_err(open_deveco_core::CoreError::InvalidInput)?;
        let listener = mcp::prepare()?;
        quality_settings::validate().map_err(open_deveco_core::CoreError::InvalidInput)?;
        if sdk_cfg_changed {
            super::sdk::prepare_sdk_config()?;
        }
        if tools_changed {
            services.project.save_toolchain_settings(&draft)?;
        }
        if sdk_cfg_changed {
            super::sdk::commit_sdk_config()?;
        }
        if let Some(keys) = &changes.keys {
            services.project.save_keymap(keys)?;
        }
        if let Some(lang) = changes.language {
            services.project.save_ui_locale(Some(lang.tag()))?;
        }
        if let Some(level) = changes.log {
            services.project.save_log_level(level)?;
        }
        if changes.appearance.is_some() || changes.theme.is_some() {
            crate::theme::persist(changes.appearance.clone(), draft_theme())?;
        } else {
            crate::theme::restore();
        }
        quality_settings::persist_preferences(|| {
            mcp::apply(listener)?;
            if prefs != previous {
                services.project.save_preferences(&prefs)?;
            }
            Ok(())
        })?;
        if let Some(host) = changes.ohpm_registry.as_deref().map(str::trim) {
            services
                .project
                .save_ohpm_custom_host((!host.is_empty()).then_some(host))?;
        }
        Ok(())
    };
    let result = if update_agc {
        super::cloud::configure_adapter(&prefs.agc_cli, persist)
    } else {
        persist()
    };
    match result {
        Ok(()) => {
            if let Some(keys) = changes.keys {
                crate::workbench::apply_keymap(keys);
            }
            if let Some(lang) = changes.language {
                i18n::apply_locale(lang);
            }
            if let Some(level) = changes.log {
                services.log.set_level(level);
            }
            pending().set(Pending::default());
            if update_agc {
                crate::projects::other_windows(|| pending().update(|p| p.retry_agc = false));
            }
            services.device.configure_toolchain(&draft);
            let root = state().with(|s| s.project.root.clone());
            services.lsp.configure_workspace(&root, &draft);
            crate::store::notices::sync_preferences(&prefs.notifications);
            state().update(|s| {
                if let Some(url) = &changes.ohpm_registry {
                    s.ohpm_custom_host = url.trim().to_owned();
                    s.ohpm_use_custom_host = !s.ohpm_custom_host.is_empty();
                    s.ohpm_confirmation = None;
                }
                s.preferences = prefs;
                if !memory_supported {
                    s.pref_draft.maintenance.show_memory = s.preferences.maintenance.show_memory;
                    s.pref_draft.maintenance.memory_warning_mb =
                        s.preferences.maintenance.memory_warning_mb;
                }
                s.preference_error = None;
                if let Some(lang) = changes.language {
                    s.ui_language = lang;
                }
                if let Some(level) = changes.log {
                    s.log_level = level;
                }
                s.toolchain_draft = draft.clone();
                s.toolchain = draft;
                s.show_settings_modal = !close;
                s.status_message = StatusText::Key("status.saved_toolchain");
                push_log(s, format!("[settings] {}", s.status_message.resolve()));
            });
            if let Some(url) = changes.ohpm_registry {
                crate::projects::other_windows(|| {
                    state().update(|s| {
                        s.ohpm_custom_host = url.trim().to_owned();
                        s.ohpm_use_custom_host = !s.ohpm_custom_host.is_empty();
                        s.ohpm_confirmation = None;
                    });
                });
            }
            crate::store::apply_editor_tabs();
            quality_settings::refresh();
            sync_settings();
            if cross_changed {
                super::arkui_x::probe();
            }
            if sdk_changed {
                super::sdk::refresh_sdk_installed();
                super::migration::inputs_changed();
            }
            if tools_changed {
                super::tree_view::refresh_libraries();
                native::prepare(false);
                refresh_devices();
            }
        }
        Err(err) => {
            log::error!("Failed to save toolchain settings modal: {err}");
            state().update(|s| {
                s.preference_error = Some(err.to_string().into());
                s.status_message = StatusText::Custom(
                    format!("{}: {err}", nsh_core::t!("status.save_failed")).into(),
                );
                push_log(s, format!("[settings] {}", s.status_message.resolve()));
            });
        }
    }
}

pub(crate) fn sync_settings() {
    sync_windows(false);
}

// SDK Manager may have installed new content under an unchanged root.
pub(super) fn sync_sdk() {
    super::tree_view::refresh_libraries();
    super::migration::inputs_changed();
    sync_windows(true);
}

// A pending font edit in one project must not undo a zoom command in another.
fn sync_interface(
    draft: &mut InterfacePreferences,
    saved: &InterfacePreferences,
    incoming: &InterfacePreferences,
) {
    if draft.zoom_percent == saved.zoom_percent {
        draft.zoom_percent = incoming.zoom_percent;
    }
    if draft.font_family == saved.font_family {
        draft.font_family.clone_from(&incoming.font_family);
    }
    if draft.font_size == saved.font_size {
        draft.font_size = incoming.font_size;
    }
    if draft.red_green == saved.red_green {
        draft.red_green = incoming.red_green;
    }
}

fn sync_maintenance(
    draft: &mut open_deveco_core::MaintenanceSettings,
    saved: &open_deveco_core::MaintenanceSettings,
    incoming: &open_deveco_core::MaintenanceSettings,
) {
    fn sync<T: PartialEq + Clone>(draft: &mut T, saved: &T, incoming: &T) {
        if draft == saved {
            draft.clone_from(incoming);
        }
    }
    sync(&mut draft.automatic, &saved.automatic, &incoming.automatic);
    sync(&mut draft.channel, &saved.channel, &incoming.channel);
    sync(
        &mut draft.ignored_version,
        &saved.ignored_version,
        &incoming.ignored_version,
    );
    sync(
        &mut draft.show_memory,
        &saved.show_memory,
        &incoming.show_memory,
    );
    sync(
        &mut draft.memory_warning_mb,
        &saved.memory_warning_mb,
        &incoming.memory_warning_mb,
    );
    sync(
        &mut draft.show_tips_on_startup,
        &saved.show_tips_on_startup,
        &incoming.show_tips_on_startup,
    );
    sync(
        &mut draft.tip_feedback,
        &saved.tip_feedback,
        &incoming.tip_feedback,
    );
    sync(
        &mut draft.satisfaction_survey_url,
        &saved.satisfaction_survey_url,
        &incoming.satisfaction_survey_url,
    );
}

// Merge each settings page independently. A grant edited in another project
// must not be erased by applying a still-open settings window.
fn sync_pages(draft: &mut IdePreferences, saved: &IdePreferences, incoming: &IdePreferences) {
    fn sync<T: PartialEq + Clone>(draft: &mut T, saved: &T, incoming: &T) {
        if draft == saved {
            draft.clone_from(incoming);
        }
    }
    macro_rules! page {
        ($group:ident, $($field:ident),+) => {
            $(sync(&mut draft.$group.$field, &saved.$group.$field, &incoming.$group.$field);)+
        };
    }
    page!(
        editor_options,
        general,
        auto_import,
        folding,
        smart_keys,
        editor_tabs,
        code_style,
        editorconfig,
        file_types,
        file_encodings,
        inlay_hint_languages
    );
    page!(customization, colors, live_templates, file_templates, todo);
    page!(developer_tools, debugger, ohpm, hvigor, graphics_profiler);
    sync_maintenance(
        &mut draft.maintenance,
        &saved.maintenance,
        &incoming.maintenance,
    );
    sync(
        &mut draft.dismissed_editor_banners,
        &saved.dismissed_editor_banners,
        &incoming.dismissed_editor_banners,
    );
    let old = &saved.developer_tools;
    let new = &incoming.developer_tools;
    let local = &mut draft.developer_tools;
    for root in old.cmake_sync.symmetric_difference(&new.cmake_sync) {
        if new.cmake_sync.contains(root) {
            local.cmake_sync.insert(root.clone());
        } else {
            local.cmake_sync.remove(root);
        }
    }
    for root in old.auto_sync.symmetric_difference(&new.auto_sync) {
        if new.auto_sync.contains(root) {
            local.auto_sync.insert(root.clone());
        } else {
            local.auto_sync.remove(root);
        }
    }
    let changed = local
        .external_tools
        .iter()
        .chain(&old.external_tools)
        .map(|t| t.workspace.clone())
        .filter(|root| {
            local
                .external_tools
                .iter()
                .filter(|t| t.workspace == *root)
                .ne(old.external_tools.iter().filter(|t| t.workspace == *root))
        })
        .collect::<std::collections::HashSet<_>>();
    local
        .external_tools
        .retain(|t| changed.contains(&t.workspace));
    local.external_tools.extend(
        new.external_tools
            .iter()
            .filter(|t| !changed.contains(&t.workspace))
            .cloned(),
    );
}

fn sync_windows(reload_sdk: bool) {
    let (lang, level, prefs, tools) = state().with_untracked(|s| {
        (
            s.ui_language,
            s.log_level,
            s.preferences.clone(),
            s.toolchain.clone(),
        )
    });
    crate::projects::other_windows(|| {
        let (changed, sdk_changed, spelling_changed) = state().with_untracked(|s| {
            (
                s.toolchain != tools,
                s.toolchain.sdk_path != tools.sdk_path,
                s.preferences.spell_enabled != prefs.spell_enabled,
            )
        });
        crate::store::notices::sync_preferences(&prefs.notifications);
        state().update(|s| {
            if s.pref_draft == s.preferences {
                s.pref_draft = prefs.clone();
            } else {
                sync_pages(&mut s.pref_draft, &s.preferences, &prefs);
                quality_settings::merge_profiles(&mut s.pref_draft, &s.preferences, &prefs);
                // A settings draft in another project can outlive a quick change on Welcome.
                sync_interface(
                    &mut s.pref_draft.interface,
                    &s.preferences.interface,
                    &prefs.interface,
                );
                if s.pref_draft.http_proxy == s.preferences.http_proxy {
                    s.pref_draft.http_proxy.clone_from(&prefs.http_proxy);
                }
                if s.pref_draft.spell_enabled == s.preferences.spell_enabled {
                    s.pref_draft.spell_enabled = prefs.spell_enabled;
                }
                if s.pref_draft.agc_cli == s.preferences.agc_cli {
                    s.pref_draft.agc_cli.clone_from(&prefs.agc_cli);
                }
                if s.pref_draft.application_agent == s.preferences.application_agent {
                    s.pref_draft
                        .application_agent
                        .clone_from(&prefs.application_agent);
                }
                if s.pref_draft.programming_agent == s.preferences.programming_agent {
                    s.pref_draft
                        .programming_agent
                        .clone_from(&prefs.programming_agent);
                }
                if s.pref_draft.editor_font == s.preferences.editor_font {
                    s.pref_draft.editor_font.clone_from(&prefs.editor_font);
                }
                if s.pref_draft.font_size == s.preferences.font_size {
                    s.pref_draft.font_size = prefs.font_size;
                }
            }
            if s.toolchain_draft == s.toolchain {
                s.toolchain_draft = tools.clone();
            }
            s.preferences = prefs.clone();
            s.ui_language = lang;
            s.log_level = level;
            s.toolchain = tools.clone();
        });
        if changed || reload_sdk {
            super::tree_view::refresh_libraries();
            let services = app_services();
            services.device.configure_toolchain(&tools);
            services
                .lsp
                .configure_workspace(&super::current_project_root(), &tools);
        }
        if sdk_changed || reload_sdk {
            super::migration::inputs_changed();
        }
        if spelling_changed {
            super::lsp::refresh_inspections();
        }
    })
}

pub(crate) fn quick_preference(change: impl Fn(&mut IdePreferences)) {
    let mut next = preferences();
    change(&mut next);
    let notice_prefs = next.notifications.clone();
    match app_services().project.save_preferences(&next) {
        Ok(()) => {
            state().update(|s| {
                s.preferences = next;
                change(&mut s.pref_draft);
            });
            super::notices::sync_preferences(&notice_prefs);
            sync_settings();
        }
        Err(e) => super::welcome_error(e.to_string()),
    }
}

fn right_pins() -> impl Iterator<Item = &'static str> {
    use RightPanelTab as R;
    [
        R::Notifications,
        R::Assistant,
        R::ApplicationAgent,
        R::Kits,
        R::DeviceFiles,
        R::Hvigor,
        R::AppAnalyzer,
        R::Previewer,
        R::GraphicsProfiler,
        R::Simulator,
    ]
    .into_iter()
    .map(R::i18n_key)
    .chain([BottomTab::ScreenMirroring.i18n_key()])
}

pub(super) fn default_stripe_pins() -> impl Iterator<Item = &'static str> {
    LeftToolTab::DEFAULT_PINNED
        .into_iter()
        .map(LeftToolTab::i18n_key)
        .chain(
            BottomTab::DEFAULT_PINNED
                .into_iter()
                .map(BottomTab::i18n_key),
        )
        .chain(right_pins())
}

pub fn stripe_tool_pinned(key: &str) -> bool {
    state().with(|s| {
        if let Some(pins) = &s.dock.saved.pins {
            return pins.contains(key);
        }
        // Old global preferences could only customize the left stripe.
        if let Some(pins) = &s.preferences.pinned_stripe_tools {
            return pins.contains(key) || right_pins().any(|k| k == key);
        }
        default_stripe_pins().any(|k| k == key)
    })
}

pub(super) fn inherited_pins(preferences: &IdePreferences) -> std::collections::BTreeSet<String> {
    if let Some(legacy) = &preferences.pinned_stripe_tools {
        legacy
            .iter()
            .cloned()
            .chain(right_pins().map(str::to_owned))
            .collect()
    } else {
        default_stripe_pins().map(str::to_owned).collect()
    }
}

pub fn toggle_stripe_pin(key: &str) {
    state().update(|s| {
        let removed = {
            let pins = s
                .dock
                .saved
                .pins
                .get_or_insert_with(|| inherited_pins(&s.preferences));
            if pins.remove(key) {
                true
            } else {
                pins.insert(key.to_owned());
                false
            }
        };
        if removed {
            s.dock.forget_recent(key);
        }
    });
}

pub fn reset_stripe_pins() {
    state().update(|s| {
        s.dock.saved.pins = Some(default_stripe_pins().map(str::to_owned).collect());
        s.dock.clear_temporary();
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maintenance_modified_tracks_each_page_fields() {
        use open_deveco_core::{MaintenanceSettings, UpdateChannel};
        let saved = MaintenanceSettings {
            automatic: false,
            channel: UpdateChannel::Stable,
            ignored_version: Some("2.0.0".into()),
            ..Default::default()
        };
        let mut draft = saved.clone();
        assert!(!maintenance_modified(
            SettingsPage::Updates,
            &draft,
            &saved,
            true
        ));
        assert!(!maintenance_modified(
            SettingsPage::System,
            &draft,
            &saved,
            true
        ));

        draft.ignored_version = None;
        assert!(maintenance_modified(
            SettingsPage::Updates,
            &draft,
            &saved,
            true
        ));
        assert!(!maintenance_modified(
            SettingsPage::System,
            &draft,
            &saved,
            true
        ));

        draft = saved.clone();
        draft.automatic = true;
        assert!(maintenance_modified(
            SettingsPage::Updates,
            &draft,
            &saved,
            true
        ));
        assert!(!maintenance_modified(
            SettingsPage::System,
            &draft,
            &saved,
            true
        ));

        draft = saved.clone();
        draft.channel = UpdateChannel::Preview;
        assert!(maintenance_modified(
            SettingsPage::Updates,
            &draft,
            &saved,
            true
        ));
        assert!(!maintenance_modified(
            SettingsPage::System,
            &draft,
            &saved,
            true
        ));

        draft = saved.clone();
        draft.show_memory = !saved.show_memory;
        assert!(maintenance_modified(
            SettingsPage::System,
            &draft,
            &saved,
            true
        ));
        assert!(!maintenance_modified(
            SettingsPage::System,
            &draft,
            &saved,
            false
        ));
        assert!(!maintenance_modified(
            SettingsPage::Updates,
            &draft,
            &saved,
            true
        ));

        draft = saved.clone();
        draft.memory_warning_mb = saved.memory_warning_mb.saturating_add(1);
        assert!(maintenance_modified(
            SettingsPage::System,
            &draft,
            &saved,
            true
        ));
        assert!(!maintenance_modified(
            SettingsPage::System,
            &draft,
            &saved,
            false
        ));
        assert!(!maintenance_modified(
            SettingsPage::Updates,
            &draft,
            &saved,
            true
        ));
    }

    #[test]
    fn unavailable_memory_sampling_preserves_saved_memory_settings() {
        let mut saved = IdePreferences::default();
        saved.maintenance.show_memory = true;
        saved.maintenance.memory_warning_mb = 512;
        let mut prefs = saved.clone();
        prefs.maintenance.show_memory = false;
        prefs.maintenance.memory_warning_mb = 0;
        prefs.maintenance.automatic = true;

        preserve_unavailable_memory_settings(&mut prefs, &saved, false);
        assert!(prefs.maintenance.show_memory);
        assert_eq!(prefs.maintenance.memory_warning_mb, 512);
        assert!(prefs.maintenance.automatic);

        let mut supported = saved.clone();
        supported.maintenance.show_memory = false;
        supported.maintenance.memory_warning_mb = 0;
        preserve_unavailable_memory_settings(&mut supported, &saved, true);
        assert!(!supported.maintenance.show_memory);
        assert_eq!(supported.maintenance.memory_warning_mb, 0);
    }

    #[test]
    fn syncing_pages_preserves_dirty_update_reminder_and_adopts_remote_fields() {
        let mut saved = IdePreferences::default();
        saved.maintenance.ignored_version = Some("2.0.0".into());
        let mut draft = saved.clone();
        draft.maintenance.ignored_version = None;
        let mut incoming = saved.clone();
        incoming.maintenance.ignored_version = Some("3.0.0".into());
        incoming.maintenance.automatic = true;
        incoming.maintenance.show_memory = true;
        incoming.maintenance.show_tips_on_startup = true;
        incoming.maintenance.tip_feedback.insert("tip".into(), true);

        sync_pages(&mut draft, &saved, &incoming);
        assert_eq!(draft.maintenance.ignored_version, None);
        assert!(draft.maintenance.automatic);
        assert!(draft.maintenance.show_memory);
        assert!(draft.maintenance.show_tips_on_startup);
        assert_eq!(draft.maintenance.tip_feedback.get("tip"), Some(&true));
    }

    #[test]
    fn simultaneous_project_tool_edits_preserve_local_drafts_and_remote_revocations() {
        use open_deveco_core::model::developer_tools::ExternalTool;
        let tool = |dir: &str| ExternalTool {
            workspace: PathBuf::from(dir),
            name: "Inspect".into(),
            ..Default::default()
        };
        let mut saved = IdePreferences::default();
        saved.developer_tools.external_tools = vec![tool("one"), tool("two")];
        let mut draft = saved.clone();
        draft.developer_tools.external_tools[0].name = "Test".into();
        draft.developer_tools.debugger.lldb_port = Some(2222);
        let mut other = saved.clone();
        other.developer_tools.external_tools = vec![tool("one"), tool("three")];
        other.developer_tools.hvigor.offline = true;
        sync_pages(&mut draft, &saved, &other);
        assert_eq!(draft.developer_tools.external_tools.len(), 2);
        assert_eq!(draft.developer_tools.external_tools[0].name, "Test");
        assert_eq!(draft.developer_tools.external_tools[1], tool("three"));
        assert_eq!(draft.developer_tools.debugger.lldb_port, Some(2222));
        assert!(draft.developer_tools.hvigor.offline);
    }

    #[component]
    fn UpdateReminderDraftChecks() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        quick_preference(|p| p.maintenance.ignored_version = Some("2.0.0".into()));
        open_preferences();
        assert!(!settings_page_modified(SettingsPage::Updates));
        assert!(!settings_page_modified(SettingsPage::System));
        assert!(!settings_changed());

        edit_pref(|p| p.maintenance.ignored_version = None);
        assert!(settings_page_modified(SettingsPage::Updates));
        assert!(!settings_page_modified(SettingsPage::System));
        assert!(settings_changed());

        close_settings_modal();
        assert_eq!(
            preferences().maintenance.ignored_version.as_deref(),
            Some("2.0.0")
        );
        assert!(!settings_page_modified(SettingsPage::Updates));
        assert!(!settings_changed());

        select_settings_page(SettingsPage::Updates);
        edit_pref(|p| p.maintenance.ignored_version = None);
        apply_toolchain_draft();
        assert!(preferences().maintenance.ignored_version.is_none());
        assert!(!settings_page_modified(SettingsPage::Updates));
        assert!(!settings_changed());
        text("Update reminder draft state")
    }

    #[test]
    fn update_reminder_restore_cancel_and_apply_keep_dirty_state_consistent() -> Result<(), String>
    {
        let mut app = nsh_testing::Headless::start(nsh_engine::EngineConfig::new(
            nsh_testing::windowed_root::<UpdateReminderDraftChecks>(),
        ))
        .unwrap();
        app.wait_for("Update reminder draft state")
    }

    #[component]
    fn DraftChecks() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        open_preferences();
        let old = preferences().interface;
        let original_tools = current_toolchain();
        edit_pref(|p| p.interface.red_green = !old.red_green);
        set_build_jobs(if original_tools.build_jobs.map(|v| v.get()) == Some(2) {
            3
        } else {
            2
        });
        assert!(settings_page_modified(SettingsPage::Appearance));
        assert!(settings_page_modified(SettingsPage::Toolchains));
        assert!(settings_page_modified(SettingsPage::Build));
        assert!(!settings_page_modified(SettingsPage::Font));
        let old_tools = preferences().developer_tools;
        edit_pref(|p| p.developer_tools.debugger.lldb_port = Some(0));
        apply_toolchain_draft();
        assert!(preference_error().is_some());
        assert!(settings_page_modified(SettingsPage::Debugger));
        assert_eq!(preferences().developer_tools, old_tools);
        edit_pref(|p| p.developer_tools.debugger.lldb_port = Some(1234));
        set_draft_ohpm_registry("https://:0".into());
        apply_toolchain_draft();
        assert!(preference_error().is_some());
        assert!(settings_page_modified(SettingsPage::Ohpm));
        assert_eq!(preferences().developer_tools, old_tools);
        set_draft_ohpm_registry("https://registry.example.org".into());
        mcp::edit(|s| s.enabled = true);
        mcp::set_port("65536");
        apply_toolchain_draft();
        assert!(preference_error().is_some());
        assert!(show_settings_modal());
        assert_eq!(preferences().interface, old);
        assert_eq!(current_toolchain(), original_tools);
        assert!(settings_changed());
        assert_eq!(mcp::port(), "65536");
        close_settings_modal();
        assert!(!settings_changed());
        text("Drafts discarded")
    }

    #[test]
    fn invalid_mcp_configuration_keeps_the_other_pages_in_the_draft() -> Result<(), String> {
        let mut app = nsh_testing::Headless::start(nsh_engine::EngineConfig::new(
            nsh_testing::windowed_root::<DraftChecks>(),
        ))
        .unwrap();
        app.wait_for("Drafts discarded")
    }

    #[test]
    fn syncing_zoom_respects_unapplied_font_edits() {
        let saved = InterfacePreferences::default();
        let mut draft = InterfacePreferences {
            font_size: 18,
            ..saved.clone()
        };
        let incoming = InterfacePreferences {
            zoom_percent: 125,
            font_size: 16,
            font_family: "Arial".into(),
            red_green: true,
        };
        sync_interface(&mut draft, &saved, &incoming);
        assert_eq!(
            draft,
            InterfacePreferences {
                font_size: 18,
                ..incoming
            }
        );
    }
}
