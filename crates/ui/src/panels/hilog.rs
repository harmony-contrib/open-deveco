//! 底部面板：HiLog 实时设备日志与级别/关键字过滤。

use nsh_base::{input, theme};
use nsh_core::LineHeight;
use nsh_core::prelude::*;
use open_deveco_core::HiLogLevel;

use crate::controls::secondary_button;
use crate::i18n::{tr, tr_string};
use crate::store;

pub fn hilog_panel() -> impl IntoElement {
    let mut level_buttons = view().flex_row().items_center().gap_1();
    for (lvl, label_key, fixed_txt) in [
        (HiLogLevel::Debug, Some("panels.hilog_all"), ""),
        (HiLogLevel::Info, None, "I"),
        (HiLogLevel::Warn, None, "W"),
        (HiLogLevel::Error, None, "E"),
        (HiLogLevel::Fatal, None, "F"),
    ] {
        let selected = move || store::hilog_min_level() == lvl;
        level_buttons = level_buttons.child(
            nsh_base::button()
                .selected(selected)
                .on_press(move || store::set_hilog_min_level(lvl))
                .h(px(22.0))
                .px_1p5()
                .items_center()
                .justify_center()
                .rounded(px(3.0))
                .bg(move || {
                    if selected() {
                        theme().primary
                    } else {
                        theme().secondary
                    }
                })
                .hover(|s| s.bg(move || theme().accent))
                .child(
                    text(move || -> SharedString {
                        match label_key {
                            Some(k) => nsh_core::t!(k).into(),
                            None => fixed_txt.into(),
                        }
                    })
                        .text_size(px(11.0))
                        .line_height(LineHeight::Normal)
                        .text_color(move || {
                            if selected() {
                                theme().primary_foreground
                            } else {
                                theme().secondary_foreground
                            }
                        }),
                ),
        );
    }

    view()
        .flex_1()
        .w_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .child(
            view()
                .h(px(30.0))
                .px_2p5()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .bg(move || theme().card)
                .border_b_1()
                .border_color(move || theme().border)
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_1p5()
                        .child(secondary_button(
                            move || -> SharedString {
                                if store::hilog_running() {
                                    nsh_core::t!("panels.hilog_stop").into()
                                } else {
                                    nsh_core::t!("panels.hilog_start").into()
                                }
                            },
                            store::toggle_hilog,
                        ))
                        .child(level_buttons)
                        .child(secondary_button(tr("panels.hilog_clear"), store::clear_hilog)),
                )
                .child(
                    input()
                        .w(px(210.0))
                        .h(px(22.0))
                        .px_2()
                        .rounded(px(3.0))
                        .bg(move || theme().background)
                        .border_1()
                        .border_color(move || theme().border)
                        .value(store::hilog_filter)
                        .on_change(move |val: &str| store::set_hilog_filter(val.to_owned()))
                        .placeholder(tr_string("panels.hilog_filter_placeholder"))
                        .placeholder_color(|| color(theme().muted_foreground))
                        .caret_color(|| color(theme().primary))
                        .text_size(px(11.5))
                        .text_color(move || theme().foreground),
                ),
        )
        .child(
            scroll().flex_1().w_full().min_h(px(0.0)).child(
                view()
                    .w_full()
                    .p_2p5()
                    .flex_col()
                    .gap_0p5()
                    .child(when(
                        move || store::filtered_hilog_entries().is_empty(),
                        || {
                            text(tr("panels.hilog_waiting"))
                                .text_size(px(12.5))
                                .line_height(LineHeight::Normal)
                                .text_color(move || theme().muted_foreground)
                        },
                    ))
                    .child(each(
                        move || {
                            store::filtered_hilog_entries()
                                .into_iter()
                                .enumerate()
                                .collect::<Vec<_>>()
                        },
                        |(idx, entry)| format!("{}:{}", idx, entry.raw),
                        |item, _| {
                            let (_, entry) = item.get_untracked();
                            let lvl = entry.level;
                            let line_str = if entry.timestamp.is_empty() {
                                entry.raw
                            } else {
                                format!(
                                    "{} {} [{}] {}/{}: {}",
                                    entry.timestamp,
                                    lvl.as_char(),
                                    entry.pid,
                                    entry.domain,
                                    entry.tag,
                                    entry.message
                                )
                            };
                            text(line_str)
                                .text_size(px(11.5))
                                .line_height(LineHeight::Normal)
                                .text_color(move || match lvl {
                                    HiLogLevel::Error | HiLogLevel::Fatal => {
                                        color(theme().destructive)
                                    }
                                    HiLogLevel::Warn => hsla(0.11, 0.72, 0.62, 1.0),
                                    HiLogLevel::Info => color(theme().foreground),
                                    HiLogLevel::Debug => color(theme().muted_foreground),
                                })
                        },
                    )),
            ),
        )
}
