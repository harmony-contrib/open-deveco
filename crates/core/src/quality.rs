//! Local AppAnalyzer sessions. Screens and device identifiers never enter exports.
use crate::{LaunchConfig, UiInspectorSnapshot, UiRect};
use serde::Serialize;
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum AppAnalyzerCategory {
    Ux,
    Performance,
    Stability,
    Compliance,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Default)]
pub enum QualityMode {
    #[default]
    Automatic,
    Manual,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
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
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum QualityOutcome {
    Pass,
    Warning,
    Fail,
    Unavailable,
}

/// Inclusive upper bounds for pass and warning. Crash limits are always zero.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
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
            categories: vec![Ux, Performance, Stability, Compliance],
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

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct QualitySource {
    /// Verified project-relative path, one-based coordinates.
    pub path: PathBuf,
    pub line: usize,
    pub column: usize,
}

#[derive(Clone, Debug, Serialize)]
pub struct UxViolation {
    pub rule: QualityRule,
    pub page: usize,
    pub node: usize,
    pub component: String,
    pub rect: UiRect,
    pub source: Option<QualitySource>,
}

#[derive(Clone, Debug, Serialize)]
pub struct QualityCheck {
    pub category: AppAnalyzerCategory,
    pub threshold: BenchmarkThreshold,
    pub value: Option<f64>,
    pub outcome: QualityOutcome,
    pub source: Option<QualitySource>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct AppQualityReport {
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QualityFormat {
    Json,
    Markdown,
    Html,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GraphicsStep {
    pub name: String,
    pub depth: usize,
    pub rect: UiRect,
    pub duration_ms: Option<f64>,
    pub texture_bytes: Option<u64>,
    pub framebuffer_bytes: Option<u64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OverdrawRegion {
    pub rect: UiRect,
    pub layers: u8,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct GraphicsFrameCapture {
    pub snapshot: UiInspectorSnapshot,
    /// True when only layout bounds are available, without RenderService data.
    pub layout_only: bool,
    pub steps: Vec<GraphicsStep>,
}
