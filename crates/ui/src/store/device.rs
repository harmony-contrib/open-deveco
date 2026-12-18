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
            s.selected_device_id = s
                .pending_emulator
                .take()
                .filter(online)
                .or_else(|| s.selected_device_id.take().filter(online))
                .or_else(|| {
                    list.iter()
                        .find(|d| d.state == DeviceState::Online)
                        .map(|d| d.id.clone())
                });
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

pub fn selected_device_id() -> Option<String> {
    state().with(|s| s.selected_device_id.clone())
}

pub fn select_device(device_id: String) {
    state().update(|s| {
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
}

pub fn clear_hilog() {
    state().update(|s| s.hilog_entries.clear());
}

pub fn filtered_hilog_entries() -> Vec<HiLogEntry> {
    state().with(|s| {
        let min_lvl = s.hilog_min_level;
        let query = s.hilog_filter.trim().to_ascii_lowercase();
        s.hilog_entries
            .iter()
            .filter(|entry| {
                if (entry.level as u8) < (min_lvl as u8) {
                    return false;
                }
                if query.is_empty() {
                    return true;
                }
                entry.tag.to_ascii_lowercase().contains(&query)
                    || entry.domain.to_ascii_lowercase().contains(&query)
                    || entry.message.to_ascii_lowercase().contains(&query)
                    || entry.pid.to_string().contains(&query)
            })
            .cloned()
            .collect()
    })
}

pub fn toggle_hilog() {
    let services = app_services();
    let (running, dev_id, toolchain) = state().with(|s| {
        (
            s.hilog_running,
            s.selected_device_id.clone().unwrap_or_default(),
            s.toolchain.clone(),
        )
    });
    if running {
        let _ = services.device.stop_hilog();
        state().update(|s| {
            s.hilog_running = false;
            s.status_message = StatusText::Key("status.hilog_stopped");
        });
        return;
    }

    services.device.configure_toolchain(&toolchain);
    match services.device.start_hilog(&dev_id, None) {
        Ok(()) => {
            state().update(|s| {
                s.hilog_running = true;
                s.show_bottom_panel = true;
                s.active_bottom_tab = BottomTab::HiLog;
                s.status_message = StatusText::Custom(
                    format!(
                        "{}{}",
                        nsh_core::t!("status.hilog_streaming"),
                        if dev_id.is_empty() {
                            "default"
                        } else {
                            &dev_id
                        }
                    )
                    .into(),
                );
            });
        }
        Err(err) => {
            state().update(|s| {
                s.hilog_running = false;
                s.status_message = StatusText::Custom(
                    format!(
                        "{}: {}",
                        nsh_core::t!("status.hilog_prefix"),
                        format_err_detail(&err)
                    )
                    .into(),
                );
                push_log(s, format!("[hilog] Start failed: {err}"));
            });
        }
    }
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
