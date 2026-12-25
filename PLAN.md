# Open-DevEco 开发计划与路线图（Development Plan）

> 本文档基于已敲定的 **NSH（`nsh-core` + `nsh-base`）+ `nsh-platform-gpui`（GPUI 统一桌面渲染后端）** 界面框架与 [AGENTS.md](./AGENTS.md) 的多模块严格隔离架构（当前 Workspace 含 23 个产品 Crate 和 1 个插件示例）制定，指导推进至完整对标 DevEco Studio 的开源鸿蒙 IDE。

---

## 跨平台构建与开发宿主（[#233](https://github.com/harmony-contrib/open-deveco/issues/233)）

- [x] [ArkUI-X 构建](docs/module-build.md)支持平台依赖同步、Gradle 变体及 Android 签名，[设备服务](docs/module-device.md)支持通过 Xcode 部署到 iOS 真机。
- [x] [桌面宿主](docs/module-desktop.md)提供按路径启动、转交文件和窗口恢复，[诊断包](docs/module-log.md)保留脱敏日志消息。
- [x] [远程开发节点](docs/module-companion.md)通过工程服务提供双向同步、构建、测试与性能采集。

## 跨平台目录与路径（[#44](https://github.com/harmony-contrib/open-deveco/issues/44)）

- [x] [应用目录与路径](docs/module-core.md)统一桌面配置、数据、缓存、日志和资源的查找规则，支持便携目录。最近项目、会话和历史快照按工程路径归并，语言服务与调试器共用文件 URI 转换。

## 工作区交互（[#43](https://github.com/harmony-contrib/open-deveco/issues/43)）

- [x] [界面层](docs/module-ui.md)统一快捷键提示、任务通知、最近标签切换、树与结果列表的键盘导航。

## 工作区原地操作（[#40](https://github.com/harmony-contrib/open-deveco/issues/40)）

- [x] [工作区](docs/module-ui.md)支持工程树行内操作、工具栏配置与设备选择、分支搜索、状态栏跳转和窄面板选项。
- [x] [语言服务](docs/module-lsp.md)提供本地重载签名，编辑器在光标旁显示签名、快速修复和符号重命名。

## ArkTS 工程代码检查（[#13](https://github.com/harmony-contrib/open-deveco/issues/13)）

- [x] [语言服务](docs/module-lsp.md)基于 OHOS OXC 的 AST 与作用域实现四组内置规则，读取 `code-linter.json5`，支持可配置的 ArkUI 格式化。
- [x] [核心接口](docs/module-core.md)支持工程扫描与文档修复。[问题面板](docs/module-ui.md)提供文件分组、筛选、跳转、批量修复、撤销与 JSON 导出。

## Code Linter 与增量检查（[#76](https://github.com/harmony-contrib/open-deveco/issues/76)）

- [x] [语言服务](docs/module-lsp.md)检查 ArkUI 状态更新、组件复用、布局、Web 访问配置、Ability 权限声明和 C/C++ Node-API 调用。
- [x] [工程服务](docs/module-project.md)提供 Git 工作树的变更行快照。[代码检查面板](docs/module-ui.md)可选择全量或增量检查、生成配置、按规则集筛选、导入 SARIF 并导出多种报告。

## 既有工程增量创建（[#10](https://github.com/harmony-contrib/open-deveco/issues/10)）

- [x] [工程模型](docs/module-core.md)按 Product 保存 SDK、包名、运行系统和签名配置，按 Target 保存产品适用范围。
- [x] [工程服务](docs/module-project.md)在已有工程中创建 Entry、Feature、HAR、HSP、原生 C++ 库和卡片模块，支持页面、组件、UIAbility 与卡片扩展。
- [x] [Stage 向导](docs/module-project.md)支持 Worker、InsightIntent、AppStartup 和八种扩展 Ability。[语言服务](docs/module-lsp.md)支持 Lite HML、CSS 补全和关联文件导航。
- [x] [创建向导](docs/module-ui.md)接入文件菜单和工程树，刷新模块运行配置、资源索引与编辑器。签名和工程向导共用 [JSON5 编辑器](docs/module-json5-edit.md)。

## SDK 配置检查（[#72](https://github.com/harmony-contrib/open-deveco/issues/72)）

- [x] [配置检查](docs/module-lsp.md)按本地 SDK 和工程产品校验清单、权限、页面与依赖，在问题面板预览[未使用资源清理](docs/module-project.md)。
- [x] [API 变更助手](docs/module-lsp.md)按当前产品和模块对比 SDK 等级，检查 ArkTS 和原生调用的系统能力，支持跳转、快捷修复和[发布前系统能力预检](docs/module-project.md)。

## 服务卡片与清单表单（[#33](https://github.com/harmony-contrib/open-deveco/issues/33)）

- [x] [工程服务](docs/module-project.md)在已有模块中生成静态或动态服务卡片、注册表单扩展并更新规格配置。
- [x] [界面](docs/module-ui.md)提供卡片模板、尺寸预览、模块权限与能力、应用信息、卡片、路由和设备能力的表单与源码视图。

## 偏好设置与项目结构（[#28](https://github.com/harmony-contrib/open-deveco/issues/28)）

- [x] [设置窗口](docs/module-ui.md)支持分类搜索、分栏调整、跨页面草稿和应用偏好。
- [x] [工程结构服务](docs/module-project.md)支持按产品编辑 SDK、签名关联、构建模式、模块、目标和包依赖。

## 开发环境与依赖诊断（[#35](https://github.com/harmony-contrib/open-deveco/issues/35)）

- [x] [工程服务](docs/module-project.md)实测环境、导出脱敏报告并分析根目录和模块的 OHPM 锁文件。
- [x] [诊断页和包管理窗口](docs/module-ui.md)提供检查建议、设置跳转、依赖追踪与版本统一。

## 设备连接与模拟器控制（[#172](https://github.com/harmony-contrib/open-deveco/issues/172)）

[设备服务](docs/module-device.md)提供 IP 连接历史、HDC 分步排障与按来宾系统实际能力开放的 QEMU 显示、位置和传感器控制。

## 0. 总体里程碑总览

| 阶段 | 名称 | 核心目标 | 涉及 Crate | 当前状态 |
| :--- | :--- | :--- | :--- | :--- |
| **Phase 0** | 架构规范与多 Crate 骨架 | GPL-3.0 协议、独立 Workspace Crate 隔离边界、Service Trait 抽象与依赖调研 | 工作区各模块与插件示例 | **已完成** |
| **Phase 1** | NSH UI 定型与 GPUI 桌面宿主 | 欢迎页、DevEco 三栏工作区、Lucide 图标、SQLite 历史、磁盘文件树、标签右键菜单/拆分/固定/重命名、切换 `nsh-platform-gpui` 统一 Windows/Linux/macOS | `ui`, `desktop`, `project`, `core` | **已完成** |
| **Phase 2** | 工程深度模型与内置终端 | HarmonyOS/OHPM 模型深度解析、`$r()` 资源索引、文件结构大纲、SDK 配置持久化、`notify` 文件监听与 CRUD、`portable-pty` + `nsh-ghostty` 多会话终端、GPUI 集成标题栏 | `project`, `device`, `core`, `ui`, `desktop` | **已完成** |
| **Phase 3** | 构建、签名与设备日志闭环 | 内置 `ohpm-core`、`arkdown`、纯 Rust `hapsigner` 本地签名流水线 + `hdc` 设备管理、安装运行与 `hilog` 实时流 | `build`, `device`, `core`, `ui`, `desktop` | **已完成** |
| **Phase 4** | 多语言 LSP、Lint 与格式化 | `oxc_parser`/`oxc_formatter`、`arkts-lsp`（OHOS OXC + tsrs） Sidecar、JSON5 校验、`clangd`、ArkTS 增量语法高亮与编辑器补全/跳转 | `lsp`, `core`, `ui` | **已完成** |
| **Phase 5** | ArkTS & Native 断点调试 | 标准 DAP（`arkts-dap` / `lldb-dap`）+ 内置 ArkJS CDP WebSocket、断点/调用栈/变量/求值 | `dap`, `device`, `core`, `ui` | **已完成** |
| **Phase 6** | 预览器、Inspector、Profiler、全文检索与 VCS | ArkUI 结构化预览与 `rich_previewer` 探测、ArkUI Inspector 实时检查与离线快照、`.cpuprofile` / FaultLog 分析、工作区全文检索、本地历史与 Git、OHPM 分作用域可停靠索引窗口、8 套工程模板与设置路径校验 | `preview`, `profiler`, `device`, `project`, `core`, `ui`, `desktop` | **已完成** |
| **Phase 7** | 深度对标与多端生态演进 | [Rust / Wasm 插件与设置窗口](docs/phase-7-platform.md)、`rich_previewer` 真实帧流与交互热重载、Heap/HiTrace/帧率/能耗 Profiler 与符号反解、Hypium 测试运行器、AGC 云签名、QEMU 模拟器管理、多语言深水区、三端 CI 与 `nsh-platform-harmonyos` | `core`, `plugin-sdk`, `plugin`, `ui`, `desktop`, `lsp`, `preview`, `profiler`, `device`, `build`, `cj`/`rs`/`cpp`, `harmonyos` | **进行中** |

---

## DevEco Studio 能力矩阵

[路线图总览 #25](https://github.com/harmony-contrib/open-deveco/issues/25) 汇总了首轮对标任务。下表按开发流程列出当前可用的入口和后续任务。已有入口并不表示支持该工具的全部操作。查看任务的认领状态和验收条件，请打开对应 Issue。

| 工作流 | 主线能力与模块文档 | 后续任务 |
| --- | --- | --- |
| 创建和导入 | [工程服务](docs/module-project.md)提供应用与元服务模板、最近项目、已有工程的模块和源码向导 [#10](https://github.com/harmony-contrib/open-deveco/issues/10)。双步向导可选择 SDK、设备与模块配置 [#27](https://github.com/harmony-contrib/open-deveco/issues/27)。还可创建服务卡片并编辑 Stage 清单 [#33](https://github.com/harmony-contrib/open-deveco/issues/33)。欢迎页可浏览样例并在独立窗口打开项目 [#36](https://github.com/harmony-contrib/open-deveco/issues/36)。支持扩展能力与 ArkUI-X 识别 [#81](https://github.com/harmony-contrib/open-deveco/issues/81)。支持导入导出与迁移 [#88](https://github.com/harmony-contrib/open-deveco/issues/88)，Migrate Assistant 支持 `modelVersion` 目标版本选择与 Hvigor/OHPM 双清单预览 [#440](https://github.com/harmony-contrib/open-deveco/issues/440) | — |
| 工作台 | [导航与快捷键](docs/module-ui.md)支持全局搜索入口、键位映射和会话恢复 [#20](https://github.com/harmony-contrib/open-deveco/issues/20)。已有图标和工具窗口布局 [#42](https://github.com/harmony-contrib/open-deveco/issues/42)。设置与项目结构可在独立对话框编辑 [#28](https://github.com/harmony-contrib/open-deveco/issues/28)，支持原地菜单 [#40](https://github.com/harmony-contrib/open-deveco/issues/40)、安全区与软键盘避让 [#41](https://github.com/harmony-contrib/open-deveco/issues/41)、键盘导航与提示 [#43](https://github.com/harmony-contrib/open-deveco/issues/43)。支持主题、编辑器和终端配色 [#29](https://github.com/harmony-contrib/open-deveco/issues/29) | — |
| 工具链与依赖 | [SDK Manager](docs/module-project.md)支持组件下载和多版本切换 [#9](https://github.com/harmony-contrib/open-deveco/issues/9)。项目面板支持 OHPM 多作用域依赖。诊断中心提供工具链检查与依赖冲突树 [#35](https://github.com/harmony-contrib/open-deveco/issues/35)。[Kit 助手与合作伙伴 SDK](docs/module-ui.md#kit-助手与合作伙伴-sdk)支持代码和权限预览、整组撤销及仓库确认 [#89](https://github.com/harmony-contrib/open-deveco/issues/89) | — |
| 编辑、搜索与资源 | [编辑器](docs/module-ui.md#递归分屏标签页与独立编辑窗口)支持任意 N 路递归分屏、标签拖出独立窗口、Git/错误标签装饰与完整标签生命周期 [#475](https://github.com/harmony-contrib/open-deveco/issues/475)，并支持标签和分栏。[工程搜索](docs/module-project.md)支持正则、限定范围、批量替换和资源索引 [#12](https://github.com/harmony-contrib/open-deveco/issues/12)。[编辑器](docs/module-ui.md)提供文件内查找、多光标和导航历史 [#31](https://github.com/harmony-contrib/open-deveco/issues/31)。媒体预览、资源对照表和分层图标向导 [#32](https://github.com/harmony-contrib/open-deveco/issues/32) | Markdown 等通用编辑工具 [#94](https://github.com/harmony-contrib/open-deveco/issues/94) |
| 编辑器语义交互 | [语言服务](docs/module-lsp.md)与[编辑器](docs/module-ui.md)提供读写高亮、引用计数、联动编辑、优化导入和按工程保存动作 [#93](https://github.com/harmony-contrib/open-deveco/issues/93)。支持键盘触发的快速文档、快速定义、类型信息与手动参数信息，悬浮文档可固定、跳转并停靠到[Documentation 工具窗口](docs/module-ui.md#快速文档定义与类型信息) [#476](https://github.com/harmony-contrib/open-deveco/issues/476)。 | — |
| ArkTS 和配置检查 | [语言服务](docs/module-lsp.md)提供引用、重命名、签名提示 [#1](https://github.com/harmony-contrib/open-deveco/issues/1)、工程检查 [#13](https://github.com/harmony-contrib/open-deveco/issues/13) 和 JSON5 校验补全 [#14](https://github.com/harmony-contrib/open-deveco/issues/14)。支持 SDK Schema 与跨文件配置检查 [#72](https://github.com/harmony-contrib/open-deveco/issues/72)、API 迁移与设备能力检查 [#73](https://github.com/harmony-contrib/open-deveco/issues/73)、ArkUI 重构、层级导航和离线 API 文档 [#75](https://github.com/harmony-contrib/open-deveco/issues/75)、增量检查与 SARIF 报告 [#76](https://github.com/harmony-contrib/open-deveco/issues/76)、国际化资源检查 [#90](https://github.com/harmony-contrib/open-deveco/issues/90) | — |
| 多语言开发 | [工具链](docs/module-toolchain.md)编排[仓颉](docs/module-cj.md)、[Rust](docs/module-rs.md) 和 [C++](docs/module-cpp.md) 子工程的构建与诊断 [#2](https://github.com/harmony-contrib/open-deveco/issues/2)。支持 NAPI 绑定生成、跨语言跳转与多 ABI 构建 [#74](https://github.com/harmony-contrib/open-deveco/issues/74)。提供头源切换、类和成员生成、包含层次结构与 CMake 联动 [#91](https://github.com/harmony-contrib/open-deveco/issues/91) | — |
| 构建和签名 | [构建服务](docs/module-build.md)支持多目标配置 [#3](https://github.com/harmony-contrib/open-deveco/issues/3)、签名向导和本地签名 [#4](https://github.com/harmony-contrib/open-deveco/issues/4)。可分析任务耗时与包体 [#22](https://github.com/harmony-contrib/open-deveco/issues/22)。支持混淆配置与发布包校验 [#37](https://github.com/harmony-contrib/open-deveco/issues/37)、自定义 Hvigor 任务与热重载补丁 [#79](https://github.com/harmony-contrib/open-deveco/issues/79)。支持 [端云开发](docs/module-project.md#端云一体化) 和 AGC 运维 [#87](https://github.com/harmony-contrib/open-deveco/issues/87) | — |
| 预览与布局检查 | [预览器](docs/module-preview.md)可在匹配的 SDK 上运行像素预览 [#5](https://github.com/harmony-contrib/open-deveco/issues/5)。[布局检查器](docs/module-device.md)可联动截屏和组件树 [#15](https://github.com/harmony-contrib/open-deveco/issues/15)。支持实时布局、状态绑定、渲染树、3D 图层及离线快照 [#77](https://github.com/harmony-contrib/open-deveco/issues/77)、多设备同屏与保留状态的热重载 [#78](https://github.com/harmony-contrib/open-deveco/issues/78) | — |
| 设备与模拟器 | [设备工具](docs/module-device.md)支持 QEMU 管理 [#7](https://github.com/harmony-contrib/open-deveco/issues/7)、文件传输、无线连接、应用管理、投屏与 HiLog [#17](https://github.com/harmony-contrib/open-deveco/issues/17)。[应用检查器](docs/module-device.md)可读取可调试应用的数据并检查网络事件 [#34](https://github.com/harmony-contrib/open-deveco/issues/34)。支持按设备能力开放的轨迹、传感器和快照控制 [#86](https://github.com/harmony-contrib/open-deveco/issues/86) | — |
| 终端 | [桌面终端](docs/module-device.md)已接入 `nsh-ghostty`，支持多会话、切换 Shell、查找与重启，可拆分终端并为每个会话注入工程环境 [#30](https://github.com/harmony-contrib/open-deveco/issues/30) | — |
| 调试与测试 | [调试器](docs/module-dap.md)支持 ArkTS 会话 [#6](https://github.com/harmony-contrib/open-deveco/issues/6) 和 Native 附加调试 [#16](https://github.com/harmony-contrib/open-deveco/issues/16)，并支持执行控制及预览器调试 [#92](https://github.com/harmony-contrib/open-deveco/issues/92)。[Hypium](docs/module-test.md)支持用例树、执行、失败重跑与覆盖率 [#8](https://github.com/harmony-contrib/open-deveco/issues/8)，以及统一调用栈、内存调试与设备测试扩展 [#80](https://github.com/harmony-contrib/open-deveco/issues/80) | — |
| 性能与故障 | [Profiler](docs/module-profiler.md)支持采样、内存、帧与启动分析 [#18](https://github.com/harmony-contrib/open-deveco/issues/18)，以及 FaultLog 导入和符号反解 [#19](https://github.com/harmony-contrib/open-deveco/issues/19)，AppAnalyzer 本地应用体检和 RenderService 绘制区域分析 [#83](https://github.com/harmony-contrib/open-deveco/issues/83)，以及堆转储、能耗和网络分析 | GPU 硬件计数器和底层绘制指令重放 |
| 版本控制 | [Git 工作流](docs/module-project.md)支持变更树、暂存提交、分支管理与行内标记 [#11](https://github.com/harmony-contrib/open-deveco/issues/11)，以及非快进更新、变基、拣选、搁置、补丁和提交检查 [#82](https://github.com/harmony-contrib/open-deveco/issues/82)，以及[具名变更列表、跨仓库联合操作与冲突审阅](docs/git-deveco-alignment.md) [#165](https://github.com/harmony-contrib/open-deveco/issues/165)，以及控制台、内联差异预览、提交检查、分支推送和子模块 [#231](https://github.com/harmony-contrib/open-deveco/issues/231) | 跨根工作区映射、批量冲突处理 |
| 平台扩展 | [本地插件平台](docs/phase-7-platform.md)提供 Rust SDK、Wasm 宿主和权限控制 [#50](https://github.com/harmony-contrib/open-deveco/issues/50)。[AI 助手](docs/module-ai.md)支持手动调用 MCP 工具 [#23](https://github.com/harmony-contrib/open-deveco/issues/23)、UI Generation 与 Application Agent 面板、构建/检查/AppAnalyzer 一键 AI Fix、内联 Diff Further Edit 与逐行接受、内联提问、提示词模板与本机 SDK 知识库索引及只读技能目录入口；Application Agent 默认固定于右侧栏，首次使用显示可滚动合作协议，区分受支持、未配置与服务不可用状态 [#478](https://github.com/harmony-contrib/open-deveco/issues/478)；左侧编程智能体默认固定独立入口，首次使用显示协议、隐私说明与默认关闭的独立数据分析选择，未配置时引导选择受支持服务 [#474](https://github.com/harmony-contrib/open-deveco/issues/474)。[MCP 服务端](docs/module-mcp.md)提供本地工具与逐次授权 [#84](https://github.com/harmony-contrib/open-deveco/issues/84)。[签名插件市场](docs/module-plugin.md#签名插件市场)支持自托管索引、权限预览、升级、撤回与离线回滚 [#85](https://github.com/harmony-contrib/open-deveco/issues/85) | — |
| 宿主与交付 | [桌面宿主](docs/module-desktop.md)覆盖 Windows、macOS 和 Linux。macOS 支持用户确认后捕获 IDE 本地内存快照 [#529](https://github.com/harmony-contrib/open-deveco/issues/529)。[每日提示](docs/module-ui.md#每日提示)展示常用操作和当前快捷键 [#528](https://github.com/harmony-contrib/open-deveco/issues/528)。[满意度调查](docs/module-ui.md#满意度调查)提供与缺陷反馈独立、确认后才打开受控地址的自愿入口 [#483](https://github.com/harmony-contrib/open-deveco/issues/483)。[CI](.github/workflows/ci.yml)和[发布流程](.github/workflows/release.yml)支持三端测试与打包 [#21](https://github.com/harmony-contrib/open-deveco/issues/21)。[鸿蒙宿主](docs/module-harmonyos.md)提供 ArkUI 工作区 [#24](https://github.com/harmony-contrib/open-deveco/issues/24)。应用目录和 URI 由统一的路径服务处理 [#44](https://github.com/harmony-contrib/open-deveco/issues/44)，并提供更新与诊断包 [#95](https://github.com/harmony-contrib/open-deveco/issues/95) | — |

---

## 1. 已完成基线（Phase 0 ~ Phase 6）

各模块已实现的核心能力见 [文档索引](./docs/README.md)。

- **抽象与隔离层（`crates/core`）**：在 `core::plugin` 定义 `PluginService` 与 `ToolService`，并定义后端服务（`ProjectService`、`TestService`、`LspService`、`BuildService`、`DeviceService`、`DapService`、`PreviewService`、`ProfilerService`、`TerminalService`、`LogService` 及 `cj` / `rs` / `cpp` 三套 `LanguageToolchainService`）及跨模块 DTO，确保业务模块互不直接依赖。
- **NSH 0.10.0 UI 与 GPUI 桌面宿主（`crates/ui` + `crates/desktop`）**：
  - [#20](https://github.com/harmony-contrib/open-deveco/issues/20) [随处搜索与命令面板](docs/module-ui.md) 共用命令表，支持切换键位预设、自定义快捷键和冲突检测，并通过 [SQLite 会话](docs/module-project.md) 恢复工程标签、光标、分屏和工具区布局。
  - [#42](https://github.com/harmony-contrib/open-deveco/issues/42) [工作区布局与图标](docs/module-ui.md)采用单行自适应工具栏和底部路径，文件树与标签页共用图标映射，工具面板统一标题与加载动画。欢迎页根据工程文件识别内置模板并显示对应图标。macOS 系统菜单接入已有命令，新建向导、克隆仓库、设置和设备管理等窗口统一布局与交互。
  - [#427](https://github.com/harmony-contrib/open-deveco/issues/427) [命名工具窗口布局](docs/module-ui.md#命名工具窗口布局)支持跨工程保存、应用和恢复工具区快照，保留当前工程的编辑器分屏和未保存内容。
  - [窗口布局](crates/ui/src/controls/viewport.rs)统一处理系统按钮、安全区、折叠屏保留区域与软键盘，紧凑工作区按可用宽度切换侧栏。
  - `crates/ui` 完全基于平台无关的 `nsh-core` + `nsh-base` 编写，按 `windows/`（独立 OS 工具窗口）、`panels/`（一面板一文件）、`editor/`、`modals/`、`store/` 模块化拆分；支持 4 国语言 YAML 实时切换、明暗、高对比度和系统跟随主题、ArkTS 增量语法高亮与具名 Lucide SVG 图标。
  - `crates/desktop` 统一使用 `nsh-platform-gpui`（`gpui-fast` 后端）覆盖 **Windows / Linux / macOS**，支持集成隐藏标题栏、`--headless` 后端服务装配自检与三端应用图标。
- **工程、构建、语言与调试主干（`project` / `build` / `device` / `lsp` / `dap` / `log` / `cj` / `rs` / `cpp`）**：
  - 打通工程解析、8 套模板新建、Git CLI 隔离操作、工作区全文检索、SQLite 最近项目/配置/本地历史、OHPM 多作用域依赖管理、`arkdown` 构建与零 JRE `hapsigner` 本地签名、`hdc` 设备管理与 `hilog` 流、`portable-pty` 终端、`oxc` + Sidecar 双层 LSP、标准 DAP + 内置 ArkJS CDP 调试以及三级文件日志。
- **可视化分析引擎（`preview` / `profiler` / `device::inspector`）**：
  - `crates/preview` 落地 `ArkPreviewService`（ArkUI 结构解析、SDK 帧流与交互）；
  - `crates/device` 落地 `uitest dumpLayout` 布局抓取与设备 FaultLog 拉取；
  - `crates/profiler` 落地 `ArkProfilerService`（设备采样、火焰图、堆快照、帧与启动时间轴及 FaultLog 摘要解析）。

---

## 2. 详细分阶段开发计划

### Phase 2：工程深度模型、工具链配置与内置终端（已完成）

- `crates/project`：完成多模块/Target 与 SDK 版本解析、文件树增删改与 `notify` 监听、`resources/` `$r()` 索引、ArkTS/TS/JSON5/C++/Cangjie 大纲提取以及 SQLite 工具链配置持久化与自动探测。
- `crates/device` + `crates/ui`：通过 `TerminalService` 将 `portable-pty` 接到 `nsh-ghostty`。左侧工具条切换全宽底部面板，终端支持配置工具链环境、本地 Shell 与 HDC Shell、多标签、分屏、源码跳转、查找和最大化。桌面使用 `TitleBarStyle::Hidden` 跨平台集成标题栏。

---

### Phase 3：构建、签名与设备/日志全链路闭环（已完成）

- **构建与签名流水线（`crates/build`）**：统一流式命令执行器（超时/取消）、内置 `ohpm-core` 安装、Arkdown 检查和构建、诊断提取。本地签名已由 `hap-sign-tool.jar` 演进为纯 Rust 零 JRE 的 `hapsigner`（`harmony-contrib/hapsigner-rs`，支持 V2/V3 与 `fs-verity`，按产品绑定签名配置，支持图形化密钥和 CSR 向导、OpenHarmony 调试套件、验签与 `ExternalSigner` 回调）。
- [构建与包体分析](docs/module-build.md)支持导入 Hvigor 报告、比较任务耗时、查看并行时间轴、检查 HAP/HSP/HAR/APP 文件大小、模块信息与签名。
- **设备通信与 HiLog（`crates/device`）**：`hdc` CLI 封装（设备枚举、端口转发、安装、`aa start`、`pidof`）与 `HiLogStream` 实时过滤着色。

---

### Phase 4：多语言 LSP、Lint 与格式化（`crates/lsp` — 已完成）

- [跨语言互操作](docs/module-interop.md)支持 ArkTS 跳转至原生实现、反查引用、NAPI 双向生成和仓颉产物同步。CMake 按模块 ABI 分目录构建，主机测试使用 CTest。IDL 与 Taihe 文件可调用外部 SDK 生成接口。
- **第一层（Rust 原生离线）**：集成 `oxc_parser` / `oxc_formatter` / `oxc_allocator` / `oxc_span` (`OHOS 1526b2c9`) 实现 `.ets`/`.ts` 毫秒级解析、ArkTS Code Linter、格式化、本地符号补全/Hover/跳转（含 `@kit.*` / `@ohos.*` / `oh_modules` 导入解析），及 `json5` 工程配置校验与格式化。
- **第二层（JSON-RPC 2.0 Sidecar）**：标准 `Content-Length` Stdio 客户端按需探测并托管 `arkts-lsp`（OHOS OXC + tsrs） 与 NDK `clangd`，缺失时平滑回退第一层。

---

### Phase 5：断点调试系统（`crates/dap` — 已完成）

- 双模式调试引擎：标准 DAP（`arkts-dap` / `lldb-dap`）与零外部二进制依赖的纯 Rust WebSocket + ArkJS CDP 桥接器；联动 `hdc aa start -D`、`pidof` 与 `fport` 实现行号槽断点、暂停行高亮、调用栈、作用域变量与表达式求值。
- [ArkTS 调试](docs/module-dap.md) 支持条件、次数、日志及异常断点，线程与栈帧切换、变量树、运行时写入、悬浮求值和按项目保存的 Watch。按产品读取 Source Map，运行或调试时可为修改的 ArkTS 代码构建签名 HQF 并应用到当前设备。

---

### Phase 6：预览器、UI 检查器、性能分析、工作区检索与 VCS（已完成）

1. **ArkUI 结构化预览与 SDK 探测（`crates/preview` + `crates/ui`）**：
   - `ArkPreviewService` 与 `parser.rs` 提取 `@Entry`/`@Component`、`@State`/`@Prop`/`@Link`/`@Watch` 及 `build()` 声明式节点树与链式修饰符，并自动探测 SDK `rich_previewer` / `lite_previewer`。
   - 右侧 `Previewer` 面板提供 Phone / Foldable / Tablet 设备外框切换、保存自动重绘与状态/节点结构视图。
2. **ArkUI Inspector 与 Profiler / FaultLog（`crates/device` + `crates/profiler` + `crates/ui`）**：
   - **Inspector** 支持通过 HDC 转发检查调试进程、静态抓取与离线快照。在底部面板查看组件树、RS 渲染树、三维图层、属性、状态绑定和窗口事件，按组件源码行列跳转。
   - **Profiler & FaultLog**：`ArkProfilerService` 实现采样会话、V8/ArkCompiler `.cpuprofile`（含 CDP 包装格式）热点排序与 FaultLog 文本解析；`crates/device` 实现从 `/data/log/faultlog/faultlogger` 拉取 `jscrash`/`cppcrash`/`appfreeze`/`syswarning`；底部 `Profiler` 面板支持导入 `.cpuprofile`、展示热点占比条与设备 FaultLog 列表。
3. **工作区全文检索、本地历史记录与 Git（`crates/project` + `crates/ui`）**：
   - 编辑器支持正则查找与替换、多光标与列选择模式（状态栏指示器）、大小写与行排序、CamelHumps 子词移动、代码块跳转、完整代码折叠命令族、打印边距标尺、空白字符/缩进参考线/当前行/末行后滚动/字体连字开关，以及带语法高亮、水平滚动同步和可配置行数的粘性行；并提供助记书签（描述、持久化、代码预览工具窗与断点归组）、最近位置切换、行列跳转、前进后退、面包屑符号钻取与文件格式控制。工作区搜索支持正则、全词、Glob、Git 忽略规则和分组定位，确认替换前预览改动并为原文件保存本地历史。
   - 资源管理器支持限定符对照、标量编辑、缺失翻译和静态引用检查，以及 PNG 和 JPEG 缩略图。主编辑区和分屏支持图片与 SVG 媒体预览（自然尺寸、类型与文件大小、适应/100%/200% 缩放与棋盘格背景），资源对照表编辑器按限定符矩阵编辑/删除 string、color、float，媒体目录右键提供分层图标向导生成前景/背景 PNG 与 `layered_image.json`。
   - **本地历史**：SQLite `local_history` 表（保存文件自动快照、单文件最多保留 50 条）+ 标签右键 `本地历史记录` Diff 对比与恢复弹窗。
   - **Git 集成**：`crates/project/src/git.rs` 安全封装系统 `git` CLI（超时/防参数注入/工作区边界校验），驱动欢迎页克隆、状态栏分支菜单、左侧提交树、底部 Git 提交图与分支树、编辑区 Diff 和独立三栏合并窗口。支持无仓库初始化、多文件夹、聚合历史和筛选。功能差异见 [Git 工作流对照](docs/git-deveco-alignment.md)。进展见 [#11](https://github.com/harmony-contrib/open-deveco/issues/11) 和 [Git 工作流](docs/module-project.md#git-工作流)。
4. **模板脚手架、OHPM 索引窗口与设置校验（`crates/project` + `crates/ui`）**：
   - 8 套内置工程模板（`EmptyAbility`、`AtomicService`、`NativeCpp`、`RustNative`、`CangjieInterop`、`WebAbility`、`ServiceWidget`、`CloudProgram`），双步向导支持 SDK、模块名、设备选择、语言选项以及本地和 HTTPS 模板清单。
   - OHPM 索引支持停靠、浮动与独立窗口切换，在模式切换间保留检索词、模块、作用域、分页与当前包，并支持 `dependencies`/`devDependencies`/`dynamicDependencies` 作用域切换、私服地址持久化、手动添加、已安装过滤与分页检索。在线包区从仓库 `tech-map` 元数据加载可展开分类树，支持全选与部分选择状态、多选分类与关键词组合过滤、切换分类重置分页与清除选中，并在仓库未提供分类元数据时提示而不把结果视为空搜索（[#451](https://github.com/harmony-contrib/open-deveco/issues/451)）。
   - 工具链设置窗口支持原生路径浏览（`Browse…`）与实时路径状态校验徽章。

---

### Phase 7：深度对标 DevEco Studio 与跨端发布（进行中）

- [x] [ArkUI-X 工程](docs/module-project.md)支持 SDK 检测、跨端工程创建与模块转换、Android 和 iOS 构建、Android 设备及 iOS 模拟器部署。

- [x] [#8](https://github.com/harmony-contrib/open-deveco/issues/8) [Hypium 测试运行器](docs/module-test.md) 支持本地与设备测试、本地及设备断点调试、失败重跑、行和分支覆盖率、测试生成及报告导出。
- [x] [#50](https://github.com/harmony-contrib/open-deveco/issues/50) 本地插件平台。[Core 协议](docs/module-core.md#4-插件协议)、[Rust SDK](docs/module-plugin-sdk.md)、[Wasm 宿主](docs/module-plugin.md)，支持按项目授权、插件管理、主题、语言、命令、菜单、文件图标与工具窗口。
- [x] 文件菜单和欢迎页共用独立设置窗口，支持按关键字查找外观、键位、编辑器、插件、SDK 和工具链等设置。
- [x] 语义高亮、文档符号、已打开文档间的定义、引用与重命名，支持撤销跨文件编辑。
- [x] 插件设置、表单、快捷选择、文件夹图标、私有存储及离线签名安装和更新。搜索和切换插件时保留[配置草稿](docs/module-plugin.md#插件设置)。
- [x] [#409](https://github.com/harmony-contrib/open-deveco/issues/409) [演示模式](docs/module-ui.md#演示模式)在「视图 → 外观」提供独立的进入与退出入口和可自定义快捷键，临时放大编辑器字号与界面缩放并隐藏工具窗口、侧栏和状态栏；退出时恢复停靠布局、面板与文件级字号状态，不改写或回滚已保存的非演示偏好。
- [x] [#469](https://github.com/harmony-contrib/open-deveco/issues/469) 插件层级设置树与工作区级覆盖（`.open-deveco/plugin-settings.json`）、温和 schema 迁移、免重启热重载与本地 Dev Extension 自动监听、完整 `ode-plugin` CLI（`init`/`build`/`dev`/`sign`/`index`/`import-zed`/`test`）及原生 `MockHost` 测试 SDK。
- [x] [#462](https://github.com/harmony-contrib/open-deveco/issues/462) 插件异步后台任务进度与取消、IDE 通知 API、操作系统密钥库 `storage.secrets` 及多方法受限 HTTPS。
- [x] [#465](https://github.com/harmony-contrib/open-deveco/issues/465) 插件工程树装饰与自定义树视图、v2 多文件/多模块模板与文件模板组、Search Everywhere 页签/混合结果、扩展条件上下文与 `host::set_context`、嵌套动作组及键位映射中的插件动作与 Chord。
- [x] 用户配置的运行、测试、VCS 动作、DAP 适配器和单次 stdio MCP 调用。
- [x] API 1.5 将 ArkTS、Oxk 和 clangd 接入内置插件清单，支持按方法追加或替换提供者。新增受权限控制的工作区文件、HTTPS、工程模型、只读语法树、跨插件事件和常驻实例。编辑器接入行内命令、标记、结构选区和多标签工具窗。见 [能力与限制](docs/phase-7-platform.md)。
- [x] API 1.4 增加 [Tree-sitter 语法服务](docs/module-syntax.md)、Wasm 语法进程、折叠、大纲和注入查询。ArkTS 通过 [oxk-zed 原生服务](docs/arkts-server.md) 接入，内置与插件语言请求移到后台，C/C++ 使用 clangd。
- [x] API 1.3 支持独立语法与片段资源、授权工程索引、未打开文档的重构预览和撤销、自定义文本编辑器及事件订阅。
- [x] 本地依赖版本与生命周期、双向授权的插件间服务、结构化测试树、VCS 变更列表和导航。范围见[验收表](docs/phase-7-platform.md)。
- [x] 测试用例发现、保存后自动刷新、单项运行、用户配置的单项调试绑定。
- [x] [API 1.6](docs/phase-7-platform.md) 支持基于 Tree-sitter 节点的可写 PSI、跨文档重构预览、冲突检查和多级撤销重做。Demo Tools 提供五种有明确适用范围的变换。
- [x] Wasm 和原生测试覆盖率、LCOV 合并与编辑器标注。扩展 Git 提供方、差异、逐行追溯、暂存、提交、分支、快进合并、需确认的非快进合并和冲突审阅。
- [x] [ArkTS 结构化重构和层级导航](docs/module-ui.md#arkts-重构与导航) 支持组件提取、资源写入、工程内文件移动和 ArkTSDoc 导出。
- [x] [API 参考窗口](docs/module-ui.md#arkts-重构与导航)支持按当前产品与 SDK 查询声明、浏览详情和打开 SDK 管理器。
- [x] [语言服务](docs/module-lsp.md#postfix-补全实时模板与-arkui-智能编辑)与[编辑器](docs/module-ui.md#编辑器后缀补全实时模板与格式化弹窗)提供 Postfix 补全、多语境 Live Templates（`Cmd+J` / `Cmd+Alt+J`）、ArkUI Wrap With / Remove Wrap、ArkTSDoc、参数对象、资源创建弹窗、Complete Current Statement 与 Reformat File 弹窗。
- [x] [#479](https://github.com/harmony-contrib/open-deveco/issues/479) [编辑器顶部通知横幅](docs/module-ui.md#编辑器顶部通知横幅)为每个编辑窗格提供配置同步、CMake 重载、资源编辑器、只读/大文件说明、解析失败简化高亮、Clang-Tidy、C++ 附加源码和 AI Fix 等上下文横幅，支持多动作、堆叠上限与会话/持久关闭。
- [ ] 完整语义解析、跨语言类型与引用推导、通用文件移动重构、[插件接口](docs/module-plugin.md)的第三方仓库写入。
- [x] [#232](https://github.com/harmony-contrib/open-deveco/issues/232) [MCP 工具](docs/module-mcp.md)可经授权编辑未保存缓冲区并撤销。[AI 助手](docs/module-ai.md)支持多服务连接复用、前后文补全、设备截图和用量显示。
- [x] [#84](https://github.com/harmony-contrib/open-deveco/issues/84) [MCP 服务端](docs/module-mcp.md)支持 stdio、回环 HTTP、工程工具、调用审计和执行授权。
- [x] [#23](https://github.com/harmony-contrib/open-deveco/issues/23) [AI 助手](docs/module-ai.md)提供可选模型服务、代码上下文、行内补全与手动调用 MCP 工具。[声明式插件](docs/module-plugin.md)可扩展工程首页和 JSON5 校验。

1. **[Previewer 像素渲染与交互](docs/module-preview.md)**：
   - [x] 支持 SDK 预览进程、页面与组件、卡片、设备形态切换、输入回传、源码双向定位和保存增量重载。无匹配引擎时保留结构化预览。
   - [x] Stage 页面局部热更新、多设备同屏、自定义设备配置、独立字号、API Mock 和 PreviewerLog。
   - [x] 预览器跟随构建变体，支持运行时组件树、属性联动、同步输入和原始帧导出。[ArkUI Inspector](docs/module-ui.md#arkui-inspector) 支持窗口选择、属性筛选和交互式盒模型。
2. **Profiler 深度采样与崩溃符号反解（`PLACEHOLDER-07` 深化）**：
   - [x] [Profiler](docs/module-profiler.md) 接入 Ark CDP 与 HDC，支持 CPU 火焰图、堆快照支配树及对比、PSS、帧与启动时间轴和整机网络速率。
   - [x] [Profiler](docs/module-profiler.md) 支持 ArkVM 动态堆快照、能耗采样与 Inspector 请求分析。
   - [#230](https://github.com/harmony-contrib/open-deveco/issues/230) [Profiler](docs/module-profiler.md) 提供实时监控、多会话导入导出、分配采样、线程泳道及应用体检基线。[数据库检查器](docs/module-device.md) 支持设备事务写入、偏好设置集合和数据导出。
   - [x] [#83](https://github.com/harmony-contrib/open-deveco/issues/83) [AppAnalyzer 与图形分析](docs/module-profiler.md) 支持本地自动和手动体检、分项阈值、报告导出、RenderService 节点分步查看和绘制区域叠加。
   - [#470](https://github.com/harmony-contrib/open-deveco/issues/470) [AppAnalyzer](docs/module-profiler.md) 增加云测试入口与只读预检确认流程，区分未配置、未登录、权限不足和就绪状态，确认后构建签名 APP 并提交 AGC 任务，支持取消返回焦点和任务状态查看。
   - [#468](https://github.com/harmony-contrib/open-deveco/issues/468) [AppAnalyzer](docs/module-profiler.md) 增加独立的远程真机选择入口，通过只读服务状态区分本地已连接、远程已连接、需要登录、未配置与无可用设备；支持刷新、筛选、键盘打开与 Esc/取消返回焦点，远程选择不修改运行工具栏设备，未配置或空列表时不伪造可用目标。
   - [#501](https://github.com/harmony-contrib/open-deveco/issues/501) [Profiler 与设备](docs/module-profiler.md) 新增右侧 Graphics Profiler（帧流、Render Pass / Draw Call、GPU 计数器、资源检查器与画布叠加）、停靠式 Simulator 与底部 Simulator Profiler，以及全画布场景模板库、同步游标/时间标尺、时间标记和多会话对比。
   - [x] [#19](https://github.com/harmony-contrib/open-deveco/issues/19) [FaultLog 堆栈分析](docs/module-profiler.md) 支持完整日志、离线导入、ArkTS Source Map 与 Native LLVM 反解、工程帧源码跳转。
3. **测试与代码质量体系**：
   - [x] [Hypium](docs/module-test.md)提供测试树、结果面板和覆盖率报告。[Code Linter](docs/module-lsp.md)支持工程检查与增量诊断。
   - [x] [#433](https://github.com/harmony-contrib/open-deveco/issues/433) 覆盖率空态与工具栏支持从磁盘导入 CI 覆盖率报告，校验格式、映射工程路径，取消或失败时保留当前结果且不触发测试、构建或部署。
   - [ ] 扩展 ArkTS 安全与合规检查。
4. **签名、模拟器与设备进阶能力（`PLACEHOLDER-03` / `PLACEHOLDER-06`）**：
   - [x] [#79](https://github.com/harmony-contrib/open-deveco/issues/79) [Hvigor 构建与签名](docs/module-build.md)支持按运行配置切换后端、发现并执行自定义任务、保存时自动推送 HQF、通过外部 AGC 适配器申请调试材料和 APP 发布预检。
   - [#7](https://github.com/harmony-contrib/open-deveco/issues/7) [本地模拟器](docs/module-device.md)已接入 OpenHarmony QEMU 镜像下载、虚拟设备管理、HDC 自动连接和本地 DevEco 实例启动。
   - [x] [#17](https://github.com/harmony-contrib/open-deveco/issues/17) [设备工具](docs/module-device.md)支持浏览和传输设备文件、无线连接、已安装应用管理、截屏与投屏控制、GIF 录制。HiLog 支持跟踪当前应用进程、组合筛选、导出和点击堆栈跳转。
5. **多语言深水区、三端 CI 与鸿蒙原生宿主**：
   - [x] 通过[工具链执行层](docs/module-toolchain.md) 支持仓颉、Rust 和 C/C++ 子工程构建、清理、格式化和编译诊断，接入 rust-analyzer、LSPServer 和 clangd。Rust 原生构建使用 ohpm-rs。
   - [x] [#16](https://github.com/harmony-contrib/open-deveco/issues/16) [混合调试](docs/module-dap.md) 支持附加应用进程、管理端侧 LLDB 服务、在 ArkTS 与 Native（C/C++、Rust、仓颉）之间切换调试上下文。
   - [x] [#80](https://github.com/harmony-contrib/open-deveco/issues/80) 支持同线程混合帧、异步调用链、智能步入、数据断点、内存与转储查看、多设备运行和 [Hypium 测试扩展](docs/module-test.md)。
   - [x] [#21](https://github.com/harmony-contrib/open-deveco/issues/21) [CI](.github/workflows/ci.yml) 覆盖 Windows、Linux 和 Apple Silicon Mac 的编译、静态检查、工作区测试与桌面宿主自检。[发布工作流](.github/workflows/release.yml) 按版本标签打包并生成 SHA-256 清单。
   - [#24](https://github.com/harmony-contrib/open-deveco/issues/24) [鸿蒙宿主](docs/module-harmonyos.md) 在 ArkUI 表面复用欢迎页与工作区，提供应用内代码分析、编辑和预览。支持沙箱 AI 和 Wasm 插件，通过[远程开发节点](docs/module-companion.md)接入终端、设备桥接、语言服务、远程构建与调试 [#166](https://github.com/harmony-contrib/open-deveco/issues/166)。

---

## 3. 工程执行规范提醒

- **严守单模块隔离与依赖方向**：禁止在 `crates/ui` 中直接执行外部 CLI 或协议解析，跨模块协作一律通过 `crates/core` Trait / DTO 或 `crates/desktop` 编排完成。
- **每个功能模块必须独立可测**：`core`、`project`、`build`、`device`、`lsp`、`dap`、`preview`、`profiler`、`log`、`cj`、`rs`、`cpp` 在无 GUI 状态下通过 `cargo test -p <crate>` 独立验证逻辑正确性。
- **编译并发**采用 Cargo 默认设置或用户配置。

### Issue #3 构建与运行配置

- 工程按 product、target 和模式构建，支持四种产物、清理、重建、缓存与签名选择。依赖操作与工程同步使用嵌入式 ohpm-core。
- 运行与调试共用多套配置。按项目保存活动项，按需共享，安装多个 HAP/HSP 后再启动 Ability。
- 工具栏、菜单、状态栏和底部面板共享前台任务与调试会话状态。调试 HAP 支持监听源码保存并生成本地补丁，可按运行配置自动签名并推送至当前运行设备。
- [上游限制](docs/module-build.md#当前工具边界)涉及原子化服务、自定义模式、签名开关、DebugLine 和原子保存时的文件监听。真机联调另需有效设备、签名和调试服务。

### 应用检查（[#34](https://github.com/harmony-contrib/open-deveco/issues/34)）

- [x] [设备服务](docs/module-device.md)支持调试应用的数据库快照、表结构、只读 SQL、分页与 XML 偏好设置。
- [x] [Profiler](docs/module-profiler.md)解析应用上报的 HTTP 诊断事件，在[工具窗口](docs/module-ui.md)显示瀑布图和请求详情。

### 欢迎页和多工程协作（[#36](https://github.com/harmony-contrib/open-deveco/issues/36)）

- [x] [工程窗口](docs/module-ui.md)支持独立工程会话、最近项目分组与置顶、路径重定位和快速偏好设置。
- [x] [示例库](docs/module-project.md)支持分类查找、刷新索引、阅读说明及克隆打开。
- [x] [帮助菜单](docs/module-ui.md#工作区提示与键盘操作)分别打开快速入门工具窗口和 DevEco Studio 用户指南，支持复制指南链接。

### 发布打包与混淆（[#37](https://github.com/harmony-contrib/open-deveco/issues/37)）

- [x] [ArkGuard 配置](docs/module-project.md#arkguard-规则)支持按模块编辑、验证规则文件并保留其他构建模式。
- [x] [多产品发布](docs/module-build.md#多产品-release-归档)支持签名、包结构与权限校验、映射归档和 FaultLog 反解。

- 编辑器 Gutter：支持未保存缓冲区的测试运行/调试/覆盖率图标与状态点、`@Preview`/`@Entry` 快速预览、Override/Implemented/Subclass/声明定义导航与多目标选择、Code Linter 缺陷图标，以及脏缓冲区 Git 块的可撤销回滚。
