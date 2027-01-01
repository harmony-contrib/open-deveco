//! 复用的 NSH 样式化基础控件库（集中消费 `nsh_base::theme()` 语义 Token 与 Lucide 图标）。

#![allow(dead_code)]

mod bitmap;
pub(crate) mod merge;
pub(crate) mod rows;
pub(crate) mod rule_docs;
pub(crate) use bitmap::bitmap_stream;
mod preferences;
pub(crate) use preferences::{language_choices, log_choices};

use nsh_base::{
    ButtonElement, context_menu, input, menu, menu_item, menu_separator, submenu, tab, theme,
};
pub(crate) mod code;
pub(crate) mod viewport;
use nsh_core::LineHeight;
use nsh_core::element::{ImageSrc, Input, IntoChild, IntoProp};
use nsh_core::prelude::*;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use crate::icons::{APP_ICON_SVG, Lucide};

#[derive(Clone, Default)]
struct OpenOverlays(usize);

fn set_overlay_counted(host: Signal<OpenOverlays>, counted: &Cell<bool>, open: bool) {
    if open == counted.get() {
        return;
    }
    counted.set(open);
    host.update(|state| {
        if open {
            state.0 = state.0.saturating_add(1);
        } else {
            state.0 = state.0.saturating_sub(1);
        }
    });
}

fn overlay_tracker() -> (Signal<OpenOverlays>, Rc<Cell<bool>>) {
    let host = crate::projects::local::<OpenOverlays>();
    let counted = Rc::new(Cell::new(false));
    let cleanup_counted = counted.clone();
    cleanup(move || set_overlay_counted(host, &cleanup_counted, false));
    (host, counted)
}

fn track_menu(element: nsh_base::MenuElement) -> nsh_base::MenuElement {
    track_menu_with(element, || {}, || {})
}

fn track_menu_with(
    element: nsh_base::MenuElement,
    opened: impl Fn() + 'static,
    closed: impl Fn() + 'static,
) -> nsh_base::MenuElement {
    let (host, counted) = overlay_tracker();
    let change_counted = counted.clone();
    let open_counted = counted.clone();
    let close_counted = counted;
    let opened = Rc::new(opened);
    let closed = Rc::new(closed);
    element
        .on_open_change(move |event: &nsh_base::MenuEvent| {
            if let nsh_base::MenuEvent::OpenChange(open, _) = event {
                set_overlay_counted(host, &change_counted, *open);
            }
        })
        .on_open(move || {
            set_overlay_counted(host, &open_counted, true);
            opened();
        })
        .on_close(move || {
            set_overlay_counted(host, &close_counted, false);
            closed();
        })
}

fn track_context_menu(element: nsh_base::ContextMenuElement) -> nsh_base::ContextMenuElement {
    let (host, counted) = overlay_tracker();
    let change_counted = counted.clone();
    let open_counted = counted.clone();
    let close_counted = counted;
    element
        .on_open_change(move |event: &nsh_base::ContextMenuEvents| {
            if let nsh_base::ContextMenuEvents::OpenChange(open, _) = event {
                set_overlay_counted(host, &change_counted, *open);
            }
        })
        .on_open(move || set_overlay_counted(host, &open_counted, true))
        .on_close(move || set_overlay_counted(host, &close_counted, false))
}

fn track_popover(element: nsh_base::PopoverElement) -> nsh_base::PopoverElement {
    let (host, counted) = overlay_tracker();
    let change_counted = counted.clone();
    let open_counted = counted.clone();
    let close_counted = counted;
    element
        .on_open_change(move |event: &nsh_base::PopoverEvent| {
            if let nsh_base::PopoverEvent::OpenChange(open, _) = event {
                set_overlay_counted(host, &change_counted, *open);
            }
        })
        .on_open(move || set_overlay_counted(host, &open_counted, true))
        .on_close(move || set_overlay_counted(host, &close_counted, false))
}

/// Whether any menu, context menu, or popover overlay is currently open in this workspace.
pub(crate) fn any_overlay_open() -> bool {
    crate::projects::local::<OpenOverlays>().with(|state| state.0 > 0)
        || floating_menu_state().with(|state| state.current.is_some())
}

/// Current interface text multiplier (1.0 at the default 14 pt text size).
/// Controls keep their desktop minimum at 1.0 and grow with larger text.
pub(crate) fn text_scale() -> f32 {
    font_scale().max(1.0)
}

/// Caps a popup at the current window's width so wrapped rows stay on screen.
fn popup_width_limit(min_width: f32) -> impl Fn() -> Points + Copy + 'static {
    move || px((nsh_core::element::window().width.0 - 16.0).max(min_width))
}

/// NSH buttons own keyboard activation but leave the visible focus style to the IDE.
pub(crate) fn button() -> ButtonElement {
    nsh_base::button().focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
}

/// Distinguish a disclosure from the adjacent row that opens the item itself.
pub(crate) fn disclosure_label(
    name: impl IntoReactive<SharedString>,
) -> impl Fn() -> SharedString + 'static {
    let name = name.into_reactive();
    move || format!("{} {}", crate::i18n::tr("source.expand")(), name.get()).into()
}

// Metadata can lowercase a directory name. Keep explicit project aliases.
pub(crate) fn project_label(name: SharedString, root: &std::path::Path) -> SharedString {
    if name.bytes().any(|c| c.is_ascii_uppercase()) {
        return name;
    }
    match root.file_name().and_then(|s| s.to_str()) {
        Some(dir) if dir.eq_ignore_ascii_case(&name) => dir.to_owned().into(),
        _ => name,
    }
}

fn project_initials(name: &str) -> String {
    let mut chars = name.chars().filter(|c| c.is_alphanumeric());
    let Some(first) = chars.next() else {
        return name.chars().take(1).collect();
    };
    let second = name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|part| !part.is_empty())
        .nth(1)
        .and_then(|part| part.chars().next())
        .or_else(|| chars.clone().find(|c| c.is_uppercase()))
        .or_else(|| chars.next().filter(|_| !first.is_ascii()));
    std::iter::once(first)
        .chain(second)
        .flat_map(char::to_uppercase)
        .take(2)
        .collect()
}

fn project_badge_slot(identity: &str) -> usize {
    // Stable FNV-1a hash with a final avalanche so paths sharing a prefix or
    // directory name still spread across the palette.
    let mut hash = 0xcbf29ce484222325u64;
    for byte in identity.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash ^= hash >> 33;
    hash = hash.wrapping_mul(0xff51afd7ed558ccd);
    hash ^= hash >> 33;
    hash as usize % crate::theme::PROJECT_BADGE_ROLES.len()
}

pub(crate) fn project_badge_role(identity: &str) -> &'static str {
    crate::theme::PROJECT_BADGE_ROLES[project_badge_slot(identity)]
}

fn badge_background(identity: &str) -> AdaptiveColor {
    theme()
        .color(project_badge_role(identity))
        .unwrap_or(theme().primary)
}

fn readable_badge_ink(background: AdaptiveColor) -> AdaptiveColor {
    AdaptiveColor::new(
        background.light.readable_text(),
        background.dark.readable_text(),
    )
}

pub(crate) fn project_badge(
    name: impl IntoReactive<SharedString>,
    identity: impl IntoReactive<SharedString>,
) -> View {
    let name = name.into_reactive();
    let identity = identity.into_reactive();
    let ink_identity = identity.clone();
    view()
        .test_id("project-badge")
        .size(px(20.))
        .rounded(px(4.))
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .bg(move || badge_background(&identity.get()))
        .child(
            text(move || project_initials(&name.get()))
                .text_size(px(10.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(move || readable_badge_ink(badge_background(&ink_identity.get()))),
        )
}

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

pub(crate) fn reactive_lucide_icon(
    icon: impl IntoReactive<Lucide>,
    size_px: impl Fn() -> f32 + Copy + 'static,
    tint: impl Fn() -> Hsla + Copy + 'static,
) -> impl IntoElement {
    let icon = icon.into_reactive();
    let loading = icon.clone().map(|glyph| glyph == Lucide::LoaderCircle);
    svg(icon.map(Lucide::source))
        .style_when(loading, |s| s.animate_spin())
        .w(move || px(size_px()))
        .h(move || px(size_px()))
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
    title_row(label, Some(icon.into_reactive()))
}

pub(crate) fn title_row(
    label: impl IntoReactive<SharedString>,
    icon: Option<Reactive<Lucide>>,
) -> View {
    view()
        .min_w(px(0.))
        .flex_row()
        .items_center()
        .gap_1p5()
        .child(icon.map(|icon| lucide_icon(icon, 15., || color(theme().muted_foreground))))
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

#[derive(Clone, Copy)]
enum ActionTone {
    Primary,
    Secondary,
    Destructive,
}

/// 主次动作与危险操作共用尺寸和焦点样式，各自使用配对的前景色和背景色。
fn action_button(
    icon: Option<Reactive<Lucide>>,
    label: impl IntoReactive<SharedString>,
    tone: ActionTone,
    on_press: impl Fn() + 'static,
) -> ButtonElement {
    let foreground = move || match tone {
        ActionTone::Primary => theme().primary_foreground,
        ActionTone::Secondary => theme().secondary_foreground,
        ActionTone::Destructive => crate::theme::role("destructive-foreground"),
    };
    let background = move || match tone {
        ActionTone::Primary => theme().primary,
        ActionTone::Secondary => theme().secondary,
        ActionTone::Destructive => theme().destructive,
    };
    let mut action = button()
        .on_press(on_press)
        .min_h(px(28.0))
        .py_1()
        .px_3()
        .flex_shrink_0()
        .flex_row()
        .items_center()
        .justify_center()
        .gap_1p5()
        .rounded(px(4.0))
        .cursor_pointer()
        .bg(background)
        .disabled_style(|s| s.opacity(0.4));
    action = match tone {
        ActionTone::Secondary => action
            .border_1()
            .border_color(|| crate::theme::role("button-border"))
            .hover(|s| s.bg(|| theme().accent))
            .active(|s| s.bg(|| theme().sidebar_primary)),
        _ => action
            .hover(move |s| {
                s.bg(move || crate::theme::action_fill(background(), foreground(), 0.08))
            })
            .active(move |s| {
                s.bg(move || crate::theme::action_fill(background(), foreground(), 0.16))
            }),
    };
    if let Some(icon) = icon {
        action = action.child(lucide_icon(icon, 13.5, move || color(foreground())));
    }
    action.child(
        text(label)
            .min_w(px(0.0))
            .flex_shrink(1.)
            .whitespace_normal()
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
    action_button(None, label, ActionTone::Primary, on_press)
}

pub fn primary_icon_button(
    icon: impl IntoReactive<Lucide>,
    label: impl IntoReactive<SharedString>,
    on_press: impl Fn() + 'static,
) -> ButtonElement {
    action_button(
        Some(icon.into_reactive()),
        label,
        ActionTone::Primary,
        on_press,
    )
}

pub fn secondary_button(
    label: impl IntoReactive<SharedString>,
    on_press: impl Fn() + 'static,
) -> ButtonElement {
    action_button(None, label, ActionTone::Secondary, on_press)
}

pub fn secondary_icon_button(
    icon: impl IntoReactive<Lucide>,
    label: impl IntoReactive<SharedString>,
    on_press: impl Fn() + 'static,
) -> ButtonElement {
    action_button(
        Some(icon.into_reactive()),
        label,
        ActionTone::Secondary,
        on_press,
    )
}

pub fn destructive_button(
    label: impl IntoReactive<SharedString>,
    on_press: impl Fn() + 'static,
) -> ButtonElement {
    action_button(None, label, ActionTone::Destructive, on_press)
}

/// 带前缀图标或清除按钮时，输入框由外层容器绘制边框。
pub(crate) fn inline_input() -> Input {
    inline_input_with_ref(element_ref())
}

// NSH keeps one ref per input. Track the same ref the caller uses for
// selection and shortcuts so cancelling a command can restore the caret.
pub(crate) fn inline_input_with_ref(field: ElementRef) -> Input {
    viewport::reveal_field(field);
    let input = input()
        .element_ref(&field)
        // Native text inputs consume editing keys before the workspace sees them.
        .on_key_press(|_: &str| crate::workbench::cancel_shift_tap())
        .min_w(px(0.0))
        .placeholder_color(|| color(theme().muted_foreground))
        .caret_color(|| color(theme().ring))
        .text_size(px(12.5))
        .text_color(move || theme().foreground);
    crate::modals::track_input_composition(input)
}

fn field_frame_shell() -> View {
    view()
        .min_w(px(0.0))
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

pub(crate) fn field_frame() -> View {
    field_frame_flex(30.0)
}

/// A field frame whose height follows its text at larger interface font sizes
/// while keeping `min_height` at the default size.
pub(crate) fn field_frame_flex(min_height: f32) -> View {
    field_frame_shell().min_h(px(min_height)).py_1()
}

fn select_trigger_frame(frame: View) -> View {
    frame
        .accessible(true)
        .focusable(true)
        .cursor_pointer()
        .hover(|s| {
            s.bg(move || theme().accent)
                .border_color(move || theme().ring.opacity(0.65))
        })
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
}

pub(crate) fn select_trigger() -> View {
    select_trigger_frame(field_frame())
}

/// A select trigger that grows with its label instead of clipping large
/// interface text.
pub(crate) fn select_trigger_flex(min_height: f32) -> View {
    select_trigger_frame(field_frame_flex(min_height))
}

pub(crate) fn text_field() -> Input {
    text_field_with_ref(element_ref())
}

pub(crate) fn text_field_with_ref(field: ElementRef) -> Input {
    inline_input_with_ref(field)
        .min_h(px(30.0))
        .py_1()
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

pub(crate) fn command_shortcut_label(key: &'static str) -> SharedString {
    crate::workbench::shortcut(key)
        .map(|keys| key_label(&keys).into())
        .unwrap_or_default()
}

/// Resolve the live keymap by action ID, even when two labels translate alike.
pub(crate) fn action_hint(key: &'static str) -> impl Fn() -> SharedString + Copy {
    move || {
        let label = nsh_core::t!(key);
        match crate::workbench::shortcut(key) {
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
    focused: impl Fn() -> bool + Copy + 'static,
    icon: Lucide,
    key: impl Fn() -> &'static str + Copy + 'static,
    active: impl Fn() -> bool + Copy + 'static,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    let highlighted = move || active() && focused();
    button()
        .accessibility_label(move || crate::i18n::tr(key())())
        .tooltip(hint_tooltip_dynamic_key(key))
        .selected(active)
        .on_press(on_press)
        .cursor_pointer()
        .w(move || px(crate::theme::display::stripe_button_width()))
        .h(move || px(crate::theme::display::stripe_button_height()))
        .min_h(move || px(crate::theme::display::stripe_button_min_height()))
        .items_center()
        .justify_center()
        .child(
            view()
                .w(move || px(crate::theme::display::stripe_inner_size()))
                .h(move || px(crate::theme::display::stripe_inner_size()))
                .rounded(move || px(crate::theme::display::stripe_inner_radius()))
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
                .child(reactive_lucide_icon(
                    icon,
                    crate::theme::display::stripe_icon_size,
                    move || {
                        color(if highlighted() {
                            theme().primary_foreground
                        } else if active() {
                            theme().sidebar_primary_foreground
                        } else {
                            theme().muted_foreground
                        })
                    },
                )),
        )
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
        .child(lucide_icon(icon, icon_size, move || {
            color(item_color(active()))
        }))
}

/// Shared visual and accessibility face of a tab.
fn tab_face(
    label: Reactive<SharedString>,
    selected: Rc<dyn Fn() -> bool>,
    focusable: impl Fn() -> bool + 'static,
) -> View {
    let label_text = label.clone();
    let background = {
        let selected = selected.clone();
        move || item_background((selected)(), false)
    };
    let hover_background = {
        let selected = selected.clone();
        move || item_background((selected)(), true)
    };
    let text_color = {
        let selected = selected.clone();
        move || item_color((selected)())
    };
    let accessibility_selected = selected;
    view()
        .role(AccessibilityRole::Tab)
        .accessible(true)
        .label(label)
        .accessibility_state(move || AccessibilityState {
            selected: (accessibility_selected)(),
            ..Default::default()
        })
        .focusable(focusable)
        .min_h(px(26.0))
        .py_1()
        .px_2p5()
        .items_center()
        .justify_center()
        .rounded(move || theme().radius)
        .cursor_pointer()
        .bg(background)
        .hover(move |s| s.bg(hover_background))
        .active(|s| s.opacity(0.82))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(
            text(label_text)
                .text_size(px(12.5))
                .line_height(LineHeight::Normal)
                .text_color(text_color),
        )
}

/// 单个标签页按钮。不在 [`TabList`] 中时，它是独立的键盘停靠点。
pub fn tab_item(
    label: impl IntoReactive<SharedString>,
    selected: impl Fn() -> bool + Copy + 'static,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    tab()
        .selected(selected)
        .on_press(move |_: &()| on_press())
        .min_h(px(26.0))
        .py_1()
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

/// The keyboard state of a [`TabList`]: the tab holding focus (when the
/// list is in the keyboard focus) and a selection this list requested but
/// whose `selected` prop has not caught up with yet.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct TabListState {
    pub(crate) focused: Option<usize>,
    pub(crate) pending: Option<usize>,
}

struct TabSpec {
    label: Reactive<SharedString>,
    selected: Rc<dyn Fn() -> bool>,
    select: Rc<dyn Fn()>,
}

struct TabEntry {
    node: ElementRef,
    selected: Rc<dyn Fn() -> bool>,
    select: Rc<dyn Fn()>,
}

/// Builder of a horizontal tab list that is one stop of the keyboard focus:
/// Left and Right move between its tabs, Home and End to its ends, and the
/// focus moves with the selection (WAI-ARIA's automatic activation). The
/// list owns the `Tablist` role; its tabs keep the single `Tab` role of
/// [`tab_item`]. Escape cancels a pending selection move and returns the
/// focus to the selected tab without consuming the key.
pub(crate) fn tab_list(
    read: impl Fn() -> TabListState + 'static,
    write: impl Fn(TabListState) + 'static,
) -> TabList {
    TabList {
        anchor: element_ref(),
        specs: Vec::new(),
        read: Rc::new(read),
        write: Rc::new(write),
    }
}

pub(crate) struct TabList {
    anchor: ElementRef,
    specs: Vec<TabSpec>,
    read: Rc<dyn Fn() -> TabListState>,
    write: Rc<dyn Fn(TabListState)>,
}

#[derive(Clone, Copy)]
enum TabStep {
    Previous,
    Next,
    First,
    Last,
}

impl TabList {
    pub(crate) fn tab(
        mut self,
        label: impl IntoReactive<SharedString>,
        selected: impl Fn() -> bool + 'static,
        on_press: impl Fn() + 'static,
    ) -> Self {
        self.specs.push(TabSpec {
            label: label.into_reactive(),
            selected: Rc::new(selected),
            select: Rc::new(on_press),
        });
        self
    }

    pub(crate) fn into_element(self) -> View {
        let Self {
            anchor,
            specs,
            read,
            write,
        } = self;
        let count = specs.len();
        let entries = Rc::new(RefCell::new(Vec::with_capacity(count)));
        let mut list = view()
            .element_ref(&anchor)
            .role(AccessibilityRole::Tablist)
            .accessibility_orientation(Some(nsh_core::geometry::Axis::Horizontal))
            .flex_row()
            .flex_wrap()
            .items_center();
        for (index, spec) in specs.into_iter().enumerate() {
            let node = element_ref();
            let focusable = {
                let read = read.clone();
                let selected = spec.selected.clone();
                move || match read().focused {
                    Some(focused) if focused < count => focused == index,
                    _ => (selected)(),
                }
            };
            let item = tab_face(spec.label, spec.selected.clone(), focusable)
                .element_ref(&node)
                .on_focus({
                    let read = read.clone();
                    let write = write.clone();
                    move || {
                        let state = read();
                        let pending = state.pending.filter(|&p| p == index);
                        if state.focused != Some(index) || state.pending != pending {
                            write(TabListState {
                                focused: Some(index),
                                pending,
                            });
                        }
                    }
                })
                .on_press({
                    let read = read.clone();
                    let write = write.clone();
                    let select = spec.select.clone();
                    move |_: &PressEvent| {
                        let state = read();
                        if state.focused != Some(index) || state.pending != Some(index) {
                            batch(|| {
                                write(TabListState {
                                    focused: Some(index),
                                    pending: Some(index),
                                });
                            });
                        }
                        node.focus();
                        select();
                    }
                });
            list = list.child(item);
            entries.borrow_mut().push(TabEntry {
                node,
                selected: spec.selected,
                select: spec.select,
            });
        }
        {
            let read = read.clone();
            let write = write.clone();
            anchor.on_focus_out(move || {
                let state = read();
                if state.focused.is_some() || state.pending.is_some() {
                    write(TabListState::default());
                }
            });
        }
        let focused = {
            let read = read.clone();
            computed(move || read().focused.is_some())
        };
        {
            let entries = entries.clone();
            let read = read.clone();
            let write = write.clone();
            effect(move || {
                if !focused.get() {
                    return;
                }
                for (key, step) in [
                    ("left", TabStep::Previous),
                    ("right", TabStep::Next),
                    ("home", TabStep::First),
                    ("end", TabStep::Last),
                ] {
                    let entries = entries.clone();
                    let read = read.clone();
                    let write = write.clone();
                    nsh_core::element::on_key_with(
                        key,
                        nsh_core::element::KeyOptions {
                            for_focus: true,
                            repeat: true,
                            ..Default::default()
                        },
                        move |_| move_tab(&entries, &read, &write, step),
                    );
                }
                let entries = entries.clone();
                let read = read.clone();
                let write = write.clone();
                nsh_core::element::on_key_with(
                    "escape",
                    nsh_core::element::KeyOptions {
                        for_focus: true,
                        ..Default::default()
                    },
                    move |_| cancel_tab(&entries, &read, &write),
                );
            });
        }
        {
            let entries = entries.clone();
            let read = read.clone();
            let write = write.clone();
            effect(move || {
                let state = read();
                let selected: Vec<bool> = entries
                    .borrow()
                    .iter()
                    .map(|entry| (entry.selected)())
                    .collect();
                let first_selected = selected.iter().position(|&selected| selected);
                match state.pending {
                    Some(target) if selected.get(target).copied().unwrap_or(false) => {
                        let next = TabListState {
                            focused: Some(target),
                            pending: None,
                        };
                        if next != state {
                            write(next);
                        }
                    }
                    Some(_) => {}
                    None => {
                        if let Some(focused) = state.focused
                            && focused < count
                            && selected.get(focused) == Some(&false)
                            && let Some(target) = first_selected
                            && target != focused
                        {
                            let node = entries.borrow()[target].node;
                            batch(|| {
                                write(TabListState {
                                    focused: Some(target),
                                    pending: None,
                                });
                            });
                            node.focus();
                        }
                    }
                }
            });
        }
        list
    }
}

fn move_tab(
    entries: &Rc<RefCell<Vec<TabEntry>>>,
    read: &Rc<dyn Fn() -> TabListState>,
    write: &Rc<dyn Fn(TabListState)>,
    step: TabStep,
) {
    let state = read();
    let (target, node, select) = {
        let entries = entries.borrow();
        let count = entries.len();
        if count == 0 {
            return;
        }
        let current = state
            .focused
            .filter(|&index| index < count)
            .or(state.pending.filter(|&index| index < count))
            .or_else(|| entries.iter().position(|entry| (entry.selected)()));
        let target = match step {
            TabStep::First => 0,
            TabStep::Last => count - 1,
            TabStep::Previous => match current {
                Some(index) => (index + count - 1) % count,
                None => count - 1,
            },
            TabStep::Next => match current {
                Some(index) => (index + 1) % count,
                None => 0,
            },
        };
        if current == Some(target) && state.focused == Some(target) {
            return;
        }
        let entry = &entries[target];
        (target, entry.node, entry.select.clone())
    };
    batch(|| {
        write(TabListState {
            focused: Some(target),
            pending: Some(target),
        });
    });
    node.focus();
    select();
}

fn cancel_tab(
    entries: &Rc<RefCell<Vec<TabEntry>>>,
    read: &Rc<dyn Fn() -> TabListState>,
    write: &Rc<dyn Fn(TabListState)>,
) {
    let state = read();
    let (target, node) = {
        let entries = entries.borrow();
        let count = entries.len();
        if count == 0 {
            return;
        }
        let target = entries
            .iter()
            .position(|entry| (entry.selected)())
            .filter(|&index| index < count);
        let Some(target) = target else {
            return;
        };
        (target, entries[target].node)
    };
    if state.pending.is_none() && state.focused == Some(target) {
        return;
    }
    let focused = state.focused.is_some();
    batch(|| {
        write(TabListState {
            focused: focused.then_some(target),
            pending: None,
        });
    });
    if focused {
        node.focus();
    }
}

/// One tab row in a [`grouped_tabs`] selector.
pub(crate) struct GroupedTab {
    pub key: SharedString,
    pub label: SharedString,
    pub selected: bool,
    pub pinned: bool,
    pub closable: bool,
    pub select: Rc<dyn Fn()>,
    pub close: Option<Rc<dyn Fn()>>,
}

/// Compact presentation of a tool window whose tabs are collapsed into one
/// combo selector. The tabs keep their selection, close buttons and keyboard
/// entry: Enter, Space or Down on the trigger opens the list, arrow keys move
/// through its items, and Escape closes it and returns focus to the trigger.
pub(crate) fn grouped_tabs(
    prefix: &'static str,
    active: impl IntoReactive<SharedString>,
    tabs: impl Fn() -> Vec<GroupedTab> + 'static,
) -> impl IntoElement {
    let active = active.into_reactive();
    let open = signal(false);
    let trigger = element_ref();
    let menu = popup_menu()
        .open(move || Some(open.get()))
        .on_open_change(move |event: &nsh_base::MenuEvent| {
            if let nsh_base::MenuEvent::OpenChange(value, reason) = event {
                open.set(*value);
                if !*value && *reason == nsh_base::OpenChangeReason::Cancel {
                    crate::projects::after_render(move || trigger.focus());
                }
            }
        })
        .trigger(
            view()
                .element_ref(&trigger)
                .test_id(&format!("{prefix}.tabs.group"))
                .role(AccessibilityRole::Combobox)
                .accessible(true)
                .label(active.clone())
                .accessibility_description(crate::i18n::tr("window.group_tabs"))
                .focusable(true)
                .cursor_pointer()
                .min_h(px(28.))
                .py_1()
                .px_2()
                .flex_row()
                .items_center()
                .gap_1()
                .rounded(px(4.))
                .border_1()
                .border_color(|| theme().border)
                .bg(|| theme().background)
                .hover(|s| s.bg(|| theme().accent))
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                .child(
                    text(active)
                        .min_w(px(0.))
                        .flex_shrink(1.)
                        .max_w(move || px(168. * text_scale()))
                        .truncate()
                        .text_size(px(12.5))
                        .line_height(LineHeight::Normal)
                        .text_color(|| theme().foreground),
                )
                .child(lucide_icon(Lucide::ChevronDown, 13., || {
                    color(theme().muted_foreground)
                })),
        );
    menu.child(dynamic(move || {
        tabs()
            .into_iter()
            .map(|tab| grouped_tab_row(prefix, tab, open, trigger))
            .collect::<Vec<_>>()
    }))
}

fn grouped_tab_row(
    prefix: &'static str,
    tab: GroupedTab,
    open: Signal<bool>,
    trigger: ElementRef,
) -> AnyElement {
    let GroupedTab {
        key,
        label,
        selected,
        pinned,
        closable,
        select,
        close,
    } = tab;
    let item_id = format!("{prefix}.tabs.group.item-{key}");
    let close_id = format!("{prefix}.tabs.group.close-{key}");
    let activate = move || {
        select();
        open.set(false);
        crate::projects::after_render(move || trigger.focus());
    };
    let row = menu_item()
        .test_id(&item_id)
        .close_on_select(true)
        .role(AccessibilityRole::MenuItemRadio)
        .accessibility_label(label.clone())
        .checked(selected)
        .indicator(when(selected, || {
            lucide_icon(Lucide::Check, 13., || color(theme().ring))
        }))
        .indicator_style(|s| s.size(px(13.)).mr(px(8.)).items_center().justify_center())
        .on_select(activate)
        .px_2()
        .py_1()
        .min_h(px(26.))
        .flex_row()
        .items_center()
        .rounded(px(4.))
        .cursor_pointer()
        .hover(|s| s.bg(|| theme().accent))
        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
        .style_when(selected, |s| s.bg(|| theme().accent))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .flex_1()
                .min_w(px(0.))
                .child(
                    text(label)
                        .flex_1()
                        .min_w(px(0.))
                        .whitespace_normal()
                        .text_size(px(12.5))
                        .line_height(LineHeight::Normal)
                        .text_color(|| theme().popover_foreground),
                )
                .when(pinned, |v| {
                    v.child(lucide_icon(Lucide::Pin, 12., || {
                        color(theme().muted_foreground)
                    }))
                }),
        );
    if closable && let Some(close) = close {
        let dismiss: Rc<dyn Fn()> = Rc::new(move || {
            close();
            open.set(false);
            crate::projects::after_render(move || trigger.focus());
        });
        let key_down = dismiss.clone();
        let row = row.child(
            icon_button(
                Lucide::X,
                crate::i18n::tr("run_tabs.close"),
                || false,
                move || dismiss(),
            )
            .test_id(&close_id)
            .w(px(18.))
            .h(px(18.)),
        );
        // Key events bubble from the focused menu item to this wrapper, so
        // Delete/Backspace closes the tab the keyboard focus is on.
        view()
            .on_key_down(move |event: &nsh_core::KeyEvent| {
                if matches!(event.key.as_ref(), "Delete" | "Backspace") {
                    key_down();
                }
            })
            .child(row)
            .into_element()
    } else {
        row.into_element()
    }
}

/// 顶部运行配置下拉框。
pub fn config_menu(
    icon: Lucide,
    label: impl Fn() -> SharedString + Copy + 'static,
    max_width: impl Fn() -> Points + Copy + 'static,
    items: Vec<AnyElement>,
) -> impl IntoElement {
    config_menu_with_test_id(icon, label, max_width, None, items)
}

/// A [`config_menu`] whose trigger also carries a stable test id.
pub(crate) fn config_menu_with_test_id(
    icon: Lucide,
    label: impl Fn() -> SharedString + Copy + 'static,
    max_width: impl Fn() -> Points + Copy + 'static,
    test_id: Option<&'static str>,
    items: Vec<AnyElement>,
) -> impl IntoElement {
    config_menu_impl(
        icon,
        label,
        label,
        max_width,
        ConfigMenuAccess {
            test_id: test_id.map(SharedString::from),
            field: None,
        },
        || false,
        items,
    )
}

/// A [`config_menu`] whose trigger carries a dynamically constructed test id.
pub(crate) fn config_menu_with_id(
    icon: Lucide,
    label: impl Fn() -> SharedString + Copy + 'static,
    max_width: impl Fn() -> Points + Copy + 'static,
    test_id: SharedString,
    items: Vec<AnyElement>,
) -> impl IntoElement {
    config_menu_impl(
        icon,
        label,
        label,
        max_width,
        ConfigMenuAccess {
            test_id: Some(test_id),
            field: None,
        },
        || false,
        items,
    )
}

/// A [`config_menu`] whose trigger carries a dynamic test id and element ref.
pub(crate) fn config_menu_with_id_and_ref(
    icon: Lucide,
    label: impl Fn() -> SharedString + Copy + 'static,
    max_width: impl Fn() -> Points + Copy + 'static,
    test_id: SharedString,
    field: ElementRef,
    items: Vec<AnyElement>,
) -> impl IntoElement {
    config_menu_impl(
        icon,
        label,
        label,
        max_width,
        ConfigMenuAccess {
            test_id: Some(test_id),
            field: Some(field),
        },
        || false,
        items,
    )
}

/// A [`config_menu`] whose visible label differs from its accessible name.
pub(crate) fn config_menu_labelled(
    icon: Lucide,
    label: impl Fn() -> SharedString + Copy + 'static,
    accessible_label: impl Fn() -> SharedString + Copy + 'static,
    max_width: impl Fn() -> Points + Copy + 'static,
    items: Vec<AnyElement>,
) -> impl IntoElement {
    config_menu_impl(
        icon,
        label,
        accessible_label,
        max_width,
        ConfigMenuAccess::default(),
        || false,
        items,
    )
}

/// A [`config_menu`] with an explicit test id and reactive disabled state.
pub(crate) fn config_menu_with_state(
    icon: Lucide,
    label: impl Fn() -> SharedString + Copy + 'static,
    max_width: impl Fn() -> Points + Copy + 'static,
    test_id: Option<&'static str>,
    disabled: impl Fn() -> bool + Copy + 'static,
    items: Vec<AnyElement>,
) -> impl IntoElement {
    config_menu_impl(
        icon,
        label,
        label,
        max_width,
        ConfigMenuAccess {
            test_id: test_id.map(SharedString::from),
            field: None,
        },
        disabled,
        items,
    )
}

#[derive(Default)]
struct ConfigMenuAccess {
    test_id: Option<SharedString>,
    field: Option<ElementRef>,
}

fn config_menu_impl(
    icon: Lucide,
    label: impl Fn() -> SharedString + Copy + 'static,
    accessible_label: impl Fn() -> SharedString + Copy + 'static,
    max_width: impl Fn() -> Points + Copy + 'static,
    access: ConfigMenuAccess,
    disabled: impl Fn() -> bool + Copy + 'static,
    items: Vec<AnyElement>,
) -> impl IntoElement {
    let mut trigger = view()
        .accessible(true)
        .label(accessible_label)
        .disabled(disabled)
        .disabled_style(|s| s.opacity(0.45))
        .focusable(true)
        .cursor_pointer()
        .min_h(px(28.0))
        .py_1()
        .max_w(max_width)
        .overflow_hidden()
        .tooltip(hint_tooltip(accessible_label))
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
        }));
    if let Some(id) = access.test_id {
        trigger = trigger.test_id(&id);
    }
    if let Some(field) = access.field {
        trigger = trigger.element_ref(&field);
    }
    let mut m = track_menu(menu())
        .offset(px(4.0))
        .popup_style(|s| {
            s.p_1()
                .min_w(px(220.0))
                .max_w(popup_width_limit(220.0))
                .rounded(move || theme().radius)
                .bg(move || theme().popover)
                .border_1()
                .border_color(|| theme().border)
                .shadow_md()
        })
        .trigger(trigger);
    for item in items {
        m = m.child(item);
    }
    m
}

/// 只读状态胶囊。
pub fn status_pill(label: impl IntoReactive<SharedString>) -> impl IntoElement {
    view()
        .min_h(px(28.0))
        .py_1()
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
    popup_menu_with(track_menu(menu()))
}

pub(crate) fn popup_menu_observing(
    opened: impl Fn() + 'static,
    closed: impl Fn() + 'static,
) -> nsh_base::MenuElement {
    popup_menu_with(track_menu_with(menu(), opened, closed))
}

fn popup_menu_with(element: nsh_base::MenuElement) -> nsh_base::MenuElement {
    element.offset(px(3.)).popup_style(|s| {
        s.p_1()
            .min_w(px(196.))
            .max_w(popup_width_limit(196.))
            .rounded(|| theme().radius)
            .bg(|| theme().popover)
            .border_1()
            .border_color(|| theme().border)
            .shadow_md()
    })
}

/// Toolbar, explorer and terminal menus share keyboard and hover affordances.
pub(crate) fn icon_menu(icon: Lucide, key: &'static str, size: f32) -> nsh_base::MenuElement {
    icon_menu_with_state(icon, key, size, || false)
}

pub(crate) fn icon_menu_with_state(
    icon: Lucide,
    key: &'static str,
    size: f32,
    disabled: impl Fn() -> bool + 'static,
) -> nsh_base::MenuElement {
    icon_menu_impl(icon, key, size, disabled, None)
}

pub(crate) fn icon_menu_with_test_id(
    icon: Lucide,
    key: &'static str,
    size: f32,
    test_id: &'static str,
) -> nsh_base::MenuElement {
    icon_menu_impl(icon, key, size, || false, Some(test_id))
}

fn icon_menu_impl(
    icon: Lucide,
    key: &'static str,
    size: f32,
    disabled: impl Fn() -> bool + 'static,
    test_id: Option<&'static str>,
) -> nsh_base::MenuElement {
    let label = crate::i18n::tr(key);
    let mut trigger = view()
        .w(px(size))
        .h(px(size))
        .flex_shrink_0()
        .disabled(disabled)
        .disabled_style(|s| s.opacity(0.45))
        .accessible(true)
        .label(label)
        .focusable(true)
        .cursor_pointer()
        .items_center()
        .justify_center()
        .rounded(|| theme().radius)
        .hover(|s| s.bg(|| theme().accent))
        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
        .tooltip(hint_tooltip_with_shortcut(key))
        .child(lucide_icon(icon, size * 0.6, || {
            color(theme().sidebar_foreground)
        }));
    if let Some(id) = test_id {
        trigger = trigger.test_id(id);
    }
    popup_menu().trigger(trigger)
}

/// 顶部下拉菜单封装。
pub fn top_menu(
    label: impl IntoReactive<SharedString>,
    items: Vec<AnyElement>,
) -> impl IntoElement {
    top_menu_with_state(label, items, false)
}

pub(crate) fn top_menu_with_state(
    label: impl IntoReactive<SharedString>,
    items: Vec<AnyElement>,
    disabled: bool,
) -> impl IntoElement {
    let label = label.into_reactive();
    let mut m = track_menu(menu())
        .offset(px(4.0))
        .popup_style(|s| {
            s.p_1()
                .min_w(px(176.0))
                .max_w(popup_width_limit(176.0))
                .rounded(move || theme().radius)
                .bg(move || theme().popover)
                .border_1()
                .border_color(move || theme().border)
                .shadow_md()
        })
        .trigger(
            view()
                .accessible(true)
                .label(label.clone())
                .disabled(disabled)
                .disabled_style(|s| s.opacity(0.45))
                .focusable(true)
                .cursor_pointer()
                .min_h(px(24.0))
                .py_1()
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
    menu_action_with_shortcut(label, "", on_select)
}

pub(crate) fn menu_action_with_shortcut(
    label: impl IntoReactive<SharedString>,
    shortcut: impl IntoReactive<SharedString>,
    on_select: impl Fn() + 'static,
) -> nsh_base::MenuItemElement {
    let shortcut = shortcut.into_reactive();
    let has_shortcut = shortcut.clone().map(|s| !s.is_empty());
    menu_item()
        .on_select(on_select)
        .px_2p5()
        .py_1p5()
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
            text(label)
                .min_w(px(0.0))
                .whitespace_normal()
                .text_size(px(12.5))
                .line_height(LineHeight::Normal)
                .text_color(move || theme().popover_foreground),
        )
        .child(when(has_shortcut, move || {
            text(shortcut.clone())
                .text_size(px(11.5))
                .line_height(LineHeight::Normal)
                .text_color(move || theme().muted_foreground)
        }))
}

pub(crate) fn menu_action_detail(
    label: impl IntoReactive<SharedString>,
    detail: impl IntoReactive<SharedString>,
    on_select: impl Fn() + 'static,
) -> nsh_base::MenuItemElement {
    menu_item()
        .on_select(on_select)
        .min_h(px(38.0))
        .px_2p5()
        .py_1p5()
        .flex_col()
        .items_start()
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
        .child(
            text(detail)
                .text_size(px(11.0))
                .line_height(LineHeight::Normal)
                .text_color(move || theme().muted_foreground),
        )
}

pub(crate) fn menu_action_row<E: IntoElement>(
    leading: E,
    label: impl IntoReactive<SharedString>,
    shortcut: impl IntoReactive<SharedString>,
    on_select: impl Fn() + 'static,
) -> nsh_base::MenuItemElement {
    let shortcut = shortcut.into_reactive();
    let has_shortcut = shortcut.clone().map(|s| !s.is_empty());
    menu_item()
        .on_select(on_select)
        .min_h(px(26.0))
        .py_1()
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
                .flex_1()
                .min_w(px(0.0))
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    view()
                        .w(px(15.0))
                        .h(px(15.0))
                        .flex_shrink_0()
                        .items_center()
                        .justify_center()
                        .child(leading),
                )
                .child(
                    text(label)
                        .flex_1()
                        .min_w(px(0.0))
                        .whitespace_normal()
                        .text_size(px(12.5))
                        .line_height(LineHeight::Normal)
                        .text_color(move || theme().popover_foreground),
                ),
        )
        .child(when(has_shortcut, move || {
            text(shortcut.clone())
                .flex_shrink(1.)
                .min_w(px(0.0))
                .whitespace_normal()
                .text_size(px(11.5))
                .line_height(LineHeight::Normal)
                .text_color(move || theme().muted_foreground)
        }))
}

pub(crate) fn menu_action_row_detail<E: IntoElement>(
    leading: E,
    label: impl IntoReactive<SharedString>,
    detail: impl IntoReactive<SharedString>,
    on_select: impl Fn() + 'static,
) -> nsh_base::MenuItemElement {
    let label = label.into_reactive();
    let accessible_label = label.clone();
    let detail = detail.into_reactive();
    menu_item()
        .accessibility_label(move || accessible_label.get())
        .on_select(on_select)
        .min_h(px(38.0))
        .px_2()
        .py_1()
        .flex_row()
        .items_center()
        .gap_2()
        .rounded(px(4.0))
        .cursor_pointer()
        .hover(|s| s.bg(move || theme().accent))
        .disabled_style(|s| s.opacity(0.45))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(
            view()
                .w(px(15.0))
                .h(px(15.0))
                .flex_shrink_0()
                .items_center()
                .justify_center()
                .child(leading),
        )
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .flex_col()
                .child(
                    text(label)
                        .min_w(px(0.0))
                        .whitespace_normal()
                        .text_size(px(12.5))
                        .line_height(LineHeight::Normal)
                        .text_color(move || theme().popover_foreground),
                )
                .child(
                    text(detail)
                        .min_w(px(0.0))
                        .whitespace_normal()
                        .text_size(px(11.0))
                        .line_height(LineHeight::Normal)
                        .text_color(move || theme().muted_foreground),
                ),
        )
}

pub(crate) fn icon_menu_action_detail(
    icon: Option<Lucide>,
    label: impl IntoReactive<SharedString>,
    detail: impl IntoReactive<SharedString>,
    on_select: impl Fn() + 'static,
) -> nsh_base::MenuItemElement {
    let leading = view().when_some(icon, |v, icon| {
        v.child(lucide_icon(icon, 13.0, move || {
            color(theme().muted_foreground)
        }))
    });
    menu_action_row_detail(leading, label, detail, on_select)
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

/// Shared layout for checkable menu items. The visual mark lives in the
/// item's indicator slot, so the accessibility state and the visible check
/// mark have one source of truth and update together.
fn menu_choice_action_row(
    checked: impl Fn() -> bool + 'static,
    label: impl IntoReactive<SharedString>,
    shortcut: impl IntoReactive<SharedString>,
    role: AccessibilityRole,
    on_select: impl Fn() + 'static,
) -> nsh_base::MenuItemElement {
    let state = computed(checked);
    let mark = state;
    let label = label.into_reactive();
    let accessible_label = label.clone();
    let shortcut = shortcut.into_reactive();
    let has_shortcut = shortcut.clone().map(|s| !s.is_empty());
    menu_item()
        .role(role)
        .checked(move || Some(state.get()))
        .accessibility_label(move || accessible_label.get())
        .indicator(when(
            move || mark.get(),
            || lucide_icon(Lucide::Check, 13.0, move || color(theme().ring)),
        ))
        .indicator_style(|s| {
            s.size(px(15.0))
                .flex_shrink_0()
                .mr(px(8.0))
                .items_center()
                .justify_center()
        })
        .on_select(on_select)
        .min_h(px(26.0))
        .py_1()
        .px_2()
        .flex_row()
        .items_center()
        .rounded(px(4.0))
        .cursor_pointer()
        .hover(|s| s.bg(move || theme().accent))
        .disabled_style(|s| s.opacity(0.45))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .flex_row()
                .items_center()
                .justify_between()
                .gap_4()
                .child(
                    text(label)
                        .flex_1()
                        .min_w(px(0.0))
                        .whitespace_normal()
                        .text_size(px(12.5))
                        .line_height(LineHeight::Normal)
                        .text_color(move || theme().popover_foreground),
                )
                .child(when(has_shortcut, move || {
                    text(shortcut.clone())
                        .flex_shrink(1.)
                        .min_w(px(0.0))
                        .whitespace_normal()
                        .text_size(px(11.5))
                        .line_height(LineHeight::Normal)
                        .text_color(move || theme().muted_foreground)
                })),
        )
}

fn menu_choice_action_row_detail(
    checked: impl Fn() -> bool + 'static,
    label: impl IntoReactive<SharedString>,
    detail: impl IntoReactive<SharedString>,
    role: AccessibilityRole,
    on_select: impl Fn() + 'static,
) -> nsh_base::MenuItemElement {
    let state = computed(checked);
    let mark = state;
    let label = label.into_reactive();
    let accessible_label = label.clone();
    let detail = detail.into_reactive();
    menu_item()
        .role(role)
        .checked(move || Some(state.get()))
        .accessibility_label(move || accessible_label.get())
        .indicator(when(
            move || mark.get(),
            || lucide_icon(Lucide::Check, 13.0, move || color(theme().ring)),
        ))
        .indicator_style(|s| {
            s.size(px(15.0))
                .flex_shrink_0()
                .mr(px(8.0))
                .items_center()
                .justify_center()
        })
        .on_select(on_select)
        .min_h(px(38.0))
        .px_2()
        .py_1()
        .flex_row()
        .items_center()
        .rounded(px(4.0))
        .cursor_pointer()
        .hover(|s| s.bg(move || theme().accent))
        .disabled_style(|s| s.opacity(0.45))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .flex_col()
                .child(
                    text(label)
                        .min_w(px(0.0))
                        .whitespace_normal()
                        .text_size(px(12.5))
                        .line_height(LineHeight::Normal)
                        .text_color(move || theme().popover_foreground),
                )
                .child(
                    text(detail)
                        .min_w(px(0.0))
                        .whitespace_normal()
                        .text_size(px(11.0))
                        .line_height(LineHeight::Normal)
                        .text_color(move || theme().muted_foreground),
                ),
        )
}

pub(crate) fn icon_menu_check_action(
    checked: impl Fn() -> bool + 'static,
    label: impl IntoReactive<SharedString>,
    on_select: impl Fn() + 'static,
) -> nsh_base::MenuItemElement {
    menu_choice_action_row(
        checked,
        label,
        "",
        AccessibilityRole::MenuItemCheckbox,
        on_select,
    )
}

pub(crate) fn icon_menu_check_action_with_shortcut(
    checked: impl Fn() -> bool + 'static,
    label: impl IntoReactive<SharedString>,
    shortcut: impl IntoReactive<SharedString>,
    on_select: impl Fn() + 'static,
) -> nsh_base::MenuItemElement {
    menu_choice_action_row(
        checked,
        label,
        shortcut,
        AccessibilityRole::MenuItemCheckbox,
        on_select,
    )
}

pub(crate) fn icon_menu_radio_action(
    checked: impl Fn() -> bool + 'static,
    label: impl IntoReactive<SharedString>,
    on_select: impl Fn() + 'static,
) -> nsh_base::MenuItemElement {
    menu_choice_action_row(
        checked,
        label,
        "",
        AccessibilityRole::MenuItemRadio,
        on_select,
    )
}

pub(crate) fn icon_menu_radio_action_with_shortcut(
    checked: impl Fn() -> bool + 'static,
    label: impl IntoReactive<SharedString>,
    shortcut: impl IntoReactive<SharedString>,
    on_select: impl Fn() + 'static,
) -> nsh_base::MenuItemElement {
    menu_choice_action_row(
        checked,
        label,
        shortcut,
        AccessibilityRole::MenuItemRadio,
        on_select,
    )
}

pub(crate) fn icon_menu_check_action_detail(
    checked: impl Fn() -> bool + 'static,
    label: impl IntoReactive<SharedString>,
    detail: impl IntoReactive<SharedString>,
    on_select: impl Fn() + 'static,
) -> nsh_base::MenuItemElement {
    menu_choice_action_row_detail(
        checked,
        label,
        detail,
        AccessibilityRole::MenuItemCheckbox,
        on_select,
    )
}

pub(crate) fn icon_menu_radio_action_detail(
    checked: impl Fn() -> bool + 'static,
    label: impl IntoReactive<SharedString>,
    detail: impl IntoReactive<SharedString>,
    on_select: impl Fn() + 'static,
) -> nsh_base::MenuItemElement {
    menu_choice_action_row_detail(
        checked,
        label,
        detail,
        AccessibilityRole::MenuItemRadio,
        on_select,
    )
}

pub(crate) fn context_menu_check_action(
    checked: impl Fn() -> bool + 'static,
    label: impl IntoReactive<SharedString>,
    shortcut: Option<&'static str>,
    disabled: impl Fn() -> bool + Copy + 'static,
    on_select: impl Fn() + 'static,
) -> nsh_base::MenuItemElement {
    menu_choice_action_row(
        checked,
        label,
        shortcut.unwrap_or_default(),
        AccessibilityRole::MenuItemCheckbox,
        on_select,
    )
    .disabled(disabled)
    .style_when(disabled, |s| s.opacity(0.45))
}

pub(crate) fn context_menu_radio_action(
    checked: impl Fn() -> bool + 'static,
    label: impl IntoReactive<SharedString>,
    shortcut: Option<&'static str>,
    disabled: impl Fn() -> bool + Copy + 'static,
    on_select: impl Fn() + 'static,
) -> nsh_base::MenuItemElement {
    menu_choice_action_row(
        checked,
        label,
        shortcut.unwrap_or_default(),
        AccessibilityRole::MenuItemRadio,
        on_select,
    )
    .disabled(disabled)
    .style_when(disabled, |s| s.opacity(0.45))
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
    track_context_menu(context_menu())
        .offset(px(2.0))
        .popup_style(|s| {
            s.p_1()
                .min_w(px(218.0))
                .max_w(popup_width_limit(218.0))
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
    context_menu_action_with_shortcut(
        icon,
        label,
        shortcut.map(SharedString::from),
        disabled,
        on_select,
    )
}

pub(crate) fn context_menu_action_with_shortcut(
    icon: Option<Lucide>,
    label: impl IntoReactive<SharedString>,
    shortcut: Option<SharedString>,
    disabled: impl Fn() -> bool + Copy + 'static,
    on_select: impl Fn() + 'static,
) -> impl IntoElement {
    menu_item()
        .disabled(disabled)
        .on_select(on_select)
        .min_h(px(26.0))
        .py_1()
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
                .flex_1()
                .min_w(px(0.0))
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    view()
                        .w(px(15.0))
                        .h(px(15.0))
                        .flex_shrink_0()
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
                        .flex_1()
                        .min_w(px(0.0))
                        .whitespace_normal()
                        .text_size(px(12.5))
                        .line_height(LineHeight::Normal)
                        .text_color(move || theme().popover_foreground),
                ),
        )
        .when_some(shortcut, |v, key_hint| {
            v.child(
                text(key_hint)
                    .flex_shrink(1.)
                    .min_w(px(0.0))
                    .whitespace_normal()
                    .text_size(px(11.5))
                    .line_height(LineHeight::Normal)
                    .text_color(move || theme().muted_foreground),
            )
        })
}

pub(crate) fn context_menu_action_detail(
    icon: Option<Lucide>,
    label: impl IntoReactive<SharedString>,
    detail: impl IntoReactive<SharedString>,
    disabled: impl Fn() -> bool + Copy + 'static,
    on_select: impl Fn() + 'static,
) -> impl IntoElement {
    menu_item()
        .disabled(disabled)
        .on_select(on_select)
        .min_h(px(38.0))
        .px_2()
        .py_1()
        .flex_row()
        .items_center()
        .gap_2()
        .rounded(px(4.0))
        .cursor_pointer()
        .hover(|s| s.bg(move || theme().accent))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .style_when(disabled, |s| s.opacity(0.45))
        .child(
            view()
                .w(px(15.0))
                .h(px(15.0))
                .flex_shrink_0()
                .items_center()
                .justify_center()
                .when_some(icon, |v, icon| {
                    v.child(lucide_icon(icon, 13.0, move || {
                        color(theme().muted_foreground)
                    }))
                }),
        )
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .flex_col()
                .child(
                    text(label)
                        .text_size(px(12.5))
                        .line_height(LineHeight::Normal)
                        .text_color(move || theme().popover_foreground),
                )
                .child(
                    text(detail)
                        .text_size(px(11.0))
                        .line_height(LineHeight::Normal)
                        .text_color(move || theme().muted_foreground),
                ),
        )
}

/// 右键菜单子菜单入口（带右向箭头 `>`）。
pub fn context_submenu(
    icon: Option<Lucide>,
    label: impl IntoReactive<SharedString>,
    items: impl IntoIterator<Item = AnyElement>,
) -> impl IntoElement {
    context_submenu_with_state(icon, label, items, false)
}

fn context_submenu_trigger(
    icon: Option<Lucide>,
    label: impl IntoReactive<SharedString>,
    disabled: bool,
    checked: Option<(bool, AccessibilityRole)>,
) -> View {
    let trigger = view()
        .disabled(disabled)
        .disabled_style(|s| s.opacity(0.45))
        .min_h(px(26.0))
        .py_1()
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
                .flex_1()
                .min_w(px(0.0))
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    view()
                        .w(px(15.0))
                        .h(px(15.0))
                        .flex_shrink_0()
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
                        .flex_1()
                        .min_w(px(0.0))
                        .whitespace_normal()
                        .text_size(px(12.5))
                        .line_height(LineHeight::Normal)
                        .text_color(move || theme().popover_foreground),
                ),
        )
        .child(lucide_icon(Lucide::ChevronRight, 12.0, move || {
            color(theme().muted_foreground)
        }));
    if let Some((checked, role)) = checked {
        trigger
            .role(role)
            .accessibility_state(move || AccessibilityState {
                checked: Some(if checked {
                    nsh_core::Checked::True
                } else {
                    nsh_core::Checked::False
                }),
                ..AccessibilityState::default()
            })
    } else {
        trigger
    }
}

pub(crate) fn context_submenu_with_state(
    icon: Option<Lucide>,
    label: impl IntoReactive<SharedString>,
    items: impl IntoIterator<Item = AnyElement>,
    disabled: bool,
) -> impl IntoElement {
    submenu()
        .disabled(disabled)
        .offset(px(2.0))
        .trigger(context_submenu_trigger(icon, label, disabled, None))
        .children(items)
}

pub(crate) fn context_submenu_with_id(
    id: &'static str,
    icon: Option<Lucide>,
    label: impl IntoReactive<SharedString>,
    items: impl IntoIterator<Item = AnyElement>,
) -> impl IntoElement {
    submenu()
        .offset(px(2.0))
        .trigger(context_submenu_trigger(icon, label, false, None).test_id(id))
        .children(items)
}

pub(crate) fn context_submenu_with_check(
    icon: Option<Lucide>,
    checked: bool,
    radio: bool,
    label: impl IntoReactive<SharedString>,
    items: impl IntoIterator<Item = AnyElement>,
    disabled: bool,
) -> impl IntoElement {
    let role = if radio {
        AccessibilityRole::MenuItemRadio
    } else {
        AccessibilityRole::MenuItemCheckbox
    };
    submenu()
        .disabled(disabled)
        .offset(px(2.0))
        .trigger(context_submenu_trigger(
            icon,
            label,
            disabled,
            Some((checked, role)),
        ))
        .children(items)
}

#[derive(Clone)]
pub(crate) enum FloatingMenuItem {
    Action {
        icon: Option<Lucide>,
        label: SharedString,
        shortcut: Option<SharedString>,
        disabled: bool,
        checked: Option<(bool, bool)>,
        on_select: std::rc::Rc<dyn Fn()>,
    },
    Check {
        radio: bool,
        checked: bool,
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
            checked: None,
            on_select: std::rc::Rc::new(on_select),
        }
    }

    /// A stateful action that keeps its own leading icon (a square check or
    /// crosshair) while exposing a checkbox state to assistive technologies.
    pub(crate) fn toggle(
        checked: bool,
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
            checked: Some((checked, false)),
            on_select: std::rc::Rc::new(on_select),
        }
    }

    pub(crate) fn check(
        checked: bool,
        label: impl Into<SharedString>,
        shortcut: Option<SharedString>,
        disabled: bool,
        on_select: impl Fn() + 'static,
    ) -> Self {
        Self::Check {
            radio: false,
            checked,
            label: label.into(),
            shortcut,
            disabled,
            on_select: std::rc::Rc::new(on_select),
        }
    }

    pub(crate) fn radio(
        checked: bool,
        label: impl Into<SharedString>,
        shortcut: Option<SharedString>,
        disabled: bool,
        on_select: impl Fn() + 'static,
    ) -> Self {
        Self::Check {
            radio: true,
            checked,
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
                checked,
                on_select,
            } => {
                let item = icon_menu_action(icon, label, shortcut, move || on_select());
                let item = match checked {
                    Some((checked, true)) => {
                        item.role(AccessibilityRole::MenuItemRadio).checked(checked)
                    }
                    Some((checked, false)) => item
                        .role(AccessibilityRole::MenuItemCheckbox)
                        .checked(checked),
                    None => item,
                };
                item.disabled(disabled).into_element()
            }
            Self::Check {
                radio,
                checked,
                label,
                shortcut,
                disabled,
                on_select,
            } => {
                let activate = move || on_select();
                let item = if radio {
                    icon_menu_radio_action_with_shortcut(
                        move || checked,
                        label,
                        shortcut.unwrap_or_default(),
                        activate,
                    )
                } else {
                    icon_menu_check_action_with_shortcut(
                        move || checked,
                        label,
                        shortcut.unwrap_or_default(),
                        activate,
                    )
                };
                item.disabled(disabled).into_element()
            }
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

// Detached tools share their project store but have their own pointer
// coordinates. A menu belongs to the surface that received the click.
pub(crate) fn isolate_floating_menus() {
    provide_context(signal_with(
        FloatingMenuState::default(),
        SignalEquals::Never,
    ));
}

fn floating_menu_state() -> Signal<FloatingMenuState> {
    use_context::<Signal<FloatingMenuState>>()
        .unwrap_or_else(crate::projects::local::<FloatingMenuState>)
}

pub(crate) fn show_floating_context_menu(at: Point<Points>, items: Vec<FloatingMenuItem>) {
    if items.is_empty() {
        return;
    }
    floating_menu_state().update(|s| {
        s.next_generation = s.next_generation.wrapping_add(1);
        s.current = Some(FloatingMenu {
            generation: s.next_generation,
            at,
            items,
        });
    });
}

pub(crate) fn floating_context_menu_layer() -> impl IntoElement {
    let host = floating_menu_state();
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
        .min_h(px(20.0))
        .py_0p5()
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
        .min_h(px(20.0))
        .py_0p5()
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
        .min_h(px(24.0))
        .py_1()
        .px_2p5()
        .flex_row()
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
        .disabled_style(|s| s.opacity(0.45))
        .child(
            text(label)
                .min_w(px(0.0))
                .whitespace_normal()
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

/// A named native dialog owns Tab traversal and restores the control that opened it.
/// The caller still owns cancellation (for example, a pending merge can refuse Escape).
pub(crate) fn modal_backdrop(
    title: impl IntoReactive<SharedString>,
    content: impl IntoElement,
) -> View {
    modal_layer(title, 120, content)
}

pub(crate) fn modal_layer(
    title: impl IntoReactive<SharedString>,
    z_index: i32,
    content: impl IntoElement,
) -> View {
    view().absolute().child(
        nsh_base::dialog()
            .label(title)
            .animation(nsh_core::ModalAnimation::None)
            .auto_focus(true)
            .close_on_escape(false)
            .close_on_swipe(false)
            .close_on_backdrop_press(false)
            .child(modal_surface(z_index).child(content)),
    )
}

/// A native dialog uses the whole window, outside the padded workspace surface.
pub(crate) fn modal_surface(z_index: i32) -> View {
    view()
        .absolute()
        .inset_0()
        .z_index(z_index)
        .inset_padding(viewport::avoided)
        .p_4()
        .items_center()
        .justify_center()
        .bg(crate::theme::modal_overlay)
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
        .border_color(|| crate::theme::role("modal-border"))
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
) -> nsh_base::CheckboxElement {
    option_checkbox_with_state(key, || false, checked, set)
}

/// A labelled option checkbox whose disabled state follows app state while
/// keeping its checked value visible.
pub(crate) fn option_checkbox_with_state(
    key: &'static str,
    disabled: impl Fn() -> bool + 'static,
    checked: impl Fn() -> bool + Copy + 'static,
    set: impl Fn(bool) + 'static,
) -> nsh_base::CheckboxElement {
    state_checkbox(
        crate::i18n::tr(key),
        move || {
            if checked() {
                nsh_core::Checked::True
            } else {
                nsh_core::Checked::False
            }
        },
        disabled,
        set,
    )
}

pub(crate) fn labeled_checkbox(
    label: impl Fn() -> SharedString + Clone + 'static,
    checked: impl Fn() -> bool + Clone + 'static,
    set: impl Fn(bool) + 'static,
) -> nsh_base::CheckboxElement {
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

/// A checkbox whose accessible name is supplied by its row rather than by a
/// visible text child. Used where clicking the label selects the row instead of
/// toggling the checkbox.
pub(crate) fn indicator_checkbox(
    label: impl Fn() -> SharedString + Clone + 'static,
    checked: impl Fn() -> bool + Clone + 'static,
    set: impl Fn(bool) + 'static,
) -> nsh_base::CheckboxElement {
    let status = computed(checked);
    nsh_base::checkbox()
        .checked(move || status.get())
        .disabled(|| false)
        .accessibility_label(label)
        .on_change(move |value: &bool| set(*value))
        .flex_row()
        .items_center()
        .justify_center()
        .w(px(24.))
        .h(px(24.))
        .rounded(px(4.))
        .cursor_pointer()
        .hover(|s| s.bg(move || theme().accent.opacity(0.65)))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .indicator_style(|s| {
            s.size(px(16.))
                .flex_shrink_0()
                .rounded(px(3.))
                .border_1()
                .items_center()
                .justify_center()
        })
        .indicator_class("border-input checked:bg-primary checked:border-primary")
        .indicator(when(
            move || status.get(),
            move || lucide_icon(Lucide::Check, 13., || color(theme().primary_foreground)),
        ))
}

pub(crate) fn state_checkbox(
    label: impl Fn() -> SharedString + Clone + 'static,
    checked: impl Fn() -> nsh_core::Checked + 'static,
    disabled: impl Fn() -> bool + 'static,
    set: impl Fn(bool) + 'static,
) -> nsh_base::CheckboxElement {
    use nsh_core::Checked;
    let status = computed(checked);
    nsh_base::checkbox()
        .checked(move || status.get() == Checked::True)
        .indeterminate(move || status.get() == Checked::Mixed)
        .disabled(disabled)
        .disabled_style(|s| s.opacity(0.45))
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
                .flex_shrink_0()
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
                .flex_1()
                .min_w(px(0.0))
                .whitespace_normal()
                .line_height(LineHeight::Normal)
                .text_size(px(13.))
                .text_color(|| theme().foreground),
        )
}

/// A full-width checkbox row for labels that may wrap onto several lines.
///
/// The indicator stays centered on the label's first line, the row grows with
/// the wrapped text, and the whole label toggles the checkbox.
pub(crate) fn wrapping_checkbox(
    label: impl Fn() -> SharedString + Clone + 'static,
    checked: impl Fn() -> bool + Clone + 'static,
    set: impl Fn(bool) + 'static,
) -> nsh_base::CheckboxElement {
    const LABEL_SIZE: f32 = 13.0;
    const LABEL_LINE_HEIGHT: f32 = 1.25;
    const INDICATOR_SIZE: f32 = 16.0;
    let status = computed(checked);
    nsh_base::checkbox()
        .checked(move || status.get())
        .disabled(|| false)
        .accessibility_label(label.clone())
        .on_change(move |value: &bool| set(*value))
        .w_full()
        .min_w(px(0.0))
        .flex_row()
        .items_start()
        .gap_2()
        .rounded(px(4.0))
        .cursor_pointer()
        .hover(|s| s.bg(move || theme().accent.opacity(0.65)))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .indicator_style(|s| {
            s.size(px(INDICATOR_SIZE))
                .flex_shrink_0()
                .rounded(px(3.))
                .border_1()
                .items_center()
                .justify_center()
                .mt(move || {
                    let line = LABEL_SIZE * LABEL_LINE_HEIGHT * text_scale();
                    px(((line - INDICATOR_SIZE) / 2.0).max(0.0))
                })
        })
        .indicator_class("border-input checked:bg-primary checked:border-primary")
        .indicator(when(
            move || status.get(),
            move || lucide_icon(Lucide::Check, 13., || color(theme().primary_foreground)),
        ))
        .child(
            text(label)
                .flex_1()
                .min_w(px(0.0))
                .whitespace_normal()
                .line_height(LineHeight::Multiple(LABEL_LINE_HEIGHT))
                .text_size(px(LABEL_SIZE))
                .text_color(|| theme().foreground),
        )
}

/// Keep input offsets in the same UTF-16 units as NSH.
pub(crate) fn selected_input(initial: String, end: u32) -> (ElementRef, Input) {
    let field = element_ref();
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
        text_field_with_ref(field)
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
    let mut buttons = view().flex_row().flex_wrap().justify_end().gap_2();
    for action in options.actions {
        buttons = if action.role == nsh_base::AlertDialogRole::Destructive {
            buttons.child(
                action_button(None, action.label, ActionTone::Destructive, yes)
                    .element_ref(&confirm)
                    .test_id("tree-delete"),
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
                .w(move || {
                    px((308.0 * text_scale().min(2.0))
                        .min(nsh_core::element::window().width.0 - 32.0)
                        .max(220.0))
                })
                .max_w(relative(1.0))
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
                        .line_height(LineHeight::Normal)
                        .text_size(px(14.))
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(
                    text(options.description.unwrap_or_default())
                        .whitespace_normal()
                        .line_height(LineHeight::Normal)
                        .text_size(px(13.)),
                )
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
            select_trigger_flex(25.)
                .element_ref(&field)
                .child(
                    text(move || tr(entries[active()].1)())
                        .truncate()
                        .flex_1()
                        .min_w(px(0.))
                        .text_size(px(12.)),
                )
                .child(lucide_icon(Lucide::ChevronDown, 12., || {
                    color(theme().muted_foreground)
                })),
        )
        .popup_style(|s| {
            s.p_1()
                .min_w(px(196.))
                .max_w(popup_width_limit(196.))
                .bg(|| theme().popover)
                .rounded_md()
                .border_1()
                .border_color(|| theme().border)
                .shadow_md()
        })
        .item_class("focus:bg-accent hover:bg-accent")
        .render_item(|e: &nsh_base::SelectEntry| {
            text(e.title.clone())
                .line_height(LineHeight::Normal)
                .text_size(px(13.))
                .px_2()
                .py_1()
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
    track_popover(nsh_base::popover())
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
    popup_focus_keys(fields, &[("tab", true), ("shift+tab", false)]);
}

pub(crate) fn popup_list_keys(fields: Vec<ElementRef>) {
    popup_focus_keys(
        fields,
        &[
            ("tab", true),
            ("shift+tab", false),
            ("down", true),
            ("up", false),
        ],
    );
}

fn popup_focus_keys(fields: Vec<ElementRef>, keys: &[(&str, bool)]) {
    let n = fields.len();
    if n == 0 {
        return;
    }
    let index = signal(0usize);
    for (i, field) in fields.iter().enumerate() {
        field.on_focus_in(move || index.set(i));
    }
    for &(key, forward) in keys {
        let fields = fields.clone();
        popup_key(key, move || {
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

    #[test]
    fn project_badge_roles_are_stable_and_spread_across_identities() {
        let mut seen = std::collections::BTreeSet::new();
        for path in [
            "/workspace/alpha/DemoApp",
            "/workspace/beta/DemoApp",
            "/workspace/gamma/DemoApp",
        ] {
            let role = project_badge_role(path);
            assert_eq!(role, project_badge_role(path));
            assert!(crate::theme::PROJECT_BADGE_ROLES.contains(&role));
            seen.insert(role);
        }
        assert!(
            seen.len() > 1,
            "same-named projects in different directories should not share a badge role"
        );
        assert_ne!(
            project_badge_role("/workspace/alpha/DemoApp"),
            project_badge_role("/workspace/beta/DemoApp")
        );
        let mut all = std::collections::BTreeSet::new();
        for index in 0..64 {
            all.insert(project_badge_role(&format!("/workspace/{index}/DemoApp")));
        }
        assert_eq!(all.len(), crate::theme::PROJECT_BADGE_ROLES.len());
    }

    #[test]
    fn badge_initials_handle_project_names_without_byte_slicing() {
        let root = std::path::Path::new("MyApplication");
        assert_eq!(
            project_label("myapplication".into(), root).as_str(),
            "MyApplication"
        );
        assert_eq!(project_label("Alias".into(), root).as_str(), "Alias");
        assert_eq!(
            project_label("Atlas".into(), std::path::Path::new("atlas")).as_str(),
            "Atlas"
        );
        for (name, initials) in [
            ("MyApplication", "MA"),
            ("open-deveco", "OD"),
            ("Atlas", "A"),
            ("我的项目", "我的"),
            ("ßeta", "SS"),
            ("x", "X"),
        ] {
            assert_eq!(project_initials(name), initials);
        }
    }

    #[component]
    fn PopupFields() -> impl IntoElement {
        let fields = [element_ref(), element_ref(), element_ref()];
        let focused = signal(0);
        let mut form = view().size_full().flex_col();
        for (i, field) in fields.iter().enumerate() {
            field.on_focus_in(move || focused.set(i));
            form = form.child(
                text_field()
                    .element_ref(field)
                    .test_id(&format!("popup-field-{i}")),
            );
        }
        popup_tabs(fields.to_vec());
        form.child(text(move || format!("Focus {}", focused.get())))
    }

    #[test]
    fn popup_tabs_follow_direct_field_focus_and_wrap_in_both_directions() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<PopupFields>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:popup-field-1")?;
        app.type_text("id:popup-field-1", "a")?;
        app.wait_for("Focus 1")?;
        app.press_key("tab")?;
        app.wait_for("Focus 2")?;
        app.press_key("tab")?;
        app.wait_for("Focus 0")?;
        app.press_key("shift+tab")?;
        app.wait_for("Focus 2")?;
        app.type_text("id:popup-field-1", "b")?;
        app.press_key("shift+tab")?;
        app.wait_for("Focus 0")
    }

    #[component]
    fn DisabledOptions() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        popup_tabs(Vec::new());
        let locked = signal(true);
        view()
            .size_full()
            .flex_col()
            .child(
                scope_chip("Scope", || false, || {})
                    .disabled(locked)
                    .test_id("chip"),
            )
            .child(state_checkbox(
                || "Option".into(),
                || nsh_core::Checked::Mixed,
                move || locked.get(),
                |_| {},
            ))
            .child(secondary_button("Enable", move || locked.set(false)))
    }

    #[test]
    fn disabled_options_dim_and_empty_popup_tabs_leave_focus_alone() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<DisabledOptions>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:chip")?;
        for disabled in [true, false] {
            if !disabled {
                app.press_key("shift+tab")?;
                app.press_key("return")?;
            }
            for target in ["id:chip", "role:checkbox"] {
                assert_eq!(
                    app.screen().accessibility(Some(target))?.unwrap().disabled,
                    disabled
                );
                assert_eq!(
                    app.screen().view_style(target)?.unwrap().opacity,
                    if disabled { 0.45 } else { 1. }
                );
            }
        }
        Ok(())
    }

    #[component]
    fn KeyboardMenus() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        let selected = signal(0);
        view()
            .size_full()
            .flex_col()
            .child(text_field().auto_focus(true).test_id("before-menus"))
            .child(config_menu(
                Lucide::Settings,
                || "Configuration".into(),
                || px(240.),
                vec![menu_action("Debug profile", move || selected.set(1)).into_element()],
            ))
            .child(
                popup_menu()
                    .trigger(select_trigger().child(text("Device")))
                    .child(menu_action("Local device", move || selected.set(2))),
            )
            .child(top_menu(
                "File",
                vec![menu_action("Open project", move || selected.set(3)).into_element()],
            ))
            .child(text(move || format!("Choice {}", selected.get())))
    }

    #[test]
    fn tab_reaches_config_and_popup_triggers_and_arrows_open_the_list() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<KeyboardMenus>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:before-menus")?;
        app.type_text("id:before-menus", "x")?;
        app.press_key("tab")?;
        app.press_key("down")?;
        app.wait_for("Debug profile")?;
        app.press_key("enter")?;
        app.wait_for("Choice 1")?;
        app.press_key("tab")?;
        app.press_key("enter")?;
        app.wait_for("Local device")?;
        app.press_key("enter")?;
        app.wait_for("Choice 2")?;
        app.press_key("tab")?;
        app.press_key("enter")?;
        app.wait_for("Open project")?;
        app.press_key("enter")?;
        app.wait_for("Choice 3")
    }

    #[component]
    fn KeyboardDialog() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        let open = signal(false);
        let times = signal(0);
        view()
            .size_full()
            .child(secondary_button("Before", || {}))
            .child(secondary_button("Open", move || open.set(true)))
            .child(secondary_button("After", || {}))
            .child(when(
                move || open.get(),
                move || {
                    crate::modals::dismiss_on_escape(move || open.set(false));
                    modal_backdrop(
                        "Document",
                        modal_shell(320.)
                            .child(secondary_button("Count", move || times.update(|n| *n += 1)))
                            .child(secondary_button("Unavailable", || {}).disabled(true))
                            .child(secondary_button("Close", move || open.set(false)))
                            .child(text(move || format!("Pressed {}", times.get()))),
                    )
                },
            ))
    }

    #[test]
    fn modal_cycles_both_ways_and_restores_the_opener_after_close_or_escape() -> Result<(), String>
    {
        use nsh_core::platform::{Idiom, Os};
        use std::time::Duration;
        for os in [Os::MacOs, Os::Windows, Os::Linux] {
            let mut config = EngineConfig::new(nsh_testing::windowed_root::<KeyboardDialog>());
            config.environment.os = os;
            config.environment.idiom = Idiom::Desktop;
            let mut app = Headless::start(config).unwrap();
            app.first_render()?;
            app.press_key("tab")?;
            app.press_key("tab")?;
            app.press_key("return")?;
            let dialog = "role:dialog[Document]";
            app.wait_for(dialog)?;
            app.press_key("return")?;
            app.wait_for("Pressed 1")?;
            app.press_key("tab")?;
            app.press_key("tab")?;
            app.press_key("return")?;
            app.wait_for("Pressed 2")?;
            app.press_key("shift+tab")?;
            for key in ["return", "escape"] {
                app.press_key(key)?;
                app.wait_for_gone(dialog, Duration::from_secs(1))?;
                app.press_key("return")?;
                app.wait_for(dialog)?;
            }
        }
        Ok(())
    }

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
                || {
                    modal_backdrop(
                        "Modal",
                        modal_shell(420.0).child(text("Modal Inside Shell")),
                    )
                },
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

    #[component]
    fn KeyboardTabList() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        let selected = signal(1usize);
        let focus = signal(TabListState::default());
        let presses = signal(0u32);
        let after = signal(0u32);
        let escaped = signal(false);
        view()
            .size_full()
            .flex_col()
            .gap_1()
            .child(secondary_button("Before", || {}))
            .child(
                tab_list(move || focus.get(), move |state| focus.set(state))
                    .tab(
                        "First",
                        move || selected.get() == 0,
                        move || {
                            presses.update(|n| *n += 1);
                            selected.set(0);
                        },
                    )
                    .tab(
                        "Second",
                        move || selected.get() == 1,
                        move || {
                            presses.update(|n| *n += 1);
                            selected.set(1);
                        },
                    )
                    .tab(
                        "Third",
                        move || selected.get() == 2,
                        move || {
                            presses.update(|n| *n += 1);
                            selected.set(2);
                        },
                    )
                    .into_element()
                    .test_id("keyboard-tabs"),
            )
            .child(dynamic(move || {
                vec![text(format!("Tab content {}", selected.get())).into_element()]
            }))
            .child(secondary_button("After", move || after.update(|n| *n += 1)))
            .child(text(move || format!("Tab focus {:?}", focus.get().focused)))
            .child(text(move || {
                format!("Tab pending {:?}", focus.get().pending)
            }))
            .child(text(move || format!("Tab selected {}", selected.get())))
            .child(text(move || format!("Tab presses {}", presses.get())))
            .child(text(move || format!("After pressed {}", after.get())))
            .child(text(move || format!("Escape seen {}", escaped.get())))
    }

    #[test]
    fn keyboard_tab_list_is_one_stop_with_arrows_home_end_and_keeps_focus() -> Result<(), String> {
        use nsh_core::platform::{Idiom, Os};

        let mut config = EngineConfig::new(nsh_testing::windowed_root::<KeyboardTabList>());
        config.environment.os = Os::MacOs;
        config.environment.idiom = Idiom::Desktop;
        let mut app = Headless::start(config).map_err(|e| e.to_string())?;
        app.wait_for("Tab content 1")?;
        {
            let list = app
                .screen()
                .accessibility(Some("id:keyboard-tabs"))?
                .expect("tab list");
            assert_eq!(list.role, Some(AccessibilityRole::Tablist));
            let tabs = list
                .children
                .iter()
                .filter(|child| child.role == Some(AccessibilityRole::Tab))
                .collect::<Vec<_>>();
            assert_eq!(tabs.len(), 3);
            assert_eq!(
                tabs.iter().map(|tab| tab.name.as_str()).collect::<Vec<_>>(),
                ["First", "Second", "Third"]
            );
            assert!(!tabs[0].selected && tabs[1].selected && !tabs[2].selected);
        }
        assert_eq!(
            app.screen().accessibility_orientation("id:keyboard-tabs")?,
            Some(nsh_core::geometry::Axis::Horizontal)
        );
        // Tab reaches the selected tab as the list's only stop.
        app.press_key("tab")?;
        app.press_key("tab")?;
        app.wait_for("Tab focus Some(1)")?;
        app.wait_for("Tab selected 1")?;
        app.wait_for("Tab pending None")?;
        app.press_key("return")?;
        app.wait_for("Tab presses 1")?;
        // Right/Left wrap and select; content rebuild keeps the focus.
        app.press_key("right")?;
        app.wait_for("Tab content 2")?;
        app.wait_for("Tab focus Some(2)")?;
        app.wait_for("Tab selected 2")?;
        app.wait_for("Tab presses 2")?;
        app.press_key("right")?;
        app.wait_for("Tab content 0")?;
        app.wait_for("Tab focus Some(0)")?;
        app.wait_for("Tab selected 0")?;
        app.press_key("left")?;
        app.wait_for("Tab content 2")?;
        app.wait_for("Tab focus Some(2)")?;
        app.wait_for("Tab selected 2")?;
        // Home and End move to the ends, past rebuilt content.
        app.press_key("home")?;
        app.wait_for("Tab content 0")?;
        app.wait_for("Tab focus Some(0)")?;
        app.wait_for("Tab selected 0")?;
        app.press_key("end")?;
        app.wait_for("Tab content 2")?;
        app.wait_for("Tab focus Some(2)")?;
        app.wait_for("Tab selected 2")?;
        app.press_key("home")?;
        app.wait_for("Tab content 0")?;
        app.press_key("left")?;
        app.wait_for("Tab content 2")?;
        app.wait_for("Tab focus Some(2)")?;
        // Tab leaves the whole group in one press and reaches the next control.
        app.press_key("tab")?;
        app.wait_for("Tab focus None")?;
        app.wait_for("Tab pending None")?;
        app.press_key("return")?;
        app.wait_for("After pressed 1")?;
        // Shift+Tab comes back to the selected tab.
        app.press_key("shift+tab")?;
        app.wait_for("Tab focus Some(2)")?;
        app.press_key("home")?;
        app.wait_for("Tab selected 0")?;
        Ok(())
    }

    #[component]
    fn StandaloneTabs() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        let selected = signal(0usize);
        let presses = signal(0u32);
        view()
            .size_full()
            .flex_col()
            .gap_1()
            .child(tab_item(
                "Solo One",
                move || selected.get() == 0,
                move || {
                    presses.update(|n| *n += 1);
                    selected.set(0);
                },
            ))
            .child(tab_item(
                "Solo Two",
                move || selected.get() == 1,
                move || {
                    presses.update(|n| *n += 1);
                    selected.set(1);
                },
            ))
            .child(text(move || format!("Solo selected {}", selected.get())))
            .child(text(move || format!("Solo presses {}", presses.get())))
    }

    #[test]
    fn standalone_tab_item_remains_its_own_keyboard_stop() -> Result<(), String> {
        use nsh_core::platform::{Idiom, Os};

        let mut config = EngineConfig::new(nsh_testing::windowed_root::<StandaloneTabs>());
        config.environment.os = Os::MacOs;
        config.environment.idiom = Idiom::Desktop;
        let mut app = Headless::start(config).map_err(|e| e.to_string())?;
        app.wait_for("Solo selected 0")?;
        app.press_key("tab")?;
        app.press_key("return")?;
        app.wait_for("Solo presses 1")?;
        app.press_key("tab")?;
        app.press_key("return")?;
        app.wait_for("Solo selected 1")?;
        app.wait_for("Solo presses 2")?;
        app.press_key("left")?;
        app.wait_for("Solo selected 1")?;
        Ok(())
    }

    #[component]
    fn PendingTabList() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        let selected = signal(0usize);
        let focus = signal(TabListState::default());
        let presses = signal(0u32);
        let escaped = signal(false);
        view()
            .size_full()
            .flex_col()
            .gap_1()
            .on_key_down(move |event: &nsh_core::KeyEvent| {
                if event.key.as_ref() == "Escape" {
                    escaped.set(true);
                }
            })
            .child(secondary_button("Before", || {}))
            .child(
                tab_list(move || focus.get(), move |state| focus.set(state))
                    .tab(
                        "First",
                        move || selected.get() == 0,
                        move || {
                            presses.update(|n| *n += 1);
                            selected.set(0);
                        },
                    )
                    .tab(
                        "Second",
                        move || selected.get() == 1,
                        move || {
                            presses.update(|n| *n += 1);
                        },
                    )
                    .into_element(),
            )
            .child(text(move || format!("Tab focus {:?}", focus.get().focused)))
            .child(text(move || {
                format!("Tab pending {:?}", focus.get().pending)
            }))
            .child(text(move || format!("Tab selected {}", selected.get())))
            .child(text(move || format!("Tab presses {}", presses.get())))
            .child(text(move || format!("Escape seen {}", escaped.get())))
    }

    #[test]
    fn escape_cancels_a_pending_tab_move_without_swallowing_the_key() -> Result<(), String> {
        use nsh_core::platform::{Idiom, Os};

        let mut config = EngineConfig::new(nsh_testing::windowed_root::<PendingTabList>());
        config.environment.os = Os::MacOs;
        config.environment.idiom = Idiom::Desktop;
        let mut app = Headless::start(config).map_err(|e| e.to_string())?;
        app.wait_for("Tab selected 0")?;
        app.press("role:tab[First]")?;
        app.wait_for("Tab focus Some(0)")?;
        app.wait_for("Tab presses 1")?;
        app.press_key("right")?;
        app.wait_for("Tab focus Some(1)")?;
        app.wait_for("Tab pending Some(1)")?;
        app.wait_for("Tab selected 0")?;
        app.wait_for("Tab presses 2")?;
        app.press_key("escape")?;
        app.wait_for("Tab focus Some(0)")?;
        app.wait_for("Tab pending None")?;
        app.wait_for("Tab selected 0")?;
        Ok(())
    }

    #[component]
    fn CheckableMenu() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        let checked = signal(true);
        let choice = signal(1u8);
        view()
            .size_full()
            .flex_col()
            .child(
                popup_menu()
                    .trigger(
                        view()
                            .test_id("menu-trigger")
                            .accessible(true)
                            .label("Menu")
                            .focusable(true)
                            .p_2()
                            .child(text("Menu")),
                    )
                    .child(
                        icon_menu_check_action(
                            move || checked.get(),
                            "Show sidebar",
                            move || checked.update(|on| *on = !*on),
                        )
                        .test_id("show-sidebar")
                        .close_on_select(false),
                    )
                    .child(
                        icon_menu_radio_action(
                            move || choice.get() == 1,
                            "Name",
                            move || choice.set(1),
                        )
                        .test_id("radio-name")
                        .close_on_select(false),
                    )
                    .child(
                        icon_menu_radio_action(
                            move || choice.get() == 2,
                            "Size",
                            move || choice.set(2),
                        )
                        .test_id("radio-size")
                        .close_on_select(false),
                    )
                    .child(icon_menu_action(None, "About", None, || {}).test_id("about")),
            )
            .child(text(move || {
                format!("value sidebar:{} choice:{}", checked.get(), choice.get())
            }))
    }

    #[test]
    fn checked_menu_items_expose_roles_and_reactive_state() -> Result<(), String> {
        use nsh_core::Checked;
        use nsh_core::platform::{Idiom, Os};

        let mut config = EngineConfig::new(nsh_testing::windowed_root::<CheckableMenu>());
        config.environment.os = Os::MacOs;
        config.environment.idiom = Idiom::Desktop;
        let mut app = Headless::start(config).map_err(|e| e.to_string())?;
        app.wait_for("value sidebar:true choice:1")?;
        app.press("id:menu-trigger")?;
        app.wait_for("role:menuitemcheckbox[Show sidebar]")?;
        assert_eq!(
            app.screen().count("role:menuitemcheckbox[Show sidebar]")?,
            1
        );
        assert_eq!(
            app.screen()
                .accessibility_state("role:menuitemcheckbox[Show sidebar]")?
                .checked,
            Some(Checked::True)
        );
        assert_eq!(
            app.screen()
                .accessibility_state("role:menuitemradio[Name]")?
                .checked,
            Some(Checked::True)
        );
        assert_eq!(
            app.screen()
                .accessibility_state("role:menuitemradio[Size]")?
                .checked,
            Some(Checked::False)
        );
        assert_eq!(
            app.screen()
                .accessibility_state("role:menuitem[About]")?
                .checked,
            None
        );

        app.press_key("down")?;
        app.press_key("space")?;
        app.wait_for("value sidebar:false choice:1")?;
        assert_eq!(
            app.screen()
                .accessibility_state("role:menuitemcheckbox[Show sidebar]")?
                .checked,
            Some(Checked::False)
        );
        app.press_key("space")?;
        app.wait_for("value sidebar:true choice:1")?;
        assert_eq!(
            app.screen()
                .accessibility_state("role:menuitemcheckbox[Show sidebar]")?
                .checked,
            Some(Checked::True)
        );

        app.press_key("down")?;
        app.press_key("down")?;
        app.press_key("space")?;
        app.wait_for("value sidebar:true choice:2")?;
        assert_eq!(
            app.screen()
                .accessibility_state("role:menuitemradio[Name]")?
                .checked,
            Some(Checked::False)
        );
        assert_eq!(
            app.screen()
                .accessibility_state("role:menuitemradio[Size]")?
                .checked,
            Some(Checked::True)
        );
        Ok(())
    }

    #[component]
    fn LargeTextShowcase() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        view()
            .size_full()
            .flex_col()
            .gap_2()
            .p_4()
            .child(
                view()
                    .test_id("button-row")
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(primary_button("Применить", || {}).test_id("primary-long"))
                    .child(secondary_button("取消", || {}).test_id("secondary-zh"))
                    .child(secondary_button("Cancel", || {}).test_id("secondary-en")),
            )
            .child(
                popup_menu()
                    .trigger(
                        view()
                            .test_id("menu-trigger")
                            .accessible(true)
                            .label("Menu")
                            .focusable(true)
                            .cursor_pointer()
                            .min_h(px(24.))
                            .py_1()
                            .px_2()
                            .rounded(px(4.))
                            .hover(|s| s.bg(|| theme().accent))
                            .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                            .child(text("Menu")),
                    )
                    .child(
                        icon_menu_check_action(
                            || true,
                            "Настроить цвета для людей с нарушением восприятия красного и зелёного",
                            || {},
                        )
                        .test_id("menu-check-long")
                        .close_on_select(false),
                    )
                    .child(
                        icon_menu_radio_action(|| true, "为红绿色觉障碍调整颜色", || {})
                            .test_id("menu-radio-zh")
                            .close_on_select(false),
                    )
                    .child(
                        icon_menu_action(
                            Some(Lucide::FolderOpen),
                            "Adjust colors for red-green vision deficiency",
                            Some("Ctrl+Alt+Shift+F".into()),
                            || {},
                        )
                        .test_id("menu-action-en")
                        .close_on_select(false),
                    ),
            )
            .child(
                view()
                    .test_id("pill-slot")
                    .flex_row()
                    .gap_2()
                    .child(status_pill("API 12"))
                    .child(badge_pill("Beta", || theme().ring)),
            )
            .child(
                view()
                    .test_id("checkbox-slot")
                    .w(px(420.))
                    .child(state_checkbox(
                        || "为红绿色觉障碍调整颜色".into(),
                        || nsh_core::Checked::True,
                        || false,
                        |_| {},
                    )),
            )
    }

    fn layout_bounds(
        app: &Headless,
        test_id: &str,
    ) -> Result<nsh_core::geometry::Bounds<Points>, String> {
        let nodes = app.screen().layout_nodes();
        let target = nodes
            .iter()
            .find(|node| node.test_id.as_deref() == Some(test_id))
            .ok_or_else(|| format!("missing layout for {test_id}"))?;
        let mut contained = 0;
        for node in nodes.iter().filter(|node| node.text.is_some()) {
            let mut parent = node.parent;
            let mut belongs = false;
            for _ in 0..64 {
                if parent == target.id {
                    belongs = true;
                    break;
                }
                if parent == nsh_core::ROOT_ID {
                    break;
                }
                let Some(ancestor) = nodes.iter().find(|candidate| candidate.id == parent) else {
                    break;
                };
                parent = ancestor.parent;
            }
            if !belongs {
                continue;
            }
            if node.bounds.left() + px(0.5) < target.bounds.left()
                || node.bounds.right() - px(0.5) > target.bounds.right()
                || node.bounds.top() + px(0.5) < target.bounds.top()
                || node.bounds.bottom() - px(0.5) > target.bounds.bottom()
            {
                return Err(format!(
                    "text escapes {test_id}: text {:?} in {:?}",
                    node.bounds, target.bounds
                ));
            }
            contained += 1;
        }
        if contained == 0 {
            return Err(format!("{test_id} rendered no text"));
        }
        Ok(target.bounds)
    }

    #[test]
    fn large_interface_text_grows_buttons_menu_rows_and_pills() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<LargeTextShowcase>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = Size::new(px(900.), px(1100.));
        let mut app = Headless::start(config).expect("large text controls");
        app.wait_for("id:primary-long")?;
        let desktop_button_height = layout_bounds(&app, "primary-long")?.size.height;

        for size in [14_u16, 36, 72] {
            let scale = f32::from(size) / 14.;
            app.set_environment("interface font size", |env| env.font_scale = scale)?;
            app.wait_until(
                &format!("button text at {size}pt"),
                std::time::Duration::from_secs(2),
                |screen| {
                    screen
                        .span_style("text:/Применить/")
                        .is_ok_and(|style| (style.font_size.0 - 12.5 * scale).abs() < 0.2)
                },
            )?;

            for id in [
                "primary-long",
                "secondary-zh",
                "secondary-en",
                "pill-slot",
                "checkbox-slot",
            ] {
                let bounds = layout_bounds(&app, id)?;
                assert!(
                    bounds.size.height.0 + 0.5 >= 11.0 * scale,
                    "{id} is shorter than its scaled text at {size}pt: {bounds:?}"
                );
            }
            let button = layout_bounds(&app, "primary-long")?;
            if size == 14 {
                assert!(
                    (button.size.height.0 - desktop_button_height.0).abs() < 0.5
                        && button.size.height <= px(34.),
                    "default density changed: {button:?}"
                );
            } else {
                assert!(
                    button.size.height > desktop_button_height,
                    "button did not grow at {size}pt: {button:?}"
                );
            }

            app.press("id:menu-trigger")?;
            app.wait_for("id:menu-check-long")?;
            let mut previous = None;
            for id in ["menu-check-long", "menu-radio-zh", "menu-action-en"] {
                let bounds = layout_bounds(&app, id)?;
                assert!(
                    bounds.size.height.0 + 0.5 >= 11.0 * scale,
                    "{id} row is shorter than its scaled text at {size}pt: {bounds:?}"
                );
                if let Some(before) = previous {
                    assert!(
                        bounds.top() + px(0.5) >= before,
                        "menu rows overlap at {size}pt: {:?} then {bounds:?}",
                        before
                    );
                }
                previous = Some(bounds.bottom());
            }
            app.press_key("escape")?;
            app.wait_for_gone("id:menu-check-long", std::time::Duration::from_secs(1))?;
        }

        // Returning to the default text size restores desktop density.
        app.set_environment("interface font size", |env| env.font_scale = 1.0)?;
        app.wait_until(
            "button text back at 14pt",
            std::time::Duration::from_secs(2),
            |screen| {
                screen
                    .span_style("text:/Применить/")
                    .is_ok_and(|style| (style.font_size.0 - 12.5).abs() < 0.2)
            },
        )?;
        let restored = layout_bounds(&app, "primary-long")?;
        assert!(
            (restored.size.height.0 - desktop_button_height.0).abs() < 0.5,
            "button did not return to desktop height: {restored:?} vs {desktop_button_height:?}"
        );
        Ok(())
    }
}
