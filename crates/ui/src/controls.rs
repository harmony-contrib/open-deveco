//! 复用的 NSH 样式化基础控件库（集中消费 `nsh_base::theme()` 语义 Token 与 Lucide 图标）。

#![allow(dead_code)]

mod bitmap;
pub(crate) mod merge;
pub(crate) mod rows;
pub(crate) use bitmap::bitmap_stream;
mod preferences;
pub(crate) use preferences::{language_choices, log_choices};

use nsh_base::{
    ButtonElement, button, context_menu, input, menu, menu_item, menu_separator, submenu, tab,
    theme,
};
pub(crate) mod viewport;
use nsh_core::LineHeight;
use nsh_core::element::{ImageSrc, Input, IntoChild, IntoProp};
use nsh_core::prelude::*;

use crate::icons::{APP_ICON_SVG, Lucide};

/// 欢迎页与工作区共用的应用图标，窄窗口下保持正方形。
pub(crate) fn app_icon(size_px: f32) -> impl IntoElement {
    svg(ImageSrc::svg_markup(APP_ICON_SVG))
        .w(px(size_px))
        .h(px(size_px))
        .flex_shrink_0()
}

/// SVG 使用 currentColor，图标和颜色均可随界面状态变化。
pub fn lucide_icon(
    icon: impl IntoReactive<Lucide>,
    size_px: f32,
    tint: impl Fn() -> Hsla + Copy + 'static,
) -> impl IntoElement {
    let icon = icon.into_reactive();
    let loading = icon.clone().map(|glyph| glyph == Lucide::LoaderCircle);
    svg(icon.map(Lucide::source))
        .style_when(loading, |s| s.animate_spin())
        .w(px(size_px))
        .h(px(size_px))
        .flex_shrink_0()
        .text_color(tint)
}

pub(crate) fn spinner_icon(
    size: f32,
    tint: impl Fn() -> Hsla + Copy + 'static,
) -> impl IntoElement {
    lucide_icon(Lucide::LoaderCircle, size, tint)
}

pub(crate) fn semantic_icon(spec: crate::icons::IconSpec, size: f32) -> impl IntoElement {
    lucide_icon(spec.glyph, size, move || color(spec.tone.color()))
}

pub(crate) fn tool_title(
    icon: impl IntoReactive<Lucide>,
    label: impl IntoReactive<SharedString>,
) -> View {
    view()
        .min_w(px(0.))
        .flex_row()
        .items_center()
        .gap_1p5()
        .child(lucide_icon(icon, 15., || color(theme().muted_foreground)))
        .child(
            text(label)
                .min_w(px(0.))
                .truncate()
                .text_size(px(13.))
                .font_weight(FontWeight::SEMIBOLD)
                .line_height(LineHeight::Normal)
                .text_color(|| theme().foreground),
        )
}

/// 主次动作共用尺寸和焦点样式。实心主色只用于强调主要操作。
fn action_button(
    icon: Option<Reactive<Lucide>>,
    label: impl IntoReactive<SharedString>,
    primary: bool,
    on_press: impl Fn() + 'static,
) -> ButtonElement {
    let foreground = move || {
        if primary {
            theme().primary_foreground
        } else {
            theme().secondary_foreground
        }
    };
    let mut action = button()
        .on_press(on_press)
        .h(px(28.0))
        .px_3()
        .flex_shrink_0()
        .flex_row()
        .items_center()
        .justify_center()
        .gap_1p5()
        .rounded(px(4.0))
        .cursor_pointer()
        .active(|s| s.opacity(0.8))
        .disabled_style(|s| s.opacity(0.4))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring));
    action = if primary {
        action.bg(move || theme().primary).hover(|s| s.opacity(0.9))
    } else {
        action
            .bg(move || theme().secondary)
            .border_1()
            .border_color(move || theme().input)
            .hover(|s| s.bg(move || theme().accent))
    };
    if let Some(icon) = icon {
        action = action.child(lucide_icon(icon, 13.5, move || color(foreground())));
    }
    action.child(
        text(label)
            .text_size(px(12.5))
            .line_height(LineHeight::Normal)
            .font_weight(FontWeight::MEDIUM)
            .text_color(foreground),
    )
}

pub fn primary_button(
    label: impl IntoReactive<SharedString>,
    on_press: impl Fn() + 'static,
) -> ButtonElement {
    action_button(None, label, true, on_press)
}

pub fn primary_icon_button(
    icon: impl IntoReactive<Lucide>,
    label: impl IntoReactive<SharedString>,
    on_press: impl Fn() + 'static,
) -> ButtonElement {
    action_button(Some(icon.into_reactive()), label, true, on_press)
}

pub fn secondary_button(
    label: impl IntoReactive<SharedString>,
    on_press: impl Fn() + 'static,
) -> ButtonElement {
    action_button(None, label, false, on_press)
}

pub fn secondary_icon_button(
    icon: impl IntoReactive<Lucide>,
    label: impl IntoReactive<SharedString>,
    on_press: impl Fn() + 'static,
) -> ButtonElement {
    action_button(Some(icon.into_reactive()), label, false, on_press)
}

/// 带前缀图标或清除按钮时，输入框由外层容器绘制边框。
pub(crate) fn inline_input() -> Input {
    let field = element_ref();
    viewport::reveal_field(field);
    input()
        .element_ref(&field)
        // Native text inputs consume editing keys before the workspace sees them.
        .on_key_press(|_: &str| crate::workbench::cancel_shift_tap())
        .min_w(px(0.0))
        .placeholder_color(|| color(theme().muted_foreground))
        .caret_color(|| color(theme().ring))
        .text_size(px(12.5))
        .text_color(move || theme().foreground)
}

pub(crate) fn field_frame() -> View {
    view()
        .min_w(px(0.0))
        .h(px(30.0))
        .px_2()
        .flex_row()
        .items_center()
        .gap_1p5()
        .rounded(move || theme().radius)
        .bg(move || theme().background)
        .border_1()
        .border_color(move || theme().input)
        .hover(|s| s.border_color(move || theme().ring.opacity(0.65)))
        .focus_within(|s| s.border_color(move || theme().ring))
}

pub(crate) fn select_trigger() -> View {
    field_frame()
        .accessible(true)
        .focusable(true)
        .cursor_pointer()
        .hover(|s| {
            s.bg(move || theme().accent)
                .border_color(move || theme().ring.opacity(0.65))
        })
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
}

pub(crate) fn text_field() -> Input {
    inline_input()
        .h(px(30.0))
        .px_2()
        .rounded(move || theme().radius)
        .bg(move || theme().background)
        .border_1()
        .border_color(move || theme().input)
        .focus(|s| s.border_color(move || theme().ring))
}

/// 工具条、导航与列表共享选中态，鼠标经过时保留选中反馈。
pub(crate) fn item_background(selected: bool, hovered: bool) -> AdaptiveColor {
    if selected {
        theme().sidebar_primary
    } else if hovered {
        theme().accent
    } else {
        AdaptiveColor::TRANSPARENT
    }
}

pub(crate) fn item_color(selected: bool) -> AdaptiveColor {
    if selected {
        theme().sidebar_primary_foreground
    } else {
        theme().muted_foreground
    }
}

fn command_id(key: &'static str) -> &'static str {
    match key {
        "toolbar.build" => "menu.build_target",
        "toolbar.sync" => "menu.sync_project",
        "vcs.git" => "vcs.open",
        _ => key,
    }
}

pub(crate) fn command_shortcut_label(key: &'static str) -> SharedString {
    crate::workbench::shortcut(command_id(key))
        .map(|keys| key_label(&keys).into())
        .unwrap_or_default()
}

/// Resolve the live keymap by action ID, even when two labels translate alike.
pub(crate) fn action_hint(key: &'static str) -> impl Fn() -> SharedString + Copy {
    move || {
        let label = nsh_core::t!(key);
        match crate::workbench::shortcut(command_id(key)) {
            Some(keys) => format!("{label}  {}", key_label(&keys)).into(),
            None => label.into(),
        }
    }
}

fn tooltip_bubble(content: impl IntoElement, max_width: f32) -> nsh_base::TooltipElement {
    nsh_base::tooltip().child(
        view()
            .max_w(px(max_width))
            .px_2()
            .py_1()
            .rounded(px(5.0))
            .bg(|| theme().color("tooltip").unwrap_or_else(|| theme().popover))
            .border_1()
            .border_color(|| {
                theme()
                    .color("tooltip-border")
                    .unwrap_or_else(|| theme().border)
            })
            .shadow_md()
            .child(content),
    )
}

pub(crate) fn hint_tooltip_with_max_width(
    label: impl IntoReactive<SharedString>,
    max_width: f32,
) -> nsh_base::TooltipElement {
    tooltip_bubble(
        text(label)
            .text_size(px(12.0))
            .line_height(LineHeight::Normal)
            .text_color(|| {
                theme()
                    .color("tooltip-foreground")
                    .unwrap_or_else(|| theme().popover_foreground)
            }),
        max_width,
    )
}

pub(crate) fn hint_tooltip(label: impl IntoReactive<SharedString>) -> nsh_base::TooltipElement {
    hint_tooltip_with_max_width(label, 380.0)
}

pub(crate) fn hint_tooltip_with_shortcut(key: &'static str) -> nsh_base::TooltipElement {
    hint_tooltip_dynamic_key(move || key)
}

pub(crate) fn hint_tooltip_dynamic_key(
    key: impl Fn() -> &'static str + Copy + 'static,
) -> nsh_base::TooltipElement {
    let shortcut_label = move || command_shortcut_label(key());
    let content = view()
        .flex_row()
        .items_center()
        .gap_2()
        .child(
            text(move || SharedString::from(nsh_core::t!(key())))
                .text_size(px(12.0))
                .line_height(LineHeight::Normal)
                .text_color(|| {
                    theme()
                        .color("tooltip-foreground")
                        .unwrap_or_else(|| theme().popover_foreground)
                }),
        )
        .child(when(
            move || !shortcut_label().is_empty(),
            move || {
                text(shortcut_label)
                    .text_size(px(11.5))
                    .line_height(LineHeight::Normal)
                    .text_color(|| {
                        theme()
                            .color("tooltip-muted")
                            .unwrap_or_else(|| theme().muted_foreground)
                    })
            },
        ));
    tooltip_bubble(content, 380.0)
}

pub(crate) fn command_button(
    icon: Lucide,
    key: &'static str,
    active: impl Fn() -> bool + Copy + 'static,
    run: impl Fn() + 'static,
) -> ButtonElement {
    icon_button(icon, crate::i18n::tr(key), active, run).tooltip(hint_tooltip_with_shortcut(key))
}

/// 紧凑图标按钮（工具栏面板开关、折叠按钮、关闭按钮）。
pub fn icon_button<M>(
    icon: Lucide,
    label: impl IntoProp<Option<SharedString>, M>,
    active: impl Fn() -> bool + Copy + 'static,
    on_press: impl Fn() + 'static,
) -> ButtonElement {
    tool_button(icon, label, active, on_press, 26.0, 14.5)
}

pub fn stripe_button(
    focused: Signal<bool>,
    icon: Lucide,
    key: impl Fn() -> &'static str + Copy + 'static,
    active: impl Fn() -> bool + Copy + 'static,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    let highlighted = move || active() && focused.get();
    button()
        .accessibility_label(move || crate::i18n::tr(key())())
        .tooltip(hint_tooltip_dynamic_key(key))
        .selected(active)
        .on_press(on_press)
        .cursor_pointer()
        .w(px(30.))
        .h(px(38.))
        .min_h(px(27.))
        .items_center()
        .justify_center()
        .child(
            view()
                .w(px(30.))
                .h(px(30.))
                .rounded(px(6.))
                .items_center()
                .justify_center()
                .bg(move || {
                    if highlighted() {
                        theme().primary
                    } else if active() {
                        theme().sidebar_primary
                    } else {
                        AdaptiveColor::TRANSPARENT
                    }
                })
                .hover(|s| {
                    s.bg(move || {
                        if highlighted() {
                            theme().primary.opacity(0.92)
                        } else if active() {
                            theme().sidebar_primary
                        } else {
                            theme().accent
                        }
                    })
                })
                .child(lucide_icon(icon, 19., move || {
                    color(if highlighted() {
                        theme().primary_foreground
                    } else if active() {
                        theme().sidebar_primary_foreground
                    } else {
                        theme().muted_foreground
                    })
                })),
        )
        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
}

fn tool_button<M>(
    icon: Lucide,
    label: impl IntoProp<Option<SharedString>, M>,
    active: impl Fn() -> bool + Copy + 'static,
    on_press: impl Fn() + 'static,
    size: f32,
    icon_size: f32,
) -> ButtonElement {
    let label: Prop<Option<SharedString>> = label.into_prop().into();
    button()
        .accessibility_label(label)
        .tooltip(hint_tooltip(move || label.get().unwrap_or_default()))
        .selected(active)
        .on_press(on_press)
        .cursor_pointer()
        .w(px(size))
        .h(px(size))
        .items_center()
        .justify_center()
        .rounded(move || theme().radius)
        .bg(move || item_background(active(), false))
        .hover(|s| s.bg(move || item_background(active(), true)))
        .active(|s| s.opacity(0.8))
        .disabled_style(|s| s.opacity(0.4))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(lucide_icon(icon, icon_size, move || {
            color(item_color(active()))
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
        .cursor_pointer()
        .bg(move || item_background(selected(), false))
        .hover(|s| s.bg(move || item_background(selected(), true)))
        .active(|s| s.opacity(0.82))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(
            text(label)
                .text_size(px(12.5))
                .line_height(LineHeight::Normal)
                .text_color(move || item_color(selected())),
        )
}

/// 顶部运行配置下拉框。
pub fn config_menu(
    icon: Lucide,
    label: impl Fn() -> SharedString + Copy + 'static,
    max_width: impl Fn() -> Points + Copy + 'static,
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
                .border_color(|| theme().border)
                .shadow_md()
        })
        .trigger(
            view()
                .accessible(true)
                .focusable(true)
                .cursor_pointer()
                .h(px(28.0))
                .max_w(max_width)
                .overflow_hidden()
                .tooltip(hint_tooltip(label))
                .px_2()
                .flex_row()
                .items_center()
                .gap_1p5()
                .rounded(move || theme().radius)
                .hover(|s| s.bg(move || theme().accent))
                .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                .child(lucide_icon(icon, 15.0, move || {
                    color(theme().muted_foreground)
                }))
                .child(
                    text(label)
                        .min_w(px(0.))
                        // Reserve both icons (15 + 12), two gaps (6 each)
                        // and the trigger padding (8 on each side).
                        .max_w(move || max_width() - px(55.))
                        .flex_shrink(1.)
                        .truncate()
                        .text_size(px(13.5))
                        .line_height(LineHeight::Normal)
                        .text_color(move || theme().foreground),
                )
                .child(lucide_icon(Lucide::ChevronDown, 12.0, move || {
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

pub(crate) fn popup_menu() -> nsh_base::MenuElement {
    menu().offset(px(3.)).popup_style(|s| {
        s.p_1()
            .min_w(px(196.))
            .rounded(|| theme().radius)
            .bg(|| theme().popover)
            .border_1()
            .border_color(|| theme().border)
            .shadow_md()
    })
}

/// Toolbar, explorer and terminal menus share keyboard and hover affordances.
pub(crate) fn icon_menu(icon: Lucide, key: &'static str, size: f32) -> nsh_base::MenuElement {
    let label = crate::i18n::tr(key);
    popup_menu().trigger(
        view()
            .w(px(size))
            .h(px(size))
            .accessible(true)
            .label(label)
            .cursor_pointer()
            .items_center()
            .justify_center()
            .rounded(|| theme().radius)
            .hover(|s| s.bg(|| theme().accent))
            .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
            .tooltip(hint_tooltip_with_shortcut(key))
            .child(lucide_icon(icon, size * 0.6, || {
                color(theme().sidebar_foreground)
            })),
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
                .accessible(true)
                .focusable(true)
                .cursor_pointer()
                .h(px(24.0))
                .px_2()
                .items_center()
                .justify_center()
                .rounded(px(4.0))
                .hover(|s| s.bg(move || theme().accent))
                .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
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
        .cursor_pointer()
        .hover(|s| s.bg(move || theme().accent))
        .disabled_style(|s| s.opacity(0.45))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(
            text(label)
                .text_size(px(12.5))
                .line_height(LineHeight::Normal)
                .text_color(move || theme().popover_foreground),
        )
}

fn menu_action_row<E: IntoElement>(
    leading: E,
    label: impl IntoReactive<SharedString>,
    shortcut: impl IntoReactive<SharedString>,
    on_select: impl Fn() + 'static,
) -> nsh_base::MenuItemElement {
    let shortcut = shortcut.into_reactive();
    let has_shortcut = shortcut.clone().map(|s| !s.is_empty());
    menu_item()
        .on_select(on_select)
        .h(px(26.0))
        .px_2()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_4()
        .rounded(px(4.0))
        .cursor_pointer()
        .hover(|s| s.bg(move || theme().accent))
        .disabled_style(|s| s.opacity(0.45))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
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
                        .child(leading),
                )
                .child(
                    text(label)
                        .text_size(px(12.5))
                        .line_height(LineHeight::Normal)
                        .text_color(move || theme().popover_foreground),
                ),
        )
        .child(when(has_shortcut, move || {
            text(shortcut.clone())
                .text_size(px(11.5))
                .line_height(LineHeight::Normal)
                .text_color(move || theme().muted_foreground)
        }))
}

pub(crate) fn icon_menu_action(
    icon: Option<Lucide>,
    label: impl IntoReactive<SharedString>,
    shortcut: Option<SharedString>,
    on_select: impl Fn() + 'static,
) -> nsh_base::MenuItemElement {
    let leading = view().when_some(icon, |v, icon| {
        v.child(lucide_icon(icon, 13.0, move || {
            color(theme().muted_foreground)
        }))
    });
    menu_action_row(leading, label, shortcut.unwrap_or_default(), on_select)
}

pub(crate) fn icon_menu_check_action(
    checked: impl Fn() -> bool + 'static,
    label: impl IntoReactive<SharedString>,
    on_select: impl Fn() + 'static,
) -> nsh_base::MenuItemElement {
    let leading = when(checked, || {
        lucide_icon(Lucide::Check, 13.0, move || color(theme().ring))
    });
    menu_action_row(leading, label, "", on_select)
}

pub(crate) fn command_menu_action(
    icon: Option<Lucide>,
    key: &'static str,
    on_select: impl Fn() + 'static,
) -> nsh_base::MenuItemElement {
    let leading = view().when_some(icon, |v, icon| {
        v.child(lucide_icon(icon, 13.0, move || {
            color(theme().muted_foreground)
        }))
    });
    menu_action_row(
        leading,
        crate::i18n::tr(key),
        move || command_shortcut_label(key),
        on_select,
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
    icon: Option<Lucide>,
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
        .cursor_pointer()
        .hover(|s| s.bg(move || theme().accent))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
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
                        .when_some(icon, |v, icon| {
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
    icon: Option<Lucide>,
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
                .cursor_pointer()
                .hover(|s| s.bg(move || theme().accent))
                .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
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
                                .when_some(icon, |v, icon| {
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
                .child(lucide_icon(Lucide::ChevronRight, 12.0, move || {
                    color(theme().muted_foreground)
                })),
        )
        .children(items)
}

#[derive(Clone)]
pub(crate) enum FloatingMenuItem {
    Action {
        icon: Option<Lucide>,
        label: SharedString,
        shortcut: Option<SharedString>,
        disabled: bool,
        on_select: std::rc::Rc<dyn Fn()>,
    },
    Divider,
    Submenu {
        icon: Option<Lucide>,
        label: SharedString,
        items: Vec<FloatingMenuItem>,
    },
}

impl FloatingMenuItem {
    pub(crate) fn action(
        icon: Option<Lucide>,
        label: impl Into<SharedString>,
        shortcut: Option<SharedString>,
        disabled: bool,
        on_select: impl Fn() + 'static,
    ) -> Self {
        Self::Action {
            icon,
            label: label.into(),
            shortcut,
            disabled,
            on_select: std::rc::Rc::new(on_select),
        }
    }

    pub(crate) fn divider() -> Self {
        Self::Divider
    }

    pub(crate) fn submenu(
        icon: Option<Lucide>,
        label: impl Into<SharedString>,
        items: Vec<Self>,
    ) -> Self {
        Self::Submenu {
            icon,
            label: label.into(),
            items,
        }
    }

    fn into_element(self) -> AnyElement {
        match self {
            Self::Divider => menu_divider().into_element(),
            Self::Action {
                icon,
                label,
                shortcut,
                disabled,
                on_select,
            } => icon_menu_action(icon, label, shortcut, move || on_select())
                .disabled(disabled)
                .into_element(),
            Self::Submenu { icon, label, items } => {
                context_submenu(icon, label, items.into_iter().map(Self::into_element))
                    .into_element()
            }
        }
    }
}

#[derive(Clone)]
struct FloatingMenu {
    generation: u64,
    at: Point<Points>,
    items: Vec<FloatingMenuItem>,
}

impl PartialEq for FloatingMenu {
    fn eq(&self, other: &Self) -> bool {
        self.generation == other.generation
    }
}

#[derive(Clone, Default)]
struct FloatingMenuState {
    next_generation: u64,
    current: Option<FloatingMenu>,
}

pub(crate) fn show_floating_context_menu(at: Point<Points>, items: Vec<FloatingMenuItem>) {
    if items.is_empty() {
        return;
    }
    crate::projects::local::<FloatingMenuState>().update(|s| {
        s.next_generation = s.next_generation.wrapping_add(1);
        s.current = Some(FloatingMenu {
            generation: s.next_generation,
            at,
            items,
        });
    });
}

pub(crate) fn floating_context_menu_layer() -> impl IntoElement {
    let host = crate::projects::local::<FloatingMenuState>();
    view()
        .absolute()
        .inset_0()
        .pointer_events(PointerEvents::None)
        .child(each(
            move || host.with(|s| s.current.clone().into_iter().collect::<Vec<_>>()),
            |m| m.generation,
            move |item, _| {
                let menu_data = item.get_untracked();
                let generation = menu_data.generation;
                let mut m = popup_menu()
                    .default_open(true)
                    .offset(px(2.0))
                    .on_close(move || {
                        host.update(|s| {
                            if s.current
                                .as_ref()
                                .is_some_and(|cur| cur.generation == generation)
                            {
                                s.current = None;
                            }
                        });
                    })
                    .trigger(view().w(px(1.0)).h(px(1.0)));
                for entry in menu_data.items {
                    m = m.child(entry.into_element());
                }
                view()
                    .absolute()
                    .left(menu_data.at.x)
                    .top(menu_data.at.y)
                    .child(m)
            },
        ))
}

/// 只读徽章以语义色显示文字，并用同色浅底区别于可点击操作。
pub fn badge_pill(
    label: impl IntoReactive<SharedString>,
    tint: impl Fn() -> AdaptiveColor + Copy + 'static,
) -> impl IntoElement {
    view()
        .h(px(20.0))
        .px_2()
        .flex_row()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(move || tint().opacity(0.12))
        .child(
            text(label)
                .text_size(px(11.0))
                .line_height(LineHeight::Normal)
                .font_weight(FontWeight::MEDIUM)
                .text_color(tint),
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
) -> ButtonElement {
    let active = computed(active);
    button()
        .selected(move || active.get())
        .on_press(on_press)
        .h(px(24.0))
        .px_2p5()
        .items_center()
        .justify_center()
        .rounded(move || theme().radius)
        .cursor_pointer()
        .bg(move || {
            if active.get() {
                theme().sidebar_primary
            } else {
                theme().muted
            }
        })
        .border_1()
        .border_color(move || {
            if active.get() {
                theme().ring
            } else {
                theme().border
            }
        })
        .hover(|s| s.bg(move || item_background(active.get(), true)))
        .active(|s| s.opacity(0.84))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(
            text(label)
                .text_size(px(12.0))
                .line_height(LineHeight::Normal)
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || item_color(active.get())),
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
    modal_layer(120).child(content)
}

pub(crate) fn modal_layer(z_index: i32) -> View {
    view()
        .absolute()
        .inset_0()
        .z_index(z_index)
        .p_4()
        .items_center()
        .justify_center()
        .bg(|| color(crate::theme::role("overlay")).opacity(0.24))
}

/// 统一圆角、边框与阴影的模态弹窗容器外框（默认纵向布局，支持链式追加内容或覆盖内边距）。
pub fn modal_shell(width_px: f32) -> View {
    view()
        .w(px(width_px))
        .max_w(relative(1.0))
        .max_h(relative(1.0))
        .p_4()
        .flex_col()
        .gap_3()
        .rounded(px(7.0))
        .bg(move || theme().popover)
        .border_1()
        .border_color(move || theme().input)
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
    icon: Lucide,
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
                .child(lucide_icon(icon, 17.0, move || {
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

pub(crate) fn option_checkbox(
    key: &'static str,
    checked: impl Fn() -> bool + Copy + 'static,
    set: impl Fn(bool) + 'static,
) -> impl IntoElement {
    labeled_checkbox(crate::i18n::tr(key), checked, set)
}

pub(crate) fn labeled_checkbox(
    label: impl Fn() -> SharedString + Clone + 'static,
    checked: impl Fn() -> bool + Clone + 'static,
    set: impl Fn(bool) + 'static,
) -> impl IntoElement {
    state_checkbox(
        label,
        move || {
            if checked() {
                nsh_core::Checked::True
            } else {
                nsh_core::Checked::False
            }
        },
        || false,
        set,
    )
}

pub(crate) fn state_checkbox(
    label: impl Fn() -> SharedString + Clone + 'static,
    checked: impl Fn() -> nsh_core::Checked + 'static,
    disabled: impl Fn() -> bool + 'static,
    set: impl Fn(bool) + 'static,
) -> impl IntoElement {
    use nsh_core::Checked;
    let status = computed(checked);
    nsh_base::checkbox()
        .checked(move || status.get() == Checked::True)
        .indeterminate(move || status.get() == Checked::Mixed)
        .disabled(disabled)
        .accessibility_label(label.clone())
        .on_change(move |value: &bool| set(*value))
        .flex_row()
        .items_center()
        .gap_2()
        .rounded(px(4.0))
        .cursor_pointer()
        .hover(|s| s.bg(move || theme().accent.opacity(0.65)))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .indicator_style(|s| {
            s.size(px(16.))
                .rounded(px(3.))
                .border_1()
                .items_center()
                .justify_center()
        })
        .indicator_class(concat!(
            "border-input checked:bg-primary checked:border-primary ",
            "indeterminate:bg-primary indeterminate:border-primary"
        ))
        .indicator(when(
            move || status.get() != Checked::False,
            move || {
                lucide_icon(
                    move || {
                        if status.get() == Checked::Mixed {
                            Lucide::Minus
                        } else {
                            Lucide::Check
                        }
                    },
                    13.,
                    || color(theme().primary_foreground),
                )
            },
        ))
        .child(
            text(label)
                .text_size(px(13.))
                .text_color(|| theme().foreground),
        )
}

/// Keep input offsets in the same UTF-16 units as NSH.
pub(crate) fn selected_input(initial: String, end: u32) -> (ElementRef, Input) {
    let field = element_ref();
    crate::controls::viewport::reveal_field(field);
    let first = signal(true);
    field.on_focus_in(move || {
        if first.get_untracked() {
            first.set(false);
            field.set_selection(0, end);
            field.reveal(Default::default());
        }
    });
    (
        field,
        text_field()
            .element_ref(&field)
            .auto_focus(true)
            .default_value(initial),
    )
}

/// GPUI sends system alerts to the application root. Desktop workspaces
/// live in a child window, so present the NSH alert on that window's row.
pub(crate) fn confirm_delete(
    anchor: ElementRef,
    message: String,
    yes: fn(),
    no: fn(),
) -> impl IntoElement {
    use crate::i18n::tr;
    let options = nsh_base::alert_dialog()
        .title(tr("modals.delete_title")())
        .description(message)
        .cancel("cancel", tr("modals.cancel")())
        .destructive("delete", tr("modals.delete")())
        .close_on_escape(true)
        .close_on_backdrop_press(true);
    let cancel = element_ref();
    let confirm = element_ref();
    popup_tabs(vec![cancel, confirm]);
    nsh_core::element::after_render(move || cancel.focus());
    let mut buttons = view().flex_row().justify_end().gap_2();
    for action in options.actions {
        buttons = if action.role == nsh_base::AlertDialogRole::Destructive {
            buttons.child(
                primary_button(action.label, yes)
                    .element_ref(&confirm)
                    .test_id("tree-delete")
                    .bg(|| theme().destructive),
            )
        } else {
            buttons.child(secondary_button(action.label, no).element_ref(&cancel))
        };
    }
    overlay()
        .anchor(&anchor)
        .placement(Placement::Bottom)
        .margin(px(8.))
        .offset(px(4.))
        .on_press_outside(move |_: &Point<Points>| {
            if options.close_on_backdrop_press == Some(true) {
                no()
            }
        })
        .on_cancel(move || {
            if options.close_on_escape == Some(true) {
                no()
            }
        })
        .child(
            view()
                .w(px(308.))
                .flex_col()
                .p_3()
                .gap_2()
                .rounded_md()
                .shadow_md()
                .bg(|| theme().popover)
                .border_1()
                .border_color(|| theme().border)
                .child(
                    text(options.title.unwrap_or_default())
                        .text_size(px(14.))
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(text(options.description.unwrap_or_default()).text_size(px(13.)))
                .child(buttons),
        )
}

pub(crate) fn compact_select<T: Copy + PartialEq + 'static, const N: usize>(
    id: &'static str,
    key: &'static str,
    width: f32,
    entries: [(T, &'static str); N],
    current: fn() -> T,
    select: fn(T),
) -> impl IntoElement {
    use crate::i18n::tr;
    let field = element_ref();
    let active = move || {
        entries
            .iter()
            .position(|(v, _)| *v == current())
            .unwrap_or_default()
    };
    nsh_base::select()
        .test_id(id)
        .w(px(width))
        .cover(false)
        .accessibility_label(tr(key))
        .on_open(move || nsh_core::element::after_render(move || field.focus()))
        .items(move || {
            entries
                .iter()
                .enumerate()
                .map(|(i, (_, label))| nsh_base::SelectItem::new(i.to_string(), tr(label)()))
                .collect::<Vec<_>>()
        })
        .value(move || Some(SharedString::from(active().to_string())))
        .trigger(
            select_trigger()
                .h(px(25.))
                .element_ref(&field)
                .child(
                    text(move || tr(entries[active()].1)())
                        .truncate()
                        .flex_1()
                        .text_size(px(12.)),
                )
                .child(lucide_icon(Lucide::ChevronDown, 12., || {
                    color(theme().muted_foreground)
                })),
        )
        .popup_style(|s| {
            s.p_1()
                .min_w(px(196.))
                .bg(|| theme().popover)
                .rounded_md()
                .border_1()
                .border_color(|| theme().border)
                .shadow_md()
        })
        .item_class("focus:bg-accent hover:bg-accent")
        .render_item(|e: &nsh_base::SelectEntry| {
            text(e.title.clone()).text_size(px(13.)).px_2().py_1()
        })
        .on_change(move |v: &Option<SharedString>| {
            if let Some(i) = v.as_ref().and_then(|s| s.parse::<usize>().ok())
                && let Some((value, _)) = entries.get(i)
            {
                select(*value)
            }
        })
}

pub(crate) fn popup(placement: Placement) -> nsh_base::PopoverElement {
    nsh_base::popover()
        .placement(placement)
        .margin(px(6.))
        .offset(px(4.))
        .popup_style(|s| {
            s.rounded_md()
                .shadow_md()
                .bg(|| theme().popover)
                .border_1()
                .border_color(|| theme().border)
        })
}

pub(crate) fn popup_key(key: &str, handler: impl Fn() + 'static) {
    nsh_core::element::on_key_with(
        key,
        nsh_core::element::KeyOptions {
            when: nsh_core::keymap::When::Always,
            repeat: matches!(key, "up" | "down"),
            ..Default::default()
        },
        move |_| handler(),
    );
}

pub(crate) fn popup_selection(len: impl Fn() -> usize + Copy + 'static) -> Signal<usize> {
    let index = signal(0usize);
    for (key, forward) in [("up", false), ("down", true)] {
        popup_key(key, move || {
            let n = len().max(1);
            index.update(|i| *i = (*i + if forward { 1 } else { n - 1 }) % n);
        });
    }
    index
}

pub(crate) fn popup_tabs(fields: Vec<ElementRef>) {
    let index = signal(0usize);
    for (key, forward) in [("tab", true), ("shift+tab", false)] {
        let fields = fields.clone();
        popup_key(key, move || {
            let n = fields.len();
            index.update(|i| *i = (*i + if forward { 1 } else { n - 1 }) % n);
            fields[index.get_untracked()].focus();
        });
    }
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
                    .child(badge_pill("Beta", move || theme().ring))
                    .child(
                        scope_chip(
                            "devDependencies",
                            move || scope_active.get(),
                            move || {
                                scope_active.update(|v| *v = !*v);
                                pct.set(90.0);
                            },
                        )
                        .test_id("scope"),
                    )
                    .child(text(move || {
                        if scope_active.get() {
                            "Scope: On"
                        } else {
                            "Scope: Off"
                        }
                    }))
                    .child(
                        primary_button("Open Modal", move || show_modal.set(true))
                            .test_id("primary"),
                    ),
            )
            .child(progress_bar(move || pct.get(), move || theme().primary))
            .child(empty_state_card(
                Lucide::PackageSearch,
                "No packages found",
                "Try searching another OHPM keyword.",
            ))
            .child(
                select_trigger()
                    .test_id("select-trigger")
                    .child(text("Choice").flex_1())
                    .child(lucide_icon(Lucide::ChevronDown, 13.0, || {
                        color(theme().muted_foreground)
                    })),
            )
            .child(when(
                move || show_modal.get(),
                || modal_backdrop(modal_shell(420.0).child(text("Modal Inside Shell"))),
            ))
    }

    #[test]
    fn selected_chip_stays_distinct_from_hover_and_primary_action() -> Result<(), String> {
        use nsh_core::platform::{ColorScheme, Os};

        for scheme in [ColorScheme::Light, ColorScheme::Dark] {
            let mut config = EngineConfig::new(nsh_testing::windowed_root::<ControlsShowcase>());
            config.environment.os = Os::MacOs;
            config.environment.color_scheme = scheme;
            let mut app = Headless::start(config).expect("start controls showcase");
            let chip = "id:scope";
            app.wait_for(chip)?;
            let background = |app: &Headless, label: &str| {
                app.screen()
                    .view_style(label)
                    .unwrap()
                    .unwrap()
                    .background_color
            };
            let idle = background(&app, chip);
            app.hover(chip)?;
            let hovered = background(&app, chip);
            app.press(chip)?;
            app.wait_for("Scope: On")?;
            let selected = background(&app, chip);
            assert_ne!(idle, hovered);
            assert_ne!(selected, hovered);
            assert_ne!(selected, background(&app, "id:primary"));
            app.hover("Open Modal")?;
            assert_eq!(selected, background(&app, chip));
        }
        Ok(())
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

    #[test]
    fn select_trigger_shows_hover_feedback_in_light_and_dark() -> Result<(), String> {
        use nsh_core::platform::{ColorScheme, Os};

        for scheme in [ColorScheme::Light, ColorScheme::Dark] {
            let mut config = EngineConfig::new(nsh_testing::windowed_root::<ControlsShowcase>());
            config.environment.os = Os::MacOs;
            config.environment.color_scheme = scheme;
            let mut app = Headless::start(config).expect("start select trigger showcase");
            let trigger = "id:select-trigger";
            app.wait_for(trigger)?;
            let bg = |app: &Headless| {
                app.screen()
                    .view_style(trigger)
                    .unwrap()
                    .unwrap()
                    .background_color
            };
            let idle = bg(&app);
            app.hover(trigger)?;
            assert_ne!(idle, bg(&app));
        }
        Ok(())
    }

    #[test]
    fn tooltip_and_hover_tokens_maintain_contrast_and_distinct_hover_delta() {
        let tokens = nsh_base::theme_overrides(crate::theme::DEVECO_THEME_JSON).unwrap();
        let tooltip = tokens.color("tooltip").unwrap();
        let fg = tokens.color("tooltip-foreground").unwrap();
        let muted = tokens.color("tooltip-muted").unwrap();
        let border = tokens.color("tooltip-border").unwrap();
        assert!(fg.light.contrast_ratio(tooltip.light) >= 4.5);
        assert!(fg.dark.contrast_ratio(tooltip.dark) >= 4.5);
        assert!(muted.light.contrast_ratio(tooltip.light) >= 4.5);
        assert!(muted.dark.contrast_ratio(tooltip.dark) >= 4.5);
        assert_ne!(tooltip.light, border.light);

        let sidebar = tokens.color("sidebar").unwrap();
        let accent = tokens.color("accent").unwrap();
        let selected = tokens.color("sidebar-primary").unwrap();
        assert_ne!(sidebar.light, accent.light);
        assert_ne!(selected.light, accent.light);
        assert_ne!(sidebar.dark, accent.dark);
    }
}
