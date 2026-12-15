use std::fmt;

/// 跨模块统一错误类型，避免各业务模块之间耦合具体错误枚举。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CoreError {
    /// 目标能力尚未实现（用于占位模块或阶段性桩实现）。
    NotImplemented(&'static str),
    /// 参数或配置无效。
    InvalidInput(String),
    /// 外部工具或进程执行失败。
    ProcessFailed(String),
    /// 通用内部错误。
    Internal(String),
}

impl fmt::Display for CoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotImplemented(feature) => write!(f, "feature not implemented: {feature}"),
            Self::InvalidInput(msg) => write!(f, "invalid input: {msg}"),
            Self::ProcessFailed(msg) => write!(f, "process failed: {msg}"),
            Self::Internal(msg) => write!(f, "internal error: {msg}"),
        }
    }
}

impl std::error::Error for CoreError {}

/// 核心统一返回类型。
pub type CoreResult<T> = Result<T, CoreError>;
