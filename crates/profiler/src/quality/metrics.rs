use super::{report::Run, ux::attr};
use open_deveco_core::{
    AppAnalyzerCategory::{Performance, Stability},
    CoreError, CoreResult, DeviceService, ProfileSampleKind, ProfileTarget,
    QualityRule::*,
    energy::{EnergyAlert, EnergyReading},
};
use std::{collections::HashSet, sync::atomic::AtomicBool, time::Instant};

pub(super) fn memory(device: &dyn DeviceService, target: &ProfileTarget) -> Option<f64> {
    let pid = target.pid?;
    let raw = device.sample_device_metric(target).ok()?;
    crate::timeline::pss(&raw, || device.read_smaps_rollup(&target.device_id, pid)).ok()
}

fn locks(raw: &str, pid: u32) -> Option<f64> {
    if !raw.contains("RUNNING LOCK DUMP:") || !raw.contains("Dump Lock List:") {
        return None;
    }
    let mut max = 0f64;
    for line in raw
        .lines()
        .filter(|l| l.contains("type=BACKGROUND_") && l.contains("state=1"))
    {
        let get = |k: &str| line.split_whitespace().find_map(|s| s.strip_prefix(k));
        if get("pid=")?.parse::<u32>().ok()? == pid {
            max = max.max(get("time=")?.parse::<u64>().ok()? as f64)
        }
    }
    Some(max)
}

#[derive(Default)]
struct Timing {
    cold: Option<f64>,
    jank: Option<f64>,
    main: Option<f64>,
}
fn timing(raw: &str, pid: u32, budget: f64, automatic: bool) -> Option<Timing> {
    let mut start = None;
    let mut first = None;
    let mut main = None;
    let mut frames = vec![];
    let mut other = vec![];
    crate::timeline::trace_spans(
        raw,
        ProfileSampleKind::Trace,
        Some(pid),
        |tid, name, begin, end| {
            if tid.parse::<u32>().ok() != Some(pid) {
                return;
            }
            let name = name.to_ascii_lowercase();
            if [
                "appspawn",
                "launchability",
                "startability",
                "oncreate",
                "coldstart",
                "applicationmain",
            ]
            .iter()
            .any(|s| name.contains(s))
            {
                start = Some(begin.min(start.unwrap_or(begin)));
            }
            let duration = end - begin;
            main = Some(duration.max(main.unwrap_or(0.)));
            if name.contains("firstdrawframe:1") || name.contains("firstframe") {
                first = Some(end.min(first.unwrap_or(end)));
            }
            if name.contains("onvsync") || name.contains("doframe") {
                frames.push((begin, end));
            } else if name.contains("renderframe")
                || name.contains("drawframe")
                || name.contains("processframe")
            {
                other.push((begin, end));
            }
        },
    )
    .ok()?;
    if frames.is_empty() {
        frames = other
    }
    frames.sort_by(|a, b| a.0.total_cmp(&b.0));
    let cold = if automatic {
        let end = first.or_else(|| frames.first().map(|f| f.1));
        if let Some(end) = end {
            frames.retain(|f| f.0 >= end)
        }
        start.zip(end).filter(|(a, b)| b >= a).map(|(a, b)| b - a)
    } else {
        None
    };
    let jank = (!frames.is_empty()).then(|| {
        frames.iter().filter(|(a, b)| b - a > budget).count() as f64 * 100. / frames.len() as f64
    });
    Some(Timing { cold, jank, main })
}

pub(super) fn energy_reading(
    device: &dyn DeviceService,
    target: &ProfileTarget,
    cancel: &AtomicBool,
) -> CoreResult<EnergyReading> {
    let mut request = target.clone();
    request.kind = ProfileSampleKind::Energy;
    device.sample_energy(&request, cancel)
}

pub(super) fn performance(
    run: &mut Run<'_>,
    raw: Option<String>,
    target: &ProfileTarget,
    device: &dyn DeviceService,
    first: Option<(EnergyReading, Instant)>,
    cancel: &AtomicBool,
) {
    let stats = target
        .pid
        .and_then(|p| {
            timing(
                raw.as_deref()?,
                p,
                run.report.frame_budget_ms,
                run.report.mode == open_deveco_core::QualityMode::Automatic,
            )
        })
        .unwrap_or_default();
    let image = run
        .report
        .pages
        .iter()
        .flat_map(|s| &s.nodes)
        .filter_map(|node| {
            let bytes = attr(node, &["decodedBytes", "imageMemorySize"])
                .and_then(|n| n.parse::<u64>().ok())?;
            Some(bytes as f64 / 1048576.)
        })
        .reduce(f64::max);
    let last = target
        .pid
        .and_then(|pid| match energy_reading(device, target, cancel) {
            Ok(sample) => Some(sample),
            // Older device adapters provide only the lock list.
            Err(CoreError::NotImplemented(_)) => Some(EnergyReading {
                background_lock_ms: locks(&device.background_locks(&target.device_id).ok()?, pid)
                    .map(|n| n as u64),
                ..Default::default()
            }),
            Err(_) => None,
        });
    let elapsed = first.map_or(0., |(_, start)| start.elapsed().as_secs_f64() * 1000.);
    let start = first.map(|(v, _)| v);
    let mut background = None;
    let mut timer = None;
    let mut location = None;
    // Keep evidence from the baseline if a task exits during the exercise.
    for (reading, previous) in [(start, None), (last, start.map(|s| (s, elapsed)))] {
        let Some(reading) = reading else { continue };
        let sample = crate::energy::estimate(reading, previous, elapsed);
        background = background.max(sample.background_lock_ms);
        if sample.timer_interval_ms.is_some() {
            timer = timer.max(Some(sample.alerts.contains(&EnergyAlert::FrequentTimer)));
        }
        if sample.location_interval_ms.is_some() && reading.background.is_some() {
            location = location.max(Some(sample.alerts.contains(&EnergyAlert::FrequentLocation)));
        }
    }
    let flagged = |found| if found { 1. } else { 0. };
    for (rule, value) in [
        (ColdStartMs, stats.cold),
        (JankPercent, stats.jank),
        (MainThreadMs, stats.main),
        (DecodedImageMiB, image),
        (BackgroundLockMs, background.map(|ms| ms as f64)),
        (FrequentTimer, timer.map(flagged)),
        (FrequentLocation, location.map(flagged)),
    ] {
        run.check(Performance, rule, value, None);
    }
}

pub(super) fn stability(
    run: &mut Run<'_>,
    before: Option<Vec<String>>,
    after: Option<Vec<String>>,
    growth: Option<f64>,
) -> bool {
    let new = before.zip(after).map(|(before, after)| {
        let previous = before.into_iter().collect::<HashSet<_>>();
        after
            .into_iter()
            .filter(|n| !previous.contains(n))
            .collect::<HashSet<_>>()
    });
    let mut failed = false;
    for (rule, kind) in [
        (JsCrash, "jscrash"),
        (NativeCrash, "cppcrash"),
        (Freeze, "appfreeze"),
    ] {
        let prefix = format!("{kind}-{}", run.report.bundle);
        let count = new.as_ref().map(|set| {
            set.iter()
                .filter(|name| {
                    name.strip_prefix(&prefix).is_some_and(|suffix| {
                        suffix.starts_with(':')
                            || suffix
                                .strip_prefix('-')
                                .is_some_and(|v| v.starts_with(|c: char| c.is_ascii_digit()))
                    })
                })
                .count() as f64
        });
        failed |= count.is_some_and(|n| n > 0.);
        run.check(Stability, rule, count, None);
    }
    run.check(Stability, MemoryGrowthMiB, growth.map(|v| v.max(0.)), None);
    failed
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_target_main_spans_and_measured_locks() {
        let raw = "app-7 (-------) [0] 1.000: tracing_mark_write: B|7|H:AppSpawn\napp-7 [0] 1.005: tracing_mark_write: E|7\napp-7 [0] 1.100: tracing_mark_write: B|7|H:UIVsyncTask[firstDrawFrame:1]\napp-7 [0] 1.102: tracing_mark_write: E|7\napp-7 [0] 1.125: tracing_mark_write: B|7|H:OnVsyncEvent\napp-7 [0] 1.151: tracing_mark_write: E|7\napp-8 [0] 1.200: tracing_mark_write: B|7|H:OnVsyncEvent\napp-8 [0] 2.200: tracing_mark_write: E|7";
        let t = timing(raw, 7, 16., true).unwrap();
        assert!((t.cold.unwrap() - 102.).abs() < 0.01);
        assert_eq!(t.jank, Some(100.));
        assert!((t.main.unwrap() - 26.).abs() < 0.01);
        assert!(timing(raw, 7, 16., false).unwrap().cold.is_none());
        assert_eq!(
            locks(
                "RUNNING LOCK DUMP:\nDump Lock List:\n time=7000 type=BACKGROUND_TASK pid=7 state=1",
                7
            ),
            Some(7000.)
        );
        assert_eq!(locks("Permission denied", 7), None);
    }
}
