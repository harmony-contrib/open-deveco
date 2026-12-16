//! 主工作区停靠功能面板（一面板一文件）。

pub mod build_logs;
pub mod debug;
pub mod hilog;
pub mod inspector;
pub mod previewer;
pub mod problems;
pub mod profiler;
pub mod project_tree;
pub mod references;
pub mod resource_index;
pub mod search;
pub mod structure_outline;
pub mod terminal;

pub use build_logs::logs_panel;
pub use debug::debug_panel;
pub use hilog::hilog_panel;
pub use inspector::inspector_body;
pub use previewer::previewer_body;
pub use problems::problems_panel;
pub use profiler::profiler_body;
pub use project_tree::left_explorer_panel;
pub use references::references_panel;
pub use terminal::terminal_panel;

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use nsh_base::theme;
use nsh_core::LineHeight;
use nsh_core::prelude::*;

use crate::controls::lucide_icon;
use crate::icons;

pub(super) fn hash_str(text: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

pub(super) fn error_banner(message: impl Fn() -> SharedString + 'static) -> impl IntoElement {
    view()
        .w_full()
        .min_w(px(0.0))
        .p_2()
        .rounded(move || theme().radius)
        .bg(hsla(0.0, 0.55, 0.24, 0.45))
        .border_1()
        .border_color(move || theme().destructive)
        .flex_row()
        .items_start()
        .gap_1p5()
        .child(lucide_icon(icons::ALERT_TRIANGLE, 13.0, move || {
            color(theme().destructive)
        }))
        .child(
            text(message)
                .flex_1()
                .min_w(px(0.0))
                .text_size(px(11.5))
                .line_height(LineHeight::Normal)
                .text_color(move || theme().foreground),
        )
}
