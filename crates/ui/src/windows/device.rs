//! 独立设备管理窗口，提供在线目标切换、HiLog 和本地模拟器管理。

mod local;
mod tools;

use nsh_base::theme;
use nsh_core::LineHeight;
use nsh_core::desktop::WindowKind;
use nsh_core::prelude::*;
use open_deveco_core::DeviceState;

use crate::controls::{
    context_menu_action, hint_tooltip, item_background, lucide_icon, secondary_icon_button,
    with_context_menu,
};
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
pub(crate) fn open_apps_for(id: String) {
    store::select_device(id);
    tools::select(tools::Tab::Applications);
    store::open_device_window();
}
pub(crate) fn install_for(id: String) {
    store::select_device(id);
    tools::select(tools::Tab::Applications);
    store::open_device_window();
    tools::start_install();
}
pub(crate) fn screenshot_for(id: String) {
    tools::screenshot_for(id);
}
pub(crate) fn action_icon(action: store::DeviceAction) -> Lucide {
    use store::DeviceAction;
    match action {
        DeviceAction::HiLog => store::BottomTab::HiLog.icon(),
        DeviceAction::Shell => store::BottomTab::Terminal.icon(),
        DeviceAction::Files => store::RightPanelTab::DeviceFiles.icon(),
        DeviceAction::Mirror => store::BottomTab::ScreenMirroring.icon(),
        DeviceAction::Inspector => store::BottomTab::Inspector.icon(),
        DeviceAction::Profiler => store::BottomTab::Profiler.icon(),
        DeviceAction::Apps => Lucide::AppWindow,
        DeviceAction::Install => Lucide::PackagePlus,
        DeviceAction::Screenshot => Lucide::Camera,
        DeviceAction::Reconnect => Lucide::Plug,
        DeviceAction::Reboot => Lucide::RotateCcw,
    }
}
fn action_enabled(action: store::DeviceAction, ready: bool, online: bool) -> bool {
    match action {
        store::DeviceAction::Reconnect => ready,
        _ => online && ready,
    }
}
pub(crate) fn actions() -> impl Iterator<Item = store::DeviceAction> {
    store::DeviceAction::ALL
        .into_iter()
        .filter(|action| cfg!(feature = "terminal") || *action != store::DeviceAction::Shell)
}
pub(crate) fn action_button(
    action: store::DeviceAction,
    test_id: String,
    ready: impl Fn() -> bool + Copy + 'static,
    online: impl Fn() -> bool + Copy + 'static,
    target: impl Fn() -> String + 'static,
) -> AnyElement {
    crate::controls::icon_button(
        action_icon(action),
        tr(action.key()),
        || false,
        move || {
            let id = target();
            if !id.is_empty() {
                store::device_action(id, action);
            }
        },
    )
    .test_id(&test_id)
    .w(px(22.))
    .h(px(22.))
    .disabled(move || !action_enabled(action, ready(), online()))
    .into_element()
}
pub(crate) fn action_menu_item(
    action: store::DeviceAction,
    ready: impl Fn() -> bool + Copy + 'static,
    online: impl Fn() -> bool + Copy + 'static,
    target: impl Fn() -> String + 'static,
) -> AnyElement {
    context_menu_action(
        Some(action_icon(action)),
        tr(action.key()),
        None,
        move || !action_enabled(action, ready(), online()),
        move || {
            let id = target();
            if !id.is_empty() {
                store::device_action(id, action);
            }
        },
    )
    .into_element()
}
pub(crate) fn action_menu_items(
    id: String,
    ready: impl Fn() -> bool + Copy + 'static,
    online: impl Fn() -> bool + Copy + 'static,
) -> Vec<AnyElement> {
    actions()
        .map(|action| {
            let target = id.clone();
            action_menu_item(action, ready, online, move || target.clone())
        })
        .collect()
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
pub(crate) fn simulator_panel() -> impl IntoElement {
    tools::simulator_panel()
}
pub(crate) fn clear_tools() {
    retain_hardware(&[]);
    tools::close();
}

pub(crate) fn dialog_open() -> bool {
    tools::dialog_open() || (store::show_device_window() && local::is_open())
}

pub fn device_window() -> impl IntoElement {
    tool_window(
        "open-deveco-device-manager",
        WindowKind::Normal,
        (1200.0, 736.0),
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
    effect(|| {
        let devices = store::devices();
        untracked(|| retain_hardware(&devices));
    });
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
            crate::icons::DEVICE_MANAGER_ICON,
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

#[derive(Clone, Default)]
struct Reading {
    task: Option<open_deveco_core::TaskContext>,
    details: Option<open_deveco_core::DeviceHardware>,
    error: String,
}
type Hardware = std::collections::BTreeMap<String, Reading>;
fn hardware() -> Signal<Hardware> {
    crate::projects::local::<Hardware>()
}

// Keep readings across tab switches. Dropping the row (or closing the window)
// must invalidate any outstanding reply even if the same serial returns.
fn retain_hardware(devices: &[open_deveco_core::DeviceInfo]) {
    let online = |id: &str| {
        devices
            .iter()
            .any(|d| d.id == id && d.state == DeviceState::Online)
    };
    if hardware().with_untracked(|map| map.keys().any(|id| !online(id))) {
        hardware().update(|map| {
            map.retain(|id, row| {
                if online(id) {
                    return true;
                }
                if let Some(task) = &row.task {
                    task.cancel();
                }
                false
            })
        })
    }
}

fn read_hardware(id: String) {
    let service = crate::services::app_services().device;
    let tc = store::current_toolchain();
    let task = open_deveco_core::TaskContext::default();
    hardware().update(|map| {
        let row = map.entry(id.clone()).or_default();
        row.task = Some(task.clone());
        row.error.clear();
    });
    let target = id.clone();
    crate::plugins::background_task(
        move |_| {
            service.configure_toolchain(&tc);
            service.device_hardware(&target).map_err(|e| e.to_string())
        },
        move |result| {
            if task.cancelled() {
                return;
            }
            hardware().update(|map| {
                let Some(row) = map.get_mut(&id) else {
                    return;
                };
                row.task = None;
                match result {
                    Ok(details) => row.details = Some(details),
                    Err(error) => {
                        row.details = None;
                        row.error = error;
                    }
                }
            });
        },
    );
}

fn spec_cell(value: impl Fn() -> String + Copy + 'static, width: f32) -> impl IntoElement {
    text(value)
        .w(px(width))
        .truncate()
        .text_size(px(12.))
        .tooltip(hint_tooltip(move || SharedString::from(value())))
}

// Match the row cells to the header and reserve name space in the 740 pt dialog.
const MODEL_WIDTH: f32 = 96.;
const API_WIDTH: f32 = 36.;
const ABI_WIDTH: f32 = 80.;
const RESOLUTION_WIDTH: f32 = 92.;
const STATUS_WIDTH: f32 = 110.;
const ACTIONS_WIDTH: f32 = 300.;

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
                        .min_w(px(0.))
                        .truncate()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(|| theme().muted_foreground),
                )
                .gap_2()
                .child(spec_cell(
                    crate::i18n::tr_string("device_tools.model"),
                    MODEL_WIDTH,
                ))
                .child(spec_cell(|| "API".into(), API_WIDTH))
                .child(spec_cell(|| "ABI".into(), ABI_WIDTH))
                .child(spec_cell(
                    crate::i18n::tr_string("profiles.resolution"),
                    RESOLUTION_WIDTH,
                ))
                .child(
                    text(tr("panels.device_status"))
                        .w(px(STATUS_WIDTH))
                        .truncate()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(|| theme().muted_foreground),
                )
                .child(view().w(px(ACTIONS_WIDTH))),
        )
        .child(
            scroll().flex_1().w_full().min_h(px(0.)).child(
                view()
                    .w_full()
                    .flex_col()
                    .child(when(
                        || store::devices().is_empty(),
                        || {
                            text(store::device_list_placeholder)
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
                            let offline = move || item.get().state != DeviceState::Online;
                            let pending = move || {
                                hardware().with(|h| {
                                    h.get(&item.get().id).is_some_and(|row| row.task.is_some())
                                })
                            };
                            let error = move || {
                                hardware().with(|h| {
                                    h.get(&item.get().id)
                                        .map(|row| row.error.clone())
                                        .unwrap_or_default()
                                })
                            };
                            let fetch = move || {
                                if !pending() && !offline() {
                                    read_hardware(item.get_untracked().id);
                                }
                            };
                            let value =
                                move |f: fn(&open_deveco_core::DeviceHardware) -> String| {
                                    move || {
                                        hardware().with(|h| {
                                            h.get(&item.get().id)
                                                .and_then(|row| row.details.as_ref())
                                                .map(f)
                                                .filter(|s| !s.is_empty())
                                                .unwrap_or_else(|| "—".into())
                                        })
                                    }
                                };
                            let online = move || item.get().state == DeviceState::Online;
                            let ready = || true;
                            let menu_id = id.clone();
                            let select_id = id.clone();
                            let shortcuts = view()
                                .flex_row()
                                .w(px(ACTIONS_WIDTH))
                                .items_center()
                                .gap_0p5()
                                .child(
                                    crate::controls::icon_button(
                                        Lucide::Info,
                                        tr("device_tools.specs"),
                                        pending,
                                        fetch,
                                    )
                                    .test_id(&format!("device_tools.specs-{id}"))
                                    .w(px(22.))
                                    .h(px(22.))
                                    .disabled(move || offline() || pending()),
                                )
                                .children(actions().map(|action| {
                                    let target = id.clone();
                                    action_button(
                                        action,
                                        format!("{}-{}", action.test_key(), id),
                                        ready,
                                        online,
                                        move || target.clone(),
                                    )
                                }));
                            let row_view = view()
                                .test_id(&format!("device.row-{id}"))
                                .flex_col()
                                .w_full()
                                .child(
                                    view()
                                        .w_full()
                                        .flex_row()
                                        .gap_2()
                                        .px_4()
                                        .items_center()
                                        .border_b_1()
                                        .border_color(|| theme().border)
                                        .child(
                                            nsh_base::button()
                                                .selected(selected)
                                                .disabled(move || {
                                                    item.get().state != DeviceState::Online
                                                })
                                                .on_press(move || {
                                                    store::select_device(select_id.clone())
                                                })
                                                .flex_1()
                                                .min_w(px(0.))
                                                .h(px(52.))
                                                .flex_row()
                                                .items_center()
                                                .gap_2()
                                                .bg(move || item_background(selected(), false))
                                                .hover(|s| {
                                                    s.bg(move || item_background(selected(), true))
                                                })
                                                .focus_visible(|s| {
                                                    s.outline(px(2.)).outline_color(|| theme().ring)
                                                })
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
                                                .child(spec_cell(
                                                    value(|h| h.model.clone()),
                                                    MODEL_WIDTH,
                                                ))
                                                .child(spec_cell(
                                                    value(|h| {
                                                        h.api
                                                            .map(|n| n.to_string())
                                                            .unwrap_or_default()
                                                    }),
                                                    API_WIDTH,
                                                ))
                                                .child(spec_cell(
                                                    value(|h| h.abi.clone()),
                                                    ABI_WIDTH,
                                                ))
                                                .child(spec_cell(
                                                    value(|h| {
                                                        h.resolution
                                                            .map(|(w, h)| format!("{w} × {h}"))
                                                            .unwrap_or_default()
                                                    }),
                                                    RESOLUTION_WIDTH,
                                                ))
                                                .child(
                                                    view()
                                                        .w(px(STATUS_WIDTH))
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
                                                            lucide_icon(Lucide::Check, 15., || {
                                                                color(theme().ring)
                                                            })
                                                        })),
                                                ),
                                        )
                                        .child(shortcuts),
                                )
                                .child(when(
                                    move || !error().is_empty(),
                                    move || {
                                        text(error)
                                            .text_size(px(12.))
                                            .text_color(|| theme().destructive)
                                            .px_4()
                                    },
                                ));
                            with_context_menu(row_view, action_menu_items(menu_id, ready, online))
                        },
                    )),
            ),
        )
}
