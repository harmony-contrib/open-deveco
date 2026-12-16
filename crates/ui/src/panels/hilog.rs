//! 底部面板：HiLog 实时设备日志与级别/关键字过滤。

use nsh_base::theme;
use nsh_core::LineHeight;
use nsh_core::prelude::*;
use open_deveco_core::HiLogLevel;

use crate::controls::{scope_chip, secondary_button, text_field};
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
            scope_chip(
                move || -> SharedString {
                    match label_key {
                        Some(k) => nsh_core::t!(k).into(),
                        None => fixed_txt.into(),
                    }
                },
                selected,
                move || store::set_hilog_min_level(lvl),
            )
            .px_1p5(),
        );
    }

    view()
        .flex_1()
        .w_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .child(
            super::panel_toolbar()
                .child(
                    view()
                        .min_w(px(0.0))
                        .max_w(relative(1.0))
                        .flex_row()
                        .flex_wrap()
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
                    text_field()
                        .flex_1()
                        .min_w(px(116.0))
                        .max_w(px(210.0))
                        .value(store::hilog_filter)
                        .on_change(move |val: &str| store::set_hilog_filter(val.to_owned()))
                        .placeholder(tr_string("panels.hilog_filter_placeholder")),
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
                                    HiLogLevel::Warn => color(crate::theme::WARNING),
                                    HiLogLevel::Info => color(theme().foreground),
                                    HiLogLevel::Debug => color(theme().muted_foreground),
                                })
                        },
                    )),
            ),
        )
}
