//! 独立 SDK 与 HarmonyOS / OpenHarmony 工具链设置窗口（持久化到 SQLite settings 表）。

use nsh_base::{input, theme};
use nsh_core::LineHeight;
use nsh_core::desktop::WindowKind;
use nsh_core::prelude::*;

use crate::controls::{primary_button, secondary_button};
use crate::i18n::{tr, tr_string};
use crate::icons;
use crate::store;

use super::{tool_window, window_title_bar};

pub fn settings_window() -> impl IntoElement {
    tool_window(
        "open-deveco-settings",
        WindowKind::Dialog,
        (600.0, 560.0),
        tr_string("settings.title"),
        store::show_settings_modal,
        store::set_settings_window_open,
        settings_window_content,
    )
}

fn settings_window_content() -> impl IntoElement {
    view()
        .flex_1()
        .w_full()
        .h_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .bg(move || theme().background)
        .text_color(move || theme().foreground)
        .child(window_title_bar(icons::SETTINGS, tr("settings.title"), None))
        .child(
            scroll()
                .flex_1()
                .w_full()
                .min_h(px(0.0))
                .child(
                    view()
                        .w_full()
                        .p_5()
                        .flex_col()
                        .gap_3()
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .child(
                                    text(tr("settings.subtitle"))
                                        .flex_1()
                                        .text_size(px(12.0))
                                        .line_height(LineHeight::Normal)
                                        .text_color(move || theme().muted_foreground),
                                )
                                .child(secondary_button(
                                    tr("settings.auto_detect"),
                                    store::detect_toolchain_draft,
                                )),
                        )
                        .child(field_row(
                            tr("settings.sdk_root"),
                            tr_string("settings.sdk_placeholder"),
                            store::draft_sdk_path,
                            store::set_draft_sdk_path,
                        ))
                        .child(field_row(
                            tr("settings.ohpm_label"),
                            tr_string("settings.ohpm_placeholder"),
                            store::draft_ohpm_path,
                            store::set_draft_ohpm_path,
                        ))
                        .child(field_row(
                            tr("settings.hvigorw_label"),
                            tr_string("settings.hvigorw_placeholder"),
                            store::draft_hvigorw_path,
                            store::set_draft_hvigorw_path,
                        ))
                        .child(field_row(
                            tr("settings.hdc_label"),
                            tr_string("settings.hdc_placeholder"),
                            store::draft_hdc_path,
                            store::set_draft_hdc_path,
                        ))
                        .child(field_row(
                            tr("settings.node_label"),
                            tr_string("settings.node_placeholder"),
                            store::draft_node_path,
                            store::set_draft_node_path,
                        ))
                        .child(field_row(
                            tr("settings.java_label"),
                            tr_string("settings.java_placeholder"),
                            store::draft_java_home,
                            store::set_draft_java_home,
                        )),
                ),
        )
        .child(
            view()
                .w_full()
                .px_5()
                .py_3()
                .flex_row()
                .items_center()
                .justify_end()
                .gap_2()
                .bg(move || theme().card)
                .border_t_1()
                .border_color(move || theme().border)
                .child(secondary_button(
                    tr("modals.cancel"),
                    store::close_settings_modal,
                ))
                .child(primary_button(
                    tr("settings.save"),
                    store::save_toolchain_modal,
                )),
        )
}

fn field_row(
    label: impl IntoReactive<SharedString>,
    placeholder_text: impl IntoReactive<String>,
    get_val: fn() -> String,
    set_val: fn(String),
) -> impl IntoElement {
    view()
        .w_full()
        .flex_col()
        .gap_1()
        .child(
            text(label)
                .text_size(px(12.0))
                .line_height(LineHeight::Normal)
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || theme().foreground),
        )
        .child(
            input()
                .w_full()
                .h(px(30.0))
                .px_2p5()
                .rounded(px(4.0))
                .bg(move || theme().card)
                .border_1()
                .border_color(move || theme().border)
                .value(get_val)
                .on_change(move |val: &str| set_val(val.to_owned()))
                .placeholder(placeholder_text)
                .placeholder_color(|| color(theme().muted_foreground))
                .caret_color(|| color(theme().primary))
                .text_size(px(12.5))
                .text_color(move || theme().foreground),
        )
}
