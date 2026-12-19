use super::*;
use crate::services::{app_services, set_app_services};
use nsh_engine::{EngineConfig, Size};
use nsh_testing::Headless;
use open_deveco_core::{
    AppServices, CoreResult, DeviceInfo, DeviceService, DeviceState, EmulatorImageInfo,
    EmulatorInstance, EmulatorInventory, EmulatorService,
};
use std::sync::{Arc, Mutex};
use std::time::Duration;

struct Restore(AppServices);
impl Drop for Restore {
    fn drop(&mut self) {
        set_app_services(self.0.clone());
    }
}
#[derive(Default)]
struct Devices(Mutex<EmulatorInventory>);
impl DeviceService for Devices {
    fn name(&self) -> &'static str {
        "test"
    }
    fn emulators(&self) -> Option<&dyn EmulatorService> {
        Some(self)
    }
    fn list_devices(&self) -> CoreResult<Vec<DeviceInfo>> {
        let active = self
            .0
            .lock()
            .unwrap()
            .instances
            .iter()
            .any(|d| d.status == Status::Running);
        Ok(vec![DeviceInfo {
            id: "127.0.0.1:10001".into(),
            name: "Local".into(),
            is_emulator: true,
            state: if active {
                DeviceState::Online
            } else {
                DeviceState::Offline
            },
        }])
    }
    fn install_package(&self, _: &str, _: &std::path::Path) -> CoreResult<()> {
        unreachable!()
    }
}
impl EmulatorService for Devices {
    fn capabilities(&self, id: &str) -> CoreResult<open_deveco_core::EmulatorCapabilities> {
        assert_eq!(id, "device");
        Ok(open_deveco_core::EmulatorCapabilities {
            battery: true,
            network: true,
            keys: vec![open_deveco_core::EmulatorKey::Power],
            snapshot: open_deveco_core::EmulatorSnapshot::Saved,
            ..Default::default()
        })
    }
    fn control(&self, id: &str, command: open_deveco_core::EmulatorControl) -> CoreResult<()> {
        assert_eq!(id, "device");
        assert_eq!(command, open_deveco_core::EmulatorControl::SetBattery(75));
        Ok(())
    }
    fn execute(&self, cmd: Command) -> CoreResult<()> {
        let mut scan = self.0.lock().unwrap();
        match cmd {
            Command::Refresh { .. } => {
                scan.images = vec![EmulatorImageInfo {
                    id: "v2026/phone".into(),
                    arch: "arm64".into(),
                    kind: "phone".into(),
                    version: "v2026".into(),
                    api_version: None,
                    bytes: 1024,
                    url: String::new(),
                    sha256: String::new(),
                    installed: Some("fixture".into()),
                    removable: false,
                }]
            }
            Command::Create(spec) => scan.instances.push(EmulatorInstance {
                id: "device".into(),
                spec,
                status: Status::Stopped,
                pid: None,
                hdc_port: None,
                detail: String::new(),
            }),
            Command::Start(_, _) => {
                let d = &mut scan.instances[0];
                d.pid = Some(123);
                d.status = Status::Starting;
                d.hdc_port = Some(10001);
            }
            _ => unreachable!(),
        }
        Ok(())
    }
    fn inventory(&self) -> EmulatorInventory {
        self.0.lock().unwrap().clone()
    }
    fn cancel_download(&self) {}
    fn startup_log(&self, _: &str) -> CoreResult<String> {
        Ok("booting".into())
    }
    fn shutdown(&self) {}
}

#[component]
fn Harness() -> impl IntoElement {
    crate::theme::apply_ide_theme();
    crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
    crate::plugins::initialize();
    let _poll = set_interval(Duration::from_millis(40), model::poll);
    view()
        .w_full()
        .h_full()
        .flex_col()
        .child(primary_button("Manager", store::open_device_window))
        .child(primary_button("Hide Manager", || {
            store::set_device_window_open(false)
        }))
        .child(text(store::device_summary))
        .child(super::super::device_window())
}

#[test]
fn wizard_validates_fields_and_selects_a_ready_device_after_closing() -> Result<(), String> {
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
    app.press("Manager")?;
    app.wait_for("Online Devices")?;
    app.press("id:emulator.local")?;
    app.wait_for("No local emulators")?;
    app.press("id:emulator.new")?;
    app.wait_for("Phone")?;
    app.wait_for("id:emulator.to_images")?;
    app.press("id:emulator.to_images")?;
    app.wait_for("OpenHarmony  v2026")?;
    app.wait_for("id:emulator.to_details")?;
    app.press("id:emulator.to_details")?;
    app.wait_for("id:emulator.name")?;
    app.clear("id:emulator.name")?;
    app.press("id:emulator.apply")?;
    app.wait_for("Enter a unique device name.")?;
    app.type_text("id:emulator.name", "Atlas")?;
    app.press("id:emulator.apply")?;
    app.wait_for("Atlas")?;
    app.wait_for("Stopped")?;
    app.press("Start")?;
    app.wait_for("Starting")?;
    app.press("Hide Manager")?;
    app.wait_for_gone("id:emulator.local", Duration::from_secs(1))?;
    {
        let mut inventory = devices.0.lock().unwrap();
        inventory.instances[0].status = Status::Running;
        inventory.instances[0].detail = "127.0.0.1:10001".into();
    }
    app.wait_for("Local [127.0.0.1:10001]")?;
    app.wait_for("Manager")?;
    app.press("Manager")?;
    app.wait_for("Running")?;
    app.press("id:extended.open")?;
    app.wait_for("id:extended.power")?;
    app.press("id:extended.gps")?;
    app.wait_for("The current image does not support this control.")?;
    app.press("id:extended.battery")?;
    app.wait_for("id:extended.level")?;
    app.press("id:extended.level")?;
    app.wait_for("Applied")?;
    app.press("id:extended.snapshots")?;
    app.wait_for("id:extended.load")?;
    app.press("id:extended.load")?;
    app.wait_for("id:extended.restore")?;
    app.press("Cancel")?;
    app.wait_for_gone("id:extended.restore", Duration::from_secs(1))?;
    app.set_viewport(Size::new(px(600.), px(375.)))?;
    app.press("id:extended.network")?;
    app.wait_for("id:extended.online")?;
    app.press("id:extended.snapshots")?;
    app.press("id:extended.load")?;
    app.wait_for("id:extended.restore")?;
    app.press("Cancel")?;
    app.press("id:extended.close")?;
    app.wait_for_gone("id:extended.snapshots", Duration::from_secs(1))?;
    app.press("id:extended.open")?;
    app.wait_for("id:extended.power")?;
    app.press_key("escape")?;
    app.wait_for_gone("id:extended.snapshots", Duration::from_secs(1))?;
    app.press("id:emulator.new")?;
    app.wait_for("Phone")?;
    app.press_key("escape")?;
    app.wait_for_gone("id:emulator.to_images", Duration::from_secs(1))?;
    app.wait_for("Atlas")
}
