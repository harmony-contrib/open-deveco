/// A direct child of a directory. Symbolic links are never expanded automatically.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceFileEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified: String,
    pub permissions: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceFilePreview {
    Text(String),
    Png(Vec<u8>),
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DeviceScreen {
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundlePermission {
    pub name: String,
    pub granted: bool,
    pub grant_type: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BundleDetails {
    pub bundle: String,
    pub version_name: String,
    pub version_code: u32,
    pub target_api: u32,
    pub min_api: u32,
    pub debuggable: bool,
    pub install_path: String,
    pub abilities: Vec<String>,
    pub permissions: Vec<BundlePermission>,
}

/// Live view debugging switches on a connected HarmonyOS device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ViewDebuggingFeature {
    ColorCache,
    Overdraw,
    ShowViewBoundary,
    ShowViewUpdates,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceColorMode {
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceFoldPosture {
    Unfolded,
    HalfFolded,
    Folded,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct DeviceAppearance {
    pub color_mode: Option<DeviceColorMode>,
    pub font_scale: Option<f32>,
    pub fold_posture: Option<DeviceFoldPosture>,
}

/// Logical and hardware keys that can be sent to a mirrored device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceKey {
    Back,
    Home,
    Recent,
    Power,
    VolumeUp,
    VolumeDown,
    Rotate,
    Enter,
    Backspace,
    Delete,
    Tab,
    Escape,
    Space,
    Up,
    Down,
    Left,
    Right,
}

/// Coordinates refer to device pixels in the current orientation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceInput {
    LongPress(u32, u32),
    Tap(u32, u32),
    Swipe {
        from: (u32, u32),
        to: (u32, u32),
    },
    /// A touchpad pinch around a device pixel, relative to the initial span.
    Pinch {
        center: (u32, u32),
        percent: u16,
    },
    Back,
    Home,
    Key(DeviceKey),
    Text(String),
}

/// HiLog 日志等级（D/I/W/E/F）。
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Default,
    serde::Serialize,
    serde::Deserialize,
)]
pub enum HiLogLevel {
    Debug = 0,
    #[default]
    Info = 1,
    Warn = 2,
    Error = 3,
    Fatal = 4,
}

impl HiLogLevel {
    pub const fn as_char(self) -> char {
        match self {
            Self::Debug => 'D',
            Self::Info => 'I',
            Self::Warn => 'W',
            Self::Error => 'E',
            Self::Fatal => 'F',
        }
    }

    pub fn parse_char(ch: char) -> Option<Self> {
        match ch.to_ascii_uppercase() {
            'D' => Some(Self::Debug),
            'I' => Some(Self::Info),
            'W' => Some(Self::Warn),
            'E' => Some(Self::Error),
            'F' => Some(Self::Fatal),
            _ => None,
        }
    }
}

/// 结构化 HiLog 单行记录（来自 `hdc shell hilog`）。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct HiLogEntry {
    pub timestamp: String,
    pub pid: u32,
    pub tid: u32,
    pub level: HiLogLevel,
    pub domain: String,
    pub tag: String,
    pub message: String,
    pub raw: String,
}

/// 拉起设备端 Ability 参数。
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LaunchConfig {
    pub device_id: String,
    pub bundle_name: String,
    pub ability_name: String,
    pub module_name: Option<String>,
    pub debug_mode: bool,
    pub auto_webview: bool,
    pub allow_multiple: bool,
    pub launch_args: Vec<String>,
}

/// 设备连接状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum DeviceState {
    Online,
    Offline,
    Unauthorized,
}

/// Reliable operating system family parsed from device OS metadata (never guessed from model name).
#[derive(
    Debug,
    Clone,
    Copy,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    serde::Serialize,
    serde::Deserialize,
)]
pub enum DevicePlatform {
    HarmonyOs,
    OpenHarmony,
    #[default]
    Unknown,
}

impl DevicePlatform {
    /// Parse platform strictly from OS version/fullname metadata such as `const.ohos.fullname`.
    pub fn from_os_fullname(raw: &str) -> Self {
        let lower = raw.trim().to_ascii_lowercase();
        if lower.contains("openharmony") {
            Self::OpenHarmony
        } else if lower.contains("harmonyos") {
            Self::HarmonyOs
        } else {
            Self::Unknown
        }
    }
}

/// 已连接的真机或模拟器信息。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DeviceInfo {
    pub id: String,
    pub name: String,
    pub is_emulator: bool,
    pub state: DeviceState,
}

/// Hardware information queried on demand for a single online target.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeviceHardware {
    pub model: String,
    pub api: Option<u32>,
    pub abi: String,
    pub resolution: Option<(u32, u32)>,
}

/// ArkUI Inspector 节点矩形（设备像素，`bounds: "[x1,y1][x2,y2]"`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct UiRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl UiRect {
    pub fn width(&self) -> i32 {
        self.right.saturating_sub(self.left).max(0)
    }

    pub fn height(&self) -> i32 {
        self.bottom.saturating_sub(self.top).max(0)
    }

    pub fn is_empty(&self) -> bool {
        self.width() <= 0 || self.height() <= 0
    }

    pub fn contains(&self, x: i32, y: i32) -> bool {
        !self.is_empty() && x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }

    /// Parse a `uitest dumpLayout` bounds string such as `[x1,y1][x2,y2]`.
    pub fn parse(bounds: &str) -> Option<Self> {
        let mut values = [0i32; 4];
        let mut index = 0usize;
        let bytes = bounds.as_bytes();
        let mut pos = 0usize;
        while pos < bytes.len() && index < 4 {
            let b = bytes[pos];
            if b == b'-' || b == b'+' || b.is_ascii_digit() || b == b'.' {
                let start = pos;
                pos += 1;
                while pos < bytes.len() && (bytes[pos].is_ascii_digit() || bytes[pos] == b'.') {
                    pos += 1;
                }
                let token = &bounds[start..pos];
                if !token.bytes().any(|c| c.is_ascii_digit()) {
                    return None;
                }
                let value: f64 = token.parse().ok()?;
                if !value.is_finite() {
                    return None;
                }
                values[index] = value.round() as i32;
                index += 1;
            } else {
                pos += 1;
            }
        }
        (index == 4).then(|| Self {
            left: values[0],
            top: values[1],
            right: values[2],
            bottom: values[3],
        })
    }
}

/// Return the index of the deepest visible node containing `(x, y)`.
///
/// Nodes are stored in pre-order (parents before children), so the deepest
/// match is also the innermost widget under the pointer. Later siblings win
/// ties because they are painted on top.
pub fn hit_test_ui_nodes(nodes: &[UiInspectorNode], x: i32, y: i32) -> Option<usize> {
    let mut best: Option<(usize, usize)> = None;
    for (idx, node) in nodes.iter().enumerate() {
        if !node.visible {
            continue;
        }
        let Some(rect) = node.rect else {
            continue;
        };
        if !rect.contains(x, y) {
            continue;
        }
        match best {
            Some((_, depth)) if node.depth < depth => {}
            _ => best = Some((idx, node.depth)),
        }
    }
    best.map(|(idx, _)| idx)
}

/// One-based ArkTS source position reported by the running component.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct InspectorSource {
    pub file: String,
    pub line: u32,
    pub column: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct StateBindingEntry {
    pub owner_id: String,
    pub decorator: String,
    pub name: String,
    pub value: String,
    pub component_ids: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct InspectorEvent {
    pub time: String,
    pub window_id: String,
    pub event_type: String,
    pub details: String,
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct InspectorOptions {
    /// None follows the runtime's focused window.
    pub window_id: Option<u64>,
    pub live: bool,
    pub layers: bool,
    pub events: bool,
}

/// ArkUI Inspector 布局树节点。
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct UiInspectorNode {
    pub id: String,
    pub widget_type: String,
    pub text: String,
    pub bounds: String,
    pub rect: Option<UiRect>,
    pub clickable: bool,
    pub visible: bool,
    pub depth: usize,
    pub attributes: Vec<(String, String)>,
    pub debug_line: Option<InspectorSource>,
    /// Component owning a render-service node, when supplied by the runtime.
    pub component_id: Option<String>,
    pub memory_bytes: Option<u64>,
    /// Decoded image dimensions, in physical pixels.
    pub pixel_map: Option<(u32, u32)>,
}

impl UiInspectorNode {
    /// A decoded area over four times the displayed area wastes at least 75%.
    pub fn oversized_image(&self) -> bool {
        let (Some((width, height)), Some(rect)) = (self.pixel_map, self.rect) else {
            return false;
        };
        !rect.is_empty()
            && u64::from(width) * u64::from(height) > 4 * rect.width() as u64 * rect.height() as u64
    }
}

/// 一次 ArkUI Inspector 抓取的完整快照（布局树 + 设备截屏）。
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct UiInspectorSnapshot {
    /// WMS window IDs and names for the attached process.
    pub windows: Vec<(u64, String)>,
    pub window_id: Option<u64>,
    pub rs_nodes: Vec<UiInspectorNode>,
    pub bindings: Vec<StateBindingEntry>,
    pub events: Vec<InspectorEvent>,
    /// PNGs are stored as separate entries in a snapshot archive.
    #[serde(skip)]
    pub layers: std::collections::BTreeMap<String, Vec<u8>>,
    pub nodes: Vec<UiInspectorNode>,
    #[serde(skip)]
    pub screenshot_png: Option<Vec<u8>>,
    pub screen_width: u32,
    pub screen_height: u32,
    pub captured_at_ms: u64,
    #[serde(default)]
    pub plugin_decorations: Vec<crate::plugin::PluginDeviceDecoration>,
}

/// 设备侧 FaultLog 崩溃/冻屏日志摘要。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FaultLogSummary {
    pub name: String,
    pub kind: String,
    pub timestamp: String,
    pub summary: String,
    pub raw_excerpt: String,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DeviceProcessInfo {
    pub pid: u32,
    /// Process name including any application process suffix.
    pub bundle_name: String,
    pub user: String,
}

/// A live debug endpoint advertised by the selected application's Ark runtime.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArkDebugTarget {
    pub pid: u32,
    pub process_name: String,
    /// The runtime thread id used by HDC, absent on the process endpoint.
    pub instance_id: Option<u32>,
    /// main, extension, worker, taskpool or instance (no known role).
    pub kind: String,
}

impl ArkDebugTarget {
    pub fn remote(&self) -> String {
        match self.instance_id {
            Some(tid) => format!("ark:{}@{tid}@Debugger", self.pid),
            None => format!("ark:{}@Debugger", self.pid),
        }
    }
}
