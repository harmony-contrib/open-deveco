# `open-deveco-ui`（`crates/ui`）

基于 **NSH（`nsh-core` + `nsh-base` + `nsh-ghostty`）** 的平台无关 IDE 界面层：负责欢迎启动页、DevEco 风格三栏工作区、独立工具窗口、多标签/拆分编辑器、停靠功能面板与全局响应式状态仓库。

- **依赖边界**：仅依赖 `open-deveco-core` 抽象层与 `nsh-core` / `nsh-base` / `nsh-ghostty`（以及 `log`、`serde-saphyr`、`serde_json`），不直接依赖 `nsh-platform-*`，不启动子进程、不解析 AST / LSP / 设备协议。
- **宿主关系**：桌面端由 `crates/desktop` 通过 `nsh-platform-gpui` 驱动；未来鸿蒙端可复用同一套 `crates/ui` 接入 `nsh-platform-harmonyos`。
- **服务注入**：所有后端能力通过 `open_deveco_core::AppServices` 注入（见 [src/services.rs](src/services.rs)），无头运行时使用 `FallbackStub`。

---

## 目录结构

```text
crates/ui/
├── Cargo.toml
├── build.rs                        # 生成具名 Lucide SVG 常量
├── README.md
└── src/
    ├── lib.rs                      # App() 根组件、全局初始化、主窗口属性与独立窗口挂载
    ├── controls.rs                 # 通用 NSH 基础控件封装
    ├── theme.rs                    # DevEco 暗色语义主题
    ├── icons.rs                    # Lucide 图标类型与应用品牌标识
    ├── i18n.rs                     # 4 语种 YAML 加载与响应式翻译
    ├── highlighter.rs              # ArkTS / TypeScript 增量语法高亮器
    ├── services.rs                 # AppServices 注入点与 FallbackStub
    ├── welcome.rs                  # 欢迎启动页
    ├── workspace.rs                # 主工作区骨架装配（可拖拽三栏 + 底栏 + 状态栏）
    ├── windows/                    # 独立工具窗口
    │   ├── mod.rs
    │   ├── ohpm.rs
    │   ├── device.rs
    │   └── settings.rs
    ├── panels/                     # 工作区停靠功能面板（一面板一文件）
    │   ├── mod.rs
    │   ├── project_tree.rs
    │   ├── resource_index.rs
    │   ├── structure_outline.rs
    │   ├── search.rs
    │   ├── build_logs.rs
    │   ├── problems.rs
    │   ├── hilog.rs
    │   ├── debug.rs
    │   ├── terminal.rs
    │   ├── terminal/               # Ghostty 网格、PTY 会话与无头测试
    │   ├── references.rs
    │   ├── previewer.rs
    │   ├── inspector.rs
    │   └── profiler.rs
    ├── editor/                     # 多标签与拆分编辑器
    │   ├── mod.rs
    │   ├── pane.rs
    │   └── tab_menu.rs
    ├── modals/                     # 模态弹窗（文件操作 / LSP 交互 / 工程向导 / 历史与 Git）
    │   ├── mod.rs
    │   ├── entry.rs
    │   ├── lsp.rs
    │   └── dialogs.rs
    └── store/                      # IdeState 响应式状态仓库（按领域拆分）
        ├── mod.rs
        ├── project.rs
        ├── editor.rs
        ├── build.rs
        ├── device.rs
        ├── debug.rs
        ├── lsp.rs
        ├── ohpm.rs
        ├── terminal.rs
        └── settings.rs
```

---

## 顶层入口与基础设施

| 文件 | 职责 |
| :--- | :--- |
| [src/lib.rs](src/lib.rs) | `App()` 根组件：应用 IDE 主题、注册 ArkTS 高亮器、初始化 i18n；通过 `desktop_window().id("main")` 设置隐藏系统标题栏（34px）、`min_size(840, 560)` 与 `QuitMode::LastWindowClosed`；按 `AppScreen` 在 `welcome_screen` 与 `workspace_shell` 之间切换；挂载新建项目/克隆仓库弹窗及独立窗口（`windows::{ohpm_window, device_window, settings_window}`）；提供 `native_module("open-deveco/ui")` 注册入口与无头界面测试。 |
| [src/controls.rs](src/controls.rs) | 复用 NSH 样式化控件封装：`lucide_icon`、`primary_button` / `secondary_button` / `icon_button`、`stripe_button` / `bottom_stripe_button`、`tab_item`、`config_chip`、`top_menu` / `menu_action` / `context_submenu`、`with_context_menu` 等。 |
| [src/theme.rs](src/theme.rs) | DevEco 暗色语义主题 Token（`apply_ide_theme`），供全部视图与控件消费。 |
| [src/icons.rs](src/icons.rs) | 提供 `Lucide` 类型并内嵌应用标识 `assets/icon.svg`。 |
| [src/i18n.rs](src/i18n.rs) | 内嵌 `locales/{zh-CN,zh-TW,en,ru}.yaml` 解析、`LanguageOption`、响应式 `tr` / `tr_string`、`init_i18n` / `apply_locale`。 |
| [src/highlighter.rs](src/highlighter.rs) | `ArkTsHighlighter` 增量行级高亮器（`import`/`from`/`as`、包名字符串、装饰器、ArkTS 类型关键字），通过 `register_ide_languages()` 注册。 |
| [src/services.rs](src/services.rs) | `set_app_services` / `app_services` 全局注入点、`WorkspaceShellState` 后端状态快照与无头默认 `FallbackStub`。 |
| [src/welcome.rs](src/welcome.rs) | 欢迎启动页 `welcome_screen()`：左侧导航 `Projects / Customize / Diagnose / Learn`，右侧对应内容区（新建/打开/克隆工程、最近项目搜索与移除、语言与日志等级、工具链入口、LSP 诊断、架构说明）。 |
| [src/workspace.rs](src/workspace.rs) | 主工作区骨架装配 `workspace_shell()`：菜单标题栏（`menu_bar_row`）、面包屑与运行配置工具栏（`run_toolbar`）、左右工具竖条、`h_resizable` 左/中/右三栏、`v_resizable` 三栏与全宽底部面板、左侧工具条下方的工具窗口入口、状态栏（Git 分支、光标行列、诊断计数与状态提示）；挂载文件操作、本地历史与 Git 弹窗；注册快捷键（`Ctrl+F4` / `Mod+S` / `Ctrl+Alt+L`）与 500ms / 120ms 轮询定时器。 |

### 使用具名图标

在视图中导入 `crate::icons::Lucide`，将图标直接传给按钮或 `lucide_icon`。图标名采用 PascalCase，例如 `folder-open` 对应 `Lucide::FolderOpen`。

```rust
lucide_icon(Lucide::Search, 15.0, || color(theme().muted_foreground))
```

需要随状态切换时，第一个参数可以传入 `move || if expanded() { Lucide::FolderOpen } else { Lucide::Folder }`。SVG 使用 `currentColor` 跟随控件配色。

[build.rs](build.rs) 从工作区锁定的 `lucide-static-svg` 生成独立常量。新增调用只需引用名称，无需维护映射表。升级图集时更新根目录的依赖版本、锁文件和[许可说明](../../assets/lucide.LICENSE)，再运行 UI 测试检查图集。

### 工作区布局与可拖拽分栏

- 左侧工程面板初始宽度为 `252px`，可切换工程、提交、资源、结构和搜索视图。
- 中间编辑区占用剩余宽度。底部工具窗口默认收起，展开时横跨三栏，初始高度为 `232px`。
- 右侧辅助栏初始宽度为 `300px`，承载 `Previewer / Inspector / Profiler`。工程打开时默认收起预览器，点击右侧图标或使用工具菜单可打开。
- 编辑器拆分区域通过 `resizable_panel_group` 支持水平（向右拆分）与垂直（向下拆分）比例拖拽；调试面板内部三栏同样支持横向拖拽。

---

## 独立工具窗口（`windows/`）

`windows/mod.rs` 提供统一的 `tool_window(...)`（封装 `nsh_core::element::desktop::window`，含隐藏系统标题栏、默认尺寸、`restore_bounds(true)` 与 `open` / `on_open_change` 双向同步）以及 `window_title_bar(...)`。桌面端渲染为可同时开启、独立拖动调尺寸的 OS 窗口；非桌面端由 NSH 自动回退为内联渲染。

| 文件 | 入口 / 职责 |
| :--- | :--- |
| [src/windows/mod.rs](src/windows/mod.rs) | 窗口宿主层：`tool_window`、`window_title_bar` 与 `ohpm` / `device` / `settings` 窗口导出。 |
| [src/windows/ohpm.rs](src/windows/ohpm.rs) | `ohpm_window()`：独立 OHPM 包管理窗口（`880 x 620`，左右双栏可拖拽）。左侧在线仓库检索、快捷词、自定义私服地址持久化、上一页/下一页分页与已安装/可更新徽章；右侧支持模块芯片切换、`dependencies`/`devDependencies`/`dynamicDependencies` 分作用域、手动添加依赖、已安装过滤与快速打开 `oh-package.json5`。 |
| [src/windows/device.rs](src/windows/device.rs) | `device_window()`：独立设备管理窗口（`740 x 500`）。设备列表与在线/离线/未授权状态、目标设备选择、刷新、HiLog 启停以及跳转到底部 HiLog 面板。 |
| [src/windows/settings.rs](src/windows/settings.rs) | `settings_window()`：独立 SDK 与工具链设置窗口（`600 x 560`，`WindowKind::Dialog`）。分组卡片编辑 `SDK / arkdown / hdc / node / JAVA_HOME`，集成原生 `OpenDialog` 浏览选择、实时路径校验状态徽章、自动探测、取消与保存。 |

独立窗口的开合状态保存在 `store` 中：`show_ohpm_window` / `show_device_window` / `show_settings_modal`。

---

## 停靠功能面板（`panels/`）

| 文件 | 入口 / 职责 |
| :--- | :--- |
| [src/panels/mod.rs](src/panels/mod.rs) | 模块汇总、右侧共享辅助函数与 `pub use` 导出。 |
| [src/panels/project_tree.rs](src/panels/project_tree.rs) | `left_explorer_panel()`：左栏容器（标题、新建/定位/折叠/刷新/隐藏按钮），按 `LeftToolTab` 切换工程树、资源索引、结构大纲与工作区全文搜索面板。 |
| [src/panels/resource_index.rs](src/panels/resource_index.rs) | `resource_index_body()`：`$r()` 资源索引列表与点击打开。 |
| [src/panels/structure_outline.rs](src/panels/structure_outline.rs) | `structure_outline_body()`：当前文件结构大纲。 |
| [src/panels/search.rs](src/panels/search.rs) | `search_panel_body()`：工作区全文检索面板（区分大小写切换、后台异步检索、结果高亮与点击跳转到行/列）。 |
| [src/panels/build_logs.rs](src/panels/build_logs.rs) | `logs_panel()`：底部 Build 构建输出日志。 |
| [src/panels/problems.rs](src/panels/problems.rs) | `problems_panel()`：诊断问题列表与点击定位。 |
| [src/panels/hilog.rs](src/panels/hilog.rs) | `hilog_panel()`：HiLog 实时日志流、级别/关键字过滤与启停控制。 |
| [src/panels/debug.rs](src/panels/debug.rs) | `debug_panel()`：断点调试面板，含求值输入条与可拖拽三栏（调用栈 / 变量 / 控制台）。 |
| [src/panels/terminal.rs](src/panels/terminal.rs) | `terminal_panel()`：多会话工具栏与查找。[session.rs](src/panels/terminal/session.rs) 通过 `TerminalService` 连接 Ghostty 画布和 PTY。 |
| [src/panels/references.rs](src/panels/references.rs) | `references_panel()`：LSP 查找引用结果列表，点击跳转到对应文件行列。 |
| [src/panels/previewer.rs](src/panels/previewer.rs) | `previewer_body()`：ArkUI Previewer 面板（Phone/Foldable/Tablet 设备形态切换、`.ets` 声明式快照树渲染、`@State` 徽章与 `rich_previewer` 探测状态）。 |
| [src/panels/inspector.rs](src/panels/inspector.rs) | `inspector_body()`：ArkUI Inspector 面板（异步 `uitest dumpLayout` 抓取、节点过滤、`v_resizable` 组件树与选中节点属性表）。 |
| [src/panels/profiler.rs](src/panels/profiler.rs) | `profiler_body()`：Profiler 与 FaultLog 面板（CPU/Heap/Trace 采样控制、`.cpuprofile` 导入与热点占比条、设备 FaultLog 拉取与展开详情）。 |

---

## 编辑器与弹窗

| 文件 | 入口 / 职责 |
| :--- | :--- |
| [src/editor/pane.rs](src/editor/pane.rs) | `editor_pane()`：多标签栏（固定、关闭控制组、水平/垂直拆分）与主/分屏编辑器视图（`resizable_panel_group`），绑定 LSP 诊断、补全、Hover、定义跳转、折叠范围、光标行列同步、Code Action 请求、Signature Help 浮层与断点装饰。 |
| [src/editor/tab_menu.rs](src/editor/tab_menu.rs) | `tab_context_menu_items()`：标签页右键菜单（路径复制、固定/拆分、重命名、本地历史与 Git 差异/回滚入口等）。 |
| [src/editor/mod.rs](src/editor/mod.rs) | 模块导出。 |
| [src/modals/entry.rs](src/modals/entry.rs) | 轻量文件操作弹窗：`rename_modal()`、`new_entry_modal()`、`delete_confirm_modal()`。 |
| [src/modals/lsp.rs](src/modals/lsp.rs) | LSP 交互弹窗：`rename_symbol_modal()`、`code_actions_modal()`、`workspace_symbol_modal()`。 |
| [src/modals/dialogs.rs](src/modals/dialogs.rs) | 工程与版本控制弹窗：`new_project_modal()`（5 套模板）、`clone_repo_modal()`（异步克隆与目录推断）、`local_history_modal()`（标签快照与 Diff 恢复）、`git_modal()`（提交历史、工作区 Diff 与回滚）。 |
| [src/modals/mod.rs](src/modals/mod.rs) | 模块导出。 |

---

## 响应式状态仓库（`store/`）

`IdeState` 为全局响应式状态；各子模块通过 `mod.rs` 的 `pub use` 统一导出，调用端保持 `store::xxx` API 不变。

| 文件 | 职责 |
| :--- | :--- |
| [src/store/mod.rs](src/store/mod.rs) | `IdeState` 聚合字段、共享枚举（`AppScreen` / `WelcomeTab` / `LeftToolTab` / `BottomTab` / `RightPanelTab` / `SplitDirection` / `CopyPathKind`）、`ProjectTreeNode` / `FileEntry` / `RecentProject`、`Default` 初始化、后台任务 `mpsc` 接收槽（构建、OHPM 检索/操作）与共享 `state()` / `push_log()` 等辅助函数。 |
| [src/store/project.rs](src/store/project.rs) | 欢迎页、最近项目搜索、工程导入/打开/返回、文件树与目录折叠、资源/大纲、文件与目录新建/删除、工作区文件刷新轮询。 |
| [src/store/editor.rs](src/store/editor.rs) | 标签页状态与关闭/固定/拆分/路径复制、系统打开、重命名弹窗状态与提交、内容更新与保存、诊断定位与待跳转状态、面板切换和最大化。 |
| [src/store/build.rs](src/store/build.rs) | 模块/产物目标切换、Sync/Build/Run 流水线触发与结果处理、输出日志/诊断/状态消息、运行时流轮询（`poll_runtime_streams`）、Preview/Profiler 入口。 |
| [src/store/device.rs](src/store/device.rs) | 设备列表刷新与选择、HiLog 级别/关键字过滤、清空与启停、独立设备窗口状态、跳转到 HiLog 面板。 |
| [src/store/debug.rs](src/store/debug.rs) | 断点增删查、DAP 调试会话启动/停止、暂停/继续/单步、调用栈选择、变量与表达式求值。 |
| [src/store/lsp.rs](src/store/lsp.rs) | Lint、格式化、补全、Hover、定义跳转、折叠范围、查找引用、符号重命名（多文件 `WorkspaceEdit` 应用 + 本地历史快照）、Code Actions、Signature Help、工作区符号与资源索引同步。 |
| [src/store/ohpm.rs](src/store/ohpm.rs) | OHPM 窗口开关、模块与依赖查询、仓库检索/分页、安装/更新/移除、详情页 URL 打开。 |
| [src/store/settings.rs](src/store/settings.rs) | 界面语言与日志等级、设置窗口开关、工具链草稿探测与保存。 |
| [src/store/terminal.rs](src/store/terminal.rs) | 终端会话、工作目录、Shell、选中标签和重启次数。 |

---

## 开发与测试约定

1. **响应式规则**：组件与 `each()` 闭包只执行一次；随语言、主题或状态更新的文本、颜色、可见性必须传响应式闭包（`tr("key")` 或 `move || ...`）。`global::<IdeState>()` 与 `nsh_core::t!()` 只能在 UI 线程调用，后台线程结果通过 `mpsc` + `set_interval` 回到 UI 线程更新（如 `store::poll_runtime_streams`）。
2. **多语言同步**：新增界面文案须同时添加到根目录 [locales/zh-CN.yaml](../../locales/zh-CN.yaml)、[locales/zh-TW.yaml](../../locales/zh-TW.yaml)、[locales/en.yaml](../../locales/en.yaml)、[locales/ru.yaml](../../locales/ru.yaml)；`i18n::tests::all_four_locale_yaml_files_parse_with_matching_keys` 会校验四语种键名对齐。
3. **新增界面位置**：
   - 工作区停靠面板放入 `src/panels/` 并在 `panels/mod.rs` 与 `workspace.rs` 中挂载；
   - 独立工具窗口放入 `src/windows/` 并在 `windows/mod.rs` 导出，由 `lib.rs` 的 `App()` 挂载；
   - 状态与操作放入 `src/store/` 对应领域子模块。
4. **验证命令**：`cargo test -p open-deveco-ui -j 1`（含无头界面、4 语种实时切换与独立设置窗口测试）。
5. **相关文档**：[docs/module-ui.md](../../docs/module-ui.md)（模块协作说明）、[AGENTS.md](../../AGENTS.md)（架构边界）、[PLAN.md](../../PLAN.md)（路线图）。

## 运行配置

[src/windows/configurations.rs](src/windows/configurations.rs) 与 [src/store/configurations.rs](src/store/configurations.rs) 分别负责独立配置窗口与草稿、联动和请求快照。参见[运行配置说明](../../docs/module-ui.md#运行与调试配置)。
