//! 独立设备管理窗口，提供在线目标切换、HiLog 和本地模拟器管理。

mod local;
mod tools;

use nsh_base::theme;
use nsh_core::LineHeight;
use nsh_core::desktop::WindowKind;
use nsh_core::prelude::*;
use open_deveco_core::DeviceState;

use crate::controls::{hint_tooltip, item_background, lucide_icon, secondary_icon_button};
use crate::i18n::tr;
use crate::icons::Lucide;
use crate::store;

use super::{tool_window, window_title_bar};

pub(crate) fn open_online_manager() {
    tools::select(tools::Tab::Online);
    store::open_device_window();
}
pub(crate) fn open_local_manager() {
    tools::select(tools::Tab::Local);
    store::open_device_window();
}
pub(crate) fn open_files() {
    store::select_right_stripe_tab(store::RightPanelTab::DeviceFiles);
}
pub(crate) fn open_mirror() {
    store::select_bottom_stripe_tab(store::BottomTab::ScreenMirroring);
}
pub(crate) fn files_panel() -> impl IntoElement {
    tools::files_panel()
}
pub(crate) fn mirror_panel() -> impl IntoElement {
    tools::mirror_panel()
}
pub(crate) fn clear_tools() {
    tools::close();
}

pub(crate) fn dialog_open() -> bool {
    tools::dialog_open() || (store::show_device_window() && local::is_open())
}

pub fn device_window() -> impl IntoElement {
    tool_window(
        "open-deveco-device-manager",
        WindowKind::Normal,
        (960.0, 620.0),
        tr_string_title(),
        store::show_device_window,
        store::set_device_window_open,
        device_window_content,
    )
}

fn tr_string_title() -> impl Fn() -> String + Copy + 'static {
    crate::i18n::tr_string("panels.device_title")
}

fn device_window_content() -> impl IntoElement {
    super::track_tool_focus("tabs.device");
    super::dismiss_inline_on_escape(|| {
        if !dialog_open() {
            store::set_device_window_open(false);
        }
    });
    // Keep the wizard and extended controls outside the disabled background.
    // The manager owns its dialog depth independently of the project page.
    let manager = super::project_page()
        .flex_col()
        .child(window_title_bar(
            Lucide::Smartphone,
            tr("panels.device_title"),
            None,
        ))
        .child(local::tabs())
        .child(tools::content());
    view()
        .flex_1()
        .w_full()
        .h_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .bg(move || theme().background)
        .text_color(move || theme().foreground)
        .child(manager)
        .child(local::dialog())
        .child(local::controls_dialog())
}

fn online() -> impl IntoElement {
    view()
        .child(tools::network())
        .flex_1()
        .min_h(px(0.))
        .w_full()
        .flex_col()
        .child(
            view()
                .w_full()
                .px_3()
                .py_2()
                .flex_shrink_0()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .bg(move || theme().sidebar)
                .border_b_1()
                .border_color(move || theme().border)
                .child(
                    text(store::device_summary)
                        .min_w(px(0.))
                        .tooltip(hint_tooltip(store::device_summary))
                        .flex_1()
                        .truncate()
                        .text_size(px(12.5))
                        .line_height(LineHeight::Normal)
                        .text_color(move || theme().foreground),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_1p5()
                        .child(
                            secondary_icon_button(
                                || {
                                    if store::devices_refreshing() {
                                        Lucide::LoaderCircle
                                    } else {
                                        Lucide::RefreshCw
                                    }
                                },
                                tr("panels.refresh_devices"),
                                store::refresh_devices,
                            )
                            .disabled(store::devices_refreshing),
                        )
                        .child(secondary_icon_button(
                            || {
                                if store::hilog_running() {
                                    Lucide::Square
                                } else {
                                    Lucide::Play
                                }
                            },
                            move || -> SharedString {
                                if store::hilog_running() {
                                    nsh_core::t!("panels.hilog_stop").into()
                                } else {
                                    nsh_core::t!("panels.hilog_start").into()
                                }
                            },
                            store::toggle_hilog,
                        ))
                        .child(secondary_icon_button(
                            store::BottomTab::HiLog.icon(),
                            tr("panels.open_hilog"),
                            store::focus_hilog_panel,
                        )),
                ),
        )
        .child(
            view()
                .w_full()
                .h(px(32.))
                .flex_shrink_0()
                .flex_row()
                .items_center()
                .px_4()
                .border_b_1()
                .border_color(|| theme().border)
                .bg(|| theme().card)
                .child(
                    text(tr("panels.device_name"))
                        .flex_1()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(|| theme().muted_foreground),
                )
                .child(
                    text(tr("panels.device_status"))
                        .w(px(140.))
                        .text_size(px(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(|| theme().muted_foreground),
                ),
        )
        .child(
            scroll().flex_1().w_full().min_h(px(0.)).child(
                view()
                    .w_full()
                    .flex_col()
                    .child(when(
                        || store::devices().is_empty(),
                        || {
                            text(tr("panels.device_none"))
                                .p_4()
                                .text_size(px(13.))
                                .text_color(|| theme().muted_foreground)
                        },
                    ))
                    .child(each(
                        store::devices,
                        |d| d.id.clone(),
                        |item, _| {
                            let id = item.get_untracked().id;
                            let selected = move || {
                                store::selected_device_id().as_deref()
                                    == Some(item.get().id.as_str())
                            };
                            let label =
                                move || item.with(|dev| store::device_label(&dev.name, &dev.id));
                            let status = move || {
                                item.with(|dev| match dev.state {
                                    DeviceState::Online => {
                                        ("panels.device_online", crate::icons::Tone::Success)
                                    }
                                    DeviceState::Offline => {
                                        ("panels.device_offline", crate::icons::Tone::Neutral)
                                    }
                                    DeviceState::Unauthorized => {
                                        ("panels.device_unauthorized", crate::icons::Tone::Warning)
                                    }
                                })
                            };
                            nsh_base::button()
                                .selected(selected)
                                .disabled(move || item.get().state != DeviceState::Online)
                                .on_press(move || store::select_device(id.clone()))
                                .w_full()
                                .h(px(40.))
                                .px_4()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .border_b_1()
                                .border_color(|| theme().border)
                                .bg(move || item_background(selected(), false))
                                .hover(|s| s.bg(move || item_background(selected(), true)))
                                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                                .child(lucide_icon(Lucide::Smartphone, 16., || {
                                    color(theme().muted_foreground)
                                }))
                                .child(
                                    text(label)
                                        .flex_1()
                                        .min_w(px(0.))
                                        .truncate()
                                        .text_size(px(13.))
                                        .text_color(|| theme().foreground)
                                        .tooltip(hint_tooltip(label)),
                                )
                                .child(
                                    view()
                                        .w(px(140.))
                                        .flex_row()
                                        .gap_2()
                                        .items_center()
                                        .child(
                                            view()
                                                .w(px(7.))
                                                .h(px(7.))
                                                .rounded_full()
                                                .bg(move || status().1.color()),
                                        )
                                        .child(
                                            text(move || tr(status().0)())
                                                .flex_1()
                                                .min_w(px(0.))
                                                .truncate()
                                                .text_size(px(12.5))
                                                .text_color(|| theme().foreground),
                                        )
                                        .child(when(selected, || {
                                            lucide_icon(Lucide::Check, 15., || color(theme().ring))
                                        })),
                                )
                        },
                    )),
            ),
        )
}
