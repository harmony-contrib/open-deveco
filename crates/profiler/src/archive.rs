//! Keep recordings in their original format. An Insight archive contains
//! individual recordings and optional Open-DevEco time-series metadata.
use crate::{allocation, capture, cpuprofile, rawheap, streamer, timeline};
use open_deveco_core::{
    CoreError, CoreResult, MonitorSample, ProfileArtifact, ProfilePoint, ProfileReport,
    ProfileSampleKind as Kind, energy::EnergySample,
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{Cursor, Read, Write},
    path::Path,
};

const LIMIT: u64 = 256 * 1024 * 1024;
const METADATA: &str = "open-deveco.json";
fn invalid(e: impl std::fmt::Display) -> CoreError {
    CoreError::InvalidInput(format!("Profile: {e}"))
}
fn extension(path: &Path) -> String {
    path.extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
}

#[derive(Serialize, Deserialize)]
struct Metadata {
    version: u8,
    kind: Kind,
    duration_ms: u64,
    monitor: Vec<MonitorSample>,
    energy: Vec<EnergySample>,
    timeline: Vec<ProfilePoint>,
}

pub(super) fn parse(
    data: Vec<u8>,
    ext: &str,
    kind: Option<Kind>,
    pid: Option<u32>,
) -> CoreResult<ProfileReport> {
    let text = || std::str::from_utf8(&data).map_err(invalid);
    let (mut report, extension) = match ext {
        "htrace" => (streamer::decode(&data, false)?, "htrace"),
        "pftrace" | "perfetto-trace" => (streamer::decode(&data, true)?, "pftrace"),
        "trace" if text().is_err() || data.contains(&0) => {
            (streamer::decode(&data, true)?, "pftrace")
        }
        "ftrace" | "txt" | "trace" => (
            timeline::trace(text()?, kind.unwrap_or(Kind::Trace), pid)?,
            "ftrace",
        ),
        "heapsnapshot" => (capture::heap_report(text()?)?, "heapsnapshot"),
        "heapprofile" => (allocation::ark(text()?)?, "heapprofile"),
        "json" if text()?.contains("\"recordSampleInfo\"") => {
            (cpuprofile::native(text()?)?, "json")
        }
        "json" if text()?.contains("\"node_fields\"") => {
            (capture::heap_report(text()?)?, "heapsnapshot")
        }
        "json" if text()?.contains("\"selfSize\"") => (allocation::ark(text()?)?, "heapprofile"),
        _ => (cpuprofile::parse_cpuprofile_json(text()?)?, "cpuprofile"),
    };
    report.artifacts.push(ProfileArtifact {
        extension,
        data: data.into(),
    });
    Ok(report)
}

fn decode_zip(bytes: Vec<u8>) -> CoreResult<ProfileReport> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(invalid)?;
    if zip.len() > 1024 {
        return Err(invalid("Too many Insight entries"));
    }
    let mut remaining = LIMIT;
    let mut metadata = None;
    let mut result = None;
    for i in 0..zip.len() {
        let file = zip.by_index(i).map_err(invalid)?;
        let name = file.name().map_err(invalid)?.into_owned();
        let ext = extension(Path::new(&name));
        if name != METADATA
            && !matches!(
                ext.as_str(),
                "cpuprofile"
                    | "heapsnapshot"
                    | "heapprofile"
                    | "htrace"
                    | "ftrace"
                    | "pftrace"
                    | "perfetto-trace"
                    | "trace"
            )
            && name != "recording.json"
        {
            continue;
        }
        if file.size() > remaining {
            return Err(invalid("Insight exceeds 256 MiB"));
        }
        let mut data = Vec::new();
        file.take(remaining + 1)
            .read_to_end(&mut data)
            .map_err(invalid)?;
        remaining = remaining
            .checked_sub(data.len() as u64)
            .ok_or_else(|| invalid("Oversized Insight entry"))?;
        if name == METADATA {
            let meta: Metadata = serde_json::from_slice(&data).map_err(invalid)?;
            if meta.version != 1
                || metadata.is_some()
                || meta.monitor.len() > 3600
                || meta.energy.len() > 3600
                || meta.timeline.len() > 3600
                || meta
                    .monitor
                    .iter()
                    .any(|v| v.time_ms < 0. || v.time_ms > meta.duration_ms as f64 + 1.)
                || meta.monitor.windows(2).any(|w| w[0].time_ms > w[1].time_ms)
            {
                return Err(invalid("Invalid session metadata"));
            }
            metadata = Some(meta);
        } else {
            let report = parse(data, &ext, None, None)?;
            result = Some(if let Some(previous) = result {
                combine(previous, report)?
            } else {
                report
            });
        }
    }
    let mut report = result.unwrap_or_default();
    if let Some(meta) = metadata {
        let valid = match meta.kind {
            Kind::Realtime => !meta.monitor.is_empty(),
            Kind::Energy => !meta.energy.is_empty(),
            Kind::Network | Kind::Memory => !meta.timeline.is_empty(),
            Kind::Frame | Kind::Launch => report.kind == Some(Kind::Trace),
            Kind::NativeDwarf => report.kind == Some(Kind::NativeCpu),
            _ => report.kind == Some(meta.kind),
        };
        if !valid {
            return Err(invalid("Missing session data"));
        }
        report.kind = Some(meta.kind);
        report.duration_ms = meta.duration_ms;
        report.monitor = meta.monitor;
        report.energy = meta.energy;
        if !meta.timeline.is_empty() {
            report.timeline = meta.timeline;
        }
        if meta.kind == Kind::Memory {
            report.memory_mb = report.timeline.last().map_or(0., |p| p.value);
        }
    }
    if report.kind.is_none() {
        return Err(invalid("No compatible recording in Insight archive"));
    }
    Ok(report)
}

pub(super) fn combine(mut a: ProfileReport, mut b: ProfileReport) -> CoreResult<ProfileReport> {
    if a.spans.is_empty() {
        std::mem::swap(&mut a, &mut b)
    }
    if a.spans.is_empty() || b.flame_nodes.is_empty() || !a.flame_nodes.is_empty() {
        return Err(invalid("Expected one trace and one CPU recording"));
    }
    a.kind = Some(Kind::TraceCpu);
    a.flame_nodes = b.flame_nodes;
    a.flame_roots = b.flame_roots;
    a.hotspots = b.hotspots;
    a.artifacts.extend(b.artifacts);
    Ok(a)
}

pub(super) fn import(path: &Path) -> CoreResult<ProfileReport> {
    let ext = extension(path);
    if ext == "rawheap" {
        return rawheap::import(path);
    }
    let file = fs::File::open(path).map_err(invalid)?;
    let meta = file.metadata().map_err(invalid)?;
    if !meta.is_file() || meta.len() > LIMIT {
        return Err(invalid("Maximum profile size: 256 MiB"));
    }
    let mut data = Vec::new();
    file.take(LIMIT + 1)
        .read_to_end(&mut data)
        .map_err(invalid)?;
    if data.len() as u64 > LIMIT {
        return Err(invalid("Maximum profile size: 256 MiB"));
    }
    if ext == "insight" {
        decode_zip(data)
    } else {
        parse(data, &ext, None, None)
    }
}

pub(super) fn export(report: &ProfileReport, path: &Path) -> CoreResult<()> {
    let ext = extension(path);
    let parent = path
        .parent()
        .ok_or_else(|| invalid("No destination directory"))?;
    let mut temp = tempfile::NamedTempFile::new_in(parent).map_err(invalid)?;
    if ext == "insight" {
        let kind = report.kind.ok_or_else(|| invalid("Empty recording"))?;
        let timeline = if matches!(kind, Kind::Memory | Kind::Network) {
            report.timeline.clone()
        } else {
            vec![]
        };
        if timeline.is_empty()
            && report.artifacts.is_empty()
            && report.monitor.is_empty()
            && report.energy.is_empty()
        {
            return Err(invalid("No original recording data"));
        }
        let metadata = serde_json::to_vec(&Metadata {
            version: 1,
            kind,
            duration_ms: report.duration_ms,
            monitor: report.monitor.clone(),
            energy: report.energy.clone(),
            timeline,
        })
        .map_err(invalid)?;
        let total = report.artifacts.iter().fold(metadata.len(), |total, a| {
            total.saturating_add(a.data.len())
        });
        if total as u64 > LIMIT {
            return Err(invalid("Insight exceeds 256 MiB"));
        }
        let mut zip = zip::ZipWriter::new(temp.as_file_mut());
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        zip.start_file(METADATA, options).map_err(invalid)?;
        zip.write_all(&metadata).map_err(invalid)?;
        for artifact in &report.artifacts {
            zip.start_file(format!("recording.{}", artifact.extension), options)
                .map_err(invalid)?;
            zip.write_all(&artifact.data).map_err(invalid)?;
        }
        zip.finish().map_err(invalid)?;
    } else {
        let artifact = report
            .artifacts
            .iter()
            .find(|a| a.extension == ext)
            .ok_or_else(|| invalid("Extension does not match the recording"))?;
        if ext == "cpuprofile" || ext == "heapprofile" {
            let raw: serde_json::Value = serde_json::from_slice(&artifact.data).map_err(invalid)?;
            let data = raw
                .get("profile")
                .or_else(|| raw.pointer("/result/profile"))
                .unwrap_or(&raw);
            serde_json::to_writer(temp.as_file_mut(), data).map_err(invalid)?;
        } else {
            temp.write_all(&artifact.data).map_err(invalid)?;
        }
    }
    if temp.as_file().metadata().map_err(invalid)?.len() > LIMIT {
        return Err(invalid("Profile exceeds 256 MiB"));
    }
    temp.persist(path).map_err(invalid)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn monitor_and_cdp_round_trip_without_device_ids() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.insight");
        let r = ProfileReport {
            kind: Some(Kind::Realtime),
            device_id: "private".into(),
            monitor: vec![MonitorSample {
                fps: Some(42.),
                ..Default::default()
            }],
            ..Default::default()
        };
        export(&r, &path).unwrap();
        let reopened = import(&path).unwrap();
        assert_eq!(reopened.monitor, r.monitor);
        assert!(reopened.device_id.is_empty());
        let raw =
            br#"{"profile":{"nodes":[{"id":1,"hitCount":3,"callFrame":{"functionName":"work"}}]}}"#;
        let cpu = parse(raw.to_vec(), "cpuprofile", None, None).unwrap();
        export(&cpu, &path).unwrap();
        let report = import(&path).unwrap();
        let standalone = dir.path().join("work.cpuprofile");
        export(&report, &standalone).unwrap();
        assert_eq!(import(&standalone).unwrap().hotspots, cpu.hotspots);
        assert!(export(&report, &dir.path().join("wrong.heapsnapshot")).is_err());
        assert!(decode_zip(vec![0; 4]).is_err());
    }
}
