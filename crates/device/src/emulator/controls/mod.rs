//! Controls are bound to the provider, HDC endpoint and lifetime of the job
//! that launched the emulator. Callers cannot supply a target or a shell command.
mod display;
mod gpx;
mod guest;
#[cfg(test)]
mod guest_tests;
mod scenario;
use super::*;
use open_deveco_core::{
    EmulatorCapabilities, EmulatorControl, EmulatorKey as Key, EmulatorSnapshot as Snapshot,
    GpxPlayback,
};
use std::process::Command;

/// Only the bound loopback endpoint can be cloned into the GPX worker.
#[derive(Debug, Clone)]
struct Guest {
    hdc: PathBuf,
    target: String,
    closing: Arc<AtomicBool>,
}

#[derive(Debug)]
pub(in crate::emulator) struct Session {
    guest: Guest,
    tool: Option<PathBuf>,
    monitor: Option<qmp::Monitor>,
    store: Option<snapshots::Store>,
    player: gpx::Player,
    capabilities: Option<EmulatorCapabilities>,
}

// Physical devices and emulators share the public DMS shell commands.
// A physical target is only queried following an explicit user action.
fn device_display(tc: &ToolchainSettings, id: &str) -> CoreResult<Guest> {
    crate::debug::device(id)?;
    Ok(Guest {
        hdc: crate::hdc::resolve_hdc(tc)?,
        target: id.into(),
        closing: Default::default(),
    })
}

pub(crate) fn hardware(
    tc: &ToolchainSettings,
    id: &str,
) -> CoreResult<open_deveco_core::DeviceHardware> {
    let guest = device_display(tc, id)?;
    let param = |key: &str| {
        guest
            .shell(&["param", "get", key])
            .map(|s| s.trim().to_owned())
    };
    let model = param("const.product.model")?;
    let api = param("const.ohos.apiversion")?.parse().ok();
    let abi = param("const.product.cpu.abilist")?;
    let resolution = guest.display_size().unwrap_or_else(|err| {
        log::debug!("Display dimensions unavailable: {err}");
        None
    });
    Ok(open_deveco_core::DeviceHardware {
        model,
        api,
        abi,
        resolution,
    })
}

pub(crate) fn rotate_display(tc: &ToolchainSettings, id: &str) -> CoreResult<()> {
    let guest = device_display(tc, id)?;
    let mut cap = EmulatorCapabilities::default();
    guest.probe_display(&mut cap);
    if !cap.rotation {
        return Err(invalid("Display rotation is unavailable on this device"));
    }
    guest.rotate(true)
}

impl Guest {
    fn shell(&self, args: &[&str]) -> CoreResult<String> {
        if self.closing.load(Ordering::Acquire) {
            return Err(failed("Emulator stopped"));
        }
        let s = runtime::output(
            Command::new(&self.hdc)
                .args(["-t", &self.target, "shell"])
                .args(args),
        )?;
        if let Some(error) = crate::hdc::check_hdc_output_error(&s, "") {
            return Err(failed(error));
        }
        Ok(s)
    }
}

impl Session {
    pub(super) fn new(
        hdc: PathBuf,
        port: u16,
        tool: Option<PathBuf>,
        monitor: Option<qmp::Monitor>,
        store: Option<snapshots::Store>,
        closing: Arc<AtomicBool>,
    ) -> Self {
        Self {
            guest: Guest {
                hdc,
                target: format!("127.0.0.1:{port}"),
                closing,
            },
            tool,
            monitor,
            store,
            player: Default::default(),
            capabilities: None,
        }
    }
    fn battery_info(&self, key: &str) -> CoreResult<u8> {
        let text = self
            .guest
            .shell(&["hidumper", "-s", "BatteryService", "-a", "-i"])?;
        text.lines()
            .find_map(|line| line.trim().strip_prefix(key)?.trim().parse().ok())
            .ok_or_else(|| failed(format!("Missing BatteryService field {key}")))
    }
    fn set_battery(&self, capacity: u8) -> CoreResult<()> {
        // hdc quotes a single argument containing spaces. Literal quotes
        // here would make hidumper parse the number as a process ID.
        self.guest.shell(&[
            "hidumper",
            "-s",
            "BatteryService",
            "-a",
            &format!("--capacity {capacity}"),
        ])?;
        if self.battery_info("capacity:")? != capacity {
            return Err(failed("BatteryService did not apply the requested level"));
        }
        Ok(())
    }
    fn set_charging(&self, plugged: bool, can_set_level: bool) -> CoreResult<()> {
        // BatteryService reattaches power by resetting the whole battery.
        // Preserve the simulated capacity across that reset.
        let preserve = (plugged && can_set_level)
            .then(|| self.battery_info("capacity:"))
            .transpose()?;
        self.guest.shell(&[
            "hidumper",
            "-s",
            "BatteryService",
            "-a",
            if plugged { "-r" } else { "-u" },
        ])?;
        if let Some(level) = preserve {
            self.set_battery(level)?;
        }
        if (self.battery_info("pluggedType:")? != 0) != plugged {
            return Err(failed(
                "BatteryService did not apply the requested power state",
            ));
        }
        Ok(())
    }
    fn restore(&mut self, key: &str) -> CoreResult<()> {
        // loadvm rewinds guest TCP state. Retire the host's connection
        // before the restore, then establish a fresh one even on failure.
        runtime::output(Command::new(&self.guest.hdc).args([
            "tconn",
            &self.guest.target,
            "-remove",
        ]))?;
        let result = self.qmp()?.checkpoint("loadvm", key);
        let reconnect = runtime::connect_hdc(&self.guest.hdc, &self.guest.target);
        match (result, reconnect) {
            (Err(load), Err(hdc)) => Err(failed(format!("{load} · {hdc}"))),
            (Err(e), _) | (_, Err(e)) => Err(e),
            (Ok(()), Ok(())) => Ok(()),
        }
    }
    pub(super) fn display_size(&self) -> CoreResult<Option<(u32, u32)>> {
        self.guest.display_size()
    }
    fn scenario(&self, spec: &EmulatorSpec) -> CoreResult<scenario::Scenario> {
        Ok(scenario::Scenario {
            tool: self
                .tool
                .clone()
                .ok_or_else(|| invalid("No scenario provider"))?,
            name: spec.name.clone(),
        })
    }
    fn locator(
        &self,
        spec: &EmulatorSpec,
    ) -> CoreResult<impl Fn(gpx::Point) -> CoreResult<()> + use<>> {
        let guest = self.guest.clone();
        let scenario = self
            .tool
            .is_some()
            .then(|| self.scenario(spec))
            .transpose()?;
        Ok(move |point| match &scenario {
            Some(provider) => provider.locate(point),
            None => guest.locate(point),
        })
    }

    pub(super) fn probe(&mut self, spec: &EmulatorSpec) -> CoreResult<EmulatorCapabilities> {
        let mut cap = EmulatorCapabilities::default();
        let help = |args: &[&str]| self.guest.shell(args).unwrap_or_default();
        if self.monitor.is_some() {
            self.guest.probe_display(&mut cap);
            self.guest.probe_bridge(&mut cap);
            cap.network = true;
            cap.keys
                .extend([Key::VolumeUp, Key::VolumeDown, Key::Power]);
            let battery = help(&["hidumper", "-s", "BatteryService", "-a", "-h"]);
            cap.battery = battery.contains("--capacity");
            cap.charging = battery.contains("-u: unplug") && battery.contains("-r: reset");
            if let Some(store) = &self.store {
                cap.snapshot = store.state()?;
                cap.checkpoints = store.checkpoints()?;
            }
        } else {
            self.scenario(spec)?.probe(spec, &mut cap)?;
        }
        let power = help(&["power-shell", "setmode", "-h"]);
        cap.power_saver = power.contains("600") && power.contains("603");
        if help(&["uitest", "uiInput", "help"]).contains("keyEvent") {
            cap.keys.extend([Key::Home, Key::Back, Key::Recent]);
        }
        self.capabilities = Some(cap.clone());
        Ok(cap)
    }
    pub(super) fn execute(&mut self, spec: &EmulatorSpec, cmd: EmulatorControl) -> CoreResult<()> {
        use EmulatorControl::*;
        if self.guest.closing.load(Ordering::Acquire) {
            return Err(failed("Emulator stopped"));
        }
        let cap = match &self.capabilities {
            Some(cap) => cap.clone(),
            None => self.probe(spec)?,
        };
        let saved = matches!(cap.snapshot, Snapshot::Saved | Snapshot::QuickBoot);
        let allowed = match cmd {
            SetLocation { .. } | PlayGpxTrack { .. } | PauseGpx(_) | StopGpx => cap.location,
            SetBattery(n) => cap.battery && n <= 100,
            SetCharging(_) => cap.charging,
            SetPowerSaver(_) => cap.power_saver,
            SetNetwork(_) => cap.network,
            SetSensor(sensor, _) | SetSensorAxes(sensor, _) => cap.sensors.contains(&sensor),
            SetLatency(ms) => cap.latency && ms <= 5000,
            SetCameraPattern(_) => cap.camera,
            Rotate { .. } => cap.rotation,
            SetFoldState(fold) => cap.folds.contains(&fold),
            PressKey(key) => cap.keys.contains(&key),
            CreateCheckpoint(_) => cap.snapshot != Snapshot::Unsupported,
            RestoreCheckpoint(ref name) => cap.checkpoints.iter().any(|(n, ok)| n == name && *ok),
            DeleteCheckpoint(ref name) => cap.checkpoints.iter().any(|(n, _)| n == name),
            SaveSnapshot => cap.snapshot != Snapshot::Unsupported,
            LoadSnapshot | SetQuickBoot(_) => saved,
        };
        if !allowed {
            return Err(invalid("Unsupported emulator control or invalid value"));
        }
        match cmd {
            SetLocation {
                latitude,
                longitude,
                altitude,
            } => {
                let point = gpx::Point {
                    latitude,
                    longitude,
                    altitude,
                }
                .validate()?;
                self.player.stop();
                self.locator(spec)?(point)
            }
            PlayGpxTrack {
                path,
                speed,
                repeat,
            } => {
                let locate = self.locator(spec)?;
                self.player
                    .play(&path, speed, repeat, self.guest.closing.clone(), locate)
            }
            PauseGpx(paused) => self.player.pause(paused),
            StopGpx => {
                self.player.stop();
                Ok(())
            }
            SetPowerSaver(on) => self
                .guest
                .shell(&["power-shell", "setmode", if on { "603" } else { "600" }])
                .map(|_| ()),
            PressKey(k @ (Key::Home | Key::Back | Key::Recent)) => self
                .guest
                .shell(&[
                    "uitest",
                    "uiInput",
                    "keyEvent",
                    match k {
                        Key::Home => "Home",
                        Key::Back => "Back",
                        _ => "2210",
                    },
                ])
                .map(|_| ()),
            _ if self.tool.is_some() => self.scenario(spec)?.apply(cmd),
            Rotate { clockwise } => self.guest.rotate(clockwise),
            SetFoldState(fold) => self.guest.fold(fold),
            SetSensor(sensor, value) => self.guest.sensor(sensor, value),
            SetSensorAxes(sensor, axes) => self.guest.axes(sensor, axes),
            SetLatency(ms) => self.guest.latency(ms),
            SetCameraPattern(pattern) => self.guest.camera(&pattern),
            SetBattery(n) => self.set_battery(n),
            SetCharging(value) => self.set_charging(value, cap.battery),
            SetNetwork(online) => self.qmp()?.network(online),
            PressKey(key) => self.qmp()?.key(key),
            CreateCheckpoint(name) => {
                self.capabilities = None;
                let store = self
                    .store
                    .as_ref()
                    .ok_or_else(|| failed("No checkpoint store"))?;
                let monitor = self
                    .monitor
                    .as_mut()
                    .ok_or_else(|| failed("QEMU monitor unavailable"))?;
                store.create(&name, |key| monitor.checkpoint("savevm", key))
            }
            RestoreCheckpoint(name) => {
                self.capabilities = None;
                self.player.stop();
                self.restore(&snapshots::tag(&name)?)
            }
            DeleteCheckpoint(name) => {
                self.capabilities = None;
                self.qmp()?.checkpoint("delvm", &snapshots::tag(&name)?)?;
                self.store
                    .as_ref()
                    .ok_or_else(|| failed("No checkpoint store"))?
                    .forget(&name)
            }
            SaveSnapshot | LoadSnapshot | SetQuickBoot(_) => {
                if cmd == SaveSnapshot {
                    self.qmp()?.snapshot(true)?;
                } else if cmd == LoadSnapshot {
                    self.player.stop();
                    self.restore("ode")?;
                }
                let store = self
                    .store
                    .as_ref()
                    .ok_or_else(|| failed("No snapshot store"))?;
                match cmd {
                    SaveSnapshot => store.record(cap.snapshot == Snapshot::QuickBoot)?,
                    SetQuickBoot(value) => store.record(value)?,
                    _ => {}
                }
                self.capabilities = None;
                Ok(())
            }
        }
    }
    fn qmp(&mut self) -> CoreResult<&mut qmp::Monitor> {
        self.monitor
            .as_mut()
            .ok_or_else(|| failed("QEMU monitor unavailable"))
    }
}

impl Manager {
    pub(super) fn controls<T>(
        &self,
        id: &str,
        f: impl FnOnce(&mut Session, &EmulatorSpec) -> CoreResult<T>,
    ) -> CoreResult<T> {
        let mut jobs = lock(&self.jobs);
        let item = self.instance(id)?;
        if self.closing.load(Ordering::Acquire) || item.status != EmulatorStatus::Running {
            return Err(invalid("Start the emulator first"));
        }
        let session = jobs
            .get_mut(id)
            .filter(|j| !j.finished())
            .and_then(|j| j.controls.as_mut())
            .ok_or_else(|| invalid("No managed emulator session"))?;
        if item
            .hdc_port
            .is_none_or(|p| format!("127.0.0.1:{p}") != session.guest.target)
        {
            return Err(invalid("Changed emulator endpoint"));
        }
        f(session, &item.spec)
    }
    pub(super) fn playback_progress(&self, id: &str) -> GpxPlayback {
        self.jobs
            .try_lock()
            .ok()
            .and_then(|jobs| jobs.get(id)?.controls.as_ref().map(|s| s.player.status()))
            .unwrap_or_default()
    }
}
