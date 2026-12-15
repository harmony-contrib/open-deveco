# Open-DevEco IDE 依赖与技术栈全景分析

> **目标**：搭建一个功能与 **DevEco Studio** 相当的开源 IDE（`open-deveco`），覆盖工程管理、ArkTS/ArkUI（及 C++/Cangjie）编辑与 LSP、构建打包、签名、设备连接、断点调试、UI 预览与性能分析等全链路能力。
>
> **说明**：本文档基于对 `github.com/ohos-rs`、`github.com/richerfu` 及其紧密关联的鸿蒙开源工具链社区（如 `ohosvscode` / Arkcode、OpenHarmony 官方工具链）的调研整理。受限于网络检索粒度（例如 `ohos-rs` 下约 30 个仓库未能逐一全量拉取源码核验），**尚未确认细节、暂无开源实现或属于官方闭源的部分均已标注 `[占位 / 待核验]`**。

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

`richerfu`（RangerOvO）是 `ohos-rs` 组织的核心创建者与维护者，其生态主要围绕 **Rust + OpenHarmony/HarmonyOS** 展开，在**高性能语言工具链**和**跨平台桌面 GUI** 方面提供了关键基础库：

| 模块类别 | 仓库 / 包名 | 来源 | 能力与在 `open-deveco` 中的定位 | 状态 / 备注 |
| :--- | :--- | :--- | :--- | :--- |
| **ArkTS 解析 / Lint / 格式化** | `ohos-rs/oxc-ark` (`oxk` / `@ohos-rs/oxk`) | `ohos-rs` / `richerfu` 参与 | 基于 **OXC**（Oxidation Compiler）改造的 Rust 工具链，支持 ArkTS/ArkUI 语法解析、极速格式化（`oxk format`）及内嵌 `oxlint`（包含 `arkts` 迁移/语法规则插件、`ets-static` 模式） | 已确认存在；完整语义类型检查与全量 LSP 能力待核验 |
| **Native 桥接与 SDK 框架** | `ohos-rs/ohos-rs`（`ohrs` CLI、`napi-ohos`、`napi-derive-ohos`、`napi-build-ohos`） | `ohos-rs` / `richerfu` | Fork 自 `napi-rs`，用于将 Rust 工具/库编译为 `.so` 并通过 Node-API 暴露给 ArkTS，或用于编写 IDE 与鸿蒙端侧交互的 Native Agent | 已确认存在；若 IDE 插件或端侧探针用 Rust 编写可直接复用 |
| **桌面 GUI 框架适配** | `ohos-rs/gpui-ohos` / `ohos-rs/winit-ohos` | `ohos-rs` | Zed 的 **GPUI** 框架及 `winit` 的 OpenHarmony 平台后端（窗口、GPU 渲染、IME、手势） | 若 IDE 本身需支持运行在 HarmonyOS PC 上，或参考 GPUI 桌面渲染方案时可用 |
| **轻量 CPU 桌面 UI** | `DEEIX-AI/cpui` | `richerfu` 参与贡献 | 纯 CPU 渲染的 Rust 原生桌面 UI 框架 | 备选轻量 GUI 方案，但构建完整 IDE 更推荐成熟框架（见第 3 节） |
| **跨平台桌面壳参考** | `richerfu/tauri-demo` | `richerfu` | Tauri v2 适配 HarmonyOS/OpenHarmony 的演示与移植层 | 若采用 Web 前端 + Rust 后端（Tauri）架构可作参考 |
| **Native 底层绑定** | `ohos-rs/ohos-native-bindings`、`ohos-rs/ohos-openssl`、`ohos-rs/packages` | `ohos-rs` | OpenHarmony NDK/OpenSSL 等 Rust 绑定集合 | 主要用于端侧 Agent / 端侧调试工具编译 |
| **待补全仓库清单** | `[占位: ohos-rs 其余 ~20+ 仓库及 richerfu 个人仓库]` | `ohos-rs` / `richerfu` | 需拉取 GitHub 组织仓库列表确认是否已有独立维护的 `hdc`、LSP Wrapper、脚手架等子仓库 | **`[占位 / 待核验]`** |

---

## 3. 全栈所需库清单（按子系统拆解）

> 由于当前工程路径为 `rust/open-deveco`，下面以 **Rust 为核心底座**（结合必要的前端/TS/官方 CLI 工具）给出完整依赖清单；若编辑器 UI 选择 **VS Code / OpenVSCode (Electron/Web)** 或 **Tauri**，对应 UI 层可按需替换。

### 3.1 IDE 宿主、UI 框架与编辑器核心（Rust 底座选型）

| 能力 | 推荐库 / 组件（Rust 生态） | 备选方案（Web / 混合路线） | 作用说明 |
| :--- | :--- | :--- | :--- |
| **桌面 UI 框架** | `gpui`（Zed 开源框架）或 `tauri` (v2) | Electron / OpenVSCode Server / Eclipse Theia | `gpui` 适合纯 Rust 高性能 IDE；`tauri` + Web UI（如 Monaco Editor）开发效率更高、生态插件兼容性更强 |
| **代码编辑器组件** | 自研基于 `gpui` + `ropey` + `cosmic-text`（参考 Zed `editor` crate） | **Monaco Editor** / **CodeMirror 6**（在 Tauri/WebView 中） | 文本缓冲区（Rope）、语法高亮、多光标、折叠、虚拟滚动、诊断波浪线、Inlay Hints |
| **通用语法高亮** | `tree-sitter` + `[占位: tree-sitter-arkts / tree-sitter-ets]` | TextMate Grammar（`.tmLanguage.json` from `ohosvscode/arkTS`） | ArkTS 暂无广泛标准的官方 `tree-sitter` grammar，需基于 `tree-sitter-typescript` 扩展或复用 `oxc-ark` CST/AST |
| **内置终端（Terminal）** | `portable-pty` + `alacritty_terminal` | `xterm.js` + `portable-pty` | 运行 `hvigorw`、`ohpm`、`hdc shell`、Git 等交互式命令行 |
| **异步运行时与 IPC** | `tokio`、`serde`、`serde_json`、`json5` | Node.js / Bun | 全系统的进程管理、JSON-RPC 通信、JSON5 配置读写 |
| **文件监听与快速检索** | `notify`、`ignore`、`grep-searcher`（ripgrep 内核） | `@parcel/watcher` + `ripgrep` | 工作区文件变更监听、全局文本搜索、`.gitignore` 过滤 |

---

### 3.2 语言服务层（LSP、语法分析、Lint、Formatting）

这是对标 DevEco Studio 编码体验最核心的一环。目前社区中纯 Rust 的 ArkTS 全量语义类型推导尚未完全替代 TS 编译器，因此建议采用 **混合 LSP 架构**：

| 语言 / 文件类型 | 所需库 / 仓库 | 来源 | 职责 | 状态 / 缺失标注 |
| :--- | :--- | :--- | :--- | :--- |
| **ArkTS 解析 / Lint / 格式化** | `ohos-rs/oxc-ark` (`oxk` / `oxc_*` crates) | `ohos-rs` | 极速 `.ets` / `.ts` 解析、Code Formatting、内置 `oxlint` ArkTS 规则检查 | 可直接集成（Rust 原生） |
| **ArkTS 完整 LSP 与语义检查** | `@arkts/language-server`、`packages/language-service`、`packages/language-plugin`、`packages/vfs` | `ohosvscode/arkTS` | 基于 **Volar** 架构的 LSP，处理补全、跳转定义（F12）、重命名、Hover、ArkUI DSL 虚拟代码映射 | Node.js 运行时依赖（需内置 Node/Bun Sidecar 拉起） |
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
| **包管理集成（OHPM）** | `ohpm` CLI 封装 + `[占位: ohpm-registry-client]` | Huawei Command Line Tools | 执行 `ohpm install/update/publish`，并在 IDE 内提供图形化依赖搜索与版本升级 | CLI 可直接调用，图形化搜索需对接 OHPM Registry API |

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
| **应用签名工具** | `hap-sign-tool.jar`（依赖 JRE）或 `[占位: hap-sign-rs]` | OpenHarmony SDK (`toolchains/lib/`) | 使用 `.p12`、`.cer`、`.p7b` 对 `.hap` / `.hsp` / `.app` 进行本地签名 | 官方为 Java 工具；若不想强制依赖 JRE，可列为 Rust 重写占位 |
| **密钥与证书生成** | `openssl`（或 Rust `rcgen` / `p12` / `x509-cert`）+ `keytool` | 开源密码学库 / JDK | 生成本地调试用的 `.p12` 密钥库与 `.csr` 请求文件 | 可用纯 Rust 密码学库替代 `keytool` |

---

### 3.5 设备连接、日志与模拟器管理

| 模块 | 所需库 / 仓库 | 来源 | 职责 | 状态 / 备注 |
| :--- | :--- | :--- | :--- | :--- |
| **HDC 设备通信（Rust 原生）** | `hdc_rs` | Rust 社区 / crates.io | 纯 Rust 实现的 HDC 异步/阻塞客户端：设备枚举、端口转发（`fport`）、文件推送、包安装、Shell 执行 | 需确认其对最新 HarmonyOS NEXT `hdc` 协议版本的兼容性 |
| **HDC 官方二进制兜底** | `hdc` CLI（`toolchains/hdc`）+ Wrapper | OpenHarmony SDK | 当遇到加密认证（如鸿蒙设备公钥配对）或新特性时作为兜底 CLI 调用 | 建议保留 `hdc` CLI 与 `hdc_rs` 双模式 |
| **实时日志查看器（HiLog）** | 基于 `hdc hilog` 流解析 + `[占位: hilog-parser-rs]` | 自研 / 基于 `hdc_rs` | 解析日志级别（D/I/W/E/F）、PID/TID、Domain、Tag，提供类似 DevEco Log 面板的高性能过滤与高亮 | **`[占位 / 需自研解析器]`** |
| **模拟器镜像与启动管理** | `@arkts/image-manager`（或 Rust 移植版 + QEMU） | `ohosvscode` | 下载、创建、删除、配置、启动/停止 OpenHarmony QEMU 模拟器镜像 | OpenHarmony 镜像可行；HarmonyOS NEXT 闭源模拟器见第 4 节占位 |
| **设备屏幕投屏与控制** | `[占位: ohos-screen-mirror / scrcpy-like for OHOS]` | 社区或自研 | 在 IDE 侧边栏实时投屏真机画面并发送触摸/按键事件（如基于 `hdc` + 端侧 `screenrecord` / `uitest`） | **`[占位 / 可选增强]`** |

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
| **ArkUI 实时预览器（Previewer）** | **官方闭源组件**（耦合于 DevEco Studio 内部预览运行时） | **`[占位 / 暂无开源替代]`** | 社区目前没有独立的开源 ArkUI Previewer。<br>**占位方案**：<br>1. 短期：通过 `hvigorw` 增量编译 + `hdc` 快速推送/热重载（Hot Reload）到模拟器/真机；<br>2. 长期：基于 OpenHarmony 开源的 `arkui_ace_engine` 编译桌面端（Linux/macOS/Windows）`previewer` 渲染宿主并对接 IDE 双向通信 |
| **组件树 / UI 布局检查器（ArkUI Inspector）** | 依赖 `hdc shell hidumper -s WindowManagerService` / `uitest` | **`[占位 / 需自研协议解析与渲染]`** | DevEco 的布局树抓取基于私有或半公开协议；可先用 `uitest dumpLayout` 获取控件树 XML/JSON，在 IDE 中绘制交互式布局树与属性面板 |
| **性能与内存分析器（Profiler）** | `arkts-dap`（支持 `.cpuprofile` / `.heapsnapshot`）、`hdc` + `hitrace` / `rawheap` | **`[占位 / 缺少可视化 UI]`** | 底层采样文件可获取，但 IDE 内缺乏火焰图、内存分配时间轴展示：<br>- 可内嵌 **Perfetto UI**（WebView）或自研火焰图渲染（参考 `inferno` / `speedscope`） |
| **崩溃与冻屏日志分析（FaultLog）** | 端侧 `/data/log/faultlog/` 拉取 + SourceMap / `llvm-addr2line` 反解 | **`[占位 / 需整合]`** | 结合 `hdc` 自动拉取 `jscrash` / `cppcrash` / `appfreeze` 日志，并用编译产物的 `sourcemap.json` 和 `.so` 符号表自动还原堆栈 |

---

## 4. 关键缺口与闭源限制清单（统一占位表）

以下能力无法直接从 `ohos-rs`、`richerfu` 或开源社区开箱即用，在架构设计阶段需明确预留接口（Trait / Plugin Boundary）与占位：

| 占位 ID | 模块名称 | 缺失 / 不确定原因 | 临时替代 / 落地建议 |
| :--- | :--- | :--- | :--- |
| **`PLACEHOLDER-01`** | **`ohos-rs` / `richerfu` 全量仓库盘点** | 当前仅确认 `oxc-ark`、`ohos-rs`、`gpui-ohos`、`winit-ohos`、`cpui`、`tauri-demo` 等；其余仓库需进一步扫描 | 使用 GitHub API 拉取两个主页的完整 Repo 列表并补充到第 2 节 |
| **`PLACEHOLDER-02`** | **ArkUI Previewer 桌面端渲染引擎** | DevEco 内置 Previewer 闭源，无独立开源包 | 预留 `PreviewBackend` Trait，初期使用“模拟器/真机增量部署 + 投屏”替代，远期评估裁剪编译 OpenHarmony `ace_engine` PC 预览宿主 |
| **`PLACEHOLDER-03`** | **HarmonyOS NEXT 闭源 SDK & 闭源模拟器镜像** | 受华为商业授权协议限制，开源仓库仅覆盖 **OpenHarmony** SDK 与 QEMU 镜像 | 预留 SDK Provider 抽象，支持用户手动指向本地已安装的 DevEco Studio SDK / 模拟器路径（如 `ets.sdkPath`） |
| **`PLACEHOLDER-04`** | **ArkTS 纯 Rust 语义分析与类型推导** | `oxc-ark` 强项在解析/Lint/格式化，尚不能独立覆盖完整 ArkTS 1.0/1.1/1.2 类型系统 | 预留 `LanguageService` 接口：初期内置 Node Sidecar 运行 `@arkts/language-server` (`ohos-typescript`)，后续逐步将能力下沉至 `oxc-ark` |
| **`PLACEHOLDER-05`** | **Hvigor 工程同步（Project Sync）协议适配器** | Hvigor 内部模型导出逻辑随 DevEco 版本变动，无稳定公开规范 | 先通过解析 `build-profile.json5` + `hvigorw` 命令行标准输出构建工程模型，再按需适配 Hvigor Tooling Model |
| **`PLACEHOLDER-06`** | **AGC 云端服务与自动签名** | 涉及华为 AppGallery Connect 登录、OAuth、云测及自动申请 Debug/Release 证书 | 预留 `SigningProvider` 接口：初期支持本地 `hap-sign-tool.jar` 手动证书配置与 `connect-api-cli` 外部调用 |
| **`PLACEHOLDER-07`** | **ArkUI Inspector & Profiler 可视化面板** | 缺乏开源的组件树实时联动协议及多维度性能时间轴 UI | 先通过 `uitest dumpLayout` + `hilog` + Perfetto/Speedscope 嵌入实现基础版 |
| **`PLACEHOLDER-08`** | **工程模板库与代码片段（Templates）** | DevEco 自带丰富的 Empty Ability / 元服务 / NDK / AtomicService 模板 | 需单独建立开源模板仓库（类似 `ohos-rs/example` + OpenHarmony 官方 Samples 裁剪） |

---

## 5. 推荐的 MVP 技术栈组合方案（Rust 主导）

如果你想从零开始快速把 `open-deveco` 跑通一个 **可写代码 + 可诊断/格式化 + 可构建 + 可签名 + 可推送真机/模拟器 + 可断点调试** 的最小闭环，推荐按以下组合装配：

1. **IDE 壳与编辑器 UI**：
   - 方案 A（重开发效率，最快成型）：**Tauri v2** + **Monaco Editor** + **xterm.js**（前端负责编辑、调试面板、日志表格；Rust 后端负责 LSP 代理、文件索引、HDC、进程管理）
   - 方案 B（纯 Rust 极致性能）：**GPUI**（Zed 架构，参考 `ohos-rs/gpui-ohos` 团队对 GPUI 的积累）+ `ropey` + `cosmic-text` + `alacritty_terminal`
2. **语言智能（LSP & Lint）**：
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
