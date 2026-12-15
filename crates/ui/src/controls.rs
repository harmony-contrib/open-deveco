//! 复用的 NSH 样式化基础控件库（集中消费 `nsh_base::theme()` 语义 Token）。

use nsh_base::{button, tab, theme};
use nsh_core::prelude::*;

/// 主动作按钮（如 Build HAP）。
pub fn primary_button(
    label: impl IntoReactive<SharedString>,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .on_press(on_press)
        .h(px(28.0))
        .px_3()
        .items_center()
        .justify_center()
        .rounded(move || theme().radius)
        .bg(move || theme().primary)
        .hover(|s| s.opacity(0.9))
        .active(|s| s.opacity(0.8))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(
            text(label)
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || theme().primary_foreground),
        )
}

/// 次级动作按钮（如 Sync / Lint / Debug / Preview）。
pub fn secondary_button(
    label: impl IntoReactive<SharedString>,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .on_press(on_press)
        .h(px(28.0))
        .px_3()
        .items_center()
        .justify_center()
        .rounded(move || theme().radius)
        .bg(move || theme().secondary)
        .border_1()
        .border_color(move || theme().border)
        .hover(|s| s.bg(move || theme().accent))
        .active(|s| s.opacity(0.82))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(
            text(label)
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || theme().secondary_foreground),
        )
}

/// 面板显隐切换开关芯片。
pub fn toggle_chip(
    label: impl IntoReactive<SharedString>,
    active: impl Fn() -> bool + Copy + 'static,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .selected(active)
        .on_press(on_press)
        .h(px(26.0))
        .px_2p5()
        .items_center()
        .justify_center()
        .rounded(move || theme().radius)
        .border_1()
        .border_color(move || theme().border)
        .bg(move || {
            if active() {
                theme().accent
            } else {
                theme().card
            }
        })
        .hover(|s| s.bg(move || theme().accent))
        .active(|s| s.opacity(0.82))
        .child(
            text(label)
                .text_xs()
                .text_color(move || {
                    if active() {
                        theme().accent_foreground
                    } else {
                        theme().muted_foreground
                    }
                }),
        )
}

/// 标签页按钮。
pub fn tab_item(
    label: impl IntoReactive<SharedString>,
    selected: impl Fn() -> bool + Copy + 'static,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    tab()
        .selected(selected)
        .on_press(move |_: &()| on_press())
        .h(px(26.0))
        .px_2p5()
        .items_center()
        .justify_center()
        .rounded(move || theme().radius)
        .bg(move || {
            if selected() {
                theme().background
            } else {
                theme().muted
            }
        })
        .hover(|s| s.bg(move || theme().accent))
        .child(text(label).text_xs().text_color(move || {
            if selected() {
                theme().foreground
            } else {
                theme().muted_foreground
            }
        }))
}

/// 只读状态标签胶囊（Target / Device）。
pub fn status_pill(label: impl IntoReactive<SharedString>) -> impl IntoElement {
    view()
        .h(px(26.0))
        .px_2p5()
        .items_center()
        .justify_center()
        .rounded(move || theme().radius)
        .bg(move || theme().muted)
        .border_1()
        .border_color(move || theme().border)
        .child(
            text(label)
                .text_xs()
                .text_color(move || theme().muted_foreground),
        )
}

/// 面板标题栏。
pub fn panel_header(title: &'static str) -> impl IntoElement {
    view()
        .h(px(32.0))
        .px_3()
        .justify_center()
        .border_b_1()
        .border_color(move || theme().border)
        .child(
            text(title)
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(move || theme().muted_foreground),
        )
}
