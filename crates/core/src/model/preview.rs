use super::ToolchainSettings;
use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub enum PreviewDevice {
    #[default]
    Phone,
    Folded,
    HalfFolded,
    Unfolded,
    Tablet,
    TwoInOne,
    Wearable,
    SquareWearable,
    Tv,
    Car,
}

impl PreviewDevice {
    pub fn foldable(self) -> bool {
        matches!(self, Self::Folded | Self::HalfFolded | Self::Unfolded)
    }
}

/// Physical pixel dimensions, including any rotation. Scale is a percentage.
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub struct PreviewDeviceProfile {
    pub device: PreviewDevice,
    pub width: u32,
    pub height: u32,
    pub dpi: u32,
    pub landscape: bool,
    pub dark: bool,
    pub locale: String,
    pub font_scale: u16,
}

impl Default for PreviewDeviceProfile {
    fn default() -> Self {
        Self::new(PreviewDevice::Phone)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub struct PreviewPreset {
    pub id: String,
    pub profile: PreviewDeviceProfile,
    /// Optional device mask radius in physical pixels.
    pub corner_radius: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviewReload {
    /// Explicit reload, new file or a changed target.
    Build,
    /// A saved file. Keep the runtime if the changed subtree is replaceable.
    Live,
    /// Device configuration only. Reuse the selected build.
    Profiles,
}

impl PreviewDeviceProfile {
    pub fn valid(&self) -> bool {
        (20..=3000).contains(&self.width)
            && (20..=3000).contains(&self.height)
            && (120..=640).contains(&self.dpi)
            && (85..=200).contains(&self.font_scale)
            && (1..=32).contains(&self.locale.len())
            && self
                .locale
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
    }

    pub fn new(device: PreviewDevice) -> Self {
        let (width, height, dpi) = match device {
            PreviewDevice::Phone => (1080, 2340, 480),
            PreviewDevice::Folded => (1080, 2504, 520),
            PreviewDevice::HalfFolded | PreviewDevice::Unfolded => (2224, 2496, 520),
            PreviewDevice::Tablet => (2560, 1600, 400),
            PreviewDevice::TwoInOne => (2560, 1600, 240),
            PreviewDevice::Wearable | PreviewDevice::SquareWearable => (466, 466, 320),
            PreviewDevice::Tv | PreviewDevice::Car => (1920, 1080, 320),
        };
        Self {
            device,
            width,
            height,
            dpi,
            landscape: width > height,
            dark: device == PreviewDevice::Tv,
            locale: "zh_CN".into(),
            font_scale: 100,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PreviewTarget {
    pub title: String,
    pub component: Option<String>,
    pub card: bool,
    pub profile: PreviewDeviceProfile,
}

/// The active product and per-module target names. Empty means infer from the project.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PreviewVariant {
    pub product: String,
    pub targets: std::collections::BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviewRequest {
    pub variant: PreviewVariant,
    pub root: PathBuf,
    pub entry_file: PathBuf,
    pub toolchain: ToolchainSettings,
    pub target: PreviewTarget,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreviewInputEvent {
    /// Physical width of the host canvas. Does not change the simulated screen.
    Viewport(u32),
    Press(u32, u32),
    Move(u32, u32),
    Release(u32, u32),
    /// Vertical wheel distance in screen pixels, positive toward the bottom.
    Scroll {
        x: u32,
        y: u32,
        delta: i32,
    },
    Text(String),
    Key {
        key: String,
        down: bool,
    },
}

/// The bitmap may be downsampled. Input and inspector coordinates refer to the original screen.
#[derive(Clone, Debug)]
pub struct PreviewFrame {
    pub version: u64,
    pub width: u32,
    pub height: u32,
    pub screen_width: u32,
    pub screen_height: u32,
    pub rgba: Arc<[u8]>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PreviewRegion {
    pub file: PathBuf,
    pub line: u32,
    pub column: u32,
    pub bounds: [f32; 4],
}

/// Why a file cannot be opened by the Previewer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviewEntryProblem {
    /// The file is not an ArkUI page inside a module source directory.
    NotModuleFile,
    /// The file is inside a preview directory but has no supported entry type.
    UnsupportedFile,
}

/// Check whether an active file can be used as a preview entry.
///
/// Stage pages live under `<module>/src/main/ets`; Lite pages are `.js` or
/// `.hml` files below a `pages` directory. Anything else is reported with a
/// concrete reason instead of silently falling back to an unrelated preview.
pub fn preview_entry_problem(entry_file: &Path) -> Option<PreviewEntryProblem> {
    if entry_file.as_os_str().is_empty() {
        return Some(PreviewEntryProblem::NotModuleFile);
    }
    let extension = entry_file
        .extension()
        .and_then(|ext| ext.to_str())
        .map(str::to_ascii_lowercase);
    let components: Vec<_> = entry_file.components().collect();
    let under_stage_sources = components.windows(3).any(|window| {
        window[0].as_os_str() == OsStr::new("src")
            && window[1].as_os_str() == OsStr::new("main")
            && window[2].as_os_str() == OsStr::new("ets")
    });
    let under_pages = components
        .iter()
        .any(|component| component.as_os_str() == OsStr::new("pages"));
    if matches!(extension.as_deref(), Some("ets")) && under_stage_sources {
        return None;
    }
    if matches!(extension.as_deref(), Some("js" | "hml")) && under_pages {
        return None;
    }
    let inside_module = entry_file.ancestors().skip(1).any(|dir| {
        dir.join("src/main/module.json5").is_file()
            || (dir.join("app.js").is_file() && dir.join("manifest.json").is_file())
    });
    if inside_module {
        Some(PreviewEntryProblem::UnsupportedFile)
    } else {
        Some(PreviewEntryProblem::NotModuleFile)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviewFailureKind {
    /// The selected file is not a module preview entry.
    NotModuleFile,
    /// The file is in a module but cannot be used as a preview entry.
    UnsupportedFile,
    /// Hvigor, ace-loader or another preview build step failed.
    Compile,
    /// The preview runtime or its transport failed.
    Runtime,
    /// The SDK previewer binary or toolchain is unavailable.
    SdkUnavailable,
    Other,
}

/// Structured reason for a failed preview session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviewFailure {
    pub kind: PreviewFailureKind,
    /// User-facing explanation, preferring the real compiler or runtime line.
    pub message: String,
    /// Entry file that triggered the failure, kept for retry and source navigation.
    pub entry_file: Option<PathBuf>,
    /// Relevant build or runtime lines that explain the failure.
    pub details: Vec<String>,
}

impl PreviewFailure {
    /// Build a failure from a service message and the recent error output.
    pub fn from_output(message: &str, entry_file: Option<PathBuf>, output: &[String]) -> Self {
        let lower = message.to_ascii_lowercase();
        let kind = if [
            "sdk previewer unavailable",
            "rich_previewer",
            "lite_previewer",
            "sdk previewer",
        ]
        .iter()
        .any(|needle| lower.contains(needle))
        {
            PreviewFailureKind::SdkUnavailable
        } else if [
            "hvigor",
            "previewbuild",
            "ace-loader",
            "missing preview output",
            "preview requires a module",
            "no matching preview target",
            "invalid preview",
            "preview build",
        ]
        .iter()
        .any(|needle| lower.contains(needle))
        {
            PreviewFailureKind::Compile
        } else if [
            "previewer exited",
            "previewer did not",
            "heartbeat",
            "preview frame",
            "preview command",
            "uncaught",
        ]
        .iter()
        .any(|needle| lower.contains(needle))
        {
            PreviewFailureKind::Runtime
        } else {
            PreviewFailureKind::Other
        };
        let mut details = Vec::new();
        for line in output {
            let trimmed = line.trim();
            if trimmed.is_empty() || !looks_like_error(trimmed) {
                continue;
            }
            let trimmed = trimmed.chars().take(1024).collect::<String>();
            if !details.contains(&trimmed) {
                if details.len() >= 8 {
                    details.remove(0);
                }
                details.push(trimmed);
            }
        }
        let generic = lower.contains("exit status") || lower == "preview build failed";
        let message = if generic {
            details
                .last()
                .cloned()
                .unwrap_or_else(|| message.trim().to_owned())
        } else {
            message.trim().to_owned()
        };
        Self {
            kind,
            message,
            entry_file,
            details,
        }
    }
}

fn looks_like_error(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    if lower.contains("0 error") || lower.contains("no errors") {
        return false;
    }
    [
        "error",
        "failed",
        "failure",
        "exception",
        "uncaught",
        "cannot resolve",
        "cannot find",
        "not assignable",
        "unresolved",
        "syntax",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

#[derive(Clone, Debug, Default)]
pub struct PreviewUpdate {
    /// Runtime component tree, including nodes without a source location or a rectangle.
    pub components: Option<Vec<super::UiInspectorNode>>,
    pub frame: Option<PreviewFrame>,
    /// Original pixels for export when the display frame was downsampled.
    pub original_frame: Option<PreviewFrame>,
    pub regions: Option<Vec<PreviewRegion>>,
    pub logs: Vec<String>,
    pub error: Option<String>,
    /// Structured failure details; `error` remains for older service adapters.
    pub failure: Option<PreviewFailure>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_entry_problem_distinguishes_module_pages_from_plain_files() {
        assert_eq!(
            preview_entry_problem(Path::new("entry/src/main/ets/pages/Index.ets")),
            None
        );
        assert_eq!(
            preview_entry_problem(Path::new("lite/pages/index.js")),
            None
        );
        assert_eq!(
            preview_entry_problem(Path::new("/nonexistent-project/README.md")),
            Some(PreviewEntryProblem::NotModuleFile)
        );
        assert_eq!(
            preview_entry_problem(Path::new("/nonexistent-project/Index.ets")),
            Some(PreviewEntryProblem::NotModuleFile)
        );
    }

    #[test]
    fn preview_failure_extracts_compiler_reason_and_stack_output() {
        let failure = PreviewFailure::from_output(
            "Hvigor PreviewBuild: exit status: 1",
            Some("entry/src/main/ets/pages/Index.ets".into()),
            &[
                "ERROR: ArkTS:ERROR File: entry/src/main/ets/pages/Index.ets:12:3".into(),
                "Type 'string' is not assignable to type 'number'.".into(),
            ],
        );
        assert_eq!(failure.kind, PreviewFailureKind::Compile);
        assert!(failure.message.contains("not assignable"));
        assert_eq!(failure.details.len(), 2);
        let sdk = PreviewFailure::from_output("SDK Previewer unavailable", None, &[]);
        assert_eq!(sdk.kind, PreviewFailureKind::SdkUnavailable);
    }
}
