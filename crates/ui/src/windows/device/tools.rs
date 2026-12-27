//! Device Manager and its independent workspace tools share the selected
//! device. Unmounting a tool cancels its replies and releases its resources.
mod browser;
mod screen;
mod simulator;
#[cfg(test)]
mod tests;

use crate::{
    controls::{
        config_menu, hint_tooltip, icon_button, menu_action, modal_backdrop, modal_shell,
        primary_button, secondary_button, text_field,
    },
    i18n::{tr, tr_string},
    icons::Lucide,
    plugins::background_task,
    services::app_services,
    store,
};
use nsh_base::theme;
use nsh_core::{
    file_dialog::{FileFilter, OpenDialog, SaveDialog},
    prelude::*,
};
use open_deveco_core::{BundleDetails, CoreResult, DeviceService, DeviceState, LaunchConfig};
use std::{path::PathBuf, time::Duration};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Tab {
    #[default]
    Online,
    Local,
    Applications,
    Remote,
}
#[derive(Clone)]
enum Confirm {
    Restart,
    Wireless(u16),
    Delete(Vec<String>),
    App(Action, String),
    Install(PathBuf),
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
// Each mounted tool owns a separate reply generation, confirmation and
// busy state. Only the target selected in the IDE is shared.
#[derive(Clone, Default)]
struct Tool<Page> {
    device: String,
    epoch: u64,
    busy: bool,
    message: String,
    pending: Option<Confirm>,
    name: String,
    page: Page,
}

#[derive(Clone, Default)]
struct Manager {
    remote: Option<Vec<open_deveco_core::services::RemoteDevice>>,
    provider_task: open_deveco_core::TaskContext,
    tab: Tab,
    address: String,
    apps: Vec<String>,
    search: String,
    expanded_app: Option<String>,
    inspected: Option<BundleDetails>,
    inspect_error: String,
}

type Main = Tool<Manager>;
type Files = Tool<browser::Browser>;
type Screen = Tool<screen::Mirror>;

fn id() -> String {
    store::selected_device_id().unwrap_or_default()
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

impl<Page: Clone + Default + 'static> Tool<Page> {
    fn state() -> Signal<Self> {
        crate::projects::local::<Self>()
    }
    fn busy() -> bool {
        Self::state().with(|s| s.busy)
    }
    fn unavailable() -> bool {
        let selected = id();
        selected.is_empty() || Self::state().with(|s| s.busy || s.device != selected)
    }
    fn message(msg: impl ToString) {
        Self::state().update(|s| s.message = msg.to_string());
    }
    fn run<T: Send + 'static>(
        job: impl FnOnce(&dyn DeviceService, &str) -> CoreResult<T> + Send + 'static,
        finish: impl FnOnce(T) + 'static,
    ) {
        if Self::busy() {
            return;
        }
        let service = app_services().device;
        let target = id();
        let toolchain = store::current_toolchain();
        let epoch = Self::state().with_untracked(|s| s.epoch);
        Self::state().update(|s| {
            s.busy = true;
            s.message.clear();
        });
        background_task(
            move |_| {
                service.configure_toolchain(&toolchain);
                job(&*service, &target).map_err(|e| e.to_string())
            },
            move |res| {
                if Self::state().with_untracked(|s| s.epoch) != epoch {
                    return;
                }
                Self::state().update(|s| s.busy = false);
                if Self::state().with_untracked(|s| s.device != id()) {
                    return;
                }
                match res {
                    Ok(value) => finish(value),
                    Err(e) => {
                        store::notices::post(
                            store::notices::Level::Error,
                            e.clone(),
                            Some(store::notices::Action::Toolchain),
                        );
                        Self::message(e)
                    }
                }
            },
        );
    }
    fn saved(path: PathBuf) {
        Self::message(format!(
            "{} · {}",
            nsh_core::t!("device_tools.saved"),
            path.display()
        ));
    }
    fn save_as(name: String, finish: impl FnOnce(PathBuf) + 'static) {
        let epoch = Self::state().with_untracked(|s| s.epoch);
        let target = id();
        crate::plugins::app_owner().run(|| {
            spawn(async move {
                match pick_save_path(
                    SaveDialog::new()
                        .file_name(name)
                        .title(nsh_core::t!("device_tools.save")),
                )
                .await
                {
                    Ok(Some(file))
                        if id() == target && Self::state().with_untracked(|s| s.epoch) == epoch =>
                    {
                        finish(file)
                    }
                    Err(e)
                        if id() == target && Self::state().with_untracked(|s| s.epoch) == epoch =>
                    {
                        Self::message(e)
                    }
                    _ => {}
                }
            });
        });
    }

    fn close() {
        Self::state().update(|s| {
            *s = Self {
                epoch: s.epoch + 1,
                ..Default::default()
            }
        });
    }

    fn ask(question: Confirm) {
        if Self::busy() {
            return;
        }
        Self::state().update(|s| {
            s.pending = Some(question);
            s.name.clear();
        });
    }
    fn dismiss() {
        Self::state().update(|s| s.pending = None);
    }
    fn confirm() {
        if Self::state().with_untracked(|s| s.device != id()) {
            Self::dismiss();
            return;
        }
        let (question, name) =
            Self::state().with_untracked(|s| (s.pending.clone(), s.name.clone()));
        Self::dismiss();
        match question {
            Some(Confirm::Restart) => {
                Self::run(|d, _| d.restart_hdc(), |_| store::refresh_devices())
            }
            Some(Confirm::Wireless(port)) => Self::run(
                move |d, id| d.enable_wireless_debugging(id, port),
                |_| store::refresh_devices(),
            ),
            Some(Confirm::Install(file)) => Self::run(
                move |d, id| d.install_package(id, &file),
                |_| Self::message(nsh_core::t!("device_tools.done")),
            ),
            Some(Confirm::Delete(paths)) => browser::delete_many(paths),
            Some(Confirm::NewFolder(parent)) => browser::mkdir(parent, name),
            Some(Confirm::App(action, bundle)) => Self::run(
                move |d, id| match action {
                    Action::Stop => d.force_stop_bundle(id, &bundle),
                    Action::Cache | Action::Data => {
                        d.clean_bundle_data(id, &bundle, matches!(action, Action::Cache))
                    }
                    Action::Uninstall => d.uninstall_bundle(id, &bundle),
                },
                move |_| {
                    Self::message(nsh_core::t!("device_tools.done"));
                    if matches!(action, Action::Uninstall) {
                        apps();
                    }
                },
            ),
            None => {}
        }
    }
    fn dialog() -> impl IntoElement {
        crate::modals::dismiss_on_escape(Self::dismiss);
        let pending = Self::state().with_untracked(|s| s.pending.clone());
        let folder = matches!(pending, Some(Confirm::NewFolder(_)));
        let count = match &pending {
            Some(Confirm::Delete(paths)) if paths.len() > 1 => Some(paths.len()),
            _ => None,
        };
        let (key, target) = match pending {
            Some(Confirm::Delete(paths)) => (
                "device_tools.delete",
                paths.into_iter().next().unwrap_or_default(),
            ),
            Some(Confirm::NewFolder(p)) => ("device_tools.mkdir", p),
            Some(Confirm::App(a, b)) => (a.key(), b),
            Some(Confirm::Install(file)) => {
                ("device_tools.install_hap", file.display().to_string())
            }
            Some(Confirm::Wireless(port)) => ("device_tools.enable_warning", port.to_string()),
            _ => ("device_tools.restart_warning", String::new()),
        };
        let disabled = move || folder && Self::state().with(|s| !browser::valid_name(&s.name));
        modal_backdrop(
            tr(key),
            modal_shell(440.)
                .child(
                    text(tr(key))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(15.)),
                )
                .child(
                    text(move || {
                        let summary = count.map(|n| {
                            nsh_core::t!("device_tools.item_count")
                                .replace("{count}", &n.to_string())
                        });
                        format!("{}  {}", id(), summary.as_deref().unwrap_or(&target))
                    })
                    .text_size(px(13.)),
                )
                .child(when(
                    move || folder,
                    move || {
                        text_field()
                            .test_id("folder.name")
                            .auto_focus(true)
                            .placeholder(tr_string("device_tools.folder_name"))
                            .on_change(|s: &str| Self::state().update(|m| m.name = s.into()))
                            .on_submit(move |_: &str| {
                                if !disabled() {
                                    Self::confirm()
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
                        .child(
                            secondary_button(tr("modals.cancel"), Self::dismiss)
                                .test_id("device.cancel"),
                        )
                        .child(
                            primary_button(tr("modals.ok"), Self::confirm)
                                .test_id("device.confirm")
                                .disabled(disabled),
                        ),
                ),
        )
    }

    fn status() -> impl IntoElement {
        when(
            || Self::busy() || Self::state().with(|s| !s.message.is_empty()),
            || {
                let label = || {
                    if Self::busy() {
                        nsh_core::t!("device_tools.working")
                    } else {
                        Self::state().with(|s| s.message.clone())
                    }
                };
                text(label)
                    .w_full()
                    .truncate()
                    .px_3()
                    .py_1()
                    .text_size(px(12.))
                    .bg(|| theme().sidebar)
                    .tooltip(hint_tooltip(label))
            },
        )
    }

    fn confirming() -> bool {
        Self::state().with(|s| s.pending.is_some())
    }
    fn confirmation() -> impl IntoElement {
        when(Self::confirming, Self::dialog)
    }
}

pub(super) fn dialog_open() -> bool {
    Main::confirming()
        || Files::confirming()
        || browser::preview_open()
        || Screen::confirming()
        || screen::screenshot_open()
}

fn target_picker(max_width: f32) -> View {
    row()
        .gap_1()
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
            move || px(max_width),
            vec![
                dynamic(|| {
                    store::devices()
                        .into_iter()
                        .filter(|d| d.state == DeviceState::Online)
                        .map(|d| {
                            let label = store::device_label(&d.name, &d.id);
                            menu_action(label, move || {
                                store::select_device(d.id.clone());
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
}

fn panel() -> View {
    view()
        .flex_1()
        .min_h(px(0.))
        .min_w(px(0.))
        .w_full()
        .flex_col()
        .bg(|| theme().card)
}

pub(super) fn files_panel() -> impl IntoElement {
    browser::mount();
    let tab = store::RightPanelTab::DeviceFiles;
    panel()
        .test_id("device.files-panel")
        .child(
            crate::panels::on_header_double_click(
                row()
                    .w_full()
                    .h(move || px(crate::theme::display::dock_header_height()))
                    .flex_shrink_0()
                    .px_2()
                    .bg(|| theme().sidebar)
                    .border_b_1()
                    .border_color(|| theme().border),
            )
            .child(crate::controls::tool_title(tab.icon(), tr(tab.i18n_key())).flex_1())
            .child(icon_button(
                Lucide::Minus,
                tr("explorer.hide_right_panel"),
                || false,
                store::toggle_right_panel,
            )),
        )
        .child(browser::toolbar())
        .child(browser::body())
        .child(Files::status())
        .child(Files::confirmation())
}

pub(super) fn mirror_panel() -> impl IntoElement {
    screen::mount_sessions();
    let _timer = set_interval(Duration::from_millis(33), screen::poll);
    panel()
        .test_id("device.mirror-panel")
        .child(
            crate::panels::tool_header()
                .gap_2()
                .child(crate::panels::panel_title(
                    store::BottomTab::ScreenMirroring,
                ))
                .child(
                    scroll()
                        .horizontal()
                        .h(px(36.))
                        .flex_1()
                        .min_w(px(0.))
                        .child(row().child(target_picker(228.)).child(screen::toolbar())),
                )
                .child(crate::panels::hide_tool()),
        )
        .child(screen::tab_strip())
        .child(screen::canvas())
        .child(Screen::status())
        .child(screen::screenshot_modal())
        .child(Screen::confirmation())
}

pub(super) fn simulator_panel() -> impl IntoElement {
    simulator::panel()
}

pub(super) fn screenshot_for(target: String) {
    screen::screenshot_for(target);
}

pub(crate) fn close() {
    Main::state().with_untracked(|s| s.page.provider_task.cancel());
    Main::close();
}

pub(super) fn tab() -> Tab {
    if store::emulator::local() {
        Tab::Local
    } else {
        Main::state().with(|s| s.page.tab)
    }
}

pub(super) fn select(page: Tab) {
    Main::state().with_untracked(|s| s.page.provider_task.cancel());
    store::emulator::select_local(page == Tab::Local);
    let device = id();
    Main::state().update(|s| {
        *s = Main {
            epoch: s.epoch + 1,
            device,
            page: Manager {
                tab: if page == Tab::Local {
                    Tab::Online
                } else {
                    page
                },
                address: s.page.address.clone(),
                ..Default::default()
            },
            ..Default::default()
        }
    });
    if page == Tab::Applications {
        apps();
    }
}

pub(super) fn content() -> impl IntoElement {
    let selected = computed(id);
    effect(move || {
        let target = selected.get();
        untracked(|| {
            if Main::state().with_untracked(|s| s.device != target) {
                match tab() {
                    Tab::Online | Tab::Remote => Main::state().update(|s| {
                        s.device = target;
                        s.pending = None;
                    }),
                    Tab::Local => {}
                    Tab::Applications => select(Tab::Applications),
                }
            }
        });
    });
    panel()
        .child(when(
            || tab() == Tab::Applications,
            || {
                bar()
                    .child(target_picker(340.))
                    .child(
                        text_field()
                            .w(px(224.))
                            .test_id("apps.search")
                            .placeholder(tr_string("device_tools.search"))
                            .value(|| Main::state().with(|s| s.page.search.clone()))
                            .on_change(|v: &str| {
                                Main::state().update(|s| s.page.search = v.to_owned())
                            }),
                    )
                    .child(
                        secondary_button(tr("device_tools.install_pkg"), install_package)
                            .test_id("device_tools.install-pkg")
                            .disabled(Main::unavailable),
                    )
                    .child(
                        secondary_button(tr("device_tools.sync"), apps).disabled(Main::unavailable),
                    )
            },
        ))
        .child(when(|| tab() == Tab::Online, super::online))
        .child(when(|| tab() == Tab::Local, super::local::list))
        .child(when(|| tab() == Tab::Applications, app_list))
        .child(when(|| tab() == Tab::Remote, remote))
        .child(Main::status())
        .child(Main::confirmation())
}
fn remote() -> impl IntoElement {
    use open_deveco_core::services::RemoteRequest;
    let request = |key, action| {
        secondary_button(tr(key), move || {
            if Main::busy() {
                return;
            }
            let task = open_deveco_core::TaskContext::default();
            Main::state().update(|s| {
                s.page.provider_task = task.clone();
                s.page.remote = None;
            });
            Main::run(
                move |d, _| d.remote_devices(action, &task),
                |rows| Main::state().update(|s| s.page.remote = Some(rows)),
            )
        })
        .test_id(key)
        .disabled(Main::busy)
    };
    panel()
        .child(
            bar()
                .child(request("device_tools.remote_list", RemoteRequest::Catalog))
                .child(request("device_tools.discovery", RemoteRequest::Discover))
                .child(request("device_tools.pin", RemoteRequest::PairPin))
                .child(request("device_tools.qr", RemoteRequest::PairQr))
                .child(when(Main::busy, || {
                    secondary_button(tr("modals.cancel"), || {
                        Main::state().with_untracked(|s| s.page.provider_task.cancel())
                    })
                })),
        )
        .child(scroll().w_full().flex_1().min_h(px(0.)).child(dynamic(|| {
            let results = Main::state().with(|s| s.page.remote.clone());
            let mut body = view().w_full().flex_col().p_3().gap_2();
            let Some(rows) = results else {
                return body.child(text(tr("device_tools.provider_hint")).text_size(px(13.)));
            };
            if rows.is_empty() {
                return body.child(text(tr("panels.device_none")).text_size(px(13.)));
            }
            for dev in rows {
                let addr = dev.endpoint.to_string();
                let next = addr.clone();
                body = body.child(
                    row()
                        .w_full()
                        .child(text(dev.name).flex_1().truncate())
                        .child(text(addr).text_size(px(13.)))
                        .child(
                            secondary_button(tr("device_tools.connect"), move || {
                                Main::state().update(|s| s.page.address = next.clone());
                                connect()
                            })
                            .disabled(Main::busy),
                        ),
                );
            }
            body
        })))
}

fn connect() {
    let addr = Main::state().with_untracked(|s| s.page.address.trim().to_string());
    if addr.is_empty() {
        return;
    }
    Main::run(
        move |d, _| d.connect_remote_device(&addr).map(|_| addr),
        |addr| {
            crate::windows::wireless::remember(&addr);
            store::select_device(addr);
            store::refresh_devices();
        },
    );
}
fn disconnect() {
    let addr = id();
    Main::run(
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
                .value(|| Main::state().with(|s| s.page.address.clone()))
                .placeholder(tr_string("device_tools.address"))
                .on_change(|v: &str| Main::state().update(|s| s.page.address = v.into()))
                .on_submit(|_: &str| connect()),
        )
        .child(
            primary_button(tr("device_tools.connect"), connect)
                .test_id("devices.connect")
                .disabled(|| {
                    Main::busy() || Main::state().with(|s| s.page.address.trim().is_empty())
                }),
        )
        .child(
            secondary_button(tr("device_tools.disconnect"), disconnect)
                .disabled(|| Main::busy() || id().parse::<std::net::SocketAddr>().is_err()),
        )
        .child(
            secondary_button(tr("device_tools.wireless"), || {
                let addr = Main::state().with_untracked(|s| s.page.address.trim().to_string());
                let port = if addr.is_empty() {
                    Some(5555)
                } else {
                    addr.rsplit(':')
                        .next()
                        .and_then(|p| p.parse::<u16>().ok())
                        .filter(|p| *p != 0)
                };
                if let Some(p) = port {
                    Main::ask(Confirm::Wireless(p));
                } else {
                    Main::message(nsh_core::t!("device_tools.address"));
                }
            })
            .disabled(Main::unavailable),
        )
        .child(
            secondary_button(tr("device_tools.restart"), || Main::ask(Confirm::Restart))
                .disabled(Main::busy),
        )
}
fn apps() {
    if Main::unavailable() {
        return;
    }
    Main::run(
        |d, id| d.list_installed_bundles(id),
        |values| Main::state().update(|s| s.page.apps = values),
    )
}
pub(super) fn start_install() {
    install_package();
}
fn install_package() {
    if Main::unavailable() {
        return;
    }
    let target = id();
    let epoch = Main::state().with_untracked(|s| s.epoch);
    crate::plugins::app_owner().run(move || {
        spawn(async move {
            let dialog = OpenDialog::files()
                .filter(FileFilter::new("HAP / HSP", ["hap", "hsp"]))
                .title(nsh_core::t!("device_tools.install_pkg"));
            if let Ok(Some(files)) = pick_paths(dialog).await
                && let Some(path) = files.into_iter().next()
                && id() == target
                && Main::state().with_untracked(|s| s.epoch) == epoch
            {
                Main::run(
                    move |d, id| d.install_package(id, &path),
                    |_| {
                        Main::message(nsh_core::t!("device_tools.done"));
                        apps();
                    },
                );
            }
        });
    });
}
fn inspect_app(bundle: String) {
    let collapse =
        Main::state().with_untracked(|s| s.page.expanded_app.as_deref() == Some(&bundle));
    if collapse {
        Main::state().update(|s| {
            s.page.expanded_app = None;
            s.page.inspected = None;
            s.page.inspect_error.clear();
        });
        return;
    }
    Main::state().update(|s| {
        s.page.expanded_app = Some(bundle.clone());
        s.page.inspected = None;
        s.page.inspect_error.clear();
    });
    load_bundle_details(bundle);
}
fn load_bundle_details(bundle: String) {
    if Main::busy() || id().is_empty() {
        return;
    }
    let service = app_services().device;
    let target = id();
    let toolchain = store::current_toolchain();
    let epoch = Main::state().with_untracked(|s| s.epoch);
    let wanted = bundle.clone();
    Main::state().update(|s| {
        s.busy = true;
        s.page.inspect_error.clear();
    });
    background_task(
        move |_| {
            service.configure_toolchain(&toolchain);
            service
                .dump_bundle(&target, &bundle)
                .map_err(|e| e.to_string())
        },
        move |res| {
            if Main::state().with_untracked(|s| s.epoch) != epoch {
                return;
            }
            Main::state().update(|s| {
                s.busy = false;
                if s.page.expanded_app.as_deref() != Some(wanted.as_str()) {
                    return;
                }
                match res {
                    Ok(details) => {
                        s.page.inspected = Some(details);
                        s.page.inspect_error.clear();
                    }
                    Err(e) => s.page.inspect_error = e,
                }
            });
        },
    );
}
fn toggle_permission(bundle: String, permission: String, next_granted: bool) {
    let refresh_bundle = bundle.clone();
    Main::run(
        move |d, id| d.set_bundle_permission(id, &bundle, &permission, next_granted),
        move |_| {
            Main::message(nsh_core::t!("device_tools.done"));
            load_bundle_details(refresh_bundle);
        },
    );
}
fn launch_ability(bundle: String, ability: String) {
    Main::run(
        move |d, id| {
            d.launch_ability(&LaunchConfig {
                device_id: id.into(),
                bundle_name: bundle,
                ability_name: ability,
                ..Default::default()
            })
        },
        |_| Main::message(nsh_core::t!("device_tools.done")),
    );
}
fn open_sandbox_in_files(bundle: String) {
    let target = id();
    if target.is_empty() {
        return;
    }
    crate::projects::on_project(move || {
        store::focus_device_tool(target.clone(), None);
        if id() == target {
            browser::open_bundle(bundle);
        }
    });
}
fn filter_hilog_by_bundle(bundle: String) {
    let device = id();
    if device.is_empty() {
        return;
    }
    crate::projects::on_project(move || {
        // Keep any running stream and its view filters intact.
        store::hilog::add();
        store::select_hilog_device(device);
        store::hilog::choose(store::hilog::Process::Package(bundle));
        store::focus_hilog_panel();
        store::set_device_window_open(false);
    });
}
fn app_details(bundle: String) -> impl IntoElement {
    let b_files = bundle.clone();
    let b_db = bundle.clone();
    let b_hilog = bundle.clone();
    let b_refresh = bundle.clone();
    let details = computed(move || {
        Main::state().with(|s| {
            s.page
                .inspected
                .as_ref()
                .filter(|d| d.bundle == bundle)
                .cloned()
        })
    });
    let err = computed(|| Main::state().with(|s| s.page.inspect_error.clone()));
    view()
        .test_id(&format!("device_tools.details-{b_refresh}"))
        .w_full()
        .px_5()
        .py_2()
        .flex_col()
        .gap_2()
        .bg(|| theme().muted.opacity(0.35))
        .border_b_1()
        .border_color(|| theme().border)
        .child(
            row()
                .w_full()
                .flex_wrap()
                .child(
                    secondary_button(tr("device_tools.open_sandbox"), move || {
                        open_sandbox_in_files(b_files.clone())
                    })
                    .test_id(&format!("device_tools.open-sandbox-{b_refresh}")),
                )
                .child(
                    secondary_button(tr("device_tools.open_db"), move || {
                        crate::panels::sandbox::open_for_bundle(b_db.clone())
                    })
                    .test_id(&format!("device_tools.open-db-{b_refresh}")),
                )
                .child(
                    secondary_button(tr("device_tools.filter_hilog"), move || {
                        filter_hilog_by_bundle(b_hilog.clone())
                    })
                    .test_id(&format!("device_tools.filter-hilog-{b_refresh}")),
                )
                .child(
                    secondary_button(
                        tr("device_tools.attach_debugger"),
                        crate::windows::attach::open,
                    )
                    .test_id(&format!("device_tools.attach-{b_refresh}")),
                ),
        )
        .child(when(
            move || !err.with(String::is_empty),
            move || {
                text(move || SharedString::from(err.get()))
                    .text_size(px(12.))
                    .text_color(|| theme().destructive)
            },
        ))
        .child(dynamic(move || {
            let Some(d) = details.get() else {
                return view().into_element();
            };
            let mut body = view().w_full().flex_col().gap_1p5();
            body = body.child(
                text(SharedString::from(format!(
                    "{}: {} ({})  ·  API {}/{}  ·  {}: {}  ·  {}",
                    nsh_core::t!("device_tools.version"),
                    d.version_name,
                    d.version_code,
                    d.target_api,
                    d.min_api,
                    nsh_core::t!("device_tools.debuggable"),
                    d.debuggable,
                    d.install_path
                )))
                .text_size(px(12.))
                .text_color(|| theme().muted_foreground),
            );
            if !d.abilities.is_empty() {
                body = body.child(
                    text(tr("device_tools.abilities"))
                        .text_size(px(12.))
                        .font_weight(FontWeight::SEMIBOLD),
                );
                for ab in d.abilities {
                    let b_name = d.bundle.clone();
                    let a_name = ab.clone();
                    body = body.child(
                        row()
                            .w_full()
                            .child(
                                text(SharedString::from(ab.clone()))
                                    .flex_1()
                                    .text_size(px(12.)),
                            )
                            .child(
                                secondary_button(tr("device_tools.launch"), move || {
                                    launch_ability(b_name.clone(), a_name.clone())
                                })
                                .test_id(&format!("device_tools.launch-{}-{}", d.bundle, ab))
                                .disabled(Main::unavailable),
                            ),
                    );
                }
            }
            if !d.permissions.is_empty() {
                body = body.child(
                    text(tr("device_tools.permissions"))
                        .text_size(px(12.))
                        .font_weight(FontWeight::SEMIBOLD),
                );
                for perm in d.permissions {
                    let b_name = d.bundle.clone();
                    let p_name = perm.name.clone();
                    let granted = perm.granted;
                    body = body.child(
                        row()
                            .w_full()
                            .child(
                                text(SharedString::from(format!(
                                    "{} ({})",
                                    perm.name, perm.grant_type
                                )))
                                .flex_1()
                                .truncate()
                                .text_size(px(12.)),
                            )
                            .child(
                                secondary_button(
                                    tr(if granted {
                                        "device_tools.revoke"
                                    } else {
                                        "device_tools.grant"
                                    }),
                                    move || {
                                        toggle_permission(b_name.clone(), p_name.clone(), !granted)
                                    },
                                )
                                .test_id(&format!("device_tools.perm-{}-{}", d.bundle, perm.name))
                                .disabled(Main::unavailable),
                            ),
                    );
                }
            }
            body.into_element()
        }))
}
fn app_list() -> impl IntoElement {
    let visible = computed(|| {
        Main::state().with(|s| {
            let query = s.page.search.trim().to_lowercase();
            s.page
                .apps
                .iter()
                .filter(|a| a.to_lowercase().contains(&query))
                .cloned()
                .collect::<Vec<_>>()
        })
    });
    scroll().flex_1().w_full().min_h(px(0.)).child(
        view()
            .w_full()
            .flex_col()
            .child(when(
                move || !Main::busy() && visible.with(Vec::is_empty),
                || text(tr("device_tools.empty")).p_3().text_size(px(13.)),
            ))
            .child(each(
                move || visible.get(),
                String::clone,
                |item, _| {
                    let bundle_for_details = item.get_untracked();
                    let is_expanded = move || {
                        Main::state().with(|s| s.page.expanded_app.as_deref() == Some(&item.get()))
                    };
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
                            .tooltip(hint_tooltip(move || item.get())),
                    );
                    line = line.child(
                        secondary_button(tr("device_tools.inspect"), move || {
                            inspect_app(item.get_untracked())
                        })
                        .test_id(&format!("device_tools.inspect-{}", item.get_untracked()))
                        .disabled(Main::unavailable),
                    );
                    for action in [Action::Stop, Action::Cache, Action::Data, Action::Uninstall] {
                        line = line.child(
                            secondary_button(tr(action.key()), move || {
                                Main::ask(Confirm::App(action, item.get_untracked()))
                            })
                            .test_id(&format!("{}-{}", action.key(), item.get_untracked()))
                            .disabled(Main::unavailable),
                        );
                    }
                    view()
                        .w_full()
                        .flex_col()
                        .child(line)
                        .child(when(is_expanded, move || {
                            app_details(bundle_for_details.clone())
                        }))
                },
            )),
    )
}
