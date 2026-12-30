//! Parsing and reporting for `OPEN_DEVECO_FRAME_TRACE` captures.
//!
//! The desktop host writes raw GPUI foreground-journal events (presented
//! frames, input dispatches, skipped frame callbacks and idle boundaries)
//! as JSON lines when built with `--features perf-trace`. This module turns
//! those raw timestamps into the acceptance metrics without assuming a
//! fixed display rate: every frame carries the platform's reported refresh
//! period, and missed refreshes are computed against that exact period.

use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
};

pub const TRACE_SCHEMA: u32 = 1;

/// One raw line of a frame trace.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TraceEvent {
    Meta {
        #[serde(default)]
        schema: u32,
        #[serde(default)]
        epoch_ms: u64,
        #[serde(default)]
        pid: u32,
        #[serde(default)]
        app_version: String,
        #[serde(default)]
        os: String,
        #[serde(default)]
        arch: String,
        #[serde(default)]
        window_width_px: f64,
        #[serde(default)]
        window_height_px: f64,
        #[serde(default)]
        scale_factor: f64,
        #[serde(default)]
        window_active: bool,
        #[serde(default)]
        display_refresh_ns: Option<u64>,
        #[serde(default)]
        display_width_px: Option<f64>,
        #[serde(default)]
        display_height_px: Option<f64>,
        #[serde(default)]
        power_mode: String,
        #[serde(default)]
        thermal_state: String,
    },
    /// A newly drawn frame that reached the platform presentation call,
    /// including the draw, optional platform frame signal and refresh period.
    Frame {
        #[serde(default)]
        window: u64,
        #[serde(default)]
        refresh_ns: Option<u64>,
        #[serde(default)]
        dirty_ns: Option<u64>,
        #[serde(default)]
        signal_ns: Option<u64>,
        #[serde(default)]
        draw_start_ns: u64,
        #[serde(default)]
        draw_end_ns: u64,
        #[serde(default)]
        present_start_ns: u64,
        #[serde(default)]
        present_end_ns: u64,
        #[serde(default)]
        animation_interval_ns: Option<u64>,
        #[serde(default)]
        phases: DrawPhasesNs,
    },
    /// A presentation without a newly drawn frame (scene animation only).
    Present {
        #[serde(default)]
        window: u64,
        #[serde(default)]
        present_start_ns: u64,
        present_end_ns: u64,
        #[serde(default)]
        animation_interval_ns: Option<u64>,
    },
    Input {
        #[serde(default)]
        input: String,
        #[serde(default)]
        start_ns: u64,
        #[serde(default)]
        end_ns: u64,
        #[serde(default)]
        caused_invalidation: bool,
    },
    Skip {
        #[serde(default)]
        window: u64,
        #[serde(default)]
        at_ns: u64,
        #[serde(default)]
        reason: String,
    },
    Idle {
        #[serde(default)]
        at_ns: u64,
    },
    Power {
        #[serde(default)]
        at_ns: u64,
    },
    Signal {
        #[serde(default)]
        window: u64,
        #[serde(default)]
        signal_ns: Option<u64>,
        #[serde(default)]
        handled_ns: u64,
        #[serde(default)]
        source: String,
    },
    Discontinuity {
        #[serde(default)]
        lost: u64,
    },
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct DrawPhasesNs {
    #[serde(default)]
    pub request_layout_ns: u64,
    #[serde(default)]
    pub prepaint_ns: u64,
    #[serde(default)]
    pub paint_ns: u64,
}

/// A physical trace segment defined by the harness from epoch milliseconds.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PhaseSpec {
    pub name: String,
    pub start_epoch_ms: u64,
    pub end_epoch_ms: u64,
}

/// Options accepted by the `--perf-report` command.
#[derive(Debug, Clone)]
pub struct ReportOptions {
    pub trace: PathBuf,
    pub phases: Option<PathBuf>,
    pub refresh_period_ns: Option<f64>,
    pub json: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Quantiles {
    pub samples: usize,
    pub mean: f64,
    pub p50: f64,
    pub p95: f64,
    pub p99: f64,
    pub min: f64,
    pub max: f64,
}

impl Quantiles {
    fn of(mut values: Vec<f64>) -> Option<Self> {
        if values.is_empty() {
            return None;
        }
        values.sort_by(f64::total_cmp);
        let n = values.len();
        let at = |percent: usize| {
            let rank = (percent * n).div_ceil(100).clamp(1, n);
            values[rank - 1]
        };
        Some(Self {
            samples: n,
            mean: values.iter().sum::<f64>() / n as f64,
            p50: at(50),
            p95: at(95),
            p99: at(99),
            min: values[0],
            max: values[n - 1],
        })
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct CaptureMeta {
    pub epoch_ms: u64,
    pub pid: u32,
    pub app_version: String,
    pub os: String,
    pub arch: String,
    pub window_width_px: f64,
    pub window_height_px: f64,
    pub scale_factor: f64,
    pub window_active: bool,
    pub display_refresh_ns: Option<u64>,
    pub display_width_px: Option<f64>,
    pub display_height_px: Option<f64>,
    pub power_mode: String,
    pub thermal_state: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct RefreshSummary {
    pub source: String,
    pub platform_periods_ns: Vec<u64>,
    pub platform_rates_hz: Vec<f64>,
    pub override_period_ns: Option<f64>,
    pub unknown_frames: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct SegmentMetrics {
    pub name: String,
    pub start_ms: f64,
    pub end_ms: f64,
    pub presented_frames: usize,
    pub presented_fps: Option<f64>,
    pub frames_per_phase_second: Option<f64>,
    pub frame_interval_ms: Option<Quantiles>,
    pub refresh_source: String,
    pub refresh_periods_ns: Vec<u64>,
    pub refresh_rates_hz: Vec<f64>,
    pub intervals_with_unknown_refresh: usize,
    pub missed_refreshes: u64,
    pub longest_consecutive_missed_refreshes: u64,
    pub late_intervals: u64,
    pub inputs: usize,
    pub invalidating_inputs: usize,
    pub input_to_first_feedback_ms: Option<Quantiles>,
    pub dispatch_to_first_feedback_ms: Option<Quantiles>,
    pub last_input_to_final_frame_ms: Option<f64>,
    pub idle_ok: Option<bool>,
    pub skip_reasons: BTreeMap<String, u64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub schema: u32,
    pub meta: Option<CaptureMeta>,
    pub refresh: RefreshSummary,
    pub phases: Vec<SegmentMetrics>,
    pub overall: SegmentMetrics,
    pub idle_verified: Option<bool>,
    pub idle_phases: Vec<String>,
    pub discontinuities: u64,
    pub power_transitions: usize,
    pub signal_events: usize,
}

#[derive(Debug, Clone)]
struct Presented {
    at_ns: u64,
    refresh_ns: Option<u64>,
}

#[derive(Debug, Clone)]
struct InputRecord {
    start_ns: u64,
    end_ns: u64,
    caused_invalidation: bool,
}

#[derive(Debug, Clone)]
struct SkipRecord {
    at_ns: u64,
    reason: String,
}

#[derive(Debug, Clone, Copy, Default)]
struct Window {
    start_ns: Option<u64>,
    end_ns: Option<u64>,
}

impl Window {
    fn contains(self, t: u64) -> bool {
        self.start_ns.is_none_or(|start| t >= start) && self.end_ns.is_none_or(|end| t <= end)
    }

    fn duration_ms(self) -> Option<f64> {
        let (Some(start), Some(end)) = (self.start_ns, self.end_ns) else {
            return None;
        };
        Some(end.saturating_sub(start) as f64 / 1_000_000.0)
    }
}

struct Indexed<'a> {
    meta: Option<&'a TraceEvent>,
    frames: Vec<Presented>,
    inputs: Vec<InputRecord>,
    skips: Vec<SkipRecord>,
    idles: Vec<u64>,
    discontinuities: u64,
    power_transitions: usize,
    signal_events: usize,
    platform_periods: BTreeSet<u64>,
}

impl<'a> Indexed<'a> {
    fn from_events(events: &'a [TraceEvent]) -> Self {
        let mut meta = None;
        let mut frames = Vec::new();
        let mut inputs = Vec::new();
        let mut skips = Vec::new();
        let mut idles = Vec::new();
        let mut discontinuities = 0_u64;
        let mut power_transitions = 0;
        let mut signal_events = 0;
        let mut platform_periods = BTreeSet::new();
        for event in events {
            match event {
                TraceEvent::Meta { .. } => {
                    if meta.is_none() {
                        meta = Some(event);
                    }
                }
                TraceEvent::Frame {
                    refresh_ns,
                    present_end_ns,
                    ..
                } => {
                    if let Some(period) = refresh_ns {
                        platform_periods.insert(*period);
                    }
                    frames.push(Presented {
                        at_ns: *present_end_ns,
                        refresh_ns: *refresh_ns,
                    });
                }
                TraceEvent::Present { present_end_ns, .. } => frames.push(Presented {
                    at_ns: *present_end_ns,
                    refresh_ns: None,
                }),
                TraceEvent::Input {
                    start_ns,
                    end_ns,
                    caused_invalidation,
                    ..
                } => inputs.push(InputRecord {
                    start_ns: *start_ns,
                    end_ns: *end_ns,
                    caused_invalidation: *caused_invalidation,
                }),
                TraceEvent::Skip { at_ns, reason, .. } => skips.push(SkipRecord {
                    at_ns: *at_ns,
                    reason: reason.clone(),
                }),
                TraceEvent::Idle { at_ns } => idles.push(*at_ns),
                TraceEvent::Power { .. } => power_transitions += 1,
                TraceEvent::Signal { .. } => signal_events += 1,
                TraceEvent::Discontinuity { lost } => {
                    discontinuities = discontinuities.saturating_add(*lost);
                }
            }
        }
        frames.sort_by_key(|frame| frame.at_ns);
        idles.sort_unstable();
        idles.dedup();
        Self {
            meta,
            frames,
            inputs,
            skips,
            idles,
            discontinuities,
            power_transitions,
            signal_events,
            platform_periods,
        }
    }

    fn meta_epoch_ms(&self) -> Option<u64> {
        match self.meta? {
            TraceEvent::Meta { epoch_ms, .. } => Some(*epoch_ms),
            _ => None,
        }
    }

    fn capture_meta(&self) -> Option<CaptureMeta> {
        match self.meta? {
            TraceEvent::Meta {
                epoch_ms,
                pid,
                app_version,
                os,
                arch,
                window_width_px,
                window_height_px,
                scale_factor,
                window_active,
                display_refresh_ns,
                display_width_px,
                display_height_px,
                power_mode,
                thermal_state,
                ..
            } => Some(CaptureMeta {
                epoch_ms: *epoch_ms,
                pid: *pid,
                app_version: app_version.clone(),
                os: os.clone(),
                arch: arch.clone(),
                window_width_px: *window_width_px,
                window_height_px: *window_height_px,
                scale_factor: *scale_factor,
                window_active: *window_active,
                display_refresh_ns: *display_refresh_ns,
                display_width_px: *display_width_px,
                display_height_px: *display_height_px,
                power_mode: power_mode.clone(),
                thermal_state: thermal_state.clone(),
            }),
            _ => None,
        }
    }
}

/// Reads a JSONL frame trace, failing on the first malformed line.
pub fn read_trace(path: &Path) -> Result<Vec<TraceEvent>, String> {
    let text = fs::read_to_string(path)
        .map_err(|error| format!("Cannot read frame trace {}: {error}", path.display()))?;
    let mut events = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let event: TraceEvent = serde_json::from_str(line).map_err(|error| {
            format!(
                "{}:{}: invalid frame trace record: {error}",
                path.display(),
                index + 1
            )
        })?;
        events.push(event);
    }
    Ok(events)
}

/// Reads a harness phase file.
pub fn read_phases(path: &Path) -> Result<Vec<PhaseSpec>, String> {
    let text = fs::read_to_string(path)
        .map_err(|error| format!("Cannot read phase file {}: {error}", path.display()))?;
    serde_json::from_str(&text)
        .map_err(|error| format!("Invalid phase file {}: {error}", path.display()))
}

/// Builds the report from parsed events and optional phase boundaries.
pub fn build_report(
    events: &[TraceEvent],
    phases: Option<&[PhaseSpec]>,
    override_period_ns: Option<f64>,
) -> Result<Report, String> {
    if let Some(period) = override_period_ns
        && (!period.is_finite() || period <= 0.0)
    {
        return Err("Refresh period must be a positive finite number of nanoseconds".into());
    }
    let indexed = Indexed::from_events(events);
    let windows = match phases {
        Some(specs) => {
            let Some(base) = indexed.meta_epoch_ms() else {
                return Err("Phase timings require a meta record with epoch_ms".into());
            };
            let mut windows = Vec::with_capacity(specs.len());
            for spec in specs {
                if spec.end_epoch_ms <= spec.start_epoch_ms {
                    return Err(format!("Phase '{}' ends at or before it starts", spec.name));
                }
                let start_ms = spec.start_epoch_ms.saturating_sub(base);
                let end_ms = spec.end_epoch_ms.saturating_sub(base);
                windows.push((
                    spec.name.clone(),
                    Window {
                        start_ns: Some(start_ms.saturating_mul(1_000_000)),
                        end_ns: Some(end_ms.saturating_mul(1_000_000)),
                    },
                ));
            }
            windows
        }
        None => auto_runs(&indexed.idles),
    };
    let mut phase_metrics = Vec::new();
    for (name, window) in windows {
        let metrics = analyze_segment(
            &name,
            window,
            &indexed.frames,
            &indexed.inputs,
            &indexed.skips,
            override_period_ns,
        );
        let empty = metrics.presented_frames == 0
            && metrics.inputs == 0
            && metrics.skip_reasons.values().all(|&count| count == 0);
        if phases.is_some() || !empty {
            phase_metrics.push(metrics);
        }
    }
    let overall = analyze_segment(
        "overall",
        Window::default(),
        &indexed.frames,
        &indexed.inputs,
        &indexed.skips,
        override_period_ns,
    );
    let mut idle_phases = Vec::new();
    let mut idle_clean = true;
    for phase in &phase_metrics {
        if let Some(ok) = phase.idle_ok {
            idle_phases.push(phase.name.clone());
            idle_clean &= ok;
        }
    }
    let idle_verified = (!idle_phases.is_empty()).then_some(idle_clean);
    let platform_periods: Vec<u64> = indexed.platform_periods.iter().copied().collect();
    let refresh_source = if !platform_periods.is_empty() {
        "platform"
    } else if override_period_ns.is_some() {
        "override"
    } else {
        "unknown"
    };
    let unknown_frames = indexed
        .frames
        .iter()
        .filter(|frame| frame.refresh_ns.is_none() && override_period_ns.is_none())
        .count();
    let refresh = RefreshSummary {
        source: refresh_source.to_owned(),
        platform_rates_hz: platform_periods
            .iter()
            .map(|&period| 1_000_000_000.0 / period as f64)
            .collect(),
        platform_periods_ns: platform_periods,
        override_period_ns,
        unknown_frames,
    };
    Ok(Report {
        schema: TRACE_SCHEMA,
        meta: indexed.capture_meta(),
        refresh,
        phases: phase_metrics,
        overall,
        idle_verified,
        idle_phases,
        discontinuities: indexed.discontinuities,
        power_transitions: indexed.power_transitions,
        signal_events: indexed.signal_events,
    })
}

fn auto_runs(idles: &[u64]) -> Vec<(String, Window)> {
    let mut windows = Vec::new();
    let mut start = 0_u64;
    for (index, &idle) in idles.iter().enumerate() {
        windows.push((
            format!("run-{index}"),
            Window {
                start_ns: Some(start),
                end_ns: Some(idle),
            },
        ));
        start = idle.saturating_add(1);
    }
    windows.push((
        format!("run-{}", idles.len()),
        Window {
            start_ns: Some(start),
            end_ns: None,
        },
    ));
    windows
}

fn analyze_segment(
    name: &str,
    window: Window,
    frames: &[Presented],
    inputs: &[InputRecord],
    skips: &[SkipRecord],
    override_period_ns: Option<f64>,
) -> SegmentMetrics {
    let selected_frames: Vec<&Presented> = frames
        .iter()
        .filter(|frame| window.contains(frame.at_ns))
        .collect();
    let selected_inputs: Vec<&InputRecord> = inputs
        .iter()
        .filter(|input| window.contains(input.start_ns))
        .collect();
    let mut skip_reasons = BTreeMap::new();
    for skip in skips.iter().filter(|skip| window.contains(skip.at_ns)) {
        *skip_reasons.entry(skip.reason.clone()).or_insert(0) += 1;
    }

    let first_at = selected_frames.first().map(|frame| frame.at_ns);
    let last_at = selected_frames.last().map(|frame| frame.at_ns);
    let start_ms = window.start_ns.or(first_at).unwrap_or(0) as f64 / 1_000_000.0;
    let end_ms = window.end_ns.or(last_at).unwrap_or(0) as f64 / 1_000_000.0;
    let span_ns = match (first_at, last_at) {
        (Some(first), Some(last)) if last > first => last - first,
        _ => 0,
    };
    let presented_fps = (selected_frames.len() >= 2 && span_ns > 0)
        .then(|| (selected_frames.len() - 1) as f64 / (span_ns as f64 / 1_000_000_000.0));
    let frames_per_phase_second = window
        .duration_ms()
        .filter(|duration| *duration > 0.0)
        .map(|duration_ms| selected_frames.len() as f64 / (duration_ms / 1000.0));

    let mut intervals_ms = Vec::with_capacity(selected_frames.len().saturating_sub(1));
    let mut refresh_periods = BTreeSet::new();
    let mut missed_refreshes = 0_u64;
    let mut longest_consecutive_missed_refreshes = 0_u64;
    let mut late_intervals = 0_u64;
    let mut intervals_with_unknown_refresh = 0_usize;
    for pair in selected_frames.windows(2) {
        let (prev, curr) = (pair[0], pair[1]);
        let dt_ns = curr.at_ns.saturating_sub(prev.at_ns);
        intervals_ms.push(dt_ns as f64 / 1_000_000.0);
        let platform_period = curr
            .refresh_ns
            .or(prev.refresh_ns)
            .map(|period| period as f64);
        if let Some(period) = curr.refresh_ns.or(prev.refresh_ns) {
            refresh_periods.insert(period);
        }
        match platform_period.or(override_period_ns) {
            Some(period) if period > 0.0 => {
                let refreshes = (dt_ns as f64 / period).round().max(1.0) as u64;
                let missed = refreshes.saturating_sub(1);
                missed_refreshes = missed_refreshes.saturating_add(missed);
                longest_consecutive_missed_refreshes =
                    longest_consecutive_missed_refreshes.max(missed);
                if missed > 0 {
                    late_intervals += 1;
                }
            }
            _ => intervals_with_unknown_refresh += 1,
        }
    }

    let mut input_to_first_feedback = Vec::new();
    let mut dispatch_to_first_feedback = Vec::new();
    let mut invalidating_inputs = 0_usize;
    let mut last_invalidating_input: Option<&InputRecord> = None;
    for input in &selected_inputs {
        if !input.caused_invalidation {
            continue;
        }
        invalidating_inputs += 1;
        if last_invalidating_input.is_none_or(|last| input.end_ns >= last.end_ns) {
            last_invalidating_input = Some(input);
        }
        if let Some(frame) = selected_frames
            .iter()
            .find(|frame| frame.at_ns >= input.end_ns)
        {
            input_to_first_feedback
                .push(frame.at_ns.saturating_sub(input.start_ns) as f64 / 1_000_000.0);
            dispatch_to_first_feedback
                .push(frame.at_ns.saturating_sub(input.end_ns) as f64 / 1_000_000.0);
        }
    }
    let last_input_to_final_frame_ms = match (last_invalidating_input, selected_frames.last()) {
        (Some(input), Some(frame)) if frame.at_ns >= input.end_ns => {
            Some(frame.at_ns.saturating_sub(input.end_ns) as f64 / 1_000_000.0)
        }
        _ => None,
    };
    let idle_check = name.to_ascii_lowercase().starts_with("idle");
    let idle_ok = idle_check.then_some(selected_frames.is_empty());
    let refresh_source = if !refresh_periods.is_empty() {
        "platform"
    } else if override_period_ns.is_some() {
        "override"
    } else {
        "unknown"
    };
    let refresh_rates_hz: Vec<f64> = if !refresh_periods.is_empty() {
        refresh_periods
            .iter()
            .map(|&period| 1_000_000_000.0 / period as f64)
            .collect()
    } else {
        override_period_ns
            .map(|period| vec![1_000_000_000.0 / period])
            .unwrap_or_default()
    };
    SegmentMetrics {
        name: name.to_owned(),
        start_ms,
        end_ms,
        presented_frames: selected_frames.len(),
        presented_fps,
        frames_per_phase_second,
        frame_interval_ms: Quantiles::of(intervals_ms),
        refresh_source: refresh_source.to_owned(),
        refresh_periods_ns: refresh_periods.into_iter().collect(),
        refresh_rates_hz,
        intervals_with_unknown_refresh,
        missed_refreshes,
        longest_consecutive_missed_refreshes,
        late_intervals,
        inputs: selected_inputs.len(),
        invalidating_inputs,
        input_to_first_feedback_ms: Quantiles::of(input_to_first_feedback),
        dispatch_to_first_feedback_ms: Quantiles::of(dispatch_to_first_feedback),
        last_input_to_final_frame_ms,
        idle_ok,
        skip_reasons,
    }
}

/// Parses the arguments after `--perf-report`.
pub fn parse_args(args: impl IntoIterator<Item = OsString>) -> Result<ReportOptions, String> {
    let mut args = args.into_iter();
    let mut trace = None;
    let mut phases = None;
    let mut refresh_ns = None;
    let mut refresh_hz = None;
    let mut json = false;
    while let Some(arg) = args.next() {
        let Some(text) = arg.to_str() else {
            return Err("Non-UTF-8 arguments are not supported".into());
        };
        match text {
            "--help" | "-h" => {
                return Err(usage().to_owned());
            }
            "--phases" => {
                let value = args
                    .next()
                    .ok_or_else(|| "--phases expects a JSON file path".to_owned())?;
                phases = Some(PathBuf::from(value));
            }
            "--refresh-ns" => {
                let value = args
                    .next()
                    .ok_or_else(|| "--refresh-ns expects integer nanoseconds".to_owned())?;
                let parsed = value
                    .to_str()
                    .and_then(|text| text.parse::<u64>().ok())
                    .filter(|value| *value > 0)
                    .ok_or_else(|| "--refresh-ns expects a positive integer".to_owned())?;
                if refresh_ns.replace(parsed as f64).is_some() {
                    return Err("--refresh-ns may only be given once".into());
                }
            }
            "--refresh-hz" => {
                let value = args
                    .next()
                    .ok_or_else(|| "--refresh-hz expects a positive number".to_owned())?;
                let parsed = value
                    .to_str()
                    .and_then(|text| text.parse::<f64>().ok())
                    .filter(|value| value.is_finite() && *value > 0.0)
                    .ok_or_else(|| "--refresh-hz expects a positive number".to_owned())?;
                if refresh_hz.replace(parsed).is_some() {
                    return Err("--refresh-hz may only be given once".into());
                }
            }
            "--json" => json = true,
            option if option.starts_with('-') => {
                return Err(format!("Unknown --perf-report option: {option}"));
            }
            positional => {
                if trace.replace(PathBuf::from(positional)).is_some() {
                    return Err("Expected exactly one trace file".into());
                }
            }
        }
    }
    let trace = trace.ok_or_else(|| format!("Missing trace file\n{}", usage()))?;
    if refresh_ns.is_some() && refresh_hz.is_some() {
        return Err("Use either --refresh-ns or --refresh-hz, not both".into());
    }
    let refresh_period_ns = refresh_ns.or_else(|| refresh_hz.map(|hz| 1_000_000_000.0 / hz));
    Ok(ReportOptions {
        trace,
        phases,
        refresh_period_ns,
        json,
    })
}

fn usage() -> &'static str {
    "Usage: open-deveco --perf-report <trace.jsonl> [--phases <phases.json>] [--refresh-ns <ns> | --refresh-hz <hz>] [--json]"
}

pub fn render_json(report: &Report) -> Result<String, String> {
    serde_json::to_string_pretty(report)
        .map_err(|error| format!("Cannot serialize frame report: {error}"))
}

pub fn render_text(report: &Report) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    let _ = writeln!(
        out,
        "Open-DevEco frame trace report (schema {})",
        report.schema
    );
    if let Some(meta) = &report.meta {
        let _ = writeln!(
            out,
            "capture: {} {} | pid {} | window {:.0}x{:.0}px scale {:.2} active={} | display {}",
            meta.os,
            meta.arch,
            meta.pid,
            meta.window_width_px,
            meta.window_height_px,
            meta.scale_factor,
            meta.window_active,
            match (meta.display_width_px, meta.display_height_px) {
                (Some(w), Some(h)) => format!("{w:.0}x{h:.0}px"),
                _ => "unknown".into(),
            }
        );
        if let Some(refresh) = meta.display_refresh_ns {
            let _ = writeln!(
                out,
                "         display refresh: {:.3} Hz ({} ns) | power: {} | thermal: {}",
                1_000_000_000.0 / refresh as f64,
                refresh,
                meta.power_mode,
                meta.thermal_state
            );
        } else {
            let _ = writeln!(
                out,
                "         display refresh: unknown | power: {} | thermal: {}",
                meta.power_mode, meta.thermal_state
            );
        }
    } else {
        let _ = writeln!(out, "capture: no meta record");
    }
    let _ = writeln!(
        out,
        "refresh source: {}{}",
        report.refresh.source,
        if report.refresh.platform_rates_hz.is_empty() {
            String::new()
        } else {
            format!(
                " | platform rates: {} Hz",
                report
                    .refresh
                    .platform_rates_hz
                    .iter()
                    .map(|rate| format!("{rate:.3}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        }
    );
    if let Some(period) = report.refresh.override_period_ns {
        let _ = writeln!(
            out,
            "fallback refresh period: {} ns ({:.3} Hz)",
            period,
            1_000_000_000.0 / period
        );
    }
    let _ = writeln!(
        out,
        "discontinuities: {} | power transitions: {} | platform signals: {}",
        report.discontinuities, report.power_transitions, report.signal_events
    );
    if let Some(verified) = report.idle_verified {
        let _ = writeln!(
            out,
            "idle no-redraw verification: {} ({})",
            if verified { "PASS" } else { "FAIL" },
            report.idle_phases.join(", ")
        );
    } else {
        let _ = writeln!(
            out,
            "idle no-redraw verification: NOT VERIFIED (no phase named idle*)"
        );
    }
    for phase in &report.phases {
        render_segment(&mut out, phase);
    }
    if report.phases.is_empty() {
        render_segment(&mut out, &report.overall);
    } else {
        let _ = writeln!(
            out,
            "\ntotal: {} presented frames, {} inputs (overall includes gaps between phases)",
            report.overall.presented_frames, report.overall.inputs
        );
    }
    out
}

fn render_segment(out: &mut String, segment: &SegmentMetrics) {
    use std::fmt::Write as _;
    let _ = writeln!(
        out,
        "\n[{}] {:.3}..{:.3} ms | presented {} frames",
        segment.name, segment.start_ms, segment.end_ms, segment.presented_frames
    );
    match segment.presented_fps {
        Some(fps) => {
            let _ = writeln!(out, "  presented fps: {:.2}", fps);
        }
        None => {
            let _ = writeln!(out, "  presented fps: n/a");
        }
    }
    if let Some(interval) = &segment.frame_interval_ms {
        let _ = writeln!(
            out,
            "  frame interval ms: p50 {:.3} | p95 {:.3} | p99 {:.3} | min {:.3} | max {:.3} | mean {:.3} (n={})",
            interval.p50,
            interval.p95,
            interval.p99,
            interval.min,
            interval.max,
            interval.mean,
            interval.samples
        );
    } else {
        let _ = writeln!(out, "  frame interval ms: n/a");
    }
    let _ = writeln!(
        out,
        "  refresh: {} | missed refreshes {} | longest consecutive {} | late intervals {} | unknown intervals {}",
        segment.refresh_source,
        segment.missed_refreshes,
        segment.longest_consecutive_missed_refreshes,
        segment.late_intervals,
        segment.intervals_with_unknown_refresh
    );
    if let Some(latency) = &segment.input_to_first_feedback_ms {
        let _ = writeln!(
            out,
            "  input->first feedback ms: p50 {:.3} | p95 {:.3} | p99 {:.3} | max {:.3} (n={})",
            latency.p50, latency.p95, latency.p99, latency.max, latency.samples
        );
    } else {
        let _ = writeln!(out, "  input->first feedback ms: n/a");
    }
    if let Some(latency) = &segment.dispatch_to_first_feedback_ms {
        let _ = writeln!(
            out,
            "  dispatch->first feedback ms: p50 {:.3} | p95 {:.3} | p99 {:.3} | max {:.3} (n={})",
            latency.p50, latency.p95, latency.p99, latency.max, latency.samples
        );
    }
    if let Some(settle) = segment.last_input_to_final_frame_ms {
        let _ = writeln!(out, "  last input->final frame: {settle:.3} ms");
    }
    if let Some(idle_ok) = segment.idle_ok {
        let _ = writeln!(
            out,
            "  idle check: {}",
            if idle_ok {
                "PASS (no presented frames)"
            } else {
                "FAIL (frames presented during idle)"
            }
        );
    }
    if !segment.skip_reasons.is_empty() {
        let reasons = segment
            .skip_reasons
            .iter()
            .map(|(reason, count)| format!("{reason} x{count}"))
            .collect::<Vec<_>>()
            .join(", ");
        let _ = writeln!(out, "  skipped frame callbacks: {reasons}");
    }
}

/// Runs the `--perf-report` command and returns the text to print.
pub fn run_report(options: ReportOptions) -> Result<String, String> {
    let events = read_trace(&options.trace)?;
    let phases = match &options.phases {
        Some(path) => Some(read_phases(path)?),
        None => None,
    };
    let report = build_report(&events, phases.as_deref(), options.refresh_period_ns)?;
    if options.json {
        render_json(&report)
    } else {
        Ok(render_text(&report))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(at_ms: f64, refresh_ns: Option<u64>) -> TraceEvent {
        TraceEvent::Frame {
            window: 1,
            refresh_ns,
            dirty_ns: Some((at_ms * 1_000_000.0) as u64),
            signal_ns: None,
            draw_start_ns: (at_ms * 1_000_000.0) as u64,
            draw_end_ns: (at_ms * 1_000_000.0) as u64,
            present_start_ns: (at_ms * 1_000_000.0) as u64,
            present_end_ns: (at_ms * 1_000_000.0) as u64,
            animation_interval_ns: None,
            phases: DrawPhasesNs::default(),
        }
    }

    fn meta(epoch_ms: u64) -> TraceEvent {
        TraceEvent::Meta {
            schema: TRACE_SCHEMA,
            epoch_ms,
            pid: 1,
            app_version: "test".into(),
            os: "test".into(),
            arch: "test".into(),
            window_width_px: 1160.0,
            window_height_px: 740.0,
            scale_factor: 2.0,
            window_active: true,
            display_refresh_ns: Some(8_333_333),
            display_width_px: Some(3024.0),
            display_height_px: Some(1964.0),
            power_mode: "HighPower".into(),
            thermal_state: "Nominal".into(),
        }
    }

    fn input(start_ms: f64, end_ms: f64, caused_invalidation: bool) -> TraceEvent {
        TraceEvent::Input {
            input: "keyboard".into(),
            start_ns: (start_ms * 1_000_000.0) as u64,
            end_ns: (end_ms * 1_000_000.0) as u64,
            caused_invalidation,
        }
    }

    #[test]
    fn quantiles_use_nearest_rank() {
        let quantiles = Quantiles::of((1..=100).map(|value| value as f64).collect()).unwrap();
        assert_eq!(quantiles.samples, 100);
        assert_eq!(quantiles.p50, 50.0);
        assert_eq!(quantiles.p95, 95.0);
        assert_eq!(quantiles.p99, 99.0);
        assert_eq!(quantiles.mean, 50.5);
        assert_eq!(quantiles.min, 1.0);
        assert_eq!(quantiles.max, 100.0);
        assert!(Quantiles::of(Vec::new()).is_none());
    }

    #[test]
    fn missed_refreshes_use_the_exact_platform_period() {
        let period = 8_333_333_u64;
        let times = [0.0, 8.4, 25.2, 33.6, 50.5, 75.9];
        let events: Vec<TraceEvent> = times
            .into_iter()
            .map(|at| frame(at, Some(period)))
            .collect();
        let report = build_report(&events, None, None).unwrap();
        let overall = &report.overall;
        assert_eq!(overall.presented_frames, 6);
        assert_eq!(overall.refresh_source, "platform");
        // 8.4ms -> round(1.008) - 1 = 0; 16.8ms -> 1; 8.4ms -> 0;
        // 16.9ms -> 1; 25.4ms -> 2.
        assert_eq!(overall.missed_refreshes, 4);
        assert_eq!(overall.longest_consecutive_missed_refreshes, 2);
        assert_eq!(overall.late_intervals, 3);
        assert_eq!(overall.intervals_with_unknown_refresh, 0);
    }

    #[test]
    fn a_slightly_rounded_period_does_not_falsely_count_a_missed_refresh() {
        // 8.34ms is slightly longer than 1000/120s, but still fits the
        // exact 120Hz period once. A rounded 8.33ms budget would misjudge it.
        let events = vec![frame(0.0, Some(8_333_333)), frame(8.34, Some(8_333_333))];
        let report = build_report(&events, None, None).unwrap();
        assert_eq!(report.overall.missed_refreshes, 0);
        assert_eq!(report.overall.late_intervals, 0);
    }

    #[test]
    fn input_latency_pairs_each_invalidating_input_with_the_first_presented_frame() {
        let events = vec![
            frame(10.0, Some(8_333_333)),
            frame(30.0, Some(8_333_333)),
            input(5.0, 6.0, true),
            input(6.5, 7.0, false),
            input(20.0, 21.0, true),
        ];
        let report = build_report(&events, None, None).unwrap();
        let overall = &report.overall;
        assert_eq!(overall.inputs, 3);
        assert_eq!(overall.invalidating_inputs, 2);
        let start = overall.input_to_first_feedback_ms.as_ref().unwrap();
        assert_eq!(start.samples, 2);
        assert_eq!(start.p50, 5.0);
        assert_eq!(start.max, 10.0);
        let dispatch = overall.dispatch_to_first_feedback_ms.as_ref().unwrap();
        assert_eq!(dispatch.p50, 4.0);
        assert_eq!(dispatch.max, 9.0);
        assert_eq!(overall.last_input_to_final_frame_ms, Some(9.0));
    }

    #[test]
    fn idle_phases_verify_that_no_frames_are_presented() {
        let events = vec![
            meta(1_000_000),
            TraceEvent::Idle { at_ns: 50_000_000 },
            frame(120.0, Some(8_333_333)),
        ];
        let phases = vec![
            PhaseSpec {
                name: "idle-a".into(),
                start_epoch_ms: 1_000_000,
                end_epoch_ms: 1_000_020,
            },
            PhaseSpec {
                name: "scroll".into(),
                start_epoch_ms: 1_000_020,
                end_epoch_ms: 1_000_200,
            },
        ];
        let report = build_report(&events, Some(&phases), None).unwrap();
        assert_eq!(report.idle_verified, Some(true));
        assert_eq!(report.idle_phases, vec!["idle-a"]);
        assert_eq!(report.phases[0].idle_ok, Some(true));
        assert_eq!(report.phases[1].idle_ok, None);

        let redraw = vec![
            meta(1_000_000),
            frame(25.0, Some(8_333_333)),
            frame(125.0, Some(8_333_333)),
        ];
        let phases = vec![
            PhaseSpec {
                name: "idle-a".into(),
                start_epoch_ms: 1_000_000,
                end_epoch_ms: 1_000_020,
            },
            PhaseSpec {
                name: "idle-b".into(),
                start_epoch_ms: 1_000_020,
                end_epoch_ms: 1_000_200,
            },
        ];
        let report = build_report(&redraw, Some(&phases), None).unwrap();
        assert_eq!(report.idle_verified, Some(false));
        assert_eq!(report.phases[0].idle_ok, Some(true));
        assert_eq!(report.phases[1].idle_ok, Some(false));
    }

    #[test]
    fn phases_map_epoch_milliseconds_onto_relative_trace_time() {
        let events = vec![
            meta(1_000_000),
            frame(5.0, Some(8_333_333)),
            frame(15.0, Some(8_333_333)),
            frame(25.0, Some(8_333_333)),
        ];
        let phases = vec![PhaseSpec {
            name: "middle".into(),
            start_epoch_ms: 1_000_010,
            end_epoch_ms: 1_000_020,
        }];
        let report = build_report(&events, Some(&phases), None).unwrap();
        assert_eq!(report.phases.len(), 1);
        assert_eq!(report.phases[0].presented_frames, 1);
        assert_eq!(report.phases[0].start_ms, 10.0);
        assert_eq!(report.phases[0].end_ms, 20.0);
        assert_eq!(report.overall.presented_frames, 3);
    }

    #[test]
    fn idle_boundaries_split_automatic_runs_without_crossing_inputs() {
        let events = vec![
            input(5.0, 6.0, true),
            frame(10.0, Some(8_333_333)),
            frame(18.0, Some(8_333_333)),
            frame(26.0, Some(8_333_333)),
            TraceEvent::Idle { at_ns: 100_000_000 },
            input(195.0, 196.0, true),
            frame(200.0, Some(8_333_333)),
            frame(208.0, Some(8_333_333)),
        ];
        let report = build_report(&events, None, None).unwrap();
        assert_eq!(report.phases.len(), 2);
        assert_eq!(report.phases[0].presented_frames, 3);
        assert_eq!(report.phases[0].invalidating_inputs, 1);
        assert_eq!(
            report.phases[0]
                .dispatch_to_first_feedback_ms
                .as_ref()
                .unwrap()
                .p50,
            4.0
        );
        assert_eq!(report.phases[1].presented_frames, 2);
        assert_eq!(report.phases[1].invalidating_inputs, 1);
        assert_eq!(
            report.phases[1]
                .dispatch_to_first_feedback_ms
                .as_ref()
                .unwrap()
                .p50,
            4.0
        );
        assert_eq!(report.phases[1].last_input_to_final_frame_ms, Some(12.0));
    }

    #[test]
    fn unknown_refresh_is_reported_until_an_exact_fallback_is_given() {
        let events = vec![frame(0.0, None), frame(16.6667, None), frame(41.7, None)];
        let report = build_report(&events, None, None).unwrap();
        assert_eq!(report.refresh.source, "unknown");
        assert_eq!(report.overall.refresh_source, "unknown");
        assert_eq!(report.overall.missed_refreshes, 0);
        assert_eq!(report.overall.intervals_with_unknown_refresh, 2);
        let report = build_report(&events, None, Some(16_666_667.0)).unwrap();
        assert_eq!(report.refresh.source, "override");
        assert_eq!(report.overall.refresh_source, "override");
        assert_eq!(report.overall.missed_refreshes, 1);
        assert_eq!(report.overall.longest_consecutive_missed_refreshes, 1);
    }

    #[test]
    fn malformed_trace_lines_name_the_failing_line() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("trace.jsonl");
        let line = serde_json::to_string(&frame(0.0, Some(8_333_333))).unwrap();
        fs::write(&path, format!("{line}\nnot json\n")).unwrap();
        let error = read_trace(&path).unwrap_err();
        assert!(error.contains("trace.jsonl:2"), "{error}");
    }

    #[test]
    fn parse_args_supports_exact_period_fallback_and_json() {
        let options = parse_args(
            ["trace.jsonl", "--refresh-ns", "8333333", "--json"]
                .into_iter()
                .map(OsString::from),
        )
        .unwrap();
        assert_eq!(options.trace, PathBuf::from("trace.jsonl"));
        assert_eq!(options.refresh_period_ns, Some(8_333_333.0));
        assert!(options.json);
        let options = parse_args(
            ["trace.jsonl", "--refresh-hz", "120"]
                .into_iter()
                .map(OsString::from),
        )
        .unwrap();
        assert!((options.refresh_period_ns.unwrap() - 8_333_333.333_333_334).abs() < 1.0);
        assert!(parse_args(["trace.jsonl"].into_iter().map(OsString::from)).is_ok());
        assert!(
            parse_args(
                [
                    "trace.jsonl",
                    "--refresh-ns",
                    "8333333",
                    "--refresh-hz",
                    "120"
                ]
                .into_iter()
                .map(OsString::from)
            )
            .is_err()
        );
    }
}
