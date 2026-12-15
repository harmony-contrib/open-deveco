//! `open-deveco-log` 独立日志记录模块。
//!
//! 职责：
//! - 提供 `Info` / `Warning` / `Error` 三级日志文件记录（默认 `Error`）；
//! - 支持运行时通过设置动态切换记录等级；
//! - 支持按天分文件与单文件大小上限自动轮转；
//! - 提供与标准 `log` crate 对接的全局 Logger 适配器，便于后续接入各独立业务模块。

mod time;

use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use open_deveco_core::{CoreError, CoreResult, LogRecordLevel, LogService};
use serde::{Deserialize, Serialize};

use time::UtcTimestamp;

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

    const fn from_u8(raw: u8) -> Self {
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

struct ActiveWriter {
    date: String,
    path: PathBuf,
    writer: BufWriter<File>,
    written_bytes: u64,
}

struct LoggerInner {
    config: LogConfig,
    active: Option<ActiveWriter>,
}

/// 线程安全的文件日志记录器（支持无锁等级切换与按天/按体积轮转）。
#[derive(Clone)]
pub struct FileLogger {
    level: Arc<AtomicU8>,
    log_dir: PathBuf,
    file_prefix: String,
    also_stderr: bool,
    inner: Arc<Mutex<LoggerInner>>,
}

impl fmt::Debug for FileLogger {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FileLogger")
            .field("level", &self.level())
            .field("log_dir", &self.log_dir)
            .field("file_prefix", &self.file_prefix)
            .finish()
    }
}

impl FileLogger {
    /// 根据配置创建并确保日志目录可写。
    pub fn new(mut config: LogConfig) -> CoreResult<Self> {
        if config.file_prefix.trim().is_empty() {
            config.file_prefix = "open-deveco".to_owned();
        }
        fs::create_dir_all(&config.log_dir).map_err(|err| {
            CoreError::Internal(format!(
                "failed to create log directory {}: {err}",
                config.log_dir.display()
            ))
        })?;

        let level = Arc::new(AtomicU8::new(config.level as u8));
        let log_dir = config.log_dir.clone();
        let file_prefix = config.file_prefix.clone();
        let also_stderr = config.also_stderr;

        Ok(Self {
            level,
            log_dir,
            file_prefix,
            also_stderr,
            inner: Arc::new(Mutex::new(LoggerInner {
                config,
                active: None,
            })),
        })
    }

    /// 使用默认日志目录与指定初始等级创建记录器。
    pub fn with_default_dir(level: LogLevel) -> CoreResult<Self> {
        Self::new(LogConfig {
            level,
            ..LogConfig::default()
        })
    }

    /// 获取当前生效的记录模式。
    pub fn level(&self) -> LogLevel {
        LogLevel::from_u8(self.level.load(Ordering::Relaxed))
    }

    /// 运行时动态切换日志记录模式（无需重启）。
    pub fn set_level(&self, level: LogLevel) {
        self.level.store(level as u8, Ordering::Relaxed);
        if let Ok(mut guard) = self.inner.lock() {
            guard.config.level = level;
        }
        if GLOBAL_LOGGER
            .get()
            .is_some_and(|g| Arc::ptr_eq(&g.inner, &self.inner))
        {
            log::set_max_level(level.to_log_filter());
        }
    }

    /// 返回日志目录路径。
    pub fn log_dir(&self) -> &Path {
        &self.log_dir
    }

    /// 返回当天日志文件路径（`<log_dir>/<prefix>-YYYY-MM-DD.log`）。
    pub fn current_log_file(&self) -> PathBuf {
        let today = UtcTimestamp::now().date_string();
        self.log_dir
            .join(format!("{}-{today}.log", self.file_prefix))
    }

    /// 写入一条结构化日志；若当前模式不记录该等级则返回 `Ok(false)`。
    pub fn write(&self, level: LogLevel, module: &str, message: &str) -> CoreResult<bool> {
        if !self.level().allows(level) {
            return Ok(false);
        }

        let ts = UtcTimestamp::now();
        let date = ts.date_string();
        let clean_module = if module.trim().is_empty() {
            "app"
        } else {
            module.trim()
        };
        let sanitized_msg = message.replace('\r', "");
        let line = format!(
            "[{}] [{}] [{}] {}",
            ts.iso_string(),
            level.tag(),
            clean_module,
            sanitized_msg
        );

        if self.also_stderr {
            eprintln!("{line}");
        }

        let mut guard = self
            .inner
            .lock()
            .map_err(|err| CoreError::Internal(format!("log mutex poisoned: {err}")))?;
        write_line_to_file(&mut guard, &date, &line)?;
        Ok(true)
    }

    pub fn info(&self, module: &str, message: &str) -> CoreResult<bool> {
        self.write(LogLevel::Info, module, message)
    }

    pub fn warning(&self, module: &str, message: &str) -> CoreResult<bool> {
        self.write(LogLevel::Warning, module, message)
    }

    pub fn error(&self, module: &str, message: &str) -> CoreResult<bool> {
        self.write(LogLevel::Error, module, message)
    }

    /// 刷新底层文件写入缓冲区到磁盘。
    pub fn flush(&self) -> CoreResult<()> {
        let mut guard = self
            .inner
            .lock()
            .map_err(|err| CoreError::Internal(format!("log mutex poisoned: {err}")))?;
        if let Some(active) = guard.active.as_mut() {
            active
                .writer
                .flush()
                .map_err(|err| CoreError::Internal(format!("failed to flush log file: {err}")))?;
        }
        Ok(())
    }

    /// 列出日志目录中属于当前前缀的所有日志文件（按文件名倒序，最新的在前）。
    pub fn list_log_files(&self) -> CoreResult<Vec<PathBuf>> {
        let entries = fs::read_dir(&self.log_dir).map_err(|err| {
            CoreError::Internal(format!(
                "failed to read log directory {}: {err}",
                self.log_dir.display()
            ))
        })?;
        let prefix = format!("{}-", self.file_prefix);
        let mut files: Vec<PathBuf> = entries
            .filter_map(|e| e.ok().map(|entry| entry.path()))
            .filter(|p| {
                p.is_file()
                    && p.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|name| name.starts_with(&prefix) && name.ends_with(".log"))
            })
            .collect();
        files.sort();
        files.reverse();
        Ok(files)
    }

    /// 读取当天日志文件的最后 `limit` 行（便于后续日志查看器展示）。
    pub fn read_recent_lines(&self, limit: usize) -> CoreResult<Vec<String>> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let _ = self.flush();
        let path = self.current_log_file();
        if !path.is_file() {
            return Ok(Vec::new());
        }
        let content = fs::read_to_string(&path).map_err(|err| {
            CoreError::Internal(format!("failed to read log file {}: {err}", path.display()))
        })?;
        let mut lines: Vec<String> = content.lines().map(ToOwned::to_owned).collect();
        if lines.len() > limit {
            lines.drain(0..(lines.len() - limit));
        }
        Ok(lines)
    }
}

impl LogService for FileLogger {
    fn name(&self) -> &'static str {
        "file-logger(error/warning/info)"
    }

    fn level(&self) -> LogRecordLevel {
        FileLogger::level(self).into_record_level()
    }

    fn set_level(&self, level: LogRecordLevel) {
        FileLogger::set_level(self, LogLevel::from_record_level(level));
    }

    fn log_dir(&self) -> PathBuf {
        self.log_dir.clone()
    }

    fn current_log_file(&self) -> PathBuf {
        FileLogger::current_log_file(self)
    }

    fn write(&self, level: LogRecordLevel, module: &str, message: &str) -> CoreResult<bool> {
        FileLogger::write(self, LogLevel::from_record_level(level), module, message)
    }

    fn recent_lines(&self, limit: usize) -> CoreResult<Vec<String>> {
        FileLogger::read_recent_lines(self, limit)
    }
}

fn open_append_writer(path: &Path) -> CoreResult<(BufWriter<File>, u64)> {
    let existing_len = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|err| {
            CoreError::Internal(format!("failed to open log file {}: {err}", path.display()))
        })?;
    Ok((BufWriter::new(file), existing_len))
}

fn rotate_log_files(base_path: &Path, max_rotated: usize) -> CoreResult<()> {
    if max_rotated == 0 {
        if base_path.exists() {
            fs::remove_file(base_path).map_err(|err| {
                CoreError::Internal(format!("failed to reset log file {}: {err}", base_path.display()))
            })?;
        }
        return Ok(());
    }

    let Some(stem) = base_path.file_stem().and_then(|s| s.to_str()) else {
        return Ok(());
    };
    let Some(parent) = base_path.parent() else {
        return Ok(());
    };

    for idx in (1..max_rotated).rev() {
        let src = parent.join(format!("{stem}.{idx}.log"));
        let dst = parent.join(format!("{stem}.{}.log", idx + 1));
        if src.exists() {
            let _ = fs::rename(&src, &dst);
        }
    }

    if base_path.exists() {
        let first_backup = parent.join(format!("{stem}.1.log"));
        fs::rename(base_path, &first_backup).map_err(|err| {
            CoreError::Internal(format!(
                "failed to rotate log file {} -> {}: {err}",
                base_path.display(),
                first_backup.display()
            ))
        })?;
    }
    Ok(())
}

fn write_line_to_file(inner: &mut LoggerInner, date: &str, line: &str) -> CoreResult<()> {
    let expected_path = inner
        .config
        .log_dir
        .join(format!("{}-{date}.log", inner.config.file_prefix));
    let incoming_bytes = (line.len() + 1) as u64;

    let need_reopen = match inner.active.as_ref() {
        Some(active) => active.date != date || active.path != expected_path,
        None => true,
    };

    if need_reopen {
        if let Some(mut old) = inner.active.take() {
            let _ = old.writer.flush();
        }
        let (writer, written_bytes) = open_append_writer(&expected_path)?;
        inner.active = Some(ActiveWriter {
            date: date.to_owned(),
            path: expected_path.clone(),
            writer,
            written_bytes,
        });
    }

    if inner.config.max_file_bytes > 0 {
        let should_rotate = inner
            .active
            .as_ref()
            .is_some_and(|a| a.written_bytes > 0 && a.written_bytes + incoming_bytes > inner.config.max_file_bytes);
        if should_rotate {
            if let Some(mut old) = inner.active.take() {
                let _ = old.writer.flush();
            }
            rotate_log_files(&expected_path, inner.config.max_rotated_files)?;
            let (writer, written_bytes) = open_append_writer(&expected_path)?;
            inner.active = Some(ActiveWriter {
                date: date.to_owned(),
                path: expected_path,
                writer,
                written_bytes,
            });
        }
    }

    let active = inner
        .active
        .as_mut()
        .ok_or_else(|| CoreError::Internal("missing active log writer".to_owned()))?;
    writeln!(active.writer, "{line}").map_err(|err| {
        CoreError::Internal(format!("failed to write to log file {}: {err}", active.path.display()))
    })?;
    active.writer.flush().map_err(|err| {
        CoreError::Internal(format!("failed to flush log file {}: {err}", active.path.display()))
    })?;
    active.written_bytes += incoming_bytes;
    Ok(())
}

static GLOBAL_LOGGER: OnceLock<Arc<FileLogger>> = OnceLock::new();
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

#[cfg(test)]
mod tests {
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    fn temp_log_dir(tag: &str) -> PathBuf {
        let uniq = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("open_deveco_log_test_{tag}_{uniq}"))
    }

    #[test]
    fn default_level_is_error_and_switches_dynamically() {
        let dir = temp_log_dir("levels");
        let cfg = LogConfig {
            log_dir: dir.clone(),
            ..LogConfig::default()
        };
        assert_eq!(cfg.level, LogLevel::Error);

        let logger = FileLogger::new(cfg).expect("logger should initialize");
        assert_eq!(logger.level(), LogLevel::Error);

        // 默认 Error 模式：仅记录 Error，忽略 Info 与 Warning
        assert!(!logger.info("lsp", "starting oxc-ark").unwrap());
        assert!(!logger.warning("device", "slow hdc response").unwrap());
        assert!(logger.error("build", "hvigorw failed with exit 1").unwrap());

        // 切换到 Warning 模式：记录 Warning 与 Error，忽略 Info
        logger.set_level(LogLevel::Warning);
        assert_eq!(logger.level(), LogLevel::Warning);
        assert!(!logger.info("project", "indexed 120 files").unwrap());
        assert!(logger.warning("project", "missing optional app.json5 field").unwrap());
        assert!(logger.error("dap", "debug socket disconnected").unwrap());

        // 切换到 Info 模式：Info / Warning / Error 全部记录
        logger.set_level(LogLevel::Info);
        assert_eq!(logger.level(), LogLevel::Info);
        assert!(logger.info("ui", "workspace opened").unwrap());

        let lines = logger.read_recent_lines(20).unwrap();
        assert_eq!(lines.len(), 4);
        assert!(lines[0].contains("[ERROR] [build] hvigorw failed with exit 1"));
        assert!(lines[1].contains("[WARN] [project] missing optional app.json5 field"));
        assert!(lines[2].contains("[ERROR] [dap] debug socket disconnected"));
        assert!(lines[3].contains("[INFO] [ui] workspace opened"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn parses_level_strings_case_insensitively() {
        assert_eq!(parse_level("info"), Some(LogLevel::Info));
        assert_eq!(parse_level("WARNING"), Some(LogLevel::Warning));
        assert_eq!(parse_level("warn"), Some(LogLevel::Warning));
        assert_eq!(parse_level("Error"), Some(LogLevel::Error));
        assert_eq!(parse_level("debug"), None);
    }

    #[test]
    fn rotates_log_file_when_exceeding_max_bytes() {
        let dir = temp_log_dir("rotate");
        let cfg = LogConfig {
            log_dir: dir.clone(),
            level: LogLevel::Info,
            file_prefix: "test-ide".to_owned(),
            max_file_bytes: 120,
            max_rotated_files: 3,
            also_stderr: false,
        };
        let logger = FileLogger::new(cfg).expect("logger should initialize");

        for idx in 0..8 {
            logger
                .info("rotation", &format!("log entry number {idx} with enough padding bytes"))
                .unwrap();
        }

        let files = logger.list_log_files().unwrap();
        assert!(files.len() >= 2, "expected rotated log files, got {files:?}");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn bridges_standard_log_crate_and_filters_by_global_level() {
        let dir = temp_log_dir("global");
        let cfg = LogConfig {
            log_dir: dir.clone(),
            ..LogConfig::default()
        };
        let logger = init_global_logger(cfg).expect("global logger should init");
        assert_eq!(global_level(), LogLevel::Error);

        log::info!("ignored info");
        log::warn!("ignored warning");
        log::error!("recorded error");

        set_global_level(LogLevel::Warning);
        assert_eq!(global_level(), LogLevel::Warning);
        log::info!("still ignored info");
        log::warn!("recorded warning");

        set_global_level(LogLevel::Info);
        assert_eq!(global_level(), LogLevel::Info);
        log::info!("recorded info");

        let lines = logger.read_recent_lines(20).unwrap();
        assert!(lines.iter().any(|l| l.contains("[ERROR]") && l.contains("recorded error")));
        assert!(lines.iter().any(|l| l.contains("[WARN]") && l.contains("recorded warning")));
        assert!(lines.iter().any(|l| l.contains("[INFO]") && l.contains("recorded info")));
        assert!(!lines.iter().any(|l| l.contains("ignored")));

        let _ = fs::remove_dir_all(&dir);
    }
}
