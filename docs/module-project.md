# 模块文档：`open-deveco-project`（`crates/project`）

- **路径**：[../crates/project/](../crates/project/)
- **定位**：实现 `ProjectService` Trait，负责鸿蒙工程识别、目录树安全读写、`$r()` 资源索引、结构大纲提取、OHPM 仓库检索与 `oh-package.json5` 依赖管理、SQLite 持久化、工具链自动探测与磁盘监听。
- **关键依赖**：`open-deveco-core`、`rusqlite`（`bundled`）、`json5`、`serde_json`、`ureq`（`rustls`）、`notify`、`dirs`、`log`。

---

## 1. 文件结构

| 文件 | 职责 |
| :--- | :--- |
| [../crates/project/src/lib.rs](../crates/project/src/lib.rs) | `ProjectManager` 封装及 `ProjectService` 实现与集成日志埋点 |
| [../crates/project/src/scanner.rs](../crates/project/src/scanner.rs) | 工程解析（`detect_project`）、文件树与安全路径 CRUD、`$r()` 索引（`index_resources` / `resolve_resource`）与大纲提取（`extract_outline`） |
| [../crates/project/src/db.rs](../crates/project/src/db.rs) | `ProjectDb`（SQLite `recent_projects` 与 `settings` 表：工具链、`ui.locale`、`log.level`） |
| [../crates/project/src/toolchain.rs](../crates/project/src/toolchain.rs) | `detect_toolchain_settings` 自动探测 SDK、`JAVA_HOME`、`ohpm`/`ohpm-rs`、`hvigorw`、`hdc`、`node` |
| [../crates/project/src/ohpm.rs](../crates/project/src/ohpm.rs) | 多模块 `oh-package.json5` 扫描与增删改、官方/自建 OHPM 在线仓库搜索分页（参考 `dove-ohos/ohpm_dashboard`） |
| [../crates/project/src/watcher.rs](../crates/project/src/watcher.rs) | `WorkspaceWatcher` 基于 `notify` 的工作区监听与构建缓存过滤 |

---

## 2. 协作者注意事项

- **SQLite 数据库路径**：默认位于 `<data_local_dir>/open-deveco/open-deveco.db`（由 `db::default_db_path()` 生成）。单元测试请使用 `ProjectManager::with_db_path(...)` 指向临时目录，避免污染本机用户配置。
- **路径安全边界**：`create_project_entry`、`delete_project_entry` 等写删接口会校验相对路径不得逃逸 `workspace_root`。
- **Phase 4 / 6 扩展点**：
  - 后续引入 `ohosvscode/project-detector` 或更精细的 `resources/` 限定符（qualifiers）匹配时，只需替换 `scanner.rs` 内部实现，保持 `ProjectService` 不变。
- **测试命令**：`cargo test -p open-deveco-project -j 1`
