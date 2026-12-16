//! 右侧辅助栏：ArkUI Previewer 预览器占位面板（`PLACEHOLDER-02`）。

use nsh_base::theme;
use nsh_core::LineHeight;
use nsh_core::prelude::*;

use crate::controls::secondary_icon_button;
use crate::i18n::tr;
use crate::icons;
use crate::store;

pub fn previewer_body() -> impl IntoElement {
    view()
        .w_full()
        .flex_col()
        .gap_3()
        .child(
            text(tr("panels.preview_title"))
                .text_size(px(13.0))
                .line_height(LineHeight::Normal)
                .font_weight(FontWeight::SEMIBOLD),
        )
        .child(
            text(store::preview_state_label)
                .text_size(px(12.0))
                .line_height(LineHeight::Normal)
                .text_color(move || theme().muted_foreground),
        )
        .child(
            view()
                .w_full()
                .h(px(340.0))
                .p_3()
                .rounded(px(18.0))
                .border_2()
                .border_color(move || theme().border)
                .bg(move || theme().background)
                .flex_col()
                .child(
                    view()
                        .h(px(20.0))
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(
                            text("14:50")
                                .text_size(px(11.0))
                                .line_height(LineHeight::Normal)
                                .text_color(move || theme().muted_foreground),
                        )
                        .child(
                            text("HarmonyOS")
                                .text_size(px(11.0))
                                .line_height(LineHeight::Normal)
                                .text_color(move || theme().muted_foreground),
                        ),
                )
                .child(
                    view()
                        .flex_1()
                        .items_center()
                        .justify_center()
                        .gap_2()
                        .child(
                            text("Hello Open-DevEco")
                                .text_size(px(15.0))
                                .line_height(LineHeight::Normal)
                                .font_weight(FontWeight::BOLD),
                        )
                        .child(
                            text(tr("panels.preview_stub_subtitle"))
                                .text_size(px(12.0))
                                .line_height(LineHeight::Normal)
                                .text_color(move || theme().muted_foreground),
                        ),
                ),
        )
        .child(secondary_icon_button(
            icons::PLAY,
            tr("panels.start_preview"),
            store::trigger_preview,
        ))
}
