use super::ToolchainSettings;
use std::{path::PathBuf, sync::Arc};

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
}
