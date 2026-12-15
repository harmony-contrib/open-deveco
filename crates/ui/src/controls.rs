//! 复用的 NSH 样式化基础控件库（集中消费 `nsh_base::theme()` 语义 Token 与 Lucide 图标）。

use nsh_base::{button, tab, theme};
use nsh_core::LineHeight;
use nsh_core::prelude::*;

use crate::icons;

/// 使用内嵌 Lucide 字体渲染单个矢量图标。
pub fn lucide_icon(
    glyph: impl IntoReactive<SharedString>,
    size_px: f32,
    tint: impl Fn() -> Hsla + Copy + 'static,
) -> impl IntoElement {
    text(glyph)
        .font_family(icons::LUCIDE_FAMILY)
        .font_weight(FontWeight::NORMAL)
        .text_size(px(size_px))
        .line_height(LineHeight::Points(px(size_px)))
        .text_color(tint)
}

/// 主动作按钮（如 Build HAP）。
#[allow(dead_code)]
pub fn primary_button(
    label: impl IntoReactive<SharedString>,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .on_press(on_press)
        .h(px(30.0))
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
                .text_size(px(13.0))
                .line_height(LineHeight::Normal)
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || theme().primary_foreground),
        )
}

/// 带 Lucide 图标的主动作按钮。
pub fn primary_icon_button(
    glyph: &'static str,
    label: impl IntoReactive<SharedString>,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .on_press(on_press)
        .h(px(30.0))
        .px_3()
        .flex_row()
        .items_center()
        .justify_center()
        .gap_1p5()
        .rounded(move || theme().radius)
        .bg(move || theme().primary)
        .hover(|s| s.opacity(0.9))
        .active(|s| s.opacity(0.8))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(lucide_icon(glyph, 14.0, move || {
            color(theme().primary_foreground)
        }))
        .child(
            text(label)
                .text_size(px(13.0))
                .line_height(LineHeight::Normal)
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || theme().primary_foreground),
        )
}

/// 次级动作按钮（如 新建项目 / 打开项目 / 克隆仓库 / Sync / Lint）。
pub fn secondary_button(
    label: impl IntoReactive<SharedString>,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .on_press(on_press)
        .h(px(30.0))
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
                .text_size(px(13.0))
                .line_height(LineHeight::Normal)
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || theme().secondary_foreground),
        )
}

/// 带 Lucide 图标的次级动作按钮。
pub fn secondary_icon_button(
    glyph: &'static str,
    label: impl IntoReactive<SharedString>,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .on_press(on_press)
        .h(px(30.0))
        .px_3()
        .flex_row()
        .items_center()
        .justify_center()
        .gap_1p5()
        .rounded(move || theme().radius)
        .bg(move || theme().secondary)
        .border_1()
        .border_color(move || theme().border)
        .hover(|s| s.bg(move || theme().accent))
        .active(|s| s.opacity(0.82))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(lucide_icon(glyph, 14.0, move || {
            color(theme().secondary_foreground)
        }))
        .child(
            text(label)
                .text_size(px(13.0))
                .line_height(LineHeight::Normal)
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
        .h(px(28.0))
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
                .text_size(px(12.5))
                .line_height(LineHeight::Normal)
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
        .h(px(28.0))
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
        .child(
            text(label)
                .text_size(px(12.5))
                .line_height(LineHeight::Normal)
                .text_color(move || {
                    if selected() {
                        theme().foreground
                    } else {
                        theme().muted_foreground
                    }
                }),
        )
}

/// 只读状态标签胶囊（Target / Device）。
pub fn status_pill(label: impl IntoReactive<SharedString>) -> impl IntoElement {
    view()
        .h(px(28.0))
        .px_2p5()
        .items_center()
        .justify_center()
        .rounded(move || theme().radius)
        .bg(move || theme().muted)
        .border_1()
        .border_color(move || theme().border)
        .child(
            text(label)
                .text_size(px(12.5))
                .line_height(LineHeight::Normal)
                .text_color(move || theme().muted_foreground),
        )
}

/// 面板标题栏。
pub fn panel_header(title: &'static str) -> impl IntoElement {
    view()
        .h(px(34.0))
        .px_3()
        .justify_center()
        .border_b_1()
        .border_color(move || theme().border)
        .child(
            text(title)
                .text_size(px(12.0))
                .line_height(LineHeight::Normal)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(move || theme().muted_foreground),
        )
}
