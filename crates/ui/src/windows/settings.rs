//! 全局设置窗口，按分类切换，SDK 草稿只在保存时提交。
mod arkui_x;
pub(crate) mod mcp;
mod navigation;
mod options;
use crate::services::app_services;
use open_deveco_core::path::{PathKind as PathPickerKind, PathValidation};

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
    let query = signal(String::new());
    let setup = signal(false);
    crate::modals::dismiss_on_escape(move || {
        if setup.get_untracked() {
            setup.set(false);
            store::arkui_x::probe_tools(store::arkui_x::draft());
        } else if query.with_untracked(|term| !term.is_empty()) {
            query.set(String::new());
        } else {
            store::close_settings_modal()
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
        .child(crate::controls::viewport::horizontal(
            // Allow the sidebar to shrink before introducing horizontal
            // scrolling, including at 150% and 200% on the default window.
            470.,
            h_resizable()
                .handle_class("bg-border group-hover:bg-primary group-active:bg-primary")
                .child(
                    resizable_panel()
                        .size(px(280.))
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
                                || store::settings_page() != SettingsPage::Plugins,
                                navigation::heading,
                            ))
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
                            .child(when(
                                || store::settings_page() == SettingsPage::CodeStyle,
                                move || page(options::controls(SettingsPage::CodeStyle, query)),
                            ))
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
                            )),
                    ),
                ),
        ))
        .child(settings_footer())
        .child(when(move || setup.get(), move || arkui_x::setup(setup)))
}

fn page(body: impl IntoElement) -> impl IntoElement {
    scroll()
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
        .flex_shrink_0()
        .child(options::highlight(
            query,
            "plugins.colors",
            crate::theme::selector(true),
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
                    field_row(
                        Lucide::Hammer,
                        "settings.arkdown_label",
                        tr_string("settings.arkdown_placeholder"),
                        PathPickerKind::File,
                        store::draft_arkdown_path,
                        store::set_draft_arkdown_path,
                    ),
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
                    field_row(
                        Lucide::Code,
                        "settings.rust_build_label",
                        tr_string("settings.rust_build_placeholder"),
                        PathPickerKind::File,
                        store::draft_ohpm_path,
                        store::set_draft_ohpm_path,
                    ),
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

fn sdk_manager(query: Signal<String>) -> impl IntoElement {
    if crate::companion::supported() {
        return view().w_full().flex_col().p_3().child(
            text(tr("companion.desktop"))
                .text_size(px(13.))
                .text_color(|| theme().muted_foreground),
        );
    }
    view()
        .w_full()
        .flex_col()
        .gap_4()
        .child(
            text(tr("settings.sdk_manager_desc"))
                .text_size(px(12.5))
                .text_color(|| theme().muted_foreground),
        )
        .child(sdk_source_group(query))
        .child(when(
            || store::sdk_busy() || store::sdk_message().is_some(),
            sdk_progress_banner,
        ))
        .child(sdk_installed_group())
        .child(sdk_packages_group())
}

fn sdk_source_group(query: Signal<String>) -> impl IntoElement {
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
        .child(section_header(
            tr("settings.sdk_source_title"),
            Some(version_badge(move || store::sdk_root().display().to_string()).into_element()),
        ))
        .child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    text(tr("settings.sdk_moved_hint"))
                        .flex_1()
                        .min_w(px(0.0))
                        .text_size(px(11.5))
                        .text_color(|| theme().muted_foreground),
                )
                .child(secondary_button(tr("welcome.toolchain_title"), || {
                    store::select_settings_page(SettingsPage::Toolchains)
                })),
        )
        .child(options::highlight(
            query,
            "settings.sdk_mirror",
            view()
                .w_full()
                .min_w(px(0.0))
                .flex_col()
                .gap_1p5()
                .child(
                    text(tr("settings.sdk_mirror"))
                        .text_size(px(12.0))
                        .line_height(LineHeight::Normal)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || theme().popover_foreground),
                )
                .child(
                    text_field()
                        .test_id("sdk-mirror-input")
                        .disabled(store::sdk_busy)
                        .w_full()
                        .value(store::sdk_mirror_url)
                        .on_change(move |val: &str| store::set_sdk_mirror_url(val.to_owned()))
                        .placeholder(tr_string("settings.sdk_mirror_placeholder")),
                ),
        ))
        .child(options::highlight(
            query,
            "settings.sdk_proxy",
            view()
                .w_full()
                .min_w(px(0.0))
                .flex_col()
                .gap_1p5()
                .child(
                    text(tr("settings.sdk_proxy"))
                        .text_size(px(12.0))
                        .line_height(LineHeight::Normal)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || theme().popover_foreground),
                )
                .child(
                    text_field()
                        .test_id("sdk-proxy-input")
                        .disabled(store::sdk_busy)
                        .w_full()
                        .value(store::sdk_proxy_url)
                        .on_change(move |val: &str| store::set_sdk_proxy_url(val.to_owned()))
                        .placeholder(tr_string("settings.sdk_proxy_placeholder")),
                ),
        ))
        .child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    text(tr("settings.sdk_import_hint"))
                        .flex_1()
                        .min_w(px(0.0))
                        .text_size(px(11.5))
                        .line_height(LineHeight::Normal)
                        .text_color(|| theme().muted_foreground),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(
                            secondary_icon_button(
                                Lucide::RefreshCw,
                                tr("settings.sdk_refresh_installed"),
                                store::rescan_sdk_installed,
                            )
                            .disabled(store::sdk_busy),
                        )
                        .child(
                            secondary_icon_button(
                                Lucide::CloudDownload,
                                tr("settings.sdk_fetch"),
                                store::fetch_sdk_packages,
                            )
                            .disabled(store::sdk_busy),
                        ),
                ),
        )
}

fn sdk_size(bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64 / 1024.;
    for unit in ["KiB", "MiB", "GiB"] {
        if value < 1024. {
            return format!("{value:.1} {unit}");
        }
        value /= 1024.;
    }
    format!("{value:.1} TiB")
}

fn sdk_progress_label() -> SharedString {
    use open_deveco_core::SdkDownloadStage as Stage;
    if store::sdk_cancelling() {
        return tr("modals.sdk_cancelling")();
    }
    let Some(progress) = store::sdk_progress() else {
        return if store::sdk_installing() {
            tr("modals.sdk_busy")()
        } else {
            tr("settings.sdk_fetching")()
        };
    };
    let stage = tr(match progress.stage {
        Stage::Queued => "settings.sdk_stage_queued",
        Stage::Downloading => "settings.sdk_stage_downloading",
        Stage::Verifying => "settings.sdk_stage_verifying",
        Stage::Extracting => "settings.sdk_stage_extracting",
        Stage::Completed => "settings.sdk_stage_completed",
        Stage::Failed => "settings.sdk_stage_failed",
        Stage::Cancelled => "settings.sdk_stage_cancelled",
    })();
    let mut size = sdk_size(progress.downloaded_bytes);
    if progress.total_bytes > 0 {
        size.push_str(" / ");
        size.push_str(&sdk_size(progress.total_bytes));
    }
    format!("{} · {stage} · {size}", progress.package_name).into()
}

fn sdk_progress_banner() -> impl IntoElement {
    view()
        .w_full()
        .flex_col()
        .gap_2()
        .child(when(
            || store::sdk_message().is_some(),
            || {
                text(|| {
                    store::sdk_message()
                        .map(|(message, _)| message)
                        .unwrap_or_default()
                })
                .test_id("sdk-message")
                .w_full()
                .text_size(px(12.))
                .text_color(|| {
                    if store::sdk_message().is_some_and(|(_, error)| error) {
                        theme().destructive
                    } else {
                        theme().foreground
                    }
                })
            },
        ))
        .child(when(store::sdk_busy, || {
            view()
                .test_id("sdk-progress-banner")
                .w_full()
                .min_w(px(0.))
                .p_3()
                .flex_col()
                .gap_2()
                .rounded(move || theme().radius)
                .bg(move || theme().card)
                .border_1()
                .border_color(move || theme().border)
                .child(
                    view()
                        .w_full()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(
                            text(sdk_progress_label)
                                .flex_1()
                                .min_w(px(0.))
                                .text_size(px(12.)),
                        )
                        .child(when(store::sdk_installing, || {
                            secondary_button(tr("settings.sdk_cancel"), store::cancel_sdk_task)
                                .disabled(store::sdk_cancelling)
                        })),
                )
                .child(when(
                    || store::sdk_progress().is_some_and(|p| p.total_bytes > 0),
                    || {
                        view()
                            .w_full()
                            .h(px(6.))
                            .rounded_full()
                            .bg(|| theme().muted)
                            .child(
                                view()
                                    .test_id("sdk-progress-fill")
                                    .h_full()
                                    .w(|| {
                                        let ratio = store::sdk_progress()
                                            .filter(|p| p.total_bytes > 0)
                                            .map(|p| {
                                                (p.downloaded_bytes as f32 / p.total_bytes as f32)
                                                    .clamp(0., 1.)
                                            })
                                            .unwrap_or_default();
                                        relative(ratio)
                                    })
                                    .rounded_full()
                                    .bg(|| theme().primary),
                            )
                    },
                ))
        }))
}

fn sdk_installed_group() -> impl IntoElement {
    view()
        .w_full()
        .min_w(px(0.0))
        .flex_col()
        .gap_2()
        .child(section_header(
            tr("settings.sdk_installed_title"),
            Some(version_badge(move || store::sdk_installed().len().to_string()).into_element()),
        ))
        .child(when(
            move || store::sdk_installed().is_empty(),
            || {
                text(tr("settings.sdk_installed_empty"))
                    .text_size(px(12.0))
                    .text_color(|| theme().muted_foreground)
            },
        ))
        .child(dynamic(|| {
            let mut list = view()
                .test_id("sdk-installed-list")
                .w_full()
                .flex_col()
                .gap_1p5();
            for version in store::sdk_installed() {
                let api = version.api_version.clone();
                let components: Vec<String> = version
                    .components
                    .iter()
                    .map(|c| c.label().to_owned())
                    .collect();
                list = list.child(
                    view()
                        .w_full()
                        .min_w(px(0.0))
                        .p_2p5()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .rounded(move || theme().radius)
                        .bg(move || theme().card)
                        .border_1()
                        .border_color(move || theme().border)
                        .child(
                            view()
                                .flex_1()
                                .min_w(px(0.0))
                                .flex_col()
                                .gap_0p5()
                                .child(
                                    text(SharedString::from(api.clone()))
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(move || theme().foreground),
                                )
                                .child(
                                    text(SharedString::from(format!(
                                        "{} · {}",
                                        components.join(", "),
                                        sdk_size(version.disk_size_bytes)
                                    )))
                                    .truncate()
                                    .text_size(px(11.5))
                                    .text_color(move || theme().muted_foreground),
                                ),
                        )
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap_1p5()
                                .child(when(
                                    {
                                        let api = api.clone();
                                        move || {
                                            store::sdk_active_version().is_some_and(|active| {
                                                active.eq_ignore_ascii_case(&api)
                                            })
                                        }
                                    },
                                    || {
                                        text(tr("settings.sdk_active"))
                                            .text_size(px(11.5))
                                            .text_color(crate::theme::success)
                                    },
                                ))
                                .child(when(
                                    {
                                        let api = api.clone();
                                        move || {
                                            !store::sdk_active_version().is_some_and(|active| {
                                                active.eq_ignore_ascii_case(&api)
                                            })
                                        }
                                    },
                                    {
                                        let api = api.clone();
                                        move || {
                                            secondary_icon_button(
                                                Lucide::Check,
                                                tr("settings.sdk_set_active"),
                                                {
                                                    let api = api.clone();
                                                    move || {
                                                        store::set_active_sdk_version(api.clone())
                                                    }
                                                },
                                            )
                                            .disabled(store::sdk_busy)
                                        }
                                    },
                                ))
                                .child(
                                    secondary_icon_button(
                                        Lucide::Trash,
                                        tr("settings.sdk_uninstall"),
                                        move || store::uninstall_sdk_version(api.clone()),
                                    )
                                    .disabled(store::sdk_busy),
                                ),
                        ),
                );
            }
            list
        }))
}

fn sdk_packages_group() -> impl IntoElement {
    view()
        .w_full()
        .min_w(px(0.0))
        .flex_col()
        .gap_2()
        .child(section_header(
            tr("settings.sdk_packages_title"),
            Some(
                version_badge(move || {
                    let pkgs = store::sdk_packages();
                    format!(
                        "{}/{}",
                        pkgs.iter().filter(|p| p.installed).count(),
                        pkgs.len()
                    )
                })
                .into_element(),
            ),
        ))
        .child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    text(tr("settings.sdk_packages_hint"))
                        .flex_1()
                        .min_w(px(0.0))
                        .text_size(px(11.5))
                        .text_color(|| theme().muted_foreground),
                )
                .child(
                    primary_icon_button(
                        Lucide::CloudDownload,
                        tr("settings.sdk_install_selected"),
                        store::install_sdk_selected,
                    )
                    .disabled(store::sdk_busy),
                ),
        )
        .child(when(
            move || store::sdk_packages().is_empty(),
            || {
                text(tr("settings.sdk_packages_empty"))
                    .text_size(px(12.0))
                    .text_color(|| theme().muted_foreground)
            },
        ))
        .child(dynamic(|| {
            let mut groups = view()
                .test_id("sdk-packages-list")
                .w_full()
                .flex_col()
                .gap_2p5();
            for (api, packages) in sdk_package_groups() {
                let mut section = view().w_full().min_w(px(0.0)).flex_col().gap_1p5().child(
                    text(SharedString::from(api))
                        .text_size(px(12.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().muted_foreground),
                );
                for pkg in packages {
                    section = section.child(sdk_package_row(pkg));
                }
                groups = groups.child(section);
            }
            groups
        }))
}

fn sdk_package_groups() -> Vec<(String, Vec<open_deveco_core::SdkPackageInfo>)> {
    let mut groups: std::collections::BTreeMap<String, Vec<open_deveco_core::SdkPackageInfo>> =
        std::collections::BTreeMap::new();
    for pkg in store::sdk_packages() {
        groups.entry(pkg.api_version.clone()).or_default().push(pkg);
    }
    let mut out: Vec<_> = groups.into_iter().collect();
    out.reverse();
    out
}

fn sdk_package_row(pkg: open_deveco_core::SdkPackageInfo) -> impl IntoElement {
    let name = pkg.name.clone();
    let check_name = name.clone();
    let selected = computed(move || store::sdk_is_selected(&check_name));
    let component_label = if pkg.component == open_deveco_core::SdkComponentKind::Bundle {
        open_deveco_core::SdkComponentKind::ALL
            .iter()
            .map(|component| component.label())
            .collect::<Vec<_>>()
            .join(" · ")
    } else {
        pkg.component.label().to_owned()
    };
    let label = format!(
        "{} · {} · {} · {}",
        component_label,
        pkg.version,
        pkg.platform,
        sdk_size(pkg.size_bytes)
    );
    let status = if pkg.installed {
        nsh_core::t!("settings.sdk_installed").to_owned()
    } else {
        nsh_core::t!("settings.sdk_not_installed").to_owned()
    };
    nsh_base::button()
        .test_id(&format!("sdk-pkg:{}", pkg.name))
        .disabled(store::sdk_busy)
        .selected(move || selected.get())
        .on_press(move || store::toggle_sdk_selected(name.clone()))
        .w_full()
        .min_w(px(0.0))
        .px_2p5()
        .py_2()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_2()
        .rounded(move || theme().radius)
        .bg(move || {
            if selected.get() {
                theme().accent
            } else {
                theme().card
            }
        })
        .border_1()
        .border_color(move || {
            if selected.get() {
                theme().ring
            } else {
                theme().border
            }
        })
        .hover(|s| {
            s.bg(move || theme().accent)
                .border_color(move || theme().ring.opacity(0.6))
        })
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .flex_col()
                .gap_0p5()
                .child(
                    text(SharedString::from(pkg.name.clone()))
                        .truncate()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || theme().foreground),
                )
                .child(
                    text(SharedString::from(label))
                        .truncate()
                        .text_size(px(11.5))
                        .text_color(move || theme().muted_foreground),
                ),
        )
        .child(
            text(SharedString::from(status))
                .text_size(px(11.5))
                .text_color(move || {
                    if pkg.installed {
                        crate::theme::success()
                    } else {
                        theme().muted_foreground
                    }
                }),
        )
}

fn settings_footer() -> impl IntoElement {
    view()
        .w_full()
        .flex_shrink_0()
        .px_4()
        .py_2p5()
        .flex_row()
        .items_center()
        .gap_3()
        .border_t_1()
        .border_color(|| theme().border)
        .bg(|| theme().sidebar)
        .child(
            text(move || {
                if let Some(message) = store::preference_error() {
                    message
                } else if store::settings_changed() {
                    tr("settings.unsaved")()
                } else if store::settings_page() == SettingsPage::Toolchains {
                    tr("interaction.footer_hint_text")()
                } else {
                    SharedString::default()
                }
            })
            .flex_1()
            .min_w(px(0.0))
            .truncate()
            .text_size(px(12.0))
            .text_color(|| {
                if store::preference_error().is_some() {
                    theme().destructive
                } else {
                    theme().muted_foreground
                }
            }),
        )
        .child(secondary_button(tr("modals.cancel"), store::close_settings_modal).min_w(px(72.)))
        .child(
            secondary_button(tr("settings.apply"), store::apply_toolchain_draft)
                .min_w(px(72.))
                .disabled(|| !store::settings_changed())
                .style_when(|| !store::settings_changed(), |s| s.opacity(0.48)),
        )
        .child(
            primary_button(tr("prefs.ok"), store::save_toolchain_modal)
                .test_id("settings-ok")
                .min_w(px(72.)),
        )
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
                    .h(px(30.0)),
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
        .h(px(20.0))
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

    use super::*;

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
                app.wait_for("discarded-sdk-path a")?;
                assert_eq!(app.screen().input_text("id:settings-search")?, Some(""));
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
            fn install_sdk_packages(
                &self,
                _sdk_root: &Path,
                packages: &[SdkPackageInfo],
                _mirror_url: Option<&str>,
                _proxy_url: Option<&str>,
                progress: &(dyn Fn(SdkDownloadProgress) + Send + Sync),
                cancelled: &(dyn Fn() -> bool + Send + Sync),
            ) -> CoreResult<Vec<SdkInstalledVersion>> {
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
                    root: PathBuf::from("/tmp/mock-sdk/API14"),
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

        // 2. Clicking a package row toggles selection reactively.
        assert!(!app.screen().selected("id:sdk-pkg:ets-linux-x64-14.zip")?);
        app.press("id:sdk-pkg:ets-linux-x64-14.zip")?;
        app.wait_for("id:sdk-pkg:ets-linux-x64-14.zip")?;
        assert!(app.screen().selected("id:sdk-pkg:ets-linux-x64-14.zip")?);

        // 3. Install updates progress bar width > 0 and calls backend cancel.
        app.press("Install Selected / Missing")?;
        app.wait_for("ets-linux-x64-14.zip · Downloading · 1.0 KiB / 2.0 KiB")?;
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
        app.wait_for("Uninstall Version")?;
        app.wait_for("1/2")?;
        app.wait_for("Node: unapplied/node")?;
        assert_eq!(app.screen().count("text:Not installed")?, 1);

        // 5. Uninstall refreshes installed list back to empty state in place.
        app.press("Uninstall Version")?;
        app.wait_for("No installed OpenHarmony API versions found. Click Refresh Installed to scan the SDK root again.")?;
        app.wait_for("0/2")?;
        assert_eq!(app.screen().count("text:Not installed")?, 2);
        Ok(())
    }
}
