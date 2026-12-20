//! Energy estimates from device-calibrated currents and consecutive service counters.
//! The phone's battery discharge and independently estimated lanes are not additive.
use open_deveco_core::{
    CoreError, CoreResult, DeviceService, ProfilePoint, ProfileReport, ProfileSampleKind,
    ProfileTarget,
    energy::{EnergyAlert, EnergyReading, EnergySample},
};
use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const SAMPLE_PERIOD: Duration = Duration::from_secs(1);
const LIMIT: usize = 3600;
// Local diagnostic policy, not OS enforcement limits.
const LOCK_MS: u64 = 5_000;
const TIMER_MS: u64 = 1_000;
const LOCATION_MS: u64 = 10_000;

pub(super) fn estimate(
    now: EnergyReading,
    previous: Option<(EnergyReading, f64)>,
    time_ms: f64,
) -> EnergySample {
    let voltage = now
        .voltage_mv
        .filter(|v| v.is_finite() && *v > 0.)
        .map(|v| v / 1000.);
    let mw = |ma: Option<f64>| {
        let value = voltage? * ma?;
        (value.is_finite() && value >= 0.).then_some(value)
    };
    let (before, elapsed) = previous
        .filter(|(_, t)| t.is_finite() && *t > 0.)
        .unwrap_or_default();
    let lane = |current, end: Option<u64>, start: Option<u64>, multicore| {
        let duty = end?.checked_sub(start?)? as f64 / elapsed;
        if !duty.is_finite() {
            return None;
        }
        Some(mw(current)? * if multicore { duty } else { duty.min(1.) })
    };
    let observed_timer = now
        .alarm_count
        .zip(before.alarm_count)
        .and_then(|(end, start)| {
            let ticks = end.checked_sub(start)?;
            // A single alarm is insufficient evidence of repeated wakeups.
            (ticks >= 2 && elapsed > 0.).then(|| (elapsed / ticks as f64).max(1.).ceil() as u64)
        });
    let timer_interval_ms = now
        .timer_interval_ms
        .into_iter()
        .chain(observed_timer)
        .min();
    let mut alerts = vec![];
    if now.background_lock_ms.is_some_and(|ms| ms > LOCK_MS) {
        alerts.push(EnergyAlert::BackgroundLock);
    }
    if timer_interval_ms.is_some_and(|ms| (1..=TIMER_MS).contains(&ms)) {
        alerts.push(EnergyAlert::FrequentTimer);
    }
    if now.background == Some(true)
        && now
            .location_interval_ms
            .is_some_and(|ms| (1..=LOCATION_MS).contains(&ms))
    {
        alerts.push(EnergyAlert::FrequentLocation);
    }
    let total_mw = mw(now.discharge_ma);
    EnergySample {
        time_ms,
        total_mw,
        discharge_mwh: total_mw.filter(|_| time_ms == 0.).map(|_| 0.),
        cpu_mw: lane(now.cpu_active_ma, now.cpu_time_ms, before.cpu_time_ms, true),
        display_mw: lane(
            now.screen_on_ma,
            now.screen_time_ms,
            before.screen_time_ms,
            false,
        ),
        network_mw: lane(now.wifi_on_ma, now.wifi_time_ms, before.wifi_time_ms, false),
        location_mw: lane(now.gnss_on_ma, now.gnss_time_ms, before.gnss_time_ms, false),
        gpu_mw: now.gpu_mw.filter(|n| n.is_finite() && *n >= 0.),
        cpu_frequency_khz: now.cpu_frequency_khz,
        background_lock_ms: now.background_lock_ms,
        timer_interval_ms,
        location_interval_ms: now.location_interval_ms,
        alerts,
    }
}

fn accumulated(before: &EnergySample, now: &EnergySample) -> Option<f64> {
    let elapsed = now.time_ms - before.time_ms;
    (elapsed > 0.).then_some(
        before.discharge_mwh? + (before.total_mw? + now.total_mw?) * elapsed / 7_200_000.,
    )
}

fn total(sample: &EnergySample) -> Option<ProfilePoint> {
    Some(ProfilePoint {
        time_ms: sample.time_ms,
        value: sample.total_mw?,
    })
}

pub(super) struct Recording {
    samples: Arc<Mutex<VecDeque<EnergySample>>>,
    cancel: Arc<AtomicBool>,
    worker: Option<JoinHandle<CoreResult<()>>>,
}

impl Recording {
    pub(super) fn start(device: Arc<dyn DeviceService>, target: ProfileTarget) -> CoreResult<Self> {
        let cancel = Arc::new(AtomicBool::new(false));
        let mut previous = device.sample_energy(&target, &cancel)?;
        let start = Instant::now();
        let samples = Arc::new(Mutex::new(VecDeque::from([estimate(previous, None, 0.)])));
        let sink = samples.clone();
        let stop = cancel.clone();
        let worker = thread::Builder::new()
            .name("profile-energy".into())
            .spawn(move || {
                let mut last = start;
                loop {
                    thread::park_timeout(SAMPLE_PERIOD);
                    if stop.load(Ordering::Acquire) {
                        return Ok(());
                    }
                    let result = device.sample_energy(&target, &stop);
                    if stop.load(Ordering::Acquire) {
                        return Ok(());
                    }
                    let reading = result?;
                    let now = Instant::now();
                    let mut sample = estimate(
                        reading,
                        Some((previous, now.duration_since(last).as_secs_f64() * 1000.)),
                        now.duration_since(start).as_secs_f64() * 1000.,
                    );
                    previous = reading;
                    last = now;
                    let mut data = sink.lock().unwrap();
                    sample.discharge_mwh = data.back().and_then(|prev| accumulated(prev, &sample));
                    if data.len() == LIMIT {
                        data.pop_front();
                    }
                    data.push_back(sample);
                }
            })
            .map_err(|e| CoreError::ProcessFailed(e.to_string()))?;
        Ok(Self {
            cancel,
            samples,
            worker: Some(worker),
        })
    }

    pub(super) fn live(&self) -> Vec<EnergySample> {
        self.samples.lock().unwrap().iter().cloned().collect()
    }
    pub(super) fn timeline(&self) -> Vec<ProfilePoint> {
        self.samples
            .lock()
            .unwrap()
            .iter()
            .filter_map(total)
            .collect()
    }
    fn stop(&mut self) -> CoreResult<()> {
        self.cancel.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            worker.thread().unpark();
            worker
                .join()
                .map_err(|_| CoreError::Internal("Energy sampler failed".into()))??;
        }
        Ok(())
    }
    pub(super) fn finish(mut self) -> CoreResult<ProfileReport> {
        self.stop()?;
        Ok(ProfileReport {
            kind: Some(ProfileSampleKind::Energy),
            timeline: self.timeline(),
            energy: self.samples.lock().unwrap().drain(..).collect(),
            ..Default::default()
        })
    }
}
impl Drop for Recording {
    fn drop(&mut self) {
        if let Err(e) = self.stop() {
            log::warn!("Energy sampler stopped: {e}")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn power_integrates_device_discharge_and_scales_independent_lanes() {
        let first = EnergyReading {
            voltage_mv: Some(4000.),
            discharge_ma: Some(250.),
            cpu_time_ms: Some(10),
            screen_time_ms: Some(50),
            wifi_time_ms: Some(100),
            gnss_time_ms: Some(400),
            ..Default::default()
        };
        let now = EnergyReading {
            discharge_ma: Some(500.),
            cpu_time_ms: Some(1510),
            screen_time_ms: Some(1050),
            wifi_time_ms: Some(350),
            gnss_time_ms: Some(900),
            cpu_active_ma: Some(40.),
            screen_on_ma: Some(60.),
            wifi_on_ma: Some(70.),
            gnss_on_ma: Some(80.),
            gpu_mw: Some(120.),
            ..first
        };
        let previous = estimate(first, None, 0.);
        let s = estimate(now, Some((first, 1000.)), 1000.);
        assert_eq!(s.total_mw, Some(2000.));
        assert_eq!(s.cpu_mw, Some(240.));
        assert_eq!(s.display_mw, Some(240.));
        assert_eq!(s.network_mw, Some(70.));
        assert_eq!(s.location_mw, Some(160.));
        assert_eq!(s.gpu_mw, Some(120.));
        assert_eq!(accumulated(&previous, &s), Some(1500. / 3600.));
        let reset = estimate(
            EnergyReading {
                discharge_ma: None,
                ..first
            },
            Some((now, 1000.)),
            2000.,
        );
        assert_eq!(reset.total_mw, None);
        assert_eq!(reset.display_mw, None);
        assert_eq!(reset.cpu_mw, None);
        assert_eq!(accumulated(&previous, &reset), None);
        assert_eq!(estimate(now, None, 100.).cpu_mw, None);
        assert_eq!(estimate(now, Some((first, 0.)), 100.).location_mw, None);
    }

    #[test]
    fn alerts_need_repeated_wakes_and_background_location_evidence() {
        let baseline = EnergyReading {
            alarm_count: Some(10),
            background_lock_ms: Some(LOCK_MS),
            timer_interval_ms: Some(TIMER_MS + 1),
            location_interval_ms: Some(LOCATION_MS),
            ..Default::default()
        };
        assert!(estimate(baseline, None, 0.).alerts.is_empty());
        let one = EnergyReading {
            alarm_count: Some(11),
            background: Some(false),
            ..baseline
        };
        assert!(
            estimate(one, Some((baseline, 100.)), 100.)
                .alerts
                .is_empty()
        );
        let repeated = EnergyReading {
            alarm_count: Some(14),
            background_lock_ms: Some(LOCK_MS + 1),
            background: Some(true),
            ..baseline
        };
        let alert = estimate(repeated, Some((baseline, 1000.)), 1000.);
        assert_eq!(alert.timer_interval_ms, Some(250));
        assert_eq!(
            alert.alerts,
            [
                EnergyAlert::BackgroundLock,
                EnergyAlert::FrequentTimer,
                EnergyAlert::FrequentLocation
            ]
        );
        let configured = EnergyReading {
            timer_interval_ms: Some(TIMER_MS),
            ..baseline
        };
        assert_eq!(
            estimate(configured, None, 0.).alerts,
            [EnergyAlert::FrequentTimer]
        );
        assert!(
            estimate(baseline, Some((repeated, 100.)), 100.)
                .alerts
                .is_empty()
        );
    }
}
