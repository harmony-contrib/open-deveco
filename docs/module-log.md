# 模块文档：`open-deveco-log`（`crates/log`）

- **路径**：[../crates/log/](../crates/log/)
- **定位**：实现 `LogService` Trait，提供 `Info` / `Warning` / `Error` 三级磁盘 `.log` 文件记录、按天与按体积轮转、运行期无锁切换以及标准 `log` crate 全局桥接。
- **关键依赖**：`open-deveco-core`、`log`、`dirs`、`serde`。

---

## 1. 文件结构

| 文件 | 职责 |
| :--- | :--- |
| [../crates/log/src/lib.rs](../crates/log/src/lib.rs) | 模块声明与公开项重导出（`FileLogger`、`LogConfig`、`LogLevel`、`parse_level`、`default_log_dir`、`init_global_logger`、`global_logger`、`set_global_level`、`global_level`，以及诊断包 `export_bundle` / `sanitize_line` / `recent_error_lines` / 崩溃报告读写）及原有集成测试 |
| [../crates/log/src/level.rs](../crates/log/src/level.rs) | `LogLevel` 枚举（`impl` / `Display` / `FromStr`）与 `parse_level` |
| [../crates/log/src/config.rs](../crates/log/src/config.rs) | 日志配置 `LogConfig`（含 `Default`）与默认日志目录 `default_log_dir` |
| [../crates/log/src/file_logger.rs](../crates/log/src/file_logger.rs) | `FileLogger`（`Debug` 与固有实现）、`LogService` 实现、`ActiveWriter` / `LoggerInner` 与按天/按体积轮转写入（`open_append_writer` / `rotate_log_files` / `write_line_to_file`） |
| [../crates/log/src/global.rs](../crates/log/src/global.rs) | 全局日志器 `GLOBAL_LOGGER`、`GlobalLogAdapter` 标准 `log` 桥接与 `init_global_logger` / `global_logger` / `set_global_level` / `global_level` |
| [../crates/log/src/time.rs](../crates/log/src/time.rs) | 零外部依赖 UTC 日期与毫秒级时间戳格式化（`UtcTimestamp`） |
| [../crates/log/src/bundle.rs](../crates/log/src/bundle.rs) | 诊断包脱敏与 ZIP 导出（`export_bundle`）、最近错误提取、崩溃报告读写与脱敏函数 `sanitize_line` |

---

## 2. 核心设计约定

1. **记录等级与默认模式**：
   - `LogLevel::Info`：记录 `Info` / `Warning` / `Error`
   - `LogLevel::Warning`：记录 `Warning` / `Error`
   - `LogLevel::Error`：**默认模式**，仅记录 `Error`
   - 通过 `AtomicU8` 存储当前等级，切级实时生效且同步更新 `log::set_max_level(...)`。
2. **文件组织与轮转**：
   - 默认目录：`default_log_dir()` -> `<data_local_dir>/open-deveco/logs/`。使用[便携配置](module-core.md)时写入 `OPEN_DEVECO_HOME/logs`，目录不可用时桌面宿主尝试同一配置的缓存目录。
   - 文件命名：`open-deveco-YYYY-MM-DD.log`（按天合并）；单文件超过 `max_file_bytes`（默认 `10 MiB`）自动轮转为 `.1.log` ~ `.5.log`。
   - 写入格式：`[2026-12-16T01:59:45.123Z] [ERROR] [target] message`，每次写入后立即 `flush()`。
3. **协同使用方式**：
   - 各业务 Crate 只需依赖 `log.workspace = true` 并调用 `log::info!` / `log::warn!` / `log::error!`；
   - 宿主启动时调用 `init_global_logger` 统一接管（自动屏蔽第三方库 `Debug`/`Trace` 噪声）。
4. **诊断包与崩溃报告**：`export_bundle` 仅打包 manifest 与脱敏日志（替换主目录与常见令牌，跳过超出体积预算的文件），不读取工程源码；`crash_report_path` 位于日志目录，供宿主 panic hook 写入、下次启动读取。
5. **测试命令**：`cargo test -p open-deveco-log -- --test-threads=1`
