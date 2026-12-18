/// HiLog 日志等级（D/I/W/E/F）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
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
#[derive(Debug, Clone, PartialEq, Eq)]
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
#[derive(Debug, Clone, Default, PartialEq, Eq)]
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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceState {
    Online,
    Offline,
    Unauthorized,
}

/// 已连接的真机或模拟器信息。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceInfo {
    pub id: String,
    pub name: String,
    pub is_emulator: bool,
    pub state: DeviceState,
}

/// ArkUI Inspector 布局树节点。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UiInspectorNode {
    pub id: String,
    pub widget_type: String,
    pub text: String,
    pub bounds: String,
    pub clickable: bool,
    pub visible: bool,
    pub depth: usize,
    pub attributes: Vec<(String, String)>,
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
