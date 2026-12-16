//! 文件与目录管理弹窗：重命名、新建文件/目录、删除确认。

use nsh_base::{input, theme};
use nsh_core::LineHeight;
use nsh_core::prelude::*;

use crate::controls::{primary_button, secondary_button};
use crate::i18n::{tr, tr_string};
use crate::store;

pub fn rename_modal() -> impl IntoElement {
    view()
        .absolute()
        .inset_0()
        .z_index(100)
        .items_center()
        .justify_center()
        .bg(|| hsla(0.0, 0.0, 0.0, 0.55))
        .child(
            view()
                .w(px(390.0))
                .p_4()
                .flex_col()
                .gap_3()
                .rounded(move || theme().radius)
                .bg(move || theme().popover)
                .border_1()
                .border_color(move || theme().border)
                .shadow_lg()
                .child(
                    view()
                        .flex_col()
                        .gap_1()
                        .child(
                            text(tr("modals.rename_title"))
                                .text_size(px(14.0))
                                .line_height(LineHeight::Normal)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().popover_foreground),
                        )
                        .child(
                            text(store::rename_target_rel_path)
                                .truncate()
                                .text_size(px(11.5))
                                .line_height(LineHeight::Normal)
                                .text_color(move || theme().muted_foreground),
                        ),
                )
                .child(
                    input()
                        .w_full()
                        .h(px(32.0))
                        .px_2p5()
                        .rounded(px(4.0))
                        .bg(move || theme().background)
                        .border_1()
                        .border_color(move || theme().border)
                        .value(store::rename_draft)
                        .on_change(move |val: &str| store::set_rename_draft(val.to_owned()))
                        .placeholder(tr_string("modals.rename_placeholder"))
                        .placeholder_color(|| color(theme().muted_foreground))
                        .caret_color(|| color(theme().primary))
                        .text_size(px(13.0))
                        .text_color(move || theme().foreground),
                )
                .child(when(
                    move || store::rename_error().is_some(),
                    || {
                        text(move || store::rename_error().unwrap_or_default())
                            .text_size(px(12.0))
                            .line_height(LineHeight::Normal)
                            .text_color(move || theme().destructive)
                    },
                ))
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_end()
                        .gap_2()
                        .child(secondary_button(tr("modals.cancel"), store::cancel_rename_tab))
                        .child(primary_button(tr("modals.ok"), store::commit_rename_tab)),
                ),
        )
}

pub fn new_entry_modal() -> impl IntoElement {
    view()
        .absolute()
        .inset_0()
        .z_index(110)
        .items_center()
        .justify_center()
        .bg(|| hsla(0.0, 0.0, 0.0, 0.55))
        .child(
            view()
                .w(px(390.0))
                .p_4()
                .flex_col()
                .gap_3()
                .rounded(move || theme().radius)
                .bg(move || theme().popover)
                .border_1()
                .border_color(move || theme().border)
                .shadow_lg()
                .child(
                    view()
                        .flex_col()
                        .gap_1()
                        .child(
                            text(move || -> SharedString {
                                if store::new_entry_is_dir() {
                                    nsh_core::t!("modals.new_folder_title").into()
                                } else {
                                    nsh_core::t!("modals.new_file_title").into()
                                }
                            })
                            .text_size(px(14.0))
                            .line_height(LineHeight::Normal)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(move || theme().popover_foreground),
                        )
                        .child(
                            text(move || {
                                format!(
                                    "{}{}",
                                    nsh_core::t!("modals.parent_dir_prefix"),
                                    store::new_entry_parent_dir()
                                )
                            })
                            .truncate()
                            .text_size(px(11.5))
                            .line_height(LineHeight::Normal)
                            .text_color(move || theme().muted_foreground),
                        ),
                )
                .child(
                    input()
                        .w_full()
                        .h(px(32.0))
                        .px_2p5()
                        .rounded(px(4.0))
                        .bg(move || theme().background)
                        .border_1()
                        .border_color(move || theme().border)
                        .value(store::new_entry_draft)
                        .on_change(move |val: &str| store::set_new_entry_draft(val.to_owned()))
                        .placeholder(move || {
                            if store::new_entry_is_dir() {
                                nsh_core::t!("modals.new_folder_placeholder")
                            } else {
                                nsh_core::t!("modals.new_file_placeholder")
                            }
                        })
                        .placeholder_color(|| color(theme().muted_foreground))
                        .caret_color(|| color(theme().primary))
                        .text_size(px(13.0))
                        .text_color(move || theme().foreground),
                )
                .child(when(
                    move || store::new_entry_error().is_some(),
                    || {
                        text(move || store::new_entry_error().unwrap_or_default())
                            .text_size(px(12.0))
                            .line_height(LineHeight::Normal)
                            .text_color(move || theme().destructive)
                    },
                ))
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_end()
                        .gap_2()
                        .child(secondary_button(tr("modals.cancel"), store::cancel_new_entry))
                        .child(primary_button(tr("modals.create"), store::commit_new_entry)),
                ),
        )
}

pub fn delete_confirm_modal() -> impl IntoElement {
    view()
        .absolute()
        .inset_0()
        .z_index(110)
        .items_center()
        .justify_center()
        .bg(|| hsla(0.0, 0.0, 0.0, 0.55))
        .child(
            view()
                .w(px(390.0))
                .p_4()
                .flex_col()
                .gap_3()
                .rounded(move || theme().radius)
                .bg(move || theme().popover)
                .border_1()
                .border_color(move || theme().border)
                .shadow_lg()
                .child(
                    text(tr("modals.delete_title"))
                        .text_size(px(14.0))
                        .line_height(LineHeight::Normal)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().popover_foreground),
                )
                .child(
                    text(move || {
                        format!(
                            "{}{}{}",
                            nsh_core::t!("modals.delete_confirm_prefix"),
                            store::delete_target_rel().unwrap_or_default(),
                            nsh_core::t!("modals.delete_confirm_suffix"),
                        )
                    })
                    .text_size(px(12.5))
                    .line_height(LineHeight::Normal)
                    .text_color(move || theme().muted_foreground),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_end()
                        .gap_2()
                        .child(secondary_button(tr("modals.cancel"), store::cancel_delete_entry))
                        .child(primary_button(tr("modals.delete"), store::commit_delete_entry)),
                ),
        )
}
