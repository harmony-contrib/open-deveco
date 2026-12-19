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
                break;
            }
        });
    });
}

fn apply_devices(s: &mut IdeState, result: Result<Vec<DeviceInfo>, String>, announce: bool) {
    match result {
        Ok(list) if !list.is_empty() => {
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
            if announce {
                s.status_message = StatusText::Custom(
                    format!(
                        "{}{}",
                        nsh_core::t!("status.devices_detected"),
                        s.devices.len()
                    )
                    .into(),
                );
            }
            push_log(s, format!("[hdc] Found {} device(s)", s.devices.len()));
        }
        Ok(_) => {
            s.devices.clear();
            s.selected_device_id = None;
            if let Some(targets) = &mut s.run_devices {
                targets.clear();
            }
            if announce {
                s.status_message = StatusText::Key("status.no_hdc_device");
            }
            push_log(s, "[hdc] No connected device found");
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
            push_log(s, format!("[hdc] Device refresh failed: {err}"));
        }
    }
}

pub fn devices() -> Vec<DeviceInfo> {
    state().with(|s| s.devices.clone())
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

pub fn select_device(device_id: String) {
    state().update(|s| {
        s.run_devices = None;
        s.pending_emulator = None;
        s.selected_device_id = Some(device_id.clone());
        s.status_message = StatusText::Custom(
            format!("{}{device_id}", nsh_core::t!("status.target_device")).into(),
        );
    });
}

pub fn hilog_running() -> bool {
    state().with(|s| s.hilog_running)
}

pub fn hilog_min_level() -> HiLogLevel {
    state().with(|s| s.hilog_min_level)
}

pub fn set_hilog_min_level(level: HiLogLevel) {
    state().update(|s| s.hilog_min_level = level);
}

pub fn hilog_filter() -> String {
    state().with(|s| s.hilog_filter.clone())
}

pub fn set_hilog_filter(filter: String) {
    state().update(|s| s.hilog_filter = filter);
    super::hilog::compile();
}

pub fn clear_hilog() {
    state().update(|s| s.hilog_entries.clear());
}

pub fn filtered_hilog_entries() -> Vec<HiLogEntry> {
    super::hilog::filtered()
}

pub fn toggle_hilog() {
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

pub fn focus_hilog_panel() {
    state().update(|s| {
        s.show_bottom_panel = true;
        s.active_bottom_tab = BottomTab::HiLog;
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_engine::EngineConfig;
    use nsh_testing::Headless;
    use open_deveco_core::CoreResult;
    use std::{path::Path, sync::mpsc, time::Duration};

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

    struct DelayedDevice(Mutex<mpsc::Receiver<()>>);

    impl DeviceService for DelayedDevice {
        fn name(&self) -> &'static str {
            "delayed"
        }

        fn list_devices(&self) -> CoreResult<Vec<DeviceInfo>> {
            self.0
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(5))
                .unwrap();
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
                nsh_base::button()
                    .on_press(move || finish.send(()).unwrap())
                    .child(text("Complete"))
            }))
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
        app.wait_for_gone("Complete", Duration::from_secs(1))
    }
}
