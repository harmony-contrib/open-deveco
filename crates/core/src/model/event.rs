use std::path::PathBuf;

/// 实时预览器状态（占位模型）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewState {
    Stopped,
    Starting,
    Running,
}

/// 性能采样类型（占位模型）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProfileSampleKind {
    Cpu,
    Heap,
    Trace,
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
    DiagnosticsUpdated {
        file: PathBuf,
        count: usize,
    },
    BuildFinished {
        success: bool,
        summary: String,
    },
    DeviceListChanged {
        count: usize,
    },
    LogLine {
        source: String,
        line: String,
    },
}
