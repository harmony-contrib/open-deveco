use super::*;
use crate::services::{app_services, set_app_services};
use nsh_engine::{EngineConfig, Size};
use nsh_testing::Headless;
use open_deveco_core::{
    AppServices, CoreResult, DeviceInfo, DeviceService, DeviceState, EmulatorCapabilities,
    EmulatorControl, EmulatorImageInfo, EmulatorInstance, EmulatorInventory, EmulatorService,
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
struct Devices {
    inventory: Mutex<EmulatorInventory>,
    controls: Mutex<EmulatorCapabilities>,
    applied: Mutex<Vec<EmulatorControl>>,
}
impl DeviceService for Devices {
    fn name(&self) -> &'static str {
        "test"
    }
    fn emulators(&self) -> Option<&dyn EmulatorService> {
        Some(self)
    }
    fn list_devices(&self) -> CoreResult<Vec<DeviceInfo>> {
        let active = self
            .inventory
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
    fn capabilities(&self, id: &str) -> CoreResult<EmulatorCapabilities> {
        assert_eq!(id, "device");
        Ok(EmulatorCapabilities {
            battery: true,
            network: true,
            keys: vec![open_deveco_core::EmulatorKey::Power],
            snapshot: open_deveco_core::EmulatorSnapshot::Saved,
            ..self.controls.lock().unwrap().clone()
        })
    }
    fn control(&self, id: &str, command: EmulatorControl) -> CoreResult<()> {
        assert_eq!(id, "device");
        self.applied.lock().unwrap().push(command);
        Ok(())
    }
    fn execute(&self, cmd: Command) -> CoreResult<()> {
        let mut scan = self.inventory.lock().unwrap();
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
                    removable: true,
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
        self.inventory.lock().unwrap().clone()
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
        .child(crate::modals::tests::shortcut_probe())
        .child(primary_button("Manager", store::open_device_window))
        .child(primary_button("Hide Manager", || {
            store::set_device_window_open(false)
        }))
        .child(text(store::device_summary))
        .child(text(|| format!("Target {:?}", store::selected_device_id())))
        .child(text(|| {
            format!(
                "HiLog {} {:?}",
                store::BottomTab::HiLog.visible(),
                store::hilog_device()
            )
        }))
        .child(text(|| {
            format!("Files {}", store::RightPanelTab::DeviceFiles.visible())
        }))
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
    config.environment.os = nsh_core::platform::Os::MacOs;
    config.environment.idiom = nsh_core::platform::Idiom::Desktop;
    config.viewport = Size::new(px(1024.), px(710.));
    let mut app = Headless::start(config).unwrap();
    app.wait_for("Manager")?;
    app.press("Manager")?;
    app.wait_for("Online Devices")?;
    app.press("id:emulator.local")?;
    app.wait_for("No local emulators")?;
    app.wait_for("Guard false hits 0")?;
    app.press("id:emulator.new")?;
    app.wait_for("Phone")?;
    app.wait_for("id:emulator.to_images")?;
    crate::modals::tests::check_blocked(&mut app)?;
    app.press("id:emulator.to_images")?;
    app.wait_for("OpenHarmony  v2026")?;
    app.press("Delete Image")?;
    app.wait_for("id:emulator.apply")?;
    crate::modals::tests::check_blocked(&mut app)?;
    app.press_key("escape")?;
    app.wait_for("id:emulator.to_details")?;
    app.press("id:emulator.to_details")?;
    app.wait_for("id:emulator.name")?;
    app.clear("id:emulator.name")?;
    app.press("id:emulator.apply")?;
    app.wait_for("Enter a unique device name.")?;
    app.type_text("id:emulator.name", "Atlas")?;
    app.press("id:emulator.apply")?;
    app.wait_for("Atlas")?;
    app.type_text("id:emulator.filter", "absent")?;
    app.wait_for("No matching devices")?;
    app.clear("id:emulator.filter")?;
    app.wait_for("Stopped")?;
    app.wait_for("Guard false hits 0")?;
    app.press("Start")?;
    app.wait_for("Starting")?;
    app.press("Hide Manager")?;
    app.wait_for_gone("id:emulator.local", Duration::from_secs(1))?;
    {
        let mut inventory = devices.inventory.lock().unwrap();
        inventory.instances[0].status = Status::Running;
        inventory.instances[0].detail = "127.0.0.1:10001".into();
    }
    app.wait_for("Local [127.0.0.1:10001]")?;
    app.wait_for("Manager")?;
    app.press("Manager")?;
    app.wait_for("Running")?;
    app.press("id:extended.open")?;
    app.wait_for("id:extended.power")?;
    crate::modals::tests::check_blocked(&mut app)?;
    app.press("id:extended.gps")?;
    app.wait_for("The current image does not support this control.")?;
    app.press("id:extended.battery")?;
    app.wait_for("id:extended.level")?;
    app.press("id:extended.level")?;
    app.wait_for("Applied")?;
    assert_eq!(
        *devices.applied.lock().unwrap(),
        [EmulatorControl::SetBattery(75)]
    );
    app.press("id:extended.snapshots")?;
    app.wait_for("id:extended.load")?;
    app.type_text("id:extended.checkpoint", "Home")?;
    app.press("id:extended.create")?;
    app.wait_for("Applied")?;
    assert_eq!(
        devices.applied.lock().unwrap().last(),
        Some(&EmulatorControl::CreateCheckpoint("Home".into()))
    );
    app.press("id:extended.load")?;
    app.wait_for("id:extended.restore")?;
    app.press_key("escape")?;
    app.wait_for_gone("id:extended.restore", Duration::from_secs(1))?;
    crate::modals::tests::check_blocked(&mut app)?;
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
    app.wait_for("Atlas")?;
    app.wait_for("Guard false hits 0")?;
    app.press("Hide Manager")?;
    app.wait_for_gone("id:emulator.local", Duration::from_secs(1))?;
    crate::modals::tests::check_released(&mut app)
}

#[test]
fn qemu_controls_follow_the_running_guests_reported_capabilities() -> Result<(), String> {
    use open_deveco_core::{EmulatorFoldState as Fold, EmulatorSensor as Sensor, EmulatorSpec};
    let old = app_services();
    let devices = Arc::new(Devices::default());
    let _restore = Restore(old.clone());
    devices
        .inventory
        .lock()
        .unwrap()
        .instances
        .push(EmulatorInstance {
            id: "device".into(),
            spec: EmulatorSpec {
                host_audio: false,
                name: "Test Phone".into(),
                provider: EmulatorBackend::OhosQemu,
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
            pid: Some(123),
            hdc_port: Some(10001),
            status: Status::Running,
            detail: "127.0.0.1:10001".into(),
        });
    set_app_services(AppServices {
        device: devices.clone(),
        ..old
    });
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<Harness>());
    config.viewport = Size::new(px(1024.), px(710.));
    let mut app = Headless::start(config).unwrap();
    app.wait_for("Manager")?;
    app.press("Manager")?;
    app.wait_for("id:emulator.local")?;
    app.press("id:emulator.local")?;
    app.wait_for("id:extended.open")?;
    app.press("id:extended.open")?;
    app.wait_for("id:qemu_controls.rotation")?;
    app.wait_for("id:qemu_controls.fold")?;
    assert!(app.screen().layout("id:extended.right")?.is_none());
    app.press("id:extended.sensors")?;
    app.wait_for("id:qemu_controls.sensors")?;
    app.press("id:extended.gps")?;
    app.wait_for("id:qemu_controls.location")?;
    assert!(app.screen().layout("id:extended.send")?.is_none());

    *devices.controls.lock().unwrap() = EmulatorCapabilities {
        location: true,
        rotation: true,
        folds: vec![Fold::Closed],
        sensors: vec![Sensor::Light, Sensor::Steps],
        ..Default::default()
    };
    app.press("id:extended-refresh")?;
    app.wait_for("id:extended.latitude")?;
    app.type_text("id:extended.latitude", "30")?;
    app.type_text("id:extended.longitude", "120")?;
    app.press("id:extended.send")?;
    app.wait_for("Applied")?;
    app.press("id:extended.device")?;
    app.wait_for("id:extended.closed")?;
    assert!(app.screen().layout("id:extended.half")?.is_none());
    app.press("id:extended.right")?;
    app.wait_for("Applied")?;
    app.press("id:extended.sensors")?;
    app.wait_for("id:qemu_controls.light_hint")?;
    app.wait_for("id:qemu_controls.shake")?;
    assert!(app.screen().layout("id:extended.shake")?.is_none());
    app.clear("id:extended.light-value")?;
    assert!(
        app.screen()
            .accessibility(Some("id:extended.light"))?
            .unwrap()
            .disabled
    );
    app.type_text("id:extended.light-value", "0.25")?;
    app.press("id:extended.light")?;
    app.wait_for("Applied")?;
    app.clear("id:extended.steps-value")?;
    app.type_text("id:extended.steps-value", "1.5")?;
    assert!(
        app.screen()
            .accessibility(Some("id:extended.steps"))?
            .unwrap()
            .disabled
    );
    app.clear("id:extended.steps-value")?;
    app.type_text("id:extended.steps-value", "2")?;
    app.press_key("enter")?;
    app.wait_for("Applied")?;
    app.press("id:extended.device")?;
    app.press("id:extended.closed")?;
    app.wait_for("Applied")?;
    assert_eq!(
        *devices.applied.lock().unwrap(),
        [
            EmulatorControl::SetLocation {
                latitude: 30.,
                longitude: 120.,
                altitude: None
            },
            EmulatorControl::Rotate { clockwise: true },
            EmulatorControl::SetSensor(Sensor::Light, 0.25),
            EmulatorControl::SetSensor(Sensor::Steps, 2.),
            EmulatorControl::SetFoldState(Fold::Closed),
        ]
    );
    Ok(())
}

#[test]
fn running_emulator_shows_serial_and_routes_l4_actions_to_it() -> Result<(), String> {
    use open_deveco_core::EmulatorSpec;
    let old = app_services();
    let devices = Arc::new(Devices::default());
    let _restore = Restore(old.clone());
    devices
        .inventory
        .lock()
        .unwrap()
        .instances
        .push(EmulatorInstance {
            id: "device".into(),
            spec: EmulatorSpec {
                host_audio: false,
                name: "Atlas".into(),
                provider: EmulatorBackend::OhosQemu,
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
            pid: Some(123),
            hdc_port: Some(10001),
            status: Status::Running,
            detail: "127.0.0.1:10001".into(),
        });
    set_app_services(AppServices {
        device: devices.clone(),
        ..old
    });
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<Harness>());
    config.environment.os = nsh_core::platform::Os::MacOs;
    config.environment.idiom = nsh_core::platform::Idiom::Desktop;
    config.viewport = Size::new(px(1024.), px(710.));
    let mut app = Headless::start(config).unwrap();
    app.wait_for("Manager")?;
    app.press("Manager")?;
    app.wait_for("id:emulator.local")?;
    app.press("id:emulator.local")?;
    app.wait_for("emulator.row-device")?;
    app.wait_for("emulator.serial-device")?;
    app.wait_for("Target Some(\"127.0.0.1:10001\")")?;

    app.press("id:device_tools.open_hilog-127.0.0.1:10001")?;
    app.wait_for("HiLog true Some(\"127.0.0.1:10001\")")?;
    app.wait_for_gone("emulator.row-device", Duration::from_secs(1))?;

    app.press("Manager")?;
    app.wait_for("id:emulator.local")?;
    app.press("id:emulator.local")?;
    app.wait_for("emulator.row-device")?;
    app.right_click("emulator.row-device")?;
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
    app.press("Device File Browser")?;
    app.wait_for("Files true")?;
    app.wait_for("Target Some(\"127.0.0.1:10001\")")
}
