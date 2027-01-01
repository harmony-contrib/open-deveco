//! 全局设置窗口，按分类切换，SDK 草稿只在保存时提交。
mod advanced;
mod arkui_x;
mod customization;
mod developer_tools;
mod editor_options;
mod escape;
pub(crate) use escape::register_local_search;

pub(crate) fn validate(prefs: &open_deveco_core::IdePreferences) -> Result<(), String> {
    editor_options::validate(&prefs.editor_options)?;
    advanced::validate(prefs)?;
    customization::validate(&prefs.customization)?;
    developer_tools::validate(&prefs.developer_tools)
}

pub(crate) fn sanitize(prefs: &mut open_deveco_core::IdePreferences) {
    advanced::sanitize(prefs);
}
pub(crate) mod mcp;
mod navigation;
pub(crate) use navigation::{SettingsSearchEntry, SettingsSearchTarget, search_entries};
mod options;
mod sdk;
use crate::services::app_services;
use open_deveco_core::path::{PathKind as PathPickerKind, PathValidation};
use sdk::sdk_manager;

use nsh_base::{h_resizable, resizable_panel, theme};
use nsh_core::LineHeight;
use nsh_core::desktop::WindowKind;
use nsh_core::file_dialog::OpenDialog;
use nsh_core::prelude::*;

use crate::controls::{
    hint_tooltip, icon_button, language_choices, log_choices, lucide_icon, primary_button,
    primary_icon_button, secondary_button, secondary_icon_button, section_header, text_field,
    version_badge,
};
use crate::i18n::{tr, tr_string};
use crate::icons::Lucide;
use crate::store::{self, SettingsPage};

use super::{tool_window, window_title_bar};

fn validate_path(kind: PathPickerKind, raw: &str) -> PathValidation {
    app_services().project.validate_toolchain_path(kind, raw)
}

fn open_field_picker(
    kind: PathPickerKind,
    title_text: String,
    initial_value: String,
    set_val: impl Fn(String) + 'static,
) {
    let confirm_label = nsh_core::t!("interaction.pick_confirm_label");
    spawn(async move {
        let mut dialog = match kind {
            PathPickerKind::Folder => OpenDialog::folders(),
            PathPickerKind::File => OpenDialog::files(),
        }
        .title(title_text)
        .button_label(confirm_label);

        if let Some(start_dir) = app_services().project.picker_directory(&initial_value) {
            dialog = dialog.directory(start_dir);
        }

        match pick_paths(dialog).await {
            Ok(Some(paths)) => {
                if let Some(path) = paths.into_iter().next() {
                    set_val(path.display().to_string());
                }
            }
            Ok(None) => {}
            Err(err) => {
                store::notices::picker_error(&err);
                log::warn!("Toolchain path picker dialog unavailable: {err}");
            }
        }
    });
}

fn kind_badge_label(kind: PathPickerKind) -> SharedString {
    tr(match kind {
        PathPickerKind::Folder => "interaction.pick_folder",
        PathPickerKind::File => "interaction.pick_file",
    })()
}

fn configured_counts() -> (usize, usize) {
    let entries = [
        (PathPickerKind::Folder, store::draft_sdk_path()),
        (PathPickerKind::File, store::draft_arkdown_path()),
        (PathPickerKind::File, store::draft_hdc_path()),
        (PathPickerKind::File, store::draft_ohpm_path()),
        (PathPickerKind::File, store::draft_hvigorw_path()),
        (PathPickerKind::File, store::draft_node_path()),
        (PathPickerKind::Folder, store::draft_java_home()),
    ];
    let configured = entries
        .iter()
        .filter(|(_, val)| !val.trim().is_empty())
        .count();
    let ready = entries
        .iter()
        .filter(|(kind, val)| {
            matches!(
                validate_path(*kind, val),
                PathValidation::Ready | PathValidation::PathCommand
            )
        })
        .count();
    (configured, ready)
}

fn sdk_group_badge() -> SharedString {
    let ready = [
        (PathPickerKind::Folder, store::draft_sdk_path()),
        (PathPickerKind::File, store::draft_arkdown_path()),
    ]
    .into_iter()
    .filter(|(kind, val)| {
        !val.trim().is_empty() && validate_path(*kind, val) != PathValidation::Missing
    })
    .count();
    format!("{ready}/2").into()
}

fn runtime_group_badge() -> SharedString {
    let ready = [
        (PathPickerKind::File, store::draft_hdc_path()),
        (PathPickerKind::File, store::draft_ohpm_path()),
        (PathPickerKind::File, store::draft_hvigorw_path()),
        (PathPickerKind::File, store::draft_node_path()),
        (PathPickerKind::Folder, store::draft_java_home()),
    ]
    .into_iter()
    .filter(|(kind, val)| {
        !val.trim().is_empty() && validate_path(*kind, val) != PathValidation::Missing
    })
    .count();
    format!("{ready}/5").into()
}

fn detection_banner_text() -> SharedString {
    let (configured, ready) = configured_counts();
    if configured == 0 {
        tr("interaction.no_paths")()
    } else {
        nsh_core::t!("interaction.configured")
            .replace("{configured}", &configured.to_string())
            .replace("{ready}", &ready.to_string())
            .into()
    }
}

fn validation_label(kind: PathPickerKind, status: PathValidation) -> SharedString {
    match status {
        PathValidation::Empty => match kind {
            PathPickerKind::Folder => nsh_core::t!("settings.not_configured").into(),
            PathPickerKind::File => nsh_core::t!("settings.not_detected").into(),
        },
        PathValidation::Ready => nsh_core::t!("interaction.path_ready").into(),
        PathValidation::PathCommand => "PATH".into(),
        PathValidation::Missing => nsh_core::t!("interaction.path_missing").into(),
    }
}

pub fn settings_window() -> impl IntoElement {
    tool_window(
        "open-deveco-preferences",
        WindowKind::Dialog,
        (980.0, 750.0),
        tr_string("settings.title"),
        store::show_settings_modal,
        store::set_settings_window_open,
        settings_window_content,
    )
}

fn settings_window_content() -> impl IntoElement {
    crate::modals::provide_escape_scope();
    let query = signal(store::settings_query());
    let setup = signal(false);
    let layers = escape::EscapeLayers::new();
    provide_context(layers.clone());
    crate::modals::dismiss_on_escape(move || {
        if setup.get_untracked() {
            setup.set(false);
            store::arkui_x::probe_tools(store::arkui_x::draft());
        } else if !layers.clear_innermost() {
            if query.with_untracked(|term| !term.is_empty()) {
                query.set(String::new());
                store::set_settings_query(String::new());
            } else {
                store::close_settings_modal()
            }
        }
    });
    view()
        .flex_1()
        .w_full()
        .h_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .overflow_hidden()
        .bg(|| theme().sidebar)
        .text_color(|| theme().foreground)
        .child(window_title_bar(
            Lucide::Settings,
            tr("settings.title"),
            None,
        ))
        .child(when(
            store::toolchain_has_conflict,
            toolchain_conflict_banner,
        ))
        .child(
            view()
                .flex_1()
                .w_full()
                .min_w(px(0.0))
                .min_h(px(0.0))
                .flex_col()
                // Large interface text makes the stacked footer taller; keep
                // enough of the scrolling body to reach the font-size control.
                .style_when(
                    move || crate::controls::text_scale() > 1.5,
                    |s| s.min_h(px(220.0)),
                )
                .child(crate::controls::viewport::horizontal(
                    // Keep both panel minima and the separator reachable at high zoom.
                    190. + 1. + 380.,
                    h_resizable()
                        .handle_class("bg-border group-hover:bg-primary group-active:bg-primary")
                        .child(
                            resizable_panel()
                                .size(px(290.))
                                .size_range(px(190.)..px(440.))
                                .child(navigation::sidebar(query)),
                        )
                        .child(
                            resizable_panel().min_size(px(380.)).child(
                                view()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .h_full()
                                    .flex_col()
                                    .child(when(
                                        move || {
                                            settings_no_results(query)
                                                || !matches!(
                                                    store::settings_page(),
                                                    SettingsPage::Plugins
                                                        | SettingsPage::PluginConfig
                                                )
                                        },
                                        move || navigation::heading(query),
                                    ))
                                    .child(when(
                                        move || !settings_no_results(query),
                                        move || page_content(query, setup),
                                    ))
                                    .child(when(
                                        move || settings_no_results(query),
                                        move || no_results_page(query),
                                    )),
                            ),
                        ),
                )),
        )
        .child(settings_footer())
        .child(when(move || setup.get(), move || arkui_x::setup(setup)))
}

fn settings_no_results(query: Signal<String>) -> bool {
    navigation::no_results(&query.get(), store::settings_modified_only())
}

fn page_content(query: Signal<String>, setup: Signal<bool>) -> impl IntoElement {
    view()
        .flex_1()
        .w_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .child(when(
            || store::settings_page() == SettingsPage::ArkUiX,
            move || page(arkui_x::content(setup)),
        ))
        .child(when(
            || store::settings_page() == SettingsPage::Appearance,
            move || page(appearance(query)),
        ))
        .child(when(
            || store::settings_page() == SettingsPage::Keymap,
            crate::workbench::settings_page,
        ))
        .child(when(
            || store::settings_page() == SettingsPage::Plugins,
            crate::plugins::settings_plugins,
        ))
        .child(when(
            || store::settings_page() == SettingsPage::PluginConfig,
            move || page(crate::plugins::settings_plugin_page()),
        ))
        .child(when(
            || store::settings_page() == SettingsPage::Tools,
            || page(mcp::tools()),
        ))
        .child(when(
            || store::settings_page() == SettingsPage::ActionsOnSave,
            move || page(options::controls(SettingsPage::ActionsOnSave, query)),
        ))
        .child(when(
            || store::settings_page() == SettingsPage::Mcp,
            || page(mcp::settings()),
        ))
        .child(when(
            || store::settings_page() == SettingsPage::Exposed,
            || page(mcp::exposed()),
        ))
        .child(when(
            || store::settings_page() == SettingsPage::Assistant,
            || page(crate::panels::assistant::settings()),
        ))
        .child(when(
            || store::settings_page() == SettingsPage::Toolchains,
            move || page(toolchains(query)),
        ))
        .child(when(
            || store::settings_page() == SettingsPage::Sdk,
            move || page(sdk_manager(query)),
        ))
        .child(when(
            || store::settings_page() == SettingsPage::Logging,
            move || page(logging(query)),
        ))
        .child(when(
            || store::settings_page() == SettingsPage::System,
            || page(crate::maintenance::system_settings()),
        ))
        .child(when(
            || store::settings_page() == SettingsPage::Updates,
            || page(crate::maintenance::update_settings()),
        ))
        .child(when(
            || store::settings_page() == SettingsPage::Editor,
            move || page(options::controls(SettingsPage::Editor, query)),
        ))
        .child(when(
            || store::settings_page() == SettingsPage::Font,
            move || page(options::controls(SettingsPage::Font, query)),
        ))
        .child(preference_page())
        .child(when(
            || store::settings_page() == SettingsPage::Inspections,
            move || page(options::controls(SettingsPage::Inspections, query)),
        ))
        .child(when(
            || store::settings_page() == SettingsPage::Git,
            move || page(options::controls(SettingsPage::Git, query)),
        ))
        .child(when(
            || store::settings_page() == SettingsPage::Terminal,
            move || page(options::controls(SettingsPage::Terminal, query)),
        ))
        .child(when(
            || store::settings_page() == SettingsPage::Languages,
            move || page(options::controls(SettingsPage::Languages, query)),
        ))
        .child(when(
            || store::settings_page() == SettingsPage::Network,
            move || page(options::controls(SettingsPage::Network, query)),
        ))
        .child(when(
            || store::settings_page() == SettingsPage::Build,
            move || page(options::controls(SettingsPage::Build, query)),
        ))
}

fn no_results_page(query: Signal<String>) -> impl IntoElement {
    let clear = move || {
        query.set(String::new());
        store::clear_settings_filters();
    };
    view()
        .test_id("settings-no-results")
        .flex_1()
        .w_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .items_center()
        .justify_center()
        .p_6()
        .child(
            view()
                .w_full()
                .max_w(px(360.0))
                .flex_col()
                .items_center()
                .gap_2()
                .child(lucide_icon(Lucide::Search, 28.0, || {
                    color(theme().muted_foreground)
                }))
                .child(
                    text(tr("settings.no_results"))
                        .text_size(px(15.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(|| theme().foreground),
                )
                .child(
                    text(tr("settings.no_results_hint"))
                        .w_full()
                        .whitespace_normal()
                        .text_size(px(12.5))
                        .line_height(LineHeight::Normal)
                        .text_color(|| theme().muted_foreground),
                )
                .child(
                    primary_button(tr("settings.clear_filters"), clear)
                        .test_id("settings-clear-filters"),
                ),
        )
}

// Subscribe only to navigation. Building the page reads its draft for initial
// selection and must not remount text fields or child dialogs on every edit.
#[derive(Clone, Copy)]
struct PageSelection {
    palette: Signal<&'static str>,
    role: Signal<&'static str>,
    live: Signal<usize>,
    live_group: Signal<usize>,
    file: Signal<usize>,
    child: Signal<Option<usize>>,
    include: Signal<usize>,
}

impl Default for PageSelection {
    fn default() -> Self {
        Self {
            palette: signal("arkts"),
            role: signal("keyword"),
            live: signal(0),
            live_group: signal(0),
            file: signal(0),
            child: signal(None),
            include: signal(0),
        }
    }
}

fn preference_page() -> impl IntoElement {
    provide_context(PageSelection::default());
    let active = computed(store::settings_page);
    dynamic(move || {
        use SettingsPage::*;
        let selected = active.get();
        untracked(move || match selected {
            EditorGeneral | AutoImport | Folding | SmartKeys | EditorTabs | CodeStyle => {
                Some(page(editor_options::page(selected)).into_element())
            }
            ColorScheme | LiveTemplates | FileTemplates | Todo => {
                Some(page(customization::page(selected)).into_element())
            }
            Ohpm | ExternalTools | Debugger | GraphicsProfiler | Hvigor | AutoSync => {
                Some(page(developer_tools::page(selected)).into_element())
            }
            FileTypes | FileEncodings | InlayHints | HotReload | Clangd | MemorySettings => {
                Some(page(advanced::page(selected)).into_element())
            }
            _ => None,
        })
    })
}

fn page(body: impl IntoElement) -> impl IntoElement {
    scroll()
        .test_id("settings-page-scroll")
        .flex_1()
        .w_full()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .child(
            view()
                .w_full()
                .min_w(px(0.0))
                .flex_col()
                .flex_shrink_0()
                .px_5()
                .pb_4()
                .child(body),
        )
}

fn group(title: &'static str, content: impl IntoElement) -> impl IntoElement {
    view()
        .w_full()
        .flex_col()
        .gap_3()
        .child(
            text(tr(title))
                .text_size(px(14.0))
                .line_height(LineHeight::Normal)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(|| theme().foreground),
        )
        .child(content)
}

fn appearance(query: Signal<String>) -> impl IntoElement {
    use crate::theme::{interface::Form, preference};
    let interface = Form::Settings;
    view()
        .w_full()
        .flex_col()
        .gap_5()
        .style_when(move || crate::controls::text_scale() > 1.5, |s| s.gap_3())
        .flex_shrink_0()
        .child(options::highlight(
            query,
            "plugins.colors",
            crate::theme::selector(true),
        ))
        .child(options::highlight(
            query,
            "appearance.icon_theme",
            crate::theme::icon_theme_row(true),
        ))
        .child(options::highlight(
            query,
            "customize.zoom",
            preference("customize.zoom", interface.zoom()),
        ))
        .child(options::highlight(
            query,
            "customize.font_family",
            preference("customize.font_family", interface.font_family()),
        ))
        .child(options::highlight(
            query,
            "customize.font_size",
            preference("customize.font_size", interface.font_size()),
        ))
        .child(options::highlight(
            query,
            "customize.red_green",
            interface.red_green(),
        ))
        .child(options::highlight(
            query,
            "welcome.language_title",
            group("welcome.language_title", language_choices()),
        ))
        .child(view().w_full().h(px(1.0)).bg(|| theme().border))
        .child(crate::plugins::settings_themes())
}

fn logging(query: Signal<String>) -> impl IntoElement {
    view()
        .w_full()
        .flex_col()
        .gap_3()
        .child(options::highlight(
            query,
            "welcome.log_level_title",
            group("welcome.log_level_title", log_choices()),
        ))
        .child(
            text(tr("welcome.log_level_desc"))
                .text_size(px(12.5))
                .text_color(|| theme().muted_foreground),
        )
        .child(
            text(store::log_dir_summary)
                .text_size(px(12.5))
                .text_color(|| theme().muted_foreground),
        )
        .child(crate::maintenance::logging())
}

fn toolchains(query: Signal<String>) -> impl IntoElement {
    view()
        .w_full()
        .flex_col()
        .gap_4()
        .child(
            text(detection_banner_text)
                .text_size(px(12.5))
                .text_color(|| theme().muted_foreground),
        )
        .child(options::highlight(
            query,
            "hvigor.backend",
            group(
                "hvigor.backend",
                view().flex_row().gap_2().children(
                    [
                        (open_deveco_core::BuildBackend::Arkdown, "Arkdown"),
                        (open_deveco_core::BuildBackend::Hvigor, "Hvigor (hvigorw)"),
                    ]
                    .map(|(backend, label)| {
                        crate::controls::scope_chip(
                            label,
                            move || store::draft_backend() == backend,
                            move || store::set_draft_backend(backend),
                        )
                        .into_element()
                    }),
                ),
            ),
        ))
        .child(sdk_toolchain_group(query))
        .child(runtime_toolchain_group(query))
}

fn sdk_toolchain_group(query: Signal<String>) -> impl IntoElement {
    view()
        .w_full()
        .min_w(px(0.0))
        .flex_col()
        .gap_2()
        .child(section_header(
            tr("interaction.sdk_group_title"),
            Some(version_badge(sdk_group_badge).into_element()),
        ))
        .child(
            view()
                .w_full()
                .min_w(px(0.0))
                .p_3p5()
                .flex_col()
                .gap_3()
                .rounded(move || theme().radius)
                .bg(move || theme().card)
                .border_1()
                .border_color(move || theme().border)
                .child(options::highlight(
                    query,
                    "settings.sdk_root",
                    field_row(
                        Lucide::Folder,
                        "settings.sdk_root",
                        tr_string("settings.sdk_placeholder"),
                        PathPickerKind::Folder,
                        store::draft_sdk_path,
                        store::set_draft_sdk_path,
                    ),
                ))
                .child(options::highlight(
                    query,
                    "settings.arkdown_label",
                    view()
                        .w_full()
                        .flex_col()
                        .gap_1p5()
                        .child(field_row(
                            Lucide::Hammer,
                            "settings.arkdown_label",
                            tr_string("settings.arkdown_placeholder"),
                            PathPickerKind::File,
                            store::draft_arkdown_path,
                            store::set_draft_arkdown_path,
                        ))
                        .child(when(
                            || {
                                validate_path(PathPickerKind::File, &store::draft_arkdown_path())
                                    != PathValidation::Ready
                            },
                            || {
                                view()
                                    .w_full()
                                    .flex_col()
                                    .gap_1()
                                    .child(
                                        view().flex_row().justify_end().child(
                                            secondary_icon_button(
                                                Lucide::Download,
                                                store::arkdown_install_label,
                                                store::install_arkdown,
                                            )
                                            .test_id("settings-install-arkdown")
                                            .disabled(store::arkdown_installing),
                                        ),
                                    )
                                    .child(when(
                                        || {
                                            store::arkdown_installing()
                                                || !store::arkdown_install_detail().is_empty()
                                        },
                                        || {
                                            view()
                                                .w_full()
                                                .flex_col()
                                                .gap_1()
                                                .child(when(store::arkdown_installing, || {
                                                    view()
                                                        .w_full()
                                                        .h(px(4.))
                                                        .rounded_full()
                                                        .overflow_hidden()
                                                        .bg(|| theme().muted)
                                                        .child(
                                                            view()
                                                                .h_full()
                                                                .w(move || {
                                                                    relative(
                                                                        (store::arkdown_install_percent()
                                                                            as f32
                                                                            / 100.0)
                                                                            .clamp(0.05, 1.0),
                                                                    )
                                                                })
                                                                .bg(|| theme().ring),
                                                        )
                                                }))
                                                .child(
                                                    text(store::arkdown_install_detail)
                                                        .w_full()
                                                        .whitespace_normal()
                                                        .text_size(px(11.0))
                                                        .text_color(|| {
                                                            if !store::arkdown_installing()
                                                                && store::arkdown_install_percent()
                                                                    == 0
                                                            {
                                                                theme().destructive
                                                            } else {
                                                                theme().muted_foreground
                                                            }
                                                        }),
                                                )
                                        },
                                    ))
                            },
                        )),
                ))
                .child(options::highlight(
                    query,
                    "hvigor.daemon",
                    crate::controls::option_checkbox(
                        "hvigor.daemon",
                        store::hvigor_daemon_enabled,
                        store::set_hvigor_daemon_enabled,
                    ),
                ))
                .child(options::highlight(
                    query,
                    "run_config.cache",
                    crate::controls::option_checkbox(
                        "run_config.cache",
                        store::build_cache,
                        store::set_build_cache,
                    ),
                ))
                .child(options::highlight(
                    query,
                    "run_config.jobs",
                    view()
                        .flex_row()
                        .gap_2()
                        .items_center()
                        .child(text(tr("run_config.jobs")).text_size(px(13.)))
                        .child(crate::controls::config_menu(
                            Lucide::Cpu,
                            store::build_jobs,
                            || px(164.),
                            [0, 1, 2, 4, 6, 8, 12, 16, 24, 32]
                                .map(|n| {
                                    crate::controls::menu_action(
                                        move || -> SharedString {
                                            if n == 0 {
                                                nsh_core::t!("run_config.auto")
                                            } else {
                                                n.to_string()
                                            }
                                            .into()
                                        },
                                        move || store::set_build_jobs(n),
                                    )
                                    .into_element()
                                })
                                .into_iter()
                                .collect(),
                        )),
                )),
        )
}

fn runtime_toolchain_group(query: Signal<String>) -> impl IntoElement {
    view()
        .w_full()
        .min_w(px(0.0))
        .flex_col()
        .gap_2()
        .child(section_header(
            tr("interaction.runtime_group_title"),
            Some(version_badge(runtime_group_badge).into_element()),
        ))
        .child(
            view()
                .w_full()
                .min_w(px(0.0))
                .p_3p5()
                .flex_col()
                .gap_3()
                .rounded(move || theme().radius)
                .bg(move || theme().card)
                .border_1()
                .border_color(move || theme().border)
                .child(options::highlight(
                    query,
                    "settings.hdc_label",
                    field_row(
                        Lucide::Smartphone,
                        "settings.hdc_label",
                        tr_string("settings.hdc_placeholder"),
                        PathPickerKind::File,
                        store::draft_hdc_path,
                        store::set_draft_hdc_path,
                    ),
                ))
                .child(options::highlight(
                    query,
                    "settings.node_label",
                    field_row(
                        Lucide::Code,
                        "settings.node_label",
                        tr_string("settings.node_placeholder"),
                        PathPickerKind::File,
                        store::draft_node_path,
                        store::set_draft_node_path,
                    ),
                ))
                .child(options::highlight(
                    query,
                    "settings.java_label",
                    field_row(
                        Lucide::Cpu,
                        "settings.java_label",
                        tr_string("settings.java_placeholder"),
                        PathPickerKind::Folder,
                        store::draft_java_home,
                        store::set_draft_java_home,
                    ),
                ))
                .child(options::highlight(
                    query,
                    "settings.rust_build_label",
                    view()
                        .w_full()
                        .flex_col()
                        .gap_1p5()
                        .child(field_row(
                            Lucide::Code,
                            "settings.rust_build_label",
                            tr_string("settings.rust_build_placeholder"),
                            PathPickerKind::File,
                            store::draft_ohpm_path,
                            store::set_draft_ohpm_path,
                        ))
                        .child(when(
                            || {
                                validate_path(PathPickerKind::File, &store::draft_ohpm_path())
                                    != PathValidation::Ready
                            },
                            || {
                                view()
                                    .w_full()
                                    .flex_col()
                                    .gap_1()
                                    .child(
                                        view().flex_row().justify_end().child(
                                            secondary_icon_button(
                                                Lucide::Download,
                                                store::ohpm_rs_install_label,
                                                store::install_ohpm_rs,
                                            )
                                            .test_id("settings-install-ohpm-rs")
                                            .disabled(store::ohpm_rs_installing),
                                        ),
                                    )
                                    .child(when(
                                        || {
                                            store::ohpm_rs_installing()
                                                || !store::ohpm_rs_install_detail().is_empty()
                                        },
                                        || {
                                            view()
                                                .w_full()
                                                .flex_col()
                                                .gap_1()
                                                .child(when(store::ohpm_rs_installing, || {
                                                    view()
                                                        .w_full()
                                                        .h(px(4.))
                                                        .rounded_full()
                                                        .overflow_hidden()
                                                        .bg(|| theme().muted)
                                                        .child(
                                                            view()
                                                                .h_full()
                                                                .w(move || {
                                                                    relative(
                                                                        (store::ohpm_rs_install_percent()
                                                                            as f32
                                                                            / 100.0)
                                                                            .clamp(0.05, 1.0),
                                                                    )
                                                                })
                                                                .bg(|| theme().ring),
                                                        )
                                                }))
                                                .child(
                                                    text(store::ohpm_rs_install_detail)
                                                        .w_full()
                                                        .whitespace_normal()
                                                        .text_size(px(11.0))
                                                        .text_color(|| {
                                                            if !store::ohpm_rs_installing()
                                                                && store::ohpm_rs_install_percent()
                                                                    == 0
                                                            {
                                                                theme().destructive
                                                            } else {
                                                                theme().muted_foreground
                                                            }
                                                        }),
                                                )
                                        },
                                    ))
                            },
                        )),
                ))
                .child(options::highlight(
                    query,
                    "settings.stage_preview_label",
                    field_row(
                        Lucide::Hammer,
                        "settings.stage_preview_label",
                        tr_string("settings.stage_preview_placeholder"),
                        PathPickerKind::File,
                        store::draft_hvigorw_path,
                        store::set_draft_hvigorw_path,
                    ),
                )),
        )
}

// The inline hint and three actions need more than the minimum window
// width at 150% and 200% zoom, and more again at larger interface text
// sizes. Below this effective logical width, the hint moves to its own line
// and the actions wrap; larger text always stacks so every label stays whole.
const FOOTER_INLINE_MIN_WIDTH: f32 = 480.0;

fn settings_footer() -> impl IntoElement {
    let width = signal(0.0_f32);
    let inline = computed(move || {
        let scale = crate::controls::text_scale();
        width.get() >= FOOTER_INLINE_MIN_WIDTH * scale
    });
    scroll()
        .test_id("settings-footer")
        .w_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_shrink(1.)
        .on_layout(move |bounds: &Bounds<Points>| width.set(bounds.size.width.0))
        .px_4()
        .py_2p5()
        .border_t_1()
        .border_color(|| theme().border)
        .bg(|| theme().sidebar)
        .child(
            view()
                .w_full()
                .min_w(px(0.0))
                .flex_col()
                .flex_shrink_0()
                .child(
                    when(move || inline.get(), settings_footer_inline)
                        .otherwise(settings_footer_stacked),
                ),
        )
}

fn toolchain_conflict_banner() -> impl IntoElement {
    view()
        .test_id("settings-toolchain-conflict")
        .w_full()
        .min_w(px(0.0))
        .px_4()
        .py_2()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap_2()
        .bg(|| theme().card)
        .border_b_1()
        .border_color(crate::theme::warning)
        .child(lucide_icon(Lucide::TriangleExclamationPoint, 13.0, || {
            color(crate::theme::warning())
        }))
        .child(
            text(tr("settings.toolchain_conflict"))
                .flex_1()
                .min_w(px(180.0))
                .text_size(px(12.5))
                .line_height(LineHeight::Normal)
                .text_color(|| theme().foreground),
        )
        .child(
            secondary_button(
                tr("settings.toolchain_conflict_keep_saved"),
                store::resolve_toolchain_conflict_keep_saved,
            )
            .test_id("settings-conflict-keep-saved"),
        )
        .child(
            primary_button(
                tr("settings.toolchain_conflict_keep_local"),
                store::resolve_toolchain_conflict_keep_local,
            )
            .test_id("settings-conflict-keep-local"),
        )
}

fn settings_footer_hint(truncate: bool) -> impl IntoElement {
    let hint = text(move || {
        if let Some(message) = store::preference_error() {
            message
        } else if store::toolchain_has_conflict() {
            tr("settings.toolchain_conflict")()
        } else if store::settings_changed() {
            tr("settings.unsaved")()
        } else if store::settings_page() == SettingsPage::Toolchains {
            tr("interaction.footer_hint_text")()
        } else {
            SharedString::default()
        }
    })
    .test_id("settings-footer-hint")
    .w_full()
    .min_w(px(0.0))
    .text_size(px(12.0))
    .line_height(LineHeight::Normal)
    .text_color(|| {
        if store::preference_error().is_some() || store::toolchain_has_conflict() {
            theme().destructive
        } else {
            theme().muted_foreground
        }
    });
    if truncate {
        hint.truncate()
    } else {
        hint.whitespace_normal()
    }
}

fn settings_footer_actions(compact: bool) -> View {
    let mut row = if compact {
        view()
            .w_full()
            .min_w(px(0.0))
            .flex_row()
            .flex_wrap()
            .items_center()
            .justify_end()
            .gap_2()
    } else {
        view().flex_shrink_0().flex_row().items_center().gap_3()
    };
    let cancel = secondary_button(tr("modals.cancel"), store::close_settings_modal)
        .test_id("settings-cancel")
        .min_w(px(72.));
    let apply = secondary_button(tr("settings.apply"), store::apply_toolchain_draft)
        .test_id("settings-apply")
        .min_w(px(72.))
        .disabled(|| !store::settings_changed())
        .style_when(|| !store::settings_changed(), |s| s.opacity(0.48));
    let ok = primary_button(tr("prefs.ok"), store::save_toolchain_modal)
        .test_id("settings-ok")
        .min_w(px(72.));
    for button in [cancel, apply, ok] {
        row = row.child(if compact {
            button.max_w(relative(1.0)).flex_shrink(1.)
        } else {
            button
        });
    }
    row
}

fn settings_footer_inline() -> impl IntoElement {
    view()
        .w_full()
        .min_w(px(0.0))
        .flex_row()
        .items_center()
        .gap_3()
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .child(settings_footer_hint(true)),
        )
        .child(settings_footer_actions(false))
}

fn settings_footer_stacked() -> impl IntoElement {
    view()
        .w_full()
        .min_w(px(0.0))
        .flex_col()
        .gap_2()
        .child(settings_footer_hint(false))
        .child(settings_footer_actions(true))
}

fn field_row(
    icon: Lucide,
    label_key: &'static str,
    placeholder_text: impl IntoReactive<String>,
    picker_kind: PathPickerKind,
    get_val: fn() -> String,
    set_val: fn(String),
) -> impl IntoElement {
    view()
        .w_full()
        .min_w(px(0.0))
        .flex_col()
        .gap_1p5()
        .child(
            view()
                .w_full()
                .min_w(px(0.0))
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.0))
                        .flex_row()
                        .items_center()
                        .gap_1p5()
                        .child(lucide_icon(icon, 12.5, move || {
                            color(theme().muted_foreground)
                        }))
                        .child(
                            text(tr(label_key))
                                .text_size(px(12.0))
                                .line_height(LineHeight::Normal)
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(move || theme().popover_foreground),
                        )
                        .child(version_badge(move || kind_badge_label(picker_kind))),
                )
                .child(field_status_pill(picker_kind, get_val)),
        )
        .child(
            view()
                .w_full()
                .min_w(px(0.0))
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    text_field()
                        .flex_1()
                        .value(get_val)
                        .on_change(move |val: &str| set_val(val.to_owned()))
                        .placeholder(placeholder_text),
                )
                .child(
                    secondary_icon_button(
                        Lucide::FolderOpen,
                        tr("interaction.browse_label"),
                        move || {
                            open_field_picker(
                                picker_kind,
                                nsh_core::t!(label_key),
                                get_val(),
                                set_val,
                            );
                        },
                    )
                    .accessibility_label(move || {
                        SharedString::from(format!(
                            "{} - {}",
                            nsh_core::t!(label_key),
                            tr("interaction.browse_label")()
                        ))
                    })
                    .min_h(px(30.0)),
                ),
        )
}

fn field_status_pill(kind: PathPickerKind, get_val: fn() -> String) -> impl IntoElement {
    let status = computed(move || validate_path(kind, &get_val()));
    let tint = move || match status.get() {
        PathValidation::Empty => theme().muted_foreground,
        PathValidation::Ready => crate::theme::success(),
        PathValidation::PathCommand => theme().ring,
        PathValidation::Missing => crate::theme::warning(),
    };
    view()
        .min_h(px(20.0))
        .py_0p5()
        .tooltip(hint_tooltip(move || {
            SharedString::from(open_deveco_core::path::display_path(
                &open_deveco_core::path::expand_user_input_path(&get_val()),
            ))
        }))
        .px_2()
        .flex_shrink_0()
        .flex_row()
        .items_center()
        .gap_1()
        .rounded_full()
        .bg(move || tint().opacity(0.12))
        .child(lucide_icon(
            move || match status.get() {
                PathValidation::Empty => Lucide::CircleDot,
                PathValidation::Ready | PathValidation::PathCommand => Lucide::Check,
                PathValidation::Missing => Lucide::TriangleExclamationPoint,
            },
            10.5,
            move || color(tint()),
        ))
        .child(
            text(move || validation_label(kind, status.get()))
                .text_size(px(11.0))
                .line_height(LineHeight::Normal)
                .font_weight(FontWeight::MEDIUM)
                .text_color(tint),
        )
}

#[cfg(test)]
mod tests {
    use nsh_core::file_dialog::{FileRequest, OpenDialogKind};
    use nsh_engine::{EngineConfig, Points, Root, Size};
    use nsh_testing::Headless;
    use std::collections::{HashMap, HashSet};

    use super::*;

    fn bounds_containing_text(
        app: &Headless,
        test_id: &str,
    ) -> Result<nsh_core::geometry::Bounds<Points>, String> {
        let nodes = app.screen().layout_nodes();
        let target = nodes
            .iter()
            .find(|node| node.test_id.as_deref() == Some(test_id))
            .ok_or_else(|| format!("missing layout for {test_id}"))?;
        let mut contained = 0;
        for node in nodes.iter().filter(|node| node.text.is_some()) {
            let mut parent = node.parent;
            let mut belongs = false;
            for _ in 0..64 {
                if parent == target.id {
                    belongs = true;
                    break;
                }
                if parent == nsh_core::ROOT_ID {
                    break;
                }
                let Some(ancestor) = nodes.iter().find(|candidate| candidate.id == parent) else {
                    break;
                };
                parent = ancestor.parent;
            }
            if !belongs {
                continue;
            }
            if node.bounds.left() + px(0.5) < target.bounds.left()
                || node.bounds.right() - px(0.5) > target.bounds.right()
                || node.bounds.top() + px(0.5) < target.bounds.top()
                || node.bounds.bottom() - px(0.5) > target.bounds.bottom()
            {
                return Err(format!(
                    "text escapes {test_id}: text {:?} in {:?}",
                    node.bounds, target.bounds
                ));
            }
            contained += 1;
        }
        if contained == 0 {
            return Err(format!("{test_id} rendered no text"));
        }
        Ok(target.bounds)
    }

    fn reveal_in_scroll(
        app: &mut Headless,
        scroll_id: &str,
        target_id: &str,
    ) -> Result<(), String> {
        for _ in 0..4 {
            let view = app
                .screen()
                .layout(scroll_id)?
                .ok_or_else(|| format!("missing scroll {scroll_id}"))?
                .bounds;
            let target = app
                .screen()
                .layout(target_id)?
                .ok_or_else(|| format!("missing target {target_id}"))?
                .bounds;
            if target.top() >= view.top() - px(1.) && target.bottom() <= view.bottom() + px(1.) {
                return Ok(());
            }
            let delta = if target.bottom() > view.bottom() {
                target.bottom().0 - view.bottom().0 + 24.0
            } else {
                -(view.top().0 - target.top().0 + 24.0)
            };
            app.scroll(scroll_id, px(delta))?;
        }
        Err(format!(
            "{target_id} did not scroll into view in {scroll_id}"
        ))
    }

    fn choose_font_size(app: &mut Headless, target: u16) -> Result<(), String> {
        const OPTIONS: [u16; 16] = [8, 9, 10, 11, 12, 14, 16, 18, 20, 22, 24, 26, 28, 36, 48, 72];
        let index = OPTIONS
            .iter()
            .position(|value| *value == target)
            .ok_or_else(|| format!("unsupported font size {target}"))?;
        app.press("id:appearance.font_size")?;
        app.wait_for("id:appearance.font_size.option.8")?;
        if index == OPTIONS.len() - 1 {
            app.press_key("end")?;
        } else if index <= 5 {
            app.press_key("home")?;
            for _ in 0..index {
                app.press_key("down")?;
            }
        } else {
            app.press_key("end")?;
            for _ in 0..(OPTIONS.len() - 1 - index) {
                app.press_key("up")?;
            }
        }
        app.press_key("space")?;
        app.wait_for_gone(
            "id:appearance.font_size.option.8",
            std::time::Duration::from_secs(1),
        )?;
        Ok(())
    }

    fn assert_footer_buttons(
        app: &Headless,
        viewport: Size<Points>,
        scale: f32,
    ) -> Result<(), String> {
        let footer = app
            .screen()
            .layout("id:settings-footer")?
            .ok_or_else(|| "missing settings footer".to_owned())?;
        assert!(
            !footer.clipped,
            "settings footer clipped: {:?}",
            footer.bounds
        );
        assert!(
            footer.bounds.left() >= Points(-0.5)
                && footer.bounds.top() >= Points(-0.5)
                && footer.bounds.right() <= viewport.width + px(0.5)
                && footer.bounds.bottom() <= viewport.height + px(0.5),
            "settings footer exceeds viewport: {:?}",
            footer.bounds
        );
        let mut boxes = Vec::new();
        for id in ["settings-cancel", "settings-apply", "settings-ok"] {
            let bounds = bounds_containing_text(app, id)?;
            assert!(
                bounds.left() >= footer.bounds.left() - px(0.5)
                    && bounds.right() <= footer.bounds.right() + px(0.5)
                    && bounds.top() >= footer.bounds.top() - px(0.5)
                    && bounds.bottom() <= footer.bounds.bottom() + px(0.5),
                "{id} leaves the footer at scale {scale}: {bounds:?} in {:?}",
                footer.bounds
            );
            assert!(
                bounds.size.height.0 + 0.5 >= 12.5 * scale,
                "{id} is shorter than its scaled label: {bounds:?}"
            );
            boxes.push(bounds);
        }
        for (index, first) in boxes.iter().enumerate() {
            for second in boxes.iter().skip(index + 1) {
                let overlap_x = first.left() < second.right() && second.left() < first.right();
                let overlap_y = first.top() < second.bottom() && second.top() < first.bottom();
                assert!(
                    !(overlap_x && overlap_y),
                    "footer buttons overlap at scale {scale}: {first:?} {second:?}"
                );
            }
        }
        Ok(())
    }

    fn assert_font_size_menu_reflows(app: &mut Headless, scale: f32) -> Result<(), String> {
        app.press("id:appearance.font_size")?;
        app.wait_for("id:appearance.font_size.option.8")?;
        let mut rows: Vec<(String, nsh_core::geometry::Bounds<Points>)> = app
            .screen()
            .layout_nodes()
            .iter()
            .filter_map(|node| {
                let id = node.test_id.clone()?;
                id.strip_prefix("appearance.font_size.option.")
                    .map(|_| (id.to_string(), node.bounds))
            })
            .collect();
        assert!(
            !rows.is_empty(),
            "no visible font size menu rows at scale {scale}"
        );
        rows.sort_by(|a, b| a.1.top().0.total_cmp(&b.1.top().0));
        let mut previous: Option<Points> = None;
        for (id, _) in &rows {
            let bounds = bounds_containing_text(app, id)?;
            assert!(
                bounds.size.height.0 + 0.5 >= 12.5 * scale,
                "font menu row {id} is shorter than its label at scale {scale}: {bounds:?}"
            );
            if let Some(bottom) = previous {
                assert!(
                    bounds.top() + px(0.5) >= bottom,
                    "font menu rows overlap at scale {scale}: {bottom:?} then {bounds:?}"
                );
            }
            previous = Some(bounds.bottom());
        }
        app.press_key("escape")?;
        app.wait_for_gone(
            "id:appearance.font_size.option.72",
            std::time::Duration::from_secs(1),
        )?;
        Ok(())
    }

    #[test]
    fn large_interface_font_sizes_reflow_footer_and_font_menu_across_locales() -> Result<(), String>
    {
        struct LocaleLabels {
            lang: crate::i18n::LanguageOption,
            customize: &'static str,
            cancel: &'static str,
            apply: &'static str,
            ok: &'static str,
            hint: &'static str,
        }
        let locales = [
            LocaleLabels {
                lang: crate::i18n::LanguageOption::ZhCn,
                customize: "外观与主题",
                cancel: "取消",
                apply: "应用",
                ok: "确定",
                hint: "设置有未保存的更改",
            },
            LocaleLabels {
                lang: crate::i18n::LanguageOption::En,
                customize: "Appearance & Theme",
                cancel: "Cancel",
                apply: "Apply",
                ok: "OK",
                hint: "Unsaved settings changes",
            },
            LocaleLabels {
                lang: crate::i18n::LanguageOption::Ru,
                customize: "Оформление и тема",
                cancel: "Отмена",
                apply: "Применить",
                ok: "ОК",
                hint: "Несохранённые изменения настроек",
            },
        ];
        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(px(1120.), px(800.)),
            ..EngineConfig::new(Root::of::<crate::App>())
        })
        .expect("settings large text");
        app.wait_for("Open-DevEco")?;
        app.press("自定义")?;
        app.wait_for("外观与主题")?;

        for (index, locale) in locales.into_iter().enumerate() {
            if index > 0 {
                app.press(locale.lang.native_name())?;
                app.wait_for(locale.customize)?;
            }
            app.press_key("mod+,")?;
            app.wait_for("id:settings-search")?;
            app.wait_for(locale.cancel)?;
            app.wait_for(locale.ok)?;
            app.wait_for("id:appearance.font_size")?;

            for (size, scale) in [(36_u16, 36.0 / 14.0), (72_u16, 72.0 / 14.0)] {
                reveal_in_scroll(
                    &mut app,
                    "id:settings-page-scroll",
                    "id:appearance.font_size",
                )?;
                choose_font_size(&mut app, size)?;
                app.press("id:settings-apply")?;
                wait_span_font(
                    &mut app,
                    &format!("id:settings-apply >> text:/{}/", locale.apply),
                    12.5 * scale,
                )?;
                assert_footer_buttons(&app, Size::new(px(1120.), px(800.)), scale)?;

                reveal_in_scroll(
                    &mut app,
                    "id:settings-page-scroll",
                    "id:appearance.font_size",
                )?;
                assert_font_size_menu_reflows(&mut app, scale)?;
            }

            // Show the unsaved hint at the largest text size while the footer
            // still sits inside the default window.
            app.press("role:checkbox >> nth=0")?;
            app.wait_for(locale.hint)?;
            let footer = app
                .screen()
                .layout("id:settings-footer")?
                .ok_or_else(|| "missing settings footer at 72pt".to_owned())?;
            let hint = app
                .screen()
                .layout("id:settings-footer-hint")?
                .ok_or_else(|| "missing settings footer hint at 72pt".to_owned())?;
            assert!(
                !hint.clipped
                    && hint.bounds.top() >= footer.bounds.top() - px(0.5)
                    && hint.bounds.bottom() <= footer.bounds.bottom() + px(0.5)
                    && hint.bounds.left() >= footer.bounds.left() - px(0.5)
                    && hint.bounds.right() <= footer.bounds.right() + px(0.5),
                "footer hint leaves the footer at 72pt: {:?} in {:?}",
                hint.bounds,
                footer.bounds
            );
            assert!(footer.bounds.bottom() <= px(800.5));
            app.press("role:checkbox >> nth=0")?;

            // In a small window the footer scrolls while the scrolling page
            // keeps enough room to choose the default font size again.
            app.set_viewport(Size::new(Points(460.0), Points(480.0)))?;
            app.wait_for("id:settings-footer")?;
            let page = app
                .screen()
                .layout("id:settings-page-scroll")?
                .ok_or_else(|| "missing scrolling settings page at 72pt".to_owned())?;
            assert!(
                page.bounds.size.height >= px(80.),
                "settings page collapsed at 72pt: {:?}",
                page.bounds
            );
            reveal_in_scroll(
                &mut app,
                "id:settings-page-scroll",
                "id:appearance.font_size",
            )?;
            choose_font_size(&mut app, 14)?;
            reveal_in_scroll(&mut app, "id:settings-footer", "id:settings-apply")?;
            let footer = app
                .screen()
                .layout("id:settings-footer")?
                .ok_or_else(|| "missing settings footer in small window".to_owned())?;
            assert!(
                footer.bounds.left() >= Points(-0.5)
                    && footer.bounds.right() <= Points(460.5)
                    && footer.bounds.top() >= Points(-0.5)
                    && footer.bounds.bottom() <= Points(480.5),
                "footer leaves the small window at 72pt: {:?}",
                footer.bounds
            );
            let apply = app
                .screen()
                .layout("id:settings-apply")?
                .ok_or_else(|| "apply button should stay reachable at 72pt".to_owned())?;
            assert!(
                !apply.clipped
                    && apply.bounds.top() >= footer.bounds.top() - px(0.5)
                    && apply.bounds.bottom() <= footer.bounds.bottom() + px(0.5),
                "apply button is unreachable in the small window: {:?} in {:?}",
                apply.bounds,
                footer.bounds
            );
            app.press("id:settings-apply")?;
            wait_span_font(
                &mut app,
                &format!("id:settings-apply >> text:/{}/", locale.apply),
                12.5,
            )?;
            assert_footer_buttons(&app, Size::new(Points(460.0), Points(480.0)), 1.0)?;

            app.set_viewport(Size::new(Points(1120.0), Points(800.0)))?;
            app.press("id:settings-cancel")?;
            app.wait_for_gone("id:settings-footer", std::time::Duration::from_secs(1))?;
        }

        // Restore shared test state for the other tests in this binary.
        app.wait_for("简体中文")?;
        app.press("简体中文")?;
        app.wait_for("外观与主题")?;
        app.set_viewport(Size::new(Points(1120.0), Points(800.0)))?;
        Ok(())
    }

    #[test]
    fn arkui_x_search_opens_the_sdk_page_and_cancel_discards_the_path() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(px(1120.), px(800.)),
            ..EngineConfig::new(Root::of::<crate::App>())
        })
        .expect("settings");
        app.wait_for("Open-DevEco")?;
        for first in [true, false] {
            app.press_key("mod+,")?;
            app.wait_for("id:settings-search")?;
            app.type_text("id:settings-search", "ArkUI-X")?;
            app.wait_for("id:cross.location")?;
            if first {
                app.type_text("id:cross.location", "discarded-sdk-path")?;
                app.press_key("space")?;
                app.press_key("a")?;
                app.wait_for("discarded-sdk-path a")?;
                app.press_key("escape")?;
                assert_eq!(app.screen().input_text("id:settings-search")?, Some(""));
                app.wait_for_gone("id:cross.location", std::time::Duration::from_secs(1))?;
                app.press_key("escape")?;
            } else {
                app.wait_for_gone("discarded-sdk-path", std::time::Duration::from_secs(1))?;
                app.press("取消")?;
            }
            app.wait_for_gone("id:cross.location", std::time::Duration::from_secs(1))?;
        }
        Ok(())
    }

    #[test]
    fn mcp_settings_search_preserves_the_tools_hierarchy() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(px(1120.), px(800.)),
            ..EngineConfig::new(Root::of::<crate::App>())
        })
        .expect("settings");
        app.wait_for("Open-DevEco")?;
        app.press_key("mod+,")?;
        app.wait_for("id:settings-search")?;
        app.type_text("id:settings-search", "MCP Server")?;
        app.wait_for("id:mcp.tools")?;
        app.wait_for("id:mcp.title")?;
        app.wait_for("id:mcp.exposed")?;
        app.press("id:mcp.exposed")?;
        app.clear("id:settings-search")?;
        app.wait_for("id:mcp.exposed")?;
        app.press("取消")
    }

    #[test]
    fn new_settings_windows_inherit_the_existing_surface_scale() -> Result<(), String> {
        let mut config = EngineConfig::new(Root::of::<crate::App>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.ui_scale = 1.25;
        let mut app = Headless::start(config).expect("desktop surface");
        app.wait_for("Open-DevEco")?;
        for scale in [1.25, 1.5, 1.] {
            app.set_environment("desktop zoom", |env| env.ui_scale = scale)?;
            app.press_key("mod+,")?;
            app.wait_for("id:appearance.zoom")?;
            let height = app
                .screen()
                .layout("id:appearance.zoom")?
                .unwrap()
                .bounds
                .size
                .height
                .0;
            assert!((height - 27. * scale).abs() <= 1., "{height} at {scale}");
            app.press_window_close("open-deveco-preferences")?;
            assert_eq!(app.window_ids()?, ["main"]);
        }
        Ok(())
    }

    #[test]
    fn narrow_appearance_preserves_control_spacing_and_scheme_actions() -> Result<(), String> {
        let mut config = EngineConfig::new(Root::of::<crate::App>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.ui_scale = 1.5;
        let mut app = Headless::start(config).unwrap();
        app.wait_for("Open-DevEco")?;
        app.press_key("mod+,")?;
        app.wait_for("id:appearance.zoom")?;
        app.set_viewport(Size::new(px(940.), px(708.)))?;
        let screen = app.screen();
        let bounds = |id: &str| {
            screen
                .layout(id)
                .unwrap()
                .unwrap_or_else(|| panic!("missing {id}"))
                .bounds
        };
        for (control, label) in [
            ("id:appearance.zoom", "界面字体"),
            ("id:appearance.font_family", "界面字号"),
            ("id:appearance.font_size", "为红绿色觉障碍调整颜色"),
        ] {
            let field = bounds(control);
            let next = bounds(label);
            assert!(
                field.size.height >= px(39.) && field.bottom() + px(4.) <= next.top(),
                "{control} {field:?}, {label} {next:?}"
            );
        }
        let gear = bounds("配色方案操作");
        let scheme = bounds("id:appearance.scheme");
        assert!(
            scheme.right() <= gear.left() && gear.right() <= px(940.) && gear.size.width >= px(37.),
            "{scheme:?} {gear:?}"
        );
        let card = bounds("id:appearance.builtin");
        assert!(
            card.right() <= px(925.),
            "theme card overlaps the scroll bar: {card:?}"
        );
        Ok(())
    }

    #[test]
    fn narrow_settings_footer_keeps_russian_actions_and_unsaved_hint_visible_at_all_zooms()
    -> Result<(), String> {
        fn button_bounds(app: &Headless, id: &str, label: &str) -> Result<Bounds<Points>, String> {
            let layout = app
                .screen()
                .layout(&format!("id:{id}"))?
                .ok_or_else(|| format!("{id} should have layout"))?;
            assert!(!layout.hidden, "{id} should be visible");
            assert!(
                !layout.clipped,
                "{id} should not be clipped: {:?}",
                layout.bounds
            );
            assert!(
                app.screen()
                    .layout(&format!("id:{id} >> {label}"))?
                    .is_some(),
                "{id} should show {label}"
            );
            Ok(layout.bounds)
        }

        fn node_bounds(app: &Headless, test_id: &str) -> Result<Bounds<Points>, String> {
            app.screen()
                .layout_nodes()
                .into_iter()
                .find(|node| node.test_id.as_deref() == Some(test_id))
                .map(|node| node.bounds)
                .ok_or_else(|| format!("missing layout node {test_id}"))
        }

        fn assert_unchanged(name: &str, before: Bounds<Points>, after: Bounds<Points>) {
            for (field, old, new) in [
                ("x", before.origin.x.0, after.origin.x.0),
                ("y", before.origin.y.0, after.origin.y.0),
                ("width", before.size.width.0, after.size.width.0),
                ("height", before.size.height.0, after.size.height.0),
            ] {
                assert!(
                    (old - new).abs() < 0.01,
                    "{name} {field} moved after scrolling the body: {before:?} -> {after:?}"
                );
            }
        }

        let mut config = EngineConfig::new(Root::of::<crate::App>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        let mut app = Headless::start(config).expect("desktop surface");
        app.wait_for("Open-DevEco")?;
        app.press("自定义")?;
        app.wait_for("外观与主题")?;
        app.press("Русский")?;
        app.wait_for("Оформление и тема")?;

        for scale in [1.0_f32, 1.5, 2.0] {
            app.set_environment("desktop zoom", |env| env.ui_scale = scale)?;
            app.press_key("mod+,")?;
            app.wait_for("id:settings-search")?;
            app.set_viewport(Size::new(Points(980.0), Points(750.0)))?;
            app.wait_for("Отмена")?;

            // Change a draft field so the unsaved notice shows in Russian.
            app.type_text("id:settings-search", "прокси")?;
            app.wait_for("id:prefs.proxy")?;
            app.type_text("id:prefs.proxy", "http://unsaved.invalid")?;
            app.clear("id:settings-search")?;
            app.type_text("id:settings-search", "тема")?;
            app.wait_for("id:appearance.zoom")?;
            app.clear("id:settings-search")?;
            app.wait_for("Несохранённые изменения настроек")?;

            // Shrink the focused Settings window to its 460pt minimum width.
            app.set_viewport(Size::new(Points(460.0), Points(480.0)))?;
            app.wait_for("id:settings-footer")?;
            app.wait_for("Несохранённые изменения настроек")?;

            let footer = app
                .screen()
                .layout("id:settings-footer")?
                .ok_or_else(|| "settings footer should have layout".to_owned())?;
            assert!(
                !footer.clipped,
                "settings footer clipped: {:?}",
                footer.bounds
            );
            assert!(
                footer.bounds.left() >= Points(-0.5)
                    && footer.bounds.right() <= Points(460.5)
                    && footer.bounds.bottom() <= Points(480.5),
                "settings footer exceeds narrow window at {scale}: {:?}",
                footer.bounds
            );

            let mut boxes = Vec::new();
            for (id, label) in [
                ("settings-cancel", "Отмена"),
                ("settings-apply", "Применить"),
                ("settings-ok", "ОК"),
            ] {
                let bounds = button_bounds(&app, id, label)?;
                assert!(
                    bounds.left() >= Points(-0.5)
                        && bounds.top() >= Points(-0.5)
                        && bounds.right() <= Points(460.5)
                        && bounds.bottom() <= Points(480.5),
                    "{id} exceeds 460x480 at {scale}: {bounds:?}"
                );
                assert!(
                    bounds.left() >= footer.bounds.left() - px(0.5)
                        && bounds.right() <= footer.bounds.right() + px(0.5)
                        && bounds.top() >= footer.bounds.top() - px(0.5)
                        && bounds.bottom() <= footer.bounds.bottom() + px(0.5),
                    "{id} leaves the footer at {scale}: {bounds:?} in {:?}",
                    footer.bounds
                );
                assert!(
                    bounds.size.width.0 + 0.5 >= 72.0 * scale
                        && bounds.size.height.0 + 0.5 >= 28.0 * scale,
                    "{id} lost its minimum size at {scale}: {bounds:?}"
                );
                assert!(
                    app.screen().enabled(&format!("id:{id}"))?,
                    "{id} should be enabled with unsaved changes at {scale}"
                );
                boxes.push(bounds);
            }
            for (index, first) in boxes.iter().enumerate() {
                for second in boxes.iter().skip(index + 1) {
                    let overlap_x = first.left() < second.right() && second.left() < first.right();
                    let overlap_y = first.top() < second.bottom() && second.top() < first.bottom();
                    assert!(
                        !(overlap_x && overlap_y),
                        "footer buttons overlap at {scale}: {first:?} {second:?}"
                    );
                }
            }

            let scroll = app
                .screen()
                .layout_nodes()
                .into_iter()
                .find(|node| node.test_id.as_deref() == Some("settings-page-scroll"))
                .ok_or_else(|| "settings page should scroll".to_owned())?;
            let content_height = scroll
                .scroll
                .as_ref()
                .and_then(|scroll| scroll.content_size)
                .map(|size| size.height)
                .ok_or_else(|| "settings page should report content size".to_owned())?;
            assert!(
                content_height > scroll.bounds.size.height,
                "settings page should overflow at {scale}: {content_height:?} vs {:?}",
                scroll.bounds.size
            );
            assert!(
                scroll.bounds.bottom() <= footer.bounds.top() + px(0.5),
                "footer should sit below the scrolling body at {scale}: {:?} {:?}",
                scroll.bounds,
                footer.bounds
            );

            let footer_before = footer.bounds;
            let buttons_before = boxes.clone();
            let zoom_before = node_bounds(&app, "appearance.zoom")?;
            app.scroll("id:settings-page-scroll", px(4000.0))?;
            let zoom_after = node_bounds(&app, "appearance.zoom")?;
            assert!(
                zoom_after.origin.y + px(1.0) <= zoom_before.origin.y,
                "body did not scroll at {scale}: {zoom_before:?} -> {zoom_after:?}"
            );
            let footer_after = app
                .screen()
                .layout("id:settings-footer")?
                .ok_or_else(|| "settings footer should remain after scrolling".to_owned())?;
            assert_unchanged("footer", footer_before, footer_after.bounds);
            for ((id, label), before) in [
                ("settings-cancel", "Отмена"),
                ("settings-apply", "Применить"),
                ("settings-ok", "ОК"),
            ]
            .into_iter()
            .zip(buttons_before)
            {
                assert_unchanged(id, before, button_bounds(&app, id, label)?);
            }

            app.press("id:settings-cancel")?;
            app.wait_for_gone("id:settings-footer", std::time::Duration::from_secs(1))?;
            assert_eq!(app.window_ids()?, ["main"]);
            app.set_viewport(Size::new(Points(1120.0), Points(800.0)))?;
        }

        // Restore the shared UI language for the other tests in this binary.
        app.set_environment("desktop zoom", |env| env.ui_scale = 1.0)?;
        app.set_viewport(Size::new(Points(1120.0), Points(800.0)))?;
        app.wait_for("简体中文")?;
        app.press("简体中文")?;
        app.wait_for("外观与主题")?;
        Ok(())
    }

    fn wait_span_font(app: &mut Headless, selector: &str, expected: f32) -> Result<(), String> {
        app.wait_until(
            &format!("`{selector}` at {expected}pt"),
            std::time::Duration::from_secs(2),
            |screen| {
                screen
                    .span_style(selector)
                    .is_ok_and(|style| (style.font_size.0 - expected).abs() < 0.1)
            },
        )
    }

    #[test]
    fn interface_font_size_reflows_settings_and_keeps_editor_preview_independent()
    -> Result<(), String> {
        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(px(1120.), px(800.)),
            ..EngineConfig::new(Root::of::<crate::App>())
        })
        .expect("settings");
        app.wait_for("Open-DevEco")?;
        app.press_key("mod+,")?;
        app.wait_for("id:settings-search")?;
        app.type_text("id:settings-search", "Zoom IDE")?;
        app.wait_for("id:appearance.font_size")?;

        app.press("id:appearance.font_size")?;
        app.wait_for("72")?;
        app.press("28")?;
        app.wait_for_gone("72", std::time::Duration::from_secs(1))?;
        app.wait_for("28")?;
        app.press("id:settings-apply")?;

        // Chrome text follows the interface size command...
        wait_span_font(&mut app, "text:/UI font size|界面字号/", 27.)?;
        // Reveal the font-size control inside the scrolling body after the
        // larger interface font makes the stacked footer taller.
        reveal_in_scroll(
            &mut app,
            "id:settings-page-scroll",
            "id:appearance.font_size",
        )?;
        // ...and the appearance rows reflow without clipping or overlap.
        let bounds = |id: &str| -> Result<nsh_core::geometry::Bounds<Points>, String> {
            let layout = app
                .screen()
                .layout(&format!("id:{id}"))?
                .ok_or_else(|| format!("missing layout for {id}"))?;
            assert!(!layout.clipped, "{id} clipped: {:?}", layout.bounds);
            Ok(layout.bounds)
        };
        let zoom = bounds("appearance.zoom")?;
        let family = bounds("appearance.font_family")?;
        let size = bounds("appearance.font_size")?;
        assert!(zoom.size.height >= px(27.), "{zoom:?}");
        assert!(family.size.height >= px(27.), "{family:?}");
        assert!(size.size.height >= px(27.), "{size:?}");
        assert!(
            zoom.bottom() <= family.top() + px(0.5),
            "{zoom:?} {family:?}"
        );
        assert!(
            family.bottom() <= size.top() + px(0.5),
            "{family:?} {size:?}"
        );
        let footer = app
            .screen()
            .layout("id:settings-footer")?
            .ok_or_else(|| "missing settings footer".to_owned())?;
        assert!(!footer.clipped, "footer clipped: {:?}", footer.bounds);
        for id in ["settings-cancel", "settings-apply", "settings-ok"] {
            let button = bounds(id)?;
            assert!(
                button.left() >= footer.bounds.left() - px(0.5)
                    && button.right() <= footer.bounds.right() + px(0.5)
                    && button.bottom() <= footer.bounds.bottom() + px(0.5),
                "{id} leaves the footer: {button:?} in {:?}",
                footer.bounds
            );
        }

        // The Editor > Font preview keeps the editor typography and updates
        // live from the draft even while UI text is twice its size.
        app.clear("id:settings-search")?;
        app.type_text("id:settings-search", "editor font size")?;
        app.wait_for("id:font-preview")?;
        app.wait_for("text:/const message/")?;
        wait_span_font(&mut app, "text:/const message/", 14.)?;
        let preview = app.screen().span_style("text:/const message/")?;
        assert!(
            (preview.line_height.0 - 21.).abs() < 0.1,
            "preview line height: {:?}",
            preview.line_height
        );
        wait_span_font(&mut app, "text:/Font family|字体系列/", 27.)?;
        app.press("id:prefs.size")?;
        app.wait_for("48")?;
        app.press("16")?;
        app.wait_for_gone("48", std::time::Duration::from_secs(1))?;
        wait_span_font(&mut app, "text:/const message/", 16.)?;
        app.wait_until(
            "live preview line height",
            std::time::Duration::from_secs(2),
            |screen| {
                screen
                    .span_style("text:/const message/")
                    .is_ok_and(|style| (style.line_height.0 - 24.).abs() < 0.1)
            },
        )?;
        // Changing the editor draft did not change the UI font size.
        assert!(
            (app.screen()
                .span_style("text:/Font family|字体系列/")?
                .font_size
                .0
                - 27.)
                .abs()
                < 0.1
        );

        // Cancel discards the editor draft but keeps the applied UI size.
        app.press("id:settings-cancel")?;
        app.wait_for_gone("id:settings-footer", std::time::Duration::from_secs(1))?;
        app.press_key("mod+,")?;
        app.wait_for("id:settings-search")?;
        app.type_text("id:settings-search", "Zoom IDE")?;
        app.wait_for("id:appearance.font_size")?;
        let combo = app
            .screen()
            .accessibility(Some("id:appearance.font_size"))?
            .ok_or_else(|| "missing interface font size control".to_owned())?;
        assert!(
            combo.name.contains("28"),
            "persisted size: {:?}",
            combo.name
        );

        app.clear("id:settings-search")?;
        app.type_text("id:settings-search", "editor font size")?;
        app.wait_for("id:font-preview")?;
        app.wait_for("text:/const message/")?;
        wait_span_font(&mut app, "text:/const message/", 14.)?;

        // Restore the default interface font size for the shared test app.
        app.clear("id:settings-search")?;
        app.type_text("id:settings-search", "Zoom IDE")?;
        app.wait_for("id:appearance.font_size")?;
        app.press("id:appearance.font_size")?;
        app.wait_for("72")?;
        app.press("14")?;
        app.wait_for_gone("72", std::time::Duration::from_secs(1))?;
        app.press("id:settings-ok")?;
        app.wait_for_gone("id:settings-footer", std::time::Duration::from_secs(1))?;
        Ok(())
    }

    #[test]
    fn appearance_cancels_and_applies_zoom_independently() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(px(1120.), px(800.)),
            ..EngineConfig::new(Root::of::<crate::App>())
        })
        .expect("settings");
        app.wait_for("Open-DevEco")?;
        app.press_key("mod+,")?;
        app.wait_for("id:settings-search")?;
        app.type_text("id:settings-search", "Zoom IDE")?;
        app.wait_for("id:appearance.zoom")?;
        // The selected value is also a menu item. Wait for the popup to
        // leave the hit-test tree before checking the trigger or the footer.
        let choose = |app: &mut Headless, value: &str| -> Result<(), String> {
            app.press("id:appearance.zoom")?;
            app.wait_for("80%")?;
            app.press(value)?;
            app.wait_for_gone("80%", std::time::Duration::from_secs(1))?;
            app.wait_for(value)
        };
        choose(&mut app, "150%")?;
        choose(&mut app, "100%")?;
        choose(&mut app, "125%")?;
        app.press("取消")?;
        app.press_key("mod+,")?;
        app.wait_for("100%")?;
        choose(&mut app, "125%")?;
        app.press("id:settings-ok")?;
        app.press("自定义")?;
        app.wait_for("125%")?;
        app.press_key("ctrl+alt+0")?;
        app.wait_for("100%")
    }

    #[test]
    fn search_edits_stay_in_the_dialog_until_applied() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(px(1120.), px(800.)),
            ..EngineConfig::new(Root::of::<crate::App>())
        })
        .expect("settings");
        app.wait_for("Open-DevEco")?;
        app.press_key("mod+,")?;
        app.wait_for("id:settings-search")?;
        app.type_text("id:settings-search", "ollama")?;
        app.wait_for("id:ai.endpoint")?;
        app.clear("id:settings-search")?;
        app.type_text("id:settings-search", "字号")?;
        app.wait_for("id:prefs.family")?;
        app.type_text("id:prefs.family", "CancelFont")?;
        app.clear("id:settings-search")?;
        app.press("id:mcp.tools")?;
        app.wait_for("id:prefs.terminal")?;
        app.press("id:prefs.terminal")?;
        app.wait_for("id:prefs-env-name")?;
        app.type_text("id:prefs-env-name", "IDE_TEST_FLAG")?;
        app.type_text("id:prefs-env-value", "1")?;
        app.press("添加或更新")?;
        app.wait_for("IDE_TEST_FLAG")?;
        app.press("id:prefs.font")?;
        app.wait_for("CancelFont")?;
        app.press("取消")?;
        app.press_key("mod+,")?;
        app.wait_for("id:settings-search")?;
        app.type_text("id:settings-search", "terminal")?;
        app.wait_for("id:prefs-env-name")?;
        assert!(app.screen().layout("IDE_TEST_FLAG")?.is_none());
        app.type_text("id:prefs-env-name", "COMMITTED_FLAG")?;
        app.type_text("id:prefs-env-value", "2")?;
        app.press("添加或更新")?;
        app.press("应用")?;
        app.wait_for("COMMITTED_FLAG")?;
        app.press("取消")?;
        app.press_key("mod+,")?;
        app.wait_for("id:mcp.tools")?;
        app.press("id:mcp.tools")?;
        app.wait_for("id:prefs.terminal")?;
        app.press("id:prefs.terminal")?;
        app.wait_for("COMMITTED_FLAG")?;
        app.press("删除")?;
        app.press("确定")
    }

    #[test]
    fn settings_window_renders_all_fields_browse_buttons_and_scrolls_on_small_viewport()
    -> Result<(), String> {
        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(Points(840.0), Points(560.0)),
            ..EngineConfig::new(Root::of::<crate::App>())
        })
        .expect("headless app should start");

        app.wait_for("Open-DevEco")?;
        app.press("自定义")?;
        app.press("id:customize.all_settings")?;
        app.press("id:prefs.build")?;
        app.press("id:welcome.toolchain_title")?;

        app.wait_for("设置")?;
        app.wait_for("SDK 与构建工具链")?;
        app.wait_for("设备通信与运行时环境")?;
        app.wait_for("SDK 根目录")?;
        app.wait_for("arkdown")?;
        app.wait_for("hdc")?;
        app.wait_for("Node.js")?;
        app.wait_for("JAVA_HOME")?;
        app.wait_for("浏览…")?;
        app.wait_for("自动探测")?;
        app.wait_for("确定")?;

        // Verify the scrollable body and window controls fit cleanly inside 840x560.
        let save_btn = app
            .screen()
            .layout("确定")?
            .ok_or_else(|| "确定 button should have layout".to_owned())?;
        assert!(
            save_btn.bounds.origin.y + save_btn.bounds.size.height <= Points(560.0),
            "footer Save button should not overflow 560pt viewport: {:?}",
            save_btn.bounds
        );

        let title = app
            .screen()
            .layout("设置")?
            .ok_or_else(|| "window title should have layout".to_owned())?;
        assert!(
            title.bounds.origin.y >= Points(0.0),
            "window header should not overflow top of 560pt viewport: {:?}",
            title.bounds
        );

        // Verify all 7 Browse buttons exist with non-zero layout bounds.
        for field in [
            "SDK 根目录 - 浏览…",
            "arkdown - 浏览…",
            "hdc - 浏览…",
            "Node.js - 浏览…",
            "JAVA_HOME - 浏览…",
            "Rust 原生构建 - 浏览…",
            "Hvigor - 浏览…",
        ] {
            let layout = app
                .screen()
                .layout(field)?
                .ok_or_else(|| format!("browse button '{field}' should exist"))?;
            assert!(
                layout.bounds.size.width > Points(0.0) && layout.bounds.size.height > Points(0.0),
                "browse button '{field}' should have non-zero bounds: {:?}",
                layout.bounds
            );
        }

        // Verify scroll container has bounded height inside 840x560 viewport (prevents overflow).
        let modal_scroll = app
            .screen()
            .layout_nodes()
            .into_iter()
            .find(|n| n.scroll.is_some() && n.bounds.size.width >= Points(500.0))
            .ok_or_else(|| "settings window should contain a scrollable body".to_owned())?;
        assert!(
            modal_scroll.bounds.size.height > Points(120.0)
                && modal_scroll.bounds.origin.y + modal_scroll.bounds.size.height <= Points(560.0),
            "settings scroll body should stay bounded inside 560pt height: {:?}",
            modal_scroll.bounds
        );

        // Verify folder picker updates draft SDK path and status badge.
        let temp_dir = std::env::temp_dir().join("open_deveco_settings_test_sdk");
        let _ = std::fs::create_dir_all(&temp_dir);
        let dummy_arkdown = temp_dir.join("arkdown");
        let _ = std::fs::write(&dummy_arkdown, b"#!/bin/sh\n");

        app.on_pick_paths(vec![temp_dir.clone()])?;
        app.press("SDK 根目录 - 浏览…")?;
        app.wait_for("已就绪")?;
        assert!(
            app.screen().file_requests().iter().any(|req| {
                matches!(
                    req,
                    FileRequest::OpenDialog(d) if d.kind == OpenDialogKind::Folders
                )
            }),
            "SDK browse should open folder picker: {:?}",
            app.screen().file_requests()
        );

        // Verify file picker updates draft arkdown path with OpenDialog::files().
        app.on_pick_paths(vec![dummy_arkdown.clone()])?;
        app.press("arkdown - 浏览…")?;
        app.wait_for("2/2")?;
        app.press("id:plugins.title")?;
        app.wait_for("已安装的插件")?;
        app.wait_for("设置有未保存的更改")?;
        app.press("id:welcome.toolchain_title")?;
        app.wait_for("2/2")?;
        assert!(
            app.screen().file_requests().iter().any(|req| {
                matches!(
                    req,
                    FileRequest::OpenDialog(d) if d.kind == OpenDialogKind::Files
                )
            }),
            "arkdown browse should open file picker: {:?}",
            app.screen().file_requests()
        );

        // Scroll down inside window and verify JAVA_HOME folder picker works as well.
        let _ = app.scroll("JAVA_HOME - 浏览…", Points(260.0));
        let before_count = app.screen().file_requests().len();
        app.on_pick_paths(vec![temp_dir.clone()])?;
        app.press("JAVA_HOME - 浏览…")?;
        app.wait_for("1/5")?;
        let after_reqs = app.screen().file_requests();
        assert!(
            after_reqs.len() > before_count
                && matches!(
                    after_reqs.last(),
                    Some(FileRequest::OpenDialog(d)) if d.kind == OpenDialogKind::Folders
                ),
            "JAVA_HOME browse should open folder picker: {:?}",
            after_reqs
        );

        // The Rust and Hvigor tools contribute to the runtime group only.
        for (button, badge) in [("Rust 原生构建 - 浏览…", "2/5"), ("Hvigor - 浏览…", "3/5")]
        {
            app.on_pick_paths(vec![dummy_arkdown.clone()])?;
            app.press(button)?;
            app.wait_for(badge)?;
            app.wait_for("2/2")?;
        }

        // Verify Auto Detect button runs cleanly.
        app.press("自动探测")?;

        let _ = std::fs::remove_dir_all(&temp_dir);

        // Verify path validation helper semantics.
        let existing_dir = std::env::temp_dir();
        assert_eq!(
            validate_path(PathPickerKind::Folder, &existing_dir.display().to_string()),
            PathValidation::Ready
        );
        assert_eq!(
            validate_path(PathPickerKind::Folder, "/definitely/nonexistent/sdk/path"),
            PathValidation::Missing
        );
        assert_eq!(
            validate_path(PathPickerKind::File, "open-deveco-no-such-tool"),
            PathValidation::Missing
        );
        assert_eq!(
            validate_path(PathPickerKind::File, ""),
            PathValidation::Empty
        );

        app.press("取消")?;
        Ok(())
    }

    #[test]
    fn sdk_manager_page_renders_and_reports_missing_project_sdk() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(Points(900.0), Points(630.0)),
            ..EngineConfig::new(Root::of::<crate::App>())
        })
        .expect("headless app should start");
        let installed = Vec::new();
        let project = open_deveco_core::ProjectInfo {
            arkui_x: None,
            name: "Demo".into(),
            root: std::path::PathBuf::from("/tmp/demo"),
            bundle_name: None,
            modules: vec![open_deveco_core::ModuleInfo {
                name: "entry".into(),
                kind: open_deveco_core::ModuleKind::Entry,
                root: std::path::PathBuf::from("/tmp/demo/entry"),
                targets: vec![open_deveco_core::ModuleTargetInfo {
                    name: "default".into(),
                    apply_to_products: vec![],
                }],
                abilities: Vec::new(),
                device_types: Vec::new(),
            }],
            products: vec![open_deveco_core::ProductInfo {
                name: "default".into(),
                compile_sdk_version: Some("5.0.0(12)".into()),
                ..Default::default()
            }],
            build_modes: Vec::new(),
        };
        let missing = store::missing_sdk_version_for_project(&project, "default", &installed)
            .expect("missing SDK should be detected");
        assert_eq!(missing, "5.0.0(12)");
        let installed = |api: &str| open_deveco_core::SdkInstalledVersion {
            api_version: api.into(),
            root: Default::default(),
            components: Vec::new(),
            disk_size_bytes: 0,
        };
        assert!(
            store::missing_sdk_version_for_project(&project, "default", &[installed("API120")])
                .is_some()
        );
        assert!(
            store::missing_sdk_version_for_project(&project, "default", &[installed("5.0.0(12)")])
                .is_none()
        );
        app.wait_for("Open-DevEco")?;
        app.press("自定义")?;
        app.press("id:menu.sdk_manager")?;
        app.wait_for("SDK 来源与安装目录")?;
        app.wait_for("拉取在线清单")?;
        app.wait_for("已安装的 API 版本")?;
        app.wait_for("在线组件包")?;
        app.press("取消")?;
        Ok(())
    }

    #[test]
    fn sdk_manager_updates_packages_selection_progress_and_installed_reactively()
    -> Result<(), String> {
        use open_deveco_core::{
            AppServices, CoreResult, SdkComponentKind, SdkDownloadProgress, SdkDownloadStage,
            SdkInstalledVersion, SdkPackageInfo, SdkService,
        };
        use std::path::{Path, PathBuf};
        use std::sync::{
            Arc, Mutex,
            atomic::{AtomicBool, Ordering},
        };

        fn mock_sdk_root() -> PathBuf {
            PathBuf::from(if cfg!(windows) {
                "C:/mock-sdk"
            } else {
                "/tmp/mock-sdk"
            })
        }

        struct MockSdk {
            config: Mutex<open_deveco_core::SdkManagerConfig>,
            first_manifest: AtomicBool,
            release_manifest: (Mutex<bool>, std::sync::Condvar),
            installed: Mutex<Vec<SdkInstalledVersion>>,
            packages: Vec<SdkPackageInfo>,
            cancel_called: AtomicBool,
            release_install: Arc<(Mutex<bool>, std::sync::Condvar)>,
        }
        impl SdkService for MockSdk {
            fn name(&self) -> &'static str {
                "mock-sdk"
            }
            fn load_sdk_manager_config(&self) -> CoreResult<open_deveco_core::SdkManagerConfig> {
                Ok(self.config.lock().unwrap().clone())
            }
            fn save_sdk_manager_config(
                &self,
                config: &open_deveco_core::SdkManagerConfig,
            ) -> CoreResult<()> {
                *self.config.lock().unwrap() = config.clone();
                Ok(())
            }
            fn scan_installed_versions(
                &self,
                _sdk_root: &Path,
            ) -> CoreResult<Vec<SdkInstalledVersion>> {
                Ok(self.installed.lock().unwrap().clone())
            }
            fn list_sdk_packages(
                &self,
                _sdk_root: &Path,
                _mirror_url: Option<&str>,
                proxy_url: Option<&str>,
            ) -> CoreResult<Vec<SdkPackageInfo>> {
                assert!(proxy_url.is_none(), "cleared Network proxy was restored");
                let (lock, cv) = &self.release_manifest;
                let ready = lock.lock().unwrap();
                if self.first_manifest.swap(false, Ordering::AcqRel) {
                    let _released = cv
                        .wait_timeout_while(ready, std::time::Duration::from_secs(8), |ready| {
                            !*ready
                        })
                        .unwrap();
                    return Err(open_deveco_core::CoreError::InvalidInput("offline".into()));
                }
                Ok(self.packages.clone())
            }
            fn offline_sdk_package(
                &self,
                archive: &Path,
                api_version: &str,
                component: SdkComponentKind,
            ) -> CoreResult<SdkPackageInfo> {
                assert_eq!(archive, mock_sdk_root().join("offline.tar.gz"));
                assert_eq!(api_version, "API14");
                assert_eq!(component, SdkComponentKind::Ets);
                Ok(SdkPackageInfo {
                    name: "offline.tar.gz".into(),
                    size_bytes: 1_250_000_000,
                    ..self.packages[0].clone()
                })
            }

            fn install_sdk_packages(
                &self,
                sdk_root: &Path,
                packages: &[SdkPackageInfo],
                _mirror_url: Option<&str>,
                proxy_url: Option<&str>,
                progress: &(dyn Fn(SdkDownloadProgress) + Send + Sync),
                cancelled: &(dyn Fn() -> bool + Send + Sync),
            ) -> CoreResult<Vec<SdkInstalledVersion>> {
                assert_eq!(sdk_root, mock_sdk_root());
                assert_eq!(packages, &self.packages[..1]);
                assert!(proxy_url.is_none());
                progress(SdkDownloadProgress {
                    package_name: packages[0].name.clone(),
                    downloaded_bytes: 1024,
                    total_bytes: 2048,
                    stage: SdkDownloadStage::Downloading,
                    message: None,
                });
                let (lock, cv) = &*self.release_install;
                let ready = lock.lock().unwrap();
                let _released = cv
                    .wait_timeout_while(ready, std::time::Duration::from_secs(8), |ready| !*ready)
                    .unwrap();
                if cancelled() {
                    return Err(open_deveco_core::CoreError::InvalidInput(
                        "cancelled".into(),
                    ));
                }
                let mut installed = self.installed.lock().unwrap();
                installed.push(SdkInstalledVersion {
                    api_version: "API14".into(),
                    root: sdk_root.join("API14"),
                    components: vec![SdkComponentKind::Ets],
                    disk_size_bytes: 100,
                });
                Ok(installed.clone())
            }
            fn uninstall_sdk_package(
                &self,
                _sdk_root: &Path,
                api_version: &str,
                _component: Option<&str>,
            ) -> CoreResult<()> {
                self.installed
                    .lock()
                    .unwrap()
                    .retain(|v| v.api_version != api_version);
                Ok(())
            }
            fn cancel_sdk_task(&self) -> CoreResult<()> {
                self.cancel_called.store(true, Ordering::Release);
                Ok(())
            }
        }
        struct RestoreServices(AppServices);
        impl Drop for RestoreServices {
            fn drop(&mut self) {
                crate::services::set_app_services(self.0.clone());
            }
        }

        let release = Arc::new((Mutex::new(false), std::sync::Condvar::new()));
        let ets = SdkPackageInfo {
            api_version: "API14".into(),
            component: SdkComponentKind::Ets,
            name: "ets-linux-x64-14.zip".into(),
            version: "5.0.2".into(),
            platform: "linux".into(),
            size_bytes: 100,
            sha256: "0".repeat(64),
            url: "https://example.invalid/ets.zip".into(),
            installed: false,
            installed_version: None,
            update_available: false,
            installed_path: None,
            disk_size_bytes: 0,
        };
        let native = SdkPackageInfo {
            component: SdkComponentKind::Native,
            name: "native-linux-x64-14.zip".into(),
            ..ets.clone()
        };
        let mock = Arc::new(MockSdk {
            config: Mutex::new(open_deveco_core::SdkManagerConfig {
                install_dir: Some(mock_sdk_root().display().to_string()),
                mirror_url: Some("https://mirror.invalid".into()),
                proxy_url: Some("http://legacy.invalid".into()),
                ..Default::default()
            }),
            first_manifest: AtomicBool::new(true),
            release_manifest: (Mutex::new(false), std::sync::Condvar::new()),
            installed: Mutex::new(Vec::new()),
            packages: vec![ets, native],
            cancel_called: AtomicBool::new(false),
            release_install: release.clone(),
        });
        let original = crate::services::app_services();
        let _restore = RestoreServices(original.clone());
        crate::services::set_app_services(AppServices {
            sdk: mock.clone(),
            ..original
        });

        #[component]
        fn SdkHarness() -> impl IntoElement {
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            crate::plugins::initialize();
            store::open_preferences();
            assert_eq!(
                store::draft_pref(|p| p.http_proxy.clone()),
                "http://legacy.invalid"
            );
            // Apply a clear in Network before opening SDK Manager for the first time.
            store::edit_pref(|prefs| prefs.http_proxy.clear());
            store::apply_toolchain_draft();
            store::open_sdk_manager();
            assert!(!store::settings_changed());
            store::set_draft_node_path("unapplied/node".into());
            scroll().size_full().child(
                view()
                    .w_full()
                    .flex_col()
                    .p_4()
                    .child(text(|| format!("Node: {}", store::draft_node_path())))
                    .child(sdk_manager(signal(String::new()))),
            )
        }

        let mut config = EngineConfig::new(nsh_testing::windowed_root::<SdkHarness>());
        config.viewport = Size::new(Points(1000.0), Points(1150.0));
        let mut app = Headless::start(config).expect("sdk harness should start");

        // Welcome has no workspace polling timer. A manifest cannot be cancelled.
        app.wait_for("Fetch Manifest")?;
        {
            let config = mock.config.lock().unwrap();
            assert_eq!(config.proxy_url, None);
            assert_eq!(config.mirror_url.as_deref(), Some("https://mirror.invalid"));
        }
        app.press("Fetch Manifest")?;
        app.wait_for("Fetching SDK manifest…")?;
        assert!(!app.screen().enabled("Fetch Manifest")?);
        assert!(!app.screen().enabled("Refresh Installed")?);
        assert_eq!(app.screen().count("Cancel Task")?, 0);
        {
            let (lock, cv) = &mock.release_manifest;
            *lock.lock().unwrap() = true;
            cv.notify_all();
        }
        app.wait_for("id:sdk-message")?;
        assert!(
            app.screen()
                .texts()
                .iter()
                .any(|text| text.contains("Could not fetch the SDK manifest")
                    && text.contains("offline"))
        );
        assert!(app.screen().enabled("Fetch Manifest")?);
        app.press("Fetch Manifest")?;
        app.wait_for("ets-linux-x64-14.zip")?;
        app.wait_for("native-linux-x64-14.zip")?;
        app.wait_for("API14")?;

        // This SDK directory comes from SDK Manager, not the Toolchains draft.
        app.press("id:sdk-location-edit")?;
        app.clear("id:sdk-location-input")?;
        assert_eq!(app.screen().input_text("id:sdk-location-input")?, Some(""));
        assert!(!app.screen().enabled("id:sdk-offline")?);
        assert_eq!(app.screen().count("id:sdk-pkg:ets-linux-x64-14.zip")?, 0);
        app.type_text(
            "id:sdk-location-input",
            &mock_sdk_root().display().to_string(),
        )?;
        app.press("id:sdk-location-done")?;
        app.wait_for("id:sdk-pkg:ets-linux-x64-14.zip")?;

        // Switching channels and folding a group do not mutate the install set.
        app.press("HarmonyOS SDK")?;
        app.wait_for("No HarmonyOS SDK found at this location.")?;
        assert_eq!(app.screen().count("id:sdk-review")?, 0);
        app.press("OpenHarmony SDK")?;
        app.press("SDK Tools")?;
        app.wait_for("No components on this tab.")?;
        app.press("SDK Platforms")?;
        app.press("id:sdk-toggle-API14")?;
        assert_eq!(app.screen().count("id:sdk-pkg:ets-linux-x64-14.zip")?, 0);
        app.press("id:sdk-toggle-API14")?;
        app.wait_for("id:sdk-pkg:ets-linux-x64-14.zip")?;
        app.press("Show Package Details")?;
        assert_eq!(app.screen().count("id:sdk-toggle-API14")?, 0);
        app.press("Show Package Details")?;

        // Import only inspects the selected file. The review can be abandoned
        // without starting a download, changing the selection or accepting terms.
        app.press("id:sdk-offline")?;
        app.type_text(
            "id:sdk-archive",
            &mock_sdk_root().join("offline.tar.gz").display().to_string(),
        )?;
        app.type_text("id:sdk-api", "../bad")?;
        assert!(!app.screen().enabled("id:sdk-import-next")?);
        app.clear("id:sdk-api")?;
        app.type_text("id:sdk-api", "14")?;
        app.press("id:sdk-component")?;
        app.press("ArkTS (ets)")?;
        app.press("id:sdk-import-next")?;
        app.wait_for("id:sdk-setup")?;
        app.wait_for("offline.tar.gz")?;
        app.press("id:sdk-cancel-setup")?;
        app.press("id:sdk-cancel-no")?;
        app.wait_for("id:sdk-setup")?;
        app.press("id:sdk-cancel-setup")?;
        app.press("id:sdk-cancel-yes")?;
        assert_eq!(app.screen().count("id:sdk-setup")?, 0);

        // 2. Clicking a package row toggles selection reactively.
        assert!(!app.screen().selected("id:sdk-pkg:ets-linux-x64-14.zip")?);
        app.press("id:sdk-pkg:ets-linux-x64-14.zip")?;
        app.wait_for("id:sdk-pkg:ets-linux-x64-14.zip")?;
        assert!(app.screen().selected("id:sdk-pkg:ets-linux-x64-14.zip")?);

        // 3. Install updates progress bar width > 0 and calls backend cancel.
        app.press("Install Selected / Missing")?;
        app.wait_for("id:sdk-setup")?;
        assert!(!app.screen().enabled("id:sdk-finish")?);
        app.press("id:sdk-next")?;
        assert!(!app.screen().enabled("id:sdk-finish")?);
        app.press("id:sdk-accept")?;
        assert!(app.screen().enabled("id:sdk-finish")?);
        app.press("id:sdk-previous")?;
        app.press("id:sdk-next")?;
        assert!(!app.screen().enabled("id:sdk-finish")?);
        app.press("id:sdk-accept")?;
        app.press("id:sdk-finish")?;
        app.wait_for("ets-linux-x64-14.zip · Downloading · 1.0 KB / 2.0 KB")?;
        assert!(!app.screen().enabled("Install Selected / Missing")?);
        assert!(!app.screen().enabled("id:sdk-pkg:ets-linux-x64-14.zip")?);
        let fill_w = app
            .screen()
            .layout("id:sdk-progress-fill")?
            .unwrap()
            .bounds
            .size
            .width
            .0;
        assert!(
            fill_w > 0.0,
            "expected progress bar fill width > 0, got {fill_w}"
        );
        app.press("Cancel Task")?;
        assert!(mock.cancel_called.load(Ordering::Acquire));

        app.wait_for("Cancelling SDK task...")?;
        assert!(!app.screen().enabled("Cancel Task")?);
        // A cancelled install unlocks all actions and can be retried.
        {
            let (lock, cv) = &*release;
            *lock.lock().unwrap() = true;
            cv.notify_all();
        }
        app.wait_for("Task cancelled")?;
        app.press("Install Selected / Missing")?;
        app.press("id:sdk-next")?;
        app.press("id:sdk-accept")?;
        app.press("id:sdk-finish")?;
        app.wait_for("Uninstall Version")?;
        app.wait_for("1/2")?;
        app.wait_for("Node: unapplied/node")?;
        assert_eq!(app.screen().count("text:Not installed")?, 1);

        // 5. Uninstall refreshes installed list back to empty state in place.
        app.press("Uninstall Version")?;
        app.wait_for("id:sdk-remove-confirm")?;
        assert_eq!(mock.installed.lock().unwrap().len(), 1);
        app.press("id:sdk-remove-confirm")?;
        app.wait_for("No installed OpenHarmony API versions found. Click Refresh Installed to scan the SDK root again.")?;
        app.wait_for("0/2")?;
        assert_eq!(app.screen().count("text:Not installed")?, 2);
        Ok(())
    }

    #[component]
    fn PageRevertFixture() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::open_preferences();
        store::select_settings_page(SettingsPage::Font);
        view()
            .size_full()
            .flex_col()
            .child(
                view()
                    .flex_row()
                    .flex_wrap()
                    .gap_2()
                    .child(secondary_button("Go font", || {
                        store::select_settings_page(SettingsPage::Font)
                    }))
                    .child(secondary_button("Go templates", || {
                        store::select_settings_page(SettingsPage::LiveTemplates)
                    }))
                    .child(text(|| format!("Page {:?}", store::settings_page())))
                    .child(text(|| {
                        format!(
                            "Font draft [{}]",
                            store::draft_pref(|p| p.editor_font.clone())
                        )
                    }))
                    .child(text(|| {
                        format!(
                            "Fallback draft [{}]",
                            store::draft_pref(|p| p.fallback_font.clone())
                        )
                    }))
                    .child(text(|| {
                        format!(
                            "Applied fallback [{}]",
                            store::editor_pref(|p| p.fallback_font.clone())
                        )
                    }))
                    .child(secondary_button("Set missing fallback", || {
                        store::edit_pref(|p| p.fallback_font = "Missing Fallback".into());
                    }))
                    .child(text(|| {
                        format!(
                            "Draft weights {} {}",
                            store::draft_pref(|p| p.font_weight),
                            store::draft_pref(|p| p.bold_font_weight)
                        )
                    }))
                    .child(text(|| {
                        format!(
                            "Applied weights {} {}",
                            store::editor_pref(|p| p.font_weight),
                            store::editor_pref(|p| p.bold_font_weight)
                        )
                    }))
                    .child(text(|| {
                        format!(
                            "Draft templates {}",
                            store::draft_pref(|p| p.customization.live_templates.items.len())
                        )
                    }))
                    .child(text(|| {
                        format!(
                            "Applied templates {}",
                            store::editor_pref(|p| p.customization.live_templates.items.len())
                        )
                    }))
                    .child(text(|| {
                        if store::settings_changed() {
                            "Unsaved"
                        } else {
                            "Saved"
                        }
                    })),
            )
            .child(when(store::show_settings_modal, || {
                view()
                    .flex_1()
                    .min_h(px(0.))
                    .w_full()
                    .child(settings_window_content())
            }))
    }

    fn revert_fixture() -> Headless {
        Headless::start(EngineConfig {
            viewport: Size::new(px(1120.), px(900.)),
            ..EngineConfig::new(nsh_testing::windowed_root::<PageRevertFixture>())
        })
        .expect("page revert settings")
    }

    fn fallback_fixture() -> Headless {
        let scale = crate::InterfaceScale::default();
        scale.load_fonts(|| {
            ["JetBrains Mono", "Menlo", "PingFang SC"]
                .into_iter()
                .map(str::to_owned)
                .collect()
        });
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<PageRevertFixture>());
        config.context = config.context.clone().with(scale);
        config.viewport = Size::new(px(1120.), px(900.));
        Headless::start(config).expect("fallback font settings")
    }

    #[component]
    fn SettingsHistoryFixture() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::open_preferences();
        view().size_full().flex_col().child(
            view()
                .flex_1()
                .min_h(px(0.))
                .w_full()
                .child(settings_window_content()),
        )
    }

    fn history_fixture() -> Headless {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<SettingsHistoryFixture>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = Size::new(px(1120.), px(900.));
        Headless::start(config).expect("settings history fixture")
    }

    fn type_search_chars(app: &mut Headless, text: &str) -> Result<(), String> {
        for ch in text.chars() {
            app.type_text("id:settings-search", &ch.to_string())?;
        }
        Ok(())
    }

    #[test]
    fn settings_search_history_collapses_matches_and_restores_query_on_back_forward()
    -> Result<(), String> {
        let mut app = history_fixture();
        app.wait_for("id:settings-search")?;
        app.wait_for("id:appearance.font_size")?;
        assert!(app.screen().selected("id:settings.appearance")?);
        assert!(!app.screen().enabled("id:settings-back")?);

        type_search_chars(&mut app, "keymap")?;
        app.wait_for("id:keymap.page")?;
        app.wait_for_gone("id:settings.appearance", std::time::Duration::from_secs(1))?;
        assert_eq!(
            app.screen().input_text("id:settings-search")?,
            Some("keymap")
        );
        assert!(app.screen().selected("id:workbench.keymap")?);
        assert!(app.screen().enabled("id:settings-back")?);

        app.press("id:settings-back")?;
        app.wait_for("id:appearance.font_size")?;
        app.wait_for("id:settings.appearance")?;
        assert!(app.screen().selected("id:settings.appearance")?);
        assert_eq!(app.screen().input_text("id:settings-search")?, Some(""));
        assert!(app.screen().enabled("id:settings-forward")?);

        app.press("id:settings-forward")?;
        app.wait_for("id:keymap.page")?;
        app.wait_for_gone("id:settings.appearance", std::time::Duration::from_secs(1))?;
        assert_eq!(
            app.screen().input_text("id:settings-search")?,
            Some("keymap")
        );
        assert!(app.screen().selected("id:workbench.keymap")?);
        assert!(!app.screen().enabled("id:settings-forward")?);

        app.press("id:settings-back")?;
        app.wait_for("id:appearance.font_size")?;
        assert!(app.screen().selected("id:settings.appearance")?);
        assert_eq!(app.screen().input_text("id:settings-search")?, Some(""));
        Ok(())
    }

    #[test]
    fn settings_search_history_hvigor_restores_appearance_and_multi_step_entries()
    -> Result<(), String> {
        let mut app = history_fixture();
        app.wait_for("id:settings-search")?;
        app.wait_for("id:appearance.font_size")?;
        assert!(app.screen().selected("id:settings.appearance")?);

        type_search_chars(&mut app, "hvigor")?;
        let (detail, row) = ("Enable the Hvigor daemon", "id:settings_categories.hvigor");
        app.wait_for(detail)?;
        app.wait_for_gone("id:settings.appearance", std::time::Duration::from_secs(1))?;
        assert_eq!(
            app.screen().input_text("id:settings-search")?,
            Some("hvigor")
        );
        assert!(app.screen().selected(row)?);

        app.press("id:settings-back")?;
        app.wait_for("id:appearance.font_size")?;
        app.wait_for("id:settings.appearance")?;
        assert!(app.screen().selected("id:settings.appearance")?);
        assert_eq!(app.screen().input_text("id:settings-search")?, Some(""));

        app.press("id:settings-forward")?;
        app.wait_for(detail)?;
        app.wait_for_gone("id:settings.appearance", std::time::Duration::from_secs(1))?;
        assert_eq!(
            app.screen().input_text("id:settings-search")?,
            Some("hvigor")
        );
        assert!(app.screen().selected(row)?);

        // Starting a search after explicit navigation keeps both prior pages.
        app.press("id:settings-back")?;
        app.wait_for("id:appearance.font_size")?;
        app.press("id:workbench.keymap")?;
        app.wait_for("id:keymap.page")?;
        assert!(app.screen().selected("id:workbench.keymap")?);
        type_search_chars(&mut app, "hvigor")?;
        app.wait_for(detail)?;
        assert!(app.screen().selected(row)?);

        app.press("id:settings-back")?;
        app.wait_for("id:keymap.page")?;
        assert!(app.screen().selected("id:workbench.keymap")?);
        assert_eq!(app.screen().input_text("id:settings-search")?, Some(""));

        app.press("id:settings-back")?;
        app.wait_for("id:appearance.font_size")?;
        assert!(app.screen().selected("id:settings.appearance")?);
        assert_eq!(app.screen().input_text("id:settings-search")?, Some(""));

        app.press("id:settings-forward")?;
        app.wait_for("id:keymap.page")?;
        assert!(app.screen().selected("id:workbench.keymap")?);
        assert_eq!(app.screen().input_text("id:settings-search")?, Some(""));

        app.press("id:settings-forward")?;
        app.wait_for(detail)?;
        app.wait_for_gone("id:settings.appearance", std::time::Duration::from_secs(1))?;
        assert!(app.screen().selected(row)?);
        assert_eq!(
            app.screen().input_text("id:settings-search")?,
            Some("hvigor")
        );
        assert!(!app.screen().enabled("id:settings-forward")?);
        Ok(())
    }

    fn open_font_page(app: &mut Headless) -> Result<(), String> {
        app.press("id:prefs.editor")?;
        app.wait_for("id:prefs.font")?;
        app.press("id:prefs.font")?;
        app.wait_for("id:prefs.family")?;
        Ok(())
    }

    #[test]
    fn search_without_matches_shows_empty_content_and_restores_manual_page_and_draft()
    -> Result<(), String> {
        let mut app = history_fixture();
        app.wait_for("id:settings-search")?;
        app.wait_for("id:appearance.font_size")?;
        open_font_page(&mut app)?;
        assert!(app.screen().selected("id:prefs.font")?);
        app.type_text("id:prefs.family", "DraftFont")?;
        assert_eq!(
            app.screen().input_text("id:prefs.family")?,
            Some("DraftFont")
        );

        type_search_chars(&mut app, "nothingZZZ123")?;
        app.wait_for("id:settings-no-results")?;
        app.wait_for("id:settings-clear-filters")?;
        app.wait_for("id:settings-sidebar-no-results")?;
        assert!(app.screen().layout("id:prefs.family")?.is_none());
        assert!(app.screen().layout("id:appearance.font_size")?.is_none());
        assert_eq!(
            app.screen().input_text("id:settings-search")?,
            Some("nothingZZZ123")
        );

        app.press("id:settings-clear-filters")?;
        app.wait_for("id:prefs.family")?;
        assert!(app.screen().layout("id:settings-no-results")?.is_none());
        assert_eq!(app.screen().input_text("id:settings-search")?, Some(""));
        assert!(app.screen().selected("id:prefs.font")?);
        assert_eq!(
            app.screen().input_text("id:prefs.family")?,
            Some("DraftFont")
        );
        Ok(())
    }

    #[test]
    fn search_no_results_back_forward_restores_empty_state_and_manual_draft() -> Result<(), String>
    {
        let mut app = history_fixture();
        app.wait_for("id:settings-search")?;
        app.wait_for("id:appearance.font_size")?;
        open_font_page(&mut app)?;
        app.type_text("id:prefs.family", "DraftFont")?;

        type_search_chars(&mut app, "nothingZZZ123")?;
        app.wait_for("id:settings-no-results")?;
        app.press("id:settings-back")?;
        app.wait_for("id:prefs.family")?;
        assert!(app.screen().selected("id:prefs.font")?);
        assert_eq!(app.screen().input_text("id:settings-search")?, Some(""));
        assert_eq!(
            app.screen().input_text("id:prefs.family")?,
            Some("DraftFont")
        );

        app.press("id:settings-forward")?;
        app.wait_for("id:settings-no-results")?;
        assert_eq!(
            app.screen().input_text("id:settings-search")?,
            Some("nothingZZZ123")
        );
        assert!(app.screen().layout("id:prefs.family")?.is_none());

        app.press("id:settings-clear-filters")?;
        app.wait_for("id:prefs.family")?;
        assert!(app.screen().selected("id:prefs.font")?);
        assert_eq!(
            app.screen().input_text("id:prefs.family")?,
            Some("DraftFont")
        );
        assert!(app.screen().layout("id:settings-no-results")?.is_none());
        Ok(())
    }

    #[test]
    fn modified_only_without_matches_shows_empty_content_and_restores_manual_page()
    -> Result<(), String> {
        let mut app = history_fixture();
        app.wait_for("id:settings-search")?;
        app.wait_for("id:appearance.font_size")?;
        open_font_page(&mut app)?;
        assert!(app.screen().selected("id:prefs.font")?);

        app.press("id:settings-modified-filter")?;
        app.wait_for("id:settings-no-results")?;
        app.wait_for("id:settings-sidebar-no-results")?;
        assert!(app.screen().layout("id:prefs.family")?.is_none());
        assert!(app.screen().layout("id:settings.appearance")?.is_none());

        app.press("id:settings-clear-filters")?;
        app.wait_for("id:prefs.family")?;
        assert!(app.screen().layout("id:settings-no-results")?.is_none());
        assert!(app.screen().selected("id:prefs.font")?);
        Ok(())
    }

    #[test]
    fn modified_only_auto_selection_restores_manual_page_and_keeps_draft() -> Result<(), String> {
        let mut app = history_fixture();
        app.wait_for("id:settings-search")?;
        app.wait_for("id:appearance.font_size")?;
        open_font_page(&mut app)?;
        app.type_text("id:prefs.family", "DraftFont")?;
        app.press("id:settings.appearance")?;
        app.wait_for("id:appearance.font_size")?;
        assert!(app.screen().selected("id:settings.appearance")?);

        app.press("id:settings-modified-filter")?;
        app.wait_for("id:prefs.family")?;
        assert!(app.screen().selected("id:prefs.font")?);
        assert_eq!(
            app.screen().input_text("id:prefs.family")?,
            Some("DraftFont")
        );

        app.press("id:settings-modified-filter")?;
        app.wait_for("id:appearance.font_size")?;
        assert!(app.screen().selected("id:settings.appearance")?);
        assert!(app.screen().layout("id:prefs.family")?.is_none());
        app.press("id:prefs.font")?;
        app.wait_for("id:prefs.family")?;
        assert_eq!(
            app.screen().input_text("id:prefs.family")?,
            Some("DraftFont")
        );
        Ok(())
    }

    #[test]
    fn revert_changes_restores_only_the_active_page_and_keeps_drafts_and_history()
    -> Result<(), String> {
        let mut app = revert_fixture();
        app.wait_for("id:settings-search")?;
        app.wait_for("Page Font")?;
        app.wait_for("Applied templates 5")?;

        app.type_text("id:prefs.family", "RevertFont")?;
        app.wait_for("Font draft [RevertFont]")?;
        assert!(app.screen().layout("id:settings-revert")?.is_some());
        assert!(app.screen().enabled("id:settings-apply")?);

        app.press("Go templates")?;
        app.wait_for("Page LiveTemplates")?;
        app.wait_for("id:template-add")?;

        // Create a live template, then edit an applied one.
        app.press("id:template-add")?;
        app.wait_for("Draft templates 6")?;
        app.type_text("id:customization.abbreviation", "logx")?;
        app.type_text("id:customization.template_text", "log($END$)")?;
        app.press("text:/logd/")?;
        app.clear("id:customization.abbreviation")?;
        app.type_text("id:customization.abbreviation", "logdx")?;
        app.type_text("id:customization.description", "edited")?;
        app.wait_for("text:/logdx/")?;
        assert!(app.screen().layout("id:settings-revert")?.is_some());

        // Leave a forward history entry, then return to Live Templates.
        app.press("Go font")?;
        app.wait_for("Page Font")?;
        assert!(app.screen().enabled("id:settings-back")?);
        app.press("id:settings-back")?;
        app.wait_for("Page LiveTemplates")?;
        assert!(app.screen().enabled("id:settings-forward")?);

        app.press("id:settings-revert")?;
        app.wait_for("Draft templates 5")?;
        app.wait_for_gone("id:settings-revert", std::time::Duration::from_secs(1))?;
        app.wait_for("text:/logd/")?;
        app.wait_for_gone("text:/logx/", std::time::Duration::from_secs(1))?;
        app.wait_for_gone("text:/logdx/", std::time::Duration::from_secs(1))?;
        assert_eq!(
            app.screen().input_text("id:customization.abbreviation")?,
            Some("logd")
        );
        // The font draft and navigation history survive the page-local revert.
        app.wait_for("Font draft [RevertFont]")?;
        app.wait_for("Unsaved")?;
        assert!(app.screen().enabled("id:settings-apply")?);
        assert!(app.screen().enabled("id:settings-back")?);
        assert!(app.screen().enabled("id:settings-forward")?);

        app.press("id:settings-forward")?;
        app.wait_for("Page Font")?;
        app.wait_for("Font draft [RevertFont]")?;
        assert!(app.screen().layout("id:settings-revert")?.is_some());
        app.press("id:settings-revert")?;
        app.wait_for("Saved")?;
        app.wait_for("Font draft []")?;
        app.wait_for_gone("id:settings-revert", std::time::Duration::from_secs(1))?;
        assert_eq!(app.screen().input_text("id:prefs.family")?, Some(""));
        assert!(!app.screen().enabled("id:settings-apply")?);
        assert!(app.screen().enabled("id:settings-back")?);
        assert!(!app.screen().enabled("id:settings-forward")?);
        Ok(())
    }

    fn wait_preview_weights(app: &mut Headless, main: u16, bold: u16) -> Result<(), String> {
        app.wait_until(
            &format!("font preview weights {main}/{bold}"),
            std::time::Duration::from_secs(2),
            |screen| {
                screen
                    .span_style("id:font-preview-main >> text:/abcdefghijklmnopqrstuvwxyz/")
                    .is_ok_and(|style| style.font_weight == main)
                    && screen
                        .span_style("id:font-preview-bold >> text:/abcdefghijklmnopqrstuvwxyz/")
                        .is_ok_and(|style| style.font_weight == bold)
            },
        )
    }

    fn choose_weight(app: &mut Headless, selector: &str, option: &str) -> Result<(), String> {
        app.press(selector)?;
        app.wait_for(option)?;
        app.press(option)
    }

    fn wait_font_family(app: &mut Headless, selector: &str, expected: &str) -> Result<(), String> {
        app.wait_until(
            &format!("font family `{expected}` at {selector}"),
            std::time::Duration::from_secs(2),
            |screen| {
                screen.span_style(selector).is_ok_and(|style| {
                    style
                        .font_family
                        .is_some_and(|family| family.name().as_ref() == expected)
                })
            },
        )
    }

    #[test]
    fn fallback_font_previews_apply_clear_and_warn_when_unavailable() -> Result<(), String> {
        let mut app = fallback_fixture();
        app.wait_for("id:settings-search")?;
        app.wait_for("Page Font")?;
        app.press("id:prefs.typography.toggle")?;
        app.wait_for("id:prefs.fallback_font")?;
        app.wait_for("Fallback font")?;
        app.wait_for("text:/Used for characters and symbols/")?;
        wait_font_family(
            &mut app,
            "id:font-preview-mixed >> text:/中文/",
            "monospace",
        )?;

        app.type_text("id:prefs.family", "JetBrains Mono")?;
        wait_font_family(
            &mut app,
            "id:font-preview-mixed >> text:/中文/",
            "JetBrains Mono",
        )?;

        app.press("id:prefs.fallback_font")?;
        app.wait_for("PingFang SC")?;
        app.press("PingFang SC")?;
        app.wait_for("Fallback draft [PingFang SC]")?;
        wait_font_family(
            &mut app,
            "id:font-preview-mixed >> text:/中文/",
            "JetBrains Mono, PingFang SC",
        )?;
        wait_font_family(
            &mut app,
            "id:font-preview-code >> text:/const message/",
            "JetBrains Mono, PingFang SC",
        )?;

        // Choosing None clears the fallback and previews the primary alone.
        app.press("id:prefs.fallback_font")?;
        app.wait_for("None")?;
        app.press("None")?;
        app.wait_for("Fallback draft []")?;
        wait_font_family(
            &mut app,
            "id:font-preview-mixed >> text:/中文/",
            "JetBrains Mono",
        )?;

        // Apply persists the selected fallback for later editor surfaces.
        app.press("id:prefs.fallback_font")?;
        app.wait_for("PingFang SC")?;
        app.press("PingFang SC")?;
        app.wait_for("Fallback draft [PingFang SC]")?;
        app.press("id:settings-apply")?;
        app.wait_for("Applied fallback [PingFang SC]")?;
        app.wait_for("Saved")?;
        wait_font_family(
            &mut app,
            "id:font-preview-mixed >> text:/中文/",
            "JetBrains Mono, PingFang SC",
        )?;

        // An unavailable fallback warns but keeps the primary family first
        // in the stack so NSH skips the missing name and uses its platform
        // fallback.
        app.press("Set missing fallback")?;
        app.wait_for("Fallback draft [Missing Fallback]")?;
        app.wait_for("id:prefs.fallback_note")?;
        app.wait_for("text:/Fallback font Missing Fallback is unavailable/")?;
        wait_font_family(
            &mut app,
            "id:font-preview-mixed >> text:/中文/",
            "JetBrains Mono, Missing Fallback",
        )?;
        app.press("id:prefs.fallback_font")?;
        app.wait_for("None")?;
        app.press("None")?;
        app.wait_for("Fallback draft []")?;
        app.wait_for_gone("id:prefs.fallback_note", std::time::Duration::from_secs(1))?;
        wait_font_family(
            &mut app,
            "id:font-preview-mixed >> text:/中文/",
            "JetBrains Mono",
        )?;
        Ok(())
    }

    #[test]
    fn font_typography_disclosure_survives_navigation() -> Result<(), String> {
        let mut app = revert_fixture();
        app.wait_for("id:settings-search")?;
        app.wait_for("Page Font")?;
        app.wait_for("Show Typography Settings")?;
        assert!(app.screen().layout("id:prefs.main_weight")?.is_none());

        app.press("id:prefs.typography.toggle")?;
        app.wait_for("id:prefs.main_weight")?;
        app.wait_for("id:prefs.bold_weight")?;
        app.wait_for("Main weight")?;
        app.wait_for("Bold weight")?;

        app.press("Go templates")?;
        app.wait_for("Page LiveTemplates")?;
        app.press("Go font")?;
        app.wait_for("Page Font")?;
        app.wait_for("id:prefs.main_weight")?;
        assert!(app.screen().layout("id:prefs.bold_weight")?.is_some());

        app.press("id:prefs.typography.toggle")?;
        app.wait_for_gone("id:prefs.main_weight", std::time::Duration::from_secs(1))?;
        app.wait_for("Page Font")?;

        // History navigation also keeps the expanded section on the Font page.
        app.press("id:prefs.typography.toggle")?;
        app.wait_for("id:prefs.main_weight")?;
        app.press("Go templates")?;
        app.wait_for("Page LiveTemplates")?;
        app.press("id:settings-back")?;
        app.wait_for("Page Font")?;
        app.wait_for("id:prefs.main_weight")?;
        Ok(())
    }

    #[test]
    fn font_weights_update_previews_and_apply_cancel_revert_reversibly() -> Result<(), String> {
        let mut app = revert_fixture();
        app.wait_for("id:settings-search")?;
        app.wait_for("Page Font")?;
        app.wait_for("Draft weights 400 700")?;
        app.wait_for("Applied weights 400 700")?;
        wait_preview_weights(&mut app, 400, 700)?;

        app.press("id:prefs.typography.toggle")?;
        app.wait_for("id:prefs.main_weight")?;
        app.type_text("id:prefs.family", "JetBrains Mono")?;
        app.wait_for("Font draft [JetBrains Mono]")?;

        choose_weight(&mut app, "id:prefs.main_weight", "Light")?;
        app.wait_for("Draft weights 300 700")?;
        choose_weight(&mut app, "id:prefs.bold_weight", "Semi Bold")?;
        app.wait_for("Draft weights 300 600")?;
        wait_preview_weights(&mut app, 300, 600)?;
        assert_eq!(
            app.screen()
                .span_style("id:font-preview-code >> text:/const message/")?
                .font_weight,
            300
        );

        // Page Revert restores the saved font values and previews.
        app.press("id:settings-revert")?;
        app.wait_for("Draft weights 400 700")?;
        app.wait_for("Font draft []")?;
        wait_preview_weights(&mut app, 400, 700)?;

        // Apply persists selected weights; Cancel discards later edits.
        app.type_text("id:prefs.family", "JetBrains Mono")?;
        app.wait_for("Font draft [JetBrains Mono]")?;
        choose_weight(&mut app, "id:prefs.main_weight", "Light")?;
        choose_weight(&mut app, "id:prefs.bold_weight", "Semi Bold")?;
        app.wait_for("Draft weights 300 600")?;
        app.press("id:settings-apply")?;
        app.wait_for("Applied weights 300 600")?;
        app.wait_for("Saved")?;

        choose_weight(&mut app, "id:prefs.main_weight", "Medium")?;
        app.wait_for("Draft weights 500 600")?;
        wait_preview_weights(&mut app, 500, 600)?;
        app.press("id:settings-cancel")?;
        app.wait_for_gone("id:settings-search", std::time::Duration::from_secs(1))?;

        app.press("Go font")?;
        app.wait_for("Page Font")?;
        app.wait_for("Applied weights 300 600")?;
        app.wait_for("Draft weights 300 600")?;
        wait_preview_weights(&mut app, 300, 600)?;

        // Restore defaults resets the draft including weights and remains
        // discardable by Cancel.
        app.press("id:prefs.typography.toggle")?;
        app.wait_for("id:prefs.main_weight")?;
        app.press("Restore defaults")?;
        app.wait_for("Draft weights 400 700")?;
        app.wait_for("Font draft []")?;
        wait_preview_weights(&mut app, 400, 700)?;
        app.press("id:settings-cancel")?;
        app.wait_for_gone("id:settings-search", std::time::Duration::from_secs(1))?;

        app.press("Go font")?;
        app.wait_for("Page Font")?;
        app.wait_for("Applied weights 300 600")?;
        app.wait_for("Draft weights 300 600")?;
        wait_preview_weights(&mut app, 300, 600)?;

        // Applying Restore defaults commits the reversible reset.
        app.press("id:prefs.typography.toggle")?;
        app.wait_for("id:prefs.main_weight")?;
        app.press("Restore defaults")?;
        app.wait_for("Draft weights 400 700")?;
        app.press("id:settings-apply")?;
        app.wait_for("Applied weights 400 700")?;
        wait_preview_weights(&mut app, 400, 700)?;
        Ok(())
    }

    #[test]
    fn unsupported_font_weights_fall_back_and_disable_unavailable_choices() -> Result<(), String> {
        let mut app = revert_fixture();
        app.wait_for("id:settings-search")?;
        app.wait_for("Page Font")?;
        app.press("id:prefs.typography.toggle")?;
        app.wait_for("id:prefs.main_weight")?;

        app.type_text("id:prefs.family", "JetBrains Mono")?;
        choose_weight(&mut app, "id:prefs.main_weight", "Light")?;
        choose_weight(&mut app, "id:prefs.bold_weight", "Semi Bold")?;
        wait_preview_weights(&mut app, 300, 600)?;

        // Menlo only ships regular and bold; requested weights stay in the
        // draft, the preview falls back, and unavailable choices are disabled.
        app.clear("id:prefs.family")?;
        app.type_text("id:prefs.family", "Menlo")?;
        app.wait_for("Draft weights 300 600")?;
        wait_preview_weights(&mut app, 400, 700)?;
        app.wait_for("id:prefs.weight_note")?;
        app.wait_for("text:/Unavailable weight/")?;
        app.press("id:prefs.main_weight")?;
        app.wait_for("Light")?;
        assert!(!app.screen().enabled("Light")?);
        assert!(app.screen().enabled("Regular")?);
        assert!(app.screen().enabled("Bold")?);
        app.wait_for("300 · unavailable")?;
        // Choosing an available option closes the menu normally.
        app.press("Regular")?;
        app.wait_for("Draft weights 400 600")?;
        wait_preview_weights(&mut app, 400, 700)?;

        // Switching back to a multi-weight font clears the fallback state.
        app.clear("id:prefs.family")?;
        app.type_text("id:prefs.family", "JetBrains Mono")?;
        wait_preview_weights(&mut app, 400, 600)?;
        app.wait_for_gone("id:prefs.weight_note", std::time::Duration::from_secs(1))?;

        // A single-weight font disables both weight selectors and uses its
        // sole weight for both previews.
        app.clear("id:prefs.family")?;
        app.type_text("id:prefs.family", "Andale Mono")?;
        wait_preview_weights(&mut app, 400, 400)?;
        app.wait_for("id:prefs.weight_note")?;
        app.wait_for("text:/only one weight/")?;
        assert!(!app.screen().enabled("id:prefs.main_weight")?);
        assert!(!app.screen().enabled("id:prefs.bold_weight")?);
        Ok(())
    }

    #[test]
    fn live_template_creation_and_edits_cancel_without_persisting() -> Result<(), String> {
        let mut app = revert_fixture();
        app.wait_for("id:settings-search")?;
        app.wait_for("Applied templates 5")?;
        app.press("Go templates")?;
        app.wait_for("id:template-add")?;

        app.press("id:template-add")?;
        app.wait_for("Draft templates 6")?;
        app.type_text("id:customization.abbreviation", "logx")?;
        app.type_text("id:customization.template_text", "log($END$)")?;
        app.press("text:/logd/")?;
        app.clear("id:customization.abbreviation")?;
        app.type_text("id:customization.abbreviation", "logdx")?;
        app.wait_for("Unsaved")?;

        app.press("id:settings-cancel")?;
        app.wait_for_gone("id:settings-search", std::time::Duration::from_secs(1))?;
        app.press("Go templates")?;
        app.wait_for("id:template-add")?;
        app.wait_for("Draft templates 5")?;
        app.wait_for("Applied templates 5")?;
        app.wait_for("text:/logd/")?;
        app.wait_for_gone("text:/logx/", std::time::Duration::from_secs(1))?;
        app.wait_for_gone("text:/logdx/", std::time::Duration::from_secs(1))?;
        assert!(!app.screen().enabled("id:settings-apply")?);
        Ok(())
    }

    #[component]
    fn UpdateReminderSettingsFixture() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        store::quick_preference(|p| p.maintenance.ignored_version = Some("2.0.0".into()));
        store::open_preferences();
        store::select_settings_page(SettingsPage::Updates);
        view()
            .size_full()
            .flex_col()
            .child(secondary_button("Reopen updates", || {
                store::select_settings_page(SettingsPage::Updates)
            }))
            .child(
                view()
                    .flex_1()
                    .min_h(px(0.))
                    .w_full()
                    .child(settings_window_content()),
            )
    }

    #[test]
    fn restoring_ignored_update_marks_updates_modified_until_cancelled_or_applied()
    -> Result<(), String> {
        let mut config =
            EngineConfig::new(nsh_testing::windowed_root::<UpdateReminderSettingsFixture>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = Size::new(px(1060.), px(720.));
        let mut app = Headless::start(config).expect("settings fixture");

        app.wait_for("id:maintenance.updates")?;
        app.wait_for("Stop ignoring version 2.0.0")?;
        assert!(
            app.screen()
                .layout("id:modified-maintenance.updates")?
                .is_none()
        );

        // With no modified pages, the modified-only filter shows the empty
        // state instead of keeping the clean Updates page editable.
        app.press("id:settings-modified-filter")?;
        app.wait_for("id:settings-no-results")?;
        app.wait_for_gone("id:maintenance.updates", std::time::Duration::from_secs(1))?;
        app.press("id:settings-clear-filters")?;
        app.wait_for("id:maintenance.updates")?;
        app.wait_for("Stop ignoring version 2.0.0")?;

        // Restoring the reminder marks Updates dirty and keeps it visible when filtering.
        app.press("Stop ignoring version 2.0.0")?;
        app.wait_for("id:modified-maintenance.updates")?;
        app.wait_for("Unsaved settings changes")?;
        app.press("id:settings-modified-filter")?;
        app.wait_for("id:maintenance.updates")?;
        assert!(
            app.screen()
                .layout("id:modified-maintenance.updates")?
                .is_some()
        );

        // Cancelling restores the saved ignored version and clears the dirty state.
        app.press("id:settings-cancel")?;
        app.wait_for("Stop ignoring version 2.0.0")?;
        app.wait_for_gone(
            "id:modified-maintenance.updates",
            std::time::Duration::from_secs(1),
        )?;
        app.wait_for_gone(
            "Unsaved settings changes",
            std::time::Duration::from_secs(1),
        )?;
        app.press("Reopen updates")?;

        // Restoring again and applying removes the ignore and clears all indicators.
        app.press("Stop ignoring version 2.0.0")?;
        app.wait_for("id:modified-maintenance.updates")?;
        app.wait_for("Unsaved settings changes")?;
        app.press("id:settings-apply")?;
        app.wait_for_gone(
            "Stop ignoring version 2.0.0",
            std::time::Duration::from_secs(1),
        )?;
        app.wait_for_gone(
            "id:modified-maintenance.updates",
            std::time::Duration::from_secs(1),
        )?;
        app.wait_for_gone(
            "Unsaved settings changes",
            std::time::Duration::from_secs(1),
        )?;

        app.press("id:settings-modified-filter")?;
        app.wait_for("id:settings-no-results")?;
        app.wait_for_gone("id:maintenance.updates", std::time::Duration::from_secs(1))?;
        app.press("id:settings-clear-filters")?;
        app.wait_for("id:maintenance.updates")?;
        assert!(
            app.screen()
                .layout("id:modified-maintenance.updates")?
                .is_none()
        );
        Ok(())
    }

    #[component]
    fn ToolchainConflictFixture() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        store::test_seed_toolchain(open_deveco_core::ToolchainSettings {
            node_path: Some("/old/node".into()),
            ..Default::default()
        });
        store::open_toolchain_settings();
        store::set_draft_node_path("/local/node".into());
        store::test_sync_toolchain_merge(open_deveco_core::ToolchainSettings {
            node_path: Some("/saved/node".into()),
            ..Default::default()
        });
        view()
            .size_full()
            .flex_col()
            .child(text(|| format!("draft={}", store::draft_node_path())))
            .child(text(|| {
                format!(
                    "saved={}",
                    store::current_toolchain().node_path.unwrap_or_default()
                )
            }))
            .child(
                secondary_button("Simulate second conflict", || {
                    store::set_draft_node_path("/local/two".into());
                    store::test_sync_toolchain_merge(open_deveco_core::ToolchainSettings {
                        node_path: Some("/saved/two".into()),
                        ..Default::default()
                    });
                })
                .test_id("settings-simulate-conflict"),
            )
            .child(
                view()
                    .flex_1()
                    .min_h(px(0.0))
                    .w_full()
                    .child(settings_window_content()),
            )
    }

    #[test]
    fn toolchain_conflict_banner_resolves_saved_or_local_values() -> Result<(), String> {
        let mut config =
            EngineConfig::new(nsh_testing::windowed_root::<ToolchainConflictFixture>());
        config.viewport = Size::new(px(1100.0), px(760.0));
        let mut app = Headless::start(config).expect("toolchain conflict fixture");
        app.wait_for("draft=/local/node")?;
        app.wait_for("saved=/saved/node")?;
        app.wait_for("id:settings-toolchain-conflict")?;
        app.wait_for("Toolchain settings changed in another window. Choose which values to keep.")?;

        // Applying without resolving must keep the remote path untouched.
        app.press("id:settings-apply")?;
        app.wait_for("draft=/local/node")?;
        app.wait_for("saved=/saved/node")?;
        app.wait_for("id:settings-toolchain-conflict")?;

        app.press("id:settings-conflict-keep-saved")?;
        app.wait_for_gone(
            "id:settings-toolchain-conflict",
            std::time::Duration::from_secs(1),
        )?;
        app.wait_for("draft=/saved/node")?;
        app.wait_for("saved=/saved/node")?;

        // Keeping local edits requires the same explicit choice, then persists.
        app.press("id:settings-simulate-conflict")?;
        app.wait_for("id:settings-toolchain-conflict")?;
        app.wait_for("draft=/local/two")?;
        app.wait_for("saved=/saved/two")?;
        app.press("id:settings-conflict-keep-local")?;
        app.wait_for_gone(
            "id:settings-toolchain-conflict",
            std::time::Duration::from_secs(1),
        )?;
        app.wait_for("draft=/local/two")?;
        app.press("id:settings-apply")?;
        app.wait_for("saved=/local/two")
    }

    struct RestoreWindowAiServices(open_deveco_core::AppServices);
    impl Drop for RestoreWindowAiServices {
        fn drop(&mut self) {
            crate::services::set_app_services(self.0.clone());
        }
    }

    #[derive(Default)]
    struct WindowAiServiceSpy {
        settings: std::sync::Mutex<open_deveco_core::ai::AiSettings>,
        keys: std::sync::Mutex<(String, String)>,
        creds: std::sync::Mutex<open_deveco_core::ai::CredentialState>,
        revision: std::sync::atomic::AtomicU64,
        configure_calls: std::sync::atomic::AtomicUsize,
        reject_with: std::sync::Mutex<Option<String>>,
    }

    impl WindowAiServiceSpy {
        fn with_initial(settings: open_deveco_core::ai::AiSettings, api_key: &str) -> Self {
            use open_deveco_core::ai::{CredentialState, CredentialStatus};
            let creds = CredentialState {
                api: if api_key.is_empty() {
                    CredentialStatus::Empty
                } else {
                    CredentialStatus::Stored
                },
                ..Default::default()
            };
            Self {
                settings: std::sync::Mutex::new(settings),
                keys: std::sync::Mutex::new((api_key.to_owned(), String::new())),
                creds: std::sync::Mutex::new(creds),
                revision: std::sync::atomic::AtomicU64::new(1),
                configure_calls: std::sync::atomic::AtomicUsize::new(0),
                reject_with: std::sync::Mutex::new(None),
            }
        }

        fn calls(&self) -> usize {
            self.configure_calls
                .load(std::sync::atomic::Ordering::Acquire)
        }

        fn keys(&self) -> (String, String) {
            self.keys.lock().unwrap().clone()
        }
    }

    impl open_deveco_core::ai::AiService for WindowAiServiceSpy {
        fn provider(
            &self,
        ) -> open_deveco_core::CoreResult<std::sync::Arc<dyn open_deveco_core::ai::AiProvider>>
        {
            Err(open_deveco_core::CoreError::NotImplemented("mock"))
        }

        fn settings(&self) -> open_deveco_core::ai::AiSettings {
            self.settings.lock().unwrap().clone()
        }

        fn revision(&self) -> u64 {
            self.revision.load(std::sync::atomic::Ordering::Acquire)
        }

        fn credential_state(&self) -> open_deveco_core::ai::CredentialState {
            *self.creds.lock().unwrap()
        }

        fn configure(
            &self,
            settings: open_deveco_core::ai::AiSettings,
            key: String,
        ) -> open_deveco_core::CoreResult<()> {
            self.configure_with_mcp(settings, key, String::new())
        }

        fn configure_with_mcp(
            &self,
            settings: open_deveco_core::ai::AiSettings,
            key: String,
            mcp_key: String,
        ) -> open_deveco_core::CoreResult<()> {
            self.configure_calls
                .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
            if let Some(msg) = self.reject_with.lock().unwrap().clone() {
                return Err(open_deveco_core::CoreError::InvalidInput(msg));
            }
            {
                let mut stored_keys = self.keys.lock().unwrap();
                if !key.is_empty() {
                    stored_keys.0 = key;
                }
                if settings.mcp_endpoint.is_empty() {
                    stored_keys.1.clear();
                } else if !mcp_key.is_empty() {
                    stored_keys.1 = mcp_key;
                }
                let mut creds = self.creds.lock().unwrap();
                creds.api = if stored_keys.0.is_empty() {
                    open_deveco_core::ai::CredentialStatus::Empty
                } else {
                    open_deveco_core::ai::CredentialStatus::Stored
                };
                creds.mcp = if stored_keys.1.is_empty() {
                    open_deveco_core::ai::CredentialStatus::Empty
                } else {
                    open_deveco_core::ai::CredentialStatus::Stored
                };
            }
            *self.settings.lock().unwrap() = settings;
            self.revision
                .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
            Ok(())
        }

        fn configure_checked(
            &self,
            expected_revision: u64,
            settings: open_deveco_core::ai::AiSettings,
            key: String,
            mcp_key: String,
        ) -> open_deveco_core::CoreResult<bool> {
            if self.revision.load(std::sync::atomic::Ordering::Acquire) != expected_revision {
                self.configure_calls
                    .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
                return Ok(false);
            }
            self.configure_with_mcp(settings, key, mcp_key)?;
            Ok(true)
        }
    }

    fn render_ai_settings_fixture(mode: open_deveco_core::ThemeMode) -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::theme::preview(
            open_deveco_core::ThemeSettings {
                mode,
                ..Default::default()
            },
            None,
        );
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        store::select_settings_page(SettingsPage::Assistant);
        view()
            .size_full()
            .flex_col()
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .p_1()
                    .child(
                        secondary_button("Reopen AI Settings", move || {
                            crate::theme::preview(
                                open_deveco_core::ThemeSettings {
                                    mode,
                                    ..Default::default()
                                },
                                None,
                            );
                            store::select_settings_page(SettingsPage::Assistant);
                        })
                        .test_id("ai-settings-reopen"),
                    )
                    .child(
                        secondary_button("Reopen Appearance Settings", || {
                            store::select_settings_page(SettingsPage::Appearance);
                        })
                        .test_id("ai-settings-open-appearance"),
                    ),
            )
            .child(when(store::show_settings_modal, move || {
                view()
                    .flex_1()
                    .min_h(px(0.0))
                    .w_full()
                    .child(settings_window_content())
            }))
    }

    #[component]
    fn LightAiSettingsFixture() -> impl IntoElement {
        render_ai_settings_fixture(open_deveco_core::ThemeMode::Light)
    }

    #[component]
    fn DarkAiSettingsFixture() -> impl IntoElement {
        render_ai_settings_fixture(open_deveco_core::ThemeMode::Dark)
    }

    fn run_ai_settings_window_suite(mode: open_deveco_core::ThemeMode) -> Result<(), String> {
        use open_deveco_core::ai::{AiService as _, AiSettings, Provider};
        let timeout = std::time::Duration::from_secs(2);
        let old = crate::services::default_services();
        let _restore = RestoreWindowAiServices(old.clone());
        let spy = std::sync::Arc::new(WindowAiServiceSpy::with_initial(
            AiSettings {
                enabled: true,
                provider: Provider::OpenAi,
                endpoint: "https://api.openai.com/v1".into(),
                model: "model-initial".into(),
                instructions: "Rules initial".into(),
                ..Default::default()
            },
            "key-initial",
        ));
        crate::services::set_app_services(open_deveco_core::AppServices {
            ai: Some(spy.clone()),
            ..old
        });

        let root = match mode {
            open_deveco_core::ThemeMode::Dark => {
                nsh_testing::windowed_root::<DarkAiSettingsFixture>()
            }
            _ => nsh_testing::windowed_root::<LightAiSettingsFixture>(),
        };
        let mut cfg = EngineConfig::new(root);
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.viewport = Size::new(px(1160.0), px(1080.0));
        let mut app = Headless::start(cfg).expect("ai settings window fixture");

        app.wait_for("id:settings-footer")?;
        app.wait_for("id:ai.model")?;
        assert_eq!(
            app.screen().input_text("id:ai.model")?,
            Some("model-initial")
        );
        assert_eq!(
            app.screen().input_text("id:ai.rules")?,
            Some("Rules initial")
        );
        assert!(app.screen().layout("id:modified-ai.title")?.is_none());
        assert!(!app.screen().enabled("id:settings-apply")?);

        // Editing only AI Assistant fields marks AI Assistant dirty and preserves across page switches.
        app.clear("id:ai.model")?;
        app.type_text("id:ai.model", "model-edited")?;
        app.clear("id:ai.rules")?;
        app.type_text("id:ai.rules", "Rules edited")?;
        app.type_text("id:ai.key", "key-edited")?;
        app.wait_for("id:modified-ai.title")?;
        app.wait_for("Unsaved settings changes")?;
        assert!(app.screen().enabled("id:settings-apply")?);

        app.press("id:settings.appearance")?;
        app.wait_for("id:appearance.zoom")?;
        assert!(app.screen().layout("id:modified-ai.title")?.is_some());
        assert!(app.screen().enabled("id:settings-apply")?);

        app.press("id:ai.title")?;
        app.wait_for("id:ai.model")?;
        assert_eq!(
            app.screen().input_text("id:ai.model")?,
            Some("model-edited")
        );
        assert_eq!(
            app.screen().input_text("id:ai.rules")?,
            Some("Rules edited")
        );
        assert_eq!(app.screen().input_text("id:ai.key")?, Some("key-edited"));

        // Reverting edits back to saved clears the modified indicator and disables Apply.
        app.clear("id:ai.model")?;
        app.type_text("id:ai.model", "model-initial")?;
        app.clear("id:ai.rules")?;
        app.type_text("id:ai.rules", "Rules initial")?;
        app.clear("id:ai.key")?;
        app.wait_for_gone("id:modified-ai.title", timeout)?;
        app.wait_for_gone("Unsaved settings changes", timeout)?;
        assert!(!app.screen().enabled("id:settings-apply")?);

        // Apply persists changes without closing Settings and clears dirty state.
        app.clear("id:ai.model")?;
        app.type_text("id:ai.model", "model-applied")?;
        app.clear("id:ai.rules")?;
        app.type_text("id:ai.rules", "Rules applied")?;
        app.type_text("id:ai.key", "key-applied")?;
        app.wait_for("id:modified-ai.title")?;
        app.press("id:settings-apply")?;
        app.wait_for_gone("id:modified-ai.title", timeout)?;
        app.wait_for_gone("Unsaved settings changes", timeout)?;
        assert!(app.screen().layout("id:settings-footer")?.is_some());
        assert!(!app.screen().enabled("id:settings-apply")?);
        assert_eq!(spy.calls(), 1);
        assert_eq!(spy.settings().model, "model-applied");
        assert_eq!(spy.settings().instructions, "Rules applied");
        assert_eq!(spy.keys().0, "key-applied");
        assert_eq!(app.screen().input_text("id:ai.key")?, Some(""));

        // Cancel discards subsequent uncommitted edits without altering persisted settings or key.
        app.clear("id:ai.model")?;
        app.type_text("id:ai.model", "model-cancelled")?;
        app.clear("id:ai.rules")?;
        app.type_text("id:ai.rules", "Rules cancelled")?;
        app.type_text("id:ai.key", "key-cancelled")?;
        app.wait_for("id:modified-ai.title")?;
        app.press("id:settings-cancel")?;
        app.wait_for_gone("id:settings-footer", timeout)?;
        assert_eq!(spy.calls(), 1);
        assert_eq!(spy.settings().model, "model-applied");
        assert_eq!(spy.settings().instructions, "Rules applied");
        assert_eq!(spy.keys().0, "key-applied");

        // Reopen starts from the applied config without the cancelled draft.
        app.press("id:ai-settings-reopen")?;
        app.wait_for("id:settings-footer")?;
        app.wait_for("id:ai.model")?;
        assert_eq!(
            app.screen().input_text("id:ai.model")?,
            Some("model-applied")
        );
        assert_eq!(
            app.screen().input_text("id:ai.rules")?,
            Some("Rules applied")
        );
        assert_eq!(app.screen().input_text("id:ai.key")?, Some(""));
        assert!(app.screen().layout("id:modified-ai.title")?.is_none());

        // Validation failure blocks closing on OK, jumps to Assistant page, shows error, and keeps draft.
        app.clear("id:ai.model")?;
        app.type_text("id:ai.model", "model-ok")?;
        app.clear("id:ai.rules")?;
        app.type_text("id:ai.rules", "Rules ok")?;
        app.press("id:assistant-mcp-http")?;
        app.wait_for("id:ai.mcp_url")?;
        app.press("id:settings.appearance")?;
        app.wait_for("id:appearance.zoom")?;
        app.press("id:settings-ok")?;
        app.wait_for("Enter an MCP HTTP endpoint URL.")?;
        assert!(app.screen().layout("id:settings-footer")?.is_some());
        assert!(app.screen().layout("id:ai.mcp_url")?.is_some());
        assert_eq!(spy.calls(), 1);
        assert_eq!(app.screen().input_text("id:ai.model")?, Some("model-ok"));
        assert_eq!(app.screen().input_text("id:ai.rules")?, Some("Rules ok"));

        // Backend validation rejection also keeps Settings open and preserves typed draft.
        *spy.reject_with.lock().unwrap() = Some("Invalid MCP endpoint URL".to_owned());
        app.type_text("id:ai.mcp_url", "ftp://bad.invalid")?;
        app.press("id:settings-ok")?;
        app.wait_for("id:assistant-status >> text:invalid input: Invalid MCP endpoint URL")?;
        assert!(app.screen().layout("id:settings-footer")?.is_some());
        assert_eq!(spy.calls(), 2);
        assert_eq!(app.screen().input_text("id:ai.model")?, Some("model-ok"));
        assert_eq!(
            app.screen().input_text("id:ai.mcp_url")?,
            Some("ftp://bad.invalid")
        );

        // Fixing validation and clicking OK writes persisted config exactly once and closes Settings.
        *spy.reject_with.lock().unwrap() = None;
        app.clear("id:ai.mcp_url")?;
        app.type_text("id:ai.mcp_url", "https://mcp.example.com/sse")?;
        app.type_text("id:ai.key", "key-ok")?;
        app.press("id:settings-ok")?;
        app.wait_for_gone("id:settings-footer", timeout)?;
        assert_eq!(spy.calls(), 3);
        assert_eq!(spy.settings().model, "model-ok");
        assert_eq!(spy.settings().instructions, "Rules ok");
        assert_eq!(spy.settings().mcp_endpoint, "https://mcp.example.com/sse");
        assert_eq!(spy.keys().0, "key-ok");

        Ok(())
    }

    #[test]
    fn settings_window_ai_assistant_draft_apply_ok_cancel_and_validation_light_and_dark()
    -> Result<(), String> {
        for mode in [
            open_deveco_core::ThemeMode::Light,
            open_deveco_core::ThemeMode::Dark,
        ] {
            run_ai_settings_window_suite(mode)?;
        }
        Ok(())
    }

    #[component]
    fn StandaloneVsSettingsWindowFixture() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::select_settings_page(SettingsPage::Assistant);
        view()
            .size_full()
            .flex_row()
            .gap_2()
            .child(
                view()
                    .test_id("settings-host")
                    .flex_1()
                    .h_full()
                    .min_w(px(0.0))
                    .child(settings_window_content()),
            )
            .child(
                view()
                    .test_id("panel-host")
                    .w(px(360.0))
                    .h_full()
                    .child(crate::panels::assistant::panel()),
            )
    }

    #[test]
    fn standalone_assistant_panel_saves_independently_of_settings_window_draft()
    -> Result<(), String> {
        use open_deveco_core::ai::{AiService as _, AiSettings, Provider};
        let old = crate::services::default_services();
        let _restore = RestoreWindowAiServices(old.clone());
        let spy = std::sync::Arc::new(WindowAiServiceSpy::with_initial(
            AiSettings {
                enabled: true,
                provider: Provider::OpenAi,
                endpoint: "https://api.openai.com/v1".into(),
                model: "initial-model".into(),
                instructions: "Initial rules".into(),
                ..Default::default()
            },
            "initial-key",
        ));
        crate::services::set_app_services(open_deveco_core::AppServices {
            ai: Some(spy.clone()),
            ..old
        });

        let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<
            StandaloneVsSettingsWindowFixture,
        >());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.viewport = Size::new(px(1440.0), px(1080.0));
        let mut app = Headless::start(cfg).expect("standalone vs settings fixture");

        app.wait_for("id:settings-host >> id:ai.model")?;
        app.press("id:panel-host >> Model")?;
        app.wait_for("id:panel-host >> id:ai.model")?;

        // Editing the Settings window AI draft does not affect the standalone Assistant panel.
        app.clear("id:settings-host >> id:ai.model")?;
        app.type_text("id:settings-host >> id:ai.model", "settings-draft")?;
        app.wait_for("id:settings-host >> id:modified-ai.title")?;
        assert_eq!(
            app.screen().input_text("id:panel-host >> id:ai.model")?,
            Some("initial-model")
        );

        // Saving in the standalone Assistant panel persists immediately while Settings keeps its draft.
        app.clear("id:panel-host >> id:ai.model")?;
        app.type_text("id:panel-host >> id:ai.model", "panel-saved")?;
        app.press("id:panel-host >> id:assistant-save")?;
        app.wait_for("id:panel-host >> text:Settings saved")?;
        assert_eq!(spy.calls(), 1);
        assert_eq!(spy.settings().model, "panel-saved");
        assert_eq!(
            app.screen().input_text("id:settings-host >> id:ai.model")?,
            Some("settings-draft")
        );
        app.wait_for("id:settings-host >> id:assistant-config-conflict")?;
        Ok(())
    }

    struct IconThemePluginSpy(std::sync::Arc<open_deveco_core::plugin::Catalog>);

    impl open_deveco_core::plugin::PluginService for IconThemePluginSpy {
        fn catalog(&self) -> std::sync::Arc<open_deveco_core::plugin::Catalog> {
            self.0.clone()
        }
    }

    struct RestoreWindowIconServices(open_deveco_core::AppServices);

    impl Drop for RestoreWindowIconServices {
        fn drop(&mut self) {
            crate::services::set_app_services(self.0.clone());
        }
    }

    fn render_icon_settings_fixture(dark: bool) -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        nsh_core::element::set_color_scheme(if dark {
            nsh_core::element::Appearance::Dark
        } else {
            nsh_core::element::Appearance::Light
        });
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        crate::theme::choose_icon_theme(false, None);
        store::select_settings_page(SettingsPage::Appearance);
        view()
            .size_full()
            .flex_col()
            .child(text(|| {
                format!(
                    "IconState|{:?}|{:?}",
                    crate::theme::active_icon_theme(),
                    crate::theme::saved().icon_theme
                )
            }))
            .child(
                secondary_button("Reopen Appearance", || {
                    store::select_settings_page(SettingsPage::Appearance);
                })
                .test_id("icon-settings-reopen"),
            )
            .child(when(store::show_settings_modal, || {
                view()
                    .flex_1()
                    .min_h(px(0.0))
                    .w_full()
                    .child(settings_window_content())
            }))
    }

    #[component]
    fn IconSettingsLightFixture() -> impl IntoElement {
        render_icon_settings_fixture(false)
    }

    #[component]
    fn IconSettingsDarkFixture() -> impl IntoElement {
        render_icon_settings_fixture(true)
    }

    #[test]
    fn appearance_icon_theme_supports_search_live_preview_apply_cancel_and_light_dark()
    -> Result<(), String> {
        use open_deveco_core::plugin::{Catalog, FileIconEntry, IconTheme, ThemeAppearance};
        use std::{collections::BTreeMap, sync::Arc};

        let timeout = std::time::Duration::from_secs(2);
        let old = crate::services::app_services();
        let _restore = RestoreWindowIconServices(old.clone());
        let svg_bytes: Arc<[u8]> = Arc::from(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M2 2H14V14H2Z" fill="#3399ff"/></svg>"##
                .as_slice(),
        );
        let catalog = Arc::new(Catalog {
            generation: 1,
            icon_themes: vec![
                IconTheme {
                    id: "ocean.light".into(),
                    plugin_id: "ocean-icons".into(),
                    family: "Ocean Icons".into(),
                    name: "Ocean Icons Light".into(),
                    appearance: Some(ThemeAppearance::Light),
                    file_icons: BTreeMap::from([(
                        "default".into(),
                        FileIconEntry {
                            path: "icons/light.svg".into(),
                        },
                    )]),
                    assets: BTreeMap::from([("icons/light.svg".into(), svg_bytes.clone())]),
                    ..Default::default()
                },
                IconTheme {
                    id: "ocean.dark".into(),
                    plugin_id: "ocean-icons".into(),
                    family: "Ocean Icons".into(),
                    name: "Ocean Icons Dark".into(),
                    appearance: Some(ThemeAppearance::Dark),
                    file_icons: BTreeMap::from([(
                        "default".into(),
                        FileIconEntry {
                            path: "icons/dark.svg".into(),
                        },
                    )]),
                    assets: BTreeMap::from([("icons/dark.svg".into(), svg_bytes)]),
                    ..Default::default()
                },
            ],
            ..Default::default()
        });
        crate::services::set_app_services(open_deveco_core::AppServices {
            plugins: Arc::new(IconThemePluginSpy(catalog)),
            ..old
        });

        for dark in [false, true] {
            let root = if dark {
                nsh_testing::windowed_root::<IconSettingsDarkFixture>()
            } else {
                nsh_testing::windowed_root::<IconSettingsLightFixture>()
            };
            let mut cfg = EngineConfig::new(root);
            cfg.environment.os = nsh_core::platform::Os::MacOs;
            cfg.environment.color_scheme = if dark {
                nsh_core::platform::ColorScheme::Dark
            } else {
                nsh_core::platform::ColorScheme::Light
            };
            cfg.viewport = Size::new(px(1120.0), px(900.0));
            let mut app = Headless::start(cfg).expect("icon settings fixture");

            app.wait_for("id:settings-footer")?;
            app.wait_for("IconState|None|None")?;
            app.type_text("id:settings-search", "Icon theme")?;
            app.wait_for("id:appearance.icon_theme")?;
            app.clear("id:settings-search")?;

            // Live preview via the Appearance dropdown, then Cancel rolls back cleanly.
            app.press("id:appearance.icon_theme")?;
            app.wait_for("role:menuitemradio[Ocean Icons Light]")?;
            app.press("role:menuitemradio[Ocean Icons Light]")?;
            app.wait_for_gone("role:menuitemradio[Ocean Icons Light]", timeout)?;
            app.wait_for(r#"IconState|Some("ocean.light")|None"#)?;
            assert!(app.screen().enabled("id:settings-apply")?);

            app.press("id:settings-cancel")?;
            app.wait_for_gone("id:settings-footer", timeout)?;
            app.wait_for("IconState|None|None")?;

            // Re-open, select card in Appearance themes list, and persist via OK.
            app.press("id:icon-settings-reopen")?;
            app.wait_for("id:settings-footer")?;
            let target_card = if dark {
                "id:appearance.icon_theme.ocean.dark"
            } else {
                "id:appearance.icon_theme.ocean.light"
            };
            let expected_id = if dark { "ocean.dark" } else { "ocean.light" };
            app.wait_for(target_card)?;
            app.press(target_card)?;
            assert!(app.screen().enabled("id:settings-apply")?);
            app.press("id:settings-ok")?;
            app.wait_for_gone("id:settings-footer", timeout)?;
            app.wait_for(&format!(
                r#"IconState|Some("{expected_id}")|Some("{expected_id}")"#
            ))?;
        }
        Ok(())
    }

    static ESCAPE_LOCALE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

    fn set_escape_locale(locale: crate::i18n::LanguageOption) {
        let value = match locale {
            crate::i18n::LanguageOption::ZhCn => 0,
            crate::i18n::LanguageOption::ZhTw => 1,
            crate::i18n::LanguageOption::En => 2,
            crate::i18n::LanguageOption::Ru => 3,
        };
        ESCAPE_LOCALE.store(value, std::sync::atomic::Ordering::SeqCst);
    }

    fn escape_locale() -> crate::i18n::LanguageOption {
        match ESCAPE_LOCALE.load(std::sync::atomic::Ordering::SeqCst) {
            0 => crate::i18n::LanguageOption::ZhCn,
            1 => crate::i18n::LanguageOption::ZhTw,
            2 => crate::i18n::LanguageOption::En,
            _ => crate::i18n::LanguageOption::Ru,
        }
    }

    struct EscapeRulesService(
        std::sync::Arc<std::sync::Mutex<Vec<open_deveco_core::LintRuleInfo>>>,
    );

    impl open_deveco_core::LspService for EscapeRulesService {
        fn name(&self) -> &'static str {
            "settings escape rules"
        }
        fn open_document(
            &self,
            _: &std::path::Path,
            _: open_deveco_core::LanguageId,
            _: &str,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn lint_document(
            &self,
            _: &std::path::Path,
            _: &str,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::Diagnostic>> {
            Ok(Vec::new())
        }
        fn format_document(
            &self,
            _: &std::path::Path,
            text: &str,
        ) -> open_deveco_core::CoreResult<String> {
            Ok(text.into())
        }
        fn load_lint_rules(
            &self,
            _: &std::path::Path,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::LintRuleInfo>> {
            Ok(self.0.lock().unwrap().clone())
        }
        fn save_lint_rules(
            &self,
            root: &std::path::Path,
            rules: &[open_deveco_core::LintRuleInfo],
        ) -> open_deveco_core::CoreResult<std::path::PathBuf> {
            *self.0.lock().unwrap() = rules.to_vec();
            Ok(root.join("code-linter.json5"))
        }
    }

    struct RestoreSettingsEscapeServices(open_deveco_core::AppServices);
    impl Drop for RestoreSettingsEscapeServices {
        fn drop(&mut self) {
            crate::services::set_app_services(self.0.clone());
        }
    }

    fn escape_rules() -> Vec<open_deveco_core::LintRuleInfo> {
        [
            "arkts-no-unused-vars",
            "arkts-no-unused-imports",
            "arkts-no-var",
            "arkts-no-any",
        ]
        .into_iter()
        .map(|code| open_deveco_core::LintRuleInfo {
            code: code.into(),
            group: "ArkTS".into(),
            enabled: true,
            severity: open_deveco_core::DiagnosticSeverity::Warning,
            default_enabled: true,
            default_severity: open_deveco_core::DiagnosticSeverity::Warning,
            scopes: Vec::new(),
        })
        .collect()
    }

    #[component]
    fn SettingsEscapeFixture() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(escape_locale());
        crate::plugins::initialize();
        store::mcp::test_support::prepare_test_workspace(std::path::PathBuf::from(
            "/samples/settings-escape",
        ));
        store::seed_plugin_editor();
        store::open_preferences();
        store::select_settings_page(SettingsPage::Inspections);
        view()
            .size_full()
            .flex_col()
            .child(when(store::show_settings_modal, settings_window_content))
    }

    fn start_settings_escape_app() -> Result<Headless, String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<SettingsEscapeFixture>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = Size::new(px(1100.), px(820.));
        Headless::start(config).map_err(|error| error.to_string())
    }

    fn assert_wait_text(
        app: &mut Headless,
        what: &str,
        selector: &str,
        expected: Option<&str>,
    ) -> Result<(), String> {
        app.wait_until(what, std::time::Duration::from_secs(2), |screen| {
            screen.input_text(selector).ok().flatten() == expected
        })
    }

    fn profile_escape_labels(
        locale: crate::i18n::LanguageOption,
    ) -> (&'static str, &'static str, &'static str, &'static str) {
        match locale {
            crate::i18n::LanguageOption::ZhCn => (
                "管理检查配置文件",
                "创建副本…",
                "请输入不重复且不超过 100 个字符的名称。",
                "项目默认",
            ),
            crate::i18n::LanguageOption::ZhTw => (
                "管理檢查設定檔",
                "建立副本…",
                "請輸入不重複且不超過 100 個字元的名稱。",
                "專案預設",
            ),
            crate::i18n::LanguageOption::En => (
                "Manage Inspection Profiles",
                "Duplicate…",
                "Use a unique name of up to 100 characters.",
                "Project Default",
            ),
            crate::i18n::LanguageOption::Ru => (
                "Управление профилями проверок",
                "Создать копию…",
                "Введите уникальное имя длиной до 100 символов.",
                "По умолчанию для проекта",
            ),
        }
    }

    #[test]
    fn escape_clears_inspection_filter_then_global_search_then_closes_across_locales()
    -> Result<(), String> {
        let original = crate::services::app_services();
        let _restore = RestoreSettingsEscapeServices(original.clone());
        let state = std::sync::Arc::new(std::sync::Mutex::new(escape_rules()));
        crate::services::set_app_services(open_deveco_core::AppServices {
            lsp: std::sync::Arc::new(EscapeRulesService(state)),
            ..original
        });

        for locale in [
            crate::i18n::LanguageOption::En,
            crate::i18n::LanguageOption::ZhCn,
        ] {
            set_escape_locale(locale);
            let mut app = start_settings_escape_app()?;
            app.wait_for("id:settings-footer")?;
            app.type_text("id:settings-search", "inspections")?;
            app.wait_for("id:inspections-filter")?;
            app.wait_for("arkts-no-var")?;

            app.type_text("id:inspections-filter", "unused")?;
            app.wait_for("arkts-no-unused-vars")?;
            app.wait_for("arkts-no-unused-imports")?;
            app.wait_for_gone("arkts-no-var", std::time::Duration::from_secs(1))?;

            // First Escape clears only the local rule filter and keeps focus.
            app.press_key("escape")?;
            app.wait_for("arkts-no-var")?;
            app.wait_for("arkts-no-any")?;
            assert_wait_text(
                &mut app,
                "inspection filter cleared",
                "id:inspections-filter",
                Some(""),
            )?;
            assert_eq!(
                app.screen().input_text("id:settings-search")?,
                Some("inspections")
            );
            app.wait_for("id:settings-footer")?;
            app.press_key("v")?;
            assert_wait_text(
                &mut app,
                "focus stays in the inspection filter",
                "id:inspections-filter",
                Some("v"),
            )?;

            // Second Escape clears that local filter; the global search stays.
            app.press_key("escape")?;
            assert_wait_text(
                &mut app,
                "inspection filter cleared again",
                "id:inspections-filter",
                Some(""),
            )?;
            assert_eq!(
                app.screen().input_text("id:settings-search")?,
                Some("inspections")
            );
            app.wait_for("id:settings-footer")?;

            // Third Escape clears the global search and keeps the page open.
            app.press_key("escape")?;
            assert_wait_text(
                &mut app,
                "global settings search cleared",
                "id:settings-search",
                Some(""),
            )?;
            app.wait_for("id:inspections-filter")?;
            app.wait_for("id:settings-footer")?;

            // Fourth Escape closes settings now that no search layer remains.
            app.press_key("escape")?;
            app.wait_for_gone("id:settings-footer", std::time::Duration::from_secs(1))?;
        }
        set_escape_locale(crate::i18n::LanguageOption::ZhCn);
        Ok(())
    }

    #[test]
    fn escape_cancels_profile_dialog_then_clears_local_and_global_search() -> Result<(), String> {
        let original = crate::services::app_services();
        let _restore = RestoreSettingsEscapeServices(original.clone());
        let state = std::sync::Arc::new(std::sync::Mutex::new(escape_rules()));
        crate::services::set_app_services(open_deveco_core::AppServices {
            lsp: std::sync::Arc::new(EscapeRulesService(state)),
            ..original
        });

        for locale in [
            crate::i18n::LanguageOption::En,
            crate::i18n::LanguageOption::ZhCn,
        ] {
            set_escape_locale(locale);
            let (manage, duplicate, invalid, project) = profile_escape_labels(locale);
            let mut app = start_settings_escape_app()?;
            app.wait_for("id:settings-footer")?;
            app.type_text("id:settings-search", "inspections")?;
            app.wait_for("id:inspections-filter")?;
            app.type_text("id:inspections-filter", "unused")?;
            app.wait_for("arkts-no-unused-vars")?;

            app.press(manage)?;
            app.press(duplicate)?;
            app.wait_for("id:inspection.profile.name")?;
            app.type_text("id:inspection.profile.name", project)?;
            app.wait_for(invalid)?;

            // IME composition keeps Escape for the input method inside the dialog.
            app.compose("id:inspection.profile.name", "pin")?;
            app.press_key("escape")?;
            app.wait_for("id:inspection.profile.name")?;
            app.compose("id:inspection.profile.name", "")?;

            // Escape closes only the innermost profile dialog.
            app.press_key("escape")?;
            app.wait_for_gone(
                "id:inspection.profile.name",
                std::time::Duration::from_secs(1),
            )?;
            assert_eq!(
                app.screen().input_text("id:inspections-filter")?,
                Some("unused")
            );
            assert_eq!(
                app.screen().input_text("id:settings-search")?,
                Some("inspections")
            );
            app.wait_for("id:settings-footer")?;

            // Then the local filter, global search and window clear one by one.
            app.press_key("escape")?;
            assert_wait_text(
                &mut app,
                "local filter cleared after profile dialog",
                "id:inspections-filter",
                Some(""),
            )?;
            assert_eq!(
                app.screen().input_text("id:settings-search")?,
                Some("inspections")
            );
            app.wait_for("id:settings-footer")?;

            app.press_key("escape")?;
            assert_wait_text(
                &mut app,
                "global search cleared after profile dialog",
                "id:settings-search",
                Some(""),
            )?;
            app.wait_for("id:settings-footer")?;

            app.press_key("escape")?;
            app.wait_for_gone("id:settings-footer", std::time::Duration::from_secs(1))?;
        }
        set_escape_locale(crate::i18n::LanguageOption::ZhCn);
        Ok(())
    }

    #[test]
    fn escape_defers_to_ime_composition_for_settings_searches() -> Result<(), String> {
        let original = crate::services::app_services();
        let _restore = RestoreSettingsEscapeServices(original.clone());
        let state = std::sync::Arc::new(std::sync::Mutex::new(escape_rules()));
        crate::services::set_app_services(open_deveco_core::AppServices {
            lsp: std::sync::Arc::new(EscapeRulesService(state)),
            ..original
        });
        set_escape_locale(crate::i18n::LanguageOption::En);
        let mut app = start_settings_escape_app()?;
        app.wait_for("id:settings-footer")?;
        app.type_text("id:settings-search", "inspections")?;
        app.wait_for("id:inspections-filter")?;
        app.type_text("id:inspections-filter", "unused")?;
        app.wait_for("arkts-no-unused-vars")?;

        app.compose("id:inspections-filter", "pin")?;
        app.press_key("escape")?;
        app.wait_for("id:settings-footer")?;
        assert_eq!(
            app.screen().input_text("id:inspections-filter")?,
            Some("unused")
        );
        app.compose("id:inspections-filter", "")?;
        app.press_key("escape")?;
        assert_wait_text(
            &mut app,
            "inspection filter cleared after composition ends",
            "id:inspections-filter",
            Some(""),
        )?;
        assert_eq!(
            app.screen().input_text("id:settings-search")?,
            Some("inspections")
        );

        app.compose("id:settings-search", "xyz")?;
        app.press_key("escape")?;
        app.wait_for("id:settings-footer")?;
        assert_eq!(
            app.screen().input_text("id:settings-search")?,
            Some("inspections")
        );
        app.compose("id:settings-search", "")?;
        app.press_key("escape")?;
        assert_wait_text(
            &mut app,
            "global search cleared after composition ends",
            "id:settings-search",
            Some(""),
        )?;
        app.wait_for("id:settings-footer")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:settings-footer", std::time::Duration::from_secs(1))?;
        set_escape_locale(crate::i18n::LanguageOption::ZhCn);
        Ok(())
    }

    #[test]
    fn escape_clears_keymap_local_filter_before_closing_settings() -> Result<(), String> {
        let original = crate::services::app_services();
        let _restore = RestoreSettingsEscapeServices(original.clone());
        let state = std::sync::Arc::new(std::sync::Mutex::new(escape_rules()));
        crate::services::set_app_services(open_deveco_core::AppServices {
            lsp: std::sync::Arc::new(EscapeRulesService(state)),
            ..original
        });
        set_escape_locale(crate::i18n::LanguageOption::En);
        let mut app = start_settings_escape_app()?;
        app.wait_for("id:settings-footer")?;
        app.press("id:workbench.keymap")?;
        app.wait_for("id:keymap.filter")?;
        app.type_text("id:keymap.filter", "join")?;
        assert_wait_text(
            &mut app,
            "keymap filter accepts input",
            "id:keymap.filter",
            Some("join"),
        )?;

        app.press_key("escape")?;
        assert_wait_text(
            &mut app,
            "keymap filter cleared",
            "id:keymap.filter",
            Some(""),
        )?;
        app.wait_for("id:settings-footer")?;
        app.press_key("a")?;
        assert_wait_text(
            &mut app,
            "focus stays in the keymap filter",
            "id:keymap.filter",
            Some("a"),
        )?;

        app.press_key("escape")?;
        assert_wait_text(
            &mut app,
            "keymap filter cleared again",
            "id:keymap.filter",
            Some(""),
        )?;
        app.wait_for("id:settings-footer")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:settings-footer", std::time::Duration::from_secs(1))?;
        set_escape_locale(crate::i18n::LanguageOption::ZhCn);
        Ok(())
    }

    #[component]
    fn SaveActionsSettingsFixture() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        store::select_settings_page(SettingsPage::ActionsOnSave);
        view()
            .size_full()
            .flex_col()
            .child(
                view()
                    .flex_row()
                    .gap_1()
                    .child(
                        nsh_base::button()
                            .test_id("save.locale-en")
                            .on_press(|| crate::i18n::apply_locale(crate::i18n::LanguageOption::En))
                            .child(text("EN")),
                    )
                    .child(
                        nsh_base::button()
                            .test_id("save.locale-ru")
                            .on_press(|| crate::i18n::apply_locale(crate::i18n::LanguageOption::Ru))
                            .child(text("RU")),
                    ),
            )
            .child(
                view()
                    .flex_1()
                    .min_h(px(0.0))
                    .w_full()
                    .child(settings_window_content()),
            )
    }

    fn start_save_actions_settings(viewport: Size<Points>) -> Headless {
        let mut config =
            EngineConfig::new(nsh_testing::windowed_root::<SaveActionsSettingsFixture>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = viewport;
        Headless::start(config).expect("save actions settings fixture")
    }

    fn set_save_actions_locale(
        app: &mut Headless,
        lang: crate::i18n::LanguageOption,
    ) -> Result<(), String> {
        let id = match lang {
            crate::i18n::LanguageOption::En => "save.locale-en",
            crate::i18n::LanguageOption::Ru => "save.locale-ru",
            _ => return Err(format!("unsupported save actions test locale {lang:?}")),
        };
        app.press(&format!("id:{id}"))
    }

    type SaveActionRow = (
        &'static str,
        &'static str,
        &'static str,
        Option<&'static str>,
        &'static str,
        &'static str,
    );
    const SAVE_ACTION_ROWS: [SaveActionRow; 3] = [
        (
            "save.reformat",
            "save.reformat-checkbox",
            "save.reformat-controls",
            Some("save.reformat-scope"),
            "save.reformat-filetype",
            "save.reformat-trigger",
        ),
        (
            "save.optimize",
            "save.optimize-checkbox",
            "save.optimize-controls",
            None,
            "save.optimize-filetype",
            "save.optimize-trigger",
        ),
        (
            "save.cleanup",
            "save.cleanup-checkbox",
            "save.cleanup-controls",
            None,
            "save.cleanup-filetype",
            "save.cleanup-trigger",
        ),
    ];

    fn save_element_bounds(
        app: &Headless,
        selector: &str,
    ) -> Result<nsh_core::geometry::Bounds<Points>, String> {
        let layout = app
            .screen()
            .layout(selector)?
            .ok_or_else(|| format!("missing layout for {selector}"))?;
        assert!(
            !layout.clipped,
            "{selector} is clipped: {:?}",
            layout.bounds
        );
        assert!(
            layout.bounds.size.width > px(0.) && layout.bounds.size.height > px(0.),
            "{selector} has no visible bounds: {:?}",
            layout.bounds
        );
        Ok(layout.bounds)
    }

    fn assert_inside(
        outer_name: &str,
        outer: nsh_core::geometry::Bounds<Points>,
        inner_name: &str,
        inner: nsh_core::geometry::Bounds<Points>,
    ) {
        assert!(
            inner.left() >= outer.left() - px(0.5)
                && inner.right() <= outer.right() + px(0.5)
                && inner.top() >= outer.top() - px(0.5)
                && inner.bottom() <= outer.bottom() + px(0.5),
            "{inner_name} leaves {outer_name}: {inner:?} outside {outer:?}"
        );
    }

    fn assert_apart(
        first_name: &str,
        first: nsh_core::geometry::Bounds<Points>,
        second_name: &str,
        second: nsh_core::geometry::Bounds<Points>,
    ) {
        let overlap_x =
            first.left() + px(0.5) < second.right() && second.left() + px(0.5) < first.right();
        let overlap_y =
            first.top() + px(0.5) < second.bottom() && second.top() + px(0.5) < first.bottom();
        assert!(
            !(overlap_x && overlap_y),
            "{first_name} overlaps {second_name}: {first:?} vs {second:?}"
        );
    }

    fn assert_save_actions_layout(
        app: &Headless,
        viewport_width: f32,
        compact: bool,
        columns_aligned: bool,
    ) -> Result<(), String> {
        let scroll = app
            .screen()
            .layout("id:settings-page-scroll")?
            .ok_or_else(|| "missing settings page scroll".to_owned())?;
        let actions = save_element_bounds(app, "id:save.actions")?;
        assert_inside(
            "settings page scroll",
            scroll.bounds,
            "save actions",
            actions,
        );
        assert!(
            actions.left() >= px(-0.5) && actions.right() <= px(viewport_width + 0.5),
            "save actions overflow the viewport: {actions:?}"
        );
        let mut detail_rights = Vec::new();
        let mut trigger_rights = Vec::new();
        for (row_id, checkbox_id, controls_id, scope_id, detail_id, trigger_id) in SAVE_ACTION_ROWS
        {
            let row = save_element_bounds(app, &format!("id:{row_id}"))?;
            assert_inside("settings page scroll", scroll.bounds, row_id, row);
            assert!(
                row.left() >= px(-0.5) && row.right() <= px(viewport_width + 0.5),
                "{row_id} overflows the viewport: {row:?}"
            );
            bounds_containing_text(app, row_id)?;

            let checkbox = save_element_bounds(app, &format!("id:{checkbox_id}"))?;
            let controls = save_element_bounds(app, &format!("id:{controls_id}"))?;
            let detail = save_element_bounds(app, &format!("id:{detail_id}"))?;
            let trigger = save_element_bounds(app, &format!("id:{trigger_id}"))?;
            assert_inside(row_id, row, checkbox_id, checkbox);
            assert_inside(row_id, row, controls_id, controls);
            assert_inside(controls_id, controls, detail_id, detail);
            assert_inside(controls_id, controls, trigger_id, trigger);
            bounds_containing_text(app, checkbox_id)?;
            bounds_containing_text(app, controls_id)?;

            let mut items = vec![("file type", detail), ("trigger", trigger)];
            if let Some(scope_id) = scope_id {
                let scope = save_element_bounds(app, &format!("id:{scope_id}"))?;
                assert_inside(controls_id, controls, scope_id, scope);
                bounds_containing_text(app, scope_id)?;
                items.push(("scope", scope));
            }
            for (index, (first_name, first)) in items.iter().enumerate() {
                for (second_name, second) in items.iter().skip(index + 1) {
                    assert_apart(first_name, *first, second_name, *second);
                }
            }

            if compact {
                assert!(
                    controls.top() >= checkbox.bottom() - px(0.5),
                    "{row_id} should stack controls below its checkbox: {checkbox:?} {controls:?}"
                );
                assert!(
                    checkbox.top() < controls.top(),
                    "{row_id} checkbox should stay above the stacked controls: {checkbox:?} {controls:?}"
                );
                for (name, bounds) in &items {
                    assert!(
                        bounds.left() >= checkbox.left() + px(16.),
                        "{row_id} {name} should align under the checkbox label: {bounds:?} vs {checkbox:?}"
                    );
                }
            } else {
                assert!(
                    controls.left() >= checkbox.right() - px(0.5),
                    "{row_id} should keep controls beside the checkbox: {checkbox:?} {controls:?}"
                );
                let same_line = checkbox.top() + px(0.5) < controls.bottom()
                    && controls.top() + px(0.5) < checkbox.bottom();
                assert!(
                    same_line,
                    "{row_id} checkbox and controls should share a line: {checkbox:?} {controls:?}"
                );
            }
            detail_rights.push(detail.right().0);
            trigger_rights.push(trigger.right().0);
        }
        if columns_aligned {
            for (name, rights) in [("file type", detail_rights), ("trigger", trigger_rights)] {
                let min = rights.iter().copied().fold(f32::INFINITY, f32::min);
                let max = rights.iter().copied().fold(f32::NEG_INFINITY, f32::max);
                assert!(
                    max - min <= 1.5,
                    "{name} columns do not align across action rows: {rights:?}"
                );
            }
        }
        Ok(())
    }

    fn wait_save_actions_stacked(app: &mut Headless) -> Result<(), String> {
        app.wait_until(
            "save action controls stacked below checkbox",
            std::time::Duration::from_secs(2),
            |screen| {
                let checkbox = screen.layout("id:save.reformat-checkbox").ok().flatten();
                let controls = screen.layout("id:save.reformat-controls").ok().flatten();
                matches!(
                    (checkbox, controls),
                    (Some(checkbox), Some(controls))
                        if controls.bounds.top() >= checkbox.bounds.bottom() - px(0.5)
                )
            },
        )
    }

    fn wait_save_actions_inline(app: &mut Headless) -> Result<(), String> {
        app.wait_until(
            "save action controls beside checkbox",
            std::time::Duration::from_secs(2),
            |screen| {
                let checkbox = screen.layout("id:save.reformat-checkbox").ok().flatten();
                let controls = screen.layout("id:save.reformat-controls").ok().flatten();
                matches!(
                    (checkbox, controls),
                    (Some(checkbox), Some(controls))
                        if controls.bounds.left() >= checkbox.bounds.right() - px(0.5)
                )
            },
        )
    }

    fn wait_settings_split_left(app: &mut Headless, min_left: f32) -> Result<(), String> {
        app.wait_until(
            "settings page moved after splitter drag",
            std::time::Duration::from_secs(2),
            |screen| {
                screen
                    .layout("id:settings-page-scroll")
                    .ok()
                    .flatten()
                    .is_some_and(|layout| layout.bounds.left() >= px(min_left))
            },
        )
    }

    #[test]
    fn save_actions_layout_stacks_in_narrow_window_in_english_and_russian() -> Result<(), String> {
        let mut app = start_save_actions_settings(Size::new(px(720.), px(560.)));
        app.wait_for("id:save.actions")?;
        let cases = [
            (
                crate::i18n::LanguageOption::En,
                "Reformat code",
                "Whole file",
                "All file types",
                "Any save",
                "Project Profile",
                "For this project",
            ),
            (
                crate::i18n::LanguageOption::Ru,
                "Форматировать код",
                "Весь файл",
                "Все типы файлов",
                "Всегда",
                "Профиль проекта",
                "Для этого проекта",
            ),
        ];
        for (lang, reformat, whole, types, any, profile, project) in cases {
            set_save_actions_locale(&mut app, lang)?;
            app.wait_for(&format!("text:{reformat}"))?;
            app.wait_for(&format!("text:{whole}"))?;
            app.wait_for(&format!("text:{types}"))?;
            app.wait_for(&format!("text:{any}"))?;
            app.wait_for(&format!("text:{profile}"))?;
            app.wait_for(&format!("text:{project}"))?;
            wait_save_actions_stacked(&mut app)?;
            assert_save_actions_layout(&app, 720., true, true)?;
        }
        Ok(())
    }

    #[test]
    fn save_actions_layout_keeps_columns_on_one_line_at_default_width_in_english_and_russian()
    -> Result<(), String> {
        let mut app = start_save_actions_settings(Size::new(px(980.), px(750.)));
        app.wait_for("id:save.actions")?;
        let cases = [
            (
                crate::i18n::LanguageOption::En,
                "Reformat code",
                "Whole file",
                "All file types",
                "Any save",
            ),
            (
                crate::i18n::LanguageOption::Ru,
                "Форматировать код",
                "Весь файл",
                "Все типы файлов",
                "Всегда",
            ),
        ];
        for (lang, reformat, whole, types, any) in cases {
            set_save_actions_locale(&mut app, lang)?;
            app.wait_for(&format!("text:{reformat}"))?;
            app.wait_for(&format!("text:{whole}"))?;
            app.wait_for(&format!("text:{types}"))?;
            app.wait_for(&format!("text:{any}"))?;
            wait_save_actions_inline(&mut app)?;
            assert_save_actions_layout(&app, 980., false, true)?;
        }
        Ok(())
    }

    #[test]
    fn save_actions_keep_selections_readable_across_scope_and_splitter_changes()
    -> Result<(), String> {
        let mut app = start_save_actions_settings(Size::new(px(720.), px(560.)));
        app.wait_for("id:save.reformat-checkbox")?;
        wait_save_actions_stacked(&mut app)?;
        assert!(!app.screen().enabled("id:save.reformat-scope")?);
        assert_save_actions_layout(&app, 720., true, true)?;

        app.press("id:save.reformat-checkbox")?;
        app.wait_until(
            "reformat scope enabled",
            std::time::Duration::from_secs(2),
            |screen| screen.enabled("id:save.reformat-scope") == Ok(true),
        )?;
        assert_eq!(
            app.screen()
                .accessibility_state("id:save.reformat-checkbox")?
                .checked,
            Some(nsh_core::Checked::True)
        );

        app.press("Whole file")?;
        app.wait_for("Changed lines")?;
        app.press("Changed lines")?;
        app.wait_for_gone("Whole file", std::time::Duration::from_secs(2))?;
        app.wait_for("text:Changed lines")?;

        app.press("id:save.optimize-checkbox")?;
        app.wait_until(
            "optimize imports checked",
            std::time::Duration::from_secs(2),
            |screen| {
                screen
                    .accessibility_state("id:save.optimize-checkbox")
                    .is_ok_and(|state| state.checked == Some(nsh_core::Checked::True))
            },
        )?;
        assert_save_actions_layout(&app, 720., true, true)?;

        // Narrow the content panel to its minimum by dragging the sidebar to
        // its widest allowed size; the trailing columns must wrap instead of
        // leaving the viewport while the selections stay intact.
        app.drag(
            "role:adjustable",
            nsh_core::geometry::point(px(50.), px(0.)),
            Default::default(),
        )?;
        wait_settings_split_left(&mut app, 339.5)?;
        assert_eq!(
            app.screen()
                .accessibility_state("id:save.reformat-checkbox")?
                .checked,
            Some(nsh_core::Checked::True)
        );
        assert_eq!(
            app.screen()
                .accessibility_state("id:save.optimize-checkbox")?
                .checked,
            Some(nsh_core::Checked::True)
        );
        assert!(app.screen().enabled("id:save.reformat-scope")?);
        app.wait_for("text:Changed lines")?;
        app.wait_for("text:All file types")?;
        app.wait_for("text:Any save")?;
        assert_save_actions_layout(&app, 720., true, false)?;

        // Dragging the sidebar back to its minimum gives the content panel
        // room for aligned columns again.
        app.drag(
            "role:adjustable",
            nsh_core::geometry::point(px(-300.), px(0.)),
            Default::default(),
        )?;
        app.wait_until(
            "settings page expanded after splitter drag",
            std::time::Duration::from_secs(2),
            |screen| {
                screen
                    .layout("id:settings-page-scroll")
                    .ok()
                    .flatten()
                    .is_some_and(|layout| layout.bounds.left() <= px(192.0))
            },
        )?;
        assert_save_actions_layout(&app, 720., true, true)?;

        set_save_actions_locale(&mut app, crate::i18n::LanguageOption::Ru)?;
        app.wait_for("text:Форматировать код")?;
        app.wait_for("text:Изменённые строки")?;
        app.wait_for("text:Все типы файлов")?;
        app.wait_for("text:Всегда")?;
        assert_eq!(
            app.screen()
                .accessibility_state("id:save.reformat-checkbox")?
                .checked,
            Some(nsh_core::Checked::True)
        );
        assert_eq!(
            app.screen()
                .accessibility_state("id:save.optimize-checkbox")?
                .checked,
            Some(nsh_core::Checked::True)
        );
        assert!(app.screen().enabled("id:save.reformat-scope")?);
        assert_save_actions_layout(&app, 720., true, true)?;

        // Drag back to the narrowest content panel in Russian as well: the
        // long scope label wraps with the other columns instead of clipping.
        app.drag(
            "role:adjustable",
            nsh_core::geometry::point(px(150.), px(0.)),
            Default::default(),
        )?;
        wait_settings_split_left(&mut app, 339.5)?;
        assert!(app.screen().shows("Изменённые строки"));
        assert_save_actions_layout(&app, 720., true, false)?;
        Ok(())
    }

    static KEYMAP_LAYOUT_LOCALE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(2);

    fn set_keymap_layout_locale(locale: crate::i18n::LanguageOption) {
        let value = match locale {
            crate::i18n::LanguageOption::ZhCn => 0,
            crate::i18n::LanguageOption::ZhTw => 1,
            crate::i18n::LanguageOption::En => 2,
            crate::i18n::LanguageOption::Ru => 3,
        };
        KEYMAP_LAYOUT_LOCALE.store(value, std::sync::atomic::Ordering::SeqCst);
    }

    fn keymap_layout_locale() -> crate::i18n::LanguageOption {
        match KEYMAP_LAYOUT_LOCALE.load(std::sync::atomic::Ordering::SeqCst) {
            0 => crate::i18n::LanguageOption::ZhCn,
            1 => crate::i18n::LanguageOption::ZhTw,
            2 => crate::i18n::LanguageOption::En,
            _ => crate::i18n::LanguageOption::Ru,
        }
    }

    #[component]
    fn KeymapLayoutFixture() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(keymap_layout_locale());
        crate::plugins::initialize();
        store::mcp::test_support::prepare_test_workspace(std::path::PathBuf::from(
            "/samples/keymap-layout",
        ));
        store::seed_plugin_editor();
        crate::workbench::apply_keymap(open_deveco_core::KeymapSettings::default());
        store::open_preferences();
        store::select_settings_page(SettingsPage::Keymap);
        view()
            .size_full()
            .flex_col()
            .child(settings_window_content())
    }

    fn drag_settings_divider(app: &mut Headless, delta: f32) -> Result<(), String> {
        let screen = app.screen();
        for index in 0..screen.count("role:adjustable")? {
            let selector = format!("role:adjustable >> nth={index}");
            let Some(handle) = screen.layout(&selector)? else {
                continue;
            };
            let bounds = handle.bounds;
            if bounds.size.width < px(20.) && bounds.size.height > px(100.) {
                return app.drag(&selector, point(px(delta), px(0.)), Default::default());
            }
        }
        Err("settings sidebar handle not found".into())
    }

    fn assert_keymap_accessibility(
        app: &Headless,
        locale: &str,
        export: &str,
        restore: &str,
    ) -> Result<(), String> {
        for (id, name) in [
            ("keymap.preset.deveco", "DevEco (IntelliJ)"),
            ("keymap.preset.vscode", "VS Code"),
            ("keymap.preset.eclipse", "Eclipse"),
            ("keymap.preset.visual_studio", "Visual Studio"),
            ("keymap.export", export),
            ("keymap.restore", restore),
        ] {
            let node = app
                .screen()
                .accessibility(Some(&format!("id:{id}")))?
                .ok_or_else(|| format!("{locale}: {id} should expose accessibility"))?;
            assert_eq!(node.role, Some(AccessibilityRole::Button), "{locale}: {id}");
            assert_eq!(node.name, name, "{locale}: {id} accessible name");
            assert!(!node.disabled, "{locale}: {id} should be enabled");
        }
        Ok(())
    }

    fn assert_keymap_controls_layout(
        app: &Headless,
        locale: &str,
        width: f32,
        height: f32,
    ) -> Result<(), String> {
        let page = app
            .screen()
            .layout("id:keymap.page")?
            .ok_or_else(|| format!("{locale}: keymap page missing at {width}x{height}"))?;
        assert!(
            !page.hidden && !page.clipped,
            "{locale}: keymap page clipped at {width}x{height}: {:?}",
            page.bounds
        );
        assert!(
            page.bounds.left() >= px(-0.5)
                && page.bounds.right() <= px(width + 0.5)
                && page.bounds.top() >= px(-0.5)
                && page.bounds.bottom() <= px(height + 0.5),
            "{locale}: keymap page exceeds {width}x{height}: {:?}",
            page.bounds
        );
        let content_left = page.bounds.left() + px(15.5);
        let content_right = page.bounds.right() - px(15.5);
        let mut controls = Vec::new();
        for id in [
            "keymap.preset.deveco",
            "keymap.preset.vscode",
            "keymap.preset.eclipse",
            "keymap.preset.visual_studio",
            "keymap.export",
            "keymap.restore",
            "keymap.filter",
            "keymap.find-shortcut",
            "keymap.system-conflicts",
        ] {
            let layout = app
                .screen()
                .layout(&format!("id:{id}"))?
                .ok_or_else(|| format!("{locale}: {id} missing at {width}x{height}"))?;
            assert!(!layout.hidden, "{locale}: {id} hidden at {width}x{height}");
            assert!(
                !layout.clipped,
                "{locale}: {id} clipped at {width}x{height}: {:?}",
                layout.bounds
            );
            assert!(
                layout.bounds.left() >= content_left && layout.bounds.right() <= content_right,
                "{locale}: {id} exceeds keymap content at {width}x{height}: {:?} in {:?}",
                layout.bounds,
                page.bounds
            );
            assert!(
                layout.bounds.top() >= page.bounds.top() - px(0.5)
                    && layout.bounds.bottom() <= page.bounds.bottom() + px(0.5),
                "{locale}: {id} leaves keymap vertically at {width}x{height}: {:?} in {:?}",
                layout.bounds,
                page.bounds
            );
            if id.starts_with("keymap.preset.") || matches!(id, "keymap.export" | "keymap.restore")
            {
                bounds_containing_text(app, id)?;
            }
            controls.push((id, layout.bounds));
        }
        let header = app
            .screen()
            .layout("id:keymap.header")?
            .ok_or_else(|| format!("{locale}: keymap header missing at {width}x{height}"))?;
        assert!(
            !header.clipped,
            "{locale}: keymap header clipped at {width}x{height}"
        );
        for (id, bounds) in &controls[..6] {
            assert!(
                bounds.left() >= header.bounds.left() - px(0.5)
                    && bounds.right() <= header.bounds.right() + px(0.5)
                    && bounds.top() >= header.bounds.top() - px(0.5)
                    && bounds.bottom() <= header.bounds.bottom() + px(0.5),
                "{locale}: {id} leaves keymap header at {width}x{height}: {bounds:?} in {:?}",
                header.bounds
            );
        }
        let toolbar = app
            .screen()
            .layout("id:keymap.toolbar")?
            .ok_or_else(|| format!("{locale}: keymap toolbar missing at {width}x{height}"))?;
        assert!(
            !toolbar.clipped,
            "{locale}: keymap toolbar clipped at {width}x{height}"
        );
        for (id, bounds) in &controls[6..] {
            assert!(
                bounds.left() >= toolbar.bounds.left() - px(0.5)
                    && bounds.right() <= toolbar.bounds.right() + px(0.5)
                    && bounds.top() >= toolbar.bounds.top() - px(0.5)
                    && bounds.bottom() <= toolbar.bounds.bottom() + px(0.5),
                "{locale}: {id} leaves keymap toolbar at {width}x{height}: {bounds:?} in {:?}",
                toolbar.bounds
            );
        }
        for (index, (first_id, first)) in controls.iter().enumerate() {
            for (second_id, second) in controls.iter().skip(index + 1) {
                let overlap_x = first.left() < second.right() - px(0.5)
                    && second.left() < first.right() - px(0.5);
                let overlap_y = first.top() < second.bottom() - px(0.5)
                    && second.top() < first.bottom() - px(0.5);
                assert!(
                    !(overlap_x && overlap_y),
                    "{locale}: {first_id} overlaps {second_id} at {width}x{height}: {first:?} {second:?}"
                );
            }
        }
        Ok(())
    }

    #[test]
    fn keymap_header_and_toolbar_fit_inside_content_across_locales_widths_and_split_drags()
    -> Result<(), String> {
        struct Case {
            lang: crate::i18n::LanguageOption,
            name: &'static str,
            export: &'static str,
            restore: &'static str,
        }
        let cases = [
            Case {
                lang: crate::i18n::LanguageOption::En,
                name: "en",
                export: "Export Keymap",
                restore: "Restore Defaults",
            },
            Case {
                lang: crate::i18n::LanguageOption::Ru,
                name: "ru",
                export: "Экспортировать раскладку",
                restore: "Сбросить всё",
            },
            Case {
                lang: crate::i18n::LanguageOption::ZhCn,
                name: "zh-CN",
                export: "导出按键映射",
                restore: "恢复默认值",
            },
            Case {
                lang: crate::i18n::LanguageOption::ZhTw,
                name: "zh-TW",
                export: "匯出按鍵對應",
                restore: "還原預設值",
            },
        ];
        for case in cases {
            set_keymap_layout_locale(case.lang);
            let mut config = EngineConfig::new(nsh_testing::windowed_root::<KeymapLayoutFixture>());
            config.environment.os = nsh_core::platform::Os::MacOs;
            config.environment.idiom = nsh_core::platform::Idiom::Desktop;
            config.viewport = Size::new(Points(980.0), Points(750.0));
            let mut app = Headless::start(config).map_err(|error| error.to_string())?;
            app.wait_for("id:keymap.page")?;
            app.wait_for("id:keymap.header")?;
            app.wait_for("id:keymap.toolbar")?;
            assert_keymap_accessibility(&app, case.name, case.export, case.restore)?;

            for (width, height) in [(1280.0, 820.0), (980.0, 750.0), (720.0, 560.0)] {
                app.set_viewport(Size::new(Points(width), Points(height)))?;
                app.wait_for("id:keymap.page")?;
                assert_keymap_controls_layout(&app, case.name, width, height)?;
            }

            app.set_viewport(Size::new(Points(980.0), Points(750.0)))?;
            app.wait_for("id:keymap.page")?;
            let initial_left = app
                .screen()
                .layout("id:keymap.page")?
                .unwrap()
                .bounds
                .left();
            drag_settings_divider(&mut app, 150.0)?;
            app.wait_for("id:keymap.page")?;
            let expanded_left = app
                .screen()
                .layout("id:keymap.page")?
                .unwrap()
                .bounds
                .left();
            assert!(
                expanded_left > initial_left + px(80.),
                "{}: sidebar did not expand: {initial_left:?} -> {expanded_left:?}",
                case.name
            );
            assert_keymap_controls_layout(&app, case.name, 980.0, 750.0)?;

            app.set_viewport(Size::new(Points(720.0), Points(560.0)))?;
            app.wait_for("id:keymap.page")?;
            assert_keymap_controls_layout(&app, case.name, 720.0, 560.0)?;

            app.set_viewport(Size::new(Points(980.0), Points(750.0)))?;
            app.wait_for("id:keymap.page")?;
            for _ in 0..3 {
                drag_settings_divider(&mut app, -150.0)?;
            }
            app.wait_for("id:keymap.page")?;
            let narrowed_left = app
                .screen()
                .layout("id:keymap.page")?
                .unwrap()
                .bounds
                .left();
            assert!(
                narrowed_left < initial_left - px(50.),
                "{}: sidebar did not shrink: {initial_left:?} -> {narrowed_left:?}",
                case.name
            );
            assert_keymap_controls_layout(&app, case.name, 980.0, 750.0)?;
        }
        set_keymap_layout_locale(crate::i18n::LanguageOption::ZhCn);
        Ok(())
    }

    const UPDATES_LOCALE_STRIP_HEIGHT: f32 = 36.0;

    #[derive(Clone, Copy)]
    struct UpdatesLocaleCase {
        lang: crate::i18n::LanguageOption,
        button_id: &'static str,
        automatic: &'static str,
        stable: &'static str,
        preview: &'static str,
    }

    const UPDATES_LOCALES: [UpdatesLocaleCase; 4] = [
        UpdatesLocaleCase {
            lang: crate::i18n::LanguageOption::En,
            button_id: "updates.locale.en",
            automatic: "Automatically check updates for",
            stable: "Release Channel",
            preview: "Beta Channel",
        },
        UpdatesLocaleCase {
            lang: crate::i18n::LanguageOption::ZhCn,
            button_id: "updates.locale.zh-cn",
            automatic: "自动检查更新",
            stable: "正式版通道",
            preview: "预览版通道",
        },
        UpdatesLocaleCase {
            lang: crate::i18n::LanguageOption::ZhTw,
            button_id: "updates.locale.zh-tw",
            automatic: "自動檢查更新",
            stable: "正式版通道",
            preview: "預覽版通道",
        },
        UpdatesLocaleCase {
            lang: crate::i18n::LanguageOption::Ru,
            button_id: "updates.locale.ru",
            automatic: "Проверять обновления автоматически",
            stable: "Стабильный канал",
            preview: "Бета-канал",
        },
    ];

    fn updates_locale_strip() -> View {
        let mut strip = view()
            .test_id("updates.locales")
            .h(px(UPDATES_LOCALE_STRIP_HEIGHT))
            .w_full()
            .flex_shrink_0()
            .flex_row()
            .items_center()
            .gap_1()
            .px_2();
        for (id, lang) in [
            ("updates.locale.en", crate::i18n::LanguageOption::En),
            ("updates.locale.zh-cn", crate::i18n::LanguageOption::ZhCn),
            ("updates.locale.zh-tw", crate::i18n::LanguageOption::ZhTw),
            ("updates.locale.ru", crate::i18n::LanguageOption::Ru),
        ] {
            strip = strip.child(
                secondary_button(lang.tag(), move || crate::i18n::apply_locale(lang)).test_id(id),
            );
        }
        strip
    }

    #[component]
    fn UpdatesSettingsFixture() -> impl IntoElement {
        crate::projects::test_scope();
        crate::projects::test_focus_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::quick_preference(|p| {
            p.maintenance.automatic = false;
            p.maintenance.channel = open_deveco_core::UpdateChannel::Stable;
            p.maintenance.ignored_version = None;
        });
        store::open_preferences();
        store::select_settings_page(SettingsPage::Updates);
        store::edit_pref(|p| {
            p.maintenance.automatic = false;
            p.maintenance.channel = open_deveco_core::UpdateChannel::Stable;
            p.maintenance.ignored_version = None;
        });
        view()
            .size_full()
            .flex_col()
            .child(updates_locale_strip())
            .child(
                view()
                    .flex_1()
                    .min_h(px(0.))
                    .w_full()
                    .child(settings_window_content()),
            )
    }

    #[component]
    fn UpdatesFocusFixture() -> impl IntoElement {
        crate::projects::test_scope();
        crate::projects::test_focus_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::quick_preference(|p| {
            p.maintenance.automatic = false;
            p.maintenance.channel = open_deveco_core::UpdateChannel::Stable;
            p.maintenance.ignored_version = None;
        });
        store::edit_pref(|p| {
            p.maintenance.automatic = false;
            p.maintenance.channel = open_deveco_core::UpdateChannel::Stable;
            p.maintenance.ignored_version = None;
        });
        view()
            .size_full()
            .flex_col()
            .child(updates_locale_strip())
            .child(
                scroll()
                    .test_id("updates.focus-viewport")
                    .w_full()
                    .flex_1()
                    .min_h(px(0.))
                    .min_w(px(0.))
                    .child(
                        view()
                            .w_full()
                            .min_w(px(0.))
                            .flex_col()
                            .flex_shrink_0()
                            .px_5()
                            .pb_4()
                            .child(
                                view().py_2().child(
                                    text_field()
                                        .auto_focus(true)
                                        .w(px(120.))
                                        .test_id("updates.focus-anchor"),
                                ),
                            )
                            .child(crate::maintenance::update_settings()),
                    ),
            )
    }

    struct UpdatesLayoutService;

    impl open_deveco_core::AppMaintenanceService for UpdatesLayoutService {
        fn check_update(
            &self,
            _: open_deveco_core::UpdateChannel,
            _: &str,
        ) -> open_deveco_core::CoreResult<Option<open_deveco_core::AppUpdateInfo>> {
            Ok(None)
        }

        fn export_bundle(
            &self,
            _: &[(String, String)],
        ) -> open_deveco_core::CoreResult<open_deveco_core::DiagnosticBundle> {
            Err(open_deveco_core::CoreError::NotImplemented(
                "diagnostic bundle",
            ))
        }

        fn take_crash_report(&self) -> Option<std::path::PathBuf> {
            None
        }

        fn memory_bytes(&self) -> Option<u64> {
            Some(0)
        }
    }

    fn bounds_within(
        inner: nsh_core::geometry::Bounds<Points>,
        outer: nsh_core::geometry::Bounds<Points>,
    ) -> bool {
        inner.left() + px(0.5) >= outer.left()
            && inner.right() - px(0.5) <= outer.right()
            && inner.top() + px(0.5) >= outer.top()
            && inner.bottom() - px(0.5) <= outer.bottom()
    }

    fn bounds_overlap(
        first: nsh_core::geometry::Bounds<Points>,
        second: nsh_core::geometry::Bounds<Points>,
    ) -> bool {
        first.left() < second.right()
            && second.left() < first.right()
            && first.top() < second.bottom()
            && second.top() < first.bottom()
    }

    fn layout_node_is_descendant(
        nodes: &[nsh_testing::LayoutNode],
        node: &nsh_testing::LayoutNode,
        root: nsh_core::NodeId,
    ) -> bool {
        let mut parent = node.parent;
        for _ in 0..64 {
            if parent == root {
                return true;
            }
            if parent == nsh_core::ROOT_ID {
                return false;
            }
            let Some(ancestor) = nodes.iter().find(|candidate| candidate.id == parent) else {
                return false;
            };
            parent = ancestor.parent;
        }
        false
    }

    fn assert_updates_checkbox(
        app: &Headless,
        viewport_id: &str,
        expected_label: &str,
    ) -> Result<nsh_core::geometry::Bounds<Points>, String> {
        let viewport = app
            .screen()
            .layout(viewport_id)?
            .ok_or_else(|| format!("missing content viewport {viewport_id}"))?;
        let checkbox = app
            .screen()
            .layout("id:maintenance.automatic")?
            .ok_or_else(|| "missing automatic updates checkbox".to_owned())?;
        assert!(!checkbox.hidden, "automatic updates checkbox hidden");
        assert!(
            !checkbox.clipped,
            "automatic updates checkbox clipped: {:?}",
            checkbox.bounds
        );
        assert!(
            bounds_within(checkbox.bounds, viewport.bounds),
            "automatic updates checkbox leaves content viewport: {:?} in {:?}",
            checkbox.bounds,
            viewport.bounds
        );
        let bounds = bounds_containing_text(app, "maintenance.automatic")?;
        let nodes = app.screen().layout_nodes();
        let root = nodes
            .iter()
            .find(|node| node.test_id.as_deref() == Some("maintenance.automatic"))
            .ok_or_else(|| "missing automatic updates layout node".to_owned())?;
        let label_found = nodes
            .iter()
            .filter(|node| layout_node_is_descendant(&nodes, node, root.id))
            .filter_map(|node| node.text.as_ref())
            .any(|text| text.text.text == expected_label);
        assert!(
            label_found,
            "automatic updates checkbox should show {expected_label:?}"
        );
        Ok(bounds)
    }

    fn assert_updates_channel_selector(
        app: &Headless,
        viewport_id: &str,
        expected_label: &str,
    ) -> Result<nsh_core::geometry::Bounds<Points>, String> {
        let viewport = app
            .screen()
            .layout(viewport_id)?
            .ok_or_else(|| format!("missing content viewport {viewport_id}"))?;
        let selector = app
            .screen()
            .layout("id:maintenance.channel")?
            .ok_or_else(|| "missing update channel selector".to_owned())?;
        assert!(!selector.hidden, "update channel selector hidden");
        assert!(
            !selector.clipped,
            "update channel selector clipped: {:?}",
            selector.bounds
        );
        assert!(
            bounds_within(selector.bounds, viewport.bounds),
            "update channel selector leaves content viewport: {:?} in {:?}",
            selector.bounds,
            viewport.bounds
        );
        // The 2pt keyboard focus outline must stay inside the content viewport.
        assert!(
            selector.bounds.left() - px(2.) >= viewport.bounds.left() - px(0.5)
                && selector.bounds.right() + px(2.) <= viewport.bounds.right() + px(0.5),
            "update channel focus outline leaves content viewport: {:?} in {:?}",
            selector.bounds,
            viewport.bounds
        );

        let bounds = bounds_containing_text(app, "maintenance.channel")?;
        let nodes = app.screen().layout_nodes();
        let root = nodes
            .iter()
            .find(|node| node.test_id.as_deref() == Some("maintenance.channel"))
            .ok_or_else(|| "missing update channel layout node".to_owned())?;
        let mut label_found = false;
        let mut icons = 0;
        for node in nodes
            .iter()
            .filter(|node| layout_node_is_descendant(&nodes, node, root.id))
        {
            if let Some(text) = &node.text {
                if text.text.text == expected_label {
                    label_found = true;
                }
                assert!(
                    bounds_within(node.bounds, bounds),
                    "update channel text {:?} escapes selector: {:?} in {bounds:?}",
                    text.text.text,
                    node.bounds
                );
            }
            if matches!(node.kind, nsh_core::ViewKind::Canvas) {
                icons += 1;
                assert!(
                    bounds_within(node.bounds, bounds)
                        && bounds_within(node.bounds, viewport.bounds),
                    "update channel icon leaves selector or viewport: {:?} in {bounds:?} / {:?}",
                    node.bounds,
                    viewport.bounds
                );
            }
        }
        assert!(
            label_found,
            "update channel selector should show current channel {expected_label:?}"
        );
        assert!(
            icons >= 2,
            "update channel selector should keep its leading icon and dropdown arrow, saw {icons}"
        );
        Ok(selector.bounds)
    }

    fn wait_for_channel_label(app: &mut Headless, expected: &'static str) -> Result<(), String> {
        app.wait_until(
            "update channel label",
            std::time::Duration::from_secs(2),
            move |screen| {
                screen
                    .accessibility(Some("id:maintenance.channel"))
                    .ok()
                    .flatten()
                    .and_then(|node| node.label)
                    .as_deref()
                    == Some(expected)
            },
        )
    }

    #[test]
    fn updates_settings_row_stays_inside_content_viewport_across_locales_and_widths()
    -> Result<(), String> {
        let _lock = crate::maintenance::SERVICE_TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let _service =
            crate::maintenance::set_test_service(Some(std::sync::Arc::new(UpdatesLayoutService)));

        let mut config = EngineConfig::new(nsh_testing::windowed_root::<UpdatesSettingsFixture>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.environment.color_scheme = nsh_core::platform::ColorScheme::Light;
        config.viewport = Size::new(px(720.), px(560. + UPDATES_LOCALE_STRIP_HEIGHT));
        let mut app = Headless::start(config).map_err(|error| error.to_string())?;
        app.wait_for("id:settings-page-scroll")?;
        app.wait_for("id:maintenance.channel")?;

        for locale in UPDATES_LOCALES {
            app.press(locale.button_id)?;
            app.wait_for(locale.automatic)?;
            for (width, height) in [(720.0_f32, 560.0_f32), (980.0, 750.0)] {
                app.set_viewport(Size::new(
                    px(width),
                    px(height + UPDATES_LOCALE_STRIP_HEIGHT),
                ))?;
                app.wait_for("id:maintenance.channel")?;
                let checkbox =
                    assert_updates_checkbox(&app, "id:settings-page-scroll", locale.automatic)?;
                let selector = assert_updates_channel_selector(
                    &app,
                    "id:settings-page-scroll",
                    locale.stable,
                )?;
                assert!(
                    !bounds_overlap(checkbox, selector),
                    "channel selector overlaps checkbox in {} at {width}x{height}: {checkbox:?} vs {selector:?}",
                    locale.lang.tag()
                );
                if width <= 720.0
                    && matches!(
                        locale.lang,
                        crate::i18n::LanguageOption::En | crate::i18n::LanguageOption::Ru
                    )
                {
                    assert!(
                        selector.top() >= checkbox.bottom() - px(0.5),
                        "long updates row should move the selector to the next line in {} at {width}x{height}: {checkbox:?} vs {selector:?}",
                        locale.lang.tag()
                    );
                }
                if width <= 720.0 {
                    app.press("id:maintenance.channel")?;
                    app.wait_for(locale.preview)?;
                    app.press(locale.preview)?;
                    wait_for_channel_label(&mut app, locale.preview)?;
                    assert_updates_channel_selector(
                        &app,
                        "id:settings-page-scroll",
                        locale.preview,
                    )?;

                    app.press("id:maintenance.channel")?;
                    app.wait_for(locale.stable)?;
                    app.press(locale.stable)?;
                    wait_for_channel_label(&mut app, locale.stable)?;
                    assert_updates_channel_selector(
                        &app,
                        "id:settings-page-scroll",
                        locale.stable,
                    )?;
                }
            }
        }

        app.press("updates.locale.en")?;
        app.wait_for("Automatically check updates for")?;
        Ok(())
    }

    #[test]
    fn updates_channel_selector_keeps_keyboard_focus_inside_content_viewport_across_locales()
    -> Result<(), String> {
        let _lock = crate::maintenance::SERVICE_TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let _service =
            crate::maintenance::set_test_service(Some(std::sync::Arc::new(UpdatesLayoutService)));

        let mut config = EngineConfig::new(nsh_testing::windowed_root::<UpdatesFocusFixture>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.environment.color_scheme = nsh_core::platform::ColorScheme::Light;
        config.viewport = Size::new(px(429.), px(560.));
        let mut app = Headless::start(config).map_err(|error| error.to_string())?;
        app.wait_for("id:updates.focus-viewport")?;
        app.wait_for("id:maintenance.channel")?;

        let mut current = open_deveco_core::UpdateChannel::Stable;
        for locale in UPDATES_LOCALES {
            app.press(locale.button_id)?;
            app.wait_for(locale.automatic)?;
            app.type_text("id:updates.focus-anchor", "x")?;
            app.press_key("tab")?;
            app.press_key("tab")?;
            let current_label = if current == open_deveco_core::UpdateChannel::Stable {
                locale.stable
            } else {
                locale.preview
            };
            assert_updates_channel_selector(&app, "id:updates.focus-viewport", current_label)?;

            let target = if current == open_deveco_core::UpdateChannel::Stable {
                open_deveco_core::UpdateChannel::Preview
            } else {
                open_deveco_core::UpdateChannel::Stable
            };
            app.press_key("down")?;
            app.wait_for(locale.preview)?;
            app.wait_for(locale.stable)?;
            if target == open_deveco_core::UpdateChannel::Stable {
                app.press_key("down")?;
            }
            app.press_key("enter")?;
            let target_label = if target == open_deveco_core::UpdateChannel::Stable {
                locale.stable
            } else {
                locale.preview
            };
            wait_for_channel_label(&mut app, target_label)?;
            assert_updates_channel_selector(&app, "id:updates.focus-viewport", target_label)?;
            current = target;
        }

        app.press("updates.locale.en")?;
        app.wait_for("Automatically check updates for")?;
        Ok(())
    }

    #[test]
    fn unavailable_updates_channel_selector_stays_inside_content_viewport_and_ignores_input()
    -> Result<(), String> {
        let _lock = crate::maintenance::SERVICE_TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let _service = crate::maintenance::set_test_service(None);

        let mut config = EngineConfig::new(nsh_testing::windowed_root::<UpdatesFocusFixture>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.environment.color_scheme = nsh_core::platform::ColorScheme::Light;
        config.viewport = Size::new(px(429.), px(560.));
        let mut app = Headless::start(config).map_err(|error| error.to_string())?;
        app.wait_for("id:updates.focus-viewport")?;
        app.wait_for("id:maintenance.channel")?;

        for locale in UPDATES_LOCALES {
            app.press(locale.button_id)?;
            app.wait_for(locale.automatic)?;
            assert_updates_checkbox(&app, "id:updates.focus-viewport", locale.automatic)?;
            assert_updates_channel_selector(&app, "id:updates.focus-viewport", locale.stable)?;
            assert!(!app.screen().enabled("id:maintenance.channel")?);
            let accessibility = app
                .screen()
                .accessibility(Some("id:maintenance.channel"))?
                .ok_or_else(|| "channel selector should expose accessibility".to_owned())?;
            assert!(accessibility.disabled);
            let style = app
                .screen()
                .view_style("id:maintenance.channel")?
                .ok_or_else(|| "channel selector should expose style".to_owned())?;
            assert!((style.opacity - 0.45).abs() < 1e-6);

            app.type_text("id:updates.focus-anchor", "x")?;
            app.press_key("tab")?;
            app.press_key("down")?;
            assert!(app.screen().layout(locale.preview)?.is_none());
            wait_for_channel_label(&mut app, locale.stable)?;
        }

        app.press("updates.locale.en")?;
        app.wait_for("Automatically check updates for")?;
        let press = app.press("id:maintenance.channel");
        assert!(
            press.is_err(),
            "disabled channel selector should reject presses"
        );
        assert!(app.screen().layout("Beta Channel")?.is_none());
        wait_for_channel_label(&mut app, "Release Channel")?;
        Ok(())
    }

    const ASSISTANT_LOCALE_STRIP_HEIGHT: f32 = 36.0;

    #[derive(Clone, Copy)]
    struct AssistantLocaleCase {
        lang: crate::i18n::LanguageOption,
        button_id: &'static str,
        imports: &'static str,
    }

    const ASSISTANT_LOCALES: [AssistantLocaleCase; 3] = [
        AssistantLocaleCase {
            lang: crate::i18n::LanguageOption::En,
            button_id: "assistant.locale.en",
            imports: "Share imported names and kinds from open files (up to 1 KiB)",
        },
        AssistantLocaleCase {
            lang: crate::i18n::LanguageOption::Ru,
            button_id: "assistant.locale.ru",
            imports: "Передавать имена и типы импортированных символов из открытых файлов (до 1 КиБ)",
        },
        AssistantLocaleCase {
            lang: crate::i18n::LanguageOption::ZhCn,
            button_id: "assistant.locale.zh-cn",
            imports: "补全时附带来自已打开文件的导入符号名称和类型（最多 1 KiB）",
        },
    ];

    fn assistant_locale_strip() -> View {
        let mut strip = view()
            .test_id("assistant.locales")
            .h(px(ASSISTANT_LOCALE_STRIP_HEIGHT))
            .w_full()
            .flex_shrink_0()
            .flex_row()
            .items_center()
            .gap_1()
            .px_2();
        for (id, lang) in [
            ("assistant.locale.en", crate::i18n::LanguageOption::En),
            ("assistant.locale.ru", crate::i18n::LanguageOption::Ru),
            ("assistant.locale.zh-cn", crate::i18n::LanguageOption::ZhCn),
        ] {
            strip = strip.child(
                secondary_button(lang.tag(), move || crate::i18n::apply_locale(lang)).test_id(id),
            );
        }
        strip
    }

    #[component]
    fn AssistantSettingsLayoutFixture() -> impl IntoElement {
        crate::projects::test_scope();
        crate::projects::test_focus_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::select_settings_page(SettingsPage::Assistant);
        view()
            .size_full()
            .flex_col()
            .child(assistant_locale_strip())
            .child(
                view()
                    .flex_1()
                    .min_h(px(0.))
                    .w_full()
                    .child(settings_window_content()),
            )
    }

    struct AssistantImportsLayout {
        checkbox: nsh_core::geometry::Bounds<Points>,
        label: nsh_core::geometry::Bounds<Points>,
        indicator: nsh_core::geometry::Bounds<Points>,
    }

    fn assistant_imports_layout(
        app: &Headless,
        label: &str,
    ) -> Result<AssistantImportsLayout, String> {
        let nodes = app.screen().layout_nodes();
        let root = nodes
            .iter()
            .find(|node| node.test_id.as_deref() == Some("ai.completion_imports"))
            .ok_or_else(|| "missing completion imports checkbox".to_owned())?;
        let label_node = nodes
            .iter()
            .filter(|node| layout_node_is_descendant(&nodes, node, root.id))
            .find(|node| {
                node.text
                    .as_ref()
                    .is_some_and(|text| text.text.text == label)
            })
            .ok_or_else(|| format!("missing completion imports label {label:?}"))?;
        let indicator = nodes
            .iter()
            .find(|node| node.parent == root.id && node.text.is_none())
            .ok_or_else(|| "missing completion imports indicator".to_owned())?;
        Ok(AssistantImportsLayout {
            checkbox: root.bounds,
            label: label_node.bounds,
            indicator: indicator.bounds,
        })
    }

    #[test]
    fn assistant_completion_imports_wraps_and_toggles_from_label_across_locales_widths_and_text_scale()
    -> Result<(), String> {
        let mut config =
            EngineConfig::new(nsh_testing::windowed_root::<AssistantSettingsLayoutFixture>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.environment.color_scheme = nsh_core::platform::ColorScheme::Light;
        config.viewport = Size::new(px(720.), px(560. + ASSISTANT_LOCALE_STRIP_HEIGHT));
        let mut app = Headless::start(config).map_err(|error| error.to_string())?;
        app.wait_for("id:settings-page-scroll")?;
        app.wait_for("id:ai.completion_imports")?;

        for locale in ASSISTANT_LOCALES {
            app.press(locale.button_id)?;
            app.wait_for(&format!("text:{}", locale.imports))?;
            for (width, height) in [(720.0_f32, 560.0_f32), (980.0, 750.0)] {
                for scale in [1.0_f32, 2.0] {
                    app.set_environment("interface font size", |env| env.font_scale = scale)?;
                    app.set_viewport(Size::new(
                        px(width),
                        px(height + ASSISTANT_LOCALE_STRIP_HEIGHT),
                    ))?;
                    app.wait_for("id:ai.completion_imports")?;
                    app.wait_until(
                        &format!(
                            "{} completion imports at {width}x{height} scale {scale}",
                            locale.lang.tag()
                        ),
                        std::time::Duration::from_secs(2),
                        |screen| {
                            screen
                                .span_style(&format!("text:{}", locale.imports))
                                .is_ok_and(|style| (style.font_size.0 - 13.0 * scale).abs() < 0.5)
                        },
                    )?;
                    reveal_in_scroll(
                        &mut app,
                        "id:settings-page-scroll",
                        "id:ai.completion_imports",
                    )?;

                    let checkbox_layout = app
                        .screen()
                        .layout("id:ai.completion_imports")?
                        .ok_or_else(|| "missing completion imports checkbox layout".to_owned())?;
                    assert!(
                        !checkbox_layout.clipped,
                        "{}: completion imports checkbox clipped at {width}x{height} scale {scale}: {:?}",
                        locale.lang.tag(),
                        checkbox_layout.bounds
                    );
                    let scroll = app
                        .screen()
                        .layout("id:settings-page-scroll")?
                        .ok_or_else(|| "missing settings page scroll".to_owned())?;
                    let layout = assistant_imports_layout(&app, locale.imports)?;
                    assert_inside(
                        "settings page scroll",
                        scroll.bounds,
                        "completion imports checkbox",
                        layout.checkbox,
                    );
                    assert_inside(
                        "completion imports checkbox",
                        layout.checkbox,
                        "completion imports label",
                        layout.label,
                    );
                    assert_inside(
                        "completion imports checkbox",
                        layout.checkbox,
                        "completion imports indicator",
                        layout.indicator,
                    );
                    assert_inside(
                        "settings page scroll",
                        scroll.bounds,
                        "completion imports label",
                        layout.label,
                    );
                    assert!(
                        layout.checkbox.left() >= px(-0.5)
                            && layout.checkbox.right() <= px(width + 0.5),
                        "{}: completion imports checkbox leaves viewport at {width}x{height} scale {scale}: {:?}",
                        locale.lang.tag(),
                        layout.checkbox
                    );
                    assert!(
                        layout.label.right() - px(0.5) <= layout.checkbox.right()
                            && layout.label.bottom() - px(0.5) <= layout.checkbox.bottom(),
                        "{}: completion imports label escapes its row at {width}x{height} scale {scale}: {:?} in {:?}",
                        locale.lang.tag(),
                        layout.label,
                        layout.checkbox
                    );

                    let style = app
                        .screen()
                        .span_style(&format!("text:{}", locale.imports))?;
                    let line_height = if style.line_height.0 > 0.0 {
                        style.line_height.0
                    } else {
                        style.font_size.0 * 1.25
                    };
                    assert!(
                        layout.checkbox.size.height.0 + 0.5 >= layout.label.size.height.0,
                        "{}: row did not grow around its label at {width}x{height} scale {scale}: {:?} in {:?}",
                        locale.lang.tag(),
                        layout.label,
                        layout.checkbox
                    );
                    // The headless text engine advances every glyph by the same
                    // width, so the short Chinese label only breaks at narrow
                    // widths once the text scale doubles.
                    let must_wrap = scale > 1.0
                        || matches!(
                            locale.lang,
                            crate::i18n::LanguageOption::En | crate::i18n::LanguageOption::Ru
                        );
                    if width <= 720.0 && must_wrap {
                        assert!(
                            layout.label.size.height.0 > line_height * 1.5,
                            "{}: completion imports label did not wrap at {width}x{height} scale {scale}: {:?} line {line_height}",
                            locale.lang.tag(),
                            layout.label
                        );
                    }
                    let first_line_center = layout.label.top().0 + line_height / 2.0;
                    let indicator_center =
                        layout.indicator.top().0 + layout.indicator.size.height.0 / 2.0;
                    assert!(
                        (indicator_center - first_line_center).abs() <= 2.0,
                        "{}: checkbox is not aligned with the first label line at {width}x{height} scale {scale}: indicator {indicator_center} vs line {first_line_center} ({:?} {:?})",
                        locale.lang.tag(),
                        layout.indicator,
                        layout.label
                    );

                    let before = app
                        .screen()
                        .accessibility_state("id:ai.completion_imports")?
                        .checked
                        .ok_or_else(|| {
                            "completion imports checkbox has no checked state".to_owned()
                        })?;
                    let expected = if before == nsh_core::Checked::True {
                        nsh_core::Checked::False
                    } else {
                        nsh_core::Checked::True
                    };
                    app.press(&format!("text:{}", locale.imports))?;
                    app.wait_until(
                        &format!(
                            "{} completion imports toggled by label at {width}x{height} scale {scale}",
                            locale.lang.tag()
                        ),
                        std::time::Duration::from_secs(2),
                        |screen| {
                            screen
                                .accessibility_state("id:ai.completion_imports")
                                .is_ok_and(|state| state.checked == Some(expected))
                        },
                    )?;
                }
            }
        }
        Ok(())
    }

    #[component]
    fn KeymapDraftSettingsFixture() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::mcp::test_support::prepare_test_workspace(std::path::PathBuf::from(
            "/samples/keymap-settings",
        ));
        store::seed_plugin_editor();
        crate::workbench::apply_keymap(open_deveco_core::KeymapSettings::default());
        store::open_preferences();
        store::select_settings_page(SettingsPage::Keymap);
        view()
            .size_full()
            .flex_col()
            .child(when(store::show_settings_modal, settings_window_content))
            .child(when(
                move || !store::show_settings_modal(),
                move || {
                    primary_button(tr("workbench.keymap"), || {
                        store::select_settings_page(SettingsPage::Keymap)
                    })
                    .test_id("keymap-reopen")
                },
            ))
    }

    #[test]
    fn keymap_draft_status_agrees_with_settings_footer_and_persists_only_on_apply()
    -> Result<(), String> {
        const PENDING: &str = "Keymap changes are pending; use Apply or OK to save";
        const UNSAVED: &str = "Unsaved settings changes";
        let gone = std::time::Duration::from_secs(1);
        let original = crate::services::app_services();
        let _restore = RestoreSettingsEscapeServices(original.clone());
        let project = std::sync::Arc::new(crate::services::test_support::KeymapProject::new(
            original.project.clone(),
            open_deveco_core::KeymapSettings::default(),
        ));
        crate::services::set_app_services(open_deveco_core::AppServices {
            project: project.clone(),
            ..original
        });
        set_escape_locale(crate::i18n::LanguageOption::En);

        let mut config =
            EngineConfig::new(nsh_testing::windowed_root::<KeymapDraftSettingsFixture>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = Size::new(px(1100.), px(820.));
        let mut app = Headless::start(config).map_err(|error| error.to_string())?;
        app.wait_for("id:settings-footer")?;
        app.wait_for("id:keymap.page")?;

        let duplicate = crate::workbench::ACTIONS
            .iter()
            .position(|action| action.id == "editing.duplicate")
            .unwrap();
        let row = format!("id:keymap.row-{duplicate}");
        let removed = |keymap: &open_deveco_core::KeymapSettings| {
            keymap
                .overrides
                .get(&keymap.preset)
                .and_then(|map| map.get("editing.duplicate"))
                == Some(&String::new())
        };

        // Editing only marks the draft pending; the footer agrees and nothing is persisted.
        app.type_text("id:keymap.filter", "Duplicate Line")?;
        app.wait_for(&row)?;
        app.press(&row)?;
        app.press("id:keymap.remove")?;
        app.wait_for(PENDING)?;
        app.wait_for(UNSAVED)?;
        app.wait_for_gone("Keymap saved", gone)?;
        assert_eq!(project.keymap_saves(), 0);
        assert_eq!(
            project.saved_keymap(),
            open_deveco_core::KeymapSettings::default()
        );

        // Cancel discards the draft; reopening shows no pending or saved notice.
        app.press("id:settings-cancel")?;
        app.wait_for_gone("id:settings-footer", gone)?;
        app.wait_for("id:keymap-reopen")?;
        app.press("id:keymap-reopen")?;
        app.wait_for("id:settings-footer")?;
        app.wait_for("id:keymap.page")?;
        app.wait_for_gone(PENDING, gone)?;
        app.wait_for_gone(UNSAVED, gone)?;
        app.wait_for_gone("Keymap saved", gone)?;
        assert_eq!(project.keymap_saves(), 0);
        assert_eq!(
            project.saved_keymap(),
            open_deveco_core::KeymapSettings::default()
        );

        // Apply persists once, clears the footer hint, and reports success on the page.
        app.type_text("id:keymap.filter", "Duplicate Line")?;
        app.wait_for(&row)?;
        app.press(&row)?;
        app.press("id:keymap.remove")?;
        app.wait_for(PENDING)?;
        app.wait_for(UNSAVED)?;
        app.press("id:settings-apply")?;
        app.wait_for("Keymap saved")?;
        app.wait_for_gone(PENDING, gone)?;
        app.wait_for_gone(UNSAVED, gone)?;
        assert_eq!(project.keymap_saves(), 1);
        assert!(removed(&project.saved_keymap()));

        // A failed persistence keeps the draft pending, surfaces the error, and never says saved.
        app.press(&row)?;
        app.press("id:keymap.reset")?;
        app.wait_for(PENDING)?;
        app.wait_for(UNSAVED)?;
        project.set_fail_keymap_save(true);
        app.press("id:settings-apply")?;
        app.wait_for_gone("Keymap saved", gone)?;
        app.wait_for(PENDING)?;
        app.wait_for("text:/simulated keymap persistence failure/")?;
        assert_eq!(project.keymap_saves(), 1);
        assert!(removed(&project.saved_keymap()));

        // Cancel after failure drops the reset draft and restores the applied binding.
        app.press("id:settings-cancel")?;
        app.wait_for_gone("id:settings-footer", gone)?;
        app.press("id:keymap-reopen")?;
        app.wait_for("id:settings-footer")?;
        app.wait_for("id:keymap.page")?;
        app.wait_for_gone(PENDING, gone)?;
        app.wait_for_gone("Keymap saved", gone)?;
        assert_eq!(project.keymap_saves(), 1);
        assert!(removed(&project.saved_keymap()));

        // OK persists the reset draft and closes; reopening starts clean.
        project.set_fail_keymap_save(false);
        app.type_text("id:keymap.filter", "Duplicate Line")?;
        app.wait_for(&row)?;
        app.press(&row)?;
        app.press("id:keymap.reset")?;
        app.wait_for(PENDING)?;
        app.press("id:settings-ok")?;
        app.wait_for_gone("id:settings-footer", gone)?;
        app.wait_for("id:keymap-reopen")?;
        assert_eq!(project.keymap_saves(), 2);
        assert!(!removed(&project.saved_keymap()));
        app.press("id:keymap-reopen")?;
        app.wait_for("id:settings-footer")?;
        app.wait_for("id:keymap.page")?;
        app.wait_for_gone(PENDING, gone)?;
        app.wait_for_gone(UNSAVED, gone)?;
        app.wait_for_gone("Keymap saved", gone)?;
        set_escape_locale(crate::i18n::LanguageOption::ZhCn);
        Ok(())
    }

    #[component]
    fn KeymapShortcutSettingsFixture() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::mcp::test_support::prepare_test_workspace(std::path::PathBuf::from(
            "/samples/keymap-shortcut-settings",
        ));
        store::seed_plugin_editor();
        crate::workbench::apply_keymap(open_deveco_core::KeymapSettings::default());
        crate::workbench::bind(false);
        crate::app_menu::install();
        let stolen = signal(false);
        nsh_core::element::on_key_with(
            "cmd+d",
            nsh_core::element::KeyOptions {
                when: nsh_core::keymap::When::Always,
                ..Default::default()
            },
            move |_| stolen.set(true),
        );
        store::open_preferences();
        store::select_settings_page(SettingsPage::Keymap);
        view()
            .size_full()
            .flex_col()
            .child(text(move || format!("Stolen {}", stolen.get())).test_id("keymap.stolen"))
            .child(when(store::show_settings_modal, settings_window_content))
    }

    fn visible_keymap_rows(app: &Headless) -> usize {
        crate::workbench::ACTIONS
            .iter()
            .enumerate()
            .filter(|(index, _)| {
                app.screen()
                    .matches(&format!("id:keymap.row-{index}"))
                    .unwrap_or(false)
            })
            .count()
    }

    #[test]
    fn full_settings_modal_finds_actions_by_shortcut_from_empty_and_miss_filters()
    -> Result<(), String> {
        const MATCHED: &str = "Matched action: Duplicate Line";
        const NO_MATCH: &str = "No action uses this shortcut";
        let gone = std::time::Duration::from_secs(1);
        set_escape_locale(crate::i18n::LanguageOption::En);
        let duplicate = crate::workbench::ACTIONS
            .iter()
            .position(|action| action.id == "editing.duplicate")
            .unwrap();
        let row = format!("id:keymap.row-{duplicate}");

        for (label, start) in [("empty", None), ("miss", Some("ZQQZ"))] {
            let mut config =
                EngineConfig::new(nsh_testing::windowed_root::<KeymapShortcutSettingsFixture>());
            config.environment.os = nsh_core::platform::Os::MacOs;
            config.viewport = Size::new(px(1100.), px(820.));
            let mut app = Headless::start(config).map_err(|error| error.to_string())?;
            app.wait_for("id:settings-footer")?;
            app.wait_for("id:keymap.page")?;
            app.wait_for("id:keymap.filter")?;
            let initial = visible_keymap_rows(&app);
            assert!(
                initial > 2,
                "{label}: expected full keymap list, got {initial}"
            );

            if let Some(query) = start {
                app.type_text("id:keymap.filter", query)?;
                app.wait_for_gone("id:keymap.row-0", gone)?;
                assert_eq!(
                    visible_keymap_rows(&app),
                    0,
                    "{label}: no rows for miss filter"
                );
            }

            app.press("id:keymap.find-shortcut")?;
            app.wait_for("id:keymap.find-shortcut-field")?;
            app.press("id:keymap.find-shortcut-field")?;
            app.press_key("cmd+d")?;
            app.wait_until(
                "shortcut lookup updates filter",
                std::time::Duration::from_secs(2),
                |screen| {
                    screen.input_text("id:keymap.filter").ok().flatten() == Some("Duplicate Line")
                },
            )?;
            app.wait_for(&row)?;
            assert!(
                app.screen().selected(&row)?,
                "{label}: Duplicate Line row should be selected"
            );
            assert!(
                app.screen()
                    .texts()
                    .iter()
                    .any(|shown| shown.contains(MATCHED)),
                "{label}: matched notice missing: {:?}",
                app.screen().texts()
            );
            let matched = visible_keymap_rows(&app);
            assert!(
                matched > 0 && matched < initial,
                "{label}: results should shrink from {initial}, got {matched}"
            );
            assert!(
                !app.screen()
                    .texts()
                    .iter()
                    .any(|shown| shown.contains("Stolen true")),
                "{label}: app cmd+d binding must not steal the recorded shortcut"
            );

            app.press_key("cmd+alt+shift+k")?;
            app.wait_until(
                "unknown shortcut reports no match",
                std::time::Duration::from_secs(2),
                |screen| screen.texts().iter().any(|shown| shown.contains(NO_MATCH)),
            )?;
            assert!(
                !app.screen()
                    .texts()
                    .iter()
                    .any(|shown| shown.contains(MATCHED)),
                "{label}: stale matched notice should clear on a miss"
            );
            assert!(
                !app.screen()
                    .texts()
                    .iter()
                    .any(|shown| shown.contains("Stolen true")),
                "{label}: unknown combo must not reach app bindings"
            );

            app.press("id:keymap.find-shortcut")?;
            app.wait_for_gone("id:keymap.find-shortcut-field", gone)?;
        }
        set_escape_locale(crate::i18n::LanguageOption::ZhCn);
        Ok(())
    }

    const FORM_LOCALES: [(&str, crate::i18n::LanguageOption); 4] = [
        ("zh-cn", crate::i18n::LanguageOption::ZhCn),
        ("zh-tw", crate::i18n::LanguageOption::ZhTw),
        ("en", crate::i18n::LanguageOption::En),
        ("ru", crate::i18n::LanguageOption::Ru),
    ];

    const FORM_PAGES: [(&str, &str, SettingsPage); 9] = [
        ("tabs", "editor_options.layout", SettingsPage::EditorTabs),
        ("style", "code-style-preview", SettingsPage::CodeStyle),
        ("debugger", "developer.port", SettingsPage::Debugger),
        ("ohpm", "developer.ohpm_path", SettingsPage::Ohpm),
        ("hvigor", "developer.log", SettingsPage::Hvigor),
        (
            "graphics",
            "graphics_profiler.scope",
            SettingsPage::GraphicsProfiler,
        ),
        (
            "hot_reload",
            "hot_reload.swap.trigger",
            SettingsPage::HotReload,
        ),
        ("clangd", "clangd.index_mode.trigger", SettingsPage::Clangd),
        ("memory", "memory.hvigor_xmx", SettingsPage::MemorySettings),
    ];

    const FORM_ZOOM_SCALES: [f32; 8] = [0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0];

    const TABS_LAYOUT_OPTIONS: [(&str, &str); 3] = [
        ("Scroll tabs panel", "Scroll"),
        ("Squeeze tabs", "Squeeze"),
        ("Multiple rows", "MultipleRows"),
    ];
    const TAB_POSITION_OPTIONS: [(&str, &str); 5] = [
        ("Top", "Top"),
        ("Left", "Left"),
        ("Right", "Right"),
        ("Bottom", "Bottom"),
        ("None", "None"),
    ];
    const TAB_SIZE_OPTIONS: [(&str, &str); 16] = [
        ("1", "1"),
        ("2", "2"),
        ("3", "3"),
        ("4", "4"),
        ("5", "5"),
        ("6", "6"),
        ("7", "7"),
        ("8", "8"),
        ("9", "9"),
        ("10", "10"),
        ("11", "11"),
        ("12", "12"),
        ("13", "13"),
        ("14", "14"),
        ("15", "15"),
        ("16", "16"),
    ];
    const COMMA_OPTIONS: [(&str, &str); 3] = [
        ("Keep", "Keep"),
        ("Remove", "Remove"),
        ("Add when multiline", "Multiline"),
    ];
    const HVIGOR_LOG_OPTIONS: [(&str, &str); 5] = [
        ("Tool default", "None"),
        ("Debug", "Debug"),
        ("Info", "Info"),
        ("Warn", "Warn"),
        ("Error", "Error"),
    ];
    const CLANGD_OPTIONS: [(&str, &str); 3] = [
        ("Index whole project in background", "Project"),
        ("Index open files only", "OpenFiles"),
        ("Disable background index", "Disabled"),
    ];
    const HOT_RELOAD_OPTIONS: [(&str, &str); 3] = [
        ("Use run configuration", "Configuration"),
        ("On save", "OnSave"),
        ("Manually", "Manual"),
    ];
    const CAPTURE_SCOPE_OPTIONS: [(&str, &str); 2] = [
        ("Next present", "NextPresent"),
        ("Related presents", "RelatedPresents"),
    ];

    fn form_state_summary() -> String {
        let tabs = store::draft_pref(|p| p.editor_options.editor_tabs);
        let style = store::draft_pref(|p| {
            p.editor_options
                .code_style
                .get(open_deveco_core::LanguageId::ArkTs)
                .unwrap_or(open_deveco_core::model::LanguageStyle {
                    tab_width: p.tab_width,
                    indent_width: p.tab_width,
                    spaces: p.spaces,
                    ..Default::default()
                })
        });
        let dev = store::draft_pref(|p| p.developer_tools.clone());
        let log = match dev.hvigor.log_level {
            None => "None".to_owned(),
            Some(level) => format!("{level:?}"),
        };
        format!(
            "form-state layout={:?} pos={:?} preview={} icons={} alpha={} pinned={} tab={} spaces={} comma={:?} import_sort={} log={} daemon={} offline={} hot={:?} clangd={:?} clangd_path={} scope={:?} refall={} verify={} count={} ohpm_path={} registry={} proxy={} port={} packets={} smart={} skip={} m_hxms={} m_hxmx={} m_dxms={} m_dxmx={}",
            tabs.layout,
            tabs.position,
            tabs.preview,
            tabs.icons,
            tabs.alphabetical,
            tabs.pinned_separate_row,
            style.tab_width,
            style.spaces,
            style.trailing_comma,
            style.import_sort,
            log,
            store::hvigor_daemon_enabled(),
            dev.hvigor.offline,
            dev.debugger.hot_swap,
            dev.clangd_index,
            store::draft_clangd(),
            dev.graphics_profiler.scope,
            dev.graphics_profiler.ref_all_resources,
            dev.graphics_profiler.verify_buffer_access,
            dev.graphics_profiler.capture_count,
            store::draft_ohpm_path(),
            store::draft_ohpm_registry(),
            dev.ohpm.proxy,
            dev.debugger
                .lldb_port
                .map(|n| n.to_string())
                .unwrap_or_default(),
            dev.debugger.log_packets,
            dev.debugger.smart_step,
            dev.debugger.skip_sdk,
            store::draft_memory_text(store::MemoryField::HvigorXms),
            store::draft_memory_text(store::MemoryField::HvigorXmx),
            store::draft_memory_text(store::MemoryField::DaemonXms),
            store::draft_memory_text(store::MemoryField::DaemonXmx),
        )
    }

    #[component]
    fn NarrowFormSettingsFixture() -> impl IntoElement {
        crate::projects::test_scope();
        crate::projects::test_focus_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::open_preferences();
        store::select_settings_page(SettingsPage::EditorTabs);
        let mut strip = view()
            .test_id("form.strip")
            .w_full()
            .min_w(px(0.))
            .flex_shrink_0()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap_1()
            .px_2()
            .py_1();
        for (key, lang) in FORM_LOCALES {
            strip = strip.child(
                secondary_button(key, move || crate::i18n::apply_locale(lang))
                    .test_id(&format!("form.locale.{key}")),
            );
        }
        for (key, _, page) in FORM_PAGES {
            strip = strip.child(
                secondary_button(key, move || store::select_settings_page(page))
                    .test_id(&format!("form.page.{key}")),
            );
        }
        view()
            .size_full()
            .flex_col()
            .child(strip)
            .child(
                view()
                    .test_id("form.state-line")
                    .w_full()
                    .min_h(px(18.))
                    .flex_shrink_0()
                    .overflow_hidden()
                    .px_2()
                    .child(
                        text(form_state_summary)
                            .whitespace_nowrap()
                            .text_size(px(10.)),
                    ),
            )
            .child(
                view()
                    .flex_1()
                    .min_h(px(0.))
                    .min_w(px(0.))
                    .w_full()
                    .child(settings_window_content()),
            )
    }

    fn start_narrow_form_settings(width: f32, height: f32) -> Result<Headless, String> {
        let mut config =
            EngineConfig::new(nsh_testing::windowed_root::<NarrowFormSettingsFixture>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.environment.color_scheme = nsh_core::platform::ColorScheme::Light;
        config.viewport = Size::new(px(width), px(height));
        Headless::start(config).map_err(|error| error.to_string())
    }

    fn open_form_page(app: &mut Headless, index: usize) -> Result<(), String> {
        let (key, marker, _) = FORM_PAGES[index];
        app.press(&format!("id:form.page.{key}"))?;
        app.wait_for(&format!("id:{marker}"))
    }

    fn form_state(app: &Headless) -> Result<String, String> {
        app.screen()
            .texts()
            .into_iter()
            .find(|text| text.starts_with("form-state "))
            .map(str::to_owned)
            .ok_or_else(|| "missing form-state summary".to_owned())
    }

    fn form_state_token<'a>(state: &'a str, key: &str) -> Result<&'a str, String> {
        let prefix = format!("{key}=");
        state
            .split_whitespace()
            .find_map(|token| token.strip_prefix(&prefix))
            .ok_or_else(|| format!("no `{key}` in form state: {state}"))
    }

    fn wait_form_state(app: &mut Headless, expected: &str) -> Result<(), String> {
        app.wait_until(
            &format!("form state `{expected}`"),
            std::time::Duration::from_secs(2),
            |screen| screen.texts().contains(&expected),
        )
    }

    type FormBounds = nsh_core::geometry::Bounds<Points>;

    fn form_row_parts(
        app: &Headless,
        row_id: &str,
    ) -> Result<(FormBounds, FormBounds, FormBounds), String> {
        let nodes = app.screen().layout_nodes();
        let row = nodes
            .iter()
            .find(|node| node.test_id.as_deref() == Some(row_id) && !node.hidden)
            .ok_or_else(|| format!("missing form row {row_id}"))?;
        let direct: Vec<&nsh_testing::LayoutNode> = nodes
            .iter()
            .filter(|node| node.parent == row.id && !node.hidden)
            .collect();
        if direct.len() != 2 {
            return Err(format!(
                "{row_id} expected label and control, got {} direct children",
                direct.len()
            ));
        }
        let label = direct
            .iter()
            .find(|node| node.text.is_some())
            .ok_or_else(|| format!("{row_id} missing label"))?;
        let control = direct
            .iter()
            .find(|node| node.text.is_none())
            .ok_or_else(|| format!("{row_id} missing control container"))?;
        Ok((row.bounds, label.bounds, control.bounds))
    }

    fn form_geometry_check(app: &Headless, context: &str) -> Result<(), String> {
        let nodes = app.screen().layout_nodes();
        let mut by_parent: HashMap<u32, Vec<usize>> = HashMap::new();
        for (index, node) in nodes.iter().enumerate() {
            by_parent.entry(node.parent).or_default().push(index);
        }
        let scroll = nodes
            .iter()
            .position(|node| node.test_id.as_deref() == Some("settings-page-scroll"))
            .ok_or_else(|| format!("{context}: missing settings page scroll"))?;
        let mut scoped = HashSet::new();
        let mut pending = vec![scroll];
        while let Some(index) = pending.pop() {
            if !scoped.insert(index) {
                continue;
            }
            if let Some(children) = by_parent.get(&nodes[index].id) {
                pending.extend(children.iter().copied());
            }
        }
        let mut rows: Vec<usize> = scoped
            .iter()
            .copied()
            .filter(|index| {
                let node = &nodes[*index];
                !node.hidden
                    && node
                        .test_id
                        .as_deref()
                        .is_some_and(|id| id.starts_with("form-row:"))
            })
            .collect();
        rows.sort_by(|a, b| {
            nodes[*a]
                .bounds
                .top()
                .0
                .total_cmp(&nodes[*b].bounds.top().0)
        });
        assert!(!rows.is_empty(), "{context}: no form rows rendered");
        let mut row_subtree = HashSet::new();
        let mut row_bounds: Vec<(String, nsh_core::geometry::Bounds<Points>)> = Vec::new();
        for &row_index in &rows {
            let row = &nodes[row_index];
            let row_id = row.test_id.as_deref().unwrap_or("form-row:?");
            let direct: Vec<usize> = by_parent
                .get(&row.id)
                .map(|children| {
                    children
                        .iter()
                        .copied()
                        .filter(|index| !nodes[*index].hidden)
                        .collect()
                })
                .unwrap_or_default();
            assert_eq!(
                direct.len(),
                2,
                "{context}: {row_id} should have a label and a control child"
            );
            let (label_index, control_index) = if nodes[direct[0]].text.is_some() {
                (direct[0], direct[1])
            } else {
                (direct[1], direct[0])
            };
            let label = &nodes[label_index];
            let control = &nodes[control_index];
            assert!(
                label.text.is_some() && control.text.is_none(),
                "{context}: {row_id} label/control order"
            );
            assert!(
                row.bounds.size.width.0 > 1.0 && row.bounds.size.height.0 > 1.0,
                "{context}: {row_id} collapsed: {:?}",
                row.bounds
            );
            assert!(
                label.bounds.size.width.0 > 1.0 && label.bounds.size.height.0 > 1.0,
                "{context}: {row_id} label has no content height: {:?}",
                label.bounds
            );
            assert!(
                control.bounds.size.width.0 > 1.0 && control.bounds.size.height.0 > 1.0,
                "{context}: {row_id} control collapsed: {:?}",
                control.bounds
            );
            assert!(
                bounds_within(label.bounds, row.bounds),
                "{context}: {row_id} label leaves row: {:?} in {:?}",
                label.bounds,
                row.bounds
            );
            assert!(
                bounds_within(control.bounds, row.bounds),
                "{context}: {row_id} control leaves row: {:?} in {:?}",
                control.bounds,
                row.bounds
            );
            assert!(
                !bounds_overlap(label.bounds, control.bounds),
                "{context}: {row_id} label overlaps control: {:?} vs {:?}",
                label.bounds,
                control.bounds
            );
            let stacked = control.bounds.top().0 + 0.5 >= label.bounds.bottom().0;
            let side_by_side = control.bounds.left().0 + 0.5 >= label.bounds.right().0;
            assert!(
                stacked || side_by_side,
                "{context}: {row_id} puts label and control neither stacked nor beside: {:?} vs {:?}",
                label.bounds,
                control.bounds
            );
            for start in [label_index, control_index] {
                let mut descendants = Vec::new();
                let mut pending = by_parent.get(&nodes[start].id).cloned().unwrap_or_default();
                let mut seen = HashSet::new();
                while let Some(index) = pending.pop() {
                    if !seen.insert(index) {
                        continue;
                    }
                    descendants.push(index);
                    if let Some(children) = by_parent.get(&nodes[index].id) {
                        pending.extend(children.iter().copied());
                    }
                }
                for index in descendants {
                    let descendant = &nodes[index];
                    if descendant.hidden
                        || (descendant.bounds.size.width.0 <= 0.0
                            && descendant.bounds.size.height.0 <= 0.0)
                    {
                        continue;
                    }
                    assert!(
                        bounds_within(descendant.bounds, nodes[start].bounds),
                        "{context}: {row_id} child escapes its container: {:?} in {:?}",
                        descendant.bounds,
                        nodes[start].bounds
                    );
                    assert!(
                        bounds_within(descendant.bounds, row.bounds),
                        "{context}: {row_id} child escapes its row: {:?} in {:?}",
                        descendant.bounds,
                        row.bounds
                    );
                }
            }
            let mut pending = vec![row_index];
            while let Some(index) = pending.pop() {
                if row_subtree.insert(index)
                    && let Some(children) = by_parent.get(&nodes[index].id)
                {
                    pending.extend(children.iter().copied());
                }
            }
            row_bounds.push((row_id.to_owned(), row.bounds));
        }
        for (first_index, (first_id, first)) in row_bounds.iter().enumerate() {
            for (second_id, second) in row_bounds.iter().skip(first_index + 1) {
                assert!(
                    !bounds_overlap(*first, *second),
                    "{context}: {first_id} overlaps {second_id}: {first:?} vs {second:?}"
                );
            }
        }
        let mut standalone_texts = 0usize;
        for &index in &scoped {
            if row_subtree.contains(&index) {
                continue;
            }
            let node = &nodes[index];
            if node.hidden {
                continue;
            }
            let Some(text) = &node.text else {
                continue;
            };
            if text.text.text.trim().is_empty() {
                continue;
            }
            assert!(
                node.bounds.size.width.0 > 0.5 && node.bounds.size.height.0 > 0.5,
                "{context}: text {:?} has no content height: {:?}",
                text.text.text,
                node.bounds
            );
            for (row_id, row) in &row_bounds {
                assert!(
                    !bounds_overlap(node.bounds, *row),
                    "{context}: text {:?} overlaps {row_id}: {:?} vs {:?}",
                    text.text.text,
                    node.bounds,
                    row
                );
            }
            standalone_texts += 1;
        }
        assert!(
            standalone_texts > 0,
            "{context}: no descriptions, headings or checkboxes rendered"
        );
        if let Some(preview) = nodes
            .iter()
            .find(|node| !node.hidden && node.test_id.as_deref() == Some("code-style-preview"))
        {
            assert!(
                preview.bounds.size.width.0 > 1.0 && preview.bounds.size.height.0 > 1.0,
                "{context}: code style preview collapsed: {:?}",
                preview.bounds
            );
            for (row_id, row) in &row_bounds {
                assert!(
                    !bounds_overlap(preview.bounds, *row),
                    "{context}: code style preview overlaps {row_id}: {:?} vs {:?}",
                    preview.bounds,
                    row
                );
            }
        }
        Ok(())
    }

    fn form_assert_code_style_preview(
        app: &Headless,
        width: f32,
        context: &str,
    ) -> Result<(), String> {
        let nodes = app.screen().layout_nodes();
        let preview = nodes
            .iter()
            .find(|node| !node.hidden && node.test_id.as_deref() == Some("code-style-preview"))
            .ok_or_else(|| format!("{context}: missing code style preview"))?;
        let mut max_right = f32::NEG_INFINITY;
        let mut max_bottom = f32::NEG_INFINITY;
        let mut count = 0usize;
        for row in nodes.iter().filter(|node| {
            !node.hidden
                && node
                    .test_id
                    .as_deref()
                    .is_some_and(|id| id.starts_with("form-row:"))
        }) {
            max_right = max_right.max(row.bounds.right().0);
            max_bottom = max_bottom.max(row.bounds.bottom().0);
            count += 1;
        }
        assert!(count > 0, "{context}: code style options missing");
        if width >= 900.0 {
            assert!(
                preview.bounds.left().0 >= max_right + 4.0,
                "{context}: preview should sit beside options: preview {:?} vs options right {max_right}",
                preview.bounds
            );
        } else {
            assert!(
                preview.bounds.top().0 >= max_bottom - 0.5,
                "{context}: preview should wrap below options: preview {:?} vs options bottom {max_bottom}",
                preview.bounds
            );
        }
        Ok(())
    }

    fn form_menu_select(
        app: &mut Headless,
        trigger: &str,
        options: &[(&str, &str)],
        tag: &str,
        target: &str,
    ) -> Result<(), String> {
        let before = form_state(app)?;
        let old = form_state_token(&before, tag)?.to_owned();
        if old == target {
            return Err(format!("{tag} is already {target}, cannot verify a change"));
        }
        let label = options
            .iter()
            .find(|(_, value)| *value == target)
            .map(|(label, _)| *label)
            .ok_or_else(|| format!("no menu option for {tag}={target}"))?;
        reveal_in_scroll(app, "id:settings-page-scroll", &format!("id:{trigger}"))?;
        app.press(&format!("id:{trigger}"))?;
        for (option_label, _) in options {
            app.wait_for(&format!("role:menuitem[{option_label}]"))?;
        }
        app.press(&format!("role:menuitem[{label}]"))?;
        app.wait_for_gone(
            &format!("role:menuitem[{label}]"),
            std::time::Duration::from_secs(1),
        )?;
        let expected = before.replacen(&format!("{tag}={old}"), &format!("{tag}={target}"), 1);
        wait_form_state(app, &expected)
    }

    fn form_click_type(
        app: &mut Headless,
        input: &str,
        tag: &str,
        value: &str,
    ) -> Result<(), String> {
        let before = form_state(app)?;
        let old = form_state_token(&before, tag)?.to_owned();
        reveal_in_scroll(app, "id:settings-page-scroll", &format!("id:{input}"))?;
        app.clear(&format!("id:{input}"))?;
        app.type_text(&format!("id:{input}"), value)?;
        let expected = before.replacen(&format!("{tag}={old}"), &format!("{tag}={value}"), 1);
        wait_form_state(app, &expected)?;
        assert_eq!(
            app.screen().input_text(&format!("id:{input}"))?,
            Some(value),
            "{input} should hold the typed value"
        );
        Ok(())
    }

    fn form_toggle_input(
        app: &mut Headless,
        input: &str,
        tag: &str,
        candidates: &[&str],
    ) -> Result<(), String> {
        let before = form_state(app)?;
        let current = form_state_token(&before, tag)?.to_owned();
        let value = candidates
            .iter()
            .copied()
            .find(|candidate| *candidate != current)
            .ok_or_else(|| format!("no alternate value for {tag}={current}"))?;
        form_click_type(app, input, tag, value)
    }

    #[test]
    fn narrow_settings_form_rows_keep_height_and_avoid_overlap_across_locales_widths_and_preview()
    -> Result<(), String> {
        let mut app = start_narrow_form_settings(750., 600.)?;
        app.wait_for("id:editor_options.layout")?;
        for (locale, _) in FORM_LOCALES {
            app.press(&format!("id:form.locale.{locale}"))?;
            for (width, height) in [
                (980.0, 750.0),
                (751.0, 600.0),
                (750.0, 600.0),
                (720.0, 560.0),
                (560.0, 600.0),
            ] {
                app.set_viewport(Size::new(px(width), px(height)))?;
                for (page_key, marker, _) in FORM_PAGES {
                    app.press(&format!("id:form.page.{page_key}"))?;
                    app.wait_for(&format!("id:{marker}"))?;
                    let context = format!("{locale} {width}x{height} {page_key}");
                    form_geometry_check(&app, &context)?;
                    if page_key == "style" {
                        form_assert_code_style_preview(&app, width, &context)?;
                    }
                }
            }
        }
        app.press("id:form.locale.zh-cn")?;
        Ok(())
    }

    #[test]
    fn narrow_form_rows_switch_at_420_points_with_nonzero_control_heights() -> Result<(), String> {
        let mut app = start_narrow_form_settings(750., 600.)?;
        app.wait_for("id:editor_options.layout")?;
        for (width, stacked) in [(750.0, true), (751.0, false), (752.0, false)] {
            app.set_viewport(Size::new(px(width), px(600.)))?;
            app.wait_for("id:editor_options.layout")?;
            let parts = form_row_parts(&app, "form-row:editor_options.layout")?;
            let (row, label, control) = (parts.0, parts.1, parts.2);
            assert!(
                (row.size.width.0 - (width - 331.0)).abs() <= 1.5,
                "row width at window {width}: expected {}, got {}",
                width - 331.0,
                row.size.width.0
            );
            assert!(
                label.size.height.0 > 1.0 && control.size.height.0 > 1.0,
                "collapsed row at window {width}: label {label:?}, control {control:?}"
            );
            assert!(
                !bounds_overlap(label, control),
                "label and control overlap at window {width}: {label:?} {control:?}"
            );
            let is_stacked = control.top().0 + 0.5 >= label.bottom().0;
            let is_side_by_side = control.left().0 + 0.5 >= label.right().0;
            assert!(
                if stacked { is_stacked } else { is_side_by_side },
                "window {width} row should be {}: label {label:?} control {control:?}",
                if stacked { "stacked" } else { "side by side" }
            );
        }
        Ok(())
    }

    #[test]
    fn narrow_settings_form_rows_avoid_overlap_across_interface_scales() -> Result<(), String> {
        let mut app = start_narrow_form_settings(750., 900.)?;
        app.wait_for("id:editor_options.layout")?;
        for scale in FORM_ZOOM_SCALES {
            app.set_environment("desktop zoom", |env| env.ui_scale = scale)?;
            for width in [750.0, 720.0, 560.0] {
                app.set_viewport(Size::new(px(width), px(900.)))?;
                for (page_key, marker, _) in FORM_PAGES {
                    app.press(&format!("id:form.page.{page_key}"))?;
                    app.wait_for(&format!("id:{marker}"))?;
                    form_geometry_check(&app, &format!("zoom {scale} {width} {page_key}"))?;
                }
            }
        }
        app.set_environment("desktop zoom", |env| env.ui_scale = 1.0)?;
        for font_scale in [1.0_f32, 1.5, 2.0] {
            app.set_environment("interface font size", |env| env.font_scale = font_scale)?;
            for width in [750.0, 560.0] {
                app.set_viewport(Size::new(px(width), px(900.)))?;
                for (page_key, marker, _) in FORM_PAGES {
                    app.press(&format!("id:form.page.{page_key}"))?;
                    app.wait_for(&format!("id:{marker}"))?;
                    form_geometry_check(&app, &format!("font {font_scale} {width} {page_key}"))?;
                }
            }
        }
        app.set_environment("interface font size", |env| env.font_scale = 1.0)?;
        Ok(())
    }

    #[test]
    fn narrow_settings_form_controls_open_menus_and_type_without_touching_neighbors()
    -> Result<(), String> {
        let mut app = start_narrow_form_settings(750., 600.)?;
        app.wait_for("id:editor_options.layout")?;
        for (width, height) in [
            (751.0, 600.0),
            (750.0, 600.0),
            (720.0, 560.0),
            (560.0, 600.0),
        ] {
            app.set_viewport(Size::new(px(width), px(height)))?;
            app.wait_for("id:settings-page-scroll")?;
            let context = format!("{width}x{height}");

            open_form_page(&mut app, 0)?;
            form_menu_select(
                &mut app,
                "editor_options.layout",
                &TABS_LAYOUT_OPTIONS,
                "layout",
                "MultipleRows",
            )
            .map_err(|error| format!("{context} scroll tabs: {error}"))?;
            form_menu_select(
                &mut app,
                "editor_options.layout",
                &TABS_LAYOUT_OPTIONS,
                "layout",
                "Scroll",
            )?;
            form_menu_select(
                &mut app,
                "editor_options.tab_position",
                &TAB_POSITION_OPTIONS,
                "pos",
                "Bottom",
            )
            .map_err(|error| format!("{context} tab position: {error}"))?;
            form_menu_select(
                &mut app,
                "editor_options.tab_position",
                &TAB_POSITION_OPTIONS,
                "pos",
                "Top",
            )?;

            open_form_page(&mut app, 1)?;
            form_menu_select(&mut app, "prefs.tab", &TAB_SIZE_OPTIONS, "tab", "4")
                .map_err(|error| format!("{context} tab size: {error}"))?;
            form_menu_select(&mut app, "prefs.tab", &TAB_SIZE_OPTIONS, "tab", "2")?;
            form_menu_select(
                &mut app,
                "editor_options.comma",
                &COMMA_OPTIONS,
                "comma",
                "Remove",
            )
            .map_err(|error| format!("{context} imports/trailing comma: {error}"))?;
            form_menu_select(
                &mut app,
                "editor_options.comma",
                &COMMA_OPTIONS,
                "comma",
                "Keep",
            )?;

            open_form_page(&mut app, 4)?;
            form_menu_select(
                &mut app,
                "developer.log",
                &HVIGOR_LOG_OPTIONS,
                "log",
                "Warn",
            )
            .map_err(|error| format!("{context} hvigor log: {error}"))?;
            form_menu_select(
                &mut app,
                "developer.log",
                &HVIGOR_LOG_OPTIONS,
                "log",
                "None",
            )?;

            open_form_page(&mut app, 7)?;
            form_menu_select(
                &mut app,
                "clangd.index_mode.trigger",
                &CLANGD_OPTIONS,
                "clangd",
                "OpenFiles",
            )
            .map_err(|error| format!("{context} clangd: {error}"))?;
            form_menu_select(
                &mut app,
                "clangd.index_mode.trigger",
                &CLANGD_OPTIONS,
                "clangd",
                "Project",
            )?;

            open_form_page(&mut app, 6)?;
            form_menu_select(
                &mut app,
                "hot_reload.swap.trigger",
                &HOT_RELOAD_OPTIONS,
                "hot",
                "OnSave",
            )
            .map_err(|error| format!("{context} hot reload: {error}"))?;
            form_menu_select(
                &mut app,
                "hot_reload.swap.trigger",
                &HOT_RELOAD_OPTIONS,
                "hot",
                "Configuration",
            )?;

            open_form_page(&mut app, 5)?;
            form_menu_select(
                &mut app,
                "graphics_profiler.scope",
                &CAPTURE_SCOPE_OPTIONS,
                "scope",
                "RelatedPresents",
            )
            .map_err(|error| format!("{context} capture scope: {error}"))?;
            form_toggle_input(&mut app, "graphics_profiler.count", "count", &["3", "4"])
                .map_err(|error| format!("{context} capture count: {error}"))?;
            form_menu_select(
                &mut app,
                "graphics_profiler.scope",
                &CAPTURE_SCOPE_OPTIONS,
                "scope",
                "NextPresent",
            )?;

            open_form_page(&mut app, 3)?;
            form_toggle_input(
                &mut app,
                "developer.ohpm_path",
                "ohpm_path",
                &["ohpmcli", "ohpmtool"],
            )
            .map_err(|error| format!("{context} ohpm path: {error}"))?;
            form_toggle_input(
                &mut app,
                "developer.registry",
                "registry",
                &["registrya", "registryb"],
            )
            .map_err(|error| format!("{context} ohpm registry: {error}"))?;

            open_form_page(&mut app, 2)?;
            form_toggle_input(&mut app, "developer.port", "port", &["4321", "5432"])
                .map_err(|error| format!("{context} debugger port: {error}"))?;

            open_form_page(&mut app, 8)?;
            form_toggle_input(&mut app, "memory.hvigor_xmx", "m_hxmx", &["2048", "3072"])
                .map_err(|error| format!("{context} hvigor xmx: {error}"))?;
            form_toggle_input(&mut app, "memory.daemon_xmx", "m_dxmx", &["4096", "5120"])
                .map_err(|error| format!("{context} daemon xmx: {error}"))?;
        }
        Ok(())
    }
}
