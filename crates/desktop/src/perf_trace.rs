//! Raw frame-trajectory capture for the 120 FPS acceptance harness.
//!
//! This module is compiled only with `--features perf-trace`. When
//! `OPEN_DEVECO_FRAME_TRACE` names a file, a background thread drains GPUI's
//! foreground journal and appends JSONL records with raw monotonic
//! timestamps. GPUI itself continues to own presentation; the trace records
//! the platform presentation completion, platform frame signal, display
//! refresh interval and input dispatch boundaries, plus idle and skipped
//! frame-callback boundaries.

use crate::perf_report::{DrawPhasesNs, TRACE_SCHEMA, TraceEvent};
use nsh_platform_gpui::gpui::{
    self,
    profiler::journal::{
        ForegroundEvent, ForegroundJournalCollector, ForegroundJournalEntry, FrameSkipReason,
        IntervalBoundary,
    },
};
use std::{
    fs::File,
    io::{BufWriter, Write},
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const ENV_VAR: &str = "OPEN_DEVECO_FRAME_TRACE";
const POLL_INTERVAL: Duration = Duration::from_millis(10);

struct Capture {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

static CAPTURE: Mutex<Option<Capture>> = Mutex::new(None);
static INSTALLED: AtomicBool = AtomicBool::new(false);

/// Starts capture for the desktop app on first contact with the UI surface.
pub(crate) fn install_from_app(window: &mut gpui::Window, cx: &mut gpui::App) {
    let Some(path) = std::env::var_os(ENV_VAR).filter(|value| !value.is_empty()) else {
        return;
    };
    if INSTALLED.swap(true, Ordering::AcqRel) {
        return;
    }
    let path = PathBuf::from(path);
    let file = match File::create(&path) {
        Ok(file) => file,
        Err(error) => {
            fail(&format!(
                "Cannot create frame trace {}: {error}",
                path.display()
            ));
            return;
        }
    };
    let bounds = window.bounds();
    let display = window.display(cx);
    let epoch_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(u64::MAX as u128) as u64)
        .unwrap_or(0);
    let meta = TraceEvent::Meta {
        schema: TRACE_SCHEMA,
        epoch_ms,
        pid: std::process::id(),
        app_version: env!("CARGO_PKG_VERSION").to_owned(),
        os: std::env::consts::OS.to_owned(),
        arch: std::env::consts::ARCH.to_owned(),
        window_width_px: f64::from(bounds.size.width.as_f32()),
        window_height_px: f64::from(bounds.size.height.as_f32()),
        scale_factor: f64::from(window.scale_factor()),
        window_active: window.is_window_active(),
        display_refresh_ns: display
            .as_ref()
            .and_then(|display| display.refresh_interval())
            .map(duration_ns),
        display_width_px: display
            .as_ref()
            .map(|display| f64::from(display.bounds().size.width.as_f32())),
        display_height_px: display
            .as_ref()
            .map(|display| f64::from(display.bounds().size.height.as_f32())),
        power_mode: format!("{:?}", cx.power_mode()),
        thermal_state: format!("{:?}", cx.thermal_state()),
    };
    let origin = Instant::now();
    let collector = cx.foreground_journal().collector();
    let stop = Arc::new(AtomicBool::new(false));
    let thread_stop = Arc::clone(&stop);
    let thread_origin = origin;
    let thread = match thread::Builder::new()
        .name("open-deveco-frame-trace".into())
        .spawn(move || writer_loop(file, meta, thread_origin, collector, thread_stop))
    {
        Ok(thread) => thread,
        Err(error) => {
            fail(&format!("Cannot start frame trace writer: {error}"));
            return;
        }
    };
    *lock() = Some(Capture {
        stop,
        thread: Some(thread),
    });
    log::info!("Frame trace capture started at {}", path.display());
}

/// Flushes and stops the capture on normal window exit.
pub(crate) fn finish() {
    let capture = lock().take();
    if let Some(mut capture) = capture {
        capture.stop.store(true, Ordering::Release);
        if let Some(thread) = capture.thread.take()
            && thread.join().is_err()
        {
            fail("Frame trace writer thread panicked");
        }
    }
}

fn lock() -> std::sync::MutexGuard<'static, Option<Capture>> {
    CAPTURE.lock().unwrap_or_else(|error| error.into_inner())
}

fn fail(message: &str) {
    log::error!("{message}");
    eprintln!("[perf-trace] {message}");
}

fn writer_loop(
    file: File,
    meta: TraceEvent,
    origin: Instant,
    mut collector: ForegroundJournalCollector,
    stop: Arc<AtomicBool>,
) {
    let mut writer = BufWriter::with_capacity(64 * 1024, file);
    if let Err(error) = write_event(&mut writer, &meta) {
        fail(&format!("Frame trace write failed: {error}"));
        return;
    }
    loop {
        let drained = collector.collect_unseen();
        if let Err(error) = write_entries(&mut writer, drained.entries, origin) {
            fail(&format!("Frame trace write failed: {error}"));
            return;
        }
        if let Err(error) = writer.flush() {
            fail(&format!("Frame trace flush failed: {error}"));
            return;
        }
        if stop.load(Ordering::Acquire) {
            let rest = collector.collect_unseen();
            if let Err(error) = write_entries(&mut writer, rest.entries, origin) {
                fail(&format!("Frame trace write failed: {error}"));
                return;
            }
            if let Err(error) = writer.flush() {
                fail(&format!("Frame trace flush failed: {error}"));
            }
            return;
        }
        thread::sleep(POLL_INTERVAL);
    }
}

fn write_entries(
    writer: &mut BufWriter<File>,
    entries: impl IntoIterator<Item = ForegroundJournalEntry>,
    origin: Instant,
) -> std::io::Result<()> {
    for entry in entries {
        if let Some(event) = event_from_entry(entry, origin) {
            write_event(writer, &event)?;
        }
    }
    Ok(())
}

fn write_event(writer: &mut BufWriter<File>, event: &TraceEvent) -> std::io::Result<()> {
    serde_json::to_writer(&mut *writer, event)
        .map_err(|error| std::io::Error::other(error.to_string()))?;
    writer.write_all(b"\n")
}

fn event_from_entry(entry: ForegroundJournalEntry, origin: Instant) -> Option<TraceEvent> {
    match entry {
        ForegroundJournalEntry::Boundary(IntervalBoundary::Presented(presented)) => {
            let frame = presented.frame;
            let presentation = presented.presentation;
            Some(TraceEvent::Frame {
                window: frame.window_id.as_u64(),
                refresh_ns: frame.refresh_interval.map(duration_ns),
                dirty_ns: frame.dirty_at.map(|at| relative_ns(at, origin)),
                signal_ns: frame.signal_at.map(|at| relative_ns(at, origin)),
                draw_start_ns: relative_ns(frame.draw_start, origin),
                draw_end_ns: relative_ns(frame.draw_end, origin),
                present_start_ns: relative_ns(presentation.present_start, origin),
                present_end_ns: relative_ns(presentation.present_end, origin),
                animation_interval_ns: presentation.animation_interval.map(duration_ns),
                phases: DrawPhasesNs {
                    request_layout_ns: duration_ns(frame.phases.request_layout),
                    prepaint_ns: duration_ns(frame.phases.prepaint),
                    paint_ns: duration_ns(frame.phases.paint),
                },
            })
        }
        ForegroundJournalEntry::Event(ForegroundEvent::Present(presentation)) => {
            Some(TraceEvent::Present {
                window: presentation.window_id.as_u64(),
                present_start_ns: relative_ns(presentation.present_start, origin),
                present_end_ns: relative_ns(presentation.present_end, origin),
                animation_interval_ns: presentation.animation_interval.map(duration_ns),
            })
        }
        ForegroundJournalEntry::Event(ForegroundEvent::Input(input)) => Some(TraceEvent::Input {
            input: input.kind.to_owned(),
            start_ns: relative_ns(input.start, origin),
            end_ns: relative_ns(input.end, origin),
            caused_invalidation: input.caused_invalidation,
        }),
        ForegroundJournalEntry::Boundary(IntervalBoundary::FrameSkipped(skipped)) => {
            Some(TraceEvent::Skip {
                window: skipped.window_id.as_u64(),
                at_ns: relative_ns(skipped.at, origin),
                reason: skip_reason(skipped.reason).to_owned(),
            })
        }
        ForegroundJournalEntry::Boundary(IntervalBoundary::Idle { ended_at }) => {
            Some(TraceEvent::Idle {
                at_ns: relative_ns(ended_at, origin),
            })
        }
        ForegroundJournalEntry::Boundary(IntervalBoundary::PowerTransition { ended_at }) => {
            Some(TraceEvent::Power {
                at_ns: relative_ns(ended_at, origin),
            })
        }
        ForegroundJournalEntry::PlatformSignal(signal) => Some(TraceEvent::Signal {
            window: signal.window_id.as_u64(),
            signal_ns: signal.signal_at.map(|at| relative_ns(at, origin)),
            handled_ns: relative_ns(signal.handled_at, origin),
            source: format!("{:?}", signal.source),
        }),
        ForegroundJournalEntry::ReentrantFrameSkipped { window_id, at } => Some(TraceEvent::Skip {
            window: window_id.as_u64(),
            at_ns: relative_ns(at, origin),
            reason: "reentrant_request".to_owned(),
        }),
        ForegroundJournalEntry::Discontinuity { lost } => Some(TraceEvent::Discontinuity { lost }),
        // Draw events are contained in the Presented boundary; task polls,
        // actions and view phases are not needed for presentation metrics.
        ForegroundJournalEntry::Event(_) | ForegroundJournalEntry::FrameState(_) => None,
    }
}

fn skip_reason(reason: FrameSkipReason) -> &'static str {
    match reason {
        FrameSkipReason::NoRenderNeeded => "no_render_needed",
        FrameSkipReason::InactiveFrameRateLimit => "inactive_frame_rate_limit",
        FrameSkipReason::ThermalFrameRateLimit => "thermal_frame_rate_limit",
        FrameSkipReason::LowPowerFrameRateLimit => "low_power_frame_rate_limit",
        FrameSkipReason::AnimationFrameRateLimit => "animation_frame_rate_limit",
    }
}

fn relative_ns(at: Instant, origin: Instant) -> u64 {
    checked_ns(at.saturating_duration_since(origin))
}

fn duration_ns(duration: Duration) -> u64 {
    checked_ns(duration)
}

fn checked_ns(duration: Duration) -> u64 {
    duration.as_nanos().min(u64::MAX as u128) as u64
}
