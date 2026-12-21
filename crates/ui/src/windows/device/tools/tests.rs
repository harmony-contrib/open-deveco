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
struct Devices(Mutex<Vec<String>>);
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
    fn list_device_files(&self, id: &str, path: &str) -> CoreResult<Vec<DeviceFileEntry>> {
        assert_eq!(id, "usb-1");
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
