//! Acquisition orchestration, using service contracts only.
use crate::{archive, heap, timeline};
use open_deveco_core::{
    CoreError, CoreResult, DapService, DeviceService, ProfilePoint, ProfileRecorder, ProfileReport,
    ProfileSampleKind as Kind, ProfileTarget,
};
use std::{
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};

fn invalid(s: &str) -> CoreError {
    CoreError::InvalidInput(s.to_owned())
}

pub(super) struct Sources {
    pub device: Arc<dyn DeviceService>,
    pub dap: Arc<dyn DapService>,
}

pub(super) struct Session {
    pub target: ProfileTarget,
    started: Instant,
    data: Acquisition,
}

enum Acquisition {
    External(Option<Box<ProfileReport>>),
    Recording(Box<dyn ProfileRecorder>),
    Joint(Box<dyn ProfileRecorder>, Box<dyn ProfileRecorder>),
    Metrics(Metrics),
    Energy(crate::energy::Recording),
}

impl Session {
    pub fn begin(mut target: ProfileTarget, sources: Option<&Sources>) -> CoreResult<Self> {
        let data = if let Some(s) = sources {
            if target.device_id.trim().is_empty() {
                return Err(invalid("Choose an online device"));
            }
            if !matches!(target.kind, Kind::Launch | Kind::Trace) && target.pid.is_none() {
                target.pid = s
                    .device
                    .resolve_pid(&target.device_id, &target.bundle_name)?;
                if target.pid.is_none_or(|pid| pid < 2) {
                    return Err(invalid("Start the selected application before recording"));
                }
            }
            match target.kind {
                Kind::Energy => Acquisition::Energy(crate::energy::Recording::start(
                    s.device.clone(),
                    target.clone(),
                )?),
                Kind::Memory | Kind::Network => {
                    Acquisition::Metrics(Metrics::new(s.device.clone(), target.clone())?)
                }
                Kind::TraceCpu => {
                    let mut t = target.clone();
                    t.kind = Kind::Trace;
                    let trace = s.device.record_device_profile(&t)?;
                    t.kind = Kind::NativeDwarf;
                    Acquisition::Joint(trace, s.device.record_device_profile(&t)?)
                }
                Kind::Cpu | Kind::Heap | Kind::Allocation => {
                    Acquisition::Recording(s.dap.record_ark_profile(&target)?)
                }
                _ => Acquisition::Recording(s.device.record_device_profile(&target)?),
            }
        } else {
            // An unbound profiler supports caller-ingested CPU data only.
            if target.kind != Kind::Cpu {
                return Err(invalid("No recording services configured"));
            }
            Acquisition::External(None)
        };
        Ok(Self {
            target,
            started: Instant::now(),
            data,
        })
    }
    pub fn ingest(&mut self, report: ProfileReport) -> CoreResult<()> {
        if let Acquisition::External(slot) = &mut self.data {
            *slot = Some(Box::new(report));
            Ok(())
        } else {
            Err(invalid("Cannot replace a live capture with imported data"))
        }
    }
    pub fn energy(&self) -> Vec<open_deveco_core::energy::EnergySample> {
        match &self.data {
            Acquisition::Energy(recording) => recording.live(),
            _ => Vec::new(),
        }
    }
    pub fn timeline(&self) -> Vec<ProfilePoint> {
        match &self.data {
            Acquisition::Energy(recording) => recording.timeline(),
            Acquisition::Metrics(m) => m.points.lock().unwrap().clone(),
            _ => Vec::new(),
        }
    }
    pub fn finish(self) -> CoreResult<ProfileReport> {
        let kind = self.target.kind;
        let elapsed = self.started.elapsed().as_millis() as u64;
        let mut report = match self.data {
            Acquisition::Energy(recording) => recording.finish()?,
            Acquisition::External(raw) => *raw.ok_or_else(|| invalid("No CPU data supplied"))?,
            Acquisition::Joint(trace, cpu) => {
                let trace = trace.finish_bytes()?;
                let cpu = cpu.finish_bytes()?;
                archive::combine(
                    archive::parse(trace, "ftrace", Some(Kind::Trace), self.target.pid)?,
                    archive::parse(cpu, "json", None, None)?,
                )?
            }
            Acquisition::Recording(session) => {
                let ext = match kind {
                    Kind::Heap => "heapsnapshot",
                    Kind::Allocation => "heapprofile",
                    Kind::NativeAllocation => "htrace",
                    Kind::Cpu => "cpuprofile",
                    Kind::NativeCpu | Kind::NativeDwarf => "json",
                    _ => "ftrace",
                };
                let mut r =
                    archive::parse(session.finish_bytes()?, ext, Some(kind), self.target.pid)?;
                if kind == Kind::NativeAllocation && r.allocations.is_empty() {
                    return Err(invalid("No native hook allocation records"));
                }
                r.kind = Some(kind);
                r
            }
            Acquisition::Metrics(mut m) => {
                m.stop()?;
                let timeline = m.points.lock().unwrap().clone();
                let memory_mb = if kind == Kind::Memory {
                    timeline.last().map_or(0., |p| p.value)
                } else {
                    0.
                };
                ProfileReport {
                    timeline,
                    memory_mb,
                    kind: Some(kind),
                    ..Default::default()
                }
            }
        };
        report.device_id = self.target.device_id;
        if report.duration_ms == 0 || matches!(kind, Kind::NativeCpu | Kind::NativeDwarf) {
            report.duration_ms = elapsed;
        }
        report.summary = format!(
            "{kind:?} · {} · {} ms",
            report.device_id, report.duration_ms
        );
        Ok(report)
    }
}

pub(super) fn heap_report(raw: &str) -> CoreResult<ProfileReport> {
    let heap = heap::parse(raw)?;
    Ok(ProfileReport {
        kind: Some(Kind::Heap),
        memory_mb: heap.shallow_bytes as f64 / 1048576.,
        heap: Some(heap),
        ..Default::default()
    })
}

fn memory(device: &dyn DeviceService, target: &ProfileTarget, raw: &str) -> CoreResult<f64> {
    timeline::pss(raw, || {
        device.read_smaps_rollup(
            &target.device_id,
            target.pid.ok_or_else(|| invalid("Missing PID"))?,
        )
    })
}

struct Metrics {
    points: Arc<Mutex<Vec<ProfilePoint>>>,
    interrupt: mpsc::Sender<()>,
    worker: Option<thread::JoinHandle<CoreResult<()>>>,
}
impl Metrics {
    fn new(device: Arc<dyn DeviceService>, target: ProfileTarget) -> CoreResult<Self> {
        let first = device.sample_device_metric(&target)?;
        let start = Instant::now();
        let mut previous = None;
        let mut initial = vec![];
        if target.kind == Kind::Memory {
            initial.push(ProfilePoint {
                time_ms: 0.,
                value: memory(device.as_ref(), &target, &first)?,
            });
        } else {
            previous = Some((start, timeline::network_bytes(&first)?));
        }
        let points = Arc::new(Mutex::new(initial));
        let data = points.clone();
        let (interrupt, rx) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("profile-metrics".into())
            .spawn(move || {
                loop {
                    let stop = match rx.recv_timeout(Duration::from_secs(1)) {
                        Err(mpsc::RecvTimeoutError::Timeout) => false,
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        Ok(()) => true,
                    };
                    if stop && !data.lock().unwrap().is_empty() {
                        break;
                    }
                    let raw = device.sample_device_metric(&target)?;
                    let now = Instant::now();
                    let value = if let Some((time, prev)) = previous {
                        let total = timeline::network_bytes(&raw)?;
                        previous = Some((now, total));
                        total.saturating_sub(prev) as f64
                            / 1024.
                            / now.duration_since(time).as_secs_f64().max(0.001)
                    } else {
                        memory(device.as_ref(), &target, &raw)?
                    };
                    let mut samples = data.lock().unwrap();
                    samples.push(ProfilePoint {
                        time_ms: now.duration_since(start).as_secs_f64() * 1000.,
                        value,
                    });
                    if samples.len() > 3600 {
                        samples.remove(0);
                    }
                    if stop {
                        break;
                    }
                }
                Ok(())
            })
            .map_err(|e| CoreError::ProcessFailed(e.to_string()))?;
        Ok(Self {
            points,
            interrupt,
            worker: Some(worker),
        })
    }
    fn stop(&mut self) -> CoreResult<()> {
        if let Some(worker) = self.worker.take() {
            let _ = self.interrupt.send(());
            worker
                .join()
                .map_err(|_| CoreError::Internal("Metrics sampler failed".into()))??;
        }
        Ok(())
    }
}
impl Drop for Metrics {
    fn drop(&mut self) {
        if let Err(e) = self.stop() {
            log::warn!("Profiler metric shutdown: {e}")
        }
    }
}
