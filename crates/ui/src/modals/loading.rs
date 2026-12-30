//! Reusable centered loading dialog shown during long-running background tasks.
use nsh_base::theme;
use nsh_core::LineHeight;
use nsh_core::prelude::*;

use crate::controls::spinner_icon;
use crate::store::loading;

pub(crate) fn overlay() -> impl IntoElement {
    view()
        .test_id("loading-overlay")
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .bottom_0()
        .items_center()
        .justify_center()
        .bg(|| Hsla::black().opacity(0.32))
        .child(
            view()
                .w(px(340.))
                .max_w(relative(0.9))
                .px_5()
                .py_4()
                .rounded(px(8.))
                .bg(|| theme().popover)
                .border_1()
                .border_color(|| theme().border)
                .shadow_lg()
                .flex_col()
                .gap_3()
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_3()
                        .child(spinner_icon(18., || color(theme().primary)))
                        .child(
                            view()
                                .flex_1()
                                .min_w(px(0.))
                                .flex_col()
                                .gap_1()
                                .child(
                                    text(|| loading::current().title)
                                        .test_id("loading-overlay-title")
                                        .text_size(px(13.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .line_height(LineHeight::Normal)
                                        .text_color(|| theme().foreground)
                                        .truncate(),
                                )
                                .child(
                                    text(|| loading::current().detail)
                                        .test_id("loading-overlay-detail")
                                        .text_size(px(12.))
                                        .line_height(LineHeight::Normal)
                                        .text_color(|| theme().muted_foreground)
                                        .truncate(),
                                ),
                        ),
                )
                .child(when(
                    || loading::current().percent.is_some(),
                    || {
                        view()
                            .w_full()
                            .h(px(4.))
                            .rounded(px(2.))
                            .bg(|| theme().muted)
                            .overflow_hidden()
                            .child(
                                view()
                                    .h_full()
                                    .rounded(px(2.))
                                    .bg(|| theme().primary)
                                    .w(|| {
                                        let pct = loading::current().percent.unwrap_or(0) as f32;
                                        relative((pct / 100.0).clamp(0.04, 1.0))
                                    }),
                            )
                    },
                )),
        )
}
