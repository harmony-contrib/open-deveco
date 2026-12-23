use super::*;
use crate::services::{app_services, set_app_services};
use nsh_engine::{EngineConfig, Size};
use nsh_testing::Headless;
use open_deveco_core::{AppServices, DeviceFileEntry, DeviceInfo};
use std::sync::{Arc, Mutex};

struct Restore(AppServices);
impl Drop for Restore {
    fn drop(&mut self) {
        set_app_services(self.0.clone());
    }
}
#[derive(Default)]
struct Devices(
    Mutex<Vec<String>>,
    std::sync::atomic::AtomicUsize,
    Mutex<Vec<String>>,
    Mutex<Vec<String>>,
);
impl DeviceService for Devices {
    fn name(&self) -> &'static str {
        "test"
    }
    fn list_devices(&self) -> CoreResult<Vec<DeviceInfo>> {
        Ok(vec![
            DeviceInfo {
                id: "usb-1".into(),
                name: "Fixture".into(),
                is_emulator: false,
                state: DeviceState::Online,
            },
            DeviceInfo {
                id: "usb-2".into(),
                name: "Alternate".into(),
                is_emulator: false,
                state: DeviceState::Online,
            },
        ])
    }
    fn install_package(&self, _: &str, _: &std::path::Path) -> CoreResult<()> {
        unreachable!()
    }
    fn has_remote_provider(&self) -> bool {
        true
    }
    fn remote_devices(
        &self,
        request: open_deveco_core::services::RemoteRequest,
        task: &open_deveco_core::TaskContext,
    ) -> CoreResult<Vec<open_deveco_core::services::RemoteDevice>> {
        task.check()?;
        Ok(vec![open_deveco_core::services::RemoteDevice {
            name: format!("{request:?} Phone"),
            endpoint: "127.0.0.1:2444".parse().unwrap(),
        }])
    }
    fn device_hardware(&self, id: &str) -> CoreResult<open_deveco_core::DeviceHardware> {
        Ok(open_deveco_core::DeviceHardware {
            model: format!("Model {id}"),
            abi: "arm64-v8a".into(),
            api: Some(26),
            resolution: Some((1280, 2832)),
        })
    }
    fn list_device_files(&self, id: &str, path: &str) -> CoreResult<Vec<DeviceFileEntry>> {
        self.3.lock().unwrap().push(id.to_owned());
        let (name, path, is_dir) = match path {
            "/" => ("data", "/data", true),
            "/data" => ("hello.txt", "/data/hello.txt", false),
            _ => unreachable!(),
        };
        Ok(vec![DeviceFileEntry {
            name: name.into(),
            path: path.into(),
            is_dir,
            size: 15,
            modified: "2026-01-01 00:00".into(),
            permissions: "rwx".into(),
        }])
    }
    fn delete_device_file(&self, id: &str, path: &str) -> CoreResult<()> {
        self.0.lock().unwrap().push(format!("{id} {path}"));
        Ok(())
    }
    fn connect_remote_device(&self, addr: &str) -> CoreResult<()> {
        self.0.lock().unwrap().push(format!("connect {addr}"));
        Ok(())
    }
    fn reconnect_device(&self, id: &str) -> CoreResult<()> {
        self.3.lock().unwrap().push(format!("reconnect:{id}"));
        Ok(())
    }
    fn reboot_device(&self, id: &str) -> CoreResult<()> {
        self.3.lock().unwrap().push(format!("reboot:{id}"));
        Ok(())
    }
    fn preview_device_file(
        &self,
        id: &str,
        path: &str,
    ) -> CoreResult<open_deveco_core::DeviceFilePreview> {
        assert_eq!((id, path), ("usb-1", "/data/hello.txt"));
        Ok(open_deveco_core::DeviceFilePreview::Text(
            "Preview contents".into(),
        ))
    }
    fn list_installed_bundles(&self, _: &str) -> CoreResult<Vec<String>> {
        if self.0.lock().unwrap().is_empty() {
            Ok(vec!["org.demo".into()])
        } else {
            Ok(vec![])
        }
    }
    fn uninstall_bundle(&self, id: &str, bundle: &str) -> CoreResult<()> {
        self.0.lock().unwrap().push(format!("{id} {bundle}"));
        Ok(())
    }
    fn dump_bundle(&self, _: &str, bundle: &str) -> CoreResult<open_deveco_core::BundleDetails> {
        let granted = self
            .2
            .lock()
            .unwrap()
            .iter()
            .any(|v| v == "perm:ohos.permission.CAMERA:true");
        Ok(open_deveco_core::BundleDetails {
            bundle: bundle.into(),
            version_name: "2.1.0".into(),
            version_code: 20100,
            target_api: 15,
            min_api: 12,
            debuggable: true,
            install_path: format!("/data/app/el1/bundle/public/{bundle}"),
            abilities: vec!["EntryAbility".into()],
            permissions: vec![open_deveco_core::BundlePermission {
                name: "ohos.permission.CAMERA".into(),
                granted,
                grant_type: "user_grant".into(),
            }],
        })
    }
    fn set_bundle_permission(
        &self,
        _: &str,
        _: &str,
        permission: &str,
        granted: bool,
    ) -> CoreResult<()> {
        self.2
            .lock()
            .unwrap()
            .push(format!("perm:{permission}:{granted}"));
        Ok(())
    }
    fn launch_ability(&self, config: &open_deveco_core::LaunchConfig) -> CoreResult<String> {
        self.2
            .lock()
            .unwrap()
            .push(format!("launch:{}", config.ability_name));
        Ok("ok".into())
    }
    fn push_device_file(&self, _: &str, _: &std::path::Path, remote: &str) -> CoreResult<()> {
        self.2.lock().unwrap().push(format!("push:{remote}"));
        Ok(())
    }
    fn apply_device_appearance(
        &self,
        _: &str,
        appearance: open_deveco_core::DeviceAppearance,
    ) -> CoreResult<()> {
        self.2
            .lock()
            .unwrap()
            .push(format!("appearance:{:?}", appearance.color_mode));
        Ok(())
    }
    fn take_screenshot(&self, _: &str) -> CoreResult<open_deveco_core::DeviceScreen> {
        self.1.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Ok(open_deveco_core::DeviceScreen {
            png: vec![
                0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48,
                0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00,
                0x00, 0x1f, 0x15, 0xc4, 0x89, 0x00, 0x00, 0x00, 0x0a, 0x49, 0x44, 0x41, 0x54, 0x78,
                0x9c, 0x63, 0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0d, 0x0a, 0x2d, 0xb4, 0x00,
                0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
            ],
            width: 1080,
            height: 2400,
        })
    }
}

#[component]
fn Harness() -> impl IntoElement {
    crate::theme::apply_ide_theme();
    crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
    crate::plugins::initialize();
    view()
        .w_full()
        .h_full()
        .flex_col()
        .child(crate::modals::tests::shortcut_probe())
        .child(
            row()
                .child(primary_button("Manager", store::open_device_window))
                .child(primary_button("Files", super::super::open_files))
                .child(primary_button("Mirror", super::super::open_mirror)),
        )
        .child(when(
            || crate::store::RightPanelTab::DeviceFiles.visible(),
            || {
                view()
                    .w(px(268.))
                    .flex_1()
                    .min_h(px(0.))
                    .child(files_panel())
            },
        ))
        .child(when(
            || crate::store::BottomTab::ScreenMirroring.visible(),
            mirror_panel,
        ))
        .child(text(|| {
            format!(
                "HiLog {} {:?}",
                store::BottomTab::HiLog.visible(),
                store::hilog_device()
            )
        }))
        .child(text(|| {
            store::hilog::with(|tab| match &tab.filters.process {
                store::hilog::Process::Package(name) => format!("Package {name}"),
                _ => String::new(),
            })
        }))
        .child(super::super::device_window())
}

#[test]
fn browsing_and_uninstall_require_explicit_confirmation_for_mutations() -> Result<(), String> {
    let old = app_services();
    let devices = Arc::new(Devices::default());
    let _restore = Restore(old.clone());
    set_app_services(AppServices {
        device: devices.clone(),
        ..old
    });
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<Harness>());
    config.viewport = Size::new(px(1024.), px(710.));
    let mut app = Headless::start(config).unwrap();
    app.wait_for("Manager")?;
    app.press("Files")?;
    app.wait_for("Fixture [usb-1]")?;
    app.wait_for("id:files.item-/data")?;
    app.type_text("id:files.filter", "absent")?;
    app.wait_for("No matching files or directories")?;
    assert!(!app.screen().matches("Empty directory")?);
    app.clear("id:files.filter")?;
    app.wait_for("id:files.item-/data")?;
    app.press("id:files.item-/data")?;
    app.wait_for("id:files.item-/data/hello.txt")?;
    app.press("id:device_tools.delete")?;
    app.wait_for("id:device.cancel")?;
    crate::modals::tests::check_blocked(&mut app)?;
    app.press("id:device.cancel")?;
    app.wait_for_gone("id:device.confirm", Duration::from_secs(1))?;
    app.press("id:device_tools.mkdir")?;
    app.wait_for("id:folder.name")?;
    app.type_text("id:folder.name", "new-folder")?;
    crate::modals::tests::check_blocked(&mut app)?;
    app.press_key("escape")?;
    app.wait_for_gone("id:device.confirm", Duration::from_secs(1))?;
    app.press("id:files.item-/data")?;
    app.wait_for_gone("id:files.item-/data/hello.txt", Duration::from_secs(1))?;
    app.press_key("right")?;
    app.wait_for("id:files.item-/data/hello.txt")?;
    app.press_key("down")?;
    app.press_key("enter")?;
    app.wait_for("Preview contents")?;
    crate::modals::tests::check_blocked(&mut app)?;
    app.press_key("escape")?;
    app.wait_for_gone("Preview contents", Duration::from_secs(1))?;
    assert!(devices.0.lock().unwrap().is_empty());
    app.press("Mirror")?;
    app.wait_for("id:mirror.toggle")?;
    app.wait_for("id:files.item-/data/hello.txt")?;
    app.press("Mirror")?;
    app.wait_for_gone("id:mirror.toggle", Duration::from_secs(1))?;
    app.wait_for("id:files.item-/data/hello.txt")?;
    app.press("Files")?;
    app.wait_for_gone("id:files.address", Duration::from_secs(1))?;
    app.press("Manager")?;
    app.wait_for("id:devices.address")?;
    app.type_text("id:devices.address", "   ")?;
    app.press_key("enter")?;
    assert!(
        app.screen()
            .accessibility(Some("id:devices.connect"))?
            .unwrap()
            .disabled
    );
    app.wait_for("Guard false hits 0")?;
    app.press("id:device_tools.apps")?;
    app.wait_for("id:device_tools.uninstall-org.demo")?;
    app.type_text("id:apps.search", "OTHER")?;
    app.wait_for("No applications found")?;
    app.press("Fixture [usb-1]")?;
    app.press("Alternate [usb-2]")?;
    app.wait_for("id:device_tools.uninstall-org.demo")?;
    app.press("id:device_tools.uninstall-org.demo")?;
    app.wait_for("id:device.confirm")?;
    crate::modals::tests::check_blocked(&mut app)?;
    assert!(devices.0.lock().unwrap().is_empty());
    app.press("id:device.confirm")?;
    app.wait_for("No applications found")?;
    app.wait_for("Guard false hits 0")?;
    assert_eq!(devices.0.lock().unwrap().as_slice(), ["usb-2 org.demo"]);
    Ok(())
}

#[test]
fn screenshot_preview_copies_retakes_saves_and_opens_hilog() -> Result<(), String> {
    let old = app_services();
    let devices = Arc::new(Devices::default());
    let _restore = Restore(old.clone());
    set_app_services(AppServices {
        device: devices.clone(),
        ..old
    });
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<Harness>());
    config.viewport = Size::new(px(1100.), px(760.));
    let mut app = Headless::start(config).unwrap();
    app.wait_for("Mirror")?;
    app.press("Mirror")?;
    app.wait_for("id:mirror.screenshot")?;
    app.wait_for("id:mirror.inspect-ui")?;
    app.wait_for("id:mirror.open-hilog")?;
    app.wait_for("Fixture [usb-1]")?;

    app.press("id:mirror.screenshot")?;
    app.wait_for("id:mirror.screenshot-modal")?;
    app.wait_for("1080 × 2400")?;
    crate::modals::tests::check_blocked(&mut app)?;
    assert_eq!(devices.1.load(std::sync::atomic::Ordering::Relaxed), 1);

    app.press("id:mirror.screenshot-copy")?;
    app.wait_for("Copied to clipboard")?;

    app.press("id:mirror.screenshot-retake")?;
    app.wait_until("Retake captured", Duration::from_secs(3), |_| {
        devices.1.load(std::sync::atomic::Ordering::Relaxed) == 2
    })?;
    app.wait_for("1080 × 2400")?;

    app.on_pick_save_path(None)?;
    app.press("id:mirror.screenshot-save")?;
    app.wait_until("Save requested", Duration::from_secs(3), |screen| {
        screen.file_requests().len() == 1
    })?;
    assert_eq!(devices.1.load(std::sync::atomic::Ordering::Relaxed), 2);

    app.press_key("escape")?;
    app.wait_for_gone("id:mirror.screenshot-modal", Duration::from_secs(1))?;

    app.press("id:mirror.open-hilog")?;
    app.wait_for("HiLog true Some(\"usb-1\")")?;
    Ok(())
}

#[test]
fn the_provider_returns_choices_and_connects_only_the_selected_endpoint() -> Result<(), String> {
    let old = app_services();
    let devices = Arc::new(Devices::default());
    let _restore = Restore(old.clone());
    set_app_services(AppServices {
        device: devices.clone(),
        ..old
    });
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<Harness>());
    config.viewport = Size::new(px(1300.), px(800.));
    let mut app = Headless::start(config).unwrap();
    app.wait_for("Manager")?;
    app.press("Manager")?;
    app.wait_for("Fixture [usb-1]")?;
    app.press("id:device_tools.specs-usb-1")?;
    app.wait_for("Model usb-1")?;
    app.wait_for("1280 × 2832")?;
    app.press("id:device_tools.remote")?;
    app.wait_for("id:device_tools.remote_list")?;
    app.press("id:emulator.online")?;
    app.wait_for("Model usb-1")?;
    app.press("id:device_tools.remote")?;
    for (key, name) in [
        ("remote_list", "Catalog"),
        ("discovery", "Discover"),
        ("pin", "PairPin"),
        ("qr", "PairQr"),
    ] {
        app.wait_for(&format!("id:device_tools.{key}"))?;
        app.press(&format!("id:device_tools.{key}"))?;
        app.wait_for(&format!("{name} Phone"))?;
        assert!(devices.0.lock().unwrap().is_empty());
    }
    app.press("Connect")?;
    app.wait_for_gone("Working…", Duration::from_secs(2))?;
    assert_eq!(
        devices.0.lock().unwrap().as_slice(),
        ["connect 127.0.0.1:2444"]
    );
    app.press("id:emulator.online")?;
    app.wait_for("id:device_tools.files-usb-1")?;
    app.press("id:device_tools.files-usb-1")?;
    app.wait_for_gone("id:devices.address", Duration::from_secs(2))?;
    app.wait_for("id:files.item-/data")?;
    app.press("Files")?;
    app.wait_for_gone("id:files.item-/data", Duration::from_secs(1))?;
    app.press("Manager")?;
    app.wait_for("id:device_tools.mirror-usb-2")?;
    app.press("id:device_tools.mirror-usb-2")?;
    app.wait_for("id:mirror.toggle")?;
    app.wait_for("Alternate [usb-2]")?;
    Ok(())
}

#[test]
fn app_inspector_preview_editor_and_mirror_tabs_work_end_to_end() -> Result<(), String> {
    let old = app_services();
    let devices = Arc::new(Devices::default());
    let _restore = Restore(old.clone());
    set_app_services(AppServices {
        device: devices.clone(),
        ..old
    });
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<Harness>());
    config.viewport = Size::new(px(1100.), px(760.));
    let mut app = Headless::start(config).unwrap();
    app.wait_for("Manager")?;

    // Upgraded File Browser inline preview: search, copy, edit, and re-upload.
    app.press("Files")?;
    app.wait_for("Fixture [usb-1]")?;
    app.wait_for("id:files.item-/data")?;
    app.press("id:files.item-/data")?;
    app.wait_for("id:files.item-/data/hello.txt")?;
    app.press_key("down")?;
    app.press_key("enter")?;
    app.wait_for("id:files.preview-modal")?;
    app.wait_for("id:files.preview-search")?;
    app.type_text("id:files.preview-search", "Preview")?;
    app.wait_for("1/1")?;
    app.press("id:files.preview-copy")?;
    app.press("id:files.preview-edit")?;
    app.wait_for("id:files.preview-editor")?;
    app.type_text("id:files.preview-editor", "Updated contents")?;
    app.press("id:files.preview-upload")?;
    app.wait_until("Edited file uploaded", Duration::from_secs(3), |_| {
        devices
            .2
            .lock()
            .unwrap()
            .iter()
            .any(|v| v == "push:/data/hello.txt")
    })?;
    app.press_key("escape")?;
    app.wait_for_gone("id:files.preview-modal", Duration::from_secs(1))?;

    // Mirror multi-device tab strip and quick appearance popover.
    app.press("Mirror")?;
    app.wait_for("id:mirror.tabs")?;
    app.wait_for("id:mirror.tab-usb-1")?;
    app.wait_for("id:mirror.appearance")?;
    app.press("id:mirror.appearance")?;
    app.wait_for("id:mirror.appearance-dark")?;
    app.press("id:mirror.appearance-dark")?;
    app.wait_until("Appearance applied", Duration::from_secs(3), |_| {
        devices
            .2
            .lock()
            .unwrap()
            .iter()
            .any(|v| v == "appearance:Some(Dark)")
    })?;
    // The service can finish while the popover is still intercepting clicks.
    app.wait_for_gone("id:mirror.appearance-dark", Duration::from_secs(2))?;

    // App Manager L3 details, permission grant, ability launch, and L4 handoff.
    app.press("Manager")?;
    app.wait_for("Fixture [usb-1]")?;
    app.press("id:device_tools.apps")?;
    app.wait_for("id:device_tools.install-pkg")?;
    app.wait_for("id:device_tools.inspect-org.demo")?;
    app.press("id:device_tools.inspect-org.demo")?;
    app.wait_for("id:device_tools.launch-org.demo-EntryAbility")?;
    app.wait_for("id:device_tools.perm-org.demo-ohos.permission.CAMERA")?;
    app.press("id:device_tools.perm-org.demo-ohos.permission.CAMERA")?;
    app.wait_for("Revoke")?;
    app.press("id:device_tools.launch-org.demo-EntryAbility")?;
    app.wait_until("Ability launched", Duration::from_secs(3), |_| {
        devices
            .2
            .lock()
            .unwrap()
            .iter()
            .any(|v| v == "launch:EntryAbility")
    })?;
    app.press("id:device_tools.filter-hilog-org.demo")?;
    app.wait_for("HiLog true Some(\"usb-1\")")?;
    app.wait_for("Package org.demo")?;
    Ok(())
}

#[test]
fn device_rows_expose_l4_actions_bound_to_their_own_target() -> Result<(), String> {
    let old = app_services();
    let devices = Arc::new(Devices::default());
    let _restore = Restore(old.clone());
    set_app_services(AppServices {
        device: devices.clone(),
        ..old
    });
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<Harness>());
    config.environment.os = nsh_core::platform::Os::MacOs;
    config.environment.idiom = nsh_core::platform::Idiom::Desktop;
    config.viewport = Size::new(px(1300.), px(800.));
    let mut app = Headless::start(config).unwrap();
    app.wait_for("Manager")?;
    app.press("Manager")?;
    app.wait_for("device.row-usb-2")?;
    app.right_click("device.row-usb-2")?;
    for label in [
        "Open HiLog",
        "Open HDC Shell Terminal",
        "Device File Browser",
        "Screen Mirroring",
        "ArkUI Inspector",
        "Profiler",
        "App Manager",
        "Install HAP/HSP…",
        "Take Screenshot",
        "Reconnect",
        "Reboot",
    ] {
        app.wait_for(label)?;
    }
    app.press("Open HiLog >> nth=1")?;
    app.wait_for("HiLog true Some(\"usb-2\")")?;
    app.wait_for_gone("device.row-usb-2", Duration::from_secs(1))?;

    app.press("Manager")?;
    app.wait_for("device.row-usb-2")?;
    app.right_click("device.row-usb-2")?;
    app.press("Device File Browser >> nth=1")?;
    app.wait_for("Alternate [usb-2]")?;
    app.wait_for("id:files.item-/data")?;
    assert!(
        devices.3.lock().unwrap().iter().any(|v| v == "usb-2"),
        "file browser must query the chosen serial"
    );
    app.wait_for_gone("device.row-usb-2", Duration::from_secs(1))?;

    app.press("Manager")?;
    app.wait_for("device.row-usb-2")?;
    app.press("id:device_tools.apps-usb-2")?;
    app.wait_for("id:device_tools.install-pkg")?;
    app.wait_for("Alternate [usb-2]")?;
    app.press("id:emulator.online")?;
    app.wait_for("device.row-usb-2")?;
    app.right_click("device.row-usb-2")?;
    app.wait_for("Reconnect")?;
    app.press("Reconnect >> nth=1")?;
    app.wait_until("Reconnect target", Duration::from_secs(3), |_| {
        devices
            .3
            .lock()
            .unwrap()
            .iter()
            .any(|v| v == "reconnect:usb-2")
    })?;
    app.right_click("device.row-usb-2")?;
    app.wait_for("Reboot")?;
    app.press("Reboot >> nth=1")?;
    app.wait_until("Reboot target", Duration::from_secs(3), |_| {
        devices
            .3
            .lock()
            .unwrap()
            .iter()
            .any(|v| v == "reboot:usb-2")
    })?;
    Ok(())
}
