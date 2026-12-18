//! 底部面板：Build 构建输出日志。

use nsh_base::theme;
use nsh_core::LineHeight;
use nsh_core::prelude::*;

use crate::controls::{secondary_icon_button, spinner_icon};
use crate::i18n::tr;
use crate::icons::Lucide;
use crate::store;

pub fn logs_panel() -> impl IntoElement {
    view()
        .flex_1()
        .w_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .child(
            super::panel_toolbar()
                .child(super::panel_title(crate::store::BottomTab::BuildOutput))
                .child(view().flex_1())
                .child(when(store::build_busy, || {
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(spinner_icon(15., || color(theme().ring)))
                        .child(secondary_icon_button(
                            Lucide::Square,
                            tr("panels.build_cancel"),
                            store::cancel_active_build,
                        ))
                }))
                .child(secondary_icon_button(
                    Lucide::Eraser,
                    tr("panels.build_clear"),
                    store::clear_output_logs,
                ))
                .child(super::hide_tool()),
        )
        .child(scroll().flex_1().w_full().min_h(px(0.0)).child(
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
        ))
}
