use super::*;
use runner::{INSTALL, QUERY, capture};
use serde::Deserialize;
use std::{collections::BTreeMap, process::Command};

pub(super) struct Simulator {
    pub(super) xcrun: PathBuf,
    pub(super) developer: Option<PathBuf>,
    pub(super) plutil: PathBuf,
}

#[derive(Deserialize)]
struct Inventory {
    devices: BTreeMap<String, Vec<SimDevice>>,
}

#[derive(Deserialize)]
struct SimDevice {
    name: String,
    udid: String,
    state: String,
    #[serde(rename = "isAvailable")]
    available: bool,
}

fn udid(value: &str) -> bool {
    value.len() == 36 && uuid::Uuid::parse_str(value).is_ok()
}

fn online(json: &str) -> CoreResult<Vec<DeviceInfo>> {
    let inventory: Inventory = serde_json::from_str(json)
        .map_err(|e| failed(format!("Invalid simctl device list: {e}")))?;
    let mut devices = Vec::new();
    for (runtime, entries) in inventory.devices {
        let Some(version) = runtime.strip_prefix("com.apple.CoreSimulator.SimRuntime.iOS-") else {
            continue;
        };
        for device in entries {
            if device.available && device.state == "Booted" && udid(&device.udid) {
                devices.push(DeviceInfo {
                    id: device.udid,
                    name: format!("{} (iOS {})", device.name, version.replace('-', ".")),
                    state: DeviceState::Online,
                    is_emulator: true,
                });
            }
        }
    }
    Ok(devices)
}

fn bundle_id(value: &str) -> CoreResult<&str> {
    let id = value.trim();
    if id.len() > 255
        || !id.contains('.')
        || !id.split('.').all(|part| {
            !part.is_empty()
                && !part.starts_with('-')
                && part.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
        })
    {
        return Err(invalid("Invalid CFBundleIdentifier in iOS app"));
    }
    Ok(id)
}

impl Simulator {
    pub(super) fn resolve(tools: &Tools) -> CoreResult<Self> {
        if !cfg!(target_os = "macos") {
            return Err(invalid("iOS deployment requires macOS and Xcode"));
        }
        let xcrun = resolve(
            path(&tools.xcrun_path).or_else(|| Some(PathBuf::from("/usr/bin/xcrun"))),
            "Xcode xcrun",
        )?;
        let developer = path(&tools.xcode_path).map(|p| {
            if p.extension().is_some_and(|e| e == "app") {
                p.join("Contents/Developer")
            } else {
                p
            }
        });
        if developer
            .as_ref()
            .is_some_and(|p| !p.is_absolute() || !p.is_dir())
        {
            return Err(invalid(
                "Invalid Xcode installation. Check Settings > ArkUI-X",
            ));
        }
        Ok(Self {
            xcrun,
            developer,
            plutil: "/usr/bin/plutil".into(),
        })
    }

    fn xcrun(&self, tool: &str) -> Command {
        let mut command = Command::new(&self.xcrun);
        if let Some(developer) = &self.developer {
            command.env("DEVELOPER_DIR", developer);
        }
        command.arg(tool);
        command
    }

    pub(super) fn physical_devices(&self, cancel: &AtomicBool) -> CoreResult<Vec<DeviceInfo>> {
        let temp = tempfile::tempdir().map_err(failed)?;
        let file = temp.path().join("devices.json");
        capture(
            self.xcrun("devicectl")
                .args(["list", "devices", "--quiet", "--json-output"])
                .arg(&file),
            cancel,
            QUERY,
        )?
        .checked("xcrun devicectl list devices")?;
        physical(&std::fs::read_to_string(file).map_err(failed)?)
    }

    pub(super) fn devices(&self, cancel: &AtomicBool) -> CoreResult<Vec<DeviceInfo>> {
        let list = capture(
            self.xcrun("simctl").args(["list", "devices", "--json"]),
            cancel,
            QUERY,
        )?
        .checked("xcrun simctl list devices")?;
        online(&list)
    }

    pub(super) fn run(
        &self,
        run: &ArkUiXRun,
        cancel: &AtomicBool,
        output: &mut dyn FnMut(String),
    ) -> CoreResult<()> {
        let id = &run.device_id;
        if !udid(id) {
            return Err(invalid("Select an iOS device or booted simulator"));
        }
        let app = artifact(&run.artifact, "app")?;
        let plist = app.join("Info.plist");
        if !plist.is_file() || plist.is_symlink() {
            return Err(invalid("Missing or invalid Info.plist in iOS app"));
        }
        let value = capture(
            Command::new(&self.plutil)
                .args(["-extract", "CFBundleIdentifier", "raw", "-o", "-"])
                .arg(&plist),
            cancel,
            QUERY,
        )?
        .checked("plutil CFBundleIdentifier")?;
        let bundle = bundle_id(&value)?;
        if run.target == ArkUiXTarget::IosDevice {
            if !self
                .physical_devices(cancel)?
                .iter()
                .any(|d| d.id.eq_ignore_ascii_case(id))
            {
                return Err(invalid("Select a connected, paired iOS device"));
            }
            output(format!(
                "xcrun devicectl device install app --device {id} {}",
                app.display()
            ));
            capture(
                self.xcrun("devicectl")
                    .args(["device", "install", "app", "--device", id])
                    .arg(&app),
                cancel,
                INSTALL,
            )?
            .checked("devicectl device install app")?;
            output(format!(
                "xcrun devicectl device process launch --device {id} --console {bundle}"
            ));
            return runner::stream(
                self.xcrun("devicectl").args([
                    "device",
                    "process",
                    "launch",
                    "--device",
                    id,
                    "--terminate-existing",
                    "--console",
                    bundle,
                ]),
                cancel,
                output,
                || Ok(false),
            );
        }
        if !self
            .devices(cancel)?
            .iter()
            .any(|d| d.id.eq_ignore_ascii_case(id))
        {
            return Err(invalid("Select a booted, available iOS Simulator"));
        }
        output(format!("xcrun simctl install {id} {}", app.display()));
        capture(
            self.xcrun("simctl").args(["install", id]).arg(&app),
            cancel,
            INSTALL,
        )?
        .checked("simctl install")?;
        output(format!("xcrun simctl launch --console {id} {bundle}"));
        runner::check(cancel)?;
        // --console attaches only to this app's stdout/stderr and exits with it.
        let result = runner::stream(
            self.xcrun("simctl")
                .args(["launch", "--console", id, bundle]),
            cancel,
            output,
            || Ok(false),
        );
        if cancel.load(Ordering::Acquire) {
            capture(
                self.xcrun("simctl").args(["terminate", id, bundle]),
                &AtomicBool::new(false),
                QUERY,
            )?
            .checked("simctl terminate")?;
            return Ok(());
        }
        result
    }
}

fn physical(text: &str) -> CoreResult<Vec<DeviceInfo>> {
    let json: serde_json::Value = serde_json::from_str(text).map_err(failed)?;
    let devices = json["result"]["devices"]
        .as_array()
        .ok_or_else(|| failed("Missing devicectl result.devices"))?;
    Ok(devices
        .iter()
        .filter_map(|d| {
            let id = d["identifier"].as_str().filter(|id| udid(id))?;
            let connection = &d["connectionProperties"];
            if d["hardwareProperties"]["platform"] != "iOS"
                || connection["pairingState"] != "paired"
                || (connection["tunnelState"] != "connected"
                    && d["deviceProperties"]["ddiServicesAvailable"] != true)
            {
                return None;
            }
            Some(DeviceInfo {
                id: id.to_owned(),
                name: d["deviceProperties"]["name"]
                    .as_str()
                    .unwrap_or(id)
                    .to_owned(),
                state: DeviceState::Online,
                is_emulator: false,
            })
        })
        .collect())
}

#[test]
fn devicectl_filters_unpaired_and_offline_devices() {
    let mut device = serde_json::json!({"identifier":"df023ee1-5972-4bf9-b7b3-e4bdfb169040",
        "hardwareProperties":{"platform":"iOS"},"deviceProperties":{"name":"iPhone"},
        "connectionProperties":{"pairingState":"paired","tunnelState":"connected"}});
    let parsed = |d: &serde_json::Value| {
        physical(&serde_json::json!({"result":{"devices":[d]}}).to_string()).unwrap()
    };
    assert!(!parsed(&device)[0].is_emulator);
    device["connectionProperties"]["pairingState"] = "unpaired".into();
    assert!(parsed(&device).is_empty());
    device["connectionProperties"]["pairingState"] = "paired".into();
    device["connectionProperties"]["tunnelState"] = "disconnected".into();
    assert!(parsed(&device).is_empty());
}
