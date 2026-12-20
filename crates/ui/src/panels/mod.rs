//! 主工作区停靠功能面板（一面板一文件）。

mod analyzer;
pub(crate) mod assistant;
pub mod build_logs;
pub(crate) mod cloud;
pub(crate) mod cpp;
pub mod debug;
pub(crate) mod faultlog;
pub mod hilog;
pub(crate) mod hvigor;
pub mod inspector;
pub(crate) mod kit;
pub(crate) mod migration;
pub mod previewer;
pub mod problems;
pub mod profiler;
pub mod project_tree;
pub(crate) mod quality;
pub mod references;
pub mod resource_index;
pub(crate) mod sandbox;
pub mod search;
pub(crate) mod source;
pub mod structure_outline;
#[cfg(feature = "terminal")]
pub mod terminal;
pub(crate) mod testing;
pub(crate) mod todo;

pub use build_logs::logs_panel;
pub use debug::debug_panel;
pub(crate) use faultlog::log_panel as hilog_panel;
pub use inspector::inspector_body;
pub use previewer::previewer_body;
pub use problems::problems_panel;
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
    use crate::store::{self, BottomTab};
    when(
        || store::show_bottom_panel() && store::active_bottom_tab() == BottomTab::Terminal,
        || {
            view()
                .flex_1()
                .p_3()
                .child(text(tr("terminal.unavailable")))
        },
    )
}

pub(crate) fn profiler_panel() -> impl IntoElement {
    use crate::store::{self, BottomTab};

    view()
        .test_id("profiler-dock")
        .w_full()
        .h_full()
        .min_w(px(0.))
        .min_h(px(0.))
        .flex_col()
        .child(
            tool_header()
                .border_b_1()
                .border_color(|| theme().border)
                .child(panel_title(BottomTab::Profiler))
                .child(view().flex_1())
                .child(dynamic(|| {
                    let (icon, label) = if store::bottom_panel_maximized() {
                        (Lucide::Minimize, "terminal.restore")
                    } else {
                        (Lucide::Maximize, "terminal.maximize")
                    };
                    crate::controls::icon_button(
                        icon,
                        tr(label),
                        || false,
                        store::toggle_bottom_maximize,
                    )
                    .tooltip(crate::controls::hint_tooltip(tr(label)))
                    .into_element()
                }))
                .child(hide_tool()),
        )
        .child(
            scroll().flex_1().min_h(px(0.)).w_full().child(
                view()
                    .w_full()
                    .p_2()
                    .flex_col()
                    .child(profiler::profiler_body()),
            ),
        )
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

pub(crate) fn tool_header() -> View {
    view()
        .test_id("tool-header")
        .w_full()
        .min_w(px(0.))
        .min_h(px(40.))
        .flex_shrink_0()
        .px_2p5()
        .flex_row()
        .items_center()
        .bg(|| theme().sidebar)
        .on_press(|event: &PressEvent| {
            if event.clicks == 2 {
                crate::store::toggle_bottom_maximize();
            }
        })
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

pub(super) fn error_banner(message: impl Fn() -> SharedString + 'static) -> impl IntoElement {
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
    nsh_base::button()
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
