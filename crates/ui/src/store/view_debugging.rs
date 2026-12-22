//! Live ArkUI view debugging toggles for the selected online device.
use open_deveco_core::{DeviceState, ViewDebuggingFeature};

use super::*;

#[derive(Clone, Debug, Default)]
pub(crate) struct State {
    pub(super) target: Option<String>,
    pub(super) overdraw: Option<bool>,
    pub(super) color_cache: Option<bool>,
    pub(super) view_boundary: Option<bool>,
    pub(super) view_updates: Option<bool>,
    pub(super) revision: u64,
}

fn field(s: &IdeState, feature: ViewDebuggingFeature) -> Option<bool> {
    match feature {
        ViewDebuggingFeature::Overdraw => s.view_debugging.overdraw,
        ViewDebuggingFeature::ColorCache => s.view_debugging.color_cache,
        ViewDebuggingFeature::ShowViewBoundary => s.view_debugging.view_boundary,
        ViewDebuggingFeature::ShowViewUpdates => s.view_debugging.view_updates,
    }
}

fn set_field(s: &mut IdeState, feature: ViewDebuggingFeature, value: Option<bool>) {
    match feature {
        ViewDebuggingFeature::Overdraw => s.view_debugging.overdraw = value,
        ViewDebuggingFeature::ColorCache => s.view_debugging.color_cache = value,
        ViewDebuggingFeature::ShowViewBoundary => s.view_debugging.view_boundary = value,
        ViewDebuggingFeature::ShowViewUpdates => s.view_debugging.view_updates = value,
    }
}

fn availability(s: &IdeState) -> Result<(String, String), &'static str> {
    let Some(id) = s.selected_device_id.as_ref() else {
        return Err("view_debugging.no_device");
    };
    if s.run_devices.as_ref().is_some_and(|ids| !ids.contains(id)) {
        return Err("view_debugging.no_device");
    }
    let Some(device) = s.devices.iter().find(|device| &device.id == id) else {
        return Err("view_debugging.no_device");
    };
    if device.state != DeviceState::Online {
        return Err("view_debugging.no_device");
    }
    if device.is_emulator {
        return Err("view_debugging.emulator");
    }
    let label = if device.name.is_empty() {
        device.id.clone()
    } else if device.id.is_empty()
        || device
            .name
            .split([' ', '[', ']', '(', ')'])
            .any(|part| part == device.id)
    {
        device.name.clone()
    } else {
        format!("{} [{}]", device.name, device.id)
    };
    Ok((device.id.clone(), label))
}

pub(crate) fn available_target() -> Option<String> {
    state().with(|s| availability(s).ok().map(|(id, _)| id))
}

fn feature_label(feature: ViewDebuggingFeature) -> String {
    match feature {
        ViewDebuggingFeature::ColorCache => nsh_core::t!("view_debugging.color_cache").to_string(),
        ViewDebuggingFeature::Overdraw => nsh_core::t!("view_debugging.overdraw").to_string(),
        ViewDebuggingFeature::ShowViewBoundary => {
            nsh_core::t!("view_debugging.show_view_boundary").to_string()
        }
        ViewDebuggingFeature::ShowViewUpdates => {
            nsh_core::t!("view_debugging.show_view_updates").to_string()
        }
    }
}

fn detail(feature: ViewDebuggingFeature) -> String {
    state().with(|s| match availability(s) {
        Ok((_, label)) => {
            nsh_core::t!("view_debugging.target", device = label.as_str()).to_string()
        }
        Err(key) => match feature {
            ViewDebuggingFeature::Overdraw => nsh_core::t!(key).to_string(),
            _ => {
                let label = feature_label(feature);
                match key {
                    "view_debugging.no_device" => {
                        nsh_core::t!("view_debugging.no_device_feature", feature = label.as_str())
                            .to_string()
                    }
                    "view_debugging.emulator" => {
                        nsh_core::t!("view_debugging.emulator_feature", feature = label.as_str())
                            .to_string()
                    }
                    _ => nsh_core::t!(key).to_string(),
                }
            }
        },
    })
}

pub(crate) fn menu_detail() -> String {
    detail(ViewDebuggingFeature::Overdraw)
}

pub(crate) fn view_boundary_detail() -> String {
    detail(ViewDebuggingFeature::ShowViewBoundary)
}

pub(crate) fn view_updates_detail() -> String {
    detail(ViewDebuggingFeature::ShowViewUpdates)
}

pub(crate) fn color_cache_detail() -> String {
    detail(ViewDebuggingFeature::ColorCache)
}

fn feature_active(feature: ViewDebuggingFeature) -> bool {
    state().with(|s| {
        let Ok((id, _)) = availability(s) else {
            return false;
        };
        s.view_debugging.target.as_deref() == Some(id.as_str()) && field(s, feature) == Some(true)
    })
}

pub(crate) fn overdraw_active() -> bool {
    feature_active(ViewDebuggingFeature::Overdraw)
}

pub(crate) fn color_cache_active() -> bool {
    feature_active(ViewDebuggingFeature::ColorCache)
}

pub(crate) fn view_boundary_active() -> bool {
    feature_active(ViewDebuggingFeature::ShowViewBoundary)
}

pub(crate) fn view_updates_active() -> bool {
    feature_active(ViewDebuggingFeature::ShowViewUpdates)
}

/// Keep the cached switch in sync with the currently selected device.
/// Moving to another device clears the old state before reading the new one.
pub(crate) fn sync() {
    let target = state().with_untracked(|s| availability(s).ok().map(|(id, _)| id));
    if state().with_untracked(|s| s.view_debugging.target == target) {
        return;
    }
    let revision = state().with_untracked(|s| s.view_debugging.revision.wrapping_add(1));
    state().update(|s| {
        s.view_debugging.target = target.clone();
        s.view_debugging.overdraw = None;
        s.view_debugging.color_cache = None;
        s.view_debugging.view_boundary = None;
        s.view_debugging.view_updates = None;
        s.view_debugging.revision = revision;
    });
    if let Some(device) = target {
        let service = app_services().device;
        let id = device.clone();
        crate::plugins::app_owner().run(|| {
            spawn(async move {
                let results = blocking(move || {
                    [
                        ViewDebuggingFeature::Overdraw,
                        ViewDebuggingFeature::ColorCache,
                        ViewDebuggingFeature::ShowViewBoundary,
                        ViewDebuggingFeature::ShowViewUpdates,
                    ]
                    .map(|feature| {
                        let result = service
                            .view_debugging_enabled(&id, feature)
                            .map_err(|error| error.to_string());
                        (feature, result)
                    })
                })
                .await
                .map_err(|error| error.to_string());
                state().update(|s| {
                    if s.view_debugging.revision != revision
                        || s.view_debugging.target.as_deref() != Some(device.as_str())
                    {
                        return;
                    }
                    match results {
                        Ok(results) => {
                            for (feature, result) in results {
                                match result {
                                    Ok(enabled) => set_field(s, feature, Some(enabled)),
                                    Err(error) => {
                                        log::warn!(
                                            "view debugging query failed for {device}: {error}"
                                        );
                                        set_field(s, feature, None);
                                    }
                                }
                            }
                        }
                        Err(error) => {
                            log::warn!("view debugging query failed for {device}: {error}");
                            for feature in [
                                ViewDebuggingFeature::Overdraw,
                                ViewDebuggingFeature::ColorCache,
                                ViewDebuggingFeature::ShowViewBoundary,
                                ViewDebuggingFeature::ShowViewUpdates,
                            ] {
                                set_field(s, feature, None);
                            }
                        }
                    }
                });
            });
        });
    }
}

fn toggle_feature(feature: ViewDebuggingFeature, failure_key: &'static str) {
    let Some((device, label)) = state().with_untracked(|s| availability(s).ok()) else {
        return;
    };
    let previous = state().with_untracked(|s| {
        if s.view_debugging.target.as_deref() == Some(device.as_str()) {
            field(s, feature)
        } else {
            None
        }
    });
    let desired = !previous.unwrap_or(false);
    let revision = state().with_untracked(|s| s.view_debugging.revision.wrapping_add(1));
    state().update(|s| {
        s.view_debugging.target = Some(device.clone());
        set_field(s, feature, Some(desired));
        s.view_debugging.revision = revision;
    });
    let service = app_services().device;
    let id = device.clone();
    crate::plugins::app_owner().run(|| {
        spawn(async move {
            let result = blocking(move || service.set_view_debugging(&id, feature, desired))
                .await
                .map_err(|error| error.to_string())
                .and_then(|result| result.map_err(|error| error.to_string()));
            let mut failure = None;
            state().update(|s| {
                if s.view_debugging.revision != revision
                    || s.view_debugging.target.as_deref() != Some(device.as_str())
                {
                    return;
                }
                match result.clone() {
                    Ok(()) => set_field(s, feature, Some(desired)),
                    Err(error) => {
                        set_field(s, feature, previous);
                        failure = Some(error);
                    }
                }
            });
            if let Some(error) = failure {
                let message = format!("{} · {error}", nsh_core::t!(failure_key));
                super::notices::post(super::notices::Level::Error, message, None);
                log::warn!("view debugging update failed for {label}: {error}");
            }
        });
    });
}

pub(crate) fn toggle_overdraw() {
    toggle_feature(ViewDebuggingFeature::Overdraw, "view_debugging.failed");
}

pub(crate) fn toggle_view_boundary() {
    toggle_feature(
        ViewDebuggingFeature::ShowViewBoundary,
        "view_debugging.show_view_boundary_failed",
    );
}

pub(crate) fn toggle_view_updates() {
    toggle_feature(
        ViewDebuggingFeature::ShowViewUpdates,
        "view_debugging.show_view_updates_failed",
    );
}

pub(crate) fn toggle_color_cache() {
    toggle_feature(
        ViewDebuggingFeature::ColorCache,
        "view_debugging.color_cache_failed",
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::{app_services, set_app_services};
    use crate::store::notices;
    use nsh_engine::EngineConfig;
    use nsh_testing::Headless;
    use open_deveco_core::{
        AppServices, CoreError, CoreResult, DeviceInfo, DeviceService, ViewDebuggingFeature,
    };
    use std::{
        collections::HashMap,
        path::Path,
        sync::{
            Arc, Mutex,
            atomic::{AtomicBool, Ordering},
        },
    };

    struct MockDevice {
        states: Mutex<HashMap<(String, ViewDebuggingFeature), bool>>,
        queries: Mutex<Vec<(String, ViewDebuggingFeature)>>,
        sets: Mutex<Vec<(String, ViewDebuggingFeature, bool)>>,
        fail: AtomicBool,
    }
    impl MockDevice {
        fn new(states: &[(&str, ViewDebuggingFeature, bool)]) -> Self {
            Self {
                states: Mutex::new(
                    states
                        .iter()
                        .map(|(id, feature, on)| (((*id).into(), *feature), *on))
                        .collect(),
                ),
                queries: Mutex::new(Vec::new()),
                sets: Mutex::new(Vec::new()),
                fail: AtomicBool::new(false),
            }
        }
    }
    impl DeviceService for MockDevice {
        fn name(&self) -> &'static str {
            "mock-view-debugging"
        }
        fn list_devices(&self) -> CoreResult<Vec<DeviceInfo>> {
            Ok(Vec::new())
        }
        fn install_package(&self, _: &str, _: &Path) -> CoreResult<()> {
            unreachable!()
        }
        fn view_debugging_enabled(
            &self,
            device_id: &str,
            feature: ViewDebuggingFeature,
        ) -> CoreResult<bool> {
            self.queries
                .lock()
                .unwrap()
                .push((device_id.into(), feature));
            Ok(*self
                .states
                .lock()
                .unwrap()
                .get(&(device_id.into(), feature))
                .unwrap_or(&false))
        }
        fn set_view_debugging(
            &self,
            device_id: &str,
            feature: ViewDebuggingFeature,
            enabled: bool,
        ) -> CoreResult<()> {
            self.sets
                .lock()
                .unwrap()
                .push((device_id.into(), feature, enabled));
            if self.fail.load(Ordering::SeqCst) {
                return Err(CoreError::ProcessFailed("simulated denial".into()));
            }
            self.states
                .lock()
                .unwrap()
                .insert((device_id.into(), feature), enabled);
            Ok(())
        }
    }
    struct Restore(AppServices);
    impl Drop for Restore {
        fn drop(&mut self) {
            set_app_services(self.0.clone());
        }
    }

    fn device(id: &str, name: &str, state: DeviceState, is_emulator: bool) -> DeviceInfo {
        DeviceInfo {
            id: id.into(),
            name: name.into(),
            state,
            is_emulator,
        }
    }

    #[component]
    fn Harness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        let pick = |id: &'static str| {
            move || {
                state().update(|s| {
                    s.selected_device_id = Some(id.into());
                    s.run_devices = None;
                });
                sync();
            }
        };
        view()
            .flex_col()
            .child(
                nsh_base::button()
                    .on_press({
                        let _ = &pick;
                        move || {
                            notices::clear();
                            state().update(|s| {
                                s.devices = vec![
                                    device("a", "Phone A", DeviceState::Online, false),
                                    device("b", "Phone B", DeviceState::Online, false),
                                    device("emu", "Emulator", DeviceState::Online, true),
                                    device("off", "Offline", DeviceState::Offline, false),
                                ];
                                s.selected_device_id = Some("a".into());
                                s.run_devices = None;
                            });
                            sync();
                        }
                    })
                    .child(text("Start devices")),
            )
            .child(nsh_base::button().on_press(pick("b")).child(text("Use B")))
            .child(
                nsh_base::button()
                    .on_press(pick("emu"))
                    .child(text("Use Emulator")),
            )
            .child(
                nsh_base::button()
                    .on_press(pick("off"))
                    .child(text("Use Offline")),
            )
            .child(
                nsh_base::button()
                    .on_press(toggle_overdraw)
                    .child(text("Toggle Overdraw")),
            )
            .child(
                nsh_base::button()
                    .on_press(toggle_view_boundary)
                    .child(text("Toggle Boundary")),
            )
            .child(
                nsh_base::button()
                    .on_press(toggle_view_updates)
                    .child(text("Toggle Updates")),
            )
            .child(
                nsh_base::button()
                    .on_press(toggle_color_cache)
                    .child(text("Toggle Color Cache")),
            )
            .child(text(move || {
                format!(
                    "Stored {:?}/{:?}/{:?} | Checked {}/{}/{} | Detail {}",
                    state().with(|s| s.view_debugging.overdraw),
                    state().with(|s| s.view_debugging.view_boundary),
                    state().with(|s| s.view_debugging.view_updates),
                    overdraw_active(),
                    view_boundary_active(),
                    view_updates_active(),
                    menu_detail()
                )
            }))
            .child(text(move || {
                format!(
                    "Cache {:?} | Checked {} | Detail {}",
                    state().with(|s| s.view_debugging.color_cache),
                    color_cache_active(),
                    color_cache_detail()
                )
            }))
            .child(text(move || {
                notices::history()
                    .first()
                    .map(|notice| format!("Notice {}", notice.message))
                    .unwrap_or_else(|| "Notice none".into())
            }))
    }

    #[test]
    fn overdraw_follows_target_device_and_reverts_on_failure() -> Result<(), String> {
        let original = app_services();
        let _restore = Restore(original.clone());
        let mock = Arc::new(MockDevice::new(&[
            ("a", ViewDebuggingFeature::Overdraw, true),
            ("a", ViewDebuggingFeature::ShowViewBoundary, false),
            ("a", ViewDebuggingFeature::ShowViewUpdates, false),
            ("b", ViewDebuggingFeature::Overdraw, false),
            ("b", ViewDebuggingFeature::ShowViewBoundary, true),
            ("b", ViewDebuggingFeature::ShowViewUpdates, true),
        ]));
        set_app_services(AppServices {
            device: mock.clone(),
            ..original
        });
        let mut app =
            Headless::start(EngineConfig::new(nsh_testing::windowed_root::<Harness>())).unwrap();
        app.wait_for("Start devices")?;
        app.wait_for("Stored None/None/None | Checked false/false/false | Detail Select an online HarmonyOS device to toggle Overdraw.")?;
        app.press("Start devices")?;
        app.wait_for(
            "Stored Some(true)/Some(false)/Some(false) | Checked true/false/false | Detail Live device: Phone A [a]",
        )?;
        assert!(mock.sets.lock().unwrap().is_empty());

        app.press("Use B")?;
        app.wait_for(
            "Stored Some(false)/Some(true)/Some(true) | Checked false/true/true | Detail Live device: Phone B [b]",
        )?;
        assert_eq!(mock.queries.lock().unwrap().len(), 8);

        app.press("Use Emulator")?;
        app.wait_for(
            "Stored None/None/None | Checked false/false/false | Detail Overdraw is unavailable on emulators.",
        )?;
        app.press("Use Offline")?;
        app.wait_for("Stored None/None/None | Checked false/false/false | Detail Select an online HarmonyOS device to toggle Overdraw.")?;
        assert_eq!(mock.queries.lock().unwrap().len(), 8);

        app.press("Use B")?;
        app.wait_for(
            "Stored Some(false)/Some(true)/Some(true) | Checked false/true/true | Detail Live device: Phone B [b]",
        )?;
        mock.fail.store(true, Ordering::SeqCst);
        app.press("Toggle Overdraw")?;
        app.wait_for(
            "Stored Some(false)/Some(true)/Some(true) | Checked false/true/true | Detail Live device: Phone B [b]",
        )?;
        app.wait_for("Notice Could not change Overdraw · process failed: simulated denial")?;
        assert_eq!(
            mock.sets.lock().unwrap().as_slice(),
            [("b".to_owned(), ViewDebuggingFeature::Overdraw, true)]
        );

        mock.fail.store(false, Ordering::SeqCst);
        app.press("Toggle Overdraw")?;
        app.wait_for(
            "Stored Some(true)/Some(true)/Some(true) | Checked true/true/true | Detail Live device: Phone B [b]",
        )?;
        assert_eq!(
            mock.sets.lock().unwrap().as_slice(),
            [
                ("b".to_owned(), ViewDebuggingFeature::Overdraw, true),
                ("b".to_owned(), ViewDebuggingFeature::Overdraw, true)
            ]
        );
        app.press("Toggle Updates")?;
        app.wait_for(
            "Stored Some(true)/Some(true)/Some(false) | Checked true/true/false | Detail Live device: Phone B [b]",
        )?;
        assert_eq!(mock.sets.lock().unwrap().len(), 3);
        assert_eq!(
            mock.sets.lock().unwrap().last().unwrap().1,
            ViewDebuggingFeature::ShowViewUpdates
        );
        assert!(!mock.sets.lock().unwrap().last().unwrap().2);
        app.press("Toggle Boundary")?;
        app.wait_for(
            "Stored Some(true)/Some(false)/Some(false) | Checked true/false/false | Detail Live device: Phone B [b]",
        )?;
        assert_eq!(mock.sets.lock().unwrap().len(), 4);
        assert_eq!(
            mock.sets.lock().unwrap().last().unwrap().1,
            ViewDebuggingFeature::ShowViewBoundary
        );
        assert!(!mock.sets.lock().unwrap().last().unwrap().2);
        Ok(())
    }

    #[test]
    fn color_cache_follows_target_and_does_not_mix_with_overdraw() -> Result<(), String> {
        let original = app_services();
        let _restore = Restore(original.clone());
        let mock = Arc::new(MockDevice::new(&[
            ("a", ViewDebuggingFeature::Overdraw, true),
            ("a", ViewDebuggingFeature::ColorCache, false),
            ("b", ViewDebuggingFeature::Overdraw, false),
            ("b", ViewDebuggingFeature::ColorCache, true),
        ]));
        set_app_services(AppServices {
            device: mock.clone(),
            ..original
        });
        let mut app =
            Headless::start(EngineConfig::new(nsh_testing::windowed_root::<Harness>())).unwrap();
        app.wait_for("Start devices")?;
        app.wait_for("Cache None | Checked false | Detail Select an online HarmonyOS device to toggle Color Cache Rendered.")?;
        app.press("Start devices")?;
        app.wait_for("Stored Some(true)/Some(false)/Some(false) | Checked true/false/false | Detail Live device: Phone A [a]")?;
        app.wait_for("Cache Some(false) | Checked false | Detail Live device: Phone A [a]")?;

        app.press("Toggle Color Cache")?;
        app.wait_for("Cache Some(true) | Checked true | Detail Live device: Phone A [a]")?;
        app.wait_for("Stored Some(true)/Some(false)/Some(false) | Checked true/false/false | Detail Live device: Phone A [a]")?;
        assert_eq!(
            mock.sets.lock().unwrap().as_slice(),
            [("a".to_owned(), ViewDebuggingFeature::ColorCache, true)]
        );

        mock.fail.store(true, Ordering::SeqCst);
        app.press("Toggle Color Cache")?;
        app.wait_for("Cache Some(true) | Checked true | Detail Live device: Phone A [a]")?;
        app.wait_for(
            "Notice Could not change Color Cache Rendered · process failed: simulated denial",
        )?;
        assert_eq!(
            mock.sets.lock().unwrap().as_slice(),
            [
                ("a".to_owned(), ViewDebuggingFeature::ColorCache, true),
                ("a".to_owned(), ViewDebuggingFeature::ColorCache, false)
            ]
        );

        mock.fail.store(false, Ordering::SeqCst);
        app.press("Toggle Color Cache")?;
        app.wait_for("Cache Some(false) | Checked false | Detail Live device: Phone A [a]")?;
        app.wait_for("Stored Some(true)/Some(false)/Some(false) | Checked true/false/false | Detail Live device: Phone A [a]")?;

        app.press("Use B")?;
        app.wait_for("Cache Some(true) | Checked true | Detail Live device: Phone B [b]")?;
        app.wait_for("Stored Some(false)/Some(false)/Some(false) | Checked false/false/false | Detail Live device: Phone B [b]")?;
        app.press("Use Emulator")?;
        app.wait_for(
            "Cache None | Checked false | Detail Color Cache Rendered is unavailable on emulators.",
        )?;
        app.press("Use Offline")?;
        app.wait_for("Cache None | Checked false | Detail Select an online HarmonyOS device to toggle Color Cache Rendered.")?;
        assert_eq!(mock.queries.lock().unwrap().len(), 8);
        Ok(())
    }
}
