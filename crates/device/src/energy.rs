//! One read-only HDC round trip per observation. Keep only counters and
//! target-owned evidence; never send dumps, coordinates or timer names to the UI.
use crate::{hdc, quality};
use open_deveco_core::{
    CoreError, CoreResult, ProfileTarget, ToolchainSettings, energy::EnergyReading,
};
use std::{sync::atomic::AtomicBool, time::Duration};

pub(super) fn sample(
    tc: &ToolchainSettings,
    target: &ProfileTarget,
    cancel: &AtomicBool,
) -> CoreResult<EnergyReading> {
    let pid = target.pid.filter(|&id| id > 1).ok_or_else(|| {
        CoreError::InvalidInput("Select a running application for energy sampling".into())
    })?;
    let bundle = &target.bundle_name;
    hdc::validate_bundle(bundle)?;
    // The only variable shell operands are a positive integer and a validated
    // package identifier. Probe the owner again after the potentially slow dumps.
    let script = format!(
        r#"echo __ode_start; pidof {bundle}
echo __ode_uid; grep '^Uid:' /proc/{pid}/status 2>/dev/null
echo __ode_battery; hidumper -s 3302 -a -i 2>/dev/null
echo __ode_stats; hidumper -s 3304 -a -batterystats 2>/dev/null
echo __ode_profile; hidumper -s 3304 -a -poweraverage 2>/dev/null
echo __ode_cpu; cat /sys/devices/system/cpu/cpufreq/policy*/scaling_cur_freq 2>/dev/null
echo __ode_gpu; cat /sys/class/devfreq/*gpu*/device/hwmon/hwmon*/power1_average 2>/dev/null
echo __ode_locks; hidumper -s 3301 -a -r 2>/dev/null
echo __ode_work; hidumper -s 1904 -a -a 2>/dev/null
echo __ode_timers; hidumper -s 3702 -a '-timer -a' 2>/dev/null
echo __ode_location; hidumper -s 2802 2>/dev/null
echo __ode_pages; aa dump -a 2>/dev/null
echo __ode_end; pidof {bundle}"#
    );
    let text = hdc::run_cancellable(
        tc,
        &target.device_id,
        &["shell", &script],
        cancel,
        Duration::from_secs(6),
    )?;
    parse(&text, bundle, pid)
}

fn parse(text: &str, bundle: &str, pid: u32) -> CoreResult<EnergyReading> {
    let mut fields = std::collections::HashMap::new();
    for chunk in text.split("__ode_").skip(1) {
        if let Some((name, value)) = chunk.split_once('\n')
            && fields.insert(name.trim(), value.trim()).is_some()
        {
            return Err(CoreError::ProcessFailed("Ambiguous energy probe".into()));
        }
    }
    let get = |key| fields.get(key).copied().unwrap_or("");
    let owns_pid = |key| {
        get(key)
            .split_ascii_whitespace()
            .any(|s| s.parse() == Ok(pid))
    };
    if !owns_pid("start") || !owns_pid("end") {
        return Err(CoreError::ProcessFailed(
            "Energy target process changed".into(),
        ));
    }
    let uid = get("uid")
        .strip_prefix("Uid:")
        .and_then(|s| s.split_whitespace().next()?.parse::<u32>().ok());
    let battery = get("battery");
    let stats = get("stats");
    let profile = get("profile");
    let current = |key| number::<f64>(profile, key).filter(|n| (0.0..=100_000.0).contains(n));
    let owner = stats_owner(stats, bundle, uid);
    let uid = uid.or_else(|| owner.map(|(id, _)| id));
    let owned = owner.map_or("", |(_, section)| section);
    let cpu_time_ms = owned.lines().find_map(|line| {
        let value = line.trim().strip_prefix("Total cpu time: userSpaceTime=")?;
        let (user, system) = value.split_once("ms, systemSpaceTime=")?;
        user.parse::<u64>()
            .ok()?
            .checked_add(system.strip_suffix("ms")?.parse().ok()?)
    });
    let battery_state = number::<u32>(battery, "chargingStatus");
    let discharge_ma = if matches!(battery_state, Some(0 | 2)) {
        number::<i64>(battery, "nowCurrent")
            .filter(|&v| v != -1 && v.unsigned_abs() <= 100_000)
            .map(|v| v.unsigned_abs() as f64)
    } else {
        None
    };
    let short_timer = work_timer(get("work"), bundle)
        .into_iter()
        .chain(uid.and_then(|u| timer_interval(get("timers"), u)))
        .min();
    let reading = EnergyReading {
        voltage_mv: number::<f64>(battery, "voltage")
            .filter(|n| (1_000_000.0..=30_000_000.0).contains(n))
            .map(|v| v / 1000.0),
        discharge_ma,
        cpu_frequency_khz: get("cpu")
            .lines()
            .filter_map(|s| s.trim().parse().ok())
            .filter(|v| (1..=20_000_000).contains(v))
            .max(),
        gpu_mw: get("gpu")
            .trim()
            .parse::<u64>()
            .ok()
            .filter(|&v| v <= 500_000_000)
            .map(|v| v as f64 / 1000.0),
        cpu_time_ms,
        screen_time_ms: duration(stats, "Screen on time"),
        wifi_time_ms: duration(stats, "Wifi on time"),
        gnss_time_ms: duration(owned, "GNSS scan time"),
        cpu_active_ma: current("cpu_active"),
        screen_on_ma: current("screen_on"),
        wifi_on_ma: current("wifi_on"),
        gnss_on_ma: current("gnss_on"),
        alarm_count: field(owned, "Alarm trigger count")
            .and_then(|v| v.strip_suffix("times")?.trim().parse().ok()),
        timer_interval_ms: short_timer,
        location_interval_ms: location_interval(get("location"), bundle, pid),
        background_lock_ms: locks(get("locks"), pid, uid),
        background: quality::foreground(get("pages"))
            .ok()
            .map(|name| name != bundle),
    };
    if reading.voltage_mv.is_none()
        && reading.gpu_mw.is_none()
        && reading.background_lock_ms.is_none()
        && reading.timer_interval_ms.is_none()
        && reading.location_interval_ms.is_none()
        && reading.alarm_count.is_none()
        && reading.gnss_time_ms.is_none()
    {
        return Err(CoreError::ProcessFailed(
            "Energy diagnostics unavailable on this device".into(),
        ));
    }
    Ok(reading)
}

fn field<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    text.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        (key.trim() == name).then_some(value.trim())
    })
}
fn number<T: std::str::FromStr>(raw: &str, key: &str) -> Option<T> {
    field(raw, key)?.parse().ok()
}
fn duration(text: &str, name: &str) -> Option<u64> {
    field(text, name)?.strip_suffix("ms")?.trim().parse().ok()
}

fn stats_owner<'a>(raw: &'a str, bundle: &str, uid: Option<u32>) -> Option<(u32, &'a str)> {
    // The public battery service prefixes each record with "<uid>(Bundle name: <name>):".
    let mut matches = raw
        .match_indices("(Bundle name: ")
        .filter_map(|(start, _)| {
            let id = raw[..start]
                .rsplit_once('\n')
                .map_or(&raw[..start], |(_, s)| s)
                .trim()
                .parse::<u32>()
                .ok()?;
            if uid.is_some_and(|expected| expected != id) {
                return None;
            }
            let (line, tail) = raw[start..].split_once('\n')?;
            if line
                .trim()
                .strip_prefix("(Bundle name: ")?
                .strip_suffix("):")?
                != bundle
            {
                return None;
            }
            Some((
                id,
                tail.split_once("(Bundle name: ").map_or(tail, |(s, _)| s),
            ))
        });
    let owner = matches.next()?;
    // Without /proc access multiple user profiles may share a package name.
    matches.next().is_none().then_some(owner)
}

fn locks(raw: &str, pid: u32, uid: Option<u32>) -> Option<u64> {
    if !raw.contains("RUNNING LOCK DUMP:") {
        return None;
    }
    if raw.contains("Lock List is Empty.") {
        return Some(0);
    }
    let mut longest = 0;
    for line in raw
        .split_once("Dump Lock List:")?
        .1
        .lines()
        .take_while(|s| !s.contains("Dump Proxy List:"))
    {
        // Running lock names are app-controlled. Read type/time from the
        // prefix and owner/state from the suffix, never from the name.
        let Some((header, rest)) = line.split_once(" name=") else {
            continue;
        };
        let value = |prefix: &str| {
            header
                .split_ascii_whitespace()
                .find_map(|word| word.strip_prefix(prefix))
        };
        let tail = |prefix: &str| {
            rest.split_ascii_whitespace()
                .rev()
                .find_map(|word| word.strip_prefix(prefix))
        };
        if !value("type=").is_some_and(|v| v == "BACKGROUND" || v.starts_with("BACKGROUND_"))
            || tail("state=") != Some("1")
        {
            continue;
        }
        if tail("pid=")?.parse::<u32>().ok()? == pid
            && uid.is_none_or(|id| tail("uid=").and_then(|s| s.parse::<u32>().ok()) == Some(id))
        {
            longest = longest.max(value("time=")?.parse::<u64>().ok()?);
        }
    }
    Some(longest)
}

fn work_timer(raw: &str, bundle: &str) -> Option<u64> {
    raw.split("\"workInfo\":")
        .skip(1)
        .filter_map(|record| {
            let parsed = serde_json::Deserializer::from_str(record)
                .into_iter::<serde_json::Value>()
                .next()?
                .ok()?;
            let conditions = &parsed["conditions"];
            if parsed["bundleName"] != bundle
                || !(conditions["repeat"] == true
                    || conditions["cycle"].as_u64().is_some_and(|n| n > 1))
            {
                return None;
            }
            conditions["timer"].as_u64().filter(|n| *n > 0)
        })
        .min()
}

fn timer_interval(raw: &str, uid: u32) -> Option<u64> {
    raw.split("dump timer number")
        .skip(1)
        .filter_map(|record| {
            let get = |name: &str| {
                record.lines().find_map(|line| {
                    let (key, value) = line.split_once('=')?;
                    (key.trim().trim_start_matches("* ") == name).then_some(value.trim())
                })
            };
            if get("timer uid")?.parse::<u32>().ok()? != uid {
                return None;
            }
            get("timer interval")?.parse().ok().filter(|n| *n > 0)
        })
        .min()
}

fn location_interval(raw: &str, bundle: &str, pid: u32) -> Option<u64> {
    raw.lines()
        .filter_map(|line| {
            let mut owner = false;
            let mut interval = None;
            for field in line.split(',') {
                let Some((key, value)) = field.split_once([':', '=']) else {
                    continue;
                };
                let value = value.trim();
                match key.trim() {
                    "pid" if value.parse() == Ok(pid) => owner = true,
                    "bundleName" if value == bundle => owner = true,
                    "pid" | "bundleName" => return None,
                    "timeInterval" => interval = value.parse::<u64>().ok()?.checked_mul(1000),
                    "timeIntervalMs" => interval = value.parse::<u64>().ok(),
                    "fixNumber" if value == "1" => return None,
                    _ => {}
                }
            }
            interval.filter(|v| owner && *v > 0)
        })
        .min()
}

#[cfg(test)]
mod tests {
    use super::*;
    const DATA: &str = r#"__ode_start
7
__ode_uid
Uid: 555 555 555 555
__ode_battery
chargingStatus: 0
voltage: 4000000
nowCurrent: -500
__ode_stats
Screen on time: 8ms
Wifi on time: 10ms
555(Bundle name: org.demo):
GNSS scan time: 5ms
Alarm trigger count: 4times
Total cpu time: userSpaceTime=15ms, systemSpaceTime=5ms
666(Bundle name: org.other):
Alarm trigger count: 45times
__ode_profile
screen_on : 90
cpu_active : 9.3
gnss_on : 80
wifi_on : 83
__ode_cpu
1000
2000
__ode_gpu
54000
__ode_locks
RUNNING LOCK DUMP:
Dump Lock List:
 index=0 time=8100 type=BACKGROUND name=Demo time=99999 uid=555 pid=7 state=1
 index=1 time=9999 type=BACKGROUND_TASK name=Demo uid=666 pid=8 state=1
 index=2 time=9999 type=BACKGROUND_TASK name=Demo uid=555 pid=7 state=0
__ode_work
"workInfo":
{"bundleName":"org.demo","conditions":{"timer":500,"repeat":true}}
"workInfo":
{"bundleName":"org.other","conditions":{"timer":1,"repeat":true}}
__ode_timers
- dump timer number = 1
 * timer interval      = 750
 * timer uid           = 555
- dump timer number = 2
 * timer interval      = 10
 * timer uid           = 666
__ode_location
pid: 7, bundleName: org.demo, timeInterval : 3, fixNumber : 0
pid: 8, bundleName: org.demo, timeInterval : 1, fixNumber : 0
pid: 7, bundleName: org.demo, timeInterval : 1, fixNumber : 1
__ode_pages
AbilityRecord ID #1
app name [org.another]
state #FOREGROUND
__ode_end
7"#;

    #[test]
    fn target_scoped_dumps_preserve_units_and_skip_other_apps() {
        let r = parse(DATA, "org.demo", 7).unwrap();
        assert_eq!(r.voltage_mv, Some(4000.));
        assert_eq!(r.discharge_ma, Some(500.));
        assert_eq!(r.cpu_frequency_khz, Some(2000));
        assert_eq!(r.cpu_time_ms, Some(20));
        assert_eq!(r.cpu_active_ma, Some(9.3));
        assert_eq!(r.screen_time_ms, Some(8));
        assert_eq!(r.wifi_time_ms, Some(10));
        assert_eq!(r.gpu_mw, Some(54.));
        assert_eq!(r.gnss_time_ms, Some(5));
        assert_eq!(r.alarm_count, Some(4));
        assert_eq!(r.background_lock_ms, Some(8100));
        assert_eq!(r.background, Some(true));
        assert_eq!(r.timer_interval_ms, Some(500));
        assert_eq!(r.location_interval_ms, Some(3000));
        assert_eq!(timer_interval(DATA, 555), Some(750));
        assert!(stats_owner(DATA, "org.demo", Some(999)).is_none());
        assert!(stats_owner(&DATA.replace("org.other", "org.demo"), "org.demo", None).is_none());
    }

    #[test]
    fn missing_permissions_and_charging_are_never_zero_discharge() {
        let minimal = "__ode_start\n7\n__ode_battery\nchargingStatus: 1\nvoltage: 4000000\nnowCurrent: 300\n__ode_end\n7";
        let r = parse(minimal, "org.demo", 7).unwrap();
        assert_eq!(r.discharge_ma, None);
        assert_eq!(r.background_lock_ms, None);
        assert_eq!(r.background, None);
        assert!(
            parse(
                "__ode_start\n7\npermission denied\n__ode_end\n7",
                "org.demo",
                7
            )
            .is_err()
        );
        assert!(
            parse(
                &minimal.replace("__ode_end\n7", "__ode_end\n8"),
                "org.demo",
                7
            )
            .is_err()
        );
        assert!(parse(&format!("{minimal}\n__ode_start\n7"), "org.demo", 7).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn one_bounded_read_only_probe_on_the_selected_device() {
        use std::{fs, os::unix::fs::PermissionsExt};
        let root = tempfile::tempdir().unwrap();
        let tool = root.path().join("mock hdc");
        let args = root.path().join("mock hdc.args");
        fs::write(
            &tool,
            format!("#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$0.args\"\ncat <<'DATA'\n{DATA}\nDATA\n"),
        )
        .unwrap();
        fs::set_permissions(&tool, fs::Permissions::from_mode(0o755)).unwrap();
        let tc = ToolchainSettings {
            hdc_path: Some(tool.display().to_string()),
            ..Default::default()
        };
        let mut target = ProfileTarget {
            device_id: "test".into(),
            bundle_name: "org.demo".into(),
            pid: Some(7),
            kind: open_deveco_core::ProfileSampleKind::Energy,
        };
        assert!(sample(&tc, &target, &true.into()).is_err());
        target.bundle_name.push_str(";exit");
        assert!(sample(&tc, &target, &false.into()).is_err());
        assert!(!args.exists());
        target.bundle_name = "org.demo".into();
        let r = sample(&tc, &target, &false.into()).unwrap();
        assert_eq!(r.cpu_time_ms, Some(20));
        let script = fs::read_to_string(args).unwrap();
        assert!(script.starts_with("-t\ntest\nshell\n"));
        for probe in [
            "3301",
            "3302",
            "3304",
            "1904",
            "2802",
            "3702",
            "scaling_cur_freq",
            "pidof org.demo",
        ] {
            assert!(script.contains(probe), "{probe}");
        }
    }
}
