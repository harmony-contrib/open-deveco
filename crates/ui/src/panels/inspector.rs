//! 右侧辅助栏：ArkUI Inspector 组件树检查器占位面板（`PLACEHOLDER-07`）。

use nsh_base::theme;
use nsh_core::LineHeight;
use nsh_core::prelude::*;

use crate::i18n::tr;

pub fn inspector_body() -> impl IntoElement {
    view()
        .w_full()
        .flex_col()
        .gap_2()
        .child(
            text(tr("panels.inspector_title"))
                .text_size(px(13.0))
                .line_height(LineHeight::Normal)
                .font_weight(FontWeight::SEMIBOLD),
        )
        .child(
            text(tr("panels.inspector_desc"))
                .text_size(px(12.5))
                .line_height(LineHeight::Normal)
                .text_color(move || theme().muted_foreground),
        )
}
