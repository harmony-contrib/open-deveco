//! 主工作区停靠功能面板（一面板一文件）。

mod analyzer;
pub(crate) mod application_agent;
pub(crate) mod assistant;
pub(crate) mod bookmarks;
pub mod build_logs;
pub(crate) mod cloud;
pub(crate) mod codescanner;
pub(crate) mod console;
pub(crate) mod cpp;
pub mod debug;
pub(crate) mod faultlog;
pub mod hilog;
pub(crate) mod hvigor;
pub mod inspector;
pub(crate) mod kit;
pub(crate) mod migration;
pub(crate) mod ohpm_index;
pub mod previewer;
pub mod problems;
pub mod profiler;
pub(crate) mod programming_agent;
pub mod project_tree;
pub(crate) mod quality;
pub mod references;
pub mod resource_index;
pub(crate) mod run_output;
pub(crate) mod sandbox;
pub mod search;
pub(crate) mod services;
pub(crate) mod source;
pub mod structure_outline;
#[cfg(feature = "terminal")]
pub mod terminal;
pub(crate) mod testing;
pub(crate) mod todo;
pub(crate) mod ui_generation;

pub use build_logs::logs_panel;
pub use debug::debug_panel;
pub(crate) use faultlog::log_panel as hilog_panel;
pub use inspector::inspector_body;
pub use previewer::{previewer_body, previewer_log_panel};
pub use problems::problems_panel;
pub(crate) use profiler::graphics::panel as graphics_profiler_panel;
pub(crate) use profiler::profiler_body as profiler_panel;
pub(crate) use profiler::simulator::panel as simulator_profiler_panel;
pub use project_tree::left_explorer_panel;
pub use references::references_panel;
#[cfg(feature = "terminal")]
pub use terminal::terminal_panel;

use nsh_base::theme;
use nsh_core::LineHeight;
use nsh_core::prelude::*;

use crate::controls::lucide_icon;
use crate::i18n::tr;
use crate::icons::Lucide;

#[cfg(not(feature = "terminal"))]
pub(crate) fn terminal_panel() -> impl IntoElement {
    use crate::store::BottomTab;
    when(
        || BottomTab::Terminal.visible(),
        || {
            view()
                .flex_1()
                .p_3()
                .child(text(tr("terminal.unavailable")))
        },
    )
}

/// Text inputs consume key-down events before the surrounding panel. Bind
/// Escape only while this field owns focus, allowing other tools to use it.
fn escape_field(cancel: fn()) -> nsh_core::element::Input {
    let field = element_ref();
    crate::controls::viewport::reveal_field(field);
    let focused = signal(false);
    field.on_focus_in(move || focused.set(true));
    field.on_focus_out(move || focused.set(false));
    effect(move || {
        if focused.get() {
            nsh_core::element::on_key_with(
                "escape",
                nsh_core::element::KeyOptions {
                    when: nsh_core::keymap::When::Always,
                    for_focus: true,
                    ..Default::default()
                },
                move |_| cancel(),
            );
        }
    });
    crate::controls::text_field().element_ref(&field)
}

pub(crate) fn hide_tool() -> impl IntoElement {
    crate::controls::icon_button(
        Lucide::Minus,
        tr("explorer.hide_tool"),
        || false,
        crate::store::toggle_bottom_panel,
    )
    .tooltip(crate::controls::hint_tooltip(tr("explorer.hide_tool")))
}

pub(crate) fn panel_title(tab: crate::store::BottomTab) -> View {
    crate::controls::tool_title(tab.icon(), tr(tab.i18n_key())).flex_shrink_0()
}

pub(crate) fn on_header_double_click(header: View) -> View {
    let contextual = crate::store::dock::current_context_tool();
    // Double-click maximize on tool headers is pointer-only; Tab should reach
    // header controls and panel contents rather than an inert container.
    header
        .on_press(move |event: &PressEvent| {
            if event.clicks == 2 {
                crate::store::dock::toggle_tool_maximize_in(contextual);
            }
        })
        .focusable(false)
}

pub(crate) fn maximize_button() -> impl IntoElement {
    let contextual = crate::store::dock::current_context_tool();
    dynamic(move || {
        let availability = crate::store::dock::maximize_availability_in(contextual);
        let maximized = availability.enabled() && crate::store::dock::tool_maximized_in(contextual);
        let (icon, action_key) = if maximized {
            (Lucide::Minimize, "terminal.restore")
        } else {
            (Lucide::Maximize, "terminal.maximize")
        };
        let tooltip_key = availability
            .reason_key()
            .filter(|_| !availability.enabled())
            .unwrap_or(action_key);
        crate::controls::icon_button(
            icon,
            tr(action_key),
            || false,
            move || {
                crate::store::dock::toggle_tool_maximize_in(contextual);
            },
        )
        .disabled(move || !availability.enabled())
        .accessibility_description(tr(tooltip_key))
        .tooltip(crate::controls::hint_tooltip(tr(tooltip_key)))
        .into_element()
    })
}

pub(crate) fn maximize_menu_item(with_icon: bool) -> AnyElement {
    let contextual = crate::store::dock::current_context_tool();
    dynamic(move || {
        let availability = crate::store::dock::maximize_availability_in(contextual);
        let maximized = availability.enabled() && crate::store::dock::tool_maximized_in(contextual);
        let (icon, label_key) = if maximized {
            (Lucide::Minimize, "terminal.restore")
        } else {
            (Lucide::Maximize, "terminal.maximize")
        };
        let shortcut = {
            let label = crate::controls::command_shortcut_label("window.maximize_tool");
            (!label.is_empty()).then_some(label)
        };
        if let Some(reason) = availability
            .reason_key()
            .filter(|_| !availability.enabled())
        {
            if with_icon {
                crate::controls::icon_menu_action_detail(
                    Some(icon),
                    tr(label_key),
                    tr(reason),
                    || {},
                )
                .disabled(true)
                .into_element()
            } else {
                crate::controls::menu_action_detail(tr(label_key), tr(reason), || {})
                    .disabled(true)
                    .into_element()
            }
        } else if with_icon {
            crate::controls::icon_menu_action(Some(icon), tr(label_key), shortcut, move || {
                crate::store::dock::toggle_tool_maximize_in(contextual);
                crate::workspace::presentation_assistant::record_action("window.maximize_tool");
            })
            .into_element()
        } else {
            crate::controls::menu_action_with_shortcut(
                tr(label_key),
                shortcut.unwrap_or_default(),
                move || {
                    crate::store::dock::toggle_tool_maximize_in(contextual);
                    crate::workspace::presentation_assistant::record_action("window.maximize_tool");
                },
            )
            .into_element()
        }
    })
    .into_element()
}

pub(crate) fn maximize_context_menu_item(tool: crate::store::dock::Tool) -> AnyElement {
    dynamic(move || {
        let availability = crate::store::dock::maximize_availability_for(Some(tool));
        let maximized = availability.enabled() && crate::store::dock::is_tool_maximized(tool);
        let (icon, label_key) = if maximized {
            (Lucide::Minimize, "terminal.restore")
        } else {
            (Lucide::Maximize, "terminal.maximize")
        };
        let shortcut = {
            let label = crate::controls::command_shortcut_label("window.maximize_tool");
            (!label.is_empty()).then_some(label)
        };
        if let Some(reason) = availability
            .reason_key()
            .filter(|_| !availability.enabled())
        {
            crate::controls::context_menu_action_detail(
                Some(icon),
                tr(label_key),
                tr(reason),
                || true,
                || {},
            )
            .into_element()
        } else {
            crate::controls::context_menu_action_with_shortcut(
                Some(icon),
                tr(label_key),
                shortcut,
                || false,
                move || {
                    crate::store::dock::toggle_maximize_tool(tool);
                    crate::workspace::presentation_assistant::record_action("window.maximize_tool");
                },
            )
            .into_element()
        }
    })
    .into_element()
}

pub(crate) fn tool_header() -> View {
    on_header_double_click(
        view()
            .test_id("tool-header")
            .w_full()
            .min_w(px(0.))
            .min_h(move || px(crate::theme::display::dock_header_height()))
            .flex_shrink_0()
            .px_2p5()
            .flex_row()
            .items_center()
            .bg(|| theme().sidebar),
    )
}

/// 窄窗口下允许筛选或求值输入框换到下一行。
pub(crate) fn panel_toolbar() -> View {
    tool_header()
        .py_1()
        .flex_wrap()
        .justify_between()
        .gap_1p5()
        .border_b_1()
        .border_color(move || theme().border)
}

pub(crate) fn error_banner(message: impl Fn() -> SharedString + 'static) -> impl IntoElement {
    view()
        .w_full()
        .min_w(px(0.0))
        .p_2()
        .rounded(move || theme().radius)
        .bg(move || theme().destructive.opacity(0.10))
        .border_1()
        .border_color(move || theme().destructive)
        .flex_row()
        .items_start()
        .gap_1p5()
        .child(lucide_icon(
            Lucide::TriangleExclamationPoint,
            13.0,
            move || color(theme().destructive),
        ))
        .child(
            text(message)
                .flex_1()
                .min_w(px(0.0))
                .text_size(px(11.5))
                .line_height(LineHeight::Normal)
                .text_color(move || theme().foreground),
        )
}

pub(super) fn tool_tab(
    key: &'static str,
    selected: impl Fn() -> bool + Copy + 'static,
    action: impl Fn() + 'static,
) -> nsh_base::ButtonElement {
    crate::controls::button()
        .selected(selected)
        .on_press(action)
        .h(px(32.))
        .px_2p5()
        .items_center()
        .justify_center()
        .border_b(px(2.))
        .border_color(move || {
            if selected() {
                theme().ring
            } else {
                AdaptiveColor::TRANSPARENT
            }
        })
        .hover(|s| s.bg(|| theme().foreground.opacity(0.05)))
        .child(
            text(tr(key))
                .text_size(px(13.))
                .text_color(|| theme().foreground),
        )
}
