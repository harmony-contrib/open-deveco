//! The external DevEco tool advertises its public scenario switches in -help.
//! Sensor descriptions belong to the user's SDK and are read at runtime.
use super::*;
use open_deveco_core::{EmulatorFoldState as Fold, EmulatorSensor as Sensor};

#[derive(Debug, Clone)]
pub(super) struct Scenario {
    pub tool: PathBuf,
    pub name: String,
}

fn matrix(raw: &str, device: &EmulatorSpec) -> Vec<Sensor> {
    let Ok(records) = serde_json::from_str::<Vec<serde_json::Value>>(raw) else {
        return vec![];
    };
    let Some(api) = device.api_version else {
        return vec![];
    };
    let kind = device.kind.to_ascii_lowercase().replace(' ', "_");
    records
        .iter()
        .filter_map(|entry| {
            let sensor = match entry["sensorName"].as_str()? {
                "ambientLight" => Sensor::Light,
                "pedometer" => Sensor::Steps,
                "heartRate" => Sensor::HeartRate,
                _ => return None,
            };
            let supported = entry["supportedDevicesByVersion"]
                .as_array()?
                .iter()
                .filter_map(|m| {
                    Some((m["sinceApiVersion"].as_u64()?, m["deviceTypes"].as_array()?))
                })
                .filter(|(level, _)| *level <= u64::from(api))
                .max_by_key(|(level, _)| *level)?
                .1;
            supported
                .iter()
                .any(|k| k.as_str().is_some_and(|s| s.eq_ignore_ascii_case(&kind)))
                .then_some(sensor)
        })
        .collect()
}

fn folds(kind: &str) -> Vec<Fold> {
    match kind.to_ascii_lowercase().replace([' ', '_'], "").as_str() {
        "foldable" | "foldablefold" | "puraxmax" => vec![Fold::Open, Fold::HalfOpen, Fold::Closed],
        "widefold" => vec![Fold::Open, Fold::Closed],
        "2in1foldable" | "2in1foldablefold" => {
            vec![Fold::Open, Fold::Portrait, Fold::HalfOpen, Fold::Closed]
        }
        "triplefold" => vec![Fold::Triple, Fold::Double, Fold::Single],
        _ => vec![],
    }
}

impl Scenario {
    pub(super) fn probe(
        &self,
        spec: &EmulatorSpec,
        cap: &mut EmulatorCapabilities,
    ) -> CoreResult<()> {
        let help = runtime::output(Command::new(&self.tool).arg("-help"))?;
        let flag = |key: &str| {
            help.lines()
                .any(|l| l.trim_start().split([':', ' ', '\t']).next() == Some(key))
        };
        if !flag("-instance") {
            return Ok(());
        }
        cap.location = flag("-gps") && flag("-latitude") && flag("-longitude") && flag("-altitude");
        cap.battery = flag("-battery");
        cap.charging = flag("-batteryStatus");
        cap.rotation = flag("-rotation");
        if flag("-foldedState") {
            cap.folds = folds(&spec.kind);
        }
        if flag("-power") {
            cap.keys.push(Key::Power);
        }
        if flag("-volume") {
            cap.keys.extend([Key::VolumeUp, Key::VolumeDown]);
        }
        if flag("-sensor")
            && let Some(dir) = self.tool.parent()
        {
            let path = dir.join("sensorList.json");
            if path.is_file() {
                let mut raw = String::new();
                fs::File::open(path)
                    .map_err(failed)?
                    .take(1 << 20)
                    .read_to_string(&mut raw)
                    .map_err(failed)?;
                cap.sensors = matrix(&raw, spec)
                    .into_iter()
                    .filter(|s| {
                        flag(match s {
                            Sensor::Light => "-light",
                            Sensor::Steps => "-steps",
                            Sensor::HeartRate => "-heartrate",
                            Sensor::Shake => "-shake",
                            _ => return false,
                        })
                    })
                    .collect()
            }
        }
        if flag("-shake") {
            cap.sensors.push(Sensor::Shake);
        }
        Ok(())
    }
    fn run(&self, args: &[&str]) -> CoreResult<()> {
        if self.name.trim().is_empty()
            || self.name.starts_with('-')
            || self.name.chars().any(char::is_control)
        {
            return Err(invalid("Invalid emulator instance name"));
        }
        let output = runtime::output(
            Command::new(&self.tool)
                .args(["-instance", &self.name])
                .args(args),
        )?;
        if let Some(error) = crate::hdc::check_hdc_output_error(&output, "") {
            return Err(failed(error));
        }
        Ok(())
    }
    pub(super) fn locate(&self, point: gpx::Point) -> CoreResult<()> {
        let p = point.validate()?;
        let lat = p.latitude.to_string();
        let lon = p.longitude.to_string();
        let mut args = vec!["-gps", "-latitude", &lat, "-longitude", &lon];
        let altitude = p.altitude.map(|v| v.to_string());
        if let Some(height) = altitude.as_deref() {
            args.extend(["-altitude", height]);
        }
        self.run(&args)
    }
    pub(super) fn apply(&self, cmd: EmulatorControl) -> CoreResult<()> {
        use EmulatorControl::*;
        match cmd {
            SetBattery(n) => self.run(&["-battery", &n.to_string()]),
            SetCharging(charging) => {
                self.run(&["-batteryStatus", if charging { "1" } else { "0" }])
            }
            Rotate { clockwise } => {
                self.run(&["-rotation", if clockwise { "right" } else { "left" }])
            }
            SetFoldState(fold) => self.run(&[
                "-foldedState",
                match fold {
                    Fold::Open => "open",
                    Fold::HalfOpen => "half-open",
                    Fold::Closed => "close",
                    Fold::Portrait => "vertical-open",
                    Fold::Single => "single",
                    Fold::Double => "double",
                    Fold::Triple => "triple",
                },
            ]),
            PressKey(Key::Power) => self.run(&["-power"]),
            PressKey(Key::VolumeDown) => self.run(&["-volume", "down"]),
            PressKey(Key::VolumeUp) => self.run(&["-volume", "up"]),
            SetSensor(Sensor::Shake, _) => self.run(&["-shake"]),
            SetSensor(sensor, n) => {
                let name = match sensor {
                    Sensor::Light if (0.0..=100000.).contains(&n) => "-light",
                    Sensor::HeartRate if (0.0..=255.).contains(&n) && n.fract() == 0. => {
                        "-heartrate"
                    }
                    Sensor::Steps if (0.0..=100000.).contains(&n) && n.fract() == 0. => "-steps",
                    _ => return Err(invalid("Invalid sensor value")),
                };
                self.run(&["-sensor", name, &n.to_string()])
            }
            _ => Err(invalid("Unsupported DevEco control")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sensor_availability_tracks_installed_api_and_form_factor() {
        let mut s = EmulatorSpec {
            host_audio: false,
            name: "test".into(),
            provider: EmulatorBackend::LocalDevEco,
            arch: "arm64".into(),
            version: "1".into(),
            api_version: Some(12),
            kind: "phone".into(),
            cpu: 2,
            memory_mb: 1024,
            storage_gb: 2,
            width: 800,
            height: 800,
            image: PathBuf::new(),
        };
        let raw = r#"[{"sensorName":"ambientLight","supportedDevicesByVersion":[{"sinceApiVersion":12,"deviceTypes":["phone","wearable"]}]},{"sensorName":"heartRate","supportedDevicesByVersion":[{"sinceApiVersion":14,"deviceTypes":["wearable"]}]}]"#;
        assert_eq!(matrix(raw, &s), [Sensor::Light]);
        s.kind = "wearable".into();
        assert_eq!(matrix(raw, &s), [Sensor::Light]);
        s.api_version = Some(14);
        assert_eq!(matrix(raw, &s), [Sensor::Light, Sensor::HeartRate]);
        s.api_version = None;
        assert!(matrix(raw, &s).is_empty());
        assert!(folds("Phone").is_empty());
        assert_eq!(folds("FoldableFold"), folds("foldable"));
        assert!(folds("2in1_foldable").contains(&Fold::Portrait));
        assert_eq!(
            folds("TripleFold"),
            [Fold::Triple, Fold::Double, Fold::Single]
        );
    }

    #[cfg(unix)]
    #[test]
    fn mock_provider_receives_literal_location_and_validates_sensor_bounds() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let tool = dir.path().join("Emulator");
        fs::write(&tool, "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$0.log\"\n").unwrap();
        fs::set_permissions(&tool, fs::Permissions::from_mode(0o755)).unwrap();
        let cli = Scenario {
            tool,
            name: "Phone 1".into(),
        };
        cli.locate(gpx::Point {
            latitude: 1.,
            longitude: -40.,
            altitude: Some(4.),
        })
        .unwrap();
        assert_eq!(
            fs::read_to_string(dir.path().join("Emulator.log")).unwrap(),
            "-instance\nPhone 1\n-gps\n-latitude\n1\n-longitude\n-40\n-altitude\n4\n"
        );
        assert!(
            cli.apply(EmulatorControl::SetSensor(Sensor::HeartRate, 256.))
                .is_err()
        );
    }
}
