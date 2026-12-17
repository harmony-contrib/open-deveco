use crate::services::app_services;

use super::*;

pub fn refresh_devices() {
    let services = app_services();
    let toolchain = state().with(|s| s.toolchain.clone());
    services.device.configure_toolchain(&toolchain);

    state().update(|s| match services.device.list_devices() {
        Ok(list) if !list.is_empty() => {
            let keep = s
                .selected_device_id
                .as_deref()
                .filter(|id| list.iter().any(|d| d.id == *id))
                .map(ToOwned::to_owned)
                .or_else(|| {
                    list.iter()
                        .find(|d| d.state == DeviceState::Online)
                        .or_else(|| list.first())
                        .map(|d| d.id.clone())
                });
            s.selected_device_id = keep.clone();
            s.device_summary = format_device_summary(&list, keep.as_deref());
            s.devices = list;
            s.status_message = StatusText::Custom(
                format!(
                    "{}{}",
                    nsh_core::t!("status.devices_detected"),
                    s.devices.len()
                )
                .into(),
            );
            push_log(s, format!("[hdc] Found {} device(s)", s.devices.len()));
        }
        Ok(_) => {
            s.devices.clear();
            s.selected_device_id = None;
            s.device_summary = nsh_core::t!("status.no_device").into();
            s.status_message = StatusText::Key("status.no_hdc_device");
            push_log(s, "[hdc] No connected device found");
        }
        Err(err) => {
            s.status_message = StatusText::Custom(
                format!(
                    "{}: {}",
                    nsh_core::t!("status.hdc_prefix"),
                    format_err_detail(&err)
                )
                .into(),
            );
            push_log(s, format!("[hdc] Device refresh failed: {err}"));
        }
    });
}

pub fn devices() -> Vec<DeviceInfo> {
    state().with(|s| s.devices.clone())
}

pub fn selected_device_id() -> Option<String> {
    state().with(|s| s.selected_device_id.clone())
}

pub fn select_device(device_id: String) {
    state().update(|s| {
        s.selected_device_id = Some(device_id.clone());
        s.device_summary = format_device_summary(&s.devices, Some(&device_id));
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
    refresh_devices();
    state().update(|s| s.show_device_window = true);
}

pub fn toggle_device_window() {
    let will_open = state().with(|s| !s.show_device_window);
    if will_open {
        refresh_devices();
    }
    state().update(|s| s.show_device_window = will_open);
}

pub fn set_device_window_open(open: bool) {
    if open {
        refresh_devices();
    }
    state().update(|s| s.show_device_window = open);
}

pub fn focus_hilog_panel() {
    state().update(|s| {
        s.show_bottom_panel = true;
        s.active_bottom_tab = BottomTab::HiLog;
    });
}
