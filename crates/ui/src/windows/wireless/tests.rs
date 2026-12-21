use super::*;
use crate::services::set_app_services;
use nsh_engine::{EngineConfig, Size};
use nsh_testing::Headless;
use open_deveco_core::{AppServices, CoreResult, DeviceService};
use std::sync::{Arc, Mutex};

#[test]
fn address_validation_distinguishes_the_host_and_port() {
    for addr in ["192.0.2.1:1025", "127.0.0.1:65535", "[::1]:5555"] {
        assert_eq!(address::parse(addr).unwrap().to_string(), addr);
    }
    for addr in [
        "localhost:5555",
        "192.0.2.1",
        "[::]:1234",
        "192.0.2.1:5555 -remove",
    ] {
        assert!(address::parse(addr).is_err());
    }
    for addr in ["0.0.2.0:1234", "999.0.2.1:5555", "999.999.999.999"] {
        assert_eq!(address::parse(addr), Err("wireless.first_octet"));
    }
    for addr in ["192.0.2.1:1024", "192.0.2.1:65536"] {
        assert_eq!(address::parse(addr), Err("wireless.port"));
    }
}

struct Restore(AppServices);
impl Drop for Restore {
    fn drop(&mut self) {
        set_app_services(self.0.clone());
    }
}

#[derive(Default)]
struct Devices {
    calls: Mutex<Vec<String>>,
    target: Mutex<Option<String>>,
}

impl DeviceService for Devices {
    fn name(&self) -> &'static str {
        "wireless"
    }
    fn list_devices(&self) -> CoreResult<Vec<DeviceInfo>> {
        let mut devices = vec![DeviceInfo {
            id: "usb-A".into(),
            name: "USB sample".into(),
            is_emulator: false,
            state: DeviceState::Online,
        }];
        if let Some(addr) = self.target.lock().unwrap().clone() {
            devices.push(DeviceInfo {
                id: addr,
                name: "Wireless sample".into(),
                is_emulator: false,
                state: DeviceState::Online,
            });
        }
        Ok(devices)
    }
    fn connect_remote_device(&self, addr: &str) -> CoreResult<()> {
        self.calls.lock().unwrap().push(addr.into());
        if addr == "192.0.2.1:5555" {
            return Err(CoreError::ProcessFailed("Test connection refused".into()));
        }
        *self.target.lock().unwrap() = Some(addr.into());
        Ok(())
    }
    fn disconnect_remote_device(&self, addr: &str) -> CoreResult<()> {
        self.calls
            .lock()
            .unwrap()
            .push(format!("disconnect {addr}"));
        *self.target.lock().unwrap() = None;
        Ok(())
    }
    fn install_package(&self, _: &str, _: &std::path::Path) -> CoreResult<()> {
        unreachable!()
    }
}

#[component]
fn DialogHarness() -> impl IntoElement {
    crate::theme::apply_ide_theme();
    crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
    crate::plugins::initialize();
    view()
        .size_full()
        .flex_col()
        .child(primary_button("Open IP", open))
        .child(dialog())
}

#[test]
fn connecting_only_remembers_successful_targets_and_can_reconnect() -> Result<(), String> {
    let old = app_services();
    let devices = Arc::new(Devices::default());
    let _restore = Restore(old.clone());
    set_app_services(AppServices {
        device: devices.clone(),
        ..old
    });
    let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<DialogHarness>());
    cfg.viewport = Size::new(px(1050.), px(740.));
    let mut app = Headless::start(cfg).unwrap();
    app.wait_for("Open IP")?;
    app.press("Open IP")?;
    app.wait_for("id:wireless.address")?;
    app.wait_for("id:wireless.empty")?;
    assert!(!app.screen().matches("id:wireless.history")?);
    app.type_text("id:wireless.address", "")?;
    app.press_key("down")?;
    app.wait_for("No history records")?;
    app.press_key("escape")?;
    app.wait_for_gone("id:wireless.address", std::time::Duration::from_secs(1))?;
    app.press("Open IP")?;
    app.wait_for("id:wireless.address")?;
    assert!(
        app.screen()
            .accessibility(Some("id:wireless.connect"))?
            .unwrap()
            .disabled
    );
    app.type_text("id:wireless.address", "192.0.2.1:99999")?;
    app.wait_for("id:wireless.error")?;
    app.press_key("enter")?;
    app.wait_for("The valid port number is in the range from 1025 to 65535.")?;
    assert!(devices.calls.lock().unwrap().is_empty());
    app.clear("id:wireless.address")?;
    app.type_text("id:wireless.address", "192.0.2.1:5555")?;
    app.press("id:wireless.connect")?;
    app.wait_for("process failed: Test connection refused")?;
    app.clear("id:wireless.address")?;
    app.type_text("id:wireless.address", "192.0.2.2:5555")?;
    app.press("id:wireless.connect")?;
    app.wait_for("Wireless sample")?;
    app.press("Disconnect")?;
    app.wait_for("id:wireless.empty")?;
    app.press("id:wireless.close")?;
    app.wait_for("Open IP")?;
    app.press("Open IP")?;
    app.wait_for("id:wireless.address")?;
    app.type_text("id:wireless.address", "192.0.")?;
    app.wait_for("id:wireless.history-0")?;
    assert!(app.screen().layout("id:wireless.history-1")?.is_none());
    app.wait_for("id:wireless.error")?;
    app.press_key("escape")?;
    app.wait_for_gone("id:wireless.history", std::time::Duration::from_secs(1))?;
    app.wait_for("id:wireless.address")?;
    app.press_key("down")?;
    app.wait_for("id:wireless.history-0")?;
    app.press_key("enter")?;
    app.wait_for_gone("id:wireless.history", std::time::Duration::from_secs(1))?;
    assert!(!app.screen().matches("id:wireless.error")?);
    app.press("id:wireless.connect")?;
    app.wait_for("Wireless sample")?;
    assert_eq!(
        devices.calls.lock().unwrap().as_slice(),
        [
            "192.0.2.1:5555",
            "192.0.2.2:5555",
            "disconnect 192.0.2.2:5555",
            "192.0.2.2:5555"
        ]
    );
    app.press_key("escape")?;
    app.wait_for_gone("id:wireless.address", std::time::Duration::from_secs(1))?;
    Ok(())
}
