//! `open-deveco-profiler` 独立性能与内存分析占位模块（`PLACEHOLDER-07`）。
//!
//! 预留 CPU / Heap / Trace 采样采集与解析接口，供 GPUI 面板消费数据。

use open_deveco_core::{CoreError, CoreResult, ProfileSampleKind, ProfilerService};

/// Profiler 占位实现。
#[derive(Debug, Default)]
pub struct PlaceholderProfilerService;

impl PlaceholderProfilerService {
    pub fn new() -> Self {
        Self
    }
}

impl ProfilerService for PlaceholderProfilerService {
    fn name(&self) -> &'static str {
        "profiler-service(placeholder)"
    }

    fn start_capture(&self, device_id: &str, kind: ProfileSampleKind) -> CoreResult<()> {
        log::warn!(
            "Profiler start_capture unavailable (placeholder): device={device_id}, kind={kind:?}"
        );
        Err(CoreError::NotImplemented("profiler capture pipeline"))
    }

    fn stop_capture(&self, device_id: &str) -> CoreResult<()> {
        log::info!("Profiler stop_capture (placeholder): device={device_id}");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profiler_placeholder_returns_not_implemented_on_capture() {
        let profiler = PlaceholderProfilerService::new();
        let err = profiler
            .start_capture("dev-0", ProfileSampleKind::Cpu)
            .expect_err("stub capture should return NotImplemented");
        assert!(matches!(err, CoreError::NotImplemented(_)));
    }
}
