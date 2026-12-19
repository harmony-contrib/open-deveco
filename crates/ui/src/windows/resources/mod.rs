//! Resource visualization windows: multi-qualifier string/color matrix and
//! layered icon generator.

mod icon;
mod matrix;

pub(crate) use icon::open as open_layered_icon;
pub(crate) use icon::window as layered_icon_window;
pub(crate) use matrix::open as open_table;
pub(crate) use matrix::window as table_window;

use nsh_core::desktop::WindowKind;
use nsh_core::prelude::*;

use super::{tool_window, window_title_bar};
use crate::i18n::tr_string;
use crate::icons::Lucide;

pub(crate) fn shell(
    id: &'static str,
    title: &'static str,
    icon: Lucide,
    size: (f32, f32),
    open: impl IntoReactive<bool>,
    on_open_change: impl Fn(bool) + 'static,
    content: impl Fn() -> AnyElement + 'static,
) -> impl IntoElement {
    tool_window(
        id,
        WindowKind::Normal,
        size,
        tr_string(title),
        open,
        on_open_change,
        move || {
            view()
                .flex_1()
                .w_full()
                .h_full()
                .min_w(px(0.0))
                .min_h(px(0.0))
                .flex_col()
                .child(window_title_bar(icon, crate::i18n::tr(title), None))
                .child(content())
        },
    )
}
