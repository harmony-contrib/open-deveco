//! 右侧辅助栏：Profiler 性能采样占位面板（`PLACEHOLDER-07`）。

use nsh_base::theme;
use nsh_core::LineHeight;
use nsh_core::prelude::*;

use crate::controls::secondary_icon_button;
use crate::i18n::tr;
use crate::icons;
use crate::store;

pub fn profiler_body() -> impl IntoElement {
    view()
        .w_full()
        .flex_col()
        .gap_3()
        .child(
            text(tr("panels.profiler_title"))
                .text_size(px(13.0))
                .line_height(LineHeight::Normal)
                .font_weight(FontWeight::SEMIBOLD),
        )
        .child(
            text(tr("panels.profiler_desc"))
                .text_size(px(12.5))
                .line_height(LineHeight::Normal)
                .text_color(move || theme().muted_foreground),
        )
        .child(secondary_icon_button(
            icons::ACTIVITY,
            tr("panels.capture_cpu"),
            store::trigger_profiler,
        ))
}
