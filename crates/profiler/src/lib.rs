//! `open-deveco-profiler` 独立性能与内存分析模块。
//!
//! 对接设备与 ArkTS 采样服务，提供调用树、堆快照与时间轴分析，
//! 设备侧 FaultLog 摘要反解，以及基于 `Mutex` 状态机的采集会话生命周期管理。

mod allocation;
mod archive;
pub mod cpuprofile;
mod energy;
pub mod faultlog;
mod graphics;
mod heap;
mod monitor;
mod network;
mod quality;
mod rawheap;
mod streamer;
mod timeline;

mod capture;
use cpuprofile::parse_cpuprofile_json;
use faultlog::parse_faultlog_text;
use open_deveco_core::{
    CoreError, CoreResult, DapService, DeviceService, FaultLogSummary, HeapSnapshotReport,
    ProfilePoint, ProfileReport, ProfileSampleKind, ProfileTarget, ProfilerService,
};
use std::{
    fs,
    path::Path,
    sync::{Arc, Mutex},
};

#[derive(Default)]
struct ProfilerRuntimeState {
    active: Option<capture::Session>,
    monitor: Option<monitor::Monitor>,
    latest_report: Option<ProfileReport>,
}
#[derive(Default)]
pub struct ArkProfilerService {
    state: Mutex<ProfilerRuntimeState>,
    sources: Option<capture::Sources>,
    analyzing: std::sync::atomic::AtomicBool,
    plugins: Option<Arc<dyn open_deveco_core::plugin::PluginService>>,
}
impl std::fmt::Debug for ArkProfilerService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ArkProfilerService")
            .field("connected", &self.sources.is_some())
            .finish_non_exhaustive()
    }
}

/// 向后兼容旧占位类型名。
pub type PlaceholderProfilerService = ArkProfilerService;

impl ArkProfilerService {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_sources(device: Arc<dyn DeviceService>, dap: Arc<dyn DapService>) -> Self {
        Self {
            sources: Some(capture::Sources { device, dap }),
            ..Self::default()
        }
    }

    /// Attach plugin host service to execute `profiler.analyzer` plugins on reports.
    pub fn with_plugins(
        mut self,
        plugins: Arc<dyn open_deveco_core::plugin::PluginService>,
    ) -> Self {
        self.plugins = Some(plugins);
        self
    }

    fn enrich_report_with_plugins(&self, report: &mut ProfileReport) {
        let Some(plugins) = &self.plugins else {
            return;
        };
        let extra = open_deveco_core::plugin::run_profiler_analyzers(plugins, report);
        for analysis in extra {
            report
                .plugin_analyses
                .retain(|existing| existing.analyzer_id != analysis.analyzer_id);
            report.plugin_analyses.push(analysis);
        }
    }

    /// 返回当前是否处于采集进行中状态。
    pub fn is_capturing(&self) -> bool {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.active.is_some() || state.monitor.is_some()
    }

    /// 返回当前进行中的采集类型与设备标识（若未采集则返回 `None`）。
    pub fn active_session(&self) -> Option<(String, ProfileSampleKind)> {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state
            .active
            .as_ref()
            .map(|s| (s.target.device_id.clone(), s.target.kind))
            .or_else(|| {
                state
                    .monitor
                    .as_ref()
                    .map(|m| (m.id.clone(), ProfileSampleKind::Realtime))
            })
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
        let mut report = archive::parse(raw_json.as_bytes().to_vec(), "cpuprofile", None, None)?;
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(ref mut active) = guard.active {
            report.device_id = active.target.device_id.clone();
            active.ingest(report.clone())?;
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
    fn quality_history(
        &self,
        project: &Path,
    ) -> CoreResult<Vec<open_deveco_core::AppQualityReport>> {
        quality::history::load(project)
    }
    fn save_quality_report(
        &self,
        project: &Path,
        report: &open_deveco_core::AppQualityReport,
    ) -> CoreResult<()> {
        quality::history::save(project, report)
    }
    fn analyze_quality(
        &self,
        request: &open_deveco_core::AppQualityRequest,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> CoreResult<open_deveco_core::AppQualityReport> {
        if self
            .analyzing
            .swap(true, std::sync::atomic::Ordering::AcqRel)
        {
            return Err(CoreError::InvalidInput("AppAnalyzer already active".into()));
        }
        let result = if self.is_capturing() {
            Err(CoreError::InvalidInput(
                "A recording is already active".into(),
            ))
        } else {
            quality::analyze(
                self.sources.as_ref().map(|s| s.device.as_ref()),
                request,
                cancel,
            )
        };
        self.analyzing
            .store(false, std::sync::atomic::Ordering::Release);
        result
    }
    fn analyze_quality_with_progress(
        &self,
        request: &open_deveco_core::AppQualityRequest,
        cancel: &std::sync::atomic::AtomicBool,
        progress: &(dyn Fn(open_deveco_core::QualityStage) + Send + Sync),
    ) -> CoreResult<open_deveco_core::AppQualityReport> {
        if self
            .analyzing
            .swap(true, std::sync::atomic::Ordering::AcqRel)
        {
            return Err(CoreError::InvalidInput("AppAnalyzer already active".into()));
        }
        let result = if self.is_capturing() {
            Err(CoreError::InvalidInput(
                "A recording is already active".into(),
            ))
        } else {
            quality::analyze_with_progress(
                self.sources.as_ref().map(|s| s.device.as_ref()),
                request,
                cancel,
                progress,
            )
        };
        self.analyzing
            .store(false, std::sync::atomic::Ordering::Release);
        result
    }
    fn capture_graphics(
        &self,
        id: &str,
        bundle: &str,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> CoreResult<open_deveco_core::GraphicsFrameCapture> {
        let sources = self
            .sources
            .as_ref()
            .ok_or(CoreError::NotImplemented("device"))?;
        graphics::capture(sources.device.as_ref(), id, bundle, cancel)
    }
    fn overdraw(
        &self,
        frame: &open_deveco_core::GraphicsFrameCapture,
        count: usize,
    ) -> Vec<open_deveco_core::OverdrawRegion> {
        graphics::overdraw(frame, count)
    }
    fn capture_graphics_profiler(
        &self,
        id: &str,
        bundle: &str,
        settings: &open_deveco_core::GraphicsProfilerPreferences,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> CoreResult<Vec<open_deveco_core::GraphicsFrameCapture>> {
        let sources = self
            .sources
            .as_ref()
            .ok_or(CoreError::NotImplemented("device"))?;
        graphics::capture_frames(sources.device.as_ref(), id, bundle, settings, cancel)
    }
    fn render_quality_report(
        &self,
        report: &open_deveco_core::AppQualityReport,
        format: open_deveco_core::QualityFormat,
    ) -> CoreResult<String> {
        quality::report::render(report, format)
    }
    fn inspect_ark_network(
        &self,
        id: &str,
        bundle: &str,
        pid: Option<u32>,
        cancel: Arc<std::sync::atomic::AtomicBool>,
    ) -> CoreResult<Arc<dyn open_deveco_core::NetworkCapture>> {
        let sources = self
            .sources
            .as_ref()
            .ok_or(CoreError::NotImplemented("network source"))?;
        let transport = sources
            .dap
            .subscribe_network(id, bundle, pid, cancel.clone())?;
        network::inspector::capture(transport, cancel)
    }
    fn inspect_network(
        &self,
        id: &str,
        bundle: &str,
    ) -> CoreResult<Arc<dyn open_deveco_core::NetworkCapture>> {
        let sources = self
            .sources
            .as_ref()
            .ok_or(CoreError::NotImplemented("network source"))?;
        Ok(Arc::new(network::Capture(
            sources.device.network_log(id, bundle)?,
        )))
    }
    fn name(&self) -> &'static str {
        "profiler-service(cpuprofile+faultlog)"
    }

    fn start_target(&self, target: ProfileTarget) -> CoreResult<()> {
        let mut state = self.state.lock().unwrap();
        if target.kind == ProfileSampleKind::Realtime {
            if state.monitor.is_some() || self.analyzing.load(std::sync::atomic::Ordering::Acquire)
            {
                return Err(CoreError::InvalidInput(
                    "Realtime Monitor already active".into(),
                ));
            }
            let sources = self
                .sources
                .as_ref()
                .ok_or(CoreError::NotImplemented("device"))?;
            state.monitor = Some(monitor::Monitor::start(sources.device.clone(), target)?);
            return Ok(());
        }
        if state.active.is_some() || self.analyzing.load(std::sync::atomic::Ordering::Acquire) {
            return Err(CoreError::InvalidInput(
                "A recording is already active".into(),
            ));
        }
        state.active = Some(capture::Session::begin(target, self.sources.as_ref())?);
        Ok(())
    }
    fn start_capture(&self, device_id: &str, kind: ProfileSampleKind) -> CoreResult<()> {
        self.start_target(ProfileTarget {
            device_id: device_id.to_owned(),
            pid: None,
            bundle_name: String::new(),
            kind,
        })
    }
    fn stop_capture(&self, device_id: &str) -> CoreResult<()> {
        let mut state = self.state.lock().unwrap();
        if state
            .active
            .as_ref()
            .is_some_and(|s| !device_id.is_empty() && s.target.device_id != device_id)
        {
            return Err(CoreError::InvalidInput(
                "Recording belongs to another device".into(),
            ));
        }
        if let Some(active) = state.active.take() {
            let mut report = active.finish()?;
            self.enrich_report_with_plugins(&mut report);
            state.latest_report = Some(report);
        } else if let Some(monitor) = state.monitor.as_ref() {
            if !device_id.is_empty() && device_id != monitor.id {
                return Err(CoreError::InvalidInput(
                    "Recording belongs to another device".into(),
                ));
            }
            let mut report = state.monitor.take().unwrap().finish()?;
            self.enrich_report_with_plugins(&mut report);
            state.latest_report = Some(report);
        }
        Ok(())
    }
    fn cancel_recording(&self) {
        let session = self.state.lock().unwrap().active.take();
        drop(session);
    }
    fn cancel_capture(&self) {
        let (session, monitor) = {
            let mut state = self.state.lock().unwrap();
            (state.active.take(), state.monitor.take())
        };
        drop(session);
        drop(monitor);
    }
    fn live_energy(&self) -> Vec<open_deveco_core::energy::EnergySample> {
        self.state
            .lock()
            .unwrap()
            .active
            .as_ref()
            .map(capture::Session::energy)
            .unwrap_or_default()
    }
    fn live_timeline(&self) -> Vec<ProfilePoint> {
        self.state
            .lock()
            .unwrap()
            .active
            .as_ref()
            .map(capture::Session::timeline)
            .unwrap_or_default()
    }
    fn live_monitor(&self) -> Vec<open_deveco_core::MonitorSample> {
        self.state
            .try_lock()
            .ok()
            .and_then(|s| s.monitor.as_ref().map(monitor::Monitor::live))
            .unwrap_or_default()
    }
    fn stop_monitor(&self) -> CoreResult<ProfileReport> {
        let monitor = self
            .state
            .lock()
            .unwrap()
            .monitor
            .take()
            .ok_or_else(|| CoreError::InvalidInput("No active monitor".into()))?;
        let mut report = monitor.finish()?;
        self.enrich_report_with_plugins(&mut report);
        Ok(report)
    }
    fn export_profile(&self, report: &ProfileReport, path: &Path) -> CoreResult<()> {
        archive::export(report, path)
    }
    fn import_profile(&self, path: &Path) -> CoreResult<ProfileReport> {
        archive::import(path)
    }
    fn symbolize_profile(
        &self,
        report: &mut ProfileReport,
        root: &Path,
        tools: &open_deveco_core::ToolchainSettings,
        options: &open_deveco_core::FaultLogOptions,
    ) -> CoreResult<()> {
        faultlog::profile(report, root, tools, options)
    }
    fn compare_heap(
        &self,
        before: &HeapSnapshotReport,
        after: &HeapSnapshotReport,
    ) -> CoreResult<HeapSnapshotReport> {
        Ok(heap::compare(before, after))
    }
    fn latest_report(&self) -> Option<ProfileReport> {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .latest_report
            .clone()
    }

    fn parse_cpuprofile(&self, raw_json: &str) -> CoreResult<ProfileReport> {
        let mut report = parse_cpuprofile_json(raw_json)?;
        self.enrich_report_with_plugins(&mut report);
        Ok(report)
    }
    fn symbolicate_cloud_fault(
        &self,
        fault: &open_deveco_core::cloud::Fault,
        root: &Path,
        archive: Option<&Path>,
        tools: &open_deveco_core::ToolchainSettings,
        cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> CoreResult<open_deveco_core::SymbolicatedFaultLog> {
        faultlog::cloud(fault, root, archive, tools, cancel)
    }

    fn symbolicate_faultlog_with_options(
        &self,
        raw: &str,
        root: &Path,
        tc: &open_deveco_core::ToolchainSettings,
        options: &open_deveco_core::FaultLogOptions,
    ) -> CoreResult<open_deveco_core::SymbolicatedFaultLog> {
        faultlog::symbolicate(raw, root, tc, options)
    }

    fn plugin_profiler_analyzers(&self) -> Vec<open_deveco_core::plugin::ProfilerAnalyzerSpec> {
        let Some(plugins) = &self.plugins else {
            return Vec::new();
        };
        open_deveco_core::plugin::profiler_analyzers(&plugins.catalog())
    }

    fn analyze_with_plugins(
        &self,
        report: &mut ProfileReport,
    ) -> CoreResult<Vec<open_deveco_core::plugin::PluginProfilerAnalysis>> {
        self.enrich_report_with_plugins(report);
        Ok(report.plugin_analyses.clone())
    }
}

#[cfg(test)]
mod tests {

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
    fn offline_capture_requires_data_and_does_not_overwrite_an_active_session() {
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

        assert!(
            profiler
                .start_capture("another", ProfileSampleKind::Cpu)
                .is_err()
        );
        assert!(profiler.stop_capture("another").is_err());
        assert!(profiler.is_capturing());
        assert!(profiler.stop_capture("emulator-5554").is_err());
        assert!(!profiler.is_capturing());
        assert!(profiler.latest_report().is_none());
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
        let report = profiler
            .parse_cpuprofile(raw)
            .expect("parse recursive profile");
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

    #[test]
    fn cpuprofile_runs_attached_plugin_profiler_analyzers() {
        use open_deveco_core::plugin::{
            Catalog, Extension, POINT_PROFILER_ANALYZER, PluginInfo, PluginService, Request,
            Response,
        };
        struct ProfPlugins(Catalog);
        impl PluginService for ProfPlugins {
            fn catalog(&self) -> Arc<Catalog> {
                Arc::new(self.0.clone())
            }
            fn invoke(&self, _request: Request) -> Result<Response, String> {
                Ok(Response {
                    data: serde_json::json!({
                        "summary": "Found hotspot render()",
                        "points": [{"elapsed_ms": 15, "label": "render", "value": 15.0}],
                        "findings": [{"severity": "warning", "title": "Hot build", "detail": "render took 15ms"}]
                    }),
                    ..Default::default()
                })
            }
        }
        let profiler = ArkProfilerService::new().with_plugins(Arc::new(ProfPlugins(Catalog {
            generation: 1,
            plugins: vec![PluginInfo {
                id: "prof.plug".into(),
                enabled: true,
                permissions: vec!["extension.profiler.analyzer".into()],
                ..Default::default()
            }],
            extensions: vec![Extension {
                id: "prof.plug.cpu".into(),
                plugin_id: "prof.plug".into(),
                point: POINT_PROFILER_ANALYZER.into(),
                version: 1,
                executable: true,
                config: serde_json::json!({"title": "Hotspot Lint", "lane_title": "Plugin Lane"}),
            }],
            ..Default::default()
        })));
        let raw = r#"{
          "nodes": [{ "id": 1, "callFrame": { "functionName": "render", "url": "Index.ets" } }],
          "samples": [1],
          "timeDeltas": [15000]
        }"#;
        let report = profiler.parse_cpuprofile(raw).expect("parse cpuprofile");
        assert_eq!(report.plugin_analyses.len(), 1);
        assert_eq!(report.plugin_analyses[0].lane_name, "Plugin Lane");
        assert_eq!(report.plugin_analyses[0].findings[0].title, "Hot build");
    }
}
