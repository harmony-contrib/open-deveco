//! 独立设备管理窗口（HDC 设备枚举、状态查看、目标切换与 HiLog 快捷联动）。

use nsh_base::theme;
use nsh_core::LineHeight;
use nsh_core::desktop::WindowKind;
use nsh_core::prelude::*;
use open_deveco_core::DeviceState;

use crate::controls::secondary_icon_button;
use crate::i18n::tr;
use crate::icons::Lucide;
use crate::store;

use super::{tool_window, window_title_bar};

pub fn device_window() -> impl IntoElement {
    tool_window(
        "open-deveco-device-manager",
        WindowKind::Normal,
        (740.0, 500.0),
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
    view()
        .flex_1()
        .w_full()
        .h_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .bg(move || theme().background)
        .text_color(move || theme().foreground)
        .child(window_title_bar(Lucide::Cpu, tr("panels.device_title"), None))
        .child(
            view()
                .w_full()
                .px_3()
                .py_2p5()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .bg(move || theme().card)
                .border_b_1()
                .border_color(move || theme().border)
                .child(
                    text(store::device_summary)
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
                        .child(secondary_icon_button(
                            Lucide::RefreshCw,
                            tr("panels.refresh_devices"),
                            store::refresh_devices,
                        ))
                        .child(secondary_icon_button(
                            Lucide::Activity,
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
                            Lucide::ListTree,
                            tr("panels.open_hilog"),
                            store::focus_hilog_panel,
                        )),
                ),
        )
        .child(
            scroll()
                .flex_1()
                .w_full()
                .min_h(px(0.0))
                .child(
                    view()
                        .w_full()
                        .p_3()
                        .flex_col()
                        .gap_2()
                        .child(when(
                            move || store::devices().is_empty(),
                            || {
                                text(tr("panels.device_none"))
                                    .text_size(px(12.5))
                                    .line_height(LineHeight::Normal)
                                    .text_color(move || theme().muted_foreground)
                            },
                        ))
                        .child(each(
                            store::devices,
                            |d| d.id.clone(),
                            |item, _| {
                                let dev = item.get_untracked();
                                let id_match = dev.id.clone();
                                let id_press = dev.id.clone();
                                let state_key = match dev.state {
                                    DeviceState::Online => "panels.device_online",
                                    DeviceState::Offline => "panels.device_offline",
                                    DeviceState::Unauthorized => "panels.device_unauthorized",
                                };
                                let dev_id_display = dev.id.clone();
                                let selected = computed(move || {
                                    store::selected_device_id().as_deref() == Some(id_match.as_str())
                                });
                                nsh_base::button()
                                    .selected(move || selected.get())
                                    .focus_visible(|s| {
                                        s.outline(px(2.0)).outline_color(move || theme().ring)
                                    })
                                    .on_press(move || store::select_device(id_press.clone()))
                                    .w_full()
                                    .min_w(px(0.0))
                                    .p_3()
                                    .rounded(move || theme().radius)
                                    .bg(move || {
                                        if selected.get() {
                                            theme().sidebar_primary
                                        } else {
                                            theme().card
                                        }
                                    })
                                    .border_1()
                                    .border_color(move || {
                                        if selected.get() { theme().ring } else { theme().border }
                                    })
                                    .hover(|s| {
                                        s.bg(move || {
                                            if selected.get() {
                                                theme().sidebar_primary
                                            } else {
                                                theme().accent
                                            }
                                        })
                                    })
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(
                                        view()
                                            .flex_1()
                                            .min_w(px(0.0))
                                            .flex_col()
                                            .gap_0p5()
                                            .child(
                                                text(dev.name.clone())
                                                    .w_full()
                                                    .truncate()
                                                    .text_size(px(13.0))
                                                    .line_height(LineHeight::Normal)
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(move || {
                                                        if selected.get() {
                                                            theme().sidebar_primary_foreground
                                                        } else {
                                                            theme().foreground
                                                        }
                                                    }),
                                            )
                                            .child(
                                                text(dev_id_display)
                                                    .w_full()
                                                    .truncate()
                                                    .text_size(px(11.5))
                                                    .line_height(LineHeight::Normal)
                                                    .text_color(move || {
                                                        if selected.get() {
                                                            theme().sidebar_primary_foreground
                                                        } else {
                                                            theme().muted_foreground
                                                        }
                                                    }),
                                            ),
                                    )
                                    .child(
                                        text(tr(state_key))
                                            .text_size(px(11.5))
                                            .line_height(LineHeight::Normal)
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(move || {
                                                if selected.get() {
                                                    theme().sidebar_primary_foreground
                                                } else {
                                                    theme().foreground
                                                }
                                            }),
                                    )
                            },
                        )),
                ),
        )
}
