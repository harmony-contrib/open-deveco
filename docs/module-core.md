# 模块文档：`open-deveco-core`（`crates/core`）

- **路径**：[../crates/core/](../crates/core/)
- **定位**：全工作区唯一共享抽象层，**不得依赖任何业务模块**。
- **外部依赖**：无（纯 Rust 标准库）。

---

## 1. 文件结构

| 文件 | 职责 |
| :--- | :--- |
| [../crates/core/src/lib.rs](../crates/core/src/lib.rs) | 导出错误类型、领域模型 DTO 与全部服务 Trait |
| [../crates/core/src/error.rs](../crates/core/src/error.rs) | 统一错误枚举 `CoreError`（`NotImplemented` / `InvalidInput` / `ProcessFailed` / `Internal`）与 `CoreResult<T>` |
| [../crates/core/src/model/mod.rs](../crates/core/src/model/mod.rs) | 声明领域子模块并统一重导出全部跨模块数据 DTO |
| [../crates/core/src/model/lsp.rs](../crates/core/src/model/lsp.rs) | LSP 领域 DTO（`LanguageId`、诊断、补全、位置范围、跳转、悬浮，以及 `WorkspaceEdit` / `TextEdit` / `FileEdit` / `CodeAction` / `SignatureHelp` / `InlayHint` / `FoldingRange` / `WorkspaceSymbol`） |
| [../crates/core/src/model/project.rs](../crates/core/src/model/project.rs) | 工程与工具链领域 DTO（模块、工程信息、模板配置、全文检索、本地历史、Git 提交、资源索引、大纲、工具链设置、语言工具链报告、OHPM 分作用域依赖与仓库） |
| [../crates/core/src/model/build.rs](../crates/core/src/model/build.rs) | 构建与签名领域 DTO（`BuildTarget`、`BuildArtifact`、`SigningConfig`、`BuildRequest`、`BuildReport`） |
| [../crates/core/src/model/device.rs](../crates/core/src/model/device.rs) | 设备与诊断领域 DTO（`HiLogLevel`、`HiLogEntry`、`LaunchConfig`、`DeviceState`、`DeviceInfo`、`UiInspectorNode`、`FaultLogSummary`） |
| [../crates/core/src/model/debug.rs](../crates/core/src/model/debug.rs) | 调试领域 DTO（后端类型、断点、栈帧、作用域、变量与调试会话快照/配置/句柄） |
| [../crates/core/src/model/event.rs](../crates/core/src/model/event.rs) | 事件、预览与性能分析领域 DTO（`IdeEvent`、`LogRecordLevel`、`PreviewState`、`PreviewNode`、`PreviewSnapshot`、`ProfileSampleKind`、`ProfileHotspot`、`ProfileReport`） |
| [../crates/core/src/services.rs](../crates/core/src/services.rs) | 跨模块服务接口 Trait 与聚合容器 `AppServices` |

---

## 2. 核心领域模型与服务容器

### 2.1 `AppServices`（12 个后端抽象服务）

`AppServices`（[../crates/core/src/services.rs](../crates/core/src/services.rs)）持有 12 个后端抽象引用，由宿主入口（如 `crates/desktop`）装配并注入 `crates/ui`：

- `lsp: Arc<dyn LspService>` — 文档同步、格式化、Lint、补全、Hover、定义跳转、查找引用（`references`）、符号重命名（`rename` → `WorkspaceEdit`）、Code Actions、签名帮助、Inlay Hints、折叠范围、工作区符号与 `$r()` 资源索引注入（`update_resource_index`）
- `project: Arc<dyn ProjectService>` — 工程解析、多模板脚手架创建（`create_project`）、文件 CRUD、`$r()` 索引、大纲、工作区全文检索（`search_workspace_text`）、OHPM 模块与分作用域依赖读写（`update_ohpm_dependency_scoped`）及私服地址持久化、SQLite 历史/设置/本地历史快照（`save_local_history` / `list_local_history`）、Git 操作（`git_branch` / `git_clone` / `git_file_history` / `git_diff_file` / `git_show_file_at_commit` / `git_rollback_file`）与磁盘监听
- `build: Arc<dyn BuildService>` — `run_sync` / `run_build` / `run_ohpm_install` / `drain_output` / `cancel_active`
- `device: Arc<dyn DeviceService>` — `configure_toolchain` / `list_devices` / `install_package` / `launch_ability` / `port_forward` / `resolve_pid` / `start_hilog` / `drain_hilog` / `stop_hilog` / `dump_ui_layout` / `pull_fault_logs`
- `dap: Arc<dyn DapService>` — DAP/CDP 调试会话管理、断点与单步求值（Phase 5）
- `preview: Arc<dyn PreviewService>` — 预览器状态、启停与结构化快照渲染 `render_snapshot`（Phase 6）
- `profiler: Arc<dyn ProfilerService>` — 性能采样启停、最新报告查询 `latest_report` 与 `.cpuprofile` 解析 `parse_cpuprofile`（Phase 6）
- `terminal: Arc<dyn TerminalService>` — PTY 会话开/写/调整尺寸/读取/关闭
- `log: Arc<dyn LogService>` — 日志记录等级切换、目录查询与文件日志读写
- `cj: Arc<dyn LanguageToolchainService>` — 仓颉（`open-deveco-cj`）工具链探测与命令预览
- `rs: Arc<dyn LanguageToolchainService>` — 鸿蒙 Rust（`open-deveco-rs`）工具链探测与命令预览
- `cpp: Arc<dyn LanguageToolchainService>` — C/C++ Native NDK（`open-deveco-cpp`）工具链探测与命令预览

### 2.2 Phase 6 新增核心 DTO（`model/`）

- **OHPM 依赖作用域**：`OhpmDepScope`（`Dependencies` / `DevDependencies` / `DynamicDependencies`），`OhpmModuleDeps` 同步扩展 `dev_dependencies` 与 `dynamic_dependencies`。
- **工程模板与新建**：`ProjectTemplateKind`（`EmptyAbility` / `AtomicService` / `NativeCpp` / `RustNative` / `CangjieInterop`）、`NewProjectConfig`。
- **全文检索与版本控制**：`WorkspaceSearchMatch`、`LocalHistoryEntry`、`GitCommitEntry`。
- **Previewer / Inspector / Profiler**：`PreviewNode`、`PreviewSnapshot`、`UiInspectorNode`、`FaultLogSummary`、`ProfileHotspot`、`ProfileReport`。

---

## 3. 协同修改约定

- **只放契约，不放实现**：禁止在 `crates/core` 中引入文件解析库、数据库驱动或子进程调用。
- **演进 Trait 时优先提供默认方法或同步更新所有实现方**：修改 Trait 签名后需检查 `crates/ui/src/services.rs` 中的 `FallbackStub` 以及对应业务 Crate。
- **测试命令**：`cargo test -p open-deveco-core -j 1`
