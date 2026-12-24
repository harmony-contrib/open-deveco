# 模块文档：`open-deveco-log`（`crates/log`）

- **路径**：[../crates/log/](../crates/log/)
- **定位**：实现 `LogService` Trait，提供 `Info` / `Warning` / `Error` 三级磁盘 `.log` 文件记录、按天与按体积轮转、运行期无锁切换以及标准 `log` crate 全局桥接。
- **关键依赖**：`open-deveco-core`、`log`、`dirs`、`serde`。

---

## 1. 文件结构

| 文件 | 职责 |
| :--- | :--- |
| [../crates/log/src/lib.rs](../crates/log/src/lib.rs) | 模块声明与公开项重导出（`FileLogger`、`LogConfig`、`LogLevel`、`parse_level`、`default_log_dir`、`init_global_logger`、`global_logger`、`set_global_level`、`global_level`）及原有集成测试 |
| [../crates/log/src/level.rs](../crates/log/src/level.rs) | `LogLevel` 枚举（`impl` / `Display` / `FromStr`）与 `parse_level` |
| [../crates/log/src/config.rs](../crates/log/src/config.rs) | 日志配置 `LogConfig`（含 `Default`）与默认日志目录 `default_log_dir` |
| [../crates/log/src/file_logger.rs](../crates/log/src/file_logger.rs) | `FileLogger`（`Debug` 与固有实现）、`LogService` 实现、`ActiveWriter` / `LoggerInner` 与按天/按体积轮转写入（`open_append_writer` / `rotate_log_files` / `write_line_to_file`） |
| [../crates/log/src/global.rs](../crates/log/src/global.rs) | 全局日志器 `GLOBAL_LOGGER`、`GlobalLogAdapter` 标准 `log` 桥接与 `init_global_logger` / `global_logger` / `set_global_level` / `global_level` |
| [../crates/log/src/time.rs](../crates/log/src/time.rs) | 零外部依赖 UTC 日期与毫秒级时间戳格式化（`UtcTimestamp`） |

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
4. **测试命令**：`cargo test -p open-deveco-log -- --test-threads=1`

## 3. 本地诊断

通过「设置 → 外观与行为 → 日志」查看最近 30 条错误，或从「帮助」打开日志目录和导出诊断包。界面通过 `LogService::recent_errors` 读取；`FileLogger` 在读取前刷新写入缓冲并委托 `diagnostics::recent_errors`，先读当天活跃日志，再按轮转顺序向前查找，替换用户主目录并筛除疑似含凭据的行。`LogService::supports_recent_errors` 标明宿主是否接入该能力，未接入时界面说明读取不可用并禁用刷新，日志记录等级设置保持可用。读取失败与读取成功但无错误分别返回，不会把失败显示成空结果。

`diagnostics::diagnostic_bundle` 在日志目录中创建 ZIP。查找范围仅限最近七个符合日期与轮转命名的常规日志文件，每个读取末尾至多 1 MiB。压缩包包含 IDE 版本、操作系统、架构、已启用插件的 ID 和版本，以及日志时间、级别、模块和单行脱敏正文。正文使用与最近错误相同的脱敏规则，每条至多 1024 个字符。日志可能包含编译器输出和代码片段，分享前请先检查。工程文件、崩溃报告、其他文件和符号链接不参与收集。

`diagnostics::record_panic` 将故障位置、脱敏的首行消息和不含路径的栈信息保存为本地报告。分享前应自行检查内容。导出完成后 IDE 在文件管理器中定位诊断包。
