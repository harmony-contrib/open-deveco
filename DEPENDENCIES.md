# Open-DevEco IDE 依赖与技术栈全景分析

> **目标**：搭建一个当前面向 **Windows / Linux / macOS** 桌面平台（`crates/desktop`）、功能与 **DevEco Studio** 相当的开源 IDE（`open-deveco`），覆盖鸿蒙应用工程管理、ArkTS/ArkUI（及 C++/Cangjie）编辑与 LSP、构建打包、签名、设备连接、断点调试、UI 预览与性能分析等全链路能力。UI 层采用 **NSH（Native Shell, `https://nsh.dev/docs/`）** 编写，先落地桌面版，同时为未来通过 `nsh-platform-harmonyos` 适配鸿蒙版保留平滑路径。
>
> **说明**：本文档基于对 `github.com/ohos-rs`、`github.com/richerfu`、`github.com/harmony-contrib` 及其紧密关联的鸿蒙开源工具链社区（如 `ohosvscode` / Arkcode、OpenHarmony 官方工具链）的调研整理。受限于网络检索粒度（例如 `ohos-rs` 下约 30 个仓库未能逐一全量拉取源码核验），**尚未确认细节、暂无开源实现或属于官方闭源的部分均已标注 `[占位 / 待核验]`**。

---

## 1. 总体架构分层

要对标 DevEco Studio，整套 IDE 需要由以下 **8 个核心子系统** 组成：

1. **IDE 宿主与编辑器 UI 层**（窗口、多面板工作区、代码编辑器、终端、树视图、设置）
2. **语言智能层（LSP / AST / Formatter / Linter）**（ArkTS `.ets`、TS/JS、JSON5、C/C++、Cangjie）
3. **工程与包管理解析层**（Hvigor 工程识别、`oh-package.json5`、资源索引 `$r()`）
4. **构建、资源编译与签名流水线**（`hvigorw`、`ohpm`、`restool`、ArkCompiler、`hap-sign-tool`）
5. **设备通信与模拟器管理层**（`hdc` 协议/客户端、模拟器镜像管理、真机日志 `hilog`）
6. **调试与协议桥接层（DAP）**（ArkTS 断点调试、Native C++ LLDB 调试、SourceMap）
7. **UI 实时预览与可视化检查层**（ArkUI Previewer、组件树 Inspector）
8. **性能与内存分析层（Profiler）**（CPU/Heap 采样、Trace 分析、崩溃日志解析）

---

## 2. 来自 `ohos-rs` 与 `richerfu` 生态的可复用核心资源

`richerfu`（RangerOvO）是 `ohos-rs` 组织的核心创建者与维护者。面向 **Windows / Linux / macOS 桌面 IDE 本体**，该生态中最核心的宿主机工具链依赖是 **`ohos-rs/oxc-ark`**：

| 模块类别 | 仓库 / 包名 | 来源 | 能力与在 `open-deveco` 中的定位 | 状态 / 备注 |
| :--- | :--- | :--- | :--- | :--- |
| **ArkTS 解析 / Lint / 格式化** | `ohos-rs/oxc-ark` (`oxk` / `@ohos-rs/oxk`) | `ohos-rs` / `richerfu` 参与 | 基于 **OXC**（Oxidation Compiler）改造的 Rust 工具链，运行在桌面宿主机上，支持 ArkTS/ArkUI 语法解析、极速格式化（`oxk format`）及内嵌 `oxlint`（包含 `arkts` 迁移/语法规则插件、`ets-static` 模式） | **IDE 核心复用依赖**；完整语义类型检查与全量 LSP 能力待核验 |
| **用户侧 Rust-ArkTS 模板参考（非 IDE 本体依赖）** | `ohos-rs/ohos-rs`（`ohrs` CLI、`napi-ohos` 等）、`ohos-rs/example` | `ohos-rs` / `richerfu` | Fork 自 `napi-rs`，供**鸿蒙应用开发者**使用 Rust 编写 `.so` 原生模块并暴露给 ArkTS | 仅在未来扩展“Rust 鸿蒙原生工程模板”时参考，非 IDE 自身运行依赖 |
| **待补全仓库清单** | `[占位: ohos-rs 其余 ~20+ 仓库及 richerfu 个人仓库]` | `ohos-rs` / `richerfu` | 需拉取 GitHub 组织仓库列表确认是否已有适用于桌面宿主机的 `hdc`、LSP Wrapper、脚手架等独立仓库 | **`[占位 / 待核验]`** |

### 2.1 来自 `github.com/harmony-contrib` 的核心补充与备份库

[`harmony-contrib`](https://github.com/harmony-contrib) 提供了与 `Open-DevEco` 高度互补的 ArkTS 语法、QEMU 模拟器及 Rust Ability 底座能力，已纳入技术备份与远期扩展清单：

| 仓库名 | 来源 | 在 `Open-DevEco` 中的定位 | 建议用途（主用补充 / 备份） |
| :--- | :--- | :--- | :--- |
| **`harmony-contrib/hapsigner-rs`** | `harmony-contrib` | **零 JRE 依赖的纯 Rust 鸿蒙包签名库与 CLI（`hap-sign`）**，支持 HAP V2/V3、CMS/PKCS#7、ECDSA/RSA-PSS、ZIP 对齐、`.abc`/`.so` `fs-verity` 代码签名、`sign-har` 及远端签名扩展接口 `ExternalSigner` | **`crates/build` 核心替换依赖**：直接填补 `PLACEHOLDER-06` 纯 Rust 签名空白，彻底摆脱对 `JAVA_HOME` 与 `hap-sign-tool.jar` 的强依赖 |
| **`harmony-contrib/ohpm-rs`** | `harmony-contrib` | 纯 Rust 重写的 OpenHarmony 包管理器 CLI（注意：其内部 `ohpm-core/LICENSE` 为 `All rights reserved` 未开源授权，严禁以 Rust Crate 形式内嵌至本项目 GPL-3.0 核心源码中） | **`crates/build` 外部 CLI 备份替代方案**：通过 `ToolchainSettings::ohpm_path` / `$CARGO_HOME/bin` / `PATH` 以外部子进程方式调度 `ohpm-rs` CLI 替代 Node.js 版官方 `ohpm` |
| **`harmony-contrib/tree-sitter-arkts`** | `harmony-contrib` | ArkTS 增量语法解析器（Tree-sitter 语法定义，原生覆盖 `@Entry` / `@Component` / ArkUI DSL 结构） | **`crates/lsp` 折叠范围主用依赖**（MIT 协议，已通过 `tree-sitter` + git 依赖接入）：提供 struct / class / function / block / comment 精确折叠范围；`oxc_parser` 仍承担 Lint/格式化/补全 |
| **`harmony-contrib/oxk-zed`**（`arkts-lsp`） | `harmony-contrib` | 原生 ArkTS 语言服务（tsrs TypeScript 7 Rust 移植 + ohos-rs/oxc fork），覆盖补全/Hover/跳转/引用/重命名/签名/折叠/Inlay/Semantic/CodeAction、SDK ArkUI 声明与 `$r('app.*'/'sys.*')`/`json5` 资源；MIT（传递依赖 `tsrs` 为 Apache-2.0，兼容 GPL-3.0） | **`crates/lsp` 第二层主用语义后端**：以 git rev `10c946be…` 嵌入进程内运行，无 Node 依赖；格式化/Lint 与无 Sidecar 回退继续使用本地 OXC 引擎，`@arkts/language-server` 仅作回退 |
| **`harmony-contrib/ohos-qemu`** | `harmony-contrib` | OpenHarmony 标准系统 QEMU 虚拟机镜像与宿主机启动配置 | **`crates/device` 开源模拟器主用参考 / 闭源模拟器备份**：填补 `PLACEHOLDER-03` 中桌面无真机调试的模拟器运行空白（启动后通过 `hdc` 连接） |
| **`harmony-contrib/openharmony-ability`** | `harmony-contrib` | 纯 Rust 对接 OpenHarmony Ability 生命周期与系统胶水层 | **未来鸿蒙端宿主与工程模板参考**：支撑后续 `nsh-platform-harmonyos` 宿主适配，以及 `PLACEHOLDER-08` 中 Rust+ArkTS 混合应用工程模板 |

---

## 3. 全栈所需库清单（按子系统拆解）

> 本项目确定采用 **纯 Rust + NSH（Native Shell）** 技术栈：`crates/ui` 基于平台无关的 `nsh-core` + `nsh-base` 编写 UI，当前由 `crates/desktop` 通过 **`nsh-platform-gpui`**（GPUI 统一桌面渲染后端，覆盖 Windows / Linux / macOS）运行在桌面端；未来只需对接 `nsh-platform-harmonyos` 即可复用同一套 UI 适配鸿蒙版。

### 3.1 IDE 宿主、NSH 界面框架与编辑器核心

| 能力 | 选定库 / 组件（Rust + NSH） | 来源 | 作用说明 |
| :--- | :--- | :--- | :--- |
| **跨平台 UI 运行时与引擎** | `nsh-core`、`nsh-engine`（Apache-2.0） | `longbridge/nsh` / `https://nsh.dev/docs/` | Shadow Tree、响应式信号（`Signal` / `global`）、Flexbox/Grid 布局（Taffy）、指令挂载与窗口原语 |
| **IDE 基础 UI 组件与编辑器** | `nsh-base`（Apache-2.0） | `longbridge/nsh` / crates.io | 内置无样式基础设施及 IDE 核心控件：`Editor`（Rope 缓冲区、高亮、折叠、诊断、补全）、`Terminal`、`Tabs`、`Tree`、`Resizable`、`SplitView`、`Button`、`Theme` |
| **桌面端平台宿主（`crates/desktop`）** | `nsh-platform-gpui`（`gpui-fast` 后端） | `longbridge/nsh` / crates.io | 统一在 Windows / Linux / macOS 三大桌面平台通过 GPUI GPU 加速绘制 `crates/ui`，并处理窗口、输入法与剪贴板 |
| **未来鸿蒙端扩展宿主（预留）** | `nsh-platform-harmonyos`（参考 `huacnlee/nsh-platform-harmonyos`） | crates.io / NSH 生态 | 后续接入鸿蒙版时挂载同一套 `crates/ui`，通过 ArkUI 原生渲染 |
| **无头 UI 测试框架** | `nsh-testing`（`Headless`） | `longbridge/nsh` / crates.io | 在无桌面窗口环境下运行真实 NSH 引擎，测试点击、输入、视图状态与布局 |
| **内置终端进程桥接（PTY）** | `portable-pty`（配合 `nsh_base::terminal`） | crates.io | 驱动交互式 `hvigorw`、`ohpm`、`hdc shell` 终端会话 |
| **本地历史数据库与配置解析** | `rusqlite`（`bundled`）、`dirs`、`json5`、`serde` | crates.io | 持久化保存已打开/导入的项目记录到 SQLite，并解析 `app.json5` / `module.json5` / `build-profile.json5` / `oh-package.json5` |
| **异步运行时与序列化** | `tokio`、`serde`、`serde_json`、`json5` | crates.io | 后台进程调度、JSON-RPC 通信、JSON5 配置读写 |
| **文件监听与快速检索** | `notify`、`ignore`、`grep-searcher`（ripgrep 内核） | crates.io | 工作区文件变更监听、全局文本搜索、`.gitignore` 过滤 |

---

### 3.2 语言服务层（LSP、语法分析、Lint、Formatting）

这是对标 DevEco Studio 编码体验最核心的一环。目前社区中纯 Rust 的 ArkTS 全量语义类型推导尚未完全替代 TS 编译器，因此建议采用 **混合 LSP 架构**：

| 语言 / 文件类型 | 所需库 / 仓库 | 来源 | 职责 | 状态 / 缺失标注 |
| :--- | :--- | :--- | :--- | :--- |
| **ArkTS 解析 / Lint / 格式化与折叠** | `oxc_parser` / `oxc_codegen` / `oxc_allocator` / `oxc_span` (`0.153`, MIT)；`ohos-rs/oxc-ark` (`oxk`) 参考规则；`harmony-contrib/tree-sitter-arkts` + `tree-sitter` | crates.io / `ohos-rs` / `harmony-contrib` | 第一层极速 `.ets` / `.ts` 解析、Code Formatting 与 ArkTS Lint 规则检查；`tree-sitter-arkts` 提供 ArkUI DSL 精确折叠范围（已于 `crates/lsp` 落地） | 已集成（Rust 原生 + tree-sitter 折叠） |
| **ArkTS 完整 LSP 与语义检查** | `harmony-contrib/oxk-zed` (`arkts-lsp`)：`tsrs` + ohos-rs/oxc fork；回退：`@arkts/language-server`（`ohosvscode/arkTS`） | `harmony-contrib` / `ohos-rs` / `ohosvscode` | 原生 Rust ArkTS LSP（补全、跳转、引用、重命名、签名、语义/折叠/Inlay、CodeAction、SDK ArkUI 声明与 `$r`/JSON5 资源）；`@arkts/language-server` 仅作为回退 | 已集成（嵌入式 `arkts-lsp`）；遗留 Node Sidecar 可选回退 |
| **ArkTS 编译器前端** | `ohos-typescript`（OpenHarmony `third_party_typescript`） | OpenHarmony / `ohosvscode` | 提供 `ScriptKind.ETS`、ArkUI 装饰器（`@Component`、`@State` 等）与 SDK `.d.ts` 类型检查 | `@arkts/language-server` 核心依赖 |
| **ArkTS 纯 Rust 类型推导** | `[占位: Rust ArkTS Semantic / Type Checker]` | 待定 / 未来替代 | 若要彻底摆脱 Node.js 版 `ohos-typescript`，需等待 `oxc` 类型检查器 + ArkTS 规则完善 | **`[占位 / 暂无成熟开源方案]`** |
| **JSON5 配置校验** | `json5` + `jsonschema`（或 `schemars`）+ 鸿蒙 Schema | `ohosvscode/arkTS` / 自研 | 校验与补全 `app.json5`、`module.json5`、`build-profile.json5`、`oh-package.json5`、`code-linter.json5` | 需收集并维护各 API 版本的 JSON Schema |
| **C / C++ (Native NDK)** | `clangd`（随 OpenHarmony NDK 提供）+ `compile_commands.json` 生成 | LLVM / OHOS NDK | C++ 代码补全、跳转、诊断 | 需从 Hvigor/CMake 构建输出联动生成 `compile_commands.json` |
| **仓颉 (Cangjie)（可选）** | `cangjie_tools` (`LSPServer`, `cjpm`, `cjfmt`) | OpenHarmony `third_party_cangjie_tools` | 若需要像新版 DevEco 一样支持 Cangjie 语言开发 | 按需集成 |
| **IDE 侧 LSP 客户端** | `lsp-types` + 自研 JSON-RPC Client（或借鉴 `helix-lsp` / Zed `lsp` crate） | crates.io | 驱动多语言 LSP 进程（Stdio / Socket）、文档同步、补全、诊断分发 | Rust 侧标配 |

---

### 3.3 工程模型、资源索引与包管理分析

DevEco Studio 能识别多 Module（Entry/Feature/HAR/HSP）、解析 `$r('app.string.xxx')` 资源跳转以及管理 `ohpm` 依赖，需要以下库：

| 模块 | 所需库 / 仓库 | 来源 | 职责 | 状态 / 备注 |
| :--- | :--- | :--- | :--- | :--- |
| **工程结构探测** | `ohosvscode/project-detector`（`@arkts/project-detector`） | `ohosvscode`（Rust + NAPI） | 扫描工作区、解析 `build-profile.json5`、识别 Hvigor 模块与资源目录、支持 `$r` 资源索引定位 | Rust 编写，可直接抽取其 Rust Core crate 复用 |
| **配置文件类型定义** | `@arkts/types`（`packages/types`）+ 自研 Rust Structs | `ohosvscode/arkTS` | `AppScope/app.json5`、`module.json5`、`hvigorfile.ts`、`oh-package.json5` 强类型模型 | Rust 端需配合 `serde` + `json5` 反序列化 |
| **资源映射与 `$r` 跳转** | `[占位: HarmonyOS Resource Indexer (Rust)]` | 需自研或从 `project-detector` 扩展 | 解析 `resources/`（base、zh_CN、en_US、dark 等限定符目录）并生成虚拟符号供 LSP 跳转/补全 | **`[占位 / 需补强]`** |
| **包管理集成（OHPM）** | 官方 `ohpm` CLI / 外部 `ohpm-rs` CLI + 自研 `ureq` Registry 客户端 + `json5` 清单编辑 | Huawei Command Line Tools / `dove-ohos/ohpm_dashboard`（GPL-2.0 参考） | `crates/project/src/ohpm.rs` 实现官方及私有 OHPM 仓库检索与多模块 `oh-package.json5` 读写；`crates/build` 通过外部子进程调用 `ohpm` / `ohpm-rs` 执行依赖安装；`crates/ui` 在右侧边栏提供 OHPM 包管理面板 | **已接入（仅外部 CLI 调度，不直连未授权 `ohpm-core` crate）** |

---

### 3.4 构建、编译、资源打包与签名工具链

DevEco Studio 的编译构建本质上是由底层命令行工具驱动的，**无需重新实现编译器**，但需要标准化的封装层（Build Runner）与下载管理：

| 组件 | 所需工具 / 库 | 来源 | 职责 | 集成方式 |
| :--- | :--- | :--- | :--- | :--- |
| **SDK 下载与版本管理** | `ohosvscode/sdk-downloader`（或 Rust `reqwest` + `zip`/`tar` 自研） | `ohosvscode` | 断点续传下载 OpenHarmony SDK、API 版本切换、`ets.sdkPath` 管理 | OpenHarmony SDK 可开源获取；**HarmonyOS NEXT 闭源 SDK 见第 4 节占位** |
| **构建任务编排（Hvigor）** | `hvigor` / `hvigorw` | Huawei Command Line Tools / 工程自带 | 执行 `assembleHap`、`assembleHsp`、`assembleApp`、Clean、Sync 等 | Rust 后端通过子进程调用 `./hvigorw`，解析 `--mode`、构建日志与错误定位 |
| **Hvigor Sync 模型解析** | `[占位: hvigor-sync-adapter]` | 需逆向/适配 Hvigor 模型输出 | 解析 Hvigor daemon/tooling 输出的模块依赖图、编译产物路径、NDK CMake 参数 | **`[占位 / 待确认具体协议]`** |
| **资源编译工具** | `restool` | OpenHarmony SDK (`toolchains/`) | 编译 `resources/` 为二进制资源表（Hvigor 内部自动调用，IDE 预览/索引时可能直接调用） | SDK 自带二进制 |
| **Ark 编译器工具链** | `arkcompiler`（`es2abc` / `ets2abc` 等） | OpenHarmony SDK | 将 ArkTS/TS 编译为 `.abc` 方舟字节码（Hvigor 内部调用） | SDK 自带二进制 |
| **应用签名工具** | **`harmony-contrib/hapsigner-rs`**（纯 Rust 零 JRE，`hapsigner` crate 已集成） | `harmony-contrib` | 使用 `.p12` / `.jks` / `.cer` / `.p7b` 对 `.hap` / `.hsp` / `.app` 执行 V2/V3 签名与 `fs-verity` 代码签名，并通过 `ExternalSigner` 预留远端签名 | **已集成至 `crates/build`**（零 JRE 依赖） |
| **密钥与证书生成** | `openssl`（或 Rust `rcgen` / `p12` / `x509-cert`）+ `keytool` | 开源密码学库 / JDK | 生成本地调试用的 `.p12` 密钥库与 `.csr` 请求文件 | 可用纯 Rust 密码学库替代 `keytool` |

---

### 3.5 设备连接、日志与模拟器管理

| 模块 | 所需库 / 仓库 | 来源 | 职责 | 状态 / 备注 |
| :--- | :--- | :--- | :--- | :--- |
| **HDC 设备通信（Rust 原生）** | `hdc_rs` | Rust 社区 / crates.io | 纯 Rust 实现的 HDC 异步/阻塞客户端：设备枚举、端口转发（`fport`）、文件推送、包安装、Shell 执行 | 需确认其对最新 HarmonyOS NEXT `hdc` 协议版本的兼容性 |
| **HDC 官方二进制兜底** | `hdc` CLI（`toolchains/hdc`）+ Wrapper | OpenHarmony SDK | 当遇到加密认证（如鸿蒙设备公钥配对）或新特性时作为兜底 CLI 调用 | 建议保留 `hdc` CLI 与 `hdc_rs` 双模式 |
| **实时日志查看器（HiLog）** | 基于 `hdc hilog` 流解析 + `[占位: hilog-parser-rs]` | 自研 / 基于 `hdc_rs` | 解析日志级别（D/I/W/E/F）、PID/TID、Domain、Tag，提供类似 DevEco Log 面板的高性能过滤与高亮 | **`[占位 / 需自研解析器]`** |
| **模拟器镜像与启动管理** | `harmony-contrib/ohos-qemu` + `@arkts/image-manager`（或 Rust 移植版 + QEMU） | `harmony-contrib` / `ohosvscode` | 提供 OpenHarmony QEMU 虚拟机镜像及下载、创建、启动/停止控制，配合 `hdc` 连接调试 | OpenHarmony 镜像可用；HarmonyOS NEXT 闭源模拟器见第 4 节占位 |
| **设备屏幕投屏与控制** | 参考 `hdckit`（`ohosvscode/arkTS` 集成，支持 screen snapshot）+ `[占位: ohos-screen-mirror-rs]` | `ohosvscode` / `@liriliri` / 自研 | 在 IDE 侧边栏展示设备屏幕快照或实时投屏并发送触摸/按键事件（基于 `hdc` + `screenrecord` / `uitest`） | 已有开源协议参考（`hdckit`），需在 Rust 中对接或复刻 |

---

### 3.6 调试系统（DAP / ArkTS Debugger / Native Debugger）

| 模块 | 所需库 / 仓库 | 来源 | 职责 | 状态 / 备注 |
| :--- | :--- | :--- | :--- | :--- |
| **ArkTS 调试适配器** | `ohosvscode/arkts-dap`（参考 `ohosvscode/debugger`） | `ohosvscode`（Rust 编写） | **DAP ↔ CDP 协议桥接器**：将 IDE 的标准 DAP 请求转换为 ArkJS 运行时基于 WebSocket 的类 CDP 协议（`ark:<pid>@Debugger`），支持 Worker 多线程调试与 SourceMap | **核心可用**，Rust 编写，可直接作为调试后端或嵌入 IDE |
| **ArkCompiler 调试协议参考** | `arkcompiler/toolchain` (`tooling/`, `inspector/`, `websocket/`) | OpenHarmony 官方开源仓库 | 定义了 Ark 运行时的 Debugger / CPUProfiler / HeapProfiler 协议规范 | 协议对齐参考源 |
| **IDE 侧 DAP 客户端** | `dap` / `debugserver-types`（或自研 DAP Client，参考 Zed `dap` crate） | crates.io / Zed | 断点管理、单步步入/步过、调用栈、变量监视（Watch）、表达式求值、条件断点 | Rust 侧标配 |
| **C / C++ Native 调试** | `lldb-dap` / `lldb-mi`（来自 OpenHarmony NDK LLVM） | OHOS NDK | 调试 Rust / C++ 编译出的 `.so` 动态库，支持 ArkTS ↔ Native 混合栈调试 | 需在端侧推送 `lldb-server` 并通过 `hdc fport` 转发端口 |

---

### 3.7 UI 实时预览、布局检查与性能分析（高难度 / 缺口重点区）

这部分是 DevEco Studio 与普通编辑器差距最大的地方，目前开源界普遍缺失或仅部分可用：

| 模块 | 所需库 / 现状 | 状态 | 说明与可行替代方案 |
| :--- | :--- | :--- | :--- |
| **ArkUI 实时预览器（Previewer）** | `ohosvscode/previewer-frontend` + OpenHarmony SDK `ide/tools/previewer`（`rich_previewer` / `lite_previewer`） | **`[半开源 / 需 NSH 端适配]`** | `ohosvscode/previewer-frontend` 复刻了 Previewer 前端控制与展示逻辑，底层 Simulator 后端可调用 SDK 自带的 `rich_previewer` / `lite_previewer`。<br>**落地方案**：<br>1. 短期：通过 `hvigorw` 增量编译 + `hdc` 推送模拟器/真机；<br>2. 长期：参考 `ohosvscode/previewer-frontend` 对接 SDK `rich_previewer` 协议，并在 `crates/ui` 中用 **NSH**（`image` / `canvas`）渲染预览画布与设备边框 |
| **组件树 / UI 布局检查器（ArkUI Inspector）** | 参考 `hdckit` 布局抓取 + `hdc shell hidumper` / `uitest dumpLayout` | **`[有协议参考 / 需 NSH 视图实现]`** | `ohosvscode/arkTS` 引入的 `hdckit` 已验证通过 HDC 抓取屏幕快照与 UI 布局树；Rust 侧可结合 `hdc_rs` / `uitest dumpLayout` 拉取布局树并在 NSH（`tree`）中绘制交互式节点树与属性面板 |
| **性能与内存分析器（Profiler）** | `arkts-dap`（支持 `.cpuprofile` / `.heapsnapshot`）、`hdc` + `hitrace` / `rawheap` | **`[占位 / 缺少可视化 UI]`** | 底层采样文件可获取，但 IDE 内缺乏火焰图、内存分配时间轴展示：<br>- 后续基于 NSH `canvas` / `plot` 原生绘图能力实现火焰图与时间轴（解析侧参考 `inferno` / `pprof` 等格式） |
| **崩溃与冻屏日志分析（FaultLog）** | 端侧 `/data/log/faultlog/` 拉取 + SourceMap / `llvm-addr2line` 反解 | **`[占位 / 需整合]`** | 结合 `hdc` 自动拉取 `jscrash` / `cppcrash` / `appfreeze` 日志，并用编译产物的 `sourcemap.json` 和 `.so` 符号表自动还原堆栈 |

---

## 4. 关键缺口与闭源限制清单（统一占位表）

以下能力无法直接从 `ohos-rs`、`richerfu` 或开源社区开箱即用，在架构设计阶段需明确预留接口（Trait / Plugin Boundary）与占位：

| 占位 ID | 模块名称 | 缺失 / 不确定原因 | 临时替代 / 落地建议 |
| :--- | :--- | :--- | :--- |
| **`PLACEHOLDER-01`** | **`ohos-rs` / `richerfu` 全量仓库盘点** | 当前仅确认 `oxc-ark`、`ohos-rs` 等与桌面工具链/模板相关的仓库；其余仓库需进一步扫描 | 使用 GitHub API 拉取两个主页的完整 Repo 列表并补充到第 2 节 |
| **`PLACEHOLDER-02`** | **ArkUI Previewer 桌面端渲染适配** | 底层 `rich_previewer`/`lite_previewer` 在 SDK 中可用，前端控制流可参考 `ohosvscode/previewer-frontend`，但缺少 NSH 前端实现 | 预留 `PreviewBackend` Trait，短期用模拟器/真机增量部署替代，后续在 `crates/preview` 对接 `rich_previewer` 协议并在 NSH `crates/ui` 中渲染 |
| **`PLACEHOLDER-03`** | **HarmonyOS NEXT 闭源 SDK & 闭源模拟器镜像** | 受华为商业授权协议限制，开源仓库仅覆盖 **OpenHarmony** SDK 与 QEMU 镜像 | 预留 SDK Provider 抽象，支持用户手动指向本地已安装的 DevEco Studio SDK / 模拟器路径（如 `ets.sdkPath`） |
| **`PLACEHOLDER-04`** | **ArkTS 纯 Rust 语义分析与类型推导** | `oxc-ark` 强项在解析/Lint/格式化，尚不能独立覆盖完整 ArkTS 1.0/1.1/1.2 类型系统 | 预留 `LanguageService` 接口：初期内置 Node Sidecar 运行 `@arkts/language-server` (`ohos-typescript`)，后续逐步将能力下沉至 `oxc-ark` |
| **`PLACEHOLDER-05`** | **Hvigor 工程同步（Project Sync）协议适配器** | Hvigor 内部模型导出逻辑随 DevEco 版本变动，无稳定公开规范 | 先通过解析 `build-profile.json5` + `hvigorw` 命令行标准输出构建工程模型，再按需适配 Hvigor Tooling Model |
| **`PLACEHOLDER-06`** | **AGC 云端服务与无 JRE 自动签名** | 涉及华为 AppGallery Connect 登录、OAuth、云测及自动申请 Debug/Release 证书 | 预留 `SigningProvider` 接口：本地签名可用 [`harmony-contrib/hapsigner-rs`](https://github.com/harmony-contrib/hapsigner-rs)（支持 `ExternalSigner` 远端回调）替换 `hap-sign-tool.jar`，云端流程对接 `connect-api-cli` 外部调用 |
| **`PLACEHOLDER-07`** | **ArkUI Inspector & Profiler 可视化面板** | 布局/快照抓取可参考 `hdckit`，采样文件可由 `arkts-dap` 获取，但缺少 NSH 可视化时间轴与树形检查器 UI | 在 Rust 中参考 `hdckit` + `uitest dumpLayout` + `hilog` 采集数据，结合 NSH `tree` / `canvas` / `plot` 绘制布局树、火焰图与时间轴面板 |
| **`PLACEHOLDER-08`** | **工程模板库与代码片段（Templates）** | DevEco 自带丰富的 Empty Ability / 元服务 / NDK / AtomicService 模板 | 需单独建立开源模板仓库（类似 `ohos-rs/example` + OpenHarmony 官方 Samples 裁剪） |

---

## 5. 确定的 MVP 技术栈组合方案（Rust + NSH）

从零开始把 `open-deveco` 跑通一个 **可写代码 + 可诊断/格式化 + 可构建 + 可签名 + 可推送真机/模拟器 + 可断点调试** 的最小闭环，采用以下统一装配方案：

1. **跨平台 UI 与桌面宿主（`crates/ui` + `crates/desktop`）**：
   - `crates/ui`：**NSH**（`nsh-core` + `nsh-base`，内置 `Editor`、`Tabs`、`Tree`、`Terminal`、`Theme` 等跨平台组件）
   - `crates/desktop`：`nsh-platform-gpui`（统一覆盖 Windows / Linux / macOS 桌面端；未来鸿蒙版只需新增宿主接入 `nsh-platform-harmonyos`）
2. **语言智能（LSP & Lint，`crates/lsp`）**：
   - `ohos-rs/oxc-ark`（直接作为 Rust 库或 Sidecar 提供极速 Format 与 Lint）
   - `ohosvscode/arkTS` 的 `@arkts/language-server`（Node Sidecar 提供完整 `.ets` 类型检查、补全与跳转）
   - `clangd`（来自 OHOS NDK，负责 C/C++）
3. **工程与资源分析**：
   - `ohosvscode/project-detector`（提取其 Rust 核心 crate）+ `json5` + `jsonschema`
4. **构建与签名**：
   - 调用 `ohpm` + `./hvigorw` + `hap-sign-tool.jar`（外部进程调度 + 结构化日志解析）
5. **设备与调试**：
   - `hdc_rs`（Rust 原生设备通信，必要时回退 `hdc` CLI）
   - `ohosvscode/arkts-dap`（Rust 原生 DAP ↔ Ark CDP 桥接器）+ `lldb-dap`（Native C++/Rust 调试）
   - `@arkts/image-manager` / `ohosvscode/sdk-downloader`（SDK 与 OpenHarmony QEMU 模拟器管理）
6. **后续再补的占位模块**：
   - `PLACEHOLDER-02`（ArkUI Previewer）、`PLACEHOLDER-06`（AGC 自动签名）、`PLACEHOLDER-07`（Inspector/Profiler 可视化）。
