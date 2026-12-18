//! Physical device tools. A page switch, a new device or a closed manager
//! invalidates outstanding HDC replies and releases the mirroring receiver.
mod browser;
mod screen;
#[cfg(test)]
mod tests;

use crate::{
    controls::{
        config_menu, icon_button, menu_action, modal_backdrop, modal_shell, primary_button,
        secondary_button, text_field,
    },
    i18n::{tr, tr_string},
    icons::Lucide,
    plugins::background_task,
    services::app_services,
    store,
};
use nsh_base::theme;
use nsh_core::{file_dialog::SaveDialog, prelude::*};
use open_deveco_core::{CoreResult, DeviceService, DeviceState};
use std::{path::PathBuf, time::Duration};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Tab {
    #[default]
    Online,
    Local,
    Files,
    Applications,
    Mirror,
}
#[derive(Clone)]
enum Confirm {
    Restart,
    Wireless(u16),
    Delete(String),
    App(Action, String),
    NewFolder(String),
}
#[derive(Clone, Copy)]
enum Action {
    Stop,
    Cache,
    Data,
    Uninstall,
}
impl Action {
    fn key(self) -> &'static str {
        match self {
            Action::Stop => "device_tools.stop",
            Action::Cache => "device_tools.cache",
            Action::Data => "device_tools.data",
            Action::Uninstall => "device_tools.uninstall",
        }
    }
}
#[derive(Clone, Default)]
struct Manager {
    tab: Tab,
    device: String,
    epoch: u64,
    busy: bool,
    message: String,
    address: String,
    pending: Option<Confirm>,
    name: String,
    browser: browser::Browser,
    apps: Vec<String>,
    search: String,
    mirror: screen::Mirror,
}
fn state() -> Signal<Manager> {
    global::<Manager>()
}
pub(super) fn tab() -> Tab {
    if store::emulator::local() {
        Tab::Local
    } else {
        state().with(|s| s.tab)
    }
}
fn busy() -> bool {
    state().with(|s| s.busy)
}
fn id() -> String {
    store::selected_device_id().unwrap_or_default()
}
fn unavailable() -> bool {
    let selected = id();
    selected.is_empty() || state().with(|s| s.busy || s.device != selected)
}
fn message(msg: impl ToString) {
    state().update(|s| s.message = msg.to_string());
}
fn row() -> View {
    view().flex_row().items_center().gap_2().min_w(px(0.))
}
fn bar() -> View {
    row()
        .w_full()
        .flex_wrap()
        .px_3()
        .py_1()
        .flex_shrink_0()
        .bg(|| theme().sidebar)
        .border_b_1()
        .border_color(|| theme().border)
}

fn run<T: Send + 'static>(
    job: impl FnOnce(&dyn DeviceService, &str) -> CoreResult<T> + Send + 'static,
    finish: impl FnOnce(T) + 'static,
) {
    if busy() {
        return;
    }
    let service = app_services().device;
    let target = id();
    let toolchain = store::current_toolchain();
    let epoch = state().with_untracked(|s| s.epoch);
    state().update(|s| {
        s.busy = true;
        s.message.clear();
    });
    background_task(
        move |_| {
            service.configure_toolchain(&toolchain);
            job(&*service, &target).map_err(|e| e.to_string())
        },
        move |res| {
            if state().with_untracked(|s| s.epoch) != epoch {
                return;
            }
            if tab() != Tab::Online && state().with_untracked(|s| s.device != id()) {
                sync();
                return;
            }
            state().update(|s| s.busy = false);
            match res {
                Ok(value) => finish(value),
                Err(e) => message(e),
            }
        },
    );
}
fn saved(path: PathBuf) {
    message(format!(
        "{} · {}",
        nsh_core::t!("device_tools.saved"),
        path.display()
    ));
}
fn save_as(name: String, finish: impl FnOnce(PathBuf) + 'static) {
    let epoch = state().with_untracked(|s| s.epoch);
    let target = id();
    spawn(async move {
        match pick_save_path(
            SaveDialog::new()
                .file_name(name)
                .title(nsh_core::t!("device_tools.save")),
        )
        .await
        {
            Ok(Some(file)) if id() == target && state().with_untracked(|s| s.epoch) == epoch => {
                finish(file)
            }
            Err(e) => message(e),
            _ => {}
        }
    });
}

pub(crate) fn close() {
    state().update(|s| {
        *s = Manager {
            epoch: s.epoch + 1,
            ..Default::default()
        }
    });
}

pub(super) fn select(page: Tab) {
    store::emulator::select_local(page == Tab::Local);
    let device = id();
    state().update(|s| {
        *s = Manager {
            epoch: s.epoch + 1,
            device,
            tab: if page == Tab::Local {
                Tab::Online
            } else {
                page
            },
            address: s.address.clone(),
            ..Default::default()
        }
    });
    if !unavailable() {
        match page {
            Tab::Files => browser::root("/".into()),
            Tab::Applications => apps(),
            _ => {}
        }
    }
}
fn sync() {
    let selected = id();
    if state().with_untracked(|s| s.device != selected) {
        match tab() {
            Tab::Online => state().update(|s| {
                s.device = selected;
                s.pending = None;
            }),
            Tab::Local => {}
            page => select(page),
        }
    }
    if tab() == Tab::Mirror {
        screen::poll();
    }
}
pub(super) fn content() -> impl IntoElement {
    let _timer = set_interval(Duration::from_millis(150), sync);
    view()
        .flex_1()
        .min_h(px(0.))
        .w_full()
        .flex_col()
        .child(when(
            || matches!(tab(), Tab::Files | Tab::Mirror | Tab::Applications),
            || {
                bar()
                    .child(config_menu(
                        Lucide::Smartphone,
                        || {
                            let current = id();
                            store::devices()
                                .iter()
                                .find(|d| d.id == current)
                                .map(|d| store::device_label(&d.name, &d.id))
                                .unwrap_or_else(|| nsh_core::t!("status.no_hdc_device").into())
                        },
                        || px(340.),
                        vec![
                            dynamic(|| {
                                store::devices()
                                    .into_iter()
                                    .filter(|d| d.state == DeviceState::Online)
                                    .map(|d| {
                                        let label = store::device_label(&d.name, &d.id);
                                        menu_action(label, move || {
                                            store::select_device(d.id.clone());
                                            select(tab());
                                        })
                                        .into_element()
                                    })
                                    .collect::<Vec<_>>()
                            })
                            .into_element(),
                        ],
                    ))
                    .child(
                        icon_button(
                            Lucide::RefreshCw,
                            tr("panels.refresh_devices"),
                            || false,
                            store::refresh_devices,
                        )
                        .disabled(store::devices_refreshing),
                    )
                    .child(when(|| tab() == Tab::Files, browser::toolbar))
                    .child(when(
                        || tab() == Tab::Applications,
                        || {
                            row()
                                .child(
                                    text_field()
                                        .w(px(224.))
                                        .test_id("apps.search")
                                        .placeholder(tr_string("device_tools.search"))
                                        .on_change(|v: &str| {
                                            state().update(|s| s.search = v.to_lowercase())
                                        }),
                                )
                                .child(
                                    secondary_button(tr("device_tools.sync"), apps)
                                        .disabled(unavailable),
                                )
                        },
                    ))
                    .child(when(|| tab() == Tab::Mirror, screen::toolbar))
            },
        ))
        .child(when(|| tab() == Tab::Online, super::online))
        .child(when(|| tab() == Tab::Local, super::local::list))
        .child(when(|| tab() == Tab::Files, browser::body))
        .child(when(|| tab() == Tab::Applications, app_list))
        .child(when(|| tab() == Tab::Mirror, screen::canvas))
        .child(when(
            || busy() || state().with(|s| !s.message.is_empty()),
            || {
                let label = || {
                    if busy() {
                        nsh_core::t!("device_tools.working")
                    } else {
                        state().with(|s| s.message.clone())
                    }
                };
                text(label)
                    .w_full()
                    .truncate()
                    .px_3()
                    .py_1()
                    .text_size(px(12.))
                    .bg(|| theme().sidebar)
                    .tooltip(nsh_base::tooltip().child(text(label)))
            },
        ))
        .child(when(|| state().with(|s| s.pending.is_some()), dialog))
}
fn connect() {
    let addr = state().with_untracked(|s| s.address.trim().to_string());
    run(
        move |d, _| d.connect_remote_device(&addr).map(|_| addr),
        |addr| {
            store::select_device(addr);
            store::refresh_devices();
        },
    );
}
fn disconnect() {
    let addr = id();
    run(
        move |d, _| d.disconnect_remote_device(&addr),
        |_| store::refresh_devices(),
    )
}
pub(super) fn network() -> impl IntoElement {
    bar()
        .child(
            text_field()
                .w(px(180.))
                .test_id("devices.address")
                .value(|| state().with(|s| s.address.clone()))
                .placeholder(tr_string("device_tools.address"))
                .on_change(|v: &str| state().update(|s| s.address = v.into()))
                .on_submit(|_: &str| connect()),
        )
        .child(
            primary_button(tr("device_tools.connect"), connect)
                .test_id("devices.connect")
                .disabled(|| busy() || state().with(|s| s.address.trim().is_empty())),
        )
        .child(
            secondary_button(tr("device_tools.disconnect"), disconnect)
                .disabled(|| busy() || id().parse::<std::net::SocketAddr>().is_err()),
        )
        .child(
            secondary_button(tr("device_tools.wireless"), || {
                let addr = state().with_untracked(|s| s.address.trim().to_string());
                let port = if addr.is_empty() {
                    Some(5555)
                } else {
                    addr.rsplit(':')
                        .next()
                        .and_then(|p| p.parse::<u16>().ok())
                        .filter(|p| *p != 0)
                };
                if let Some(p) = port {
                    ask(Confirm::Wireless(p));
                } else {
                    message(nsh_core::t!("device_tools.address"));
                }
            })
            .disabled(unavailable),
        )
        .child(
            secondary_button(tr("device_tools.restart"), || ask(Confirm::Restart)).disabled(busy),
        )
}
fn apps() {
    if unavailable() {
        return;
    }
    run(
        |d, id| d.list_installed_bundles(id),
        |values| state().update(|s| s.apps = values),
    )
}
fn app_list() -> impl IntoElement {
    let visible = computed(|| {
        state().with(|s| {
            s.apps
                .iter()
                .filter(|a| a.to_lowercase().contains(&s.search))
                .cloned()
                .collect::<Vec<_>>()
        })
    });
    scroll().flex_1().w_full().min_h(px(0.)).child(
        view()
            .w_full()
            .flex_col()
            .child(when(
                move || !busy() && visible.with(Vec::is_empty),
                || text(tr("device_tools.empty")).p_3().text_size(px(13.)),
            ))
            .child(each(
                move || visible.get(),
                String::clone,
                |item, _| {
                    let mut line = row()
                        .h(px(38.))
                        .w_full()
                        .px_3()
                        .border_b_1()
                        .border_color(|| theme().border);
                    line = line.child(
                        text(move || item.get())
                            .text_size(px(13.))
                            .truncate()
                            .min_w(px(0.))
                            .flex_1()
                            .tooltip(nsh_base::tooltip().child(text(move || item.get()))),
                    );
                    for action in [Action::Stop, Action::Cache, Action::Data, Action::Uninstall] {
                        line = line.child(
                            secondary_button(tr(action.key()), move || {
                                ask(Confirm::App(action, item.get_untracked()))
                            })
                            .test_id(&format!("{}-{}", action.key(), item.get_untracked()))
                            .disabled(unavailable),
                        );
                    }
                    line
                },
            )),
    )
}

fn ask(question: Confirm) {
    if busy() {
        return;
    }
    state().update(|s| {
        s.pending = Some(question);
        s.name.clear();
    });
}
fn dismiss() {
    state().update(|s| s.pending = None);
}
fn confirm() {
    if state().with_untracked(|s| s.device != id()) {
        dismiss();
        return;
    }
    let (question, name) = state().with_untracked(|s| (s.pending.clone(), s.name.clone()));
    dismiss();
    match question {
        Some(Confirm::Restart) => run(|d, _| d.restart_hdc(), |_| store::refresh_devices()),
        Some(Confirm::Wireless(port)) => run(
            move |d, id| d.enable_wireless_debugging(id, port),
            |_| store::refresh_devices(),
        ),
        Some(Confirm::Delete(path)) => browser::delete(path),
        Some(Confirm::NewFolder(parent)) => browser::mkdir(parent, name),
        Some(Confirm::App(action, bundle)) => run(
            move |d, id| match action {
                Action::Stop => d.force_stop_bundle(id, &bundle),
                Action::Cache | Action::Data => {
                    d.clean_bundle_data(id, &bundle, matches!(action, Action::Cache))
                }
                Action::Uninstall => d.uninstall_bundle(id, &bundle),
            },
            move |_| {
                message(nsh_core::t!("device_tools.done"));
                if matches!(action, Action::Uninstall) {
                    apps();
                }
            },
        ),
        None => {}
    }
}
fn dialog() -> impl IntoElement {
    crate::modals::dismiss_on_escape(dismiss);
    let pending = state().with_untracked(|s| s.pending.clone());
    let folder = matches!(pending, Some(Confirm::NewFolder(_)));
    let (key, target) = match pending {
        Some(Confirm::Delete(path)) => ("device_tools.delete", path),
        Some(Confirm::NewFolder(p)) => ("device_tools.mkdir", p),
        Some(Confirm::App(a, b)) => (a.key(), b),
        Some(Confirm::Wireless(port)) => ("device_tools.enable_warning", port.to_string()),
        _ => ("device_tools.restart_warning", String::new()),
    };
    let disabled = move || folder && state().with(|s| !browser::valid_name(&s.name));
    modal_backdrop(
        modal_shell(440.)
            .child(
                text(tr(key))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(15.)),
            )
            .child(text(format!("{}  {target}", id())).text_size(px(13.)))
            .child(when(
                move || folder,
                move || {
                    text_field()
                        .test_id("folder.name")
                        .auto_focus(true)
                        .placeholder(tr_string("device_tools.folder_name"))
                        .on_change(|s: &str| state().update(|m| m.name = s.into()))
                        .on_submit(move |_: &str| {
                            if !disabled() {
                                confirm()
                            }
                        })
                },
            ))
            .child(when(
                move || !folder,
                || {
                    text(tr("device_tools.confirm"))
                        .text_size(px(12.))
                        .text_color(|| theme().muted_foreground)
                },
            ))
            .child(
                row()
                    .w_full()
                    .justify_end()
                    .child(secondary_button(tr("modals.cancel"), dismiss).test_id("device.cancel"))
                    .child(
                        primary_button(tr("modals.ok"), confirm)
                            .test_id("device.confirm")
                            .disabled(disabled),
                    ),
            ),
    )
}
