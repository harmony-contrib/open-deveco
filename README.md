# Open-DevEco

[![CI](https://github.com/harmony-contrib/open-deveco/actions/workflows/ci.yml/badge.svg)](https://github.com/harmony-contrib/open-deveco/actions/workflows/ci.yml)

一个致力于对标 **DevEco Studio** 的开源鸿蒙应用开发集成开发环境（IDE），基于 **Rust + [NSH (Native Shell)](https://nsh.dev/docs/)** 模块化架构打造，当前通过 **`nsh-platform-gpui`** 聚焦 **macOS / Windows / Linux** 桌面平台（`crates/desktop`），同时保持 `crates/ui` 平台无关，为后续接入 `nsh-platform-harmonyos` 运行到鸿蒙设备奠定跨端基础。

> **当前状态**：已完成 **Phase 0 ~ Phase 6 + 深度 LSP**（全工作区共 **21** 个产品 Crate、Rust 插件与独立语法示例）。已落地欢迎页与 8 套工程模板、Git 克隆、YAML 四语言实时切换、三级文件日志、SQLite 持久化与本地历史、工作区全文检索、`notify` 文件监听、`$r()` / `$rawfile()` 资源索引、分作用域 OHPM 依赖窗口、`arkdown` 构建与纯 Rust `hapsigner` 本地签名、`hdc` / `hilog` / `portable-pty` 终端、带截屏叠加与源码定位的 `uitest dumpLayout` Inspector、ArkUI AST 预览器与 SDK 探测器、`.cpuprofile` / FaultLog 分析器、混合多语言 LSP（`oxc` + `tree-sitter-arkts` + LSP 3.17 Sidecar）以及双模式 DAP / ArkJS CDP 断点调试。各阶段与模块说明见 [docs/README.md](./docs/README.md)，远期规划见 [PLAN.md](./PLAN.md)。

---

## 平台支持（Platforms）

| 平台 | 渲染后端 | 宿主 Crate | 状态 |
| :--- | :--- | :--- | :--- |
| **macOS** | GPUI Fast（`nsh-platform-gpui`） | `crates/desktop` | 已支持 |
| **Windows** | GPUI Fast（`nsh-platform-gpui`） | `crates/desktop` | 已支持 |
| **Linux** | GPUI Fast（`nsh-platform-gpui`） | `crates/desktop` | 已支持 |
| **HarmonyOS** | `nsh-platform-harmonyos` | `crates/harmonyos` | [实验性 ARM64 宿主](docs/module-harmonyos.md) |

---

## 核心特性

### 已落地能力（Phase 0 ~ Phase 6）

- **多语言智能编辑与深度 LSP（`crates/lsp`）**
  - **第一层（Rust 原生离线引擎）**：基于 [`oxc_parser` / `oxc_formatter`](https://github.com/ohos-rs/oxc/tree/1526b2c932d211c25d85dd172018889d0aeda776) 与 [`tree-sitter-arkts`](https://github.com/harmony-contrib/tree-sitter-arkts) 提供 `.ets` / `.ts` 解析诊断、ArkTS Code Linter、语法折叠范围、格式化、`$r()` / `$rawfile()` 资源与 ArkUI Live Templates 补全、查找引用、跨文档重命名、Code Actions / Auto-Import、签名帮助、Inlay Hints 与工作区符号索引；基于 `json5` 校验 `app.json5` / `module.json5` / `build-profile.json5` / `oh-package.json5`。
  - **原生语言服务**使用 [oxk-zed 的 `arkts-lsp`](docs/arkts-server.md) 提供 OHOS OXC 与 tsrs 语义分析。可选 `oxk` 提供格式化与 lint，C/C++ 使用 `clangd`。
  - **[独立语法高亮](docs/module-syntax.md)** 使用 Tree-sitter 高亮 ArkTS、TypeScript、C++ 等语言，并为仓颉和 CMake 提供 TextMate 词法规则。插件可自带 Wasm 语法和查询。
  - 从构建菜单或工具栏模块下拉菜单选择清单，独立构建[仓颉](docs/module-cj.md)、[Rust](docs/module-rs.md) 和 [C/C++](docs/module-cpp.md) 子工程。Rust 原生构建需要支持 `build` 的 `ohpm-rs` 0.7.0 或更新版本。
- **工程管理、VCS 与构建签名流水线（`crates/project` + `crates/build`）**
  - [端云一体化](docs/module-project.md#端云一体化)支持本地创建、运行与调试 Node.js 云函数，以及生成云数据库模型。配置[外部 AGC 适配器](docs/module-build.md#agc-云服务适配器)后，可部署资源、查看运维报告及上传发布映射。
  - 8 套内置工程模板（`EmptyAbility`、`AtomicService`、`NativeCpp`、`RustNative`、`CangjieInterop`、`WebAbility`、`ServiceWidget`、`CloudProgram`）、工程模块与 Target 解析、`$r()` 资源索引、`notify` 磁盘监听、工作区全文检索、SQLite 最近项目 / 工具链设置 / 本地历史快照（Diff 对比与恢复）、安全封装系统 Git CLI 与可停靠与独立切换的多作用域 OHPM 索引窗口。
  - 使用内置 `ohpm-core` 同步依赖，通过 [Arkdown](docs/module-build.md) 检查和构建 HAP、HSP、HAR 与 APP。本地签名使用纯 Rust 零 JRE 的 [`hapsigner`](https://github.com/harmony-contrib/hapsigner-rs)（支持 V2/V3 与 `fs-verity`）。
- **[Hypium 测试](docs/module-test.md)（`crates/test`）**
  - 在测试窗口或编辑器中运行本地与设备测试，重跑失败用例并定位断言。支持设备端调试以及本地测试的行、分支覆盖率。
- **设备管理、终端与调试（`crates/device` + `crates/dap`）**
  - 基于 `hdc` CLI 实现设备枚举、端口转发、安装启动、`hilog` 实时日志流过滤着色。
  - 内置终端通过 `portable-pty` 启动 Shell，使用 `nsh-ghostty` 渲染。按 `Alt+F12` 或点击左侧终端图标打开全宽面板，支持多会话和历史查找。
  - 支持标准 DAP（`arkts-dap` / `lldb-dap`）与内置 ArkJS CDP WebSocket 双模式断点调试，支持行号槽断点、调用栈、作用域变量与表达式求值。
- **预览、UI 检查与性能分析（`crates/preview` + `crates/profiler` + `crates/device::inspector`）**
  - [ArkUI 预览器](docs/module-preview.md) 通过本机 SDK 渲染页面、组件和卡片，支持交互、源码定位、设备形态切换及保存后增量重载。没有匹配的引擎时展示组件结构。
  - **UI Inspector**：通过 `hdc shell uitest dumpLayout` + `snapshot_display` 抓取真实布局树与设备截屏，支持画布叠加点击命中、可折叠组件树、盒模型/属性查看与 `.ets` 源码定位。
  - **Profiler & FaultLog**：支持采样生命周期管理、`.cpuprofile`（含 CDP 包装格式）热点聚合适配以及设备 `/data/log/faultlog/faultlogger` 崩溃日志拉取与摘要解析。

### 后续演进（Phase 7 对标路线）

桌面版已支持分步建项、主题配色、本地模拟器、堆快照、帧时间轴和崩溃符号反解。首轮任务见[开发路线图 #25](https://github.com/harmony-contrib/open-deveco/issues/25)。[DevEco Studio 能力矩阵](./PLAN.md#deveco-studio-能力矩阵)列出各功能入口和后续任务，包括通用编辑工具与能耗分析。

[设备采样](./docs/module-profiler.md)依赖设备提供的采集服务和权限。[AGC 远程签名](./docs/module-build.md)需要宿主接入签名服务并完成授权。[HarmonyOS 原生宿主](./docs/module-harmonyos.md)目前支持离线编辑与 ArkUI 结构预览，设备桥接、终端和远程构建仍需接入。

---

## Rust / WebAssembly 插件

内置 ArkTS、C/C++、Rust 和仓颉语言服务可在插件页分别停用，高亮独立运行。API 1.5 支持给已有语言追加补全、诊断和代码操作，也可用只读语法树实现行内命令。API 1.6 新增节点编辑和跨文件重构、测试覆盖率及 Git 提供方。安装新版 [Demo Tools](examples/plugins/demo-tools/extension.toml) 后可通过「代码 → 插件重构」预览修改。新增权限需要重新授权。详见[能力与限制](docs/phase-7-platform.md)。

可在「设置 → 工具 → MCP 服务器」向本机客户端开放工程工具。服务默认关闭，配置和授权方式见 [MCP Server](docs/module-mcp.md)。

[AI 助手](docs/module-ai.md)默认关闭。可从右侧工具栏配置本机模型或 OpenAI 兼容端点，附加选中代码、解释问题和预览建议修改。

在「文件 → 设置… → 插件」选择本地插件目录。也可从欢迎页点击「插件」，或按 `Mod+,` 打开设置。可先安装无需编译的 [Sea Glass 主题](examples/plugins/sea-glass)，也可以按[插件作者指南](docs/module-plugin-sdk.md)运行 [Demo Tools](examples/plugins/demo-tools)，体验自定义语言、工程索引、跨文件重命名、可编辑视图、测试树、主题、图标和右键操作。各项验收步骤及限制见[本地插件能力验收](docs/phase-7-platform.md#本地插件能力验收)。详见[插件宿主](docs/module-plugin.md)与[扩展协议](docs/module-core.md#4-插件协议)。

## 桌面版下载

从 [GitHub Releases](https://github.com/harmony-contrib/open-deveco/releases) 选择与系统、处理器匹配的安装包。下载同一版本的 `SHA256SUMS.txt`，核对其中的文件名和 SHA-256 摘要后再安装。

| 系统 | 安装与启动 | 计算摘要 |
| --- | --- | --- |
| macOS（Apple Silicon 或 Intel） | 选择 `arm64` 或 `x86_64` 的 DMG，将应用拖到“应用程序”。也可解压 `.app.zip` | `shasum -a 256 <文件名>` |
| Windows x64 | 运行 MSI，或解压 ZIP 后启动 `open-deveco.exe` | PowerShell `Get-FileHash <文件名> -Algorithm SHA256` |
| Linux x86_64 | 安装 DEB，或给 AppImage 添加执行权限后启动。也可解压 `.tar.gz` 并运行 `./Open-DevEco/open-deveco` | `sha256sum <文件名>` |

安装包包含原生 ArkTS 语言服务、四语言资源与许可文件。开发用的 HarmonyOS SDK、NDK 和设备工具需要另行配置。构建依赖及签名方式见[桌面发布说明](docs/module-desktop.md#桌面安装包)。

## 快速开始（Quick Start）

桌面端需要 Rust 1.100 或更高版本。使用 rustup 时，进入仓库后会按 [rust-toolchain.toml](rust-toolchain.toml) 自动选择与 CI 一致的工具链。可用 `rustc --version` 确认当前版本。

从源码构建时，macOS 需要 Xcode Command Line Tools，Windows 需要 MSVC C++ 构建工具与 Windows SDK，Linux 需要 Fontconfig、Wayland、X11、XCB、xkbcommon 和 Vulkan 开发包。可参考 [CI 环境准备步骤](.github/actions/setup-desktop/action.yml)。

内置终端使用 `nsh-ghostty`。Linux 和 Windows MSVC 默认从源码构建 `libghostty-vt`，请将 Zig 0.17.0 加入 `PATH`。macOS 默认下载并校验官方预编译库。离线构建时可用 `GHOSTTY_RELEASE_DIR` 指向已下载的发行归档目录。

> Cargo 自动选择并行编译任务数。磁盘空间紧张时可设置 `CARGO_PROFILE_DEV_DEBUG=0`。

```bash
# 1. 全工作区静态检查（含测试目标）
cargo check --workspace --tests

# 2. 运行工作区全部单元测试（含 NSH 无头 UI 测试）
cargo test --workspace -- --test-threads=1

# 3. 构建桌面端并在无头模式下自检后端与插件装配
cargo build -p open-deveco-desktop
./target/debug/open-deveco --headless

# 4. 构建并安装 ArkTS 语言服务。也可以用 --source 指定本地 oxk-zed 检出目录
scripts/build-arkts-lsp.sh --profile dev

# 5. 启动桌面端 IDE
cargo run -p open-deveco-desktop
```

---

macOS 打包使用 `scripts/package-macos.sh`，将语言服务和许可证嵌入应用包。直接运行 `cargo build` 只构建 IDE。详见[构建与验证 ArkTS 服务](docs/arkts-server.md)。

## 模块化架构

本项目遵循严格的功能隔离原则（详见 [AGENTS.md](./AGENTS.md)），各功能域按独立 Crate 拆分，通过 `core` 抽象层解耦：

```text
open-deveco/
├── .github/
│   └── pull_request_template.md  # Pull Request 模板（对齐 NSH 规范）
├── LICENSE                       # GNU GPL-3.0 许可证
├── AGENTS.md                     # 工程架构约束、验证与 PR/Commit 协作规范
├── CONTRIBUTING.md               # 贡献指南与 PR 提交流程说明
├── PLAN.md                       # 分阶段开发计划与路线图（Phase 0~7）
├── DEPENDENCIES.md               # 技术栈选型、开源库清单与缺口占位分析
├── docs/                         # 协同开发文档中心（按 Phase 与 Crate 拆分）
├── locales/                      # 四语言 UI 翻译（zh-CN / en / zh-TW / ru）
└── crates/                       # 按功能域隔离的独立模块
    ├── mcp/                      # 工程级 MCP 服务端、工具授权与审计
    ├── ai/                       # 可选的流式 AI 助手与 MCP 工具客户端
    ├── plugin-sdk/               # Rust 插件开发 SDK 与 WIT
    ├── plugin/                   # 包校验、注册表、权限与 Wasmtime 宿主
    ├── core/                     # 领域模型、CoreError、服务抽象和插件协议（core::plugin）
    ├── ui/                       # 基于 NSH (nsh-core + nsh-base) 的跨平台 IDE 视图、窗口与状态管理
    ├── syntax/                   # Tree-sitter 内置语法、Wasm 语法工作进程及查询
    ├── lsp/                      # 多语言 LSP：oxc 引擎、tree-sitter-arkts 折叠、json5 校验与 LSP 3.17 Sidecar
    ├── toolchain/                # 原生语言构建进程、输出流与取消
    ├── interop/                  # NAPI、Rust 和仓颉导出符号与源码位置
    ├── cj/                       # 仓颉（cjc / cjpm / LSPServer）工具链与 @Interop 适配
    ├── rs/                       # 鸿蒙 Rust 原生工具链（ohpm-rs / rust-analyzer）适配
    ├── cpp/                      # C/C++ Native NDK（clang++ / cmake / clangd）工具链适配
    ├── project/                  # HarmonyOS 工程模型、8 套模板、全文检索、SQLite 本地历史、Git CLI 与 OHPM 管理
    ├── json5-edit/               # 工程与签名配置共用的 JSON5 编辑器，保留注释与未修改字段
    ├── build/                    # Arkdown / ohpm-core 与纯 Rust hapsigner 签名流水线
    ├── test/                     # Hypium 测试发现、执行、结果与覆盖率
    ├── device/                   # hdc 设备管理、hilog 采集、uitest dumpLayout、FaultLog 拉取与 PTY 终端
    ├── dap/                      # 标准 DAP 与内置 ArkJS CDP WebSocket 调试引擎
    ├── log/                      # 三级文件日志（Info/Warning/Error）与轮转管理
    ├── preview/                  # ArkUI 结构化预览与 SDK 实时交互
    ├── profiler/                 # 采样生命周期、.cpuprofile 热点聚合与 FaultLog 摘要解析
    ├── harmonyos/                # ArkUI 宿主、沙箱服务与 ArkTS 工程模板
    └── desktop/                  # 桌面版宿主入口（macOS / Windows / Linux，基于 nsh-platform-gpui）
```

---

## 参与贡献与 PR 规范

欢迎提交 Issue 或 Pull Request！本项目的工作流、Commit 与 PR 格式规范**对齐 [NSH (Native Shell)](https://github.com/longbridge/nsh)**，具体细节请阅读 [CONTRIBUTING.md](./CONTRIBUTING.md) 与 [AGENTS.md](./AGENTS.md)：

1. **主题分支 + PR 协作**：所有变更（代码、文档、CI 修复）均通过主题分支提交 PR 合入 `main`（采用 Squash Merge），避免直接向 `main` 推送；**一个 PR 只解决一个问题**。
2. **标题与 Commit 规范**：统一使用 `<area>: <What the change does>`（单小写领域名 + 英文祈使句、首字母大写、无末尾句号、总长约 72 字符内；**不使用** `feat:` / `fix:` / `chore:` 等前缀，如 `lsp: Add folding ranges powered by tree-sitter-arkts`）。
3. **完整的 PR 描述**：使用 [PR 模板](./.github/pull_request_template.md)；UI 变更需附 Before/After 截图或录屏；公开 API 或结构变更需列出 `## Public API`（及 `## Breaking Changes`）。
4. **贡献前自检**：确保通过 `cargo check --workspace --tests`、`cargo test --workspace -- --test-threads=1` 与 `--headless` 自检，并在改动 UI 文案时同步更新全部 4 个 `locales/*.yaml`。

---

## 相关文档

- [docs/README.md](./docs/README.md) — **协同开发文档中心（按 Phase 与按 Crate 拆分）**
- [PLAN.md](./PLAN.md) — 分阶段开发计划与路线图（Phase 0~7）
- [DEPENDENCIES.md](./DEPENDENCIES.md) — 所需开源库、工具链依赖及闭源缺口占位清单
- [AGENTS.md](./AGENTS.md) — 模块边界规则、GPL-3.0 协议、验证规范与 PR/Commit 格式约定
- [CONTRIBUTING.md](./CONTRIBUTING.md) — 贡献指南、公开 API 规范与评审顺序
- [.github/pull_request_template.md](./.github/pull_request_template.md) — Pull Request 标准模板
- [Roadmap Issue #25](https://github.com/harmony-contrib/open-deveco/issues/25) — DevEco Studio 能力对标总览与任务跟踪

---

## 开发者

- [Ding](https://github.com/michael-eddy)
- [Richerfu](https://github.com/richerfu)

---

## 开源协议

本项目基于 **GNU General Public License v3.0 (GPL-3.0)** 协议开源，完整条款请参见 [LICENSE](./LICENSE)。

关于 AI 抓取与训练立场（欢迎 Gemini、DeepSeek 等，**明确拒绝 Anthropic / Claude**），详见 [AI_POLICY.md](./AI_POLICY.md)。
