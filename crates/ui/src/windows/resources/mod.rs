//! Resource visualization windows: multi-qualifier string/color matrix and
//! layered icon generator.

mod convert;
mod icon;
mod matrix;
pub(crate) use matrix::tabs as string_tabs;

pub(crate) use convert::open as open_image_convert;
pub(crate) use convert::window as convert_window;
pub(crate) use icon::open as open_layered_icon;
pub(crate) use icon::window as layered_icon_window;
pub(crate) use matrix::open as open_table;
pub(crate) use matrix::strings::notice as string_notice;
pub(crate) use matrix::window as table_window;

use nsh_core::desktop::WindowKind;
use nsh_core::prelude::*;

use super::{tool_window, window_title_bar};
use crate::icons::Lucide;

pub(crate) fn is_open() -> bool {
    convert::is_open() || icon::is_open() || matrix::is_open() || string_tabs::dialog()
}

/// Drop the previous project's drafts before binding a new root in this window.
/// Each tool advances its generation to retire callbacks already in flight.
pub(crate) fn reset_workspace() {
    string_tabs::reset();
    matrix::strings::clear_hidden();
    matrix::reset_workspace();
    icon::reset_workspace();
    convert::reset_workspace();
}

#[cfg(test)]
pub(crate) fn check_window_isolation(visit: &mut impl FnMut(&mut dyn FnMut(u64))) {
    crate::editor::media::check_window_isolation(visit);
    icon::check_window_isolation(visit);
    matrix::check_window_isolation(visit);
    convert::check_window_isolation(visit);
}

pub(crate) fn shell(
    id: &'static str,
    title: impl Fn() -> String + Copy + 'static,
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
        title,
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
                .child(window_title_bar(
                    icon,
                    move || SharedString::from(title()),
                    None,
                ))
                .child(content())
        },
    )
}
