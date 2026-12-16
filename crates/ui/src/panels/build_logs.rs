//! 底部面板：Build 构建输出日志。

use nsh_base::theme;
use nsh_core::LineHeight;
use nsh_core::prelude::*;

use crate::controls::secondary_button;
use crate::i18n::tr;
use crate::store;

pub fn logs_panel() -> impl IntoElement {
    view()
        .flex_1()
        .w_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .child(
            view()
                .h(px(28.0))
                .px_2p5()
                .flex_row()
                .items_center()
                .justify_end()
                .gap_1p5()
                .bg(move || theme().card)
                .border_b_1()
                .border_color(move || theme().border)
                .child(when(store::build_busy, || {
                    secondary_button(tr("panels.build_cancel"), store::cancel_active_build)
                }))
                .child(secondary_button(
                    tr("panels.build_clear"),
                    store::clear_output_logs,
                )),
        )
        .child(
            scroll().flex_1().w_full().min_h(px(0.0)).child(
                view().w_full().p_3().flex_col().gap_1().child(each(
                    move || {
                        store::output_logs()
                            .into_iter()
                            .enumerate()
                            .collect::<Vec<_>>()
                    },
                    |(idx, _)| *idx,
                    |item, _| {
                        text(move || item.get().1)
                            .text_size(px(12.5))
                            .line_height(LineHeight::Normal)
                            .text_color(move || theme().muted_foreground)
                    },
                )),
            ),
        )
}
