//! 独立工具窗口宿主层（Step 1：将 OHPM、设备管理、设置拆出主工作区窄栏）。
//!
//! - 桌面端通过 `nsh_core::element::desktop::window()` 渲染独立 OS 窗口（可同时开启、独立调尺寸与拖动）；
//! - 非桌面端 / 终端由 NSH 自动回退内联渲染，保持 `crates/ui` 不绑定具体平台后端。

pub mod device;
pub mod ohpm;
pub mod settings;

pub use device::device_window;
pub use ohpm::ohpm_window;
pub use settings::settings_window;

use nsh_base::{theme, title_bar};
use nsh_core::LineHeight;
use nsh_core::desktop::{TitleBarOptions, TitleBarStyle, WindowAttributes, WindowKind};
use nsh_core::element::desktop::{current_window, window};
use nsh_core::geometry::{Points, Size};
use nsh_core::prelude::*;

use crate::controls::lucide_icon;
use crate::icons::Lucide;

/// 创建统一样式的独立工具窗口（带隐藏系统标题栏与默认尺寸记忆）。
pub fn tool_window<F, E>(
    id: &'static str,
    kind: WindowKind,
    default_size: (f32, f32),
    title: impl IntoReactive<String>,
    open: impl IntoReactive<bool>,
    on_open_change: impl Fn(bool) + 'static,
    content: F,
) -> impl IntoElement
where
    F: Fn() -> E + 'static,
    E: IntoElements,
{
    let mut title_bar_opts = TitleBarOptions::default();
    title_bar_opts.style = TitleBarStyle::Hidden;
    title_bar_opts.height = Some(Points(34.0));

    let mut attrs = WindowAttributes::default();
    attrs.title_bar = Some(title_bar_opts);

    // NSH's application root is a hidden host. An unowned dialog falls
    // back to it and macOS orders that empty host on screen as its parent.
    // Resolve the actual owner while rendering, including for nested dialogs.
    let child = window();
    let child = if matches!(kind, WindowKind::Dialog | WindowKind::Panel) {
        child.parent(current_window().id())
    } else {
        child
    };
    child
        .id(id)
        .kind(kind)
        .default_size(Size::new(Points(default_size.0), Points(default_size.1)))
        .restore_bounds(true)
        .attributes(attrs)
        .title(title)
        .open(open)
        .on_open_change(move |ev| on_open_change(ev.open))
        .content(content)
}

/// 独立窗口顶部可拖拽标题栏。
pub fn window_title_bar(
    icon: Lucide,
    title: impl IntoReactive<SharedString>,
    subtitle: Option<Box<dyn Fn() -> SharedString>>,
) -> impl IntoElement {
    title_bar()
        .h(px(34.0))
        .w_full()
        .min_w(px(0.0))
        .items_center()
        .justify_between()
        .bg(move || theme().sidebar)
        .border_b_1()
        .border_color(move || theme().border)
        .child(
            view()
                .px_3()
                .min_w(px(0.0))
                .flex_row()
                .items_center()
                .gap_2()
                .child(lucide_icon(icon, 14.0, move || color(theme().ring)))
                .child(
                    text(title)
                        .text_size(px(12.5))
                        .line_height(LineHeight::Normal)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().foreground),
                )
                .child(when(
                    {
                        let has_sub = subtitle.is_some();
                        move || has_sub
                    },
                    move || {
                        let sub = subtitle
                            .as_ref()
                            .map(|f| f())
                            .unwrap_or_default();
                        text(sub)
                            .min_w(px(0.0))
                            .truncate()
                            .text_size(px(11.5))
                            .line_height(LineHeight::Normal)
                            .text_color(move || theme().muted_foreground)
                    },
                )),
        )
}
