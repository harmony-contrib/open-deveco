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
            return Err(invalid("iOS Simulator requires macOS and Xcode"));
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

    fn command(&self) -> Command {
        let mut command = Command::new(&self.xcrun);
        if let Some(developer) = &self.developer {
            command.env("DEVELOPER_DIR", developer);
        }
        command.arg("simctl");
        command
    }

    pub(super) fn devices(&self, cancel: &AtomicBool) -> CoreResult<Vec<DeviceInfo>> {
        let list = capture(
            self.command().args(["list", "devices", "--json"]),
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
            return Err(invalid("Select a specific booted iOS Simulator"));
        }
        let app = artifact(&run.artifact, "app")?;
        let plist = app.join("Info.plist");
        if !plist.is_file() || plist.is_symlink() {
            return Err(invalid("Missing or invalid Info.plist in simulator app"));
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
        if !self
            .devices(cancel)?
            .iter()
            .any(|d| d.id.eq_ignore_ascii_case(id))
        {
            return Err(invalid("Select a booted, available iOS Simulator"));
        }
        output(format!("xcrun simctl install {id} {}", app.display()));
        capture(
            self.command().args(["install", id]).arg(&app),
            cancel,
            INSTALL,
        )?
        .checked("simctl install")?;
        output(format!("xcrun simctl launch --console {id} {bundle}"));
        runner::check(cancel)?;
        // --console attaches only to this app's stdout/stderr and exits with it.
        let result = runner::stream(
            self.command().args(["launch", "--console", id, bundle]),
            cancel,
            output,
            || Ok(false),
        );
        if cancel.load(Ordering::Acquire) {
            capture(
                self.command().args(["terminate", id, bundle]),
                &AtomicBool::new(false),
                QUERY,
            )?
            .checked("simctl terminate")?;
            return Ok(());
        }
        result
    }
}
