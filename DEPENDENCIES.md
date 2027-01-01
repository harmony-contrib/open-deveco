# Open-DevEco IDE 依赖与技术栈全景分析

> **目标**：搭建一个当前面向 **Windows / Linux / macOS** 桌面平台（`crates/desktop`）、功能与 **DevEco Studio** 相当的开源 IDE（`open-deveco`），覆盖鸿蒙应用工程管理、ArkTS/ArkUI（及 C++/Rust/Cangjie）编辑与 LSP、构建打包、签名、设备连接、断点调试、UI 预览与性能分析等全链路能力。UI 层采用 **NSH（Native Shell, `https://nsh.dev/docs/`）** 编写，先落地桌面版，通过 `nsh-platform-harmonyos` 复用界面并接入鸿蒙沙箱。
>
> **说明**：本文档基于对 `github.com/ohos-rs`、`github.com/richerfu`、`github.com/harmony-contrib` 及其紧密关联的鸿蒙开源工具链社区（如 `ohosvscode` / Arkcode、OpenHarmony 官方工具链）的调研整理，并随阶段落地持续同步状态。尚未确认细节、暂无开源实现或属于官方闭源的部分均标注为 `[占位 / 待核验]` 或 `[已落地基础版 / 待深化]`。

---

## 1. 总体架构分层

要对标 DevEco Studio，整套 IDE 需要由以下 **8 个核心子系统** 组成：

1. **IDE 宿主与编辑器 UI 层**（窗口、多面板工作区、独立工具窗口、代码编辑器、终端、树视图、设置）
2. **语言智能层（LSP / AST / Formatter / Linter）**（ArkTS `.ets`、TS/JS、JSON5、C/C++、Rust、Cangjie）
3. **工程、版本控制与包管理层**（HarmonyOS 工程识别、模板脚手架、`oh-package.json5`、资源索引 `$r()`、全文检索、本地历史、Git）
4. **构建、资源编译与签名流水线**（`arkdown`、`ohpm-core`、`restool`、ArkCompiler、`hapsigner`）
5. **设备通信与模拟器管理层**（`hdc` 协议/客户端、模拟器镜像管理、真机日志 `hilog`、布局抓取与崩溃日志拉取）
6. **调试与协议桥接层（DAP）**（ArkTS 断点调试、Native C++ LLDB 调试、SourceMap）
7. **UI 实时预览与可视化检查层**（ArkUI Previewer、组件树 Inspector）
8. **性能与内存分析层（Profiler）**（CPU/Heap 采样、Trace 分析、崩溃日志解析）

---

## 2. 来自 `ohos-rs` 与 `richerfu` 生态的可复用核心资源

`richerfu`（RangerOvO）是 `ohos-rs` 组织的核心创建者与维护者。面向 **Windows / Linux / macOS 桌面 IDE 本体**，该生态中最核心的宿主机工具链依赖是 **`ohos-rs/oxc-ark`**：

| 模块类别 | 仓库 / 包名 | 来源 | 能力与在 `open-deveco` 中的定位 | 状态 / 备注 |
| :--- | :--- | :--- | :--- | :--- |
| **ArkTS 解析 / Lint / 格式化** | `ohos-rs/oxc-ark` (`oxk` / `@ohos-rs/oxk`) | `ohos-rs` / `richerfu` 参与 | 基于 **OXC**（Oxidation Compiler）改造的 Rust 工具链，运行在桌面宿主机上，支持 ArkTS/ArkUI 语法解析、极速格式化（`oxk format`）及内嵌 `oxlint`（包含 `arkts` 迁移/语法规则插件、`ets-static` 模式） | **IDE 核心参考与规则来源**；当前已通过同一提交的 OHOS OXC 库完成本地解析、格式化与语义规则检查，桌面端也可通过 LSP 接入外部 `oxk`，语义类型检查由同一 OXC 提交与 tsrs 构建的 `arkts-lsp` 提供 |
| **用户侧 Rust-ArkTS 模板参考** | `napi-ohos`、`napi-derive-ohos` | `ohos-rs` | 鸿蒙应用通过 Rust 编写动态库并暴露给 ArkTS | 仅用于用户侧模板，IDE 通过外部 `ohpm-rs build` 生成产物 |
| **待补全仓库清单** | `[占位: ohos-rs 其余 ~20+ 仓库及 richerfu 个人仓库]` | `ohos-rs` / `richerfu` | 需拉取 GitHub 组织仓库列表确认是否已有适用于桌面宿主机的 `hdc`、LSP Wrapper、脚手架等独立仓库 | **`[占位 / 待核验]`** |

### 2.1 来自 `github.com/harmony-contrib` 的核心补充与备份库

[`harmony-contrib`](https://github.com/harmony-contrib) 提供了与 `Open-DevEco` 高度互补的签名、ArkTS 语法、QEMU 模拟器及 Rust Ability 底座能力，已纳入核心集成与技术备份清单：

| 仓库名 | 来源 | 在 `Open-DevEco` 中的定位 | 建议用途（主用补充 / 备份） |
| :--- | :--- | :--- | :--- |
| **`zip`** | zip-rs (MIT) | 读取 HQF 目录与 HAP/HSP/HAR/APP 包体，检查字节码和内嵌模块清单，解包已验证摘要的插件市场 ZIP | 关闭默认功能，构建和插件模块通过 deflate-flate2-zlib-rs 读取压缩内容（zlib-rs，Zlib 许可证） |
| **IDE 运维** | 工作区 `zip` 9.9（MIT）、`regex`、`tempfile`、`ureq`、`semver`、`serde_json`、`libc` 和 `windows-sys` 0.61（MIT 或 Apache-2.0） | crates.io | 日志脱敏与诊断包、临时堆转储、版本检查及进程内存读数。macOS 通过系统 `leaks` 子进程生成内存图，`tempfile` 隔离本地快照 |
| **构建分析** | `regex` 1、`tar` 0.4、`flate2` 1、`image` 0.25（MIT 或 Apache-2.0，`jpeg`/`png`/`webp`/`gif`） | crates.io | 解析任务时长与 TAR/GZIP 格式的 HAR，并在包体分析中解码 PNG/JPG/WebP/GIF 预览；`base64` 复用工作区版本序列化报告图像 | 复用工作区版本 |
| **`harmony-contrib/hapsigner-rs`** | `harmony-contrib` | **零 JRE 依赖的纯 Rust 鸿蒙包签名库与 CLI（`hap-sign`）**，支持 HAP V2/V3、CMS/PKCS#7、ECDSA/RSA-PSS、ZIP 对齐、`.abc`/`.so` `fs-verity` 代码签名、`sign-har` 及远端签名扩展接口 `ExternalSigner` | **已集成至 `crates/build`**：直接替代 `hap-sign-tool.jar`，摆脱 `JAVA_HOME` 强依赖；通过 `ExternalSigner` 桥接宿主注入的远端签名器 |
| **ohpm-core 0.7.0** | harmony-contrib | 权利人单独授权，见下方说明 | crates/project 读取仓库配置，crates/build 进程内安装、更新和卸载 |
| **`harmony-contrib/tree-sitter-arkts`** | `harmony-contrib` | ArkTS 增量语法解析器（Tree-sitter 语法定义，原生覆盖 `@Entry` / `@Component` / ArkUI DSL 结构） | **`crates/syntax` 高亮与 `crates/lsp` 离线折叠**（MIT 协议，已通过 `tree-sitter` + git 依赖接入）：提供 struct / class / function / block / comment 精确折叠范围；`oxc_parser` 仍承担 Lint/格式化/补全 |
| **[`harmony-contrib/ohos-qemu`](https://github.com/harmony-contrib/ohos-qemu)** | `harmony-contrib` | OpenHarmony 标准系统镜像与启动配置 | `crates/device` 发现本地镜像或按需下载，使用用户安装的 QEMU 启动并通过 HDC 连接 |
| **`harmony-contrib/openharmony-ability`** | `harmony-contrib` | 纯 Rust 对接 OpenHarmony Ability 生命周期与系统胶水层 | 作为独立 Ability 集成参考。当前 UIAbility 由 NSH 的 ArkTS 桥接层提供 |

---

## 3. 全栈所需库清单（按子系统拆解）

> 本项目采用 **纯 Rust + NSH（Native Shell）** 技术栈：`crates/ui` 基于平台无关的 `nsh-core` + `nsh-base` 编写 UI，当前由 `crates/desktop` 通过 **`nsh-platform-gpui`**（GPUI 统一桌面渲染后端，覆盖 Windows / Linux / macOS）运行在桌面端。鸿蒙应用由 [独立宿主](docs/module-harmonyos.md) 在 ArkUI 表面挂载共享界面。

### 3.1 IDE 宿主、NSH 界面框架与编辑器核心

| 能力 | 选定库 / 组件（Rust + NSH） | 来源 | 作用说明 |
| :--- | :--- | :--- | :--- |
| **通知时间** | 「chrono」0.4（MIT OR Apache-2.0，clock） | crates.io | 按本地时区显示通知到达时间。 |
| **跨平台 UI 运行时与引擎** | `nsh-core`、`nsh-engine`（`0.10.0`, Apache-2.0） | `longbridge/nsh` / `https://nsh.dev/docs/` | Shadow Tree、响应式信号（`Signal` / `global`）、Flexbox/Grid 布局（Taffy）、独立桌面窗口（`desktop::window`）、原生文件选择器（`OpenDialog`）与窗口原语 |
| **设备图像与录制（`crates/device`）** | `image` 0.25（MIT OR Apache-2.0，`jpeg`/`png`/`gif`） | crates.io | 为设备文件预览、Inspector 及屏幕镜像提供 PNG 图像，通过 `GifEncoder` 增量编码录制文件 |
| **IDE 基础 UI 组件与编辑器** | `nsh-base`（`0.10.0`, Apache-2.0） | `longbridge/nsh` / crates.io | 内置 IDE 核心控件：`Editor`（Rope 缓冲区、高亮、折叠、诊断、补全）、`DiffView`、`Tabs`、`Tree`、`Resizable`、`SplitView`、`Button`、`Theme` |
| **SDK 声明索引** | `regex` 1（MIT 或 Apache-2.0） | crates.io | 复用工作区依赖提取 JSDoc 标签、Kit 导出、原生头文件与符号。控制流由已有的 ArkTS 语法树判定。 |
| **Git 日志筛选** | `regex` 1（MIT 或 Apache-2.0） | crates.io | 复用锁文件中的版本，供提交搜索切换正则模式。 |
| **原生工具链执行** | `tempfile` 3 和 `libc` 0.2（MIT 或 Apache-2.0） | crates.io | 复用工作区版本，隔离格式化输入输出、取消 Unix 进程组。语言模块复用 toml 和 serde_json 解析清单和诊断。 |
| **Git 行级差异** | `imara-diff` 0.2（Apache-2.0）和 `tempfile` 3（MIT 或 Apache-2.0） | crates.io | 复用锁文件中的版本。Histogram 比较 HEAD 和编辑缓冲区，冲突结果写入同目录临时文件后再替换。 |
| **本地插件宿主** | `wasmtime` 48.0.11（Apache-2.0 WITH LLVM-exception）、`wasmtime-wasi` 48.0.7（`p2`，Apache-2.0 WITH LLVM-exception）、`wasmparser` 0.254.2（Apache-2.0 WITH LLVM-exception） | [Wasmtime](https://github.com/bytecodealliance/wasmtime) | Native 插件沿用纯 `Component Model + Cranelift` 不挂载 WASI；Zed 兼容运行时复用 `wasmtime-wasi` WASI 0.2（仅预挂载单扩展工作目录 `<data_dir>/plugins/zed-work/<ext-id>/`，禁用宿主机环境变量/套接字直连）并内嵌 Apache-2.0 授权的 Zed WIT 接口规范（见 `crates/plugin/src/zed_runtime/wit/LICENSE-APACHE`），归档解压复用工作区 `tar` / `flate2` / `zip` |
| **设备文件下载** | 复用 `cap-std`、`cap-fs-ext` 4.0.3、`libc` 0.2（MIT 或 Apache-2.0） | [cap-std](https://github.com/bytecodealliance/cap-std) | 在所选目录内逐层打开文件，禁止跟随链接和静默覆盖。 |
| **插件文件与网络权限** | `cap-std`、`cap-fs-ext` 4.0.3（MIT 或 Apache-2.0），`libc` 0.2、`ureq` 3（MIT 或 Apache-2.0） | [cap-std](https://github.com/bytecodealliance/cap-std)、[依赖版本](Cargo.toml) | 在宿主内按已授权目录逐层打开文件，Unix 使用非阻塞标志。复用 ureq 按精确域名下载，插件不能直接建立网络连接。 |
| **插件源验签** | `ring` 0.17.14（Apache-2.0 AND ISC） | [ring](https://docs.rs/ring/0.17.14/ring/signature/) | 复用工作区锁定版本，以固定的 Ed25519 公钥验证离线发布包、插件市场索引与发布包 |
| **语法解析** | `tree-sitter` 0.27.3、ArkTS 9a97c1e，以及 Bash、C、C++、CMake（`tree-sitter-cmake` 0.7.6）、CSS、Go、HTML、Java、JavaScript、JSON、Markdown（`tree-sitter-md` 0.5.4 + `markdown` 1.0.0）、Python、Rust、TOML（`tree-sitter-toml-ng` 0.7.0）、TypeScript、YAML 的 Tree-sitter 语法（MIT） | [工作区版本](Cargo.toml)与 [ArkTS 查询许可证](crates/syntax/queries/arkts/LICENSE) | `crates/syntax` 内置 20 种 Tree-sitter 模式（含 `markdown_inline` 注入与 TOML，HML 与 HTML 共用语法）和 2 种 TextMate 词法模式，`crates/ui` 使用 `markdown` 1.0.0 解析 GFM mdast 做纯原生安全预览，`crates/lsp` 复用 HTML 与 CSS 语法定位 Lite 组件的类和 ID，使用 `wasmtime-c-api-impl` 48.0.11（Apache-2.0 WITH LLVM-exception）在独立进程加载插件语法 |
| **TextMate 规则** | `onig` 6.5.3（MIT）、`onig_sys` 69.9.3 与 Oniguruma（BSD-2-Clause） | [rust-onig](https://github.com/rust-onig/rust-onig) | 仅用于插件显式声明的 JSON 规则和内联正则，支持环视与反向引用 |
| **插件 SDK 与协议测试** | `wit-bindgen` 0.57、`wat` 1（两者均可选 MIT） | [WIT](https://github.com/bytecodealliance/wit-bindgen)、[wasm-tools](https://github.com/bytecodealliance/wasm-tools) | 仅 Wasm 客体使用绑定生成，WAT 仅用于测试 |
| **清单、安装与校验** | `toml` 1.2、`semver` 1、`sha2` 0.10、`tempfile` 3（MIT OR Apache-2.0） | crates.io | 清单解析、版本校验、内容摘要、暂存与原子替换。工程模块复用 TOML 解析 Kit 示例与合作伙伴 SDK 目录，LSP 模块复用 regex 读取 SDK 声明。协议沿用 Serde 与 serde_json |
| **界面图标（仅构建期）** | `lucide-static-svg`（`1.92.0`，MIT AND ISC）、`base64`（`0.22`，MIT OR Apache-2.0） | [Lucide SVG](https://crates.io/crates/lucide-static-svg)、[base64](https://crates.io/crates/base64)、[图标许可](assets/lucide.LICENSE) | `crates/ui/build.rs` 生成独立的具名 SVG 数据 URI，NSH 按主题绘制 |
| **桌面端平台宿主（`crates/desktop`）** | `nsh-platform-gpui`（`0.10.1`，Apache-2.0），通过它引入 `gpui-fast`（`0.1.24`，Apache-2.0）；可选 `perf-trace` 构建特性启用 `gpui-fast` 的 `profiler`（引入 `hdrhistogram` 7.5.4，MIT/Apache-2.0） | `longbridge/nsh` / crates.io | 统一在 Windows / Linux / macOS 三大桌面平台通过 GPUI GPU 加速绘制 `crates/ui`，并处理多窗口、输入法与剪贴板。`perf-trace` 仅用于 120 FPS 真窗口验收采集原始呈现与输入时间戳，默认构建不启用 |
| **鸿蒙端应用宿主** | `nsh-platform-harmonyos` 0.10（Apache-2.0）与 `napi-build-ohos` 1.2（MIT） | crates.io | NSH ArkUI 渲染、原生文件选择和 N-API 链接。ArkTS 宿主依赖从锁定版本的包中提取 |
| **无头 UI 测试框架** | `nsh-testing`（`0.10.0`，Apache-2.0，`Headless`） | `longbridge/nsh` / crates.io | 在无桌面窗口环境下运行真实 NSH 引擎，测试点击、输入、多窗口、视图状态与布局 |
| **终端模拟与渲染** | `nsh-ghostty`（`0.10.0`，Apache-2.0） | [richerfu/nsh-ghostty](https://github.com/richerfu/nsh-ghostty) / crates.io | UI 采用 Canvas 渲染。通过 `ghostty-vt` 和 `ghostty-vt-sys`（0.9.0，MIT 或 Apache-2.0）链接 `libghostty-vt`（1.0.1，MIT）。关闭默认特性，沿用工程 PTY 服务。 |
| **内置终端进程桥接（PTY）** | `portable-pty`（`0.9`，由 `crates/device` 管理） | crates.io | 驱动交互式 `arkdown`、`hdc shell` 终端会话 |
| **本地历史数据库与配置解析** | `rusqlite`（`0.43` `bundled`）、`dirs`（`6.0`，MIT OR Apache-2.0，供 core 的 ide 特性解析平台目录）、`json5`（`1.3`）、`serde` | crates.io | 持久化最近项目、工具链/语言/日志/OHPM 私服设置以及文件本地历史记录快照（`local_history` 表），并解析工程 JSON5 配置 |
| **序列化与多语言配置** | `serde`、`serde_json`、`json5`、`serde-saphyr`（`1.3`） | crates.io | JSON-RPC / DAP（含 JSON5 格式的 VS Code 运行配置）/ OHPM / `.cpuprofile`（`crates/profiler` 已接入 `serde_json`）序列化，以及 `locales/*.yaml` 四国语言加载 |
| **文件监听与全文检索** | `notify` 8.2、`ignore` 0.4 和 `globset` 0.4（Unlicense 或 MIT）、`regex` 1（MIT 或 Apache-2.0） | crates.io | 文件监听、按 Git 规则遍历目录、文件掩码、Unicode 全词匹配与正则捕获组替换；`crates/ui` 复用 `globset` 编译文件编码规则中的显式通配符，`crates/ui` 与 `crates/project` 使用 `encoding_rs` 解码和编码本地历史中的 GBK/GB18030、UTF-16 与 ISO-8859-1 文档。复用 `sha2` 校验预览及 `tempfile` 暂存文件。 |
| **资源编辑与缩略图** | `open-deveco-json5-edit`、`image` 0.25（MIT 或 Apache-2.0）、`image-webp` 0.2.5（MIT 或 Apache-2.0）、`resvg` 0.49（MIT 或 Apache-2.0，`raster-images`） | 工作区 / crates.io | 复用共享 JSON5 编辑器，写入前复核语义并保留注释。图片启用 PNG、JPEG、WebP 与 GIF 解码，媒体预览按工作区边界读取并以 RGBA 交给 NSH 渲染。`image-webp` 为纯 Rust WebP 编解码器，`crates/project` 通过它执行有损 VP8 / 无损 VP8L 的 WebP 批量转换并同时输出 PNG；其版本由 `image` 0.25 的 WebP 解码特性共用。`resvg` 仅表示分层图标向导的前景/背景 SVG 栅格化（与 GPUI/NSH 间接依赖同源）。 |

---

### 3.2 语言服务层（LSP、语法分析、Lint、Formatting）

ArkTS 重构复用工作区的 OHOS OXC、`open-deveco-json5-edit` 和 `regex`。API Reference 读取用户配置的 SDK 声明文件。Markdown 和 HTML 在本地生成，选择 ArkTSDoc 格式时通过 `open-deveco-toolchain` 启动已安装的 Node.js 与 DevEco Studio 提供的 `tools/arktsdoc/index.js`。构建产物不包含该工具或 SDK 文档。

语法着色独立于语言服务器。ArkTS 语义分析使用 [oxk-zed 的原生服务](docs/arkts-server.md)，通过独立二进制隔离不同版本的 OXC。

| 语言 / 文件类型 | 所需库 / 仓库 | 来源 | 职责 | 状态 / 缺失标注 |
| :--- | :--- | :--- | :--- | :--- |
| **ArkTS 解析 / Lint / 格式化与折叠** | `oxc_parser` / `oxc_formatter` / `oxc_allocator` / `oxc_span` / `oxc_ast` / `oxc_semantic` / `oxc_ast_visit`（OHOS 1526b2c9，解析器和 span 0.159.0、formatter 0.79.0，MIT），`tree-sitter-arkts` + `tree-sitter` | [ohos-rs/oxc](https://github.com/ohos-rs/oxc/tree/1526b2c932d211c25d85dd172018889d0aeda776) / `harmony-contrib` | 第一层极速 `.ets` / `.ts` 解析、Code Formatting 与 ArkTS Lint 规则检查；`tree-sitter-arkts` 提供 ArkUI DSL 精确折叠范围（已于 `crates/lsp` 落地） | **已集成（Rust 原生 + tree-sitter 折叠）** |
| **工程检查** | `globset` 0.4.22、`walkdir` 2.5.1（MIT / Unlicense） | crates.io | 编译 `code-linter.json5` 路径模式、按目录剪枝和扫描脚本 | 复用工作区锁定版本，测试用 `tempfile` |
| **语义分析间接依赖** | `itertools` 0.15.0（MIT / Apache-2.0） | crates.io | `oxc_semantic` 的迭代器操作 | 由 Cargo.lock 锁定 |
| **格式化器辅助依赖** | `fast-glob` 1.1.2、`natord` 1.0.9、`nodejs-built-in-modules` 1.0.0（MIT） | crates.io | OHOS `oxc_formatter` 的匹配与排序逻辑 | 按 Cargo.lock 锁定 |
| **ArkTS 语义分析** | `arkts-lsp`（oxk-zed 177d6cc，MIT）、OHOS OXC 0.159.0（1526b2c9，MIT）、tsrs 7.1.0-beta.tsrs2（fd5328b1，Apache-2.0） | [oxk-zed](https://github.com/harmony-contrib/oxk-zed) | ArkTS、TS、JS、JSON5 的诊断和导航 | 由[构建脚本](scripts/build-arkts-lsp.sh)按上游 Cargo.lock 构建，附带许可证和 NOTICE |
| **ArkTS 格式化与静态检查** | `@ohos-rs/oxk`（MIT） | [oxk](https://www.npmjs.com/package/@ohos-rs/oxk) | `oxk format --lsp` 和 `oxk lint --lsp` | 可选外部程序，不在工程内安装或执行依赖 |
| **旧版 Node 服务** | `OPEN_DEVECO_ARKTS_LS` | 用户指定的绝对路径 | 仅在未发现原生服务时使用 | 未配置时跳过 |
| **权限检查与修复** | `hapsigner`、`open-deveco-json5-edit` | 复用工作区依赖 | 在内存中读取签名 Profile 的 ACL 声明，保留 JSON5 注释和严格 JSON 语法。不分发本地 SDK 数据。 |
| **国际化资源检查** | `icu_plurals`、`icu_locale`、`icu_properties` 2.4，配套 `icu_plurals_data`、`icu_locale_data`、`icu_properties_data` 及 `fixed_decimal` 0.7（Unicode-3.0），`regex` 1（MIT / Apache-2.0） | ICU4X / crates.io | CLDR 基数复数类别、文字与书写方向、格式参数解析。分发时保留 Unicode 版权与许可声明。复用工作区 `open-deveco-json5-edit` 生成编辑 | 已集成于 `crates/lsp` |
| **JSON5 配置校验** | `json5` + `jsonschema` 0.66.1（MIT） + 自研 HarmonyOS Schema | crates.io / 自研 | 校验与补全 `app.json5`、`module.json5`、`build-profile.json5`（根/模块）、`oh-package.json5`、`hvigor-config.json5`、`code-linter.json5`、`main_pages.json`、`form_config.json`、`router_map.json`、`syscap.json` 与 `resources/*/element/{string,color,float,plural}.json`，支持精确行列定位、键名/枚举/权限（862 项）/资源补全与 Hover、跨文件 `srcEntry`/页面路径/资源引用检查，可由本地 SDK `schemas/` 目录覆盖 | **已集成**（`crates/lsp/src/json5_validator/`） |
| **C / C++ (Native NDK)** | CMake、Ninja、clangd、clang-format | LLVM / OHOS NDK | 外部命令构建、格式化和查询编译数据库。复用 Tree-sitter C++ 0.23.4（MIT）解析字段和包含指令，使用 tempfile 暂存 CMake 更新 | **已集成** |
| **仓颉 (Cangjie)（可选）** | `cjc`、`cjpm`、`LSPServer`、`cjfmt` | Cangjie SDK | 通过外部命令构建、测试、格式化和提供语言服务 | **已集成** |
| **Rust 鸿蒙原生（可选）** | [ohpm-rs 0.7.0](https://github.com/harmony-contrib/ohpm-rs/releases/tag/ohpm-cli-v0.7.0)、`rustfmt`、`rust-analyzer` | harmony-contrib、Rust | 外部 CLI 构建、格式化和语言服务，禁止链接 ohpm-core 和 ohpm-native | **已集成** |
| **IDE 侧 LSP 客户端** | 自研 JSON-RPC 2.0 Stdio 客户端（`crates/lsp/src/jsonrpc.rs`） | 自研 | 驱动多语言 LSP 进程（`Content-Length` 帧）、文档同步、补全、Hover、跳转与诊断分发 | **已集成** |

---

### 3.3 工程模型、资源索引、版本控制与包管理分析

| 模块 | 所需库 / 仓库 | 来源 | 职责 | 状态 / 备注 |
| :--- | :--- | :--- | :--- | :--- |
| **工程与签名配置写回** | [open-deveco-json5-edit](docs/module-json5-edit.md) | 自研，GPL-3.0 | 复用已锁定的 json5、serde_json 与 regex，保留未改动字段、注释和换行。 |
| **工程结构探测与模板脚手架** | 自研 Rust 扫描器（`crates/project/src/scanner/`，未来可参考 `ohosvscode/project-detector` 增强） | 自研 / `ohosvscode` | 扫描工作区、解析 `build-profile.json5` / `app.json5` / `module.json5`、多模块识别与 7 套内置工程模板脚手架（`EmptyAbility` / `AtomicService` / `NativeCpp` / `RustNative` / `CangjieInterop` / `WebAbility` / `ServiceWidget`） | **已集成**（Phase 2 + Phase 6） |
| **配置文件类型定义** | 自研 Rust Structs + `serde` + `json5` | 自研 | `AppScope/app.json5`、`module.json5`、`build-profile.json5`、`oh-package.json5` 强类型解析 | **已集成** |
| **资源映射与 `$r` 跳转** | 自研 `index_resources` / `resolve_resource`（`crates/project/src/scanner/resources.rs`） | 自研 | 解析 `resources/`（`base` / 限定符目录）并支持左侧 Resource 面板索引与点击跳转 | **基础版已集成**（多限定符精细解析与 LSP 虚拟符号可持续补强） |
| **MCP 服务端** | `axum` 0.8.9（MIT），复用 Tokio、getrandom、cap-std、cap-fs-ext、globset、regex、serde_json | [axum](https://crates.io/crates/axum) | [回环 HTTP 和流式响应](docs/module-mcp.md)，仅启用 http1 和 tokio 特性 | 已集成 |
| **AI 助手与插件密钥库** | `keyring` 3.6.3（MIT 或 Apache-2.0），复用 `ureq` 3、`serde_json` 1、`tempfile` 3、`sha2` 0.10 和 `imara-diff` 0.2 | [keyring](https://crates.io/crates/keyring/3.6.3) | [流式模型与 MCP](docs/module-ai.md)、系统凭据、[插件 `storage.secrets`](docs/module-plugin.md#api-17-后台任务通知密钥与-https)、服务绑定和分块差异。鸿蒙宿主测试复用 serde_json 校验聊天和行内补全协议 | 已集成 |
| **包管理集成（OHPM）** | ohpm-core =0.7.0、Tokio、ureq | harmony-contrib/ohpm-rs、crates.io | project 负责检索、分作用域更新 JSON5 清单和解析私服配置，build 进程内调用 install、update、uninstall。检索和安装共用 IDE 代理。扩展命令由 build 独立调用 ohpm-rs CLI，先检查命令支持情况 | 已集成 |
| **工作区全文检索、本地历史与 Git** | `rusqlite`（`local_history` 表）+ 系统 `git` CLI 隔离封装（`crates/project/src/git.rs`） | 自研 / 系统 Git | 工作区检索与替换（`search_workspace`、`replace_workspace_text`）、保存与替换前自动快照、本地历史对比恢复，以及带超时/防注入校验的 Git 分支、克隆、单文件提交历史、Diff 与回滚 | **已集成**（Phase 6） |

---

### 3.4 构建、编译、资源打包与签名工具链

| 组件 | 所需工具 / 库 | 来源 | 职责 | 集成方式 |
| :--- | :--- | :--- | :--- | :--- |
| **SDK 下载与版本管理** | 自研 Rust `sdk_manager`（`ureq` 3 + `sha2` + `zip` + `tar` + `flate2`）参考 `ohosvscode/sdk-downloader` | 自研 / `ohosvscode` | 本地多 API 版本/组件扫描、华为云镜像版本目录与 `.sha256` 探测（兼容自定义 JSON 清单）、Range 断点续传、SHA-256 校验、`.zip`/`.tar.gz` 整包与嵌套组件防路径穿越安全解压、卸载与工具链回填 | **已集成**（`crates/project/src/sdk_manager.rs` + `crates/ui` SDK Manager 页签）；HarmonyOS NEXT 闭源 SDK 仅支持指向本机已有 DevEco Studio SDK 目录 |
| **构建任务编排** | @ohos-rs/arkdown | richerfu/arkdown | 通过 CLI 独立进程执行 check、build 和 clean | 已集成 |
| **原生互操作** | [open-deveco-interop](docs/module-interop.md)、regex 1、tempfile 3 | 工作区 / crates.io | 复用现有依赖解析导出符号和暂存生成结果。IDL 和 Taihe 通过外部 SDK 进程执行 | 已集成 |
| **参数分词** | shell-words 1.1.1 | crates.io，MIT 或 Apache-2.0 | UI 与 CMake 适配器将带引号的构建、安装和启动选项解析为参数数组 | 已集成 |
| **资源编译工具** | `restool` | OpenHarmony SDK (`toolchains/`) | 编译 `resources/` 为二进制资源表（Arkdown 内部自动调用） | SDK 自带二进制 |
| **Ark 编译器工具链** | `arkcompiler`（`es2abc` / `ets2abc` 等） | OpenHarmony SDK | 将 ArkTS/TS 编译为 `.abc` 方舟字节码（Arkdown 内部调用） | SDK 自带二进制 |
| **应用签名工具** | **`harmony-contrib/hapsigner-rs`**（纯 Rust 零 JRE，`hapsigner` crate 已集成） | `harmony-contrib` | 使用 `.p12` / `.jks` / `.cer` / `.p7b` 对 `.hap` / `.hsp` / `.app` 执行 V2/V3 签名与 `fs-verity` 代码签名，生成本地调试证书和签名 Profile，通过 `ExternalSigner` 调度远端签名 | **已集成至 `crates/build`**（零 JRE 依赖） |
| **证书与凭据** | `x509-cert` 0.2.5、`uuid` 1（Apache-2.0 或 MIT），复用 `ring`、`sha2`、`dirs`、`tempfile` 和 `regex` | [工作区依赖](Cargo.toml) | 读取证书有效期和指纹，生成 Profile 标识，保护本地密码和更新 JSON5 | [构建与签名](docs/module-build.md) |
| **密钥与证书生成** | `openssl`（或 Rust `rcgen` / `p12` / `x509-cert`）+ `keytool` | 开源密码学库 / JDK | 生成本地调试用的 `.p12` 密钥库与 `.csr` 请求文件 | 后续可集成纯 Rust 密码学向导 |

[Hypium 测试运行器](docs/module-test.md) 复用 `tree-sitter-arkts`、`json5`、`serde_json` 和 Unix 下的 `libc`。JUnit 报告由 `roxmltree` 0.21（MIT 或 Apache-2.0）解析。Hvigor、SDK 和 HDC 均通过外部进程调用，工程自行声明 `@ohos/hypium` 和 UI 自动化依赖。

---

### 3.5 设备连接、日志、布局抓取与模拟器管理

| 模块 | 所需库 / 仓库 | 来源 | 职责 | 状态 / 备注 |
| :--- | :--- | :--- | :--- | :--- |
| **HDC 官方二进制封装** | `hdc` CLI（`toolchains/hdc`）+ 自研 Wrapper（`crates/device/src/hdc.rs`） | OpenHarmony SDK / 自研 | 设备枚举（`list targets -v`）、端口转发（`fport`）、安装（`install -r`）、`aa start`（含 `-D` 调试模式）、`pidof` 及通用 `exec_hdc_shell` | **已集成**（兼容 HarmonyOS 设备密钥认证与 `[Fail]` 输出检测） |
| **HDC 原生协议可选扩展** | `hdc_rs` | Rust 社区 / crates.io | 纯 Rust HDC 原生协议客户端，可作为 `hdc` CLI 同级传输后端 | 待按最新 HarmonyOS NEXT 协议兼容性评估接入 |
| **实时日志查看器（HiLog）** | 自研 `HiLogStream` + `parse_hilog_line`（`crates/device/src/hilog.rs`） | 自研 | 解析 `hdc shell hilog` 日志级别（D/I/W/E/F）、PID/TID、Domain、Tag，支撑底部 HiLog 面板过滤高亮 | **已集成**（Phase 3） |
| **UI 布局抓取与 FaultLog 拉取** | 自研 `crates/device/src/inspector.rs`（`uitest dumpLayout` + 栈式 JSON 解析 + `/data/log/faultlog/faultlogger` 拉取） | 自研 | 抓取设备当前页面 ArkUI 布局树（`UiInspectorNode`）并拉取 `jscrash`/`cppcrash`/`appfreeze`/`syswarning` 摘要 | **已集成**（Phase 6） |
| **模拟器扩展控制** | `roxmltree`、`serde_json`、`qemu-img`、QMP | MIT 或 Apache-2.0（Rust 库）/ 用户安装的 QEMU | 解析 GPX、读取传感器能力、管理 qcow2 磁盘并发送模拟器指令 | 复用工作区依赖和本机外部工具，传感器清单由已安装的 DevEco 提供 |
| **模拟器镜像与启动管理** | `harmony-contrib/ohos-qemu`、`qemu-system-aarch64` / `qemu-system-x86_64`、`hdc` | OpenHarmony 社区 / QEMU / 用户的 SDK | 镜像发现、下载、虚拟设备配置、启动与进程回收 | 已集成，IDE 不打包系统镜像或模拟器程序 |
| **镜像下载与解包** | `tar` 0.4.47、`flate2` 1.1.11，复用 `ureq`、`sha2`、`base64`、`tempfile` | crates.io | 断点续传、SHA-256 校验、按白名单解包和初始化独立数据盘 | `tar` 和 `flate2` 均为 MIT OR Apache-2.0，版本由工作区统一管理 |
| **设备屏幕投屏与控制** | HDC、`image`、可选外部视频源、[FFmpeg](https://ffmpeg.org/) | SDK 外部工具 / MIT 或 Apache-2.0 / 用户安装的 FFmpeg（启用 libx264 的构建为 GPL） | 屏幕镜像、PNG 截屏、GIF 与 MP4 录制、触控 | FFmpeg 通过独立进程调用，仓库不分发二进制或链接其库 |

---

### 3.6 调试系统（DAP / ArkTS Debugger / Native Debugger）

| 模块 | 所需库 / 仓库 | 来源 | 职责 | 状态 / 备注 |
| :--- | :--- | :--- | :--- | :--- |
| **ArkTS 调试适配器（外部可选）** | `ohosvscode/arkts-dap`（参考 `ohosvscode/debugger`） | `ohosvscode`（Rust 编写） | 标准 DAP ↔ ArkJS CDP 协议桥接器，支持 Worker 多线程调试与 SourceMap | **已支持由 `crates/dap` 自动探测托管** |
| **内置 ArkJS CDP WebSocket 桥接** | 自研纯 Rust RFC 6455 WebSocket + ArkJS CDP 客户端（`crates/dap/src/cdp_bridge.rs`） | 自研（参考 `arkcompiler/toolchain`） | 无需外置 `arkts-dap` 二进制，直连 `hdc fport tcp:<port> ark:<pid>@Debugger` 完成断点、单步、栈帧、变量与求值 | **已集成**（Phase 5） |
| **云函数与 Node Inspector** | 外部 Node.js、`uuid` 1、`base64` 0.22 | [工作区依赖](Cargo.toml) | 内置 CDP 客户端通过本机临时端口和 Inspector 目标路径连接云函数 | 两个 Rust 依赖均为 MIT 或 Apache-2.0，Node.js 独立运行 |
| **IDE 侧 DAP 客户端** | 自研 DAP `Content-Length` Stdio/TCP 客户端（`crates/dap/src/dap_client.rs`） | 自研 | 断点管理、单步步入/步过/跳出、调用栈、作用域变量、表达式求值 | **已集成**（Phase 5） |
| **C / C++ Native 调试** | `lldb-dap`（来自 OpenHarmony NDK LLVM） | OHOS NDK | 调试 Rust / C++ 编译出的 `.so` 动态库 | 由 `crates/dap` 调度端侧服务、混合调用栈和离线转储，复用 `base64` 0.22（MIT OR Apache-2.0）解码内存响应 |
| **Hypium 测试扩展** | `oxc_allocator`、`oxc_ast`、`oxc_parser`、`oxc_span`（MIT），`oxc_sourcemap` 9（BSD-3-Clause），`globset` 0.4（MIT / Unlicense），`tempfile` 3（MIT OR Apache-2.0） | 复用工作区锁定版本 | 读取声明、映射 LCOV、筛选覆盖率路径、暂存测试文件与报告 | [测试模块](docs/module-test.md) |

---

### 3.7 UI 实时预览、布局检查与性能分析

| 模块 | 所需库 / 现状 | 状态 | 说明与后续深化路径 |
| :--- | :--- | :--- | :--- |
| **ArkUI 实时预览器（Previewer）** | [crates/preview](docs/module-preview.md) 对接本机 SDK 的 `Previewer` / `rich_previewer` 和 `Simulator` / `lite_previewer` | 可用 | `tokio` 管理进程和本机通信，`tokio-tungstenite` 与 `futures-util` 接收图像，`image` 解码并缩放，`getrandom` 生成会话标识，Unix 通过 `libc` 回收进程组。使用 `json5`、`serde_json` 读取配置和命令。`walkdir` 2（Unlicense 或 MIT）、`base64` 0.22 和 `regex` 1（MIT 或 Apache-2.0）复用工作区版本，用于变更检测、字节码传输和 Native 导入识别。使用 `open-deveco-json5-edit` 增补 Mock 映射。Node 和 SDK 的 TypeScript、`es2abc` 及预览器均由用户安装，缺少匹配引擎时提供 AST 结构视图。 |
| **组件树 / UI 布局检查器（ArkUI Inspector）** | `crates/device/src/inspector/`、工作区已有的 `tokio-tungstenite`（MIT）与 `zip`（MIT） | **已实现** | 用 HDC 转发和 WebSocket 连接调试进程，支持 ZIP 离线快照与静态 `uitest` 回退。底部 Inspector 关联画布、树与属性。 |
| **性能与内存分析器（Profiler）** | [分析模块](docs/module-profiler.md) 使用 `serde` 和 `serde_json` 解析 Ark/V8 CPU、堆快照及 HiPerf JSON，复用工作区 `rusqlite`（MIT）只读访问外部 `trace_streamer` 或 `trace_processor_shell` 转换的临时数据库 | 可用 | 通过 `DeviceService` / `DapService` 访问 HDC、HiPerf、HiTrace、hidumper 及 Ark CDP。NSH 布局绘制火焰图、调用树、堆支配树、差异和时间轴。设备工具由系统提供。 |
| **AppAnalyzer 与图形分析** | [性能模块](docs/module-profiler.md) 复用工作区的 JSON5（MIT）、zip（MIT）和 flate2（MIT / Apache-2.0） | 已集成 | 只读检查模块与 HAP 清单，使用设备服务采集布局、时间线及 RenderService 绘制区域。 |
| **崩溃与冻屏日志分析（FaultLog）** | `crates/device/src/inspector.rs` + `crates/profiler/src/faultlog.rs` | **已实现** | 读取完整日志，使用 `oxc_sourcemap` 9（BSD-3-Clause）解析 ArkTS 行列和符号。Native 帧通过用户安装的 LLVM 外部工具反解。 |

---

## 4. 关键缺口与闭源限制清单（统一占位表）

以下能力仍存在闭源边界或深度功能缺口，架构层面均已通过 `crates/core` Trait 与独立 Crate 预留边界：

| 占位 ID | 模块名称 | 当前状态与剩余原因 | 落地与演进策略 |
| :--- | :--- | :--- | :--- |
| **`PLACEHOLDER-01`** | **`ohos-rs` / `richerfu` 全量仓库盘点** | 仅确认核心关联仓库；其余衍生仓库待进一步核验 | 后续定期复盘 `ohos-rs` / `harmony-contrib` 新仓库并补充至第 2 节 |
| **`PLACEHOLDER-03`** | **HarmonyOS NEXT 闭源 SDK 与模拟器** | 使用用户自行安装和授权的 DevEco 工具链，仓库不分发闭源程序或镜像 | 设置页指定本地 SDK。设备管理器读取已有模拟器配置并通过外部 `Emulator` 管理本次启动的进程。新建和修改闭源实例仍在 DevEco Studio 完成 |
| **`PLACEHOLDER-04`** | **ArkTS 语言与 SDK 版本覆盖** | 现有服务已接入 OHOS OXC 与 tsrs，各 SDK 版本的声明与诊断仍需逐项验证 | 使用真实项目与多版本 SDK 增加回归用例 |
| **PLACEHOLDER-05** | 工程同步 | 根清单与模块依赖、产品和目标检查 | 内置 ohpm-core 解析依赖后执行 arkdown check | 已实现 |
| **`PLACEHOLDER-06`** | **AGC 云端服务与远端自动签名** | `SigningProvider` 提供材料管理与验签，`RemoteSigner` 通过 `hapsigner::ExternalSigner` 提供远端签名回调 | 云开发、APM 和上架通过 [AGC 外部适配器](docs/module-build.md#agc-云服务适配器) 对接，令牌由适配器保存在系统凭据库，仓库不包含私有 SDK 或账号 |
| **`PLACEHOLDER-07`** | **性能采样与符号反解** | 已支持设备采样、交互式火焰图、堆快照对比、帧与启动分析及 FaultLog 堆栈反解 | 纯 Rust 解析动态堆转储，设备能耗统计与 Inspector 数据由目标系统提供 |
| **`PLACEHOLDER-08`** | **工程模板扩展与外部模板仓库** | 已支持[本地和 HTTPS 声明式清单](docs/module-project.md#外部模板清单)。复用 serde_json 与 ureq | 可扩展内置生成器与预设参数，禁止执行远端脚本 |

---

## 5. 当前已落地全链路技术栈组合（Rust + NSH）

`open-deveco` 的主要工作流覆盖 **新建/克隆/导入工程 → 编辑高亮/LSP 诊断/格式化 → 全文检索/本地历史/Git → OHPM 依赖管理 → 构建 + 纯 Rust 零 JRE 签名 → 推送真机/模拟器 + HiLog → 断点调试 → Previewer / Inspector / Profiler / FaultLog**。

1. **跨平台 UI 与桌面宿主（`crates/ui` + `crates/desktop`）**：
   - `crates/ui`：**NSH**（`nsh-core` + `nsh-base` + `nsh-ghostty` `0.10.0`，覆盖工作区停靠面板、独立 OS 工具窗口、多标签/分屏编辑器、Diff 视图与终端）
   - `crates/desktop`：`nsh-platform-gpui`（统一覆盖 Windows / Linux / macOS）
   - `crates/harmonyos` 使用 `nsh-platform-harmonyos` 和系统分配的应用目录，复用 AI、Wasm 和 Ghostty 组件。
   - [开发节点](docs/module-companion.md)复用工作区的 `ureq`、`serde_json`、`sha2`、`base64` 和 `tempfile`。服务端额外启用 `axum`、`tokio` 和 `getrandom`。
2. **语言智能（`crates/lsp` + `crates/cj` / `rs` / `cpp`）**：
   - `oxc_parser` / `oxc_formatter` (`OHOS 1526b2c9`) + `json5` 提供第一层离线解析、Lint、格式化与导入补全
   - JSON-RPC 2.0 Stdio Sidecar 按需托管 `arkts-lsp`、`oxk` 与 NDK `clangd`
3. **工程、包管理与版本控制（`crates/project`）**：
   - `rusqlite`（`bundled`）+ `json5` + `notify` + `ureq` + 隔离封装的 `git` CLI
4. **构建与签名（`crates/build`）**：
   - 进程内调用 ohpm-core，独立启动 Arkdown 构建并由 hapsigner 补签。
5. **设备、调试与可视化分析（`crates/device` + `crates/dap` + `crates/preview` + `crates/profiler`）**：
   - `hdc` CLI Wrapper + `HiLogStream` + `uitest dumpLayout` Inspector + FaultLog 拉取 + `portable-pty` 终端
   - 双模式 DAP（`arkts-dap` / `lldb-dap`）+ 内置纯 Rust WebSocket ArkJS CDP 调试引擎
   - `ArkPreviewService`（ArkUI 结构化预览、SDK 帧流、输入和增量重载）与 `ArkProfilerService`（设备采样、CPU 与堆分析、帧及启动时间轴、FaultLog 分析）
6. **Phase 7 重点深化方向**：
   - GPU 硬件计数器（`PLACEHOLDER-07`）、Hypium 测试框架、AGC 云签名（`PLACEHOLDER-06`）。

### ohpm-core 0.7.0 单独授权记录

2026-12-18，权利人代表在本次开发会话中明确授权并同意记录原文。

> 我代表权利人，授权 Open-DevEco 按 GPL-3.0 使用、修改和再分发 ohpm-core 0.7.0，可将此授权记录在仓库

本授权仅覆盖 Open-DevEco 使用的 [ohpm-core 0.7.0](https://crates.io/crates/ohpm-core/0.7.0)。上游随包 LICENSE 仍保留权利声明。工作区精确锁定该版本，升级前须重新确认许可。运行时使用 Tokio（MIT），由构建服务在后台任务内创建。

设备检查器复用 `rusqlite`（MIT，启用 bundled、hooks 与 limits）限制 SQL 的操作和资源用量，设备写入通过调试沙箱内的外部 `sqlite3` 完成，使用 `roxmltree`（MIT 或 Apache-2.0）解析 Preferences 并定位待改动的 XML 区间。
