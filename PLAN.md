# Open-DevEco 开发计划与路线图（Development Plan）

> 本文档基于已敲定的 **NSH（`nsh-core` + `nsh-base`）+ `nsh-platform-gpui`（GPUI 统一桌面渲染后端）** 界面框架与 [AGENTS.md](./AGENTS.md) 的十模块严格隔离架构制定，指导从当前可用界面骨架推进至完整对标 DevEco Studio 的开源鸿蒙 IDE。

---

## 0. 总体里程碑总览

| 阶段 | 名称 | 核心目标 | 涉及 Crate | 当前状态 |
| :--- | :--- | :--- | :--- | :--- |
| **Phase 0** | 架构规范与多 Crate 空壳 | GPL-3.0 协议、10 个独立 Workspace Crate、接口 Trait 抽象与依赖调研 | 全部 10 个 crate | **已完成** |
| **Phase 1** | NSH UI 定型与 GPUI 桌面宿主 | 欢迎页、DevEco 三栏工作区、Lucide 图标、SQLite 历史、磁盘文件树、标签右键菜单/拆分/固定/重命名、切换 `nsh-platform-gpui` 统一 Windows/Linux/macOS | `ui`, `desktop`, `project`, `core` | **已完成（UI 已敲定）** |
| **Phase 2** | 工程深度模型与内置终端 | Hvigor/OHPM 模型完整解析、`$r()` 资源索引、设置持久化、文件监听、`portable-pty` 真实终端 | `project`, `core`, `ui` | **下一步** |
| **Phase 3** | 构建、签名与设备日志闭环 | `ohpm` / `hvigorw` / `hap-sign-tool` 流水线 + `hdc_rs`/`hdc` 设备管理、安装运行与 `hilog` 实时流 | `build`, `device`, `core`, `ui` | 待开始 |
| **Phase 4** | 多语言 LSP、Lint 与格式化 | 集成 `oxc-ark`（极速 Parse/Format/Lint）、`@arkts/language-server` Sidecar、JSON5 Schema、`clangd` | `lsp`, `core`, `ui` | 待开始 |
| **Phase 5** | ArkTS & Native 断点调试 | 集成 `arkts-dap`（DAP ↔ CDP）与 `lldb-dap`，实现断点、调用栈、变量监视与混合调试 | `dap`, `device`, `core`, `ui` | 待开始 |
| **Phase 6** | 预览器、Inspector、Profiler 与 VCS | `rich_previewer` 渲染、UI 布局树检查、CPU/Heap 火焰图、FaultLog 反解、Git / 本地历史与项目模板 | `preview`, `profiler`, `ui` | 待开始 |

---

## 1. 已完成基线（Phase 0 ~ Phase 1）

以下能力已按模块化原则落地并可独立编译验证：

- **抽象与隔离层（`crates/core`）**：定义 `ProjectService`、`LspService`、`BuildService`、`DeviceService`、`DapService`、`PreviewService`、`ProfilerService` 及跨模块 DTO，确保业务模块互不直接依赖。
- **UI 与 GPUI 桌面宿主（`crates/ui` + `crates/desktop`）**：
  - `crates/ui` 完全基于平台无关的 `nsh-core` + `nsh-base` 编写，支持亮/暗语义主题与 Lucide 图标字体（`assets/lucide.woff2`）。
  - `crates/desktop` 统一使用 `nsh-platform-gpui`（`gpui-fast` 后端）渲染，单一渲染代码即可同时覆盖 **Windows / Linux / macOS**，并支持 `--headless` 服务检测。
  - **欢迎页**：`项目 / 自定义 / 诊断 / 学习` 四页签，支持 SQLite 最近打开项目持久化检索与原生系统目录选择器导入。
  - **DevEco 经典三栏工作区**：顶部菜单栏 + 运行配置条、左侧边栏（`Project` 真实目录树 / `Resource ($r)` / `Structure`）、中间多标签编辑器（支持固定标签、向右/向下拆分、关闭其他/所有/未修改、路径复制、系统文件管理器/默认应用/终端定位、磁盘文件重命名、`Ctrl+S` / `Ctrl+F4`）、底部面板（`Build / Problems / HiLog / Terminal`）及右侧辅助栏（`Previewer / Inspector / Profiler / Device`）。
- **工程基础能力（`crates/project`）**：SQLite（`open-deveco.db`）保存/读取最近项目，解析 `oh-package.json5` / `AppScope/app.json5` / `build-profile.json5`，真实递归扫描工程目录并提供文本读写与重命名能力。

---

## 2. 详细分阶段开发计划

### Phase 2：工程深度模型、工具链配置与内置终端

**目标**：打通真实鸿蒙工程结构分析、SDK/工具链路径设置持久化与可交互命令行终端，为构建与设备操作铺路。

1. **`crates/project` 工程模型增强**：
   - 深度解析各模块 `module.json5`（Ability 入口、Bundle/Module 类型：`entry` / `feature` / `har` / `hsp`、设备类型、Compile/Compatible SDK 版本）与多 `target` 配置，驱动顶部栏动态切换 Module / Target。
   - **工作区文件树增删改与监听**：在 `ProjectService` 扩展新建文件/目录、删除文件及右键菜单；接入 `notify` crate 监听磁盘变更自动局部刷新目录树。
   - **资源索引与大纲**：扫描 `resources/`（`base` / 限定符目录 / `element/*.json`），建立 `$r('app.string.xxx')`、`app.color.xxx`、`app.media.xxx` 真实索引供左侧 `Resource ($r)` 面板展示；基于轻量语法扫描填充 `Structure` 面板的 `@Entry`/`@Component`/方法大纲。
2. **SDK / 工具链配置中心（`crates/core` + `crates/project` + `crates/ui`）**：
   - 在 SQLite 新增 `settings` 表持久化配置：OpenHarmony / HarmonyOS SDK 路径（`PLACEHOLDER-03` 兼容手动指定 DevEco 自带 SDK）、`ohpm`、`hvigorw`、`hdc`、Node.js（Sidecar）、Java/JDK（签名）路径，以及自动探测逻辑（`DEVECO_SDK_HOME` / `OHOS_SDK_HOME` / PATH）。
   - 在欢迎页「自定义 -> SDK 与工具链」及工作区菜单提供可视化配置弹窗与环境变量一键校验。
3. **内置真实终端（`crates/ui` + `crates/core`）**：
   - 接入 `portable-pty` 驱动 `nsh_base::terminal`，支持多终端会话与右键菜单「在内置终端中定位」自动切换工作目录（`cd <file_dir>`）。

**验收标准**：打开真实 HarmonyOS / OpenHarmony 工程后，顶部可选真实 Module/Target，`Resource ($r)` 与 `Structure` 显示真实条目，新建/删除/重命名即时反映在文件树，内置终端可交互执行 `ohpm -v` / `hdc -v`。

---

### Phase 3：构建、签名与设备/日志全链路闭环（`crates/build` + `crates/device`）

**目标**：实现从源代码一键 Sync → Build → Sign → Install → Launch → 查看 HiLog 的完整开发调试前置闭环。

1. **构建与签名流水线（`crates/build`）**：
   - **Runner 封装**：统一异步子进程调度器（支持 `tokio` 流式 stdout/stderr、取消令牌 Cancellation、超时控制）。
   - **OHPM & Hvigor**：实现 `ohpm install`、`./hvigorw --sync`、`./hvigorw assembleHap` / `assembleHsp` / `assembleApp`，结构化解析 Hvigor 报错路径与行列号映射为 `Diagnostic`。
   - **签名能力**：解析工程 `build-profile.json5` 的 `signingConfigs`，通过外部调用 `hap-sign-tool.jar`（预留纯 Rust 签名替换位 `hap-sign-rs` 与 AGC 云签名扩展 `PLACEHOLDER-06`）。
2. **设备通信与 HiLog 实时面板（`crates/device`）**：
   - **双模式 HDC 封装**：整合 `hdc_rs` 与官方 `hdc` CLI 兜底（处理 HarmonyOS 设备加密密钥配对/Unauthorized 状态）：枚举真机与模拟器（`list targets`）、端口转发（`fport`）、文件传输（`file send/recv`）、包安装（`install`）及 Ability 拉起（`aa start`）。
   - **HiLog 流采集与解析**：后台订阅 `hdc shell hilog`，按 Level（D/I/W/E/F）、PID/TID、Domain、Tag 解析为结构化日志行，支撑底部 `HiLog` 面板按当前包名 PID 与关键字实时过滤着色。
   - **模拟器管理（可选延伸）**：扫描本地 OpenHarmony QEMU / DevEco 模拟器镜像列表并支持一键启动/关闭（连接后自动出现在顶部 Device 下拉列表）。

**验收标准**：点击顶部 `Sync` / `Build` 可在 `Build` 面板实时输出 Hvigor 日志与报错跳转；点击 `Run` 可将签名后的 `.hap` 安装到真机/模拟器并自动拉起，同时在 `HiLog` 面板看到对应进程实时日志。

---

### Phase 4：多语言 LSP、Lint 与格式化（`crates/lsp`）

**目标**：让编辑器具备专业 ArkTS / JSON5 / NDK C++ 代码智能感知、即时错误提示与一键格式化能力。

1. **第一层：Rust 原生极速解析与检查（`ohos-rs/oxc-ark`）**：
   - 在 `crates/lsp` 嵌入 `oxc-ark` 对 `.ets` / `.ts` 进行毫秒级语法解析、ArkTS Code Linter 规则检查与代码格式化（`Format Document` / 保存时格式化），检查结果实时同步至底部 `Problems` 面板与编辑器诊断标注。
2. **第二层：完整语义 LSP Sidecar（`@arkts/language-server`）**：
   - 基于 `lsp-types` + 自研 JSON-RPC 2.0 Stdio 客户端托管 Node Sidecar 运行 `ohosvscode/arkTS` 的 `@arkts/language-server`（配合 `ohos-typescript` 与 SDK `.d.ts`）。
   - 对接文档生命周期（`didOpen` / `didChange` / `didSave` / `didClose`）与核心 IDE 交互：代码补全（Completion）、Hover 提示、跳转到定义（F12）、查找引用与符号重命名。
3. **JSON5 与 Native C++ 支持**：
   - 使用 `json5` + `jsonschema` 对 `app.json5` / `module.json5` / `build-profile.json5` / `oh-package.json5` 做实时结构校验。
   - 联动 Hvigor CMake 产物 `compile_commands.json`，拉起 NDK 自带的 `clangd` 服务支持 C/C++ 代码补全与跳转。

**验收标准**：编辑 `.ets` 文件时输入 `@State` / ArkUI 组件可触发补全，语法或 ArkTS 规则错误在 200ms 内反映到 `Problems` 面板并可点击定位，支持 `Format` 与 `F12` 跳转定义。

---

### Phase 5：断点调试系统（`crates/dap`）

**目标**：实现 ArkTS 代码断点调试与 Native C++/Rust 调试能力。

1. **DAP 客户端与协调器（`crates/dap`）**：
   - 实现标准 DAP JSON-RPC 客户端（断点管理 `setBreakpoints`、暂停/继续、步过 `next`、步入 `stepIn`、步出 `stepOut`、堆栈 `stackTrace`、作用域变量 `scopes/variables`、表达式求值 `evaluate`）。
   - 由 `desktop`（或 `core` 协调接口）串联 `device` 模块完成调试拉起链路：`hdc aa start -D` → 等待调试端口就绪 → `hdc fport` 转发到本机。
2. **ArkTS & Native 后端适配**：
   - **ArkTS 调试**：托管或内嵌 `ohosvscode/arkts-dap`，完成 DAP ↔ ArkJS CDP（`ark:<pid>@Debugger` WebSocket + SourceMap 映射）桥接，支持 Worker 多线程调试。
   - **Native C++ / Rust 调试**：可选启用 NDK `lldb-server` + `lldb-dap` 支持 `.so` 断点与混合栈检查。
3. **UI 调试视图联调**：
   - 编辑器行号槽点击添加/取消断点红点、当前执行行高亮、底部工具区扩展 Debug 控制台/堆栈/变量监视窗格。

**验收标准**：在 `Index.ets` 设置断点并点击工具栏 `Debug`，应用以调试模式拉起并在断点命中处停住，可单步步过并查看局部变量值。

---

### Phase 6：预览器、UI 检查器、性能分析与工程生态补全（`crates/preview` + `crates/profiler`）

**目标**：补全 DevEco Studio 差异化可视化工具链及标签右键菜单中的预留入口。

1. **ArkUI 实时预览器（`crates/preview` — `PLACEHOLDER-02`）**：
   - 参考 `ohosvscode/previewer-frontend` 协议对接 OpenHarmony SDK `rich_previewer` / `lite_previewer` 进程（或模拟器实时截图流），将渲染帧通过 NSH `image` / `canvas` 绘制在右侧 `Previewer` 面板，并处理文件保存触发的热重载刷新。
2. **ArkUI Inspector 与 Profiler（`PLACEHOLDER-07`）**：
   - **Inspector**：调用 `uitest dumpLayout` / `hdckit` 协议获取当前设备页面组件树与节点属性，在右侧 `Inspector` 面板绘制可交互层级树与属性查看器。
   - **Profiler**：在 `crates/profiler` 解析 `arkts-dap` 采集的 `.cpuprofile` / `.heapsnapshot` 及 `hdc` 拉取的 `hitrace` / `rawheap` 数据，使用 NSH `canvas`/`plot` 绘制 CPU 火焰图与内存时间轴；整合设备 `/data/log/faultlog/`（`jscrash` / `cppcrash` / `appfreeze`）拉取与 SourceMap / `llvm-addr2line` 堆栈反解。
3. **Git 与本地历史记录（完善标签页右键菜单预留项）**：
   - 实现工作区轻量化 **本地历史记录（Local History）**：在每次保存/重命名写入时记录增量快照到 SQLite / 本地缓存，支持右键菜单 `本地历史记录(H)` 弹窗对比 Diff 与回滚。
   - 接入 Git CLI / `git2` 驱动右键菜单 `Git(G)`（显示文件历史、Diff 当前修改、单文件回滚）及欢迎页「克隆仓库」。
4. **模板仓库与三端发布工程化（`PLACEHOLDER-08`）**：
   - 内置常用 OpenHarmony / ArkUI / 元服务（Atomic Service） / NDK 工程模板，打通欢迎页「新建项目」流程。
   - 配置 GitHub Actions CI：利用 `nsh-platform-gpui` 在 Windows / macOS / Linux 三大桌面平台自动构建安装包与运行无头单元测试（`cargo test -p <crate> -j 1`）。
   - 未来按需新增 `crates/harmonyos` 接入 `nsh-platform-harmonyos`，直接复用 `crates/ui` 运行到鸿蒙设备。

---

## 3. 工程执行规范提醒

- **严守单模块隔离与依赖方向**：禁止在 `crates/ui` 中直接执行外部 CLI 或协议解析，跨模块协作一律通过 `crates/core` Trait / DTO 或 `crates/desktop` 编排完成。
- **每个功能模块必须独立可测**：`project`、`build`、`device`、`lsp`、`dap`、`preview`、`profiler` 在无 GUI 状态下通过 `cargo test -p <crate> -j 1` 独立验证逻辑正确性。
- **构建并发限制**：本地所有 `cargo` 编译、检查、测试统一附加 `-j 1` 防止内存溢出。
