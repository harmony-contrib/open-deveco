//! DevEco's trace_streamer is an external tool, never linked or redistributed.
//! Only read its bounded temporary database, not SQL supplied by a recording.
use crate::timeline;
use open_deveco_core::{
    AllocationSite, CoreError, CoreResult, FrameMetric, LaunchStage, ProfilePoint, ProfileReport,
    ProfileSampleKind as Kind, TraceSpan,
};
use rusqlite::{Connection, OpenFlags};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

fn invalid(e: impl std::fmt::Display) -> CoreError {
    CoreError::InvalidInput(format!("Trace: {e}"))
}
fn binary(perfetto: bool) -> CoreResult<PathBuf> {
    let name = if perfetto {
        "trace_processor_shell"
    } else {
        "trace_streamer"
    };
    let exe = format!("{name}{}", env::consts::EXE_SUFFIX);
    let mut paths = Vec::new();
    let key = if perfetto {
        "OPEN_DEVECO_TRACE_PROCESSOR"
    } else {
        "OPEN_DEVECO_TRACE_STREAMER"
    };
    if let Some(path) = env::var_os(key) {
        paths.push(PathBuf::from(path));
    }
    if !perfetto {
        for var in ["OHOS_SDK_HOME", "DEVECO_SDK_HOME", "DEVECO_STUDIO_HOME"] {
            if let Some(root) = env::var_os(var) {
                for parent in Path::new(&root).ancestors().take(5) {
                    paths.push(parent.join("tools/profiler/dic_server").join(&exe));
                }
            }
        }
    }
    if let Some(path) = env::var_os("PATH") {
        paths.extend(env::split_paths(&path).map(|p| p.join(&exe)))
    }
    paths
        .into_iter()
        .find(|p| p.is_absolute() && p.is_file())
        .ok_or_else(|| {
            invalid(format!(
                "Missing {name}. Set {key} to its absolute executable path."
            ))
        })
}

pub(super) fn decode(data: &[u8], perfetto: bool) -> CoreResult<ProfileReport> {
    let dir = tempfile::tempdir().map_err(invalid)?;
    let input = dir.path().join(if perfetto {
        "sample.perfetto-trace"
    } else {
        "sample.htrace"
    });
    let out = dir.path().join("result.db");
    fs::write(&input, data).map_err(invalid)?;
    let bin = binary(perfetto)?;
    #[cfg(target_os = "macos")]
    if let Some(lib) = bin.parent().map(|p| p.join("lib")).filter(|p| p.is_dir()) {
        std::os::unix::fs::symlink(lib, dir.path().join("lib")).map_err(invalid)?;
    }
    let mut command = Command::new(bin);
    if perfetto {
        command
            .args(["export", "sqlite", "-o"])
            .arg(&out)
            .arg(&input);
    } else {
        command.arg(&input).arg("-e").arg(&out);
    }
    let mut child = command
        .current_dir(dir.path())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(invalid)?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(status)) => return Err(invalid(status)),
            Ok(None)
                if start.elapsed() < Duration::from_secs(90)
                    && fs::metadata(&out).is_ok_and(|m| m.len() <= 1024 * 1024 * 1024) =>
            {
                std::thread::sleep(Duration::from_millis(50))
            }
            Ok(None) if !out.exists() && start.elapsed() < Duration::from_secs(90) => {
                std::thread::sleep(Duration::from_millis(50))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(invalid("Converter failed or exceeded 90 seconds / 1 GiB"));
            }
        }
    }
    if fs::metadata(&out).map_err(invalid)?.len() > 1024 * 1024 * 1024 {
        return Err(invalid("Converted database exceeds 1 GiB"));
    }
    let db = Connection::open_with_flags(out, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(invalid)?;
    db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA query_only=ON;")
        .map_err(invalid)?;
    extract(&db, perfetto)
}

fn extract(db: &Connection, perfetto: bool) -> CoreResult<ProfileReport> {
    let mut r = ProfileReport {
        kind: Some(Kind::Trace),
        ..Default::default()
    };
    if !perfetto && db.table_exists(None, "native_hook").map_err(invalid)? {
        let mut events=db.prepare("SELECT callchain_id,event_type,count(*),sum(heap_size) FROM native_hook WHERE heap_size>0 AND lower(event_type) IN ('alloc','malloc','mmap') GROUP BY callchain_id,event_type ORDER BY sum(heap_size) DESC LIMIT 10000").map_err(invalid)?;
        let mut frames=db.prepare("SELECT coalesce(d.data,cast(f.ip AS TEXT)),file.data FROM native_hook_frame f LEFT JOIN data_dict d ON d.id=f.symbol_id LEFT JOIN data_dict file ON file.id=f.file_id WHERE f.callchain_id=?1 ORDER BY f.depth LIMIT 128").map_err(invalid)?;
        let mut rows = events.query([]).map_err(invalid)?;
        while let Some(row) = rows.next().map_err(invalid)? {
            let id: i64 = row.get(0).map_err(invalid)?;
            let mut stack = vec![row.get::<_, String>(1).map_err(invalid)?];
            stack.extend(
                frames
                    .query_map([id], |f| {
                        let symbol: String = f.get(0)?;
                        let file: Option<String> = f.get(1)?;
                        Ok(format!("{symbol} · {}", file.unwrap_or_default()))
                    })
                    .map_err(invalid)?
                    .collect::<rusqlite::Result<Vec<_>>>()
                    .map_err(invalid)?,
            );
            r.allocations.push(AllocationSite {
                stack,
                count: u64::try_from(row.get::<_, i64>(2).map_err(invalid)?).map_err(invalid)?,
                bytes: u64::try_from(row.get::<_, i64>(3).map_err(invalid)?).map_err(invalid)?,
            });
        }
        if !r.allocations.is_empty() {
            r.kind = Some(Kind::NativeAllocation);
        }
    }
    let sql = if perfetto {
        "SELECT s.ts,s.dur,s.depth,s.name,t.tid,t.name,p.pid,p.name FROM slice s JOIN thread_track k ON k.id=s.track_id JOIN thread t ON t.utid=k.utid LEFT JOIN process p ON p.upid=t.upid WHERE s.dur>=0 AND s.name IS NOT NULL ORDER BY s.ts LIMIT 250001"
    } else {
        "SELECT s.ts,s.dur,s.depth,s.name,t.tid,t.name,p.pid,p.name FROM callstack s JOIN thread t ON t.itid=s.callid LEFT JOIN process p ON p.ipid=t.ipid WHERE s.dur>=0 AND s.name IS NOT NULL ORDER BY s.ts LIMIT 250001"
    };
    let mut stmt = db.prepare(sql).map_err(invalid)?;
    let mut rows = stmt.query([]).map_err(invalid)?;
    let mut origin = None;
    while let Some(row) = rows.next().map_err(invalid)? {
        if r.spans.len() >= 250_000 {
            return Err(invalid("Too many trace slices"));
        }
        let ts: i64 = row.get(0).map_err(invalid)?;
        let start_ms = ts.saturating_sub(*origin.get_or_insert(ts)) as f64 / 1e6;
        let duration_ms = row.get::<_, f64>(1).map_err(invalid)? / 1e6;
        let name: String = row.get(3).map_err(invalid)?;
        let thread = row
            .get::<_, Option<String>>(5)
            .map_err(invalid)?
            .unwrap_or_default();
        let process = row
            .get::<_, Option<String>>(7)
            .map_err(invalid)?
            .unwrap_or_default();
        let render_service = process == "render_service"
            || thread == "render_service"
            || thread.starts_with("RSMainThread");
        r.duration_ms = r.duration_ms.max((start_ms + duration_ms).ceil() as u64);
        if timeline::rendering(&name.to_ascii_lowercase()) {
            r.frames.push(FrameMetric {
                start_ms,
                duration_ms,
                name: name.clone(),
            });
            r.timeline.push(ProfilePoint {
                time_ms: start_ms,
                value: duration_ms,
            });
        }
        if timeline::stage(&name.to_ascii_lowercase()) {
            r.launch.push(LaunchStage {
                start_ms,
                duration_ms,
                name: name.clone(),
            });
        }
        r.spans.push(TraceSpan {
            pid: row.get(6).map_err(invalid)?,
            tid: row.get(4).map_err(invalid)?,
            depth: row.get(2).map_err(invalid)?,
            thread,
            vsync: timeline::vsync_id(&name),
            name,
            start_ms,
            duration_ms,
            render_service,
        });
    }
    if r.spans.is_empty() && r.allocations.is_empty() {
        return Err(invalid("No thread slices or native allocations"));
    }
    Ok(r)
}

#[test]
fn joins_threads_with_processes_using_internal_ids() {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch("CREATE TABLE thread(itid,tid,ipid,name);CREATE TABLE process(ipid,pid,name);CREATE TABLE callstack(ts,dur,depth,name,callid);
    INSERT INTO process VALUES(2,450,'render_service');INSERT INTO thread VALUES(5,455,2,'RSMainThread');
    INSERT INTO callstack VALUES(50000000,20000000,3,'RenderFrame vsyncId=42',5);").unwrap();
    let r = extract(&db, false).unwrap();
    let s = &r.spans[0];
    assert_eq!(
        (s.pid, s.tid, s.vsync, s.depth),
        (Some(450), 455, Some(42), 3)
    );
    assert!(s.render_service);
    assert_eq!(r.duration_ms, 20);
}
