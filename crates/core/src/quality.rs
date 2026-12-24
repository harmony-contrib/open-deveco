//! Local AppAnalyzer sessions. Screens and device identifiers never enter exports.
use crate::{LaunchConfig, UiInspectorSnapshot, UiRect};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Deserialize, Serialize)]
pub enum AppAnalyzerCategory {
    Ux,
    Performance,
    Stability,
    Compliance,
    Compatibility,
    Security,
}

impl AppAnalyzerCategory {
    /// Stable display order shared by the dashboard and exports.
    pub const ALL: [Self; 6] = [
        Self::Ux,
        Self::Performance,
        Self::Stability,
        Self::Compliance,
        Self::Compatibility,
        Self::Security,
    ];

    /// Stable wire name used by external cloud testing providers.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ux => "ux",
            Self::Performance => "performance",
            Self::Stability => "stability",
            Self::Compliance => "compliance",
            Self::Compatibility => "compatibility",
            Self::Security => "security",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, Default)]
pub enum QualityMode {
    #[default]
    Automatic,
    Manual,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub enum QualityRule {
    Touch,
    Overlap,
    Clipping,
    Accessibility,
    Contrast,
    Stretch,
    ColdStartMs,
    JankPercent,
    MainThreadMs,
    DecodedImageMiB,
    BackgroundLockMs,
    FrequentTimer,
    FrequentLocation,
    MemoryGrowthMiB,
    JsCrash,
    NativeCrash,
    Freeze,
    PackageMiB,
    Compression,
    Obfuscation,
    Debuggable,
    PermissionReason,
    DeviceTypes,
    FoldableLayout,
    ApiRange,
    UnprotectedAbilities,
    UnprotectedExtensions,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Deserialize, Serialize)]
pub enum QualityOutcome {
    Pass,
    Warning,
    Fail,
    Unavailable,
}

/// Ordered stages reported while an AppAnalyzer session runs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub enum QualityStage {
    /// Validate the target and prepare the device or local package.
    #[default]
    InstallCheck,
    /// Exercise the application or inspect its package contents.
    ScenarioRun,
    /// Aggregate evidence into checks and the final score.
    DataAggregation,
}

impl QualityStage {
    pub const ALL: [Self; 3] = [Self::InstallCheck, Self::ScenarioRun, Self::DataAggregation];

    pub fn index(self) -> usize {
        match self {
            Self::InstallCheck => 0,
            Self::ScenarioRun => 1,
            Self::DataAggregation => 2,
        }
    }

    pub fn from_index(index: u8) -> Self {
        match index {
            0 => Self::InstallCheck,
            1 => Self::ScenarioRun,
            _ => Self::DataAggregation,
        }
    }
}

/// Inclusive upper bounds for pass and warning. Crash limits are always zero.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
pub struct BenchmarkThreshold {
    pub rule: QualityRule,
    pub pass_max: f64,
    pub warn_max: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct QualitySettings {
    pub mode: QualityMode,
    pub categories: Vec<AppAnalyzerCategory>,
    pub thresholds: Vec<BenchmarkThreshold>,
    pub frame_budget_ms: f64,
    pub manual_seconds: u32,
    pub swipes: u32,
    /// Physical pixels per vp, or None to ask the device.
    pub density: Option<f64>,
}

impl Default for QualitySettings {
    fn default() -> Self {
        use AppAnalyzerCategory::*;
        use QualityRule::*;
        Self {
            mode: QualityMode::Automatic,
            categories: vec![
                Ux,
                Performance,
                Stability,
                Compliance,
                Compatibility,
                Security,
            ],
            thresholds: [
                (ColdStartMs, 1500., 2500.),
                (JankPercent, 5., 10.),
                (MainThreadMs, 100., 250.),
                (DecodedImageMiB, 16., 32.),
                (BackgroundLockMs, 5000., 30000.),
                (MemoryGrowthMiB, 20., 50.),
                (PackageMiB, 100., 200.),
            ]
            .into_iter()
            .map(|(rule, pass_max, warn_max)| BenchmarkThreshold {
                rule,
                pass_max,
                warn_max,
            })
            .collect(),
            frame_budget_ms: 1000. / 60.,
            manual_seconds: 15,
            swipes: 2,
            density: None,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct AppQualityRequest {
    pub launch: LaunchConfig,
    pub product: String,
    pub build_mode: String,
    pub project_root: PathBuf,
    pub module_root: PathBuf,
    pub package: Option<PathBuf>,
    pub settings: QualitySettings,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct QualitySource {
    /// Verified project-relative path, one-based coordinates.
    pub path: PathBuf,
    pub line: usize,
    pub column: usize,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct UxViolation {
    pub rule: QualityRule,
    pub page: usize,
    pub node: usize,
    pub component: String,
    pub rect: UiRect,
    pub source: Option<QualitySource>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct QualityCheck {
    pub category: AppAnalyzerCategory,
    pub threshold: BenchmarkThreshold,
    pub value: Option<f64>,
    pub outcome: QualityOutcome,
    pub source: Option<QualitySource>,
}

/// Fractions in `0.0..=1.0` for a measured value against its pass/warning limits.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct QualityThresholdScale {
    pub value: f32,
    pub pass: f32,
    pub warn: f32,
}

impl QualityCheck {
    /// Scale a reading so the dashboard can draw the measured value beside
    /// its pass and warning thresholds. Values above the warning limit extend
    /// the axis to keep both the reading and its thresholds visible.
    pub fn threshold_scale(&self) -> Option<QualityThresholdScale> {
        let value = self.value.filter(|v| v.is_finite() && *v >= 0.)?;
        let max = value
            .max(self.threshold.pass_max)
            .max(self.threshold.warn_max)
            .max(1e-9);
        let ratio = |v: f64| (v.max(0.) / max).clamp(0., 1.) as f32;
        Some(QualityThresholdScale {
            value: ratio(value),
            pass: ratio(self.threshold.pass_max),
            warn: ratio(self.threshold.warn_max),
        })
    }
}

/// Per-category scorecard derived from the checked rules.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct QualityCategorySummary {
    pub category: AppAnalyzerCategory,
    pub score: Option<u8>,
    pub outcome: QualityOutcome,
    pub passed: usize,
    pub warnings: usize,
    pub failed: usize,
    pub unavailable: usize,
}

impl QualityCategorySummary {
    pub fn total(&self) -> usize {
        self.passed + self.warnings + self.failed + self.unavailable
    }

    /// Share of measured checks that passed, ignoring unavailable checks.
    pub fn pass_rate(&self) -> Option<f32> {
        let measured = self.passed + self.warnings + self.failed;
        (measured > 0).then(|| self.passed as f32 / measured as f32)
    }
}

/// A run's category cards. Categories without checks remain visible with an
/// unavailable outcome so the dashboard always shows the full scorecard.
pub fn category_summaries(checks: &[QualityCheck]) -> Vec<QualityCategorySummary> {
    AppAnalyzerCategory::ALL
        .into_iter()
        .map(|category| {
            let mut points = 0u32;
            let mut measured = 0u32;
            let mut passed = 0usize;
            let mut warnings = 0usize;
            let mut failed = 0usize;
            let mut unavailable = 0usize;
            for check in checks.iter().filter(|c| c.category == category) {
                match check.outcome {
                    QualityOutcome::Pass => {
                        points += 100;
                        measured += 1;
                        passed += 1;
                    }
                    QualityOutcome::Warning => {
                        points += 50;
                        measured += 1;
                        warnings += 1;
                    }
                    QualityOutcome::Fail => {
                        measured += 1;
                        failed += 1;
                    }
                    QualityOutcome::Unavailable => unavailable += 1,
                }
            }
            let outcome = if failed > 0 {
                QualityOutcome::Fail
            } else if warnings > 0 {
                QualityOutcome::Warning
            } else if passed > 0 {
                QualityOutcome::Pass
            } else {
                QualityOutcome::Unavailable
            };
            QualityCategorySummary {
                category,
                score: (measured > 0).then(|| (points / measured) as u8),
                outcome,
                passed,
                warnings,
                failed,
                unavailable,
            }
        })
        .collect()
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct AppQualityReport {
    #[serde(default)]
    pub recorded_ms: i64,
    pub bundle: String,
    pub product: String,
    pub build_mode: String,
    pub mode: QualityMode,
    pub frame_budget_ms: f64,
    pub score: Option<u8>,
    pub outcome: Option<QualityOutcome>,
    pub checks: Vec<QualityCheck>,
    pub violations: Vec<UxViolation>,
    #[serde(skip)]
    pub pages: Vec<UiInspectorSnapshot>,
}

impl AppQualityReport {
    /// Six category cards with pass/warning/fail counts and scores using the
    /// same 100/50/0 point scale as the overall score.
    pub fn category_summaries(&self) -> Vec<QualityCategorySummary> {
        category_summaries(&self.checks)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QualityFormat {
    Json,
    Markdown,
    Html,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GraphicsStep {
    pub name: String,
    pub depth: usize,
    pub rect: UiRect,
    pub duration_ms: Option<f64>,
    pub texture_bytes: Option<u64>,
    pub framebuffer_bytes: Option<u64>,
    pub start_ms: Option<f64>,
    pub shader: Option<String>,
    pub pipeline: Option<String>,
    pub vertex_count: Option<u32>,
    pub triangle_count: Option<u32>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OverdrawRegion {
    pub rect: UiRect,
    pub layers: u8,
}

/// Graphics Profiler render-pass grouping. Existing AppAnalyzer captures
/// receive passes from the same parser so both views describe the same frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum GraphicsPassKind {
    Render,
    Offscreen,
    Ui,
    Layout,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GraphicsDrawCall {
    pub name: String,
    pub depth: usize,
    pub rect: Option<UiRect>,
    pub duration_ms: Option<f64>,
    pub texture_bytes: Option<u64>,
    pub framebuffer_bytes: Option<u64>,
    pub shader: Option<String>,
    pub pipeline: Option<String>,
    pub vertex_count: Option<u32>,
    pub triangle_count: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GraphicsRenderPass {
    pub name: String,
    pub kind: Option<GraphicsPassKind>,
    pub rect: Option<UiRect>,
    pub start_ms: Option<f64>,
    pub duration_ms: Option<f64>,
    pub draw_calls: Vec<GraphicsDrawCall>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum GraphicsResourceKind {
    Texture,
    Shader,
    Framebuffer,
}

impl GraphicsResourceKind {
    pub const ALL: [Self; 3] = [Self::Texture, Self::Shader, Self::Framebuffer];
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GraphicsResource {
    pub kind: Option<GraphicsResourceKind>,
    pub name: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub format: Option<String>,
    pub bytes: Option<u64>,
    /// Device-pixel region for a texture or framebuffer preview overlay.
    pub rect: Option<UiRect>,
    /// Pipeline stage, attachment or format detail reported by the device.
    pub detail: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum GraphicsCounterKind {
    FrameTime,
    GpuTime,
    GpuPower,
    DrawCalls,
    Triangles,
    Vertices,
    TextureMemory,
    FramebufferMemory,
}

impl GraphicsCounterKind {
    pub const ALL: [Self; 8] = [
        Self::FrameTime,
        Self::GpuTime,
        Self::GpuPower,
        Self::DrawCalls,
        Self::Triangles,
        Self::Vertices,
        Self::TextureMemory,
        Self::FramebufferMemory,
    ];
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GraphicsCounter {
    pub kind: Option<GraphicsCounterKind>,
    pub unit: String,
    pub value: Option<f64>,
    /// Optional target budget, for example 16.6 ms at 60 Hz.
    pub budget: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GraphicsFrameCapture {
    pub snapshot: UiInspectorSnapshot,
    /// True when only layout bounds are available, without RenderService data.
    pub layout_only: bool,
    pub steps: Vec<GraphicsStep>,
    pub frame_index: u32,
    pub captured_at_ms: u64,
    pub frame_time_ms: Option<f64>,
    pub gpu_time_ms: Option<f64>,
    pub gpu_power_mw: Option<f64>,
    /// Set only when Verify Buffer Access ran and every parsed rectangle fit.
    pub buffer_access_ok: Option<bool>,
    pub render_passes: Vec<GraphicsRenderPass>,
    pub draw_calls: Vec<GraphicsDrawCall>,
    pub resources: Vec<GraphicsResource>,
    pub counters: Vec<GraphicsCounter>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(category: AppAnalyzerCategory, outcome: QualityOutcome, value: f64) -> QualityCheck {
        QualityCheck {
            category,
            threshold: BenchmarkThreshold {
                rule: QualityRule::ColdStartMs,
                pass_max: 100.,
                warn_max: 200.,
            },
            value: Some(value),
            outcome,
            source: None,
        }
    }

    #[test]
    fn category_summaries_use_weighted_points_and_exclude_unavailable() {
        let checks = vec![
            check(AppAnalyzerCategory::Ux, QualityOutcome::Pass, 0.),
            check(AppAnalyzerCategory::Ux, QualityOutcome::Warning, 1.),
            check(AppAnalyzerCategory::Ux, QualityOutcome::Unavailable, 0.),
            check(AppAnalyzerCategory::Performance, QualityOutcome::Fail, 500.),
            check(
                AppAnalyzerCategory::Performance,
                QualityOutcome::Warning,
                150.,
            ),
        ];
        let summaries = category_summaries(&checks);
        assert_eq!(summaries.len(), AppAnalyzerCategory::ALL.len());
        let ux = &summaries[0];
        assert_eq!(ux.category, AppAnalyzerCategory::Ux);
        assert_eq!(ux.score, Some(75));
        assert_eq!(ux.outcome, QualityOutcome::Warning);
        assert_eq!(
            (ux.passed, ux.warnings, ux.failed, ux.unavailable),
            (1, 1, 0, 1)
        );
        assert_eq!(ux.total(), 3);
        assert_eq!(ux.pass_rate(), Some(0.5));
        let perf = &summaries[1];
        assert_eq!(perf.score, Some(25));
        assert_eq!(perf.outcome, QualityOutcome::Fail);
        assert_eq!(perf.pass_rate(), Some(0.0));
        let stability = &summaries[2];
        assert_eq!(stability.score, None);
        assert_eq!(stability.outcome, QualityOutcome::Unavailable);
        assert_eq!(stability.pass_rate(), None);
    }

    #[test]
    fn threshold_scale_extends_above_warning_and_handles_zero_limits() {
        let value = check(AppAnalyzerCategory::Performance, QualityOutcome::Fail, 400.);
        let scale = value.threshold_scale().unwrap();
        assert_eq!(scale.value, 1.0);
        assert_eq!(scale.pass, 0.25);
        assert_eq!(scale.warn, 0.5);

        let mut crash = check(AppAnalyzerCategory::Stability, QualityOutcome::Pass, 0.);
        crash.threshold.pass_max = 0.;
        crash.threshold.warn_max = 0.;
        let scale = crash.threshold_scale().unwrap();
        assert_eq!((scale.value, scale.pass, scale.warn), (0., 0., 0.));

        let mut missing = check(
            AppAnalyzerCategory::Stability,
            QualityOutcome::Unavailable,
            0.,
        );
        missing.value = None;
        assert!(missing.threshold_scale().is_none());
    }

    #[test]
    fn stages_round_trip_by_index() {
        for stage in QualityStage::ALL {
            assert_eq!(QualityStage::from_index(stage.index() as u8), stage);
        }
    }
}
