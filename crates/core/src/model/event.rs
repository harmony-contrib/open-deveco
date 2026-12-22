use std::path::PathBuf;

/// 实时预览器状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewState {
    Stopped,
    Starting,
    Running,
}

/// ArkUI Previewer 结构化组件节点。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PreviewNode {
    pub kind: String,
    pub label: String,
    pub depth: usize,
    pub props: Vec<(String, String)>,
}

/// ArkUI Previewer 实时解析快照。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PreviewSnapshot {
    pub targets: Vec<super::PreviewTarget>,
    pub entry_file: PathBuf,
    pub component_name: String,
    pub state_vars: Vec<(String, String)>,
    pub nodes: Vec<PreviewNode>,
    pub rich_previewer_path: Option<PathBuf>,
    pub notes: String,
}

/// 性能采样类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ProfileSampleKind {
    Realtime,
    Allocation,
    NativeAllocation,
    NativeDwarf,
    TraceCpu,
    Cpu,
    NativeCpu,
    Memory,
    Heap,
    Trace,
    Frame,
    Launch,
    Network,
    Energy,
}

/// Profiler 热点函数统计。
#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct ProfileHotspot {
    pub symbol: String,
    pub module_name: String,
    pub self_ms: f64,
    pub total_ms: f64,
    pub percent: f32,
}

/// Profiler 采集/分析结果报告。
#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct ProfileReport {
    pub kind: Option<ProfileSampleKind>,
    pub device_id: String,
    pub duration_ms: u64,
    pub memory_mb: f64,
    pub monitor: Vec<crate::MonitorSample>,
    pub spans: Vec<crate::TraceSpan>,
    pub allocations: Vec<crate::AllocationSite>,
    // Raw local captures can be large and carry private application data.
    #[serde(skip)]
    pub artifacts: Vec<crate::ProfileArtifact>,
    pub hotspots: Vec<ProfileHotspot>,
    pub flame_nodes: Vec<crate::FlameNode>,
    pub flame_roots: Vec<usize>,
    pub heap: Option<crate::HeapSnapshotReport>,
    pub frames: Vec<crate::FrameMetric>,
    pub launch: Vec<crate::LaunchStage>,
    pub energy: Vec<crate::energy::EnergySample>,
    pub timeline: Vec<crate::ProfilePoint>,
    pub summary: String,
}

/// 跨模块日志记录等级（默认 `Error`，支持运行期设置切换）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum LogRecordLevel {
    Info = 0,
    Warning = 1,
    #[default]
    Error = 2,
}

impl LogRecordLevel {
    pub const ALL: [Self; 3] = [Self::Error, Self::Warning, Self::Info];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Error => "error",
        }
    }

    pub fn parse_str(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "info" => Some(Self::Info),
            "warn" | "warning" => Some(Self::Warning),
            "err" | "error" => Some(Self::Error),
            _ => None,
        }
    }
}

/// 全局事件总线消息定义（供各模块向 UI/宿主广播状态）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdeEvent {
    DiagnosticsUpdated { file: PathBuf, count: usize },
    BuildFinished { success: bool, summary: String },
    DeviceListChanged { count: usize },
    LogLine { source: String, line: String },
}
