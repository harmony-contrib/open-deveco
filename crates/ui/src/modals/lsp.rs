//! LSP 深度交互弹窗：符号重命名、Code Actions 快速修复与工作区符号跳转。

use nsh_base::theme;
use nsh_core::LineHeight;
use nsh_core::prelude::*;

use crate::controls::{modal_layer, modal_shell, primary_button, secondary_button, text_field};
use crate::i18n::{tr, tr_string};
use crate::store;

pub fn rename_symbol_modal() -> impl IntoElement {
    super::dismiss_on_escape(store::cancel_rename_symbol);
    modal_layer(120).child(
        modal_shell(420.0)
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
                text_field()
                    .auto_focus(true)
                    .on_submit(|_: &str| store::commit_rename_symbol())
                    .w_full()
                    .h(px(32.0))
                    .value(store::rename_symbol_new_name)
                    .on_change(move |val: &str| store::set_rename_symbol_new_name(val.to_owned()))
                    .placeholder(tr_string("modals.rename_symbol_placeholder")),
            )
            .child(when(
                || store::plugin_rename_preview().is_some(),
                || {
                    scroll().w_full().max_h(px(240.0)).child(
                        text(|| store::plugin_rename_preview().unwrap_or_default())
                            .w_full()
                            .text_size(px(12.0))
                            .line_height(LineHeight::Normal)
                            .text_color(move || theme().popover_foreground),
                    )
                },
            ))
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
                        || {
                            if store::plugin_rename_preview().is_some() {
                                tr("modals.plugin_rename_apply")()
                            } else if store::plugin_rename_request() {
                                tr("modals.plugin_rename_preview")()
                            } else {
                                tr("modals.ok")()
                            }
                        },
                        store::commit_rename_symbol,
                    )),
            ),
    )
}

fn binding_actions(bounds: Bounds<Points>) -> impl IntoElement {
    use nsh_core::{
        keymap::{OverFocused, When},
        overlay::{Align, Placement},
    };
    let selected = signal(0_usize);
    let items = store::code_actions();
    let len = items.len();
    for key in ["up", "down", "enter", "escape"] {
        nsh_core::element::on_key_with(
            key,
            nsh_core::element::KeyOptions {
                when: When::Always,
                over_focused: OverFocused::Always,
                ..Default::default()
            },
            move |_| {
                let index = selected.get_untracked();
                match key {
                    "escape" => store::close_code_actions(),
                    "enter" => store::apply_code_action(index),
                    "up" => selected.set((index + len - 1) % len),
                    _ => selected.set((index + 1) % len),
                }
            },
        );
    }
    let mut menu = view()
        .flex_col()
        .p_1()
        .rounded(px(7.))
        .border_1()
        .border_color(|| theme().input)
        .bg(|| theme().popover)
        .shadow_lg();
    for (index, action) in items.into_iter().enumerate() {
        menu = menu.child(
            nsh_base::button()
                .w_full()
                .h(px(28.))
                .px_2()
                .rounded(px(4.))
                .flex_row()
                .gap_2()
                .items_center()
                .justify_start()
                .bg(move || crate::controls::item_background(selected.get() == index, false))
                .hover(|s| s.bg(|| theme().accent))
                .on_press(move || store::apply_code_action(index))
                .child(crate::controls::lucide_icon(
                    crate::icons::Lucide::Lightbulb,
                    15.,
                    || color(theme().foreground),
                ))
                .child(
                    text(SharedString::from(action.title))
                        .text_size(px(13.))
                        .text_color(|| theme().popover_foreground),
                ),
        );
    }
    overlay()
        .anchor_bounds(move || bounds)
        .placement(Placement::Bottom)
        .align(Align::Start)
        .offset(px(2.))
        .on_press_outside(|_: &Point<Points>| store::close_code_actions())
        .child(menu)
}

pub fn code_actions_modal() -> impl IntoElement {
    if store::has_binding_action()
        && let Some((_, api)) = crate::plugins::EditorTarget::Primary.api()
        && let Some(caret) = api.caret_bounds()
    {
        return binding_actions(caret.page_bounds).into_element();
    }
    super::dismiss_on_escape(store::close_code_actions);
    modal_layer(130)
        .child(
            modal_shell(520.0)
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
                .child(scroll().max_h(px(280.0)).w_full().child(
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
                ))
                .child(view().flex_row().justify_end().child(secondary_button(
                    tr("modals.cancel"),
                    store::close_code_actions,
                ))),
        )
        .into_element()
}

pub fn workspace_symbol_modal() -> impl IntoElement {
    super::dismiss_on_escape(store::close_workspace_symbol_modal);
    modal_layer(140).child(
        modal_shell(680.0)
            .child(
                text(tr("modals.workspace_symbol_title"))
                    .text_size(px(14.0))
                    .line_height(LineHeight::Normal)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(move || theme().popover_foreground),
            )
            .child(
                text_field()
                    .auto_focus(true)
                    .on_submit(|_: &str| store::jump_to_workspace_symbol(0))
                    .w_full()
                    .h(px(32.0))
                    .value(store::workspace_symbol_query)
                    .on_change(move |val: &str| store::set_workspace_symbol_query(val.to_owned()))
                    .placeholder(tr_string("modals.workspace_symbol_placeholder")),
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
            .child(scroll().max_h(px(354.0)).w_full().child(
                view().w_full().flex_col().gap_0p5().child(each(
                    move || {
                        store::workspace_symbol_results()
                            .into_iter()
                            .enumerate()
                            .collect::<Vec<_>>()
                    },
                    |(idx, symbol)| {
                        (
                            *idx,
                            symbol.file.clone(),
                            symbol.range.start.line,
                            symbol.range.start.column,
                            symbol.name.clone(),
                            symbol.kind,
                        )
                    },
                    |item, _| {
                        let (idx, symbol) = item.get_untracked();
                        let file_name = symbol
                            .file
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("file")
                            .to_owned();
                        let location = format!("{}:{}", file_name, symbol.range.start.line + 1);
                        nsh_base::button()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .w_full()
                            .justify_start()
                            .px_2()
                            .py_1p5()
                            .rounded(px(3.0))
                            .hover(|s| s.bg(move || theme().accent))
                            .on_press(move || store::jump_to_workspace_symbol(idx))
                            .child(crate::controls::semantic_icon(
                                crate::icons::symbol_icon(symbol.kind),
                                15.,
                            ))
                            .child(
                                text(symbol.name)
                                    .flex_1()
                                    .min_w(px(0.))
                                    .text_left()
                                    .truncate()
                                    .text_size(px(12.0))
                                    .line_height(LineHeight::Normal)
                                    .text_color(move || theme().foreground),
                            )
                            .child(
                                text(location)
                                    .max_w(relative(0.5))
                                    .truncate()
                                    .text_size(px(12.))
                                    .text_color(|| theme().muted_foreground),
                            )
                    },
                )),
            ))
            .child(view().flex_row().justify_end().child(secondary_button(
                tr("modals.cancel"),
                store::close_workspace_symbol_modal,
            ))),
    )
}
