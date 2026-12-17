//! 复用的 NSH 样式化基础控件库（集中消费 `nsh_base::theme()` 语义 Token 与 Lucide 图标）。

#![allow(dead_code)]

use nsh_base::{button, context_menu, menu, menu_item, menu_separator, submenu, tab, theme};
use nsh_core::LineHeight;
use nsh_core::element::IntoProp;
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
                .text_size(px(12.5))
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
        .h(px(28.0))
        .px_2p5()
        .flex_row()
        .items_center()
        .justify_center()
        .gap_1p5()
        .rounded(move || theme().radius)
        .bg(move || theme().primary)
        .hover(|s| s.opacity(0.9))
        .active(|s| s.opacity(0.8))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(lucide_icon(glyph, 13.5, move || {
            color(theme().primary_foreground)
        }))
        .child(
            text(label)
                .text_size(px(12.5))
                .line_height(LineHeight::Normal)
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || theme().primary_foreground),
        )
}

/// 次级动作按钮。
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
                .text_size(px(12.5))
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
        .h(px(28.0))
        .px_2p5()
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
        .child(lucide_icon(glyph, 13.5, move || {
            color(theme().secondary_foreground)
        }))
        .child(
            text(label)
                .text_size(px(12.5))
                .line_height(LineHeight::Normal)
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || theme().secondary_foreground),
        )
}

/// 紧凑图标按钮（工具栏面板开关、折叠按钮、关闭按钮）。
pub fn icon_button<M>(
    glyph: &'static str,
    label: impl IntoProp<Option<SharedString>, M>,
    active: impl Fn() -> bool + Copy + 'static,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .accessibility_label(label)
        .selected(active)
        .on_press(on_press)
        .w(px(26.0))
        .h(px(26.0))
        .items_center()
        .justify_center()
        .rounded(move || theme().radius)
        .bg(move || {
            if active() {
                theme().accent
            } else {
                theme().card
            }
        })
        .hover(|s| s.bg(move || theme().accent))
        .active(|s| s.opacity(0.8))
        .child(lucide_icon(glyph, 14.5, move || {
            if active() {
                color(theme().accent_foreground)
            } else {
                color(theme().muted_foreground)
            }
        }))
}

/// 侧边竖向工具窗口按钮条项（Left/Right Tool Window Stripe）。
pub fn stripe_button<M>(
    glyph: &'static str,
    label: impl IntoProp<Option<SharedString>, M>,
    active: impl Fn() -> bool + Copy + 'static,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .accessibility_label(label)
        .selected(active)
        .on_press(on_press)
        .w(px(30.0))
        .h(px(30.0))
        .items_center()
        .justify_center()
        .rounded(move || theme().radius)
        .bg(move || {
            if active() {
                theme().primary
            } else {
                theme().sidebar
            }
        })
        .hover(|s| {
            s.bg(move || {
                if active() {
                    theme().primary
                } else {
                    theme().sidebar_accent
                }
            })
        })
        .active(|s| s.opacity(0.82))
        .child(lucide_icon(glyph, 16.0, move || {
            if active() {
                color(theme().primary_foreground)
            } else {
                color(theme().muted_foreground)
            }
        }))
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

/// 可点击配置胶囊（如 Target / Device）。
pub fn config_chip(
    glyph: &'static str,
    label: impl IntoReactive<SharedString>,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .on_press(on_press)
        .h(px(28.0))
        .px_2p5()
        .flex_row()
        .items_center()
        .gap_1p5()
        .rounded(move || theme().radius)
        .bg(move || theme().muted)
        .border_1()
        .border_color(move || theme().border)
        .hover(|s| s.bg(move || theme().accent))
        .active(|s| s.opacity(0.82))
        .child(lucide_icon(glyph, 13.0, move || {
            color(theme().muted_foreground)
        }))
        .child(
            text(label)
                .text_size(px(12.5))
                .line_height(LineHeight::Normal)
                .text_color(move || theme().foreground),
        )
}

/// 顶部运行配置下拉框（带图标与下拉箭头，外观与配置芯片一致）。
pub fn config_menu(
    glyph: &'static str,
    label: impl IntoReactive<SharedString>,
    items: Vec<AnyElement>,
) -> impl IntoElement {
    let mut m = menu()
        .offset(px(4.0))
        .popup_style(|s| {
            s.p_1()
                .min_w(px(220.0))
                .rounded(move || theme().radius)
                .bg(move || theme().popover)
                .border_1()
                .border_color(move || theme().border)
                .shadow_md()
        })
        .trigger(
            view()
                .h(px(28.0))
                .px_2p5()
                .flex_row()
                .items_center()
                .gap_1p5()
                .rounded(move || theme().radius)
                .bg(move || theme().muted)
                .border_1()
                .border_color(move || theme().border)
                .hover(|s| s.bg(move || theme().accent))
                .child(lucide_icon(glyph, 13.0, move || {
                    color(theme().muted_foreground)
                }))
                .child(
                    text(label)
                        .text_size(px(12.5))
                        .line_height(LineHeight::Normal)
                        .text_color(move || theme().foreground),
                )
                .child(lucide_icon(icons::CHEVRON_DOWN, 12.0, move || {
                    color(theme().muted_foreground)
                })),
        );
    for item in items {
        m = m.child(item);
    }
    m
}

/// 只读状态胶囊。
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

/// 顶部下拉菜单封装。
pub fn top_menu(
    label: impl IntoReactive<SharedString>,
    items: Vec<AnyElement>,
) -> impl IntoElement {
    let mut m = menu()
        .offset(px(4.0))
        .popup_style(|s| {
            s.p_1()
                .min_w(px(176.0))
                .rounded(move || theme().radius)
                .bg(move || theme().popover)
                .border_1()
                .border_color(move || theme().border)
                .shadow_md()
        })
        .trigger(
            view()
                .h(px(24.0))
                .px_2()
                .items_center()
                .justify_center()
                .rounded(px(4.0))
                .hover(|s| s.bg(move || theme().accent))
                .child(
                    text(label)
                        .text_size(px(12.5))
                        .line_height(LineHeight::Normal)
                        .text_color(move || theme().foreground),
                ),
        );
    for item in items {
        m = m.child(item);
    }
    m
}

/// 顶部下拉菜单项。
pub fn menu_action(
    label: impl IntoReactive<SharedString>,
    on_select: impl Fn() + 'static,
) -> nsh_base::MenuItemElement {
    menu_item()
        .on_select(on_select)
        .px_2p5()
        .py_1p5()
        .rounded(px(4.0))
        .hover(|s| s.bg(move || theme().accent))
        .child(
            text(label)
                .text_size(px(12.5))
                .line_height(LineHeight::Normal)
                .text_color(move || theme().popover_foreground),
        )
}

/// 底部工具窗口条切换按钮（DevEco 4.1 Classic 带图标+文字样式）。
pub fn bottom_stripe_button(
    glyph: &'static str,
    label: impl IntoReactive<SharedString>,
    selected: impl Fn() -> bool + Copy + 'static,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .selected(selected)
        .on_press(on_press)
        .h(px(22.0))
        .px_2()
        .flex_row()
        .items_center()
        .gap_1p5()
        .rounded(px(3.0))
        .bg(move || {
            if selected() {
                theme().accent
            } else {
                theme().sidebar
            }
        })
        .hover(|s| s.bg(move || theme().accent))
        .active(|s| s.opacity(0.85))
        .child(lucide_icon(glyph, 12.0, move || {
            if selected() {
                color(theme().foreground)
            } else {
                color(theme().muted_foreground)
            }
        }))
        .child(
            text(label)
                .text_size(px(11.5))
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

/// 下拉菜单分隔线。
pub fn menu_divider() -> impl IntoElement {
    menu_separator()
        .h(px(1.0))
        .my_1()
        .bg(move || theme().border)
}

/// 为任意视图附加统一样式的右键上下文菜单。
pub fn with_context_menu(
    trigger: impl IntoElement,
    items: impl IntoIterator<Item = AnyElement>,
) -> impl IntoElement {
    context_menu()
        .offset(px(2.0))
        .popup_style(|s| {
            s.p_1()
                .min_w(px(218.0))
                .rounded(move || theme().radius)
                .bg(move || theme().popover)
                .border_1()
                .border_color(move || theme().border)
                .shadow_md()
        })
        .trigger(trigger)
        .children(items)
}

/// 右键菜单动作项（支持左侧图标槽位、快捷键提示与禁用态）。
pub fn context_menu_action(
    glyph: Option<&'static str>,
    label: impl IntoReactive<SharedString>,
    shortcut: Option<&'static str>,
    disabled: impl Fn() -> bool + Copy + 'static,
    on_select: impl Fn() + 'static,
) -> impl IntoElement {
    menu_item()
        .disabled(disabled)
        .on_select(on_select)
        .h(px(26.0))
        .px_2()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_4()
        .rounded(px(4.0))
        .hover(|s| s.bg(move || theme().accent))
        .style_when(disabled, |s| s.opacity(0.45))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    view()
                        .w(px(15.0))
                        .h(px(15.0))
                        .items_center()
                        .justify_center()
                        .when_some(glyph, |v, icon| {
                            v.child(lucide_icon(icon, 13.0, move || {
                                color(theme().muted_foreground)
                            }))
                        }),
                )
                .child(
                    text(label)
                        .text_size(px(12.5))
                        .line_height(LineHeight::Normal)
                        .text_color(move || theme().popover_foreground),
                ),
        )
        .when_some(shortcut, |v, key_hint| {
            v.child(
                text(key_hint)
                    .text_size(px(11.5))
                    .line_height(LineHeight::Normal)
                    .text_color(move || theme().muted_foreground),
            )
        })
}

/// 右键菜单子菜单入口（带右向箭头 `>`）。
pub fn context_submenu(
    glyph: Option<&'static str>,
    label: impl IntoReactive<SharedString>,
    items: impl IntoIterator<Item = AnyElement>,
) -> impl IntoElement {
    submenu()
        .offset(px(2.0))
        .trigger(
            view()
                .h(px(26.0))
                .px_2()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_4()
                .rounded(px(4.0))
                .hover(|s| s.bg(move || theme().accent))
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(
                            view()
                                .w(px(15.0))
                                .h(px(15.0))
                                .items_center()
                                .justify_center()
                                .when_some(glyph, |v, icon| {
                                    v.child(lucide_icon(icon, 13.0, move || {
                                        color(theme().muted_foreground)
                                    }))
                                }),
                        )
                        .child(
                            text(label)
                                .text_size(px(12.5))
                                .line_height(LineHeight::Normal)
                                .text_color(move || theme().popover_foreground),
                        ),
                )
                .child(lucide_icon(icons::CHEVRON_RIGHT, 12.0, move || {
                    color(theme().muted_foreground)
                })),
        )
        .children(items)
}
