# Open-DevEco UI 窗口清单与拆分规划

> **状态**：Step 1 与 Step 2 已完成（独立窗口与面板/编辑器/弹窗子模块已拆出，`workspace.rs` 精简为纯布局壳层），Step 3（拖拽调尺寸 + `store.rs` 拆解）待指令执行  
> **目标**：解决当前面板空间逼仄（如右侧 `330px` 单槽同时挤占 OHPM、设备列表、预览器等）、面板互斥无法同屏，以及 `workspace.rs` / `store.rs` 单文件过大难以维护的问题；同时保持 `crates/ui` 仅依赖 `nsh-core` + `nsh-base`，桌面端通过 `nsh_core::element::desktop::open_window` 支持独立窗口，未来可平滑回退适配鸿蒙端。

---

## 一、当前 UI 全部窗口、面板与弹窗清单

### 1. 顶层页面与弹窗（Window / Screen / Modal）

| 序号 | 名称 | 当前所在文件 / 函数 | 当前载体与尺寸 | 职责说明 |
| :--- | :--- | :--- | :--- | :--- |
| 1 | 根应用窗口 (`App`) | [src/lib.rs](src/lib.rs) (`App`) | 主窗口（无系统边框集成标题栏，高 `34px`） | 按 `AppScreen` 切换 `Welcome` 与 `Workspace`，并挂载全局设置弹窗 |
| 2 | 欢迎启动页 (`Welcome`) | [src/welcome.rs](src/welcome.rs) (`welcome_screen`) | 独占主窗口（左侧边栏 + 右侧内容区） | 包含 `Projects`（最近工程/导入/新建）、`Customize`（语言/日志等级/工具链入口）、`Diagnose`、`Learn` |
| 3 | 工具链设置弹窗 (`Settings`) | [src/settings.rs](src/settings.rs) (`settings_modal`) | 居中模态遮罩层 | 配置 `SDK / ohpm / hvigorw / hdc / node / JAVA_HOME` 路径与自动探测 |
| 4 | 重命名弹窗 (`Rename`) | [src/workspace.rs](src/workspace.rs) (`rename_modal`) | 居中模态遮罩层 | 文件树 / 标签页右键触发文件与目录重命名 |
| 5 | 新建文件/目录弹窗 (`NewEntry`) | [src/workspace.rs](src/workspace.rs) (`new_entry_modal`) | 居中模态遮罩层 | 在工程目录或选定目录下新建 `.ets` / `.ts` / `.cj` / 目录 |
| 6 | 删除确认弹窗 (`DeleteConfirm`) | [src/workspace.rs](src/workspace.rs) (`delete_confirm_modal`) | 居中模态遮罩层 | 确认删除工作区文件或目录 |

### 2. 主工作区区域与内嵌面板（`src/workspace.rs`，共 ~3,280 行）

| 区域 | 名称 | 函数名 | 当前尺寸与布局方式 | 存在问题 |
| :--- | :--- | :--- | :--- | :--- |
| **顶部** | 集成菜单标题栏 | `menu_bar_row` | `h(34px)` | — |
| **顶部** | 运行配置与工具栏 | `run_toolbar` | `h(38px)` | 模块/设备/构建/调试入口集中在一条窄栏内，后续设备控制与 OHPM 入口可外移分流 |
| **左栏** (`38px` stripe + `252px` 抽屉) | 工程文件树 (`Project`) | `project_tree_body` | 固定 `w(252px)` 单槽互斥 | 宽度不可拖拽，长文件名/多层目录易截断 |
| **左栏** | 资源索引 (`Resource ($r)`) | `resource_index_body` | 与 `Project` 共用 `w(252px)` | 切换时隐藏文件树 |
| **左栏** | 结构大纲 (`Structure`) | `structure_outline_body` | 与 `Project` 共用 `w(252px)` | 切换时隐藏文件树 |
| **中栏** | 多标签/拆分编辑器 | `editor_pane`、`primary_editor_view`、`split_editor_view` | 占剩余 `flex_1` 空间 | 拆分态与右侧固定面板叠加时，主编辑区易被压缩 |
| **底栏** (`h(185px)`) | 构建日志 (`Build`) | `logs_panel` | 固定 `h(185px)` 单槽互斥 | 高度不可拖拽，长日志栈查看局促 |
| **底栏** | 问题诊断 (`Problems`) | `problems_panel` | 与 `Build` 共用 `h(185px)` | — |
| **底栏** | 实时日志 (`HiLog`) | `hilog_panel` | 与 `Build` 共用 `h(185px)` | 与 `Device` 设备列表分离在底部和右侧，切换核对不便 |
| **底栏** | 断点调试 (`Debug`) | `debug_panel` | 与 `Build` 共用 `h(185px)`（内部 `230px` 栈 + 变量 + 控制台） | `185px` 高度下调用栈/变量区可滚动区域过矮 |
| **底栏** | 内置终端 (`Terminal`) | `terminal_panel` | 与 `Build` 共用 `h(185px)` | — |
| **右栏** (`38px` stripe + `330px` 抽屉) | **ArkUI 预览器 (`Previewer`)** | `previewer_body` | 固定 `w(330px)` 单槽互斥 | 与其余 4 个重型功能挤在同一个 330px 容器内 |
| **右栏** | **组件检查器 (`Inspector`)** | `inspector_body` | 与 `Previewer` 共用 `w(330px)` | 需要树 + 属性双栏展示，330px 完全放不下 |
| **右栏** | **性能分析 (`Profiler`)** | `profiler_body` | 与 `Previewer` 共用 `w(330px)` | 火焰图/时间轴需宽视图，不宜放 330px 竖栏 |
| **右栏** | **设备管理 (`Device`)** | `device_body` | 与 `Previewer` 共用 `w(330px)` | 设备详情/配对/模拟器启动信息受限，且会与 OHPM 互相顶掉 |
| **右栏** | **OHPM 包管理 (`OHPM`)** | `ohpm_body`、`ohpm_online_view`、`ohpm_installed_view` | 与 `Device` 等共用 `w(330px)` | 搜索栏、私有仓地址、包卡片描述与多按钮在 330px 下过于逼仄，装包时也看不到设备或构建状态 |

---

## 二、核心拆分原则

1. **大窗口内容脱离窄侧栏（从“挤在一起”改为“独立窗口 / 宽窗口”）**：
   - 将 **OHPM 包管理**、**设备管理（Device Manager）**、**Profiler 性能分析** 拆出成为可独立打开的桌面窗口（基于 `nsh_core::element::desktop::open_window`）。
   - 右侧保留轻量化工具栏停靠能力（重点留给需要紧邻代码编辑器的 **Previewer** 与 **Inspector**），或将右栏条图标点击行为区分：
     - **紧耦合视图**（如 `Previewer`、`Inspector`）：保留右侧边栏停靠 + 可拖拽调宽（`resizable`）。
     - **独立工具型窗口**（如 `OHPM 包管理`、`设备管理器`、`Profiler`、`Settings`）：点击按钮直接唤起/聚焦独立窗口，各模块可同时开启、独立调整窗口大小与位置，不再与右侧面板抢占空间。
   - **跨平台兜底约定**：`open_window` 仅在桌面平台生效，所有独立窗口的内容函数（如 `ohpm_window_content()`、`device_window_content()`）保持纯 NSH 视图组件实现，必要时可在非桌面端回退挂载为工作区全屏覆盖/抽屉视图。

2. **文件与状态解耦（从“单文件 3,000+ 行”拆为按功能域组织）**：
   - `workspace.rs`（~3,280 行）和 `store.rs`（~4,113 行）拆分为职责清晰的独立子模块，每个独立窗口/面板一个文件，方便后续并行迭代与单独测试。

3. **保持 `AGENTS.md` 边界红线**：
   - 全部拆分仍在 `crates/ui` 内部完成，不直接引入 `nsh-platform-*`、子进程调用或解析逻辑；状态操作继续通过 `AppServices`（`open_deveco_core`）异步通信。

---

## 三、待拆分详情清单（按目标窗口规划）

### 1. 优先拆分的独立窗口（第一批：彻底解决右栏逼仄与互斥）

| 独立窗口 | 建议默认尺寸 | 触发入口 | 拆出后内部布局设计 |
| :--- | :--- | :--- | :--- |
| **OHPM 包管理窗口** | `880 x 620` | 顶部工具栏按钮 / 菜单 `Tools -> OHPM Package Manager` / 右侧条快捷图标 | 改为 **左右双栏或顶部工作区**：上方搜索栏 + 官方/自定义私有仓库切换；左侧「在线检索结果列表 + 分页」，右侧「选中包详情 + 模块 `oh-package.json5` 已安装依赖与 `ohpm install` 执行日志」 |
| **设备管理窗口 (`Device Manager`)** | `760 x 520` | 顶部设备选择条管理入口 / 工具菜单 / 右侧条快捷图标 | 独立展示在线真机/离线/未授权设备详情（ABI、OS 版本、IP/序列号）、刷新、`hdc` 端口转发与未来 QEMU 模拟器控制，同时支持一键跳到底部 `HiLog` |
| **SDK 与工具链设置窗口 (`Settings`)** | `680 x 540` | 欢迎页配置项 / 顶部菜单 `Settings` | 从单一模态遮罩升级为独立可复用视图组件（桌面可弹窗或独立窗），补充工具链探测详情与 `ohpm` / `ohpm-rs` 选择说明 |

### 2. 后续拆分的独立/可分离窗口（第二批：配合 Phase 6）

| 窗口 / 面板 | 建议形态 | 拆出后内部布局设计 |
| :--- | :--- | :--- |
| **Profiler 性能分析窗口** | 独立窗口（`1000 x 680`） | 顶部采样设备/进程选择与启停按钮；中部时间轴（CPU/内存曲线）；下部火焰图与调用详情 |
| **Inspector 布局检查器** | 右侧宽停靠或独立窗口（`920 x 640`） | 左画面预览/截图定位 + 中间 ArkUI 组件树 + 右侧属性与盒模型面板（彻底告别 330px 单列） |
| **Debug 独立调试视窗（可选弹出）** | 默认底部 `resizable`，支持一键弹出独立窗 | 扩大 Call Stack / Variables / Watch / Console 的可视空间，适配多屏调试 |

### 3. 保留在主工作区但改为可拖拽调节尺寸的停靠区

- **左栏**（`Project` / `Resource ($r)` / `Structure`）：默认 `252px`，允许横向拖拽调整（如 `180px ~ 480px`）。
- **中间编辑器区**（`Primary` + `Split`）：支持水平/垂直拆分比例拖拽。
- **右栏**（专注 `Previewer` 与快速 `Inspector` 预览）：默认宽一些或允许横向拖拽调整（如 `280px ~ 560px`）。
- **底栏**（`Build` / `Problems` / `HiLog` / `Debug` / `Terminal`）：支持纵向拖拽调高（如 `140px ~ 480px`）。

---

## 四、建议的代码目录拆分结构（`crates/ui/src/`）

```text
crates/ui/src/
├── lib.rs                      # App() 根组件、全局初始化（主题、i18n、高亮器、主窗口/多窗口注册）
├── controls.rs                 # 通用 NSH 基础控件封装
├── highlighter.rs              # ArkTS / TypeScript 增量语法高亮器
├── i18n.rs                     # 4 语种 YAML 加载与响应式 tr()
├── icons.rs                    # 内嵌 Lucide 字体与 SVG 图标
├── services.rs                 # AppServices 注入与 FallbackStub
├── theme.rs                    # DevEco 暗色语义主题
│
├── windows/                    # 【新增】可独立弹出窗口（桌面端 open_window）
│   ├── mod.rs                  # 窗口 ID、防重复打开/前置聚焦、桌面与回退模式适配
│   ├── ohpm.rs                 # 独立 OHPM 包管理窗口（从 workspace.rs 拆出）
│   ├── device.rs               # 独立设备管理窗口（从 workspace.rs 拆出）
│   ├── profiler.rs             # 独立性能分析窗口（预留）
│   └── settings.rs             # 从 settings.rs 迁入，支持模态或独立窗展示
│
├── panels/                     # 【新增】主工作区内各独立功能面板（一面板一文件）
│   ├── mod.rs
│   ├── project_tree.rs         # 左侧：工程文件树
│   ├── resource_index.rs       # 左侧：Resource ($r) 索引
│   ├── structure_outline.rs    # 左侧：Structure 结构大纲
│   ├── build_logs.rs           # 底部：Build 构建日志
│   ├── problems.rs             # 底部：Problems 诊断列表
│   ├── hilog.rs                # 底部：HiLog 实时日志
│   ├── debug.rs                # 底部：Debug 调用栈/变量/求值
│   ├── terminal.rs             # 底部：PTY 终端
│   ├── previewer.rs            # 右侧：ArkUI Previewer
│   └── inspector.rs            # 右侧：ArkUI Inspector
│
├── editor/                     # 【新增】主编辑区与标签页交互
│   ├── mod.rs
│   ├── pane.rs                 # 标签栏、主/分屏编辑器、LSP 补全/Hover/跳转绑定
│   └── tab_menu.rs             # 标签页右键菜单
│
├── modals/                     # 【新增】轻量确认与输入弹窗
│   ├── mod.rs
│   └── entry.rs                # 重命名、新建文件/目录、删除确认
│
├── welcome/                    # （可选后续细拆）欢迎页
│   └── ...                     # 当前先保留 welcome.rs，视需要拆为 projects/customize/diagnose/learn
│
├── workspace.rs                # 瘦身为纯粹的“工作区骨架装配”：菜单栏 + 工具条 + 可调三栏 + 底条
└── store/                      # 【已完成】由单文件 store.rs (~4,150行) 按功能域拆分
    ├── mod.rs                  # IdeState 聚合、共享枚举与 signal 导出
    ├── project.rs              # 欢迎页、工程导入/打开、文件树、资源/大纲、文件增删改
    ├── editor.rs               # 标签页、拆分、重命名、保存、诊断跳转
    ├── build.rs                # Sync/Build/Run 流水线与运行时流轮询
    ├── device.rs               # 设备列表、HiLog、独立设备窗口状态
    ├── debug.rs                # 断点与 DAP 调试会话
    ├── lsp.rs                  # Lint、格式化、补全/Hover/跳转
    ├── ohpm.rs                 # OHPM 检索、依赖安装/移除、独立窗口状态
    └── settings.rs             # 语言/日志、工具链设置、终端会话
```

---

## 五、分阶段实施顺序（待指令后执行）

1. **Step 1 — 窗口宿主层 + 率先拆出 OHPM 与设备管理窗口（已完成）**
   - 已新建 `windows/mod.rs`、`windows/ohpm.rs`、`windows/device.rs`、`windows/settings.rs`（移除原 `settings.rs`）。
   - 已将 `OHPM`（`880x620` 左右双栏）和 `Device`（`740x500`）从 `right_auxiliary_panel` 拆为独立可开启/前置的桌面窗口（`RightPanelTab` 精简为 `Previewer / Inspector / Profiler`）。
   - 已验证独立窗口开关、菜单/右侧条触发以及 `Headless` 测试通过。
2. **Step 2 — 拆解 `workspace.rs` 其余面板与弹窗（已完成）**
   - 已将左栏 3 面板、底栏 5 面板、右栏 `Previewer`/`Inspector`/`Profiler` 分别迁入 `panels/`（`project_tree.rs`、`resource_index.rs`、`structure_outline.rs`、`build_logs.rs`、`problems.rs`、`hilog.rs`、`debug.rs`、`terminal.rs`、`previewer.rs`、`inspector.rs`、`profiler.rs`）。
   - 已将编辑区与标签右键菜单迁入 `editor/{mod,pane,tab_menu}.rs`，文件操作弹窗迁入 `modals/{mod,entry}.rs`。
   - `workspace.rs` 瘦身为约 617 行的纯粹工作区骨架装配。
3. **Step 3 — 可拖拽分栏尺寸 + 拆解 `store.rs`（已完成）**
   - 已接入 `nsh_base::resizable`：工作区左/中/右三栏、编辑器与底栏、主/分屏编辑器、调试面板三栏及 OHPM 窗口双栏均可拖拽调整尺寸。
   - 已将 `store.rs` 按子域拆入 `store/`，通过 `pub use` 保持对外 `store::xxx` API 不变。
