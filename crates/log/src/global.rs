use std::sync::{Arc, OnceLock};

use open_deveco_core::CoreResult;

use crate::config::LogConfig;
use crate::file_logger::FileLogger;
use crate::level::LogLevel;

pub(super) static GLOBAL_LOGGER: OnceLock<Arc<FileLogger>> = OnceLock::new();
static GLOBAL_LOG_ADAPTER: GlobalLogAdapter = GlobalLogAdapter;

struct GlobalLogAdapter;

impl log::Log for GlobalLogAdapter {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        let Some(level) = LogLevel::from_std_level(metadata.level()) else {
            return false;
        };
        GLOBAL_LOGGER
            .get()
            .is_some_and(|logger| logger.level().allows(level))
    }

    fn log(&self, record: &log::Record<'_>) {
        let Some(level) = LogLevel::from_std_level(record.level()) else {
            return;
        };
        if let Some(logger) = GLOBAL_LOGGER.get() {
            let target = record.target();
            let msg = format!("{}", record.args());
            let _ = logger.write(level, target, &msg);
        }
    }

    fn flush(&self) {
        if let Some(logger) = GLOBAL_LOGGER.get() {
            let _ = logger.flush();
        }
    }
}

/// 初始化全局文件日志器并与标准 `log` crate 绑定（幂等：重复调用会同步最新日志等级）。
pub fn init_global_logger(config: LogConfig) -> CoreResult<Arc<FileLogger>> {
    let target_level = config.level;
    if let Some(existing) = GLOBAL_LOGGER.get() {
        existing.set_level(target_level);
        log::set_max_level(target_level.to_log_filter());
        return Ok(Arc::clone(existing));
    }

    let logger = Arc::new(FileLogger::new(config)?);
    let _ = GLOBAL_LOGGER.set(Arc::clone(&logger));
    let active = GLOBAL_LOGGER
        .get()
        .expect("GLOBAL_LOGGER initialized above");

    if log::set_logger(&GLOBAL_LOG_ADAPTER).is_ok() {
        log::set_max_level(active.level().to_log_filter());
    }
    Ok(Arc::clone(active))
}

/// 获取全局日志器实例（若尚未初始化则返回 `None`）。
pub fn global_logger() -> Option<Arc<FileLogger>> {
    GLOBAL_LOGGER.get().map(Arc::clone)
}

/// 动态切换全局日志记录模式；若已初始化则立即生效并同步 `log::set_max_level`。
pub fn set_global_level(level: LogLevel) {
    if let Some(logger) = GLOBAL_LOGGER.get() {
        logger.set_level(level);
    }
    log::set_max_level(level.to_log_filter());
}

/// 读取当前全局日志记录模式（未初始化时返回默认 `LogLevel::Error`）。
pub fn global_level() -> LogLevel {
    GLOBAL_LOGGER
        .get()
        .map(|l| l.level())
        .unwrap_or_default()
}
