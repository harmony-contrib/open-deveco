//! The OpenHarmony QEMU package provides a guest-side client for its
//! hardware bridge. It speaks to the running daemon over a guest-local
//! socket, independent of host launcher scripts and their control sockets.
use super::*;
use open_deveco_core::EmulatorSensor as Sensor;
use std::time::{Duration, Instant};

const BRIDGE: &str = "/vendor/bin/qemu-hw-bridge";
const SENSOR_STATE: &str = "/data/service/el1/public/qemu_sensor_state.json";

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Acceleration {
    accel_connected: bool,
    accel_seq: u64,
    accel: [f64; 3],
}

// STATUS includes separate sequence counters inside each section. Never
// mistake a sensor sequence for a delivered GNSS frame.
fn section<'a>(status: &'a str, prefix: &str) -> Option<(bool, &'a str)> {
    let token = status
        .split_ascii_whitespace()
        .find_map(|s| s.strip_prefix(prefix))?;
    let (enabled, fields) = token.strip_suffix(')')?.split_once('(')?;
    Some((
        match enabled {
            "0" => false,
            "1" => true,
            _ => return None,
        },
        fields,
    ))
}

fn number<T: std::str::FromStr>(fields: &str, prefix: &str) -> Option<T> {
    fields
        .split(',')
        .find_map(|s| s.strip_prefix(prefix))?
        .parse()
        .ok()
}

fn near(actual: Option<f64>, wanted: f64, precision: f64) -> bool {
    actual.is_some_and(|v| (v - wanted).abs() <= precision)
}

pub(super) fn check_gps(status: &str, point: gpx::Point, previous: u64) -> bool {
    let Some((true, fields)) = section(status, "gnss=") else {
        return false;
    };
    number::<u8>(fields, "ready=") == Some(1)
        && number::<u64>(fields, "seq=").is_some_and(|n| n > previous)
        && near(number(fields, "lat="), point.latitude, 0.000051)
        && near(number(fields, "lon="), point.longitude, 0.000051)
}

impl Guest {
    fn bridge(&self, action: &str, data: Option<&str>) -> CoreResult<String> {
        let mut args = vec![BRIDGE, "--cmd", action];
        if let Some(value) = data {
            args.push(value);
        }
        let reply = self
            .shell(&args)
            .map_err(|_| failed("The QEMU hardware bridge is unavailable"))?;
        reply
            .trim()
            .strip_prefix(&format!("OK {action} "))
            .map(str::to_owned)
            .ok_or_else(|| failed(format!("The QEMU hardware bridge rejected {action}")))
    }

    pub(super) fn probe_bridge(&self, caps: &mut EmulatorCapabilities) {
        let Ok(raw) = self.bridge("STATUS", None) else {
            return;
        };
        // The bridge starts location_host lazily on the first GPS fix.
        if let Some((enabled, fields)) = section(&raw, "gnss=") {
            caps.location = number::<u64>(fields, "seq=").is_some()
                && matches!(
                    (enabled, number::<u8>(fields, "ready=")),
                    (false, Some(0)) | (true, Some(1))
                );
        }
        for field in raw.split_ascii_whitespace() {
            if field
                .strip_prefix("thermal=")
                .and_then(|v| v.strip_suffix('C'))
                .and_then(|n| n.parse::<f64>().ok())
                .is_some_and(f64::is_finite)
            {
                caps.sensors.push(Sensor::Thermal);
            }
            caps.latency |=
                field.starts_with("net=") && field.contains(",lat=") && field.ends_with("ms)");
            caps.camera |= field.strip_prefix("camera=").is_some_and(valid_pattern);
        }
        if let Some((true, fields)) = section(&raw, "sensor=") {
            if number::<f64>(fields, "prox=").is_some_and(f64::is_finite) {
                caps.sensors.push(Sensor::Proximity);
            }
            if number::<f64>(fields, "baro=").is_some_and(f64::is_finite) {
                caps.sensors.push(Sensor::Barometer);
            }
            if let Ok(data) = self.shell(&["cat", SENSOR_STATE])
                && let Ok(values) = serde_json::from_str::<serde_json::Value>(&data)
            {
                for (field, sensor) in [("gyro", Sensor::Gyroscope), ("magnetic", Sensor::Magnetic)]
                {
                    if values[field]
                        .as_array()
                        .is_some_and(|v| v.len() == 3 && v.iter().all(serde_json::Value::is_number))
                    {
                        caps.sensors.push(sensor);
                    }
                }
            }
            if number::<f64>(fields, "light=").is_some_and(f64::is_finite) {
                caps.sensors.push(Sensor::Light);
            }
            if number::<u8>(fields, "accel_ready=") == Some(1) && self.acceleration().is_ok() {
                caps.sensors.push(Sensor::Shake);
            }
        }
    }

    pub(super) fn locate(&self, point: gpx::Point) -> CoreResult<()> {
        let p = point.validate()?;
        let mut data = format!("{},{}", p.latitude, p.longitude);
        if let Some(alt) = p.altitude {
            data.push_str(&format!(",{alt}"));
        }
        let before = self.bridge("STATUS", None)?;
        let previous = section(&before, "gnss=")
            .and_then(|(_, fields)| number::<u64>(fields, "seq="))
            .ok_or_else(|| failed("Cannot read the QEMU GPS delivery counter"))?;
        let reply = self.bridge("GPS", Some(&data))?;
        let (coordinates, counter) = reply
            .split_once(" seq=")
            .ok_or_else(|| failed("Invalid QEMU GPS response"))?;
        let acknowledged = counter
            .parse::<u64>()
            .map_err(|_| failed("Invalid QEMU GPS delivery counter"))?;
        let mut values = coordinates.split(',').map(|s| s.parse::<f64>().ok());
        if !near(values.next().flatten(), p.latitude, 0.00000051)
            || !near(values.next().flatten(), p.longitude, 0.00000051)
            || p.altitude
                .is_some_and(|alt| !near(values.next().flatten(), alt, 0.0051))
        {
            return Err(failed("QEMU reported a different GPS fix"));
        }

        // A successful GPS acknowledgement can precede the GNSS driver
        // handshake. Poll the delivery state without resending the fix.
        let deadline = Instant::now() + Duration::from_secs(3);
        let after = previous.max(acknowledged.saturating_sub(1));
        loop {
            if check_gps(&self.bridge("STATUS", None)?, p, after) {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(failed("QEMU GNSS did not confirm delivery of the location"));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    fn acceleration(&self) -> CoreResult<Acceleration> {
        let raw = self.shell(&["cat", SENSOR_STATE])?;
        serde_json::from_str::<Acceleration>(&raw)
            .ok()
            .filter(|s| s.accel_connected && s.accel.iter().all(|a| a.abs() <= 156.9064))
            .ok_or_else(|| failed("Cannot read the QEMU accelerometer"))
    }

    fn pulse(&self, values: [f64; 3], previous: u64) -> CoreResult<u64> {
        let [x, y, z] = values;
        let reply = self.bridge("ACCEL", Some(&format!("{x},{y},{z}")))?;
        let (axes, seq) = reply
            .split_once(" seq=")
            .ok_or_else(|| failed("Invalid QEMU accelerometer response"))?;
        let mut axes = axes.split(',');
        if values
            .into_iter()
            .all(|v| near(axes.next().and_then(|a| a.parse().ok()), v, 0.0001))
            && let Ok(next) = seq.parse::<u64>()
            && next > previous
        {
            return Ok(next);
        }
        Err(failed("QEMU did not deliver the acceleration event"))
    }

    pub(super) fn axes(&self, sensor: Sensor, axes: [f64; 3]) -> CoreResult<()> {
        let (verb, bound) = match sensor {
            Sensor::Gyroscope => ("GYRO", 100.0),
            Sensor::Magnetic => ("MAGNETIC", 10000.0),
            _ => return Err(invalid("Unsupported three-axis sensor")),
        };
        if !axes.iter().all(|n| n.abs() <= bound) {
            return Err(invalid("Axis outside supported range"));
        }
        let [x, y, z] = axes;
        let result = self.bridge(verb, Some(&format!("{x:.4},{y:.4},{z:.4}")))?;
        let mut sample = result.split(',');
        if axes
            .into_iter()
            .all(|v| near(sample.next().and_then(|n| n.parse().ok()), v, 0.001))
            && sample.next().is_none()
        {
            Ok(())
        } else {
            Err(failed("QEMU returned different sensor readings"))
        }
    }
    pub(super) fn camera(&self, pattern: &str) -> CoreResult<()> {
        if !valid_pattern(pattern) {
            return Err(invalid("Invalid camera pattern"));
        }
        if self.bridge("CAMERA", Some(pattern))? != pattern {
            return Err(failed("QEMU did not update the camera pattern"));
        }
        Ok(())
    }
    pub(super) fn latency(&self, ms: u16) -> CoreResult<()> {
        let reply = self.bridge("NETWORK", Some(&format!("latency:{ms}")))?;
        if !reply
            .split_ascii_whitespace()
            .any(|s| s == format!("latency={ms}ms"))
        {
            return Err(failed("QEMU did not update simulated network latency"));
        }
        Ok(())
    }

    pub(super) fn sensor(&self, sensor: Sensor, value: f64) -> CoreResult<()> {
        match sensor {
            Sensor::Light if (0.0..=100000.).contains(&value) => {
                let reply = self.bridge("LIGHT", Some(&value.to_string()))?;
                let raw = self.bridge("STATUS", None)?;
                if near(reply.parse().ok(), value, 0.01)
                    && let Some((true, fields)) = section(&raw, "sensor=")
                    && near(number(fields, "light="), value, 0.055)
                {
                    return Ok(());
                }
                Err(failed("QEMU did not apply the requested light level"))
            }
            Sensor::Thermal | Sensor::Barometer | Sensor::Proximity => {
                let verb = match sensor {
                    Sensor::Thermal if (-20.0..=100.0).contains(&value) => "THERMAL",
                    Sensor::Barometer if (0.0..=1200.).contains(&value) => "BAROMETER",
                    Sensor::Proximity if (0.0..=1000.).contains(&value) => "PROXIMITY",
                    _ => return Err(invalid("Invalid sensor value")),
                };
                if !near(
                    self.bridge(verb, Some(&value.to_string()))?.parse().ok(),
                    value,
                    0.055,
                ) {
                    return Err(failed("QEMU did not apply the requested value"));
                }
                Ok(())
            }
            Sensor::Shake if value.is_finite() => {
                let saved = self.acceleration()?;
                let [_, y, z] = saved.accel;
                let mut seq = saved.accel_seq;
                let shake = [24., -24., 24., -24.].into_iter().try_for_each(|x| {
                    seq = self.pulse([x, y, z], seq)?;
                    Ok(())
                });
                // Always try to restore the original axes, even on a rejected
                // pulse. Every frame needs an increasing delivery counter.
                self.pulse(saved.accel, seq)?;
                shake
            }
            _ => Err(invalid("Unsupported QEMU sensor or invalid value")),
        }
    }
}

fn valid_pattern(value: &str) -> bool {
    matches!(
        value,
        "bars" | "smpte" | "squares" | "checkers" | "cross" | "ramp" | "noise" | "moving"
    )
}
