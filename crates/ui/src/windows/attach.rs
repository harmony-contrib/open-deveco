//! Run → Attach Debugger to Process. No build, install or launch on this path.
use super::{tool_window, window_title_bar};
use crate::{
    controls::{
        button, config_menu, config_menu_with_test_id, icon_button, menu_action, option_checkbox,
        primary_button, secondary_button, text_field,
    },
    i18n::{tr, tr_string},
    icons::Lucide,
    services::app_services,
    store,
};
use nsh_base::theme;
use nsh_core::{desktop::WindowKind, prelude::*};
use open_deveco_core::{
    DebuggerType as Mode, DeviceInfo, DeviceProcessInfo as Process, DeviceState,
};

#[derive(Default, Clone)]
struct Draft {
    open: bool,
    generation: u64,
    busy: bool,
    devices: Vec<DeviceInfo>,
    device: String,
    bundle: String,
    rows: Vec<Process>,
    selected: Option<u32>,
    mode: Mode,
    all: bool,
    filter: String,
    error: String,
}
impl Draft {
    fn matches(&self, p: &Process) -> bool {
        self.bundle.is_empty() || p.bundle_name.split(':').next() == Some(&self.bundle)
    }
    fn visible(&self, p: &Process) -> bool {
        (self.all || self.matches(p))
            && (p
                .bundle_name
                .to_lowercase()
                .contains(&self.filter.to_lowercase())
                || p.pid.to_string().contains(&self.filter))
    }
    fn selected(&self) -> Option<&Process> {
        self.rows
            .iter()
            .find(|p| Some(p.pid) == self.selected && self.visible(p))
    }
    fn select_first(&mut self) {
        if self.selected().is_some() {
            return;
        }
        let filter = self.filter.trim();
        let mut pid = None;
        if !filter.is_empty() {
            pid = self
                .rows
                .iter()
                .find(|p| {
                    self.visible(p)
                        && (p.bundle_name.eq_ignore_ascii_case(filter)
                            || p.pid.to_string() == filter)
                })
                .map(|p| p.pid);
            if pid.is_none() {
                pid = self
                    .rows
                    .iter()
                    .find(|p| {
                        self.visible(p)
                            && p.bundle_name
                                .split(':')
                                .next()
                                .is_some_and(|bundle| bundle.eq_ignore_ascii_case(filter))
                    })
                    .map(|p| p.pid);
            }
        }
        self.selected = pid.or_else(|| self.rows.iter().find(|p| self.visible(p)).map(|p| p.pid));
    }
}
fn draft() -> Signal<Draft> {
    crate::projects::local::<Draft>()
}
pub(crate) fn is_open() -> bool {
    draft().with(|d| d.open)
}
fn close() {
    draft().update(|d| {
        *d = Draft {
            generation: d.generation + 1,
            ..Default::default()
        }
    })
}
pub(crate) fn open() {
    open_with(None);
}

/// Open from an Attach run configuration, pre-filtering to its configured
/// process name. An empty name keeps the default Attach menu behavior.
pub(crate) fn open_for_config(process: &str) {
    let process = process.trim();
    open_with((!process.is_empty()).then_some(process));
}

fn open_with(process: Option<&str>) {
    if store::debug_active() {
        store::set_debug_notice(nsh_core::t!("attach.session_active"));
        return;
    }
    if store::build_busy() {
        let label = store::progress_label();
        if label.is_empty() {
            store::set_debug_notice(nsh_core::t!("attach.busy_task"));
        } else {
            store::set_debug_notice(label);
        }
        return;
    }
    let (bundle, mode) = store::attach_defaults();
    let (bundle, all, filter) = match process {
        Some(process) => {
            let bundle = process.split(':').next().unwrap_or(process).to_owned();
            // The configured process may belong to another bundle than the
            // active app, so keep it visible and let the filter narrow the list.
            (bundle, true, process.to_owned())
        }
        None => {
            let all = bundle.is_empty();
            (bundle, all, String::new())
        }
    };
    draft().update(|d| {
        *d = Draft {
            open: true,
            generation: d.generation,
            device: store::selected_device_id().unwrap_or_default(),
            all,
            bundle,
            filter,
            mode: if mode == Mode::Auto {
                Mode::ArkTs
            } else {
                mode
            },
            ..Default::default()
        }
    });
    refresh()
}

fn refresh() {
    let state = draft();
    let owner = crate::projects::owner();
    state.update(|d| {
        d.busy = true;
        d.rows.clear();
        d.error.clear();
        d.generation += 1
    });
    let (generation, preferred) = state.with_untracked(|d| (d.generation, d.device.clone()));
    let service = app_services().device;
    let toolchain = store::current_toolchain();
    crate::plugins::background_task(
        move |_| {
            service.configure_toolchain(&toolchain);
            let mut devices = service.list_devices().map_err(|e| e.to_string())?;
            devices.retain(|d| d.state == DeviceState::Online);
            let id = devices
                .iter()
                .find(|d| d.id == preferred)
                .or(devices.first())
                .map(|d| d.id.clone())
                .unwrap_or_default();
            let rows = if id.is_empty() {
                Ok(vec![])
            } else {
                service.list_processes(&id)
            };
            Ok((devices, id, rows))
        },
        move |result| {
            if !owner.is_none_or(|o| o.is_live()) {
                return;
            }
            state.update(|d| {
                if d.generation != generation {
                    return;
                }
                d.busy = false;
                match result {
                    Err(e) => d.error = e,
                    Ok((devices, id, rows)) => {
                        d.devices = devices;
                        if d.device != id {
                            d.selected = None
                        }
                        d.device = id;
                        match rows {
                            Ok(rows) => {
                                d.rows = rows;
                                d.select_first()
                            }
                            Err(e) => d.error = e.to_string(),
                        }
                    }
                }
            })
        },
    )
}
fn disabled() -> bool {
    store::build_busy()
        || store::debug_active()
        || draft().with(|d| d.busy || d.device.is_empty() || d.selected().is_none())
}
fn attach() {
    if disabled() {
        return;
    }
    let Some((id, p, mode)) =
        draft().with_untracked(|d| d.selected().cloned().map(|p| (d.device.clone(), p, d.mode)))
    else {
        return;
    };
    close();
    store::select_device(id.clone());
    store::attach_process(id, p, mode)
}

const MODES: [(Mode, &str); 3] = [
    (Mode::ArkTs, "run_config.arkts"),
    (Mode::Native, "run_config.native"),
    (Mode::Dual, "attach.dual"),
];
fn row() -> View {
    view().flex_row().items_center().min_w(px(0.)).gap_2()
}
fn device_label() -> SharedString {
    draft().with(|d| {
        d.devices
            .iter()
            .find(|v| v.id == d.device)
            .map(|v| store::device_label(&v.name, &v.id))
            .unwrap_or_else(tr("status.no_device"))
    })
}
fn selectors() -> View {
    let devices = computed(|| draft().with(|d| d.devices.clone()));
    row()
        .w_full()
        .flex_wrap()
        .flex_shrink_0()
        .justify_between()
        .child(config_menu_with_test_id(
            Lucide::Smartphone,
            device_label,
            || px(232.),
            Some("attach.device"),
            vec![
                dynamic(move || {
                    devices
                        .get()
                        .into_iter()
                        .map(|v| {
                            let label = store::device_label(&v.name, &v.id);
                            menu_action(label, move || {
                                draft().update(|d| {
                                    d.device = v.id.clone();
                                    d.selected = None
                                });
                                refresh();
                            })
                            .into_element()
                        })
                        .collect::<Vec<_>>()
                })
                .into_element(),
            ],
        ))
        .child(
            row()
                .flex_shrink_0()
                .child(text(tr("run_config.debug_type")).text_size(px(12.)))
                .child(config_menu(
                    Lucide::Bug,
                    || {
                        draft().with(|d| {
                            tr(MODES
                                .iter()
                                .find(|(m, _)| *m == d.mode)
                                .map_or("run_config.arkts", |m| m.1))()
                        })
                    },
                    || px(204.),
                    MODES
                        .into_iter()
                        .map(|(mode, key)| {
                            menu_action(tr(key), move || draft().update(|d| d.mode = mode))
                                .into_element()
                        })
                        .collect(),
                ))
                .child(
                    icon_button(Lucide::RefreshCw, tr("lookup.refresh"), || false, refresh)
                        .test_id("attach.refresh")
                        .flex_shrink_0()
                        .disabled(|| draft().with(|d| d.busy)),
                ),
        )
}

fn columns(name: SharedString, pid: SharedString, user: SharedString) -> View {
    row()
        .w_full()
        .px_2()
        .text_size(px(12.))
        .child(text(name).truncate().min_w(px(0.)).flex_1())
        .child(text(pid).w(px(82.)).truncate())
        .child(text(user).w(px(108.)).truncate())
}
fn list() -> View {
    let visible = computed(|| {
        draft().with(|d| {
            d.rows
                .iter()
                .filter(|p| d.visible(p))
                .cloned()
                .collect::<Vec<_>>()
        })
    });
    view()
        .test_id("attach.table")
        .flex_col()
        .flex_1()
        .min_h(px(0.))
        .w_full()
        .rounded(px(5.))
        .overflow_hidden()
        .bg(|| theme().background)
        .border_1()
        .border_color(|| theme().border)
        .child(
            columns(
                tr("attach.process")(),
                tr("attach.pid")(),
                tr("attach.user")(),
            )
            .h(px(29.))
            .flex_shrink_0()
            .bg(|| theme().sidebar)
            .font_weight(FontWeight::MEDIUM),
        )
        .child(
            when(
                move || visible.with(Vec::is_empty),
                || {
                    view()
                        .test_id("attach.status")
                        .flex_1()
                        .min_h(px(0.))
                        .w_full()
                        .child(
                            when(
                                || draft().with(|d| !d.error.is_empty()),
                                || {
                                    scroll().size_full().child(
                                        view().w_full().p_3().child(
                                            text(|| draft().with(|d| d.error.clone()))
                                                .test_id("attach.error")
                                                .text_size(px(13.))
                                                .text_color(|| theme().destructive),
                                        ),
                                    )
                                },
                            )
                            .otherwise(|| {
                                view()
                                    .size_full()
                                    .p_3()
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        text(|| {
                                            draft().with(|d| {
                                                let key = if d.busy {
                                                    "attach.waiting"
                                                } else if d.device.is_empty() {
                                                    "status.no_hdc_device"
                                                } else {
                                                    "attach.empty"
                                                };
                                                nsh_core::t!(key)
                                            })
                                        })
                                        .text_size(px(13.))
                                        .text_color(|| theme().muted_foreground),
                                    )
                            }),
                        )
                },
            )
            .otherwise(move || {
                scroll()
                    .w_full()
                    .min_h(px(0.))
                    .flex_1()
                    .child(view().w_full().flex_col().child(each(
                        move || visible.get(),
                        |p| (p.pid, p.bundle_name.clone(), p.user.clone()),
                        |item, _| {
                            let p = item.get_untracked();
                            let pid = p.pid;
                            let selected = move || draft().with(|d| d.selected == Some(pid));
                            button()
                                .test_id(&format!("attach.pid-{pid}"))
                                .accessibility_label(SharedString::from(format!(
                                    "{} ({pid})",
                                    p.bundle_name
                                )))
                                .selected(selected)
                                .on_press(move || draft().update(|d| d.selected = Some(pid)))
                                .w_full()
                                .h(px(29.))
                                .flex_row()
                                .items_center()
                                .hover(|s| s.bg(|| theme().sidebar_accent))
                                .style_when(selected, |s| s.bg(|| theme().accent))
                                .child(columns(
                                    p.bundle_name.into(),
                                    pid.to_string().into(),
                                    p.user.into(),
                                ))
                        },
                    )))
            }),
        )
}

fn content() -> View {
    crate::modals::dismiss_on_escape(close);
    view()
        .size_full()
        .flex_col()
        .bg(|| theme().sidebar)
        .text_color(|| theme().foreground)
        .child(window_title_bar(Lucide::Bug, tr("attach.title"), None))
        .child(
            view()
                .flex_1()
                .min_h(px(0.))
                .p_3()
                .gap_2()
                .flex_col()
                .child(selectors())
                .child(
                    row()
                        .w_full()
                        .child(
                            text_field()
                                .flex_1()
                                .min_w(px(0.))
                                .auto_focus(true)
                                .test_id("attach.filter")
                                .placeholder(tr_string("attach.filter"))
                                .value(|| draft().with(|d| d.filter.clone()))
                                .on_change(|value: &str| {
                                    draft().update(|d| {
                                        d.filter = value.to_owned();
                                        d.select_first()
                                    })
                                })
                                .on_submit(|_: &str| attach()),
                        )
                        .child(option_checkbox(
                            "attach.all",
                            || draft().with(|d| d.all),
                            |value| {
                                draft().update(|d| {
                                    d.all = value;
                                    d.select_first()
                                })
                            },
                        )),
                )
                .child(list())
                .child(when(
                    || draft().with(|d| d.selected().is_some_and(|p| !d.matches(p))),
                    || {
                        text(tr("attach.mismatch"))
                            .text_size(px(12.))
                            .text_color(|| theme().muted_foreground)
                    },
                ))
                .child(
                    row()
                        .w_full()
                        .justify_end()
                        .child(
                            secondary_button(tr("modals.cancel"), close).test_id("attach.cancel"),
                        )
                        .child(
                            primary_button(tr("attach.action"), attach)
                                .test_id("attach.go")
                                .disabled(disabled),
                        ),
                ),
        )
}
pub(crate) fn window() -> impl IntoElement {
    tool_window(
        "attach-process",
        WindowKind::Dialog,
        (760., 504.),
        tr_string("attach.title"),
        is_open,
        |show| {
            if !show {
                close()
            }
        },
        content,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::set_app_services;
    use open_deveco_core::{
        AppServices, CoreResult, DapService, DebugSessionConfig, DebugSessionHandle,
        DebugSessionSnapshot, DebugSessionStatus, DeviceService, LaunchConfig, ModuleInfo,
        ModuleKind, ModuleTargetInfo, ProductInfo, ProjectInfo, RunConfiguration,
        RunConfigurationKind, RunConfigurations,
    };
    use std::{
        path::{Path, PathBuf},
        sync::{Arc, Mutex},
        time::Duration,
    };

    #[derive(Default)]
    struct Target(Mutex<Vec<DebugSessionConfig>>);
    impl DeviceService for Target {
        fn name(&self) -> &'static str {
            "test"
        }
        fn list_devices(&self) -> CoreResult<Vec<DeviceInfo>> {
            Ok(vec![DeviceInfo {
                id: "target-1".into(),
                name: "Device".into(),
                state: DeviceState::Online,
                is_emulator: false,
            }])
        }
        fn list_processes(&self, id: &str) -> CoreResult<Vec<Process>> {
            assert_eq!(id, "target-1");
            Ok([(100, "org.demo"), (420, "org.other:task")]
                .map(|(pid, name)| Process {
                    pid,
                    bundle_name: name.into(),
                    user: "test".into(),
                })
                .into())
        }
        fn install_package(&self, _: &str, _: &Path) -> CoreResult<()> {
            panic!("Attach must not install")
        }
    }
    impl DapService for Target {
        fn name(&self) -> &'static str {
            "mock"
        }
        fn start_session(&self, c: DebugSessionConfig) -> CoreResult<DebugSessionHandle> {
            self.0.lock().unwrap().push(c);
            Ok(DebugSessionHandle {
                session_id: "pair".into(),
            })
        }
        fn snapshot(&self, id: &str) -> Option<DebugSessionSnapshot> {
            Some(DebugSessionSnapshot {
                session_id: id.into(),
                status: DebugSessionStatus::Running,
                ..Default::default()
            })
        }
        fn stop_session(&self, _: &DebugSessionHandle) -> CoreResult<()> {
            Ok(())
        }
    }
    struct Restore(AppServices);
    impl Drop for Restore {
        fn drop(&mut self) {
            set_app_services(self.0.clone())
        }
    }
    #[component]
    fn Narrow() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        draft().set(Draft {
            open: true,
            mode: Mode::Dual,
            device: "target-1".into(),
            devices: vec![DeviceInfo {
                id: "target-1".into(),
                name: "Device with an extremely long display name".into(),
                state: DeviceState::Online,
                is_emulator: false,
            }],
            error: "Unable to read the process list".into(),
            ..Default::default()
        });
        content()
    }
    #[test]
    fn narrow_process_dialog_keeps_refresh_visible_and_uses_the_whole_table() -> Result<(), String>
    {
        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Narrow>());
        cfg.viewport = nsh_engine::Size::new(px(460.), px(360.));
        let mut app = nsh_testing::Headless::start(cfg).unwrap();
        app.wait_for("id:attach.error")?;
        let refresh = app.screen().layout("id:attach.refresh")?.unwrap();
        assert!(
            !refresh.clipped && refresh.bounds.origin.x + refresh.bounds.size.width <= px(460.)
        );
        let table = app.screen().layout("id:attach.table")?.unwrap().bounds;
        let status = app.screen().layout("id:attach.status")?.unwrap().bounds;
        assert!(table.size.height - status.size.height <= px(32.));
        assert!(!app.screen().enabled("id:attach.go")?);
        Ok(())
    }
    #[component]
    fn Harness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        view()
            .child(primary_button("Open", || {
                open();
                draft().update(|d| {
                    d.bundle = "org.demo".into();
                    d.all = false
                });
            }))
            .child(text(|| {
                store::read_debug(|s| s.session_id.clone()).unwrap_or_default()
            }))
            .child(window())
    }
    #[test]
    fn filter_select_mode_and_attach_without_relaunch() -> Result<(), String> {
        let target = Arc::new(Target::default());
        let mut services = app_services();
        let _restore = Restore(services.clone());
        services.device = target.clone();
        services.dap = target.clone();
        set_app_services(services);
        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Harness>());
        cfg.viewport = nsh_engine::Size::new(px(1000.), px(720.));
        let mut ui = nsh_testing::Headless::start(cfg).unwrap();
        ui.wait_for("Open")?;
        ui.press("Open")?;
        ui.wait_for("id:attach.pid-100")?;
        ui.wait_for_gone("id:attach.pid-420", Duration::from_secs(1))?;
        ui.type_text("id:attach.filter", "42")?;
        ui.wait_for("id:attach.status")?;
        assert!(!ui.screen().enabled("id:attach.go")?);
        ui.press("Show all processes")?;
        ui.wait_for_gone("id:attach.status", Duration::from_secs(1))?;
        ui.type_text("id:attach.filter", "0")?;
        ui.wait_for_gone("id:attach.pid-100", Duration::from_secs(1))?;
        ui.press("id:attach.pid-420")?;
        ui.wait_for(
            "The selected process belongs to a different bundle. Check the source and symbols.",
        )?;
        ui.press("ArkTS / JS")?;
        ui.press("Dual (ArkTS + Native)")?;
        ui.press("id:attach.go")?;
        ui.wait_for("pair")?;
        let requests = target.0.lock().unwrap();
        assert_eq!(requests.len(), 1);
        let cfg = &requests[0];
        assert_eq!(cfg.pid, Some(420));
        assert_eq!(cfg.device_id, "target-1");
        assert_eq!(cfg.bundle_name, "org.other");
        assert!(cfg.dual_mode && cfg.ability_name.is_none());
        Ok(())
    }
    #[derive(Default)]
    struct ConfigMock {
        devices: Mutex<Vec<DeviceInfo>>,
        processes: Mutex<Vec<(String, Vec<Process>)>>,
        starts: Mutex<Vec<DebugSessionConfig>>,
        installs: Mutex<Vec<String>>,
        launches: Mutex<Vec<String>>,
    }
    impl ConfigMock {
        fn new(devices: Vec<DeviceInfo>, processes: Vec<(&str, Vec<Process>)>) -> Self {
            Self {
                devices: Mutex::new(devices),
                processes: Mutex::new(
                    processes
                        .into_iter()
                        .map(|(id, rows)| (id.to_owned(), rows))
                        .collect(),
                ),
                ..Default::default()
            }
        }
    }
    impl DeviceService for ConfigMock {
        fn name(&self) -> &'static str {
            "config-attach-device"
        }
        fn list_devices(&self) -> CoreResult<Vec<DeviceInfo>> {
            Ok(self.devices.lock().unwrap().clone())
        }
        fn list_processes(&self, id: &str) -> CoreResult<Vec<Process>> {
            Ok(self
                .processes
                .lock()
                .unwrap()
                .iter()
                .find(|(device, _)| device == id)
                .map(|(_, rows)| rows.clone())
                .unwrap_or_default())
        }
        fn install_package(&self, id: &str, _: &Path) -> CoreResult<()> {
            self.installs.lock().unwrap().push(id.to_owned());
            Ok(())
        }
        fn install_packages(
            &self,
            id: &str,
            packages: &[PathBuf],
            _: bool,
            _: &[String],
        ) -> CoreResult<()> {
            let mut installs = self.installs.lock().unwrap();
            for _ in packages {
                installs.push(id.to_owned());
            }
            Ok(())
        }
        fn launch_ability(&self, config: &LaunchConfig) -> CoreResult<String> {
            self.launches
                .lock()
                .unwrap()
                .push(config.bundle_name.clone());
            Ok("launched".into())
        }
    }
    impl DapService for ConfigMock {
        fn name(&self) -> &'static str {
            "config-attach-dap"
        }
        fn start_session(&self, config: DebugSessionConfig) -> CoreResult<DebugSessionHandle> {
            self.starts.lock().unwrap().push(config);
            Ok(DebugSessionHandle {
                session_id: "pair".into(),
            })
        }
        fn snapshot(&self, id: &str) -> Option<DebugSessionSnapshot> {
            Some(DebugSessionSnapshot {
                session_id: id.into(),
                status: DebugSessionStatus::Running,
                ..Default::default()
            })
        }
        fn stop_session(&self, _: &DebugSessionHandle) -> CoreResult<()> {
            Ok(())
        }
    }
    fn install_config_services(mock: &Arc<ConfigMock>) -> Restore {
        let mut services = app_services();
        let restore = Restore(services.clone());
        services.device = mock.clone();
        services.dap = mock.clone();
        set_app_services(services);
        restore
    }
    fn config_process(pid: u32, name: &str) -> Process {
        Process {
            pid,
            bundle_name: name.into(),
            user: "app".into(),
        }
    }
    fn config_device(id: &str, name: &str) -> DeviceInfo {
        DeviceInfo {
            id: id.into(),
            name: name.into(),
            state: DeviceState::Online,
            is_emulator: false,
        }
    }
    fn attach_project() -> ProjectInfo {
        ProjectInfo {
            arkui_x: None,
            name: "Demo".into(),
            root: PathBuf::from("demo"),
            bundle_name: Some("com.example.app".into()),
            modules: vec![ModuleInfo {
                name: "entry".into(),
                kind: ModuleKind::Entry,
                root: PathBuf::from("demo/entry"),
                targets: vec![ModuleTargetInfo {
                    name: "default".into(),
                    apply_to_products: vec!["default".into()],
                }],
                abilities: vec!["EntryAbility".into()],
                device_types: vec!["phone".into()],
            }],
            products: vec![ProductInfo {
                name: "default".into(),
                bundle_name: Some("com.example.app".into()),
                ..Default::default()
            }],
            build_modes: vec!["debug".into(), "release".into()],
        }
    }
    fn seed_attach_config(process: &str) {
        crate::store::configurations::seed_profiles_for_test(
            attach_project(),
            RunConfigurations {
                items: vec![RunConfiguration {
                    name: "Attach Workers".into(),
                    kind: RunConfigurationKind::Attach,
                    attach_process: process.into(),
                    debugger: Mode::ArkTs,
                    ..Default::default()
                }],
                active: 0,
            },
        );
    }
    #[component]
    fn ConfigAttachHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        untracked(|| {
            seed_attach_config("com.example.worker");
            store::select_device("target-1".into());
        });
        view()
            .child(primary_button("Run Attach Config", store::trigger_run))
            .child(primary_button("Run Empty Attach Config", || {
                seed_attach_config("");
                store::trigger_run();
            }))
            .child(primary_button("Run Missing Attach Config", || {
                seed_attach_config("com.example.missing");
                store::trigger_run();
            }))
            .child(primary_button("Run Multiple Attach Config", || {
                seed_attach_config("com.example");
                store::trigger_run();
            }))
            .child(primary_button("Open Attach Menu", open))
            .child(text(|| {
                store::read_debug(|s| s.session_id.clone()).unwrap_or_default()
            }))
            .child(window())
    }
    #[test]
    fn configured_attach_process_prefilters_target_and_keeps_cancel_and_menu_defaults()
    -> Result<(), String> {
        let mock = Arc::new(ConfigMock::new(
            vec![config_device("target-1", "Phone One")],
            vec![(
                "target-1",
                vec![
                    config_process(100, "com.example.app"),
                    config_process(200, "com.example.worker"),
                ],
            )],
        ));
        let _restore = install_config_services(&mock);
        let mut ui = nsh_testing::Headless::start(nsh_engine::EngineConfig::new(
            nsh_testing::windowed_root::<ConfigAttachHarness>(),
        ))
        .unwrap();
        let gone = Duration::from_secs(1);
        ui.wait_for("Run Attach Config")?;

        ui.press("Run Attach Config")?;
        ui.wait_for("id:attach.pid-200")?;
        ui.wait_for_gone("id:attach.pid-100", gone)?;
        assert_eq!(
            ui.screen().input_text("id:attach.filter")?,
            Some("com.example.worker")
        );
        assert!(ui.screen().enabled("id:attach.go")?);
        assert!(mock.starts.lock().unwrap().is_empty());
        assert!(mock.installs.lock().unwrap().is_empty());
        assert!(mock.launches.lock().unwrap().is_empty());

        ui.press("id:attach.cancel")?;
        ui.wait_for_gone("id:attach.table", gone)?;
        assert!(mock.starts.lock().unwrap().is_empty());

        // The normal Attach menu keeps its default bundle-scoped, unfiltered view.
        ui.press("Open Attach Menu")?;
        ui.wait_for("id:attach.pid-100")?;
        ui.wait_for_gone("id:attach.pid-200", gone)?;
        assert_eq!(ui.screen().input_text("id:attach.filter")?, Some(""));
        assert!(ui.screen().enabled("id:attach.go")?);
        ui.press("id:attach.cancel")?;
        ui.wait_for_gone("id:attach.table", gone)?;

        // An empty configured process keeps the same defaults as the Attach menu.
        ui.press("Run Empty Attach Config")?;
        ui.wait_for("id:attach.pid-100")?;
        ui.wait_for_gone("id:attach.pid-200", gone)?;
        assert_eq!(ui.screen().input_text("id:attach.filter")?, Some(""));
        assert!(mock.starts.lock().unwrap().is_empty());
        ui.press("id:attach.cancel")?;
        ui.wait_for_gone("id:attach.table", gone)?;
        assert!(mock.starts.lock().unwrap().is_empty());
        Ok(())
    }
    #[test]
    fn configured_attach_confirms_selected_target_without_installing() -> Result<(), String> {
        let mock = Arc::new(ConfigMock::new(
            vec![config_device("target-1", "Phone One")],
            vec![(
                "target-1",
                vec![
                    config_process(100, "com.example.app"),
                    config_process(200, "com.example.worker"),
                ],
            )],
        ));
        let _restore = install_config_services(&mock);
        let mut ui = nsh_testing::Headless::start(nsh_engine::EngineConfig::new(
            nsh_testing::windowed_root::<ConfigAttachHarness>(),
        ))
        .unwrap();
        ui.wait_for("Run Attach Config")?;
        ui.press("Run Attach Config")?;
        ui.wait_for("id:attach.pid-200")?;
        assert!(mock.starts.lock().unwrap().is_empty());
        ui.press("id:attach.go")?;
        ui.wait_for("pair")?;
        let starts = mock.starts.lock().unwrap();
        assert_eq!(starts.len(), 1);
        assert_eq!(starts[0].pid, Some(200));
        assert_eq!(starts[0].device_id, "target-1");
        assert_eq!(starts[0].bundle_name, "com.example.worker");
        assert!(mock.installs.lock().unwrap().is_empty());
        assert!(mock.launches.lock().unwrap().is_empty());
        Ok(())
    }
    #[test]
    fn missing_configured_process_allows_manual_reselection() -> Result<(), String> {
        let mock = Arc::new(ConfigMock::new(
            vec![config_device("target-1", "Phone One")],
            vec![(
                "target-1",
                vec![
                    config_process(100, "com.example.app"),
                    config_process(200, "com.example.worker"),
                ],
            )],
        ));
        let _restore = install_config_services(&mock);
        let mut ui = nsh_testing::Headless::start(nsh_engine::EngineConfig::new(
            nsh_testing::windowed_root::<ConfigAttachHarness>(),
        ))
        .unwrap();
        ui.wait_for("Run Missing Attach Config")?;
        ui.press("Run Missing Attach Config")?;
        ui.wait_for("id:attach.status")?;
        assert_eq!(
            ui.screen().input_text("id:attach.filter")?,
            Some("com.example.missing")
        );
        assert!(!ui.screen().enabled("id:attach.go")?);
        ui.clear("id:attach.filter")?;
        ui.wait_for("id:attach.pid-100")?;
        ui.wait_for("id:attach.pid-200")?;
        ui.press("id:attach.pid-200")?;
        ui.press("id:attach.go")?;
        ui.wait_for("pair")?;
        let starts = mock.starts.lock().unwrap();
        assert_eq!(starts.len(), 1);
        assert_eq!(starts[0].pid, Some(200));
        assert_eq!(starts[0].bundle_name, "com.example.worker");
        assert!(mock.installs.lock().unwrap().is_empty());
        Ok(())
    }
    #[test]
    fn multiple_configured_matches_allow_reselection_before_attaching() -> Result<(), String> {
        let mock = Arc::new(ConfigMock::new(
            vec![config_device("target-1", "Phone One")],
            vec![(
                "target-1",
                vec![
                    config_process(100, "com.example.app"),
                    config_process(200, "com.example.worker"),
                ],
            )],
        ));
        let _restore = install_config_services(&mock);
        let mut ui = nsh_testing::Headless::start(nsh_engine::EngineConfig::new(
            nsh_testing::windowed_root::<ConfigAttachHarness>(),
        ))
        .unwrap();
        ui.wait_for("Run Multiple Attach Config")?;
        ui.press("Run Multiple Attach Config")?;
        ui.wait_for("id:attach.pid-100")?;
        ui.wait_for("id:attach.pid-200")?;
        assert_eq!(
            ui.screen().input_text("id:attach.filter")?,
            Some("com.example")
        );
        ui.press("id:attach.pid-200")?;
        ui.press("id:attach.go")?;
        ui.wait_for("pair")?;
        let starts = mock.starts.lock().unwrap();
        assert_eq!(starts.len(), 1);
        assert_eq!(starts[0].pid, Some(200));
        assert_eq!(starts[0].bundle_name, "com.example.worker");
        assert!(mock.installs.lock().unwrap().is_empty());
        Ok(())
    }
    #[test]
    fn device_switch_keeps_configured_filter_and_selects_new_device_target() -> Result<(), String> {
        let mock = Arc::new(ConfigMock::new(
            vec![
                config_device("target-1", "Phone One"),
                config_device("target-2", "Phone Two"),
            ],
            vec![
                (
                    "target-1",
                    vec![
                        config_process(100, "com.example.app"),
                        config_process(200, "com.example.worker"),
                    ],
                ),
                (
                    "target-2",
                    vec![
                        config_process(300, "com.example.app"),
                        config_process(400, "com.example.worker"),
                    ],
                ),
            ],
        ));
        let _restore = install_config_services(&mock);
        let mut ui = nsh_testing::Headless::start(nsh_engine::EngineConfig::new(
            nsh_testing::windowed_root::<ConfigAttachHarness>(),
        ))
        .unwrap();
        let gone = Duration::from_secs(1);
        ui.wait_for("Run Attach Config")?;
        ui.press("Run Attach Config")?;
        ui.wait_for("id:attach.pid-200")?;
        ui.press("id:attach.device")?;
        ui.wait_for("Phone Two [target-2]")?;
        ui.press("Phone Two [target-2]")?;
        ui.wait_for("id:attach.pid-400")?;
        ui.wait_for_gone("id:attach.pid-300", gone)?;
        ui.wait_for_gone("id:attach.pid-200", gone)?;
        assert_eq!(
            ui.screen().input_text("id:attach.filter")?,
            Some("com.example.worker")
        );
        assert!(ui.screen().enabled("id:attach.go")?);
        assert!(mock.starts.lock().unwrap().is_empty());
        ui.press("id:attach.go")?;
        ui.wait_for("pair")?;
        let starts = mock.starts.lock().unwrap();
        assert_eq!(starts.len(), 1);
        assert_eq!(starts[0].pid, Some(400));
        assert_eq!(starts[0].device_id, "target-2");
        assert_eq!(starts[0].bundle_name, "com.example.worker");
        assert!(mock.installs.lock().unwrap().is_empty());
        assert!(mock.launches.lock().unwrap().is_empty());
        Ok(())
    }
}
