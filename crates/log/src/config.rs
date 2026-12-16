use std::path::PathBuf;

use crate::level::LogLevel;

/// 计算跨平台默认日志目录（位于本地应用数据目录 `open-deveco/logs`）。
pub fn default_log_dir() -> PathBuf {
    let base = dirs::data_local_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("open-deveco").join("logs")
}

/// 日志记录器配置。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogConfig {
    /// 日志文件存放目录。
    pub log_dir: PathBuf,
    /// 当前生效的日志记录等级（默认 `LogLevel::Error`）。
    pub level: LogLevel,
    /// 日志文件名前缀（默认 `"open-deveco"`，生成 `<prefix>-YYYY-MM-DD.log`）。
    pub file_prefix: String,
    /// 单文件最大字节数（默认 10 MiB；设为 0 表示不限制大小轮转）。
    pub max_file_bytes: u64,
    /// 保留的按大小轮转历史归档数量（默认 5）。
    pub max_rotated_files: usize,
    /// 是否同时镜像输出到标准错误流。
    pub also_stderr: bool,
}

impl Default for LogConfig {
    fn default() -> Self {
        Self {
            log_dir: default_log_dir(),
            level: LogLevel::Error,
            file_prefix: "open-deveco".to_owned(),
            max_file_bytes: 10 * 1024 * 1024,
            max_rotated_files: 5,
            also_stderr: false,
        }
    }
}
