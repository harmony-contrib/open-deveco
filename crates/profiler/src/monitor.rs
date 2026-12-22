//! All lanes share one observation clock and a single verified process owner.
use crate::timeline;
use open_deveco_core::{
    CoreError, CoreResult, DeviceService, MonitorSample, ProfileReport, ProfileSampleKind,
    ProfileTarget,
};
use std::{
    collections::{HashMap, VecDeque},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

fn invalid(s: &str) -> CoreError {
    CoreError::InvalidInput(s.to_owned())
}

fn observe(
    raw: &str,
    pid: u32,
    time_ms: f64,
    previous: &mut Option<(u64, f64)>,
) -> CoreResult<MonitorSample> {
    let fields = raw
        .split("__")
        .skip(1)
        .filter_map(|v| v.split_once('\n'))
        .map(|(k, v)| (k.trim(), v.trim()))
        .collect::<HashMap<_, _>>();
    let get = |name: &str| fields.get(name).copied().unwrap_or_default();
    if !["start", "end"]
        .iter()
        .all(|key| get(key).split_whitespace().any(|id| id.parse() == Ok(pid)))
    {
        return Err(invalid("Realtime target changed or stopped"));
    }
    let cpu_percent = get("cpu").lines().find_map(|l| {
        let mut words = l.split_whitespace();
        if words.next()?.parse::<u32>().ok()? != pid {
            return None;
        }
        words
            .next()?
            .strip_suffix('%')?
            .parse::<f64>()
            .ok()
            .filter(|p| p.is_finite() && *p >= 0.)
    });
    let mem = get("mem");
    let heap = |name: &str| {
        mem.lines().find_map(|l| {
            let value = l
                .trim_start()
                .strip_prefix(name)?
                .split_whitespace()
                .next()?
                .parse::<u64>()
                .ok()?;
            Some(value as f64 / 1024.)
        })
    };
    let fps = get("fps").split_whitespace().find_map(|word| {
        word.strip_prefix("fps=")?
            .parse::<u32>()
            .ok()
            .map(f64::from)
    });
    let counter = timeline::network_bytes(get("net")).ok();
    let network_kib_s = counter.zip(*previous).and_then(|(end, (start, then))| {
        let delta = end.checked_sub(start)?;
        (time_ms > then).then(|| delta as f64 * 1000. / 1024. / (time_ms - then))
    });
    *previous = counter.map(|n| (n, time_ms));
    let power = |field: &str| {
        get("power")
            .lines()
            .find_map(|s| s.trim().strip_prefix(field)?.trim().parse::<i64>().ok())
    };
    let device_mw = match (
        power("chargingStatus:"),
        power("voltage:"),
        power("nowCurrent:"),
    ) {
        (Some(0 | 2), Some(v @ 1_000_000..=30_000_000), Some(ma))
            if ma != -1 && ma.unsigned_abs() <= 100_000 =>
        {
            Some(v as f64 / 1_000_000. * ma.unsigned_abs() as f64)
        }
        _ => None,
    };
    let pss_mib = timeline::pss(mem, || Err(invalid("No process PSS"))).ok();
    if cpu_percent.is_none() && pss_mib.is_none() && fps.is_none() && counter.is_none() {
        return Err(invalid("No process counters available"));
    }
    Ok(MonitorSample {
        time_ms,
        cpu_percent,
        pss_mib,
        ark_mib: heap("ark ts heap"),
        native_mib: heap("native heap"),
        fps,
        network_kib_s,
        device_mw,
    })
}

pub(super) struct Monitor {
    pub(super) id: String,
    data: Arc<Mutex<VecDeque<MonitorSample>>>,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<CoreResult<()>>>,
}

impl Monitor {
    pub(super) fn start(
        device: Arc<dyn DeviceService>,
        mut target: ProfileTarget,
    ) -> CoreResult<Self> {
        if target.pid.is_none() {
            target.pid = device.resolve_pid(&target.device_id, &target.bundle_name)?;
        }
        let pid = target
            .pid
            .filter(|p| *p > 1)
            .ok_or_else(|| invalid("Choose a running process"))?;
        let mut previous = None;
        let first = observe(
            &device.sample_device_metric(&target)?,
            pid,
            0.,
            &mut previous,
        )?;
        let start = Instant::now();
        let data = Arc::new(Mutex::new(VecDeque::from([first])));
        let sink = data.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let cancel = stop.clone();
        let id = target.device_id.clone();
        let worker = thread::Builder::new()
            .name("realtime-monitor".into())
            .spawn(move || {
                let mut next = start + Duration::from_secs(1);
                loop {
                    thread::park_timeout(next.saturating_duration_since(Instant::now()));
                    if cancel.load(Ordering::Acquire) {
                        return Ok(());
                    }
                    next = Instant::now() + Duration::from_secs(1);
                    let raw = device.sample_device_metric(&target)?;
                    let sample = observe(
                        &raw,
                        pid,
                        start.elapsed().as_secs_f64() * 1000.,
                        &mut previous,
                    )?;
                    let mut samples = sink.lock().unwrap();
                    samples.push_back(sample);
                    if samples.len() > 3600 {
                        samples.pop_front();
                    }
                }
            })
            .map_err(|e| CoreError::ProcessFailed(e.to_string()))?;
        Ok(Self {
            id,
            data,
            stop,
            worker: Some(worker),
        })
    }
    pub(super) fn live(&self) -> Vec<MonitorSample> {
        self.data.lock().unwrap().iter().copied().collect()
    }
    fn stop(&mut self) -> CoreResult<()> {
        self.stop.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            worker.thread().unpark();
            worker
                .join()
                .map_err(|_| invalid("Realtime monitor failed"))??;
        }
        Ok(())
    }
    pub(super) fn finish(mut self) -> CoreResult<ProfileReport> {
        self.stop()?;
        let monitor = self.live();
        Ok(ProfileReport {
            kind: Some(ProfileSampleKind::Realtime),
            device_id: self.id.clone(),
            duration_ms: monitor.last().map_or(0, |s| s.time_ms.ceil() as u64),
            monitor,
            ..Default::default()
        })
    }
}
impl Drop for Monitor {
    fn drop(&mut self) {
        if let Err(e) = self.stop() {
            log::warn!("Stopping Realtime Monitor: {e}")
        }
    }
}

#[test]
fn process_specific_lanes_drop_missing_and_reset_counters() {
    let raw = "__start\n8\n__cpu\nTotal: 92%\n7 30%\n8 12.34%\n__mem\nark ts heap 2048\nnative heap 1024\nTotal 4096\n__net\nReceived Bytes:2048\nSent Bytes:512\n__power\nchargingStatus: 2\nvoltage: 4000000\nnowCurrent: -100\n__fps\norder:0 fps=60\n__end\n8";
    let mut previous = None;
    let a = observe(raw, 8, 0., &mut previous).unwrap();
    assert_eq!(
        (a.cpu_percent, a.pss_mib, a.ark_mib, a.native_mib),
        (Some(12.34), Some(4.), Some(2.), Some(1.))
    );
    assert_eq!(
        (a.fps, a.device_mw, a.network_kib_s),
        (Some(60.), Some(400.), None)
    );
    let b = observe(
        &raw.replace("Bytes:512", "Bytes:2560"),
        8,
        1000.,
        &mut previous,
    )
    .unwrap();
    assert_eq!(b.network_kib_s, Some(2.));
    assert!(
        observe(raw, 8, 2000., &mut previous)
            .unwrap()
            .network_kib_s
            .is_none()
    );
    assert!(observe(raw, 9, 3000., &mut previous).is_err());
}
