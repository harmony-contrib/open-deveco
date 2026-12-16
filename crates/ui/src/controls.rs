//! 复用的 NSH 样式化基础控件库（集中消费 `nsh_base::theme()` 语义 Token 与 Lucide 图标）。

#![allow(dead_code)]

use std::rc::Rc;

use nsh_base::{button, context_menu, menu, menu_item, menu_separator, submenu, tab, theme};
use nsh_core::LineHeight;
use nsh_core::element::{IntoChild, IntoProp};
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

/// 紧凑高亮徽章胶囊（自定义背景色，消费主题前景色 Token）。
pub fn badge_pill(
    label: impl IntoReactive<SharedString>,
    accent_bg: impl IntoReactive<AdaptiveColor>,
) -> impl IntoElement {
    view()
        .h(px(20.0))
        .px_2()
        .flex_row()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(accent_bg)
        .child(
            text(label)
                .text_size(px(11.0))
                .line_height(LineHeight::Normal)
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || theme().primary_foreground),
        )
}

/// 版本号 / 标签只读徽章（如 `1.2.0`、`API 12`）。
pub fn version_badge(label: impl IntoReactive<SharedString>) -> impl IntoElement {
    view()
        .h(px(20.0))
        .px_1p5()
        .flex_row()
        .items_center()
        .justify_center()
        .rounded(move || theme().radius)
        .bg(move || theme().muted)
        .border_1()
        .border_color(move || theme().border)
        .child(
            text(label)
                .text_size(px(11.0))
                .line_height(LineHeight::Normal)
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || theme().secondary_foreground),
        )
}

/// 可切换选项胶囊（用于作用域过滤、OHPM 依赖分组或采样类型切换）。
pub fn scope_chip(
    label: impl IntoReactive<SharedString>,
    active: impl Fn() -> bool + 'static,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    let active = Rc::new(active);
    let active_sel = active.clone();
    let active_bg = active.clone();
    let active_border = active.clone();
    let active_hover = active.clone();
    let active_text = active;

    button()
        .selected(move || active_sel())
        .on_press(on_press)
        .h(px(24.0))
        .px_2p5()
        .flex_row()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(move || {
            if active_bg() {
                theme().primary
            } else {
                theme().muted
            }
        })
        .border_1()
        .border_color(move || {
            if active_border() {
                theme().primary
            } else {
                theme().border
            }
        })
        .hover(move |s| {
            s.bg(move || {
                if active_hover() {
                    theme().primary
                } else {
                    theme().accent
                }
            })
        })
        .active(|s| s.opacity(0.84))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(
            text(label)
                .text_size(px(11.5))
                .line_height(LineHeight::Normal)
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || {
                    if active_text() {
                        theme().primary_foreground
                    } else {
                        theme().muted_foreground
                    }
                }),
        )
}

/// 百分比进度条（`percent` 取值 `0.0..=100.0`，自动钳位；适用于 Profiler 耗时占比或 OHPM 进度）。
pub fn progress_bar(
    percent: impl Fn() -> f32 + 'static,
    bar_color: impl IntoReactive<AdaptiveColor>,
) -> impl IntoElement {
    let ratio = move || {
        let raw = percent();
        if raw.is_nan() {
            0.0
        } else {
            raw.clamp(0.0, 100.0) / 100.0
        }
    };

    view()
        .w_full()
        .min_w(px(0.0))
        .h(px(6.0))
        .rounded_full()
        .overflow_hidden()
        .bg(move || theme().muted)
        .border_1()
        .border_color(move || theme().border)
        .child(
            view()
                .h_full()
                .w(move || relative(ratio()))
                .rounded_full()
                .bg(bar_color),
        )
}

/// 统一模态弹窗全屏半透明遮罩层（居中承载 `modal_shell`，并预留小屏安全边距）。
pub fn modal_backdrop(content: impl IntoElement) -> View {
    view()
        .absolute()
        .inset_0()
        .z_index(120)
        .p_4()
        .items_center()
        .justify_center()
        .bg(|| hsla(0.0, 0.0, 0.0, 0.58))
        .child(content)
}

/// 统一圆角、边框与阴影的模态弹窗容器外框（默认纵向布局，支持链式追加内容或覆盖内边距）。
pub fn modal_shell(width_px: f32) -> View {
    view()
        .w(px(width_px))
        .max_w(relative(1.0))
        .max_h(relative(1.0))
        .p_5()
        .flex_col()
        .gap_3()
        .rounded(move || theme().radius)
        .bg(move || theme().popover)
        .border_1()
        .border_color(move || theme().border)
        .shadow_lg()
}

/// 统一分组标题栏（左侧标题 + 右侧可选控件槽位，兼容单个元素、`Option<E>` 与元素集合）。
pub fn section_header<M>(
    title: impl IntoReactive<SharedString>,
    right_slot: impl IntoChild<M>,
) -> impl IntoElement {
    view()
        .w_full()
        .min_w(px(0.0))
        .flex_row()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            text(title)
                .flex_1()
                .min_w(px(0.0))
                .truncate()
                .text_size(px(12.0))
                .line_height(LineHeight::Normal)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(move || theme().muted_foreground),
        )
        .child(right_slot)
}

/// 统一空状态占位卡片（Lucide 图标 + 标题 + 引导说明）。
pub fn empty_state_card(
    glyph: impl IntoReactive<SharedString>,
    title: impl IntoReactive<SharedString>,
    desc: impl IntoReactive<SharedString>,
) -> impl IntoElement {
    view()
        .w_full()
        .min_w(px(0.0))
        .px_4()
        .py_5()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_2()
        .rounded(move || theme().radius)
        .bg(move || theme().card)
        .border_1()
        .border_color(move || theme().border)
        .child(
            view()
                .w(px(36.0))
                .h(px(36.0))
                .rounded_full()
                .bg(move || theme().muted)
                .border_1()
                .border_color(move || theme().border)
                .items_center()
                .justify_center()
                .child(lucide_icon(glyph, 17.0, move || {
                    color(theme().muted_foreground)
                })),
        )
        .child(
            text(title)
                .w_full()
                .text_size(px(13.0))
                .line_height(LineHeight::Normal)
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || theme().foreground)
                .text_center(),
        )
        .child(
            text(desc)
                .w_full()
                .text_size(px(12.0))
                .line_height(LineHeight::Normal)
                .text_color(move || theme().muted_foreground)
                .text_center(),
        )
}

#[cfg(test)]
mod tests {
    use nsh_engine::{EngineConfig, Points, Root, Size};
    use nsh_testing::Headless;

    use super::*;

    #[component]
    fn ControlsShowcase() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        let scope_active = signal(false);
        let show_modal = signal(false);
        let pct = signal(45.0_f32);

        view()
            .relative()
            .w_full()
            .h_full()
            .flex_col()
            .gap_3()
            .p_4()
            .bg(move || theme().background)
            .child(section_header(
                "Dependencies",
                Some(version_badge("v1.2.3").into_element()),
            ))
            .child(section_header("No Slot", None::<AnyElement>))
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(badge_pill("Beta", move || theme().primary))
                    .child(scope_chip(
                        "devDependencies",
                        move || scope_active.get(),
                        move || {
                            scope_active.update(|v| *v = !*v);
                            pct.set(90.0);
                        },
                    ))
                    .child(text(move || {
                        if scope_active.get() {
                            "Scope: On"
                        } else {
                            "Scope: Off"
                        }
                    }))
                    .child(primary_button("Open Modal", move || show_modal.set(true))),
            )
            .child(progress_bar(move || pct.get(), move || theme().primary))
            .child(empty_state_card(
                icons::PACKAGE_SEARCH,
                "No packages found",
                "Try searching another OHPM keyword.",
            ))
            .child(when(
                move || show_modal.get(),
                || modal_backdrop(modal_shell(420.0).child(text("Modal Inside Shell"))),
            ))
    }

    #[test]
    fn reusable_controls_render_and_toggle_in_headless() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(Points(840.0), Points(600.0)),
            ..EngineConfig::new(Root::of::<ControlsShowcase>())
        })
        .expect("headless controls showcase should start");

        app.wait_for("Dependencies")?;
        app.wait_for("v1.2.3")?;
        app.wait_for("Beta")?;
        app.wait_for("devDependencies")?;
        app.wait_for("Scope: Off")?;
        app.wait_for("No packages found")?;

        app.press("devDependencies")?;
        app.wait_for("Scope: On")?;

        app.press("Open Modal")?;
        app.wait_for("Modal Inside Shell")?;
        Ok(())
    }
}
