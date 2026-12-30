//! Non-blocking loading indicators: inline panel placeholders and a status-bar progress chip.
use nsh_base::theme;
use nsh_core::LineHeight;
use nsh_core::prelude::*;

use crate::controls::spinner_icon;
use crate::store::loading;

/// Lightweight placeholder rendered solely inside a panel (e.g. Project tree or
/// Editor area) while that specific widget is still loading, leaving the rest
/// of the IDE window completely interactive.
pub(crate) fn inline_placeholder(
    test_id: &'static str,
    detail: impl Fn() -> SharedString + 'static,
) -> impl IntoElement {
    view()
        .test_id(test_id)
        .absolute()
        .inset_0()
        .pointer_events(nsh_core::PointerEvents::None)
        .items_center()
        .justify_center()
        .px_4()
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(spinner_icon(14., || color(theme().muted_foreground)))
                .child(
                    text(detail)
                        .min_w(px(0.))
                        .text_size(px(12.))
                        .line_height(LineHeight::Normal)
                        .text_color(|| theme().muted_foreground)
                        .truncate(),
                ),
        )
}

/// Compact non-blocking background activity indicator shown in the status bar
/// (similar to IntelliJ IDEA's "Indexing..." bar).
pub(crate) fn status_indicator() -> impl IntoElement {
    view()
        .test_id("loading-status-indicator")
        .flex_shrink_0()
        .flex_row()
        .items_center()
        .gap_1p5()
        .px_1p5()
        .py_0p5()
        .child(spinner_icon(11.5, || color(theme().primary)))
        .child(
            text(|| {
                let s = loading::current();
                if s.detail.is_empty() {
                    s.title
                } else {
                    s.detail
                }
            })
            .max_w(px(220.))
            .truncate()
            .text_size(px(11.5))
            .line_height(LineHeight::Normal)
            .text_color(|| theme().muted_foreground),
        )
        .child(when(
            || loading::current().percent.is_some(),
            || {
                view()
                    .w(px(72.))
                    .h(px(3.))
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
                                relative((pct / 100.0).clamp(0.06, 1.0))
                            }),
                    )
            },
        ))
}
