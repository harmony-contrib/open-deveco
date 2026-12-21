//! IP Connection. HDC manages the connections, the dialog only remembers
//! successful addresses and displays the device list owned by the workspace.
mod address;
#[cfg(test)]
mod tests;

use super::tool_window;
use crate::{
    controls::{primary_button, secondary_button},
    i18n::{tr, tr_string},
    icons::Lucide,
    modals::dialogs::{dialog_footer, dialog_surface},
    services::app_services,
    store,
};
use nsh_base::theme;
use nsh_core::{desktop::WindowKind, prelude::*};
use open_deveco_core::{CoreError, DeviceInfo, DeviceState};
use std::net::SocketAddr;

#[derive(Clone, Default)]
struct Connection {
    open: bool,
    generation: u64,
    busy: bool,
    address: String,
    recent: Vec<String>,
    error: String,
}

fn state() -> Signal<Connection> {
    crate::projects::local()
}

pub(crate) fn is_open() -> bool {
    state().with(|s| s.open)
}

pub(crate) fn open() {
    if is_open() {
        return;
    }
    let (recent, error) = history();
    state().update(|s| {
        s.open = true;
        s.address.clear();
        s.recent = recent;
        s.error = error;
    });
    store::refresh_devices();
}

fn close() {
    state().update(|s| {
        s.open = false;
        s.generation += 1;
    });
}

// The desktop profile is shared between project windows. Read it again
// before prepending an address, so a stale dialog won't discard newer ones.
// A host without a settings database retains these for its own session.
fn history() -> (Vec<String>, String) {
    match app_services().project.wireless_history() {
        Ok(values) => (values, String::new()),
        Err(error) => {
            let previous = state().with_untracked(|s| s.recent.clone());
            let message = match error {
                CoreError::NotImplemented(_) => String::new(),
                e => e.to_string(),
            };
            (previous, message)
        }
    }
}

pub(super) fn remember(address: &str) {
    let Ok(addr) = address::parse(address) else {
        return;
    };
    let (mut recent, mut error) = history();
    let address = addr.to_string();
    recent.retain(|item| item != &address);
    recent.insert(0, address);
    recent.truncate(12);
    if error.is_empty()
        && let Err(e) = app_services().project.save_wireless_history(&recent)
        && !matches!(e, CoreError::NotImplemented(_))
    {
        error = e.to_string();
    }
    if !error.is_empty() {
        log::warn!("Cannot persist HDC connection history: {error}");
    }
    state().update(|s| {
        s.recent = recent;
        s.error = error;
    });
}

fn busy() -> bool {
    state().with(|s| s.busy) || store::devices_refreshing()
}

fn change(addr: SocketAddr, connect: bool) {
    if busy() || !is_open() {
        return;
    }
    let generation = state().with_untracked(|s| s.generation);
    state().update(|s| {
        s.error.clear();
        s.busy = true;
    });
    let target = addr.to_string();
    let device = app_services().device;
    let toolchain = store::current_toolchain();
    let selected = store::selected_device_id();
    crate::plugins::background_task(
        move |_| {
            device.configure_toolchain(&toolchain);
            if connect {
                device.connect_remote_device(&target)
            } else {
                device.disconnect_remote_device(&target)
            }
            .map_err(|e| e.to_string())
        },
        move |result| {
            let current = state().with_untracked(|s| s.open && s.generation == generation);
            state().update(|s| s.busy = false);
            match result {
                Ok(()) => {
                    if connect {
                        let target = addr.to_string();
                        remember(&target);
                        if current && selected == store::selected_device_id() {
                            store::select_device(target);
                        }
                    }
                    store::refresh_devices();
                }
                Err(message) if current => state().update(|s| s.error = message),
                Err(message) => store::notices::post(
                    store::notices::Level::Error,
                    message,
                    Some(store::notices::Action::Toolchain),
                ),
            }
        },
    );
}

fn connect() {
    if let Ok(addr) = state().with_untracked(|s| address::parse(&s.address)) {
        change(addr, true);
    }
}

fn targets() -> Vec<DeviceInfo> {
    let mut devices = store::devices();
    state().with(|s| {
        devices.retain(|device| {
            device.id.parse::<SocketAddr>().is_ok()
                && ((!device.is_emulator && device.state != DeviceState::Offline)
                    || s.recent.contains(&device.id))
        })
    });
    devices
}

fn row() -> View {
    view()
        .w_full()
        .flex_row()
        .items_center()
        .px_3()
        .gap_2()
        .min_h(px(39.))
}

fn table() -> impl IntoElement {
    let devices = computed(targets);
    view()
        .flex_1()
        .min_h(px(0.))
        .w_full()
        .flex_col()
        .rounded(px(4.))
        .overflow_hidden()
        .border_1()
        .border_color(|| theme().border)
        .child(
            row()
                .bg(|| theme().muted)
                .child(
                    text(tr("panels.device_name"))
                        .flex_1()
                        .min_w(px(0.))
                        .truncate(),
                )
                .child(text(tr("wireless.ip")).flex_1().min_w(px(0.)).truncate())
                .child(
                    text(tr("wireless.status"))
                        .flex_1()
                        .min_w(px(0.))
                        .truncate(),
                )
                .child(text(tr("wireless.operation")).w(px(126.)).truncate()),
        )
        .child(
            scroll().w_full().flex_1().min_h(px(0.)).child(
                view()
                    .w_full()
                    .flex_col()
                    .child(when(
                        move || devices.with(Vec::is_empty),
                        || {
                            view()
                                .w_full()
                                .items_center()
                                .py_5()
                                .child(text(tr("wireless.empty")).test_id("wireless.empty"))
                        },
                    ))
                    .child(each(
                        move || devices.get(),
                        |d| d.id.clone(),
                        |item, _| {
                            let label = move || item.with(|d| d.name.clone());
                            let ip = move || item.with(|d| d.id.clone());
                            let reconnect = move || item.with(|d| d.state == DeviceState::Offline);
                            let status = move || {
                                item.with(|d| {
                                    tr(match d.state {
                                        DeviceState::Online => "panels.device_online",
                                        DeviceState::Offline => "panels.device_offline",
                                        DeviceState::Unauthorized => "panels.device_unauthorized",
                                    })()
                                })
                            };
                            row()
                                .test_id(&format!("wireless.device-{}", ip()))
                                .border_b_1()
                                .border_color(|| theme().border)
                                .child(
                                    text(label)
                                        .flex_1()
                                        .min_w(px(0.))
                                        .truncate()
                                        .tooltip(crate::controls::hint_tooltip(label)),
                                )
                                .child(
                                    text(ip)
                                        .flex_1()
                                        .min_w(px(0.))
                                        .truncate()
                                        .tooltip(crate::controls::hint_tooltip(ip)),
                                )
                                .child(text(status).flex_1().min_w(px(0.)).truncate())
                                .child(
                                    secondary_button(
                                        move || {
                                            tr(if reconnect() {
                                                "wireless.reconnect"
                                            } else {
                                                "device_tools.disconnect"
                                            })()
                                        },
                                        move || {
                                            if let Ok(addr) = ip().parse() {
                                                change(addr, reconnect());
                                            }
                                        },
                                    )
                                    .w(px(126.))
                                    .disabled(busy),
                                )
                        },
                    )),
            ),
        )
}

fn content() -> impl IntoElement {
    let error = || {
        address::validation_error()
            .map(|key| tr(key)())
            .unwrap_or_else(|| state().with(|s| s.error.clone().into()))
    };
    dialog_surface(Lucide::Wifi, "wireless.title")
        .child(
            view()
                .w_full()
                .flex_1()
                .min_h(px(0.))
                .flex_col()
                .px_5()
                .py_3()
                .gap_2()
                .text_size(px(13.))
                .child(
                    view()
                        .w_full()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(text(tr("wireless.label")))
                        .child(address::field())
                        .child(
                            primary_button(
                                || {
                                    tr(if state().with(|s| s.busy) {
                                        "device_tools.working"
                                    } else {
                                        "device_tools.connect"
                                    })()
                                },
                                connect,
                            )
                            .test_id("wireless.connect")
                            .min_w(px(94.))
                            .disabled(|| {
                                busy() || state().with(|s| address::parse(&s.address).is_err())
                            }),
                        ),
                )
                .child(view().min_h(px(22.)).w_full().justify_center().child(when(
                    move || !error().is_empty(),
                    move || {
                        text(error)
                            .test_id("wireless.error")
                            .px_2()
                            .py_0p5()
                            .rounded(px(3.))
                            .bg(|| theme().destructive.opacity(0.10))
                            .text_color(|| theme().destructive)
                            .truncate()
                            .tooltip(crate::controls::hint_tooltip(error))
                    },
                )))
                .child(
                    view()
                        .w_full()
                        .flex_row()
                        .gap_2()
                        .items_center()
                        .child(text(tr("wireless.devices")))
                        .child(view().flex_1().h(px(1.)).bg(|| theme().border)),
                )
                .child(table()),
        )
        .child(
            dialog_footer().child(
                secondary_button(tr("modals.close"), close)
                    .test_id("wireless.close")
                    .min_w(px(72.)),
            ),
        )
}

pub(crate) fn dialog() -> impl IntoElement {
    tool_window(
        "open-deveco-ip-connection",
        WindowKind::Dialog,
        (822., 469.),
        tr_string("wireless.title"),
        is_open,
        |show| {
            if !show {
                close();
            }
        },
        content,
    )
}
