//! `open-deveco-profiler` 独立性能与内存分析模块。
//!
//! 支持 V8 / ArkCompiler `.cpuprofile` JSON 采样解析、热点函数耗时统计与排序、
//! 设备侧 FaultLog 摘要反解，以及基于 `Mutex` 状态机的采集会话生命周期管理。

pub mod cpuprofile;
pub mod faultlog;

use std::fs;
use std::path::Path;
use std::sync::Mutex;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use open_deveco_core::{
    CoreError, CoreResult, FaultLogSummary, ProfileHotspot, ProfileReport, ProfileSampleKind,
    ProfilerService,
};

use cpuprofile::parse_cpuprofile_json;
use faultlog::parse_faultlog_text;

#[derive(Debug, Clone)]
struct ActiveCaptureSession {
    device_id: String,
    kind: ProfileSampleKind,
    started_at: Instant,
    started_epoch_ms: u128,
    collected_hotspots: Vec<ProfileHotspot>,
    memory_mb: f64,
}

#[derive(Debug, Default)]
struct ProfilerRuntimeState {
    active: Option<ActiveCaptureSession>,
    latest_report: Option<ProfileReport>,
}

/// ArkCompiler CPU/Heap/Trace 采样解析与 FaultLog 分析服务。
#[derive(Debug, Default)]
pub struct ArkProfilerService {
    state: Mutex<ProfilerRuntimeState>,
}

/// 向后兼容旧占位类型名。
pub type PlaceholderProfilerService = ArkProfilerService;

impl ArkProfilerService {
    pub fn new() -> Self {
        Self::default()
    }

    /// 返回当前是否处于采集进行中状态。
    pub fn is_capturing(&self) -> bool {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .active
            .is_some()
    }

    /// 返回当前进行中的采集类型与设备标识（若未采集则返回 `None`）。
    pub fn active_session(&self) -> Option<(String, ProfileSampleKind)> {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .active
            .as_ref()
            .map(|s| (s.device_id.clone(), s.kind))
    }

    /// 从磁盘路径加载并解析 `.cpuprofile` 文件。
    pub fn parse_cpuprofile_file(&self, path: &Path) -> CoreResult<ProfileReport> {
        let raw = fs::read_to_string(path).map_err(|err| {
            CoreError::InvalidInput(format!(
                "failed to read cpuprofile file '{}': {err}",
                path.display()
            ))
        })?;
        self.parse_cpuprofile(&raw)
    }

    /// 将 `.cpuprofile` 采样数据关联到当前采集会话或更新为最新报告。
    pub fn ingest_cpuprofile(&self, device_id: &str, raw_json: &str) -> CoreResult<ProfileReport> {
        let mut report = self.parse_cpuprofile(raw_json)?;
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(ref mut active) = guard.active {
            active.collected_hotspots = report.hotspots.clone();
            if report.device_id.is_empty() {
                report.device_id = active.device_id.clone();
            }
        } else if !device_id.trim().is_empty() {
            report.device_id = device_id.trim().to_owned();
        }
        guard.latest_report = Some(report.clone());
        Ok(report)
    }

    /// 解析设备侧 FaultLog 摘要文本（`jscrash` / `cppcrash` / `appfreeze`）。
    pub fn parse_faultlog(&self, file_name: &str, raw: &str) -> FaultLogSummary {
        parse_faultlog_text(file_name, raw)
    }
}

impl ProfilerService for ArkProfilerService {
    fn name(&self) -> &'static str {
        "profiler-service(cpuprofile+faultlog)"
    }

    fn start_capture(&self, device_id: &str, kind: ProfileSampleKind) -> CoreResult<()> {
        let normalized_dev = {
            let trimmed = device_id.trim();
            if trimmed.is_empty() {
                "local".to_owned()
            } else {
                trimmed.to_owned()
            }
        };
        let started_epoch_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();

        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if guard.active.is_some() {
            log::warn!(
                "Replacing active profiler capture session for device='{}', kind={kind:?}",
                normalized_dev
            );
        }
        guard.active = Some(ActiveCaptureSession {
            device_id: normalized_dev.clone(),
            kind,
            started_at: Instant::now(),
            started_epoch_ms,
            collected_hotspots: Vec::new(),
            memory_mb: 0.0,
        });
        log::info!(
            "Profiler capture started: device={normalized_dev}, kind={kind:?}"
        );
        Ok(())
    }

    fn stop_capture(&self, device_id: &str) -> CoreResult<()> {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let Some(active) = guard.active.take() else {
            log::info!(
                "Profiler stop_capture called with no active session (device={device_id})"
            );
            return Ok(());
        };

        let elapsed_ms = active.started_at.elapsed().as_millis().max(1) as u64;
        let effective_dev = {
            let trimmed = device_id.trim();
            if trimmed.is_empty() {
                active.device_id
            } else {
                trimmed.to_owned()
            }
        };

        let summary = format!(
            "Captured {:?} profile on '{}' in {} ms (started_at_ms={}, hotspots={})",
            active.kind,
            effective_dev,
            elapsed_ms,
            active.started_epoch_ms,
            active.collected_hotspots.len(),
        );

        let report = ProfileReport {
            kind: Some(active.kind),
            device_id: effective_dev,
            duration_ms: elapsed_ms,
            memory_mb: active.memory_mb,
            hotspots: active.collected_hotspots,
            summary,
        };
        log::info!("Profiler capture stopped: {}", report.summary);
        guard.latest_report = Some(report);
        Ok(())
    }

    fn latest_report(&self) -> Option<ProfileReport> {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .latest_report
            .clone()
    }

    fn parse_cpuprofile(&self, raw_json: &str) -> CoreResult<ProfileReport> {
        parse_cpuprofile_json(raw_json)
    }
}

#[cfg(test)]
mod tests {
    use std::thread;
    use std::time::Duration;

    use super::*;

    #[test]
    fn parses_cpuprofile_and_sorts_hotspots_descending() {
        let raw = r#"{
          "nodes": [
            {
              "id": 1,
              "callFrame": { "functionName": "(root)", "url": "", "lineNumber": -1, "columnNumber": -1 },
              "children": [2, 3]
            },
            {
              "id": 2,
              "callFrame": { "functionName": "buildPage", "url": "entry/src/main/ets/pages/Index.ets", "lineNumber": 20, "columnNumber": 2 },
              "children": [4]
            },
            {
              "id": 3,
              "callFrame": { "functionName": "(idle)", "url": "", "lineNumber": -1, "columnNumber": -1 }
            },
            {
              "id": 4,
              "callFrame": { "functionName": "heavyCompute", "url": "entry/src/main/ets/utils/Math.ets", "lineNumber": 8, "columnNumber": 4 }
            }
          ],
          "startTime": 1000000,
          "endTime": 1100000,
          "samples": [2, 4, 4, 4, 3],
          "timeDeltas": [10000, 20000, 25000, 25000, 20000]
        }"#;

        let profiler = PlaceholderProfilerService::new();
        assert_eq!(profiler.name(), "profiler-service(cpuprofile+faultlog)");

        let report = profiler.parse_cpuprofile(raw).expect("parse cpuprofile");
        assert_eq!(report.kind, Some(ProfileSampleKind::Cpu));
        assert_eq!(report.duration_ms, 100);
        assert_eq!(report.hotspots.len(), 3);

        // heavyCompute: self=70ms, total=70ms, percent=70%
        let top = &report.hotspots[0];
        assert_eq!(top.symbol, "heavyCompute");
        assert_eq!(top.module_name, "entry/src/main/ets/utils/Math.ets");
        assert!((top.self_ms - 70.0).abs() < 1e-6);
        assert!((top.total_ms - 70.0).abs() < 1e-6);
        assert!((top.percent - 70.0).abs() < 0.01);

        // (idle): self=20ms, total=20ms, percent=20%
        let second = &report.hotspots[1];
        assert_eq!(second.symbol, "(idle)");
        assert_eq!(second.module_name, "runtime");
        assert!((second.self_ms - 20.0).abs() < 1e-6);
        assert!((second.percent - 20.0).abs() < 0.01);

        // buildPage: self=10ms, total=80ms (10ms self + 70ms heavyCompute), percent=10%
        let third = &report.hotspots[2];
        assert_eq!(third.symbol, "buildPage");
        assert_eq!(third.module_name, "entry/src/main/ets/pages/Index.ets");
        assert!((third.self_ms - 10.0).abs() < 1e-6);
        assert!((third.total_ms - 80.0).abs() < 1e-6);
        assert!((third.percent - 10.0).abs() < 0.01);
    }

    #[test]
    fn parses_cdp_wrapped_cpuprofile_and_rejects_invalid_json() {
        let wrapped = r#"{
          "profile": {
            "nodes": [
              { "id": 1, "callFrame": { "functionName": "", "url": "file:///app/worker.ts" }, "hitCount": 2 },
              { "id": 2, "callFrame": { "functionName": "decodeFrame", "url": "file:///app/worker.ts" }, "parent": 1, "hitCount": 8 }
            ],
            "startTime": 0,
            "endTime": 50000
          }
        }"#;

        let profiler = ArkProfilerService::new();
        let report = profiler.parse_cpuprofile(wrapped).expect("parse wrapped");
        assert_eq!(report.duration_ms, 50);
        assert_eq!(report.hotspots[0].symbol, "decodeFrame");
        assert_eq!(report.hotspots[0].module_name, "/app/worker.ts");
        assert!((report.hotspots[0].self_ms - 40.0).abs() < 1e-6);
        assert_eq!(report.hotspots[1].symbol, "(anonymous)");
        assert!((report.hotspots[1].total_ms - 50.0).abs() < 1e-6);

        let err = profiler
            .parse_cpuprofile("{ invalid json")
            .expect_err("malformed json should error");
        assert!(matches!(err, CoreError::InvalidInput(_)));
    }

    #[test]
    fn capture_start_stop_lifecycle_produces_latest_report() {
        let profiler = ArkProfilerService::new();
        assert!(!profiler.is_capturing());
        assert!(profiler.latest_report().is_none());

        // 未开始直接停止应幂等成功且不产生伪报告
        profiler.stop_capture("dev-0").expect("idempotent stop");
        assert!(profiler.latest_report().is_none());

        profiler
            .start_capture("emulator-5554", ProfileSampleKind::Cpu)
            .expect("start capture");
        assert!(profiler.is_capturing());
        assert_eq!(
            profiler.active_session(),
            Some(("emulator-5554".to_owned(), ProfileSampleKind::Cpu))
        );

        thread::sleep(Duration::from_millis(12));
        profiler
            .stop_capture("emulator-5554")
            .expect("stop capture");
        assert!(!profiler.is_capturing());
        assert!(profiler.active_session().is_none());

        let report = profiler.latest_report().expect("report after stop");
        assert_eq!(report.kind, Some(ProfileSampleKind::Cpu));
        assert_eq!(report.device_id, "emulator-5554");
        assert!(report.duration_ms >= 10);
        assert!(report.summary.contains("emulator-5554"));
    }

    #[test]
    fn parses_faultlog_summary() {
        let profiler = ArkProfilerService::new();
        let log_txt = "\
Timestamp:2026-12-16 14:22:10
Process name:com.opendeveco.demo
Reason:TypeError: Cannot read property 'title' of undefined
Error name:TypeError
";
        let summary = profiler.parse_faultlog("jscrash-com.opendeveco.demo-20261216", log_txt);
        assert_eq!(summary.kind, "jscrash");
        assert_eq!(summary.timestamp, "2026-12-16 14:22:10");
        assert!(summary.summary.contains("com.opendeveco.demo"));
        assert!(summary.summary.contains("TypeError"));
    }

    #[test]
    fn aggregates_recursive_and_multi_callsite_nodes_without_double_counting() {
        let raw = r#"{
          "nodes": [
            { "id": 1, "callFrame": { "functionName": "(root)", "url": "" }, "children": [2, 3] },
            { "id": 2, "callFrame": { "functionName": "fib", "url": "app.ets" }, "children": [4] },
            { "id": 3, "callFrame": { "functionName": "helper", "url": "app.ets" }, "children": [5] },
            { "id": 4, "callFrame": { "functionName": "fib", "url": "app.ets" } },
            { "id": 5, "callFrame": { "functionName": "fib", "url": "app.ets" } }
          ],
          "samples": [4, 5],
          "timeDeltas": [30000, 10000]
        }"#;

        let profiler = ArkProfilerService::new();
        let report = profiler.parse_cpuprofile(raw).expect("parse recursive profile");
        assert_eq!(report.duration_ms, 40);
        assert_eq!(report.hotspots.len(), 2);

        let fib = &report.hotspots[0];
        assert_eq!(fib.symbol, "fib");
        assert!((fib.self_ms - 40.0).abs() < 1e-6);
        // 递归调用 fib(id 2) -> fib(id 4) 单次采样不得重复累加 total_ms
        assert!((fib.total_ms - 40.0).abs() < 1e-6);
        assert!((fib.percent - 100.0).abs() < 0.01);

        let helper = &report.hotspots[1];
        assert_eq!(helper.symbol, "helper");
        assert!((helper.self_ms - 0.0).abs() < 1e-6);
        assert!((helper.total_ms - 10.0).abs() < 1e-6);
    }

    #[test]
    fn ingest_cpuprofile_during_active_capture_populates_stop_report() {
        let profiler = ArkProfilerService::new();
        profiler
            .start_capture("dev-1", ProfileSampleKind::Cpu)
            .expect("start capture");
        let raw = r#"{
          "nodes": [
            { "id": 1, "callFrame": { "functionName": "render", "url": "Index.ets" } }
          ],
          "samples": [1],
          "timeDeltas": [15000]
        }"#;
        profiler
            .ingest_cpuprofile("dev-1", raw)
            .expect("ingest cpuprofile");
        profiler.stop_capture("dev-1").expect("stop capture");

        let report = profiler.latest_report().expect("latest report");
        assert_eq!(report.device_id, "dev-1");
        assert_eq!(report.hotspots.len(), 1);
        assert_eq!(report.hotspots[0].symbol, "render");
        assert!((report.hotspots[0].self_ms - 15.0).abs() < 1e-6);
    }
}
