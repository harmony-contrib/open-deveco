use open_deveco_core::{
    CoreError, CoreResult, FrameMetric, LaunchStage, ProfilePoint, ProfileReport,
    ProfileSampleKind as Kind,
};
use std::collections::HashMap;

fn invalid(s: &str) -> CoreError {
    CoreError::InvalidInput(s.to_string())
}

/// PSS Total is the first numeric column of the process total, in KiB.
pub(super) fn pss(raw: &str, rollup: impl FnOnce() -> CoreResult<String>) -> CoreResult<f64> {
    if let Some(message) = raw
        .lines()
        .find(|s| s.to_ascii_lowercase().contains("permission denied"))
    {
        return Err(CoreError::ProcessFailed(message.trim().into()));
    }
    for row in raw.lines().rev() {
        let normalized = row.replace([':', ','], " ");
        let mut words = normalized.split_ascii_whitespace();
        if !words
            .next()
            .is_some_and(|s| s.eq_ignore_ascii_case("Total"))
        {
            continue;
        }
        let mut amount = words.next().unwrap_or_default();
        if amount.eq_ignore_ascii_case("pss") {
            amount = words.next().unwrap_or_default();
        }
        if let Ok(kib) = amount.parse::<u64>() {
            return Ok(kib as f64 / 1024.0);
        }
    }
    // Some systems print the memory table header but omit the process row.
    // Do not fall back when hidumper failed or returned unrelated output.
    if raw.lines().any(|l| l.trim_start().starts_with("Pss "))
        && raw.lines().any(|l| l.trim_start().starts_with("Total "))
    {
        let detail = rollup()?;
        for line in detail.lines() {
            let mut words = line.split_ascii_whitespace();
            if words.next() == Some("Pss:")
                && let Some(kib) = words.next().and_then(|s| s.parse::<u64>().ok())
                && words.next() == Some("kB")
            {
                return Ok(kib as f64 / 1024.);
            }
        }
        return Err(invalid("Missing smaps_rollup Pss field"));
    }
    Err(invalid("Missing hidumper PSS total"))
}

/// hidumper --net <pid> reports the target's cumulative counters.
pub(super) fn network_bytes(raw: &str) -> CoreResult<u64> {
    let bytes = |name: &str| {
        raw.lines()
            .find_map(|l| l.trim().strip_prefix(name)?.trim().parse::<u64>().ok())
    };
    bytes("Received Bytes:")
        .zip(bytes("Sent Bytes:"))
        .and_then(|(rx, tx)| rx.checked_add(tx))
        .ok_or_else(|| invalid("No application network counters"))
}

pub(super) fn stage(name: &str) -> bool {
    [
        "launch",
        "startability",
        "loadability",
        "abilitythread",
        "applicationmain",
        "startapplication",
        "appspawn",
        "oncreate",
        "onwindowstagecreate",
        "onforeground",
        "loadcontent",
        "firstframe",
        "startprocess",
        "attachapplication",
        "bindapplication",
        "coldstart",
        "abilitystage",
        "onstart",
        "ability::init",
        "performtransaction",
    ]
    .iter()
    .any(|s| name.contains(s))
}
pub(super) fn rendering(name: &str) -> bool {
    [
        "renderframe",
        "doframe",
        "drawframe",
        "processframe",
        "onvsync",
        "vsynccallback",
        "requestnextvsync",
        "v_sync",
        "vsync",
    ]
    .iter()
    .any(|s| name.contains(s))
}

pub(super) fn vsync_id(name: &str) -> Option<u64> {
    static VSYNC: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)\b(?:vsync[_ ]?id|vsync)\s*[=: #]+\s*(\d+)\b").unwrap()
    });
    VSYNC.captures(name)?.get(1)?.as_str().parse().ok()
}

/// Parse synchronous ftrace B/E markers per thread and asynchronous S/F spans
/// by process, name and cookie. The timestamp of the first event is the origin.
pub(super) fn trace(raw: &str, kind: Kind, pid: Option<u32>) -> CoreResult<ProfileReport> {
    trace_spans(raw, kind, pid, |_, _, _, _| {})
}

/// Expose only synchronous, matching process spans to the local quality sampler.
pub(super) fn trace_spans(
    raw: &str,
    kind: Kind,
    pid: Option<u32>,
    mut visit: impl FnMut(&str, &str, f64, f64),
) -> CoreResult<ProfileReport> {
    type Marker<'a> = (f64, &'a str, Option<u32>);
    let mut begin: HashMap<&str, Vec<Marker<'_>>> = HashMap::new();
    let mut asynchronous = HashMap::new();
    let mut spans = Vec::new();
    let mut frames = vec![];
    let mut launch = vec![];
    let mut vsync = HashMap::new();
    let mut gaps = vec![];
    let mut origin = None;
    let mut duration = 0.0f64;
    for line in raw.lines() {
        let Some((head, marker)) = line
            .split_once("tracing_mark_write:")
            .or_else(|| line.split_once("print:"))
        else {
            continue;
        };
        let Some((fields, timestamp)) = head
            .trim()
            .trim_end_matches(':')
            .rsplit_once(char::is_whitespace)
        else {
            continue;
        };
        let Ok(seconds) = timestamp.parse::<f64>() else {
            continue;
        };
        if !seconds.is_finite() || seconds < 0. {
            continue;
        }
        let thread = fields
            .split('[')
            .next()
            .unwrap_or_default()
            .split('(')
            .next()
            .unwrap_or_default()
            .trim();
        let (thread, tid) = thread.rsplit_once('-').unwrap_or(("", thread));
        let mut parts = marker.trim().split('|');
        let tag = parts.next().unwrap_or_default();
        let process = parts.next().and_then(|s| s.trim().parse::<u32>().ok());
        let label = parts.next().unwrap_or_default().trim();
        let time = (seconds - *origin.get_or_insert(seconds)) * 1000.;
        duration = duration.max(time);
        let (start, name, source) = match tag {
            "B" => {
                begin.entry(tid).or_default().push((time, label, process));
                continue;
            }
            "E" => match begin.get_mut(tid).and_then(Vec::pop) {
                Some(e) => e,
                None => continue,
            },
            "S" | "F" => {
                let key = (process, label, parts.next().unwrap_or_default());
                if tag == "S" {
                    asynchronous.insert(key, time);
                    continue;
                }
                let Some(start) = asynchronous.remove(&key) else {
                    continue;
                };
                (start, label, process)
            }
            "C" | "I" if label.to_ascii_lowercase().contains("vsync") => {
                if source_mismatch(pid, process) {
                    continue;
                }
                if let Some(last) = vsync.insert((tid, label), time) {
                    gaps.push(FrameMetric {
                        start_ms: last,
                        duration_ms: time - last,
                        name: label.into(),
                    });
                }
                continue;
            }
            _ => continue,
        };
        let rs = thread.eq_ignore_ascii_case("render_service")
            || thread.eq_ignore_ascii_case("RenderService")
            || thread.starts_with("RSMainThread");
        if time < start || (source_mismatch(pid, source) && !rs) {
            continue;
        }
        let depth = if tag == "E" {
            begin.get(tid).map_or(0, Vec::len) as u32
        } else {
            0
        };
        spans.push(open_deveco_core::TraceSpan {
            pid: source,
            tid: tid.parse().unwrap_or_default(),
            thread: thread.to_owned(),
            depth,
            name: name.to_owned(),
            start_ms: start,
            duration_ms: time - start,
            render_service: rs,
            vsync: vsync_id(name),
        });
        if source_mismatch(pid, source) {
            continue;
        }

        if tag == "E" && source.is_some() && pid == source {
            visit(tid, name, start, time);
        }
        let lower = name.to_ascii_lowercase();
        if rendering(&lower) {
            frames.push(FrameMetric {
                start_ms: start,
                duration_ms: time - start,
                name: name.into(),
            });
        }
        if stage(&lower) || kind == Kind::Trace {
            launch.push(LaunchStage {
                name: name.into(),
                start_ms: start,
                duration_ms: time - start,
            });
        }
    }
    if frames.is_empty() {
        frames = gaps;
    }
    frames.sort_by(|a, b| a.start_ms.total_cmp(&b.start_ms));
    launch.sort_by(|a, b| a.start_ms.total_cmp(&b.start_ms));
    if (kind == Kind::Launch && launch.is_empty())
        || (kind == Kind::Frame && frames.is_empty())
        || (frames.is_empty() && launch.is_empty())
    {
        return Err(invalid("No matching HiTrace markers"));
    }
    let timeline = frames
        .iter()
        .map(|f| ProfilePoint {
            time_ms: f.start_ms,
            value: f.duration_ms,
        })
        .collect();
    Ok(ProfileReport {
        kind: Some(kind),
        duration_ms: duration.ceil() as u64,
        frames,
        launch,
        spans,
        timeline,
        ..Default::default()
    })
}
fn source_mismatch(pid: Option<u32>, source: Option<u32>) -> bool {
    pid.zip(source).is_some_and(|(a, b)| a != b)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn process_and_network_metrics() {
        assert_eq!(
            pss(
                "Pss Shared\nTotal Clean\n  Total   1536  500  20",
                || panic!("no fallback needed")
            )
            .unwrap(),
            1.5
        );
        assert!(pss("Total Clean", || panic!("invalid table")).is_err());
        let header = " Pss   Shared  Private\n Total  Clean  Dirty\nPurgeable:\nPurgSum:0 kB\nDMA:\nDma:0 kB";
        let smaps = "Rss: 999 kB\nPss_Anon: 700 kB\nPss: 476 kB\nSwapPss: 0 kB";
        assert_eq!(pss(header, || Ok(smaps.into())).unwrap(), 476. / 1024.);
        assert!(pss(header, || Ok("SwapPss: 44 kB\nPss_File: 96 kB".into())).is_err());
        assert!(
            pss(header, || Err(CoreError::ProcessFailed(
                "Permission denied".into()
            )))
            .unwrap_err()
            .to_string()
            .contains("Permission denied")
        );
        assert!(
            pss(&format!("{header}\nPermission denied"), || panic!(
                "permission error"
            ))
            .is_err()
        );
        assert_eq!(
            network_bytes("Received Bytes:500\nSent Bytes:250").unwrap(),
            750
        );
    }
    #[test]
    fn nested_frames_and_launch_spans_are_paired_per_thread() {
        let raw = "app-45 (45) [001] .... 14.0000: tracing_mark_write: B|45|H:LaunchAbility
app-45 (45) [001] .... 14.0100: tracing_mark_write: B|45|H:RenderFrame
bg-46 (46) [002] .... 14.0150: tracing_mark_write: B|46|H:RenderFrame
app-45 (45) [001] .... 14.0320: tracing_mark_write: E
app-45 (45) [001] .... 14.0520: tracing_mark_write: E
bg-46 (46) [002] .... 14.0620: tracing_mark_write: E";
        let r = trace(raw, Kind::Frame, Some(45)).unwrap();
        assert_eq!(r.frames.len(), 1);
        assert_eq!(r.spans[0].tid, 45);
        assert_eq!(r.spans[0].depth, 1);
        assert_eq!(r.spans[0].thread, "app");
        assert_eq!(vsync_id("DoFrame vsyncId: 456"), Some(456));
        assert_eq!(vsync_id("VSync"), None);
        assert!((r.frames[0].duration_ms - 22.).abs() < 0.001);
        assert!((r.launch[0].duration_ms - 52.).abs() < 0.001);
        assert_eq!(trace(raw, Kind::Trace, None).unwrap().launch.len(), 3);
    }
}
