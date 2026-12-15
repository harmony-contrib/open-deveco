//! SDK 与 HarmonyOS / OpenHarmony 工具链配置弹窗（持久化到 SQLite settings 表）。

use nsh_base::{input, theme};
use nsh_core::LineHeight;
use nsh_core::prelude::*;

use crate::controls::{primary_button, secondary_button};
use crate::i18n::{tr, tr_string};
use crate::store;

pub fn settings_modal() -> impl IntoElement {
    view()
        .absolute()
        .inset_0()
        .z_index(120)
        .items_center()
        .justify_center()
        .bg(|| hsla(0.0, 0.0, 0.0, 0.58))
        .child(
            view()
                .w(px(560.0))
                .p_5()
                .flex_col()
                .gap_3()
                .rounded(move || theme().radius)
                .bg(move || theme().popover)
                .border_1()
                .border_color(move || theme().border)
                .shadow_lg()
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(
                            view()
                                .flex_col()
                                .gap_0p5()
                                .child(
                                    text(tr("settings.title"))
                                        .text_size(px(15.0))
                                        .line_height(LineHeight::Normal)
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || theme().popover_foreground),
                                )
                                .child(
                                    text(tr("settings.subtitle"))
                                        .text_size(px(12.0))
                                        .line_height(LineHeight::Normal)
                                        .text_color(move || theme().muted_foreground),
                                ),
                        )
                        .child(secondary_button(tr("settings.auto_detect"), store::detect_toolchain_draft)),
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
                ))
                .child(
                    view()
                        .pt_1()
                        .flex_row()
                        .items_center()
                        .justify_end()
                        .gap_2()
                        .child(secondary_button(tr("modals.cancel"), store::close_settings_modal))
                        .child(primary_button(tr("settings.save"), store::save_toolchain_modal)),
                ),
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
                .text_color(move || theme().popover_foreground),
        )
        .child(
            input()
                .w_full()
                .h(px(30.0))
                .px_2p5()
                .rounded(px(4.0))
                .bg(move || theme().background)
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
