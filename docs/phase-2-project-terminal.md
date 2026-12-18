# Phase 2：工程深度模型、文件监听与内置 PTY 终端

- **状态**：已完成
- **主要 Crate**：`crates/project`、`crates/device`、`crates/core`、`crates/ui`

---

## 1. 工程深度解析与磁盘管理（`crates/project`）

- **配置深度解析（[../crates/project/src/scanner/detect.rs](../crates/project/src/scanner/detect.rs)）**：
  - `detect_project` 解析 `oh-package.json5`、`AppScope/app.json5`、`build-profile.json5` 及各模块 `src/main/module.json5`，提取 `bundleName`、模块类型（`Entry` / `Feature` / `Har` / `Hsp`）、`targets`、`abilities`、`deviceTypes` 与 SDK 版本字段。
- **真实目录树与安全 CRUD**：
  - `list_project_files` 扫描真实工程目录树（过滤构建缓存与隐藏噪声目录）。
  - `read_project_file`、`write_project_file`、`rename_project_file`、`create_project_entry`、`delete_project_entry` 均带工作区路径边界校验，防止目录穿越。
- **`$r()` 资源索引与结构大纲**：
  - `index_resources` 与 `resolve_resource` 扫描 `resources/`（`string.json`、`color.json`、`float.json`、`media/` 等）并建立 `$r('app.<kind>.<name>')` 索引，支持左侧 `Resource ($r)` 面板点击跳转。
  - `extract_outline` 提取 ArkTS / TypeScript / JSON5 / C++ / Cangjie 结构符号，驱动左侧 `Structure` 面板。
- **磁盘变更监听（[../crates/project/src/watcher.rs](../crates/project/src/watcher.rs)）**：
  - 基于 `notify` 监听工作区增删改事件并屏蔽 `build/`、`.hvigor/`、`oh_modules/` 等缓存目录，UI 每 500ms 轮询自动刷新工程树。

---

## 2. SQLite 持久化与工具链探测（`crates/project`）

- **本地数据库（[../crates/project/src/db.rs](../crates/project/src/db.rs)）**：
  - 存储于跨平台应用数据目录 `<data_local_dir>/open-deveco/open-deveco.db`。
  - `recent_projects` 表保存历史打开/导入的项目列表；`settings` 表保存 `toolchain.*`、`ui.locale` 与 `log.level`。
- **SDK 与命令行工具探测（[../crates/project/src/toolchain.rs](../crates/project/src/toolchain.rs)）**：
  - 自动探测 `DEVECO_SDK_HOME` / `OHOS_SDK_HOME` / 常见安装路径、`JAVA_HOME` 及 `ohpm` / `hvigorw` / `hdc` / `node`，并接入欢迎页「SDK 与工具链设置」弹窗。

---

## 3. 交互式伪终端（`crates/device/src/terminal.rs`）

- 基于 `portable-pty` 实现 `PtyTerminalManager`（实现 `TerminalService` Trait）。
- [终端面板](../crates/ui/src/panels/terminal.rs) 为每个标签挂载一个 `nsh_ghostty::ghostty_terminal()`，首次测量网格时启动 Shell，后续通过 `resize_session` 同步行列数。切换工具窗口或收起面板时保留会话及滚动历史。
- 在编辑器标签的右键菜单选择「在新终端中打开所在目录」会创建独立会话，直接传递工作目录。切换工程时关闭旧工程的会话。
