//! LSP 深度交互弹窗：符号重命名、Code Actions 快速修复与工作区符号跳转。

use nsh_base::{input, theme};
use nsh_core::LineHeight;
use nsh_core::prelude::*;

use crate::controls::{primary_button, secondary_button};
use crate::i18n::{tr, tr_string};
use crate::store;

pub fn rename_symbol_modal() -> impl IntoElement {
    view()
        .absolute()
        .inset_0()
        .z_index(120)
        .items_center()
        .justify_center()
        .bg(|| hsla(0.0, 0.0, 0.0, 0.55))
        .child(
            view()
                .w(px(420.0))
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
                            text(tr("modals.rename_symbol_title"))
                                .text_size(px(14.0))
                                .line_height(LineHeight::Normal)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().popover_foreground),
                        )
                        .child(
                            text(move || SharedString::from(store::rename_symbol_old_name()))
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
                        .value(store::rename_symbol_new_name)
                        .on_change(move |val: &str| {
                            store::set_rename_symbol_new_name(val.to_owned())
                        })
                        .placeholder(tr_string("modals.rename_symbol_placeholder"))
                        .placeholder_color(|| color(theme().muted_foreground))
                        .caret_color(|| color(theme().primary))
                        .text_size(px(13.0))
                        .text_color(move || theme().foreground),
                )
                .child(when(
                    move || store::rename_symbol_error().is_some(),
                    || {
                        text(move || store::rename_symbol_error().unwrap_or_default())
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
                        .child(secondary_button(
                            tr("modals.cancel"),
                            store::cancel_rename_symbol,
                        ))
                        .child(primary_button(
                            tr("modals.ok"),
                            store::commit_rename_symbol,
                        )),
                ),
        )
}

pub fn code_actions_modal() -> impl IntoElement {
    view()
        .absolute()
        .inset_0()
        .z_index(130)
        .items_center()
        .justify_center()
        .bg(|| hsla(0.0, 0.0, 0.0, 0.45))
        .child(
            view()
                .w(px(480.0))
                .p_4()
                .flex_col()
                .gap_2p5()
                .rounded(move || theme().radius)
                .bg(move || theme().popover)
                .border_1()
                .border_color(move || theme().border)
                .shadow_lg()
                .child(
                    text(tr("modals.code_actions_title"))
                        .text_size(px(14.0))
                        .line_height(LineHeight::Normal)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().popover_foreground),
                )
                .child(when(
                    move || store::code_actions().is_empty(),
                    || {
                        text(tr("modals.code_actions_empty"))
                            .text_size(px(12.0))
                            .line_height(LineHeight::Normal)
                            .text_color(move || theme().muted_foreground)
                    },
                ))
                .child(
                    scroll().max_h(px(280.0)).w_full().child(
                        view().w_full().flex_col().gap_1().child(each(
                            move || {
                                store::code_actions()
                                    .into_iter()
                                    .enumerate()
                                    .collect::<Vec<_>>()
                            },
                            |(idx, _)| *idx,
                            |item, _| {
                                let (idx, action) = item.get_untracked();
                                let title = action.title.clone();
                                let kind = action.kind.clone().unwrap_or_default();
                                nsh_base::button()
                                    .w_full()
                                    .justify_start()
                                    .px_2p5()
                                    .py_1p5()
                                    .rounded(px(4.0))
                                    .hover(|s| s.bg(move || theme().accent))
                                    .on_press(move || store::apply_code_action(idx))
                                    .flex_col()
                                    .items_start()
                                    .gap_0p5()
                                    .child(
                                        text(SharedString::from(title))
                                            .text_size(px(12.5))
                                            .line_height(LineHeight::Normal)
                                            .text_color(move || theme().foreground),
                                    )
                                    .child(
                                        text(SharedString::from(kind))
                                            .text_size(px(11.0))
                                            .line_height(LineHeight::Normal)
                                            .text_color(move || theme().muted_foreground),
                                    )
                            },
                        )),
                    ),
                )
                .child(
                    view()
                        .flex_row()
                        .justify_end()
                        .child(secondary_button(
                            tr("modals.cancel"),
                            store::close_code_actions,
                        )),
                ),
        )
}

pub fn workspace_symbol_modal() -> impl IntoElement {
    view()
        .absolute()
        .inset_0()
        .z_index(140)
        .items_center()
        .justify_center()
        .bg(|| hsla(0.0, 0.0, 0.0, 0.45))
        .child(
            view()
                .w(px(560.0))
                .p_4()
                .flex_col()
                .gap_3()
                .rounded(move || theme().radius)
                .bg(move || theme().popover)
                .border_1()
                .border_color(move || theme().border)
                .shadow_lg()
                .child(
                    text(tr("modals.workspace_symbol_title"))
                        .text_size(px(14.0))
                        .line_height(LineHeight::Normal)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().popover_foreground),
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
                        .value(store::workspace_symbol_query)
                        .on_change(move |val: &str| {
                            store::set_workspace_symbol_query(val.to_owned())
                        })
                        .placeholder(tr_string("modals.workspace_symbol_placeholder"))
                        .placeholder_color(|| color(theme().muted_foreground))
                        .caret_color(|| color(theme().primary))
                        .text_size(px(13.0))
                        .text_color(move || theme().foreground),
                )
                .child(when(
                    move || store::workspace_symbol_results().is_empty(),
                    || {
                        text(tr("modals.workspace_symbol_empty"))
                            .text_size(px(12.0))
                            .line_height(LineHeight::Normal)
                            .text_color(move || theme().muted_foreground)
                    },
                ))
                .child(
                    scroll().max_h(px(320.0)).w_full().child(
                        view().w_full().flex_col().gap_0p5().child(each(
                            move || {
                                store::workspace_symbol_results()
                                    .into_iter()
                                    .enumerate()
                                    .collect::<Vec<_>>()
                            },
                            |(idx, _)| *idx,
                            |item, _| {
                                let (idx, symbol) = item.get_untracked();
                                let file_name = symbol
                                    .file
                                    .file_name()
                                    .and_then(|n| n.to_str())
                                    .unwrap_or("file")
                                    .to_owned();
                                let label = format!(
                                    "{}  {:?}  {}:{}",
                                    symbol.name,
                                    symbol.kind,
                                    file_name,
                                    symbol.range.start.line + 1,
                                );
                                nsh_base::button()
                                    .w_full()
                                    .justify_start()
                                    .px_2()
                                    .py_1p5()
                                    .rounded(px(3.0))
                                    .hover(|s| s.bg(move || theme().accent))
                                    .on_press(move || store::jump_to_workspace_symbol(idx))
                                    .child(
                                        text(SharedString::from(label))
                                            .truncate()
                                            .text_size(px(12.0))
                                            .line_height(LineHeight::Normal)
                                            .text_color(move || theme().foreground),
                                    )
                            },
                        )),
                    ),
                )
                .child(
                    view()
                        .flex_row()
                        .justify_end()
                        .child(secondary_button(
                            tr("modals.cancel"),
                            store::close_workspace_symbol_modal,
                        )),
                ),
        )
}
