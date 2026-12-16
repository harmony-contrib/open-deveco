use std::fmt;
use std::str::FromStr;

use open_deveco_core::{CoreError, LogRecordLevel};
use serde::{Deserialize, Serialize};

/// 日志记录等级（可通过设置动态切换，默认 `Error`）。
///
/// 过滤规则（按严重度向上包含）：
/// - `Info`：记录 `Info`、`Warning`、`Error`
/// - `Warning`：记录 `Warning`、`Error`
/// - `Error`：仅记录 `Error`（默认模式）
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    Info = 0,
    Warning = 1,
    #[default]
    Error = 2,
}

impl LogLevel {
    pub const ALL: [Self; 3] = [Self::Info, Self::Warning, Self::Error];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Error => "error",
        }
    }

    pub const fn tag(self) -> &'static str {
        match self {
            Self::Info => "INFO",
            Self::Warning => "WARN",
            Self::Error => "ERROR",
        }
    }

    /// 判断当前记录模式下是否应写入 `record_level` 对应的日志。
    pub const fn allows(self, record_level: Self) -> bool {
        (record_level as u8) >= (self as u8)
    }

    pub const fn to_log_filter(self) -> log::LevelFilter {
        match self {
            Self::Info => log::LevelFilter::Info,
            Self::Warning => log::LevelFilter::Warn,
            Self::Error => log::LevelFilter::Error,
        }
    }

    pub const fn from_std_level(level: log::Level) -> Option<Self> {
        match level {
            log::Level::Error => Some(Self::Error),
            log::Level::Warn => Some(Self::Warning),
            log::Level::Info => Some(Self::Info),
            log::Level::Debug | log::Level::Trace => None,
        }
    }

    pub const fn from_record_level(level: LogRecordLevel) -> Self {
        match level {
            LogRecordLevel::Info => Self::Info,
            LogRecordLevel::Warning => Self::Warning,
            LogRecordLevel::Error => Self::Error,
        }
    }

    pub const fn into_record_level(self) -> LogRecordLevel {
        match self {
            Self::Info => LogRecordLevel::Info,
            Self::Warning => LogRecordLevel::Warning,
            Self::Error => LogRecordLevel::Error,
        }
    }

    pub(super) const fn from_u8(raw: u8) -> Self {
        match raw {
            0 => Self::Info,
            1 => Self::Warning,
            _ => Self::Error,
        }
    }
}

impl fmt::Display for LogLevel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for LogLevel {
    type Err = CoreError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "info" => Ok(Self::Info),
            "warn" | "warning" => Ok(Self::Warning),
            "err" | "error" => Ok(Self::Error),
            other => Err(CoreError::InvalidInput(format!(
                "unsupported log level '{other}', expected one of: info, warning, error"
            ))),
        }
    }
}

/// 解析字符串形式日志等级配置（如从 SQLite settings 读取 `"info"` / `"warning"` / `"error"`）。
pub fn parse_level(raw: &str) -> Option<LogLevel> {
    LogLevel::from_str(raw).ok()
}
