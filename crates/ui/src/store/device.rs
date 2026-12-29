use std::sync::Arc;

use open_deveco_core::DeviceService;

use crate::services::app_services;

use super::*;

pub(crate) fn device_label(name: &str, id: &str) -> SharedString {
    // HDC fallback names already include the target, e.g. "serial [USB]"
    // or "Emulator (host:port)". Match whole IDs, not model substrings.
    if name.is_empty() {
        id.to_owned().into()
    } else if id.is_empty() || name.split([' ', '[', ']', '(', ')']).any(|part| part == id) {
        name.to_owned().into()
    } else {
        format!("{name} [{id}]").into()
    }
}

pub fn devices_refreshing() -> bool {
    state().with(|s| s.devices_refreshing)
}

pub fn refresh_devices() {
    discover_devices(app_services().device, true);
}

/// Hold the task at application scope: the menu or device window can close
/// before HDC responds. A toolchain change invalidates the previous result.
pub(crate) fn discover_devices(device: Arc<dyn DeviceService>, announce: bool) {
    if devices_refreshing() {
        return;
    }
    state().update(|s| s.devices_refreshing = true);
    crate::plugins::app_owner().run(|| {
        spawn(async move {
            loop {
                let (settings, revision) =
                    state().with_untracked(|s| (s.toolchain.clone(), s.emulator_revision));
                let service = device.clone();
                let result = blocking(move || service.list_devices())
                    .await
                    .map_err(|err| err.to_string())
                    .and_then(|result| result.map_err(|err| err.to_string()));
                if state()
                    .with_untracked(|s| s.toolchain != settings || s.emulator_revision != revision)
                {
                    continue;
                }
                state().update(|s| {
                    s.devices_refreshing = false;
                    apply_devices(s, result, announce);
                });
                super::view_debugging::sync();
                let missing: Vec<String> = state().with_untracked(|s| {
                    s.devices
                        .iter()
                        .filter(|d| {
                            d.state == DeviceState::Online && !s.device_versions.contains_key(&d.id)
                        })
                        .map(|d| d.id.clone())
                        .collect()
                });
                if !missing.is_empty() {
                    let meta_service = device.clone();
                    let fetched = blocking(move || {
                        missing
                            .into_iter()
                            .filter_map(|id| {
                                let hw = meta_service.device_hardware(&id).ok()?;
                                Some((id, hw))
                            })
                            .collect::<Vec<_>>()
                    })
                    .await;
                    if let Ok(rows) = fetched
                        && !rows.is_empty()
                    {
                        state().update(|s| {
                            for (id, hw) in rows {
                                if hw.api.is_some() {
                                    s.device_versions.entry(id.clone()).or_insert_with(|| {
                                        DeviceVersionMeta {
                                            os_version: None,
                                            api: hw.api,
                                        }
                                    });
                                }
                                if !hw.model.is_empty()
                                    && let Some(dev) = s.devices.iter_mut().find(|d| d.id == id)
                                    && (dev.name.trim().is_empty() || dev.name == dev.id)
                                {
                                    dev.name = hw.model;
                                }
                            }
                        });
                    }
                }
                break;
            }
        });
    });
}

const MAX_DEVICE_HISTORY: usize = 16;

fn record_disconnected(
    history: &mut Vec<DeviceInfo>,
    previous: &[DeviceInfo],
    current: &[DeviceInfo],
) {
    for dev in previous.iter().rev() {
        if dev.id.trim().is_empty() {
            continue;
        }
        if current.iter().any(|d| d.id == dev.id) {
            continue;
        }
        history.retain(|h| h.id != dev.id);
        let mut offline = dev.clone();
        offline.state = DeviceState::Offline;
        history.insert(0, offline);
    }
    history.retain(|h| !current.iter().any(|d| d.id == h.id));
    history.truncate(MAX_DEVICE_HISTORY);
}

fn apply_devices(s: &mut IdeState, result: Result<Vec<DeviceInfo>, String>, announce: bool) {
    // A failed refresh cannot validate the previous list. Invalidate its
    // deployment targets as well as its rows, retaining explicit selection mode.
    s.device_refresh_error = result.as_ref().err().cloned();
    let previous = std::mem::take(&mut s.devices);
    if !matches!(&result, Ok(list) if !list.is_empty()) {
        record_disconnected(&mut s.device_history, &previous, &[]);
        s.selected_device_id = None;
        if let Some(targets) = &mut s.run_devices {
            targets.clear();
        }
    }
    match result {
        Ok(list) if !list.is_empty() => {
            record_disconnected(&mut s.device_history, &previous, &list);
            let online = |id: &String| {
                list.iter()
                    .any(|d| d.id == *id && d.state == DeviceState::Online)
            };
            if let Some(emulator) = s.pending_emulator.take().filter(online) {
                s.run_devices = None;
                s.selected_device_id = Some(emulator);
            } else if let Some(targets) = &mut s.run_devices {
                // Never silently deploy to an unchecked replacement when
                // every device the user chose has disconnected.
                targets.retain(online);
                s.selected_device_id = targets.first().cloned();
            } else {
                s.selected_device_id = s.selected_device_id.take().filter(online).or_else(|| {
                    list.iter()
                        .find(|d| d.state == DeviceState::Online)
                        .map(|d| d.id.clone())
                });
            }
            s.devices = list;
            let found = format!(
                "{}{}",
                nsh_core::t!("status.devices_detected"),
                s.devices.len()
            );
            push_log(s, format!("[hdc] {found}"));
            if announce {
                s.status_message = StatusText::Custom(found.into());
            }
        }
        Ok(_) => {
            if announce {
                s.status_message = StatusText::Key("status.no_hdc_device");
            }
            push_log(s, format!("[hdc] {}", nsh_core::t!("status.no_hdc_device")));
        }
        Err(err) => {
            if announce {
                s.status_message = StatusText::Custom(
                    format!(
                        "{}: {}",
                        nsh_core::t!("status.hdc_prefix"),
                        format_err_detail(&err)
                    )
                    .into(),
                );
            }
            push_log(
                s,
                format!("[hdc] {}: {err}", nsh_core::t!("failures.device_refresh")),
            );
        }
    }
}

pub(crate) fn device_list_placeholder() -> SharedString {
    state().with(|s| match &s.device_refresh_error {
        Some(error) => format!(
            "{} · {}",
            nsh_core::t!("failures.device_refresh"),
            format_err_detail(error)
        )
        .into(),
        None => nsh_core::t!("panels.device_none").into(),
    })
}

pub fn devices() -> Vec<DeviceInfo> {
    state().with(|s| s.devices.clone())
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct DeviceVersionMeta {
    pub os_version: Option<String>,
    pub api: Option<u32>,
}

pub(crate) fn device_versions() -> std::collections::BTreeMap<String, DeviceVersionMeta> {
    state().with(|s| s.device_versions.clone())
}

pub(crate) fn format_device_version(
    meta: Option<&DeviceVersionMeta>,
    unknown_label: &str,
) -> String {
    let version = meta
        .and_then(|m| m.os_version.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let api = meta.and_then(|m| m.api);
    match (version, api) {
        (Some(v), Some(a)) => format!("{v} (API {a})"),
        (Some(v), None) => format!("{v} (API {unknown_label})"),
        (None, Some(a)) => format!("{unknown_label} (API {a})"),
        (None, None) => unknown_label.to_owned(),
    }
}

pub(crate) fn format_device_subtitle(id: &str, title: &str, version_text: &str) -> String {
    if title != id {
        format!("{id} · {version_text}")
    } else {
        version_text.to_owned()
    }
}

pub(crate) fn device_platforms()
-> std::collections::BTreeMap<String, open_deveco_core::DevicePlatform> {
    state().with(|s| s.device_platforms.clone())
}

#[allow(dead_code)]
pub(crate) fn set_device_platform(id: String, platform: open_deveco_core::DevicePlatform) {
    state().update(|s| {
        if platform == open_deveco_core::DevicePlatform::Unknown {
            s.device_platforms.remove(&id);
        } else {
            s.device_platforms.insert(id, platform);
        }
    });
}

/// Group online devices strictly by recorded platform metadata without guessing from names.
pub(crate) fn group_online_devices<'a>(
    online: &'a [&'a DeviceInfo],
    platforms: &std::collections::BTreeMap<String, open_deveco_core::DevicePlatform>,
) -> (
    Vec<&'a DeviceInfo>,
    Vec<&'a DeviceInfo>,
    Vec<&'a DeviceInfo>,
) {
    use open_deveco_core::DevicePlatform;
    let mut openharmony = Vec::new();
    let mut harmonyos = Vec::new();
    let mut unknown = Vec::new();
    for device in online {
        match platforms.get(&device.id).copied().unwrap_or_default() {
            DevicePlatform::OpenHarmony => openharmony.push(*device),
            DevicePlatform::HarmonyOs => harmonyos.push(*device),
            DevicePlatform::Unknown => unknown.push(*device),
        }
    }
    (openharmony, harmonyos, unknown)
}

pub fn device_history() -> Vec<DeviceInfo> {
    state().with(|s| s.device_history.clone())
}

pub fn remove_device_history(id: &str) {
    state().update(|s| {
        s.device_history.retain(|d| d.id != id);
    });
}

pub fn clear_device_history() {
    state().update(|s| {
        s.device_history.clear();
    });
}

pub(crate) fn run_targets() -> Vec<String> {
    state().with(|s| {
        s.run_devices
            .clone()
            .unwrap_or_else(|| s.selected_device_id.clone().into_iter().collect())
    })
}
pub(crate) fn set_run_targets(mut targets: Vec<String>) {
    targets.sort();
    targets.dedup();
    if targets.is_empty() {
        return;
    }
    state().update(|s| {
        if let Some(idx) = targets
            .iter()
            .position(|id| Some(id) == s.selected_device_id.as_ref())
        {
            targets.swap(0, idx);
        }
        s.pending_emulator = None;
        s.selected_device_id = targets.first().cloned();
        s.run_devices = Some(targets);
        s.reload = None;
    });
    super::view_debugging::sync();
}
pub fn selected_device_id() -> Option<String> {
    state().with(|s| s.selected_device_id.clone())
}

/// Consumers that can access a device must not pick an unchecked fallback.
pub(crate) fn selected_online_device() -> Option<String> {
    state().with(|s| {
        let id = s.selected_device_id.as_ref()?;
        if s.run_devices.as_ref().is_some_and(|ids| !ids.contains(id)) {
            return None;
        }
        s.devices
            .iter()
            .find(|d| d.id == *id && d.state == DeviceState::Online)
            .map(|d| d.id.clone())
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DeviceAction {
    HiLog,
    Shell,
    Files,
    Mirror,
    Inspector,
    Profiler,
    Apps,
    Install,
    Screenshot,
    Reconnect,
    Reboot,
}

impl DeviceAction {
    pub(crate) const ALL: [Self; 11] = [
        Self::HiLog,
        Self::Shell,
        Self::Files,
        Self::Mirror,
        Self::Inspector,
        Self::Profiler,
        Self::Apps,
        Self::Install,
        Self::Screenshot,
        Self::Reconnect,
        Self::Reboot,
    ];

    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::HiLog => "device_tools.open_hilog",
            Self::Shell => "device_tools.open_hdc_shell",
            Self::Files => "device_tools.files",
            Self::Mirror => "device_tools.mirror",
            Self::Inspector => "tabs.inspector",
            Self::Profiler => "tabs.profiler",
            Self::Apps => "device_tools.app_manager",
            Self::Install => "device_tools.install_pkg",
            Self::Screenshot => "device_tools.take_screenshot",
            Self::Reconnect => "device_tools.reconnect",
            Self::Reboot => "device_tools.reboot",
        }
    }

    pub(crate) fn test_key(self) -> &'static str {
        match self {
            Self::HiLog => "device_tools.open_hilog",
            Self::Shell => "terminal.hdc",
            Self::Files => "device_tools.files",
            Self::Mirror => "device_tools.mirror",
            Self::Inspector => "device_tools.inspector",
            Self::Profiler => "device_tools.profiler",
            Self::Apps => "device_tools.apps",
            Self::Install => "device_tools.install",
            Self::Screenshot => "device_tools.screenshot",
            Self::Reconnect => "device_tools.reconnect",
            Self::Reboot => "device_tools.reboot",
        }
    }
}

fn device_lifecycle(id: String, action: DeviceAction) {
    let service = app_services().device;
    let toolchain = current_toolchain();
    crate::plugins::background_task(
        move |_| {
            service.configure_toolchain(&toolchain);
            match action {
                DeviceAction::Reconnect => service.reconnect_device(&id),
                DeviceAction::Reboot => service.reboot_device(&id),
                _ => Ok(()),
            }
            .map_err(|e| e.to_string())
        },
        move |result| match result {
            Ok(()) => {
                if action == DeviceAction::Reconnect {
                    set_status_custom(nsh_core::t!("device_tools.reconnected").to_string());
                } else {
                    set_status_custom(nsh_core::t!("device_tools.rebooting").to_string());
                }
                refresh_devices();
            }
            Err(error) => super::notices::post_in(
                super::notices::NotificationGroup::Device,
                super::notices::Level::Error,
                error,
                None,
            ),
        },
    );
}

fn open_hilog_for(id: String) {
    let current = hilog::with(|tab| !tab.busy && tab.device.as_deref() == Some(id.as_str()));
    if !current {
        hilog::add();
        select_hilog_device(id);
    }
}

/// Route a per-device L4 action to its exact target serial.
pub(crate) fn device_action(id: String, action: DeviceAction) {
    if id.trim().is_empty() {
        return;
    }
    if matches!(action, DeviceAction::Reconnect | DeviceAction::Reboot) {
        device_lifecycle(id, action);
        return;
    }
    crate::projects::on_project(move || {
        if !devices()
            .iter()
            .any(|d| d.id == id && d.state == DeviceState::Online)
        {
            return;
        }
        select_device(id.clone());
        match action {
            DeviceAction::HiLog => {
                open_hilog_for(id);
                focus_hilog_panel();
            }
            DeviceAction::Shell => {
                #[cfg(feature = "terminal")]
                {
                    terminal::open_device_for(id);
                    state().update(|s| s.open_tool(BottomTab::Terminal));
                }
                #[cfg(not(feature = "terminal"))]
                let _ = id;
            }
            DeviceAction::Files => state().update(|s| s.open_tool(RightPanelTab::DeviceFiles)),
            DeviceAction::Mirror => state().update(|s| s.open_tool(BottomTab::ScreenMirroring)),
            DeviceAction::Inspector => state().update(|s| s.open_tool(BottomTab::Inspector)),
            DeviceAction::Profiler => state().update(|s| s.open_tool(BottomTab::Profiler)),
            DeviceAction::Apps => {
                crate::windows::device::open_apps_for(id);
                return;
            }
            DeviceAction::Install => {
                crate::windows::device::install_for(id);
                return;
            }
            DeviceAction::Screenshot => {
                crate::windows::device::screenshot_for(id);
                state().update(|s| s.open_tool(BottomTab::ScreenMirroring));
            }
            DeviceAction::Reconnect | DeviceAction::Reboot => unreachable!(),
        }
        set_device_window_open(false);
    });
}

pub fn select_device(device_id: String) {
    state().update(|s| {
        s.run_devices = None;
        s.pending_emulator = None;
        s.selected_device_id = Some(device_id.clone());
        s.status_message = StatusText::Custom(
            format!("{}{device_id}", nsh_core::t!("status.target_device")).into(),
        );
    });
    super::view_debugging::sync();
}

pub(crate) fn hilog_device() -> Option<String> {
    let selected = super::hilog::with(|f| f.device.clone());
    if let Some(id) = selected {
        return state()
            .with(|s| {
                s.devices
                    .iter()
                    .any(|d| d.id == id && d.state == DeviceState::Online)
            })
            .then_some(id);
    }
    selected_online_device()
}

pub(crate) fn select_hilog_device(id: String) {
    if super::hilog::with(|f| f.busy)
        || !state().with_untracked(|s| {
            s.devices
                .iter()
                .any(|d| d.id == id && d.state == DeviceState::Online)
        })
    {
        return;
    }
    super::hilog::select_device(id);
}

pub fn hilog_running() -> bool {
    super::hilog::with(|t| t.running)
}

pub fn hilog_min_level() -> HiLogLevel {
    super::hilog::with(|t| t.filters.criteria.min_level)
}

pub fn set_hilog_min_level(level: HiLogLevel) {
    super::hilog::edit(|f| f.criteria.min_level = level);
}

pub fn hilog_filter() -> String {
    super::hilog::with(|t| t.filters.criteria.query.clone())
}

pub fn set_hilog_filter(filter: String) {
    super::hilog::edit(|f| f.criteria.query = filter);
}

pub fn clear_hilog() {
    super::hilog::clear();
}

pub fn filtered_hilog_entries() -> Vec<HiLogEntry> {
    super::hilog::filtered()
}

pub fn toggle_hilog() {
    if !hilog_running() && crate::companion::needs_node() {
        return;
    }
    super::hilog::set_running(!hilog_running());
}

pub fn show_device_window() -> bool {
    state().with(|s| s.show_device_window)
}

pub fn open_device_window() {
    set_device_window_open(true);
}

pub fn toggle_device_window() {
    let will_open = state().with(|s| !s.show_device_window);
    set_device_window_open(will_open);
}

pub fn set_device_window_open(open: bool) {
    if open {
        refresh_devices();
        emulator::refresh(false);
    } else {
        emulator::dismiss();
        crate::windows::device::clear_tools();
    }
    state().update(|s| s.show_device_window = open);
}

pub(crate) fn focus_device_tool(id: String, tab: Option<BottomTab>) {
    // Closing the manager disposes its transient row owner. Route the action
    // on the originating project and close only after the dock has opened.
    crate::projects::on_project(move || {
        if !devices()
            .iter()
            .any(|d| d.id == id && d.state == open_deveco_core::DeviceState::Online)
        {
            return;
        }
        select_device(id);
        #[cfg(feature = "terminal")]
        if tab == Some(BottomTab::Terminal) {
            terminal::open_device();
        }
        state().update(|s| match tab {
            Some(tab) => s.open_tool(tab),
            None => s.open_tool(RightPanelTab::DeviceFiles),
        });
        set_device_window_open(false);
    })
}

pub fn focus_hilog_panel() {
    state().update(|s| s.open_tool(BottomTab::HiLog));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::{app_services, set_app_services};
    use nsh_engine::EngineConfig;
    use nsh_testing::Headless;
    use open_deveco_core::{
        AppServices, CoreResult, EmulatorCapabilities, EmulatorCommand, EmulatorInstance,
        EmulatorInventory, EmulatorService, EmulatorSpec, EmulatorStatus,
    };
    use std::{
        path::Path,
        sync::{
            Arc, Mutex,
            atomic::{AtomicBool, Ordering},
            mpsc,
        },
        time::Duration,
    };

    #[test]
    fn device_labels_show_the_target_id_once() {
        for (name, id, expected) in [
            ("", "usb1", "usb1"),
            ("usb1", "usb1", "usb1"),
            ("usb1 [USB]", "usb1", "usb1 [USB]"),
            (
                "Emulator (127.0.0.1:5555)",
                "127.0.0.1:5555",
                "Emulator (127.0.0.1:5555)",
            ),
            ("Phone [usb1]", "usb1", "Phone [usb1]"),
            ("Phone 12", "1", "Phone 12 [1]"),
        ] {
            assert_eq!(device_label(name, id).as_str(), expected);
        }
    }

    #[component]
    fn ToolbarDevices() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        seed_plugin_editor();
        let online = (0..25)
            .map(|i| DeviceInfo {
                id: format!("usb-{i}"),
                name: format!("Phone {i}"),
                state: DeviceState::Online,
                is_emulator: false,
            })
            .collect();
        state().update(|s| apply_devices(s, Ok(online), false));
        view()
            .size_full()
            .flex_col()
            .child(crate::workspace::device_menu(|| px(180.)))
            .child(text(|| format!("Selected {:?}", run_targets())))
            .child(crate::windows::troubleshoot::dialog())
    }

    #[test]
    fn short_device_popup_dispatches_to_the_project_and_scrolls_to_last_action()
    -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<ToolbarDevices>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = nsh_engine::Size::new(px(1160.), px(360.));
        let mut ui = Headless::start(config).unwrap();
        let trigger = "id:toolbar.device";
        let actions = "id:toolbar.device.actions";
        ui.wait_for(trigger)?;
        ui.press(trigger)?;
        ui.wait_for(actions)?;
        ui.press("text:Phone 2")?;
        ui.wait_for_gone(actions, Duration::from_secs(1))?;
        ui.wait_for(r#"Selected ["usb-2"]"#)?;
        ui.press(trigger)?;
        ui.wait_for(actions)?;
        ui.scroll(actions, px(2400.))?;
        let last = "Troubleshoot Device Connections";
        let viewport = ui.screen().layout(actions)?.unwrap().bounds;
        let row = ui.screen().layout(last)?.unwrap().bounds;
        assert!(
            viewport.top() >= px(0.) && viewport.bottom() <= px(360.),
            "{viewport:?}"
        );
        assert!(
            row.top() >= viewport.top() && row.bottom() <= viewport.bottom(),
            "{row:?} in {viewport:?}"
        );
        ui.press(last)?;
        ui.wait_for("id:hdc-ok")?;
        ui.press("id:hdc-ok")?;
        ui.wait_for(r#"Selected ["usb-2"]"#)
    }

    #[component]
    fn MultipleTargets() -> impl IntoElement {
        crate::i18n::init_i18n(LanguageOption::En);
        let refresh = |ids: &[&str]| {
            let online = ids
                .iter()
                .map(|id| DeviceInfo {
                    id: (*id).into(),
                    name: "Phone".into(),
                    is_emulator: false,
                    state: DeviceState::Online,
                })
                .collect();
            state().update(|s| apply_devices(s, Ok(online), false));
        };
        refresh(&["a", "b", "c"]);
        set_run_targets(vec!["b".into(), "a".into()]);
        view()
            .flex_col()
            .child(text(|| {
                format!("Targets {:?} {:?}", selected_device_id(), run_targets())
            }))
            .child(
                nsh_base::button()
                    .on_press(move || refresh(&["b", "c"]))
                    .child(text("Disconnect one")),
            )
            .child(
                nsh_base::button()
                    .on_press(move || refresh(&["c"]))
                    .child(text("Disconnect all")),
            )
            .child(
                nsh_base::button()
                    .on_press(move || select_device("c".into()))
                    .child(text("Use c")),
            )
    }
    #[test]
    fn selected_targets_do_not_fall_back_to_unchecked_devices() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
            MultipleTargets,
        >()))
        .unwrap();
        app.wait_for(r#"Targets Some("a") ["a", "b"]"#)?;
        app.press("Disconnect one")?;
        app.wait_for(r#"Targets Some("b") ["b"]"#)?;
        app.press("Disconnect all")?;
        app.wait_for("Targets None []")?;
        app.press("Use c")?;
        app.wait_for(r#"Targets Some("c") ["c"]"#)
    }

    fn log_entry(message: &str) -> HiLogEntry {
        HiLogEntry {
            raw: message.into(),
            message: message.into(),
            timestamp: String::new(),
            pid: 7,
            tid: 12,
            tag: "JSApp".into(),
            domain: "A03d00".into(),
            level: HiLogLevel::Info,
        }
    }

    #[component]
    fn LogTargets() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        let devices = ["a", "b", "c"]
            .into_iter()
            .map(|id| DeviceInfo {
                id: id.into(),
                name: "Phone".into(),
                is_emulator: false,
                state: DeviceState::Online,
            })
            .collect();
        state().update(|s| {
            apply_devices(s, Ok(devices), false);
        });
        crate::store::hilog::seed(log_entry("previous phone output"));
        set_run_targets(vec!["a".into(), "b".into()]);
        view()
            .flex_col()
            .w_full()
            .h_full()
            .child(text(|| {
                format!(
                    "Deploy: {} · log: {}",
                    run_targets().join(","),
                    hilog_device().unwrap_or_default()
                )
            }))
            .child(crate::panels::hilog::hilog_panel())
    }

    #[test]
    fn hilog_distinguishes_empty_filters_from_an_unavailable_device() -> Result<(), String> {
        let mut app =
            Headless::start(EngineConfig::new(nsh_testing::windowed_root::<LogTargets>())).unwrap();
        app.wait_for("previous phone output")?;
        app.type_text("id:hilog.query", "missing")?;
        app.wait_for("No logs match the current filters.")?;
        app.press("Phone [a]")?;
        app.press("Phone [c]")?;
        app.wait_for("HiLog capture is stopped.")?;
        Ok(())
    }

    #[test]
    fn hilog_target_changes_without_replacing_the_run_device_set() -> Result<(), String> {
        let mut app =
            Headless::start(EngineConfig::new(nsh_testing::windowed_root::<LogTargets>())).unwrap();
        app.wait_for("Deploy: a,b · log: a")?;
        app.wait_for("previous phone output")?;
        app.press("Phone [a]")?;
        app.wait_for("Phone [c]")?;
        app.press("Phone [c]")?;
        app.wait_for("Deploy: a,b · log: c")?;
        app.wait_for_gone("previous phone output", Duration::from_secs(1))
    }

    struct BufferedDevice(Mutex<Vec<HiLogEntry>>);

    impl DeviceService for BufferedDevice {
        fn name(&self) -> &'static str {
            "buffered"
        }

        fn list_devices(&self) -> CoreResult<Vec<DeviceInfo>> {
            unreachable!()
        }

        fn install_package(&self, _: &str, _: &Path) -> CoreResult<()> {
            unreachable!()
        }

        fn drain_hilog(&self) -> Vec<HiLogEntry> {
            std::mem::take(&mut *self.0.lock().unwrap())
        }
    }

    #[component]
    fn StreamSwitch() -> impl IntoElement {
        use crate::store::hilog;
        hilog::started("a", false);
        hilog::switch_pending();
        // HDC can already have produced rows for the new target by the
        // time the UI processes the start notification.
        let device = BufferedDevice(Mutex::new(vec![log_entry("first row on b")]));
        assert!(hilog::source().is_none());
        assert!(hilog::drain(&device).is_empty());
        hilog::started("b", true);
        assert_eq!(hilog::source().as_deref(), Some("b"));
        assert_eq!(hilog::drain(&device), vec![log_entry("first row on b")]);
        assert!(hilog::drain(&device).is_empty());
        text("Stream switched")
    }

    #[test]
    fn hilog_preserves_the_first_entries_of_a_switching_stream() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(
            nsh_testing::windowed_root::<StreamSwitch>(),
        ))
        .unwrap();
        app.wait_for("Stream switched")
    }

    #[component]
    fn ConsoleHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        state().update(|s| {
            s.debug_console_logs = vec!["trace hello".into(), "value 42".into()];
            s.debug_eval_input = "x + 1".into();
        });
        crate::store::hilog::seed(log_entry("system log"));
        view()
            .flex_col()
            .w_full()
            .h_full()
            .child(text(|| {
                format!(
                    "HiLog {} · eval {}",
                    filtered_hilog_entries().len(),
                    debug_eval_input()
                )
            }))
            .child(crate::panels::debug_panel())
    }

    #[test]
    fn console_search_and_clear_leave_the_evaluation_and_hilog_intact() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
            ConsoleHarness,
        >()))
        .unwrap();
        app.set_viewport(nsh_engine::Size::new(px(1280.), px(580.)))?;
        app.wait_for("Console")?;
        app.press("Console")?;
        app.wait_for("value 42")?;
        app.press("Find in Console")?;
        app.type_text("id:debug-filter-field", "hello")?;
        app.wait_for_gone("value 42", Duration::from_secs(1))?;
        app.wait_for("trace hello")?;
        app.press("id:debugger.clear")?;
        app.wait_for_gone("trace hello", Duration::from_secs(1))?;
        app.wait_for("HiLog 1 · eval x + 1")
    }

    struct DelayedDevice(Mutex<mpsc::Receiver<CoreResult<()>>>);

    impl DeviceService for DelayedDevice {
        fn name(&self) -> &'static str {
            "delayed"
        }

        fn list_devices(&self) -> CoreResult<Vec<DeviceInfo>> {
            self.0
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(5))
                .unwrap()?;
            Ok(vec![DeviceInfo {
                id: "test-device".into(),
                name: "Phone".into(),
                is_emulator: false,
                state: DeviceState::Online,
            }])
        }

        fn install_package(&self, _: &str, _: &Path) -> CoreResult<()> {
            unreachable!()
        }
    }

    #[component]
    fn DeviceHarness() -> impl IntoElement {
        crate::i18n::init_i18n(LanguageOption::En);
        let (finish, wait) = mpsc::channel();
        let service = Arc::new(DelayedDevice(Mutex::new(wait)));
        view()
            .flex_col()
            .child(
                nsh_base::button()
                    .on_press(move || discover_devices(service.clone(), false))
                    .child(text("Refresh")),
            )
            .child(when(devices_refreshing, move || {
                let finish = finish.clone();
                let timeout = finish.clone();
                view()
                    .flex_col()
                    .child(
                        nsh_base::button()
                            .on_press(move || finish.send(Ok(())).unwrap())
                            .child(text("Complete")),
                    )
                    .child(
                        nsh_base::button()
                            .on_press(move || {
                                timeout
                                    .send(Err(open_deveco_core::CoreError::ProcessFailed(
                                        "HDC timed out".into(),
                                    )))
                                    .unwrap()
                            })
                            .child(text("Timeout")),
                    )
            }))
            .child(when(
                || devices().is_empty(),
                || text(device_list_placeholder),
            ))
            .child(text(|| selected_device_id().unwrap_or_default()))
    }

    #[test]
    fn device_refresh_accepts_input_while_waiting_and_coalesces_clicks() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(
            nsh_testing::windowed_root::<DeviceHarness>(),
        ))
        .unwrap();
        app.wait_for("Refresh")?;
        app.press("Refresh")?;
        app.wait_for("Complete")?;
        app.press("Refresh")?;
        app.press("Complete")?;
        app.wait_for("test-device")?;
        app.press("Refresh")?;
        app.wait_for("Timeout")?;
        app.press("Timeout")?;
        let failure = "Could not refresh the device list · process failed: HDC timed out";
        app.wait_for(failure)?;
        app.wait_for_gone("test-device", Duration::from_secs(1))?;
        app.wait_for_gone("Complete", Duration::from_secs(1))?;
        app.press("Refresh")?;
        app.wait_for("Complete")?;
        app.press("Complete")?;
        app.wait_for("test-device")?;
        app.wait_for_gone(failure, Duration::from_secs(1))?;
        app.wait_for_gone("Complete", Duration::from_secs(1))
    }

    struct Restore(AppServices);
    impl Drop for Restore {
        fn drop(&mut self) {
            set_app_services(self.0.clone());
        }
    }

    #[derive(Default)]
    struct ToolbarEmulatorService {
        running: AtomicBool,
        starts: Mutex<Vec<(String, bool)>>,
    }

    impl ToolbarEmulatorService {
        fn instance(&self) -> EmulatorInstance {
            let running = self.running.load(Ordering::SeqCst);
            EmulatorInstance {
                id: "device".into(),
                spec: EmulatorSpec {
                    host_audio: false,
                    name: "Atlas Phone".into(),
                    provider: open_deveco_core::EmulatorBackend::OhosQemu,
                    version: "test".into(),
                    arch: "arm64".into(),
                    kind: "phone".into(),
                    api_version: None,
                    cpu: 2,
                    memory_mb: 1024,
                    storage_gb: 2,
                    width: 720,
                    height: 1280,
                    image: "fixture".into(),
                },
                status: if running {
                    EmulatorStatus::Running
                } else {
                    EmulatorStatus::Stopped
                },
                hdc_port: running.then_some(10001),
                pid: running.then_some(123),
                detail: if running {
                    "127.0.0.1:10001".into()
                } else {
                    String::new()
                },
            }
        }
    }

    impl DeviceService for ToolbarEmulatorService {
        fn name(&self) -> &'static str {
            "toolbar-emulator"
        }
        fn emulators(&self) -> Option<&dyn EmulatorService> {
            Some(self)
        }
        fn list_devices(&self) -> CoreResult<Vec<DeviceInfo>> {
            Ok(vec![DeviceInfo {
                id: "127.0.0.1:10001".into(),
                name: "Local".into(),
                is_emulator: true,
                state: if self.running.load(Ordering::SeqCst) {
                    DeviceState::Online
                } else {
                    DeviceState::Offline
                },
            }])
        }
        fn install_package(&self, _: &str, _: &Path) -> CoreResult<()> {
            unreachable!()
        }
    }

    impl EmulatorService for ToolbarEmulatorService {
        fn capabilities(&self, _: &str) -> CoreResult<EmulatorCapabilities> {
            Ok(Default::default())
        }
        fn inventory(&self) -> EmulatorInventory {
            EmulatorInventory {
                directory: Path::new("/tmp/emulators").into(),
                instances: vec![self.instance()],
                ..Default::default()
            }
        }
        fn execute(&self, cmd: EmulatorCommand) -> CoreResult<()> {
            if let EmulatorCommand::Start(id, cold) = cmd {
                self.starts.lock().unwrap().push((id, cold));
                self.running.store(true, Ordering::SeqCst);
            }
            Ok(())
        }
        fn cancel_download(&self) {}
        fn startup_log(&self, _: &str) -> CoreResult<String> {
            Ok(String::new())
        }
        fn shutdown(&self) {}
    }

    #[component]
    fn EmulatorMenuHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        let _poll = set_interval(Duration::from_millis(30), crate::store::emulator::poll);
        view()
            .size_full()
            .flex_col()
            .child(crate::controls::secondary_button(
                "Refresh Emulators",
                || crate::store::emulator::refresh(false),
            ))
            .child(crate::workspace::device_menu(|| px(260.)))
            .child(text(|| {
                format!("Selected {:?}", crate::store::selected_device_id())
            }))
            .child(text(crate::store::device_summary))
    }

    #[test]
    fn toolbar_available_emulator_starts_and_selects_its_serial() -> Result<(), String> {
        let old = app_services();
        let service = Arc::new(ToolbarEmulatorService::default());
        let _restore = Restore(old.clone());
        set_app_services(AppServices {
            device: service.clone(),
            ..old
        });
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<EmulatorMenuHarness>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(px(900.), px(520.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("Refresh Emulators")?;
        app.press("Refresh Emulators")?;
        app.wait_for("id:toolbar.device")?;
        app.press("id:toolbar.device")?;
        app.wait_for("Available Devices")?;
        app.wait_for("toolbar.emulator.row-device")?;
        app.wait_for("toolbar.emulator.cold-device")?;
        app.press("toolbar.emulator.start-device")?;
        app.wait_until("Start requested", Duration::from_secs(3), |_| {
            !service.starts.lock().unwrap().is_empty()
        })?;
        assert_eq!(
            service.starts.lock().unwrap().as_slice(),
            [("device".to_string(), false)]
        );
        app.wait_for("Selected Some(\"127.0.0.1:10001\")")
    }

    #[test]
    fn device_history_preserves_disconnected_merges_reconnected_and_clears() {
        let mut history = Vec::new();
        let phone = DeviceInfo {
            id: "dev-phone-1".into(),
            name: "Mate Phone".into(),
            is_emulator: false,
            state: DeviceState::Online,
        };
        let tablet = DeviceInfo {
            id: "dev-tablet-2".into(),
            name: "MatePad".into(),
            is_emulator: false,
            state: DeviceState::Online,
        };

        // Online -> disappear (empty scan) -> preserved in history as Offline.
        let previous = vec![phone.clone(), tablet.clone()];
        record_disconnected(&mut history, &previous, &[]);
        assert_eq!(history.len(), 2);
        assert_eq!(history[0].id, "dev-phone-1");
        assert_eq!(history[0].state, DeviceState::Offline);
        assert_eq!(history[1].id, "dev-tablet-2");
        assert_eq!(history[1].state, DeviceState::Offline);

        // Reconnect phone -> merged cleanly by stable ID with zero duplicates.
        record_disconnected(&mut history, &[], std::slice::from_ref(&phone));
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].id, "dev-tablet-2");

        // Re-record phone disconnecting while already offline -> still zero duplicates.
        record_disconnected(&mut history, std::slice::from_ref(&phone), &[]);
        record_disconnected(&mut history, std::slice::from_ref(&phone), &[]);
        assert_eq!(history.len(), 2);
        assert_eq!(history[0].id, "dev-phone-1");
        assert_eq!(history[1].id, "dev-tablet-2");

        // Bounded history cap & explicit removal.
        let many: Vec<_> = (0..(MAX_DEVICE_HISTORY + 4))
            .map(|i| DeviceInfo {
                id: format!("dev-{i}"),
                name: format!("Device {i}"),
                is_emulator: false,
                state: DeviceState::Online,
            })
            .collect();
        record_disconnected(&mut history, &many, &[]);
        assert_eq!(history.len(), MAX_DEVICE_HISTORY);

        let first = history[0].id.clone();
        history.retain(|d| d.id != first);
        assert_eq!(history.len(), MAX_DEVICE_HISTORY - 1);
        history.clear();
        assert!(history.is_empty());
    }

    #[test]
    fn groups_online_devices_strictly_by_platform_metadata() {
        use open_deveco_core::DevicePlatform;
        let d_oh = DeviceInfo {
            id: "oh-1".into(),
            name: "RK3568".into(),
            is_emulator: false,
            state: DeviceState::Online,
        };
        let d_hmos = DeviceInfo {
            id: "hmos-1".into(),
            name: "Pura 70".into(),
            is_emulator: false,
            state: DeviceState::Online,
        };
        // Even with a HarmonyOS-sounding model name, missing OS metadata stays Unknown.
        let d_unknown = DeviceInfo {
            id: "unk-1".into(),
            name: "Mate 60 Pro".into(),
            is_emulator: false,
            state: DeviceState::Online,
        };
        let mut platforms = std::collections::BTreeMap::new();
        platforms.insert(
            "oh-1".into(),
            DevicePlatform::from_os_fullname("OpenHarmony-5.0.1"),
        );
        platforms.insert(
            "hmos-1".into(),
            DevicePlatform::from_os_fullname("HarmonyOS-5.0.0.102"),
        );
        assert_eq!(
            DevicePlatform::from_os_fullname("Mate 60 Pro"),
            DevicePlatform::Unknown
        );
        assert_eq!(
            DevicePlatform::from_os_fullname(""),
            DevicePlatform::Unknown
        );

        let refs = vec![&d_oh, &d_hmos, &d_unknown];
        let (oh, hmos, unk) = group_online_devices(&refs, &platforms);
        assert_eq!(oh.len(), 1);
        assert_eq!(oh[0].id, "oh-1");
        assert_eq!(hmos.len(), 1);
        assert_eq!(hmos[0].id, "hmos-1");
        assert_eq!(unk.len(), 1);
        assert_eq!(unk[0].id, "unk-1");
    }

    #[test]
    fn formats_device_versions_without_guessing_missing_metadata() {
        let full_a = DeviceVersionMeta {
            os_version: Some("5.0.0.102".into()),
            api: Some(12),
        };
        let full_b = DeviceVersionMeta {
            os_version: Some("5.1.0.110".into()),
            api: Some(15),
        };
        assert_ne!(
            format_device_version(Some(&full_a), "Unknown version"),
            format_device_version(Some(&full_b), "Unknown version")
        );
        assert_eq!(
            format_device_version(Some(&full_a), "Unknown version"),
            "5.0.0.102 (API 12)"
        );
        assert_eq!(
            format_device_version(
                Some(&DeviceVersionMeta {
                    os_version: Some("5.0.0.102".into()),
                    api: None,
                }),
                "Unknown version",
            ),
            "5.0.0.102 (API Unknown version)"
        );
        assert_eq!(
            format_device_version(
                Some(&DeviceVersionMeta {
                    os_version: None,
                    api: Some(12),
                }),
                "Unknown version",
            ),
            "Unknown version (API 12)"
        );
        assert_eq!(
            format_device_version(None, "Unknown version"),
            "Unknown version"
        );
        assert_eq!(
            format_device_subtitle("dev-1", "Mate Phone", "5.0.0.102 (API 12)"),
            "dev-1 · 5.0.0.102 (API 12)"
        );
        assert_eq!(
            format_device_subtitle("dev-1", "dev-1", "Unknown version"),
            "Unknown version"
        );
    }
}
