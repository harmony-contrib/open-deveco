//! 独立工具窗口和工程向导共享的宿主与标题栏。
//!
//! - 桌面端通过 `nsh_core::element::desktop::window()` 渲染独立 OS 窗口（可同时开启、独立调尺寸与拖动）；
//! - 非桌面端 / 终端由 NSH 自动回退内联渲染，保持 `crates/ui` 不绑定具体平台后端。

pub(crate) mod attach;
pub(crate) mod breakpoints;
pub(crate) mod configurations;
pub(crate) mod debug_targets;
pub(crate) mod debug_threads;
pub(crate) mod debug_values;
pub mod device;
pub(crate) mod evaluate;
pub(crate) mod launch;
pub(crate) mod layouts;
pub mod ohpm;
pub(crate) mod resources;
pub(crate) mod scaffold;
pub mod settings;
pub(crate) mod signing;
pub(crate) mod test_configuration;
pub(crate) mod tool_update;
pub(crate) mod transfer;
pub(crate) mod troubleshoot;
pub(crate) mod wireless;

pub use device::device_window;
pub use ohpm::ohpm_window;
pub use settings::settings_window;

use nsh_base::theme;
use nsh_core::LineHeight;
use nsh_core::desktop::{
    TitleBarControls, TitleBarOptions, TitleBarStyle, WindowAttributes, WindowFrameStyle,
    WindowKind,
};
use nsh_core::element::desktop::{current_window, window};
use nsh_core::geometry::{Points, Size};
use nsh_core::prelude::*;

use crate::icons::Lucide;

/// The app shell hosts inline tools above a safe, full-size page. Other
/// containers may embed the same tool directly in their own flex layout.
#[derive(Clone, Copy)]
pub(crate) struct InlineHost;

fn inline_host() -> bool {
    use_context::<InlineHost>().is_some()
}

// A normal tool window has its own keyboard scope on desktop, but covers
// the entire workspace and shares its shortcuts on an embedded host.
pub(crate) fn inline_tool_open() -> bool {
    inline_host()
        && (crate::store::show_device_window()
            || crate::store::show_ohpm_window()
            || crate::welcome::help_open()
            || crate::store::source::reference::window_open())
}

pub(crate) fn dismiss_inline_on_escape(close: impl Fn() + 'static) {
    if inline_host() {
        crate::modals::dismiss_on_escape(close);
    }
}

/// NSH blocks native events on a modal's parent. Also withdraw the covered
/// page from accessibility and hit testing, including on inline hosts.
/// This counter belongs to one window, not to the whole application.
#[derive(Clone, Copy)]
struct Dialogs {
    owner: Owner,
    depth: Signal<usize>,
}

pub(crate) fn project_page() -> View {
    let dialogs = signal(0usize);
    provide_context(Dialogs {
        owner: Owner::current(),
        depth: dialogs,
    });
    modal_background(move || dialogs.get() != 0)
}

pub(crate) fn modal_background(blocked: impl Fn() -> bool + Copy + 'static) -> View {
    view()
        .size_full()
        .flex_1()
        .min_h(px(0.))
        .min_w(px(0.))
        .accessibility_elements_hidden(blocked)
        .disabled(blocked)
        .pointer_events(move || {
            if blocked() {
                PointerEvents::None
            } else {
                PointerEvents::Auto
            }
        })
}

#[derive(Default, Clone)]
struct FocusedTool(Option<&'static str>);

pub(crate) fn tool_focused(key: &'static str) -> bool {
    crate::projects::local::<FocusedTool>().with(|current| current.0 == Some(key))
}

/// A separate tool window has no dock slot. Track its own native focus,
/// including initial focus and closing while another window takes over.
pub(crate) fn track_tool_focus(key: &'static str) {
    let active = crate::projects::local::<FocusedTool>();
    let clear = move || {
        // Closing the whole project can dispose its focus signal before
        // NSH unmounts the last separate tool window.
        if untracked(|| active.try_get()).is_some_and(|current| current.0 == Some(key)) {
            active.set(FocusedTool(None));
        }
        if let Some(tool) = crate::store::dock::tool_by_key(key) {
            crate::store::dock::clear_active_tool(tool);
        }
    };
    let window = current_window();
    let focus_window = window.clone();
    effect(move || {
        if window.state().is_some_and(|state| state.focused) {
            active.set(FocusedTool(Some(key)));
            if let Some(tool) = crate::store::dock::tool_by_key(key) {
                crate::store::dock::set_active_tool(Some(tool));
            }
        } else {
            clear();
        }
    });
    effect(move || {
        let Some((target, seq)) = crate::store::dock::focus_request() else {
            return;
        };
        if target.key() == key && !target.mode().is_docked() && target.visible() {
            crate::store::dock::clear_focus_request(seq);
            let target_window = focus_window.clone();
            crate::projects::after_render(move || target_window.focus());
        }
    });
    effect(move || {
        if let Some(shortcut) = crate::workbench::shortcut("window.hide_active_tool") {
            crate::bind_main_shortcut(&shortcut, move || {
                if crate::store::current_screen() == crate::store::AppScreen::Workspace
                    && !crate::controls::any_overlay_open()
                    && let Some(tool) = crate::store::dock::tool_by_key(key)
                    && tool.visible()
                    && crate::store::dock::active_tool() == Some(tool)
                {
                    (crate::workbench::action("window.hide_active_tool").run)();
                }
            });
        }
        if let Some(shortcut) = crate::workbench::shortcut("window.hide_all_tools") {
            crate::bind_main_shortcut(&shortcut, move || {
                if crate::store::current_screen() == crate::store::AppScreen::Workspace
                    && !crate::controls::any_overlay_open()
                    && crate::store::dock::can_hide_or_restore_all_tools()
                {
                    (crate::workbench::action("window.hide_all_tools").run)();
                }
            });
        }
        if let Some(shortcut) = crate::workbench::shortcut("window.jump_to_last_tool") {
            crate::bind_main_shortcut(&shortcut, move || {
                if crate::store::current_screen() == crate::store::AppScreen::Workspace
                    && !crate::controls::any_overlay_open()
                    && crate::store::dock::can_jump_to_last_tool()
                {
                    (crate::workbench::action("window.jump_to_last_tool").run)();
                }
            });
        }
        if let Some(shortcut) = crate::workbench::shortcut("window.maximize_tool") {
            crate::bind_main_shortcut(&shortcut, move || {
                if crate::store::current_screen() == crate::store::AppScreen::Workspace
                    && !crate::controls::any_overlay_open()
                    && crate::store::dock::can_maximize_active_tool()
                {
                    (crate::workbench::action("window.maximize_tool").run)();
                }
            });
        }
        for (slot, _) in crate::store::dock::LOCATIONS {
            let id = crate::store::dock::move_to_action_key(slot);
            if let Some(shortcut) = crate::workbench::shortcut(id) {
                crate::bind_main_shortcut(&shortcut, move || {
                    if crate::store::current_screen() == crate::store::AppScreen::Workspace
                        && !crate::controls::any_overlay_open()
                        && crate::store::dock::can_move_active_to(slot)
                    {
                        (crate::workbench::action(id).run)();
                    }
                });
            }
        }
    });
    cleanup(clear);
}

/// Marker context telling `window_title_bar` to draw an explicit close button
/// on borderless macOS `WindowKind::Dialog` windows (which hide traffic lights).
#[derive(Clone, Copy)]
struct DialogCloseButton;

/// 创建统一样式的独立工具窗口（带隐藏系统标题栏与默认尺寸记忆）。
pub fn tool_window<F, E>(
    id: &'static str,
    kind: WindowKind,
    default_size: (f32, f32),
    title: impl IntoReactive<String>,
    open: impl IntoReactive<bool>,
    on_open_change: impl Fn(bool) + 'static,
    content: F,
) -> nsh_core::element::desktop::Window
where
    F: Fn() -> E + 'static,
    E: IntoElements,
{
    let project = crate::projects::scope();
    let parent = Owner::current();
    let dialog = kind == WindowKind::Dialog;
    let host_dialogs = use_context::<Dialogs>();
    let mut title_bar_opts = TitleBarOptions::default();
    title_bar_opts.style = TitleBarStyle::Hidden;
    title_bar_opts.height = Some(Points(34.0));

    let mut attrs = WindowAttributes::default();
    if dialog && os() == nsh_core::platform::Os::MacOs {
        // A hidden title bar alone still displays disabled traffic lights.
        // Keep the draggable NSH title bar and the dialog's own buttons.
        title_bar_opts.controls = TitleBarControls::App;
        attrs.frame = Some(WindowFrameStyle::None);
    }
    attrs.title_bar = Some(title_bar_opts);
    attrs.min_size = Some(Some(Size::new(
        px((default_size.0 * 0.8).min(460.)),
        px((default_size.1 * 0.72).min(360.)),
    )));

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
        .id(crate::projects::child_id(id))
        .kind(kind)
        .modal(dialog)
        .default_size(Size::new(Points(default_size.0), Points(default_size.1)))
        .restore_bounds(true)
        .attributes(attrs)
        .title(title)
        .open(open)
        .on_open_change(move |ev| {
            if parent.is_live() {
                parent.run(|| on_open_change(ev.open));
            }
        })
        .content(move || {
            crate::modals::provide_escape_scope();
            // Re-provide the host signals and services without replacing the
            // child's WindowRef or extending the lifetime of its controls.
            if let Some(scope) = &project {
                provide_context(scope.clone());
            }
            if dialog && let Some(Dialogs { owner, depth }) = host_dialogs {
                depth.update(|n| *n += 1);
                cleanup(move || {
                    if owner.is_live() {
                        depth.update(|n| *n -= 1);
                    }
                });
            }
            if dialog && os() == nsh_core::platform::Os::MacOs {
                provide_context(DialogCloseButton);
            }
            let container = if inline_host() {
                view()
                    .absolute()
                    .inset_0()
                    .bg(|| theme().background)
                    .z_index(120)
            } else if os().is_desktop() && idiom() != nsh_core::platform::Idiom::Terminal {
                crate::controls::viewport::surface()
            } else {
                return content().into_elements();
            };
            container
                .child(
                    view()
                        .relative()
                        .flex_1()
                        .min_h(px(0.))
                        .min_w(px(0.))
                        .w_full()
                        .h_full()
                        .children(content().into_elements())
                        .child(crate::notices::stack()),
                )
                .into_elements()
        })
}

/// 独立窗口顶部可拖拽标题栏。
pub fn window_title_bar(
    icon: Lucide,
    title: impl IntoReactive<SharedString>,
    subtitle: Option<Box<dyn Fn() -> SharedString>>,
) -> impl IntoElement {
    let show_close = use_context::<DialogCloseButton>().is_some();
    let close_win = show_close.then(current_window);
    crate::controls::viewport::title_bar(34.)
        .bg(move || theme().sidebar)
        .border_b_1()
        .border_color(move || theme().border)
        .child(
            crate::controls::viewport::centered_title()
                .gap_2()
                .child(crate::controls::title_row(
                    title,
                    (!nsh_core::element::apple_keys()).then(|| icon.into_reactive()),
                ))
                .child(subtitle.map(|text_value| {
                    text(text_value)
                        .min_w(px(0.))
                        .truncate()
                        .text_size(px(11.5))
                        .line_height(LineHeight::Normal)
                        .text_color(|| theme().muted_foreground)
                })),
        )
        .when_some(close_win, |bar, win| {
            bar.child(
                view().pr_2().flex_shrink_0().items_center().child(
                    crate::controls::icon_button(
                        Lucide::X,
                        crate::i18n::tr("modals.close"),
                        || false,
                        move || win.close(),
                    )
                    .test_id("dialog-window-close"),
                ),
            )
        })
}
