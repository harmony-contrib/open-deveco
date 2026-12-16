# 模块文档：`open-deveco-log`（`crates/log`）

- **路径**：[../crates/log/](../crates/log/)
- **定位**：实现 `LogService` Trait，提供 `Info` / `Warning` / `Error` 三级磁盘 `.log` 文件记录、按天与按体积轮转、运行期无锁切换以及标准 `log` crate 全局桥接。
- **关键依赖**：`open-deveco-core`、`log`、`dirs`、`serde`。

---

## 1. 文件结构

| 文件 | 职责 |
| :--- | :--- |
| [../crates/log/src/lib.rs](../crates/log/src/lib.rs) | `LogLevel`、`LogConfig`、`FileLogger`、`LogService` 实现与 `init_global_logger` / `set_global_level` |
| [../crates/log/src/time.rs](../crates/log/src/time.rs) | 零外部依赖 UTC 日期与毫秒级时间戳格式化（`UtcTimestamp`） |

---

## 2. 核心设计约定

1. **记录等级与默认模式**：
   - `LogLevel::Info`：记录 `Info` / `Warning` / `Error`
   - `LogLevel::Warning`：记录 `Warning` / `Error`
   - `LogLevel::Error`：**默认模式**，仅记录 `Error`
   - 通过 `AtomicU8` 存储当前等级，切级实时生效且同步更新 `log::set_max_level(...)`。
2. **文件组织与轮转**：
   - 默认目录：`default_log_dir()` -> `<data_local_dir>/open-deveco/logs/`。
   - 文件命名：`open-deveco-YYYY-MM-DD.log`（按天合并）；单文件超过 `max_file_bytes`（默认 `10 MiB`）自动轮转为 `.1.log` ~ `.5.log`。
   - 写入格式：`[2026-12-16T01:59:45.123Z] [ERROR] [target] message`，每次写入后立即 `flush()`。
3. **协同使用方式**：
   - 各业务 Crate 只需依赖 `log.workspace = true` 并调用 `log::info!` / `log::warn!` / `log::error!`；
   - 宿主启动时调用 `init_global_logger` 统一接管（自动屏蔽第三方库 `Debug`/`Trace` 噪声）。
4. **测试命令**：`cargo test -p open-deveco-log -j 1 -- --test-threads=1`
