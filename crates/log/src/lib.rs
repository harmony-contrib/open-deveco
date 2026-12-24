//! `open-deveco-log` 独立日志记录模块。
//!
//! 职责：
//! - 提供 `Info` / `Warning` / `Error` 三级日志文件记录（默认 `Error`）；
//! - 支持运行时通过设置动态切换记录等级；
//! - 支持按天分文件与单文件大小上限自动轮转；
//! - 提供与标准 `log` crate 对接的全局 Logger 适配器，便于后续接入各独立业务模块。

mod config;
pub mod diagnostics;
mod file_logger;
mod global;
mod level;
mod time;

pub use config::{LogConfig, default_log_dir};
pub use file_logger::FileLogger;
pub use global::{global_level, global_logger, init_global_logger, set_global_level};
pub use level::{LogLevel, parse_level};

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    use open_deveco_core::LogService;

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
        assert!(
            logger
                .warning("project", "missing optional app.json5 field")
                .unwrap()
        );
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
    fn recent_errors_reads_only_formatted_errors_and_includes_later_records() {
        let dir = temp_log_dir("recent_errors");
        let cfg = LogConfig {
            log_dir: dir.clone(),
            level: LogLevel::Info,
            also_stderr: false,
            ..LogConfig::default()
        };
        let logger = FileLogger::new(cfg).expect("logger should initialize");
        logger.info("ui", "not an error").unwrap();
        logger.error("build", "first failure").unwrap();
        logger.warning("device", "also not an error").unwrap();
        logger.error("dap", "second failure").unwrap();

        assert!(LogService::supports_recent_errors(&logger));
        let errors = logger.read_recent_errors(10).unwrap();
        assert_eq!(errors.len(), 2, "{errors:?}");
        assert!(errors[0].contains("dap") && errors[0].contains("second failure"));
        assert!(errors[1].contains("build") && errors[1].contains("first failure"));
        assert!(errors.iter().all(|line| !line.contains("not an error")));
        assert_eq!(LogService::recent_errors(&logger, 1).unwrap().len(), 1);
        assert!(logger.read_recent_errors(0).unwrap().is_empty());

        logger.error("ui", "third failure").unwrap();
        let refreshed = LogService::recent_errors(&logger, 1).unwrap();
        assert_eq!(refreshed.len(), 1);
        assert!(refreshed[0].contains("third failure"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn recent_errors_surfaces_an_unreadable_log_directory() {
        let dir = temp_log_dir("recent_errors_fail");
        let logger = FileLogger::new(LogConfig {
            log_dir: dir.clone(),
            ..LogConfig::default()
        })
        .expect("logger should initialize");
        fs::remove_dir_all(&dir).unwrap();
        assert!(logger.read_recent_errors(10).is_err());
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
                .info(
                    "rotation",
                    &format!("log entry number {idx} with enough padding bytes"),
                )
                .unwrap();
        }

        let files = logger.list_log_files().unwrap();
        assert!(
            files.len() >= 2,
            "expected rotated log files, got {files:?}"
        );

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
        assert!(
            lines
                .iter()
                .any(|l| l.contains("[ERROR]") && l.contains("recorded error"))
        );
        assert!(
            lines
                .iter()
                .any(|l| l.contains("[WARN]") && l.contains("recorded warning"))
        );
        assert!(
            lines
                .iter()
                .any(|l| l.contains("[INFO]") && l.contains("recorded info"))
        );
        assert!(!lines.iter().any(|l| l.contains("ignored")));

        let _ = fs::remove_dir_all(&dir);
    }
}
