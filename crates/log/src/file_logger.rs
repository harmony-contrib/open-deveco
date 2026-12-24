use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};

use open_deveco_core::{CoreError, CoreResult, LogRecordLevel, LogService};

use crate::config::LogConfig;
use crate::global::GLOBAL_LOGGER;
use crate::level::LogLevel;
use crate::time::UtcTimestamp;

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

    /// 读取最近错误记录（最新在前），与诊断导出使用相同的脱敏规则。
    pub fn read_recent_errors(&self, limit: usize) -> CoreResult<Vec<String>> {
        self.flush()?;
        crate::diagnostics::recent_errors(&self.log_dir, limit)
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

    fn supports_recent_errors(&self) -> bool {
        true
    }

    fn recent_errors(&self, limit: usize) -> CoreResult<Vec<String>> {
        self.read_recent_errors(limit)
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
                CoreError::Internal(format!(
                    "failed to reset log file {}: {err}",
                    base_path.display()
                ))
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
        let should_rotate = inner.active.as_ref().is_some_and(|a| {
            a.written_bytes > 0 && a.written_bytes + incoming_bytes > inner.config.max_file_bytes
        });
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
        CoreError::Internal(format!(
            "failed to write to log file {}: {err}",
            active.path.display()
        ))
    })?;
    active.writer.flush().map_err(|err| {
        CoreError::Internal(format!(
            "failed to flush log file {}: {err}",
            active.path.display()
        ))
    })?;
    active.written_bytes += incoming_bytes;
    Ok(())
}
