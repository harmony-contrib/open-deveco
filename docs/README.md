# Open-DevEco 协同开发文档中心

本目录按 **阶段（Phase）** 与 **独立模块（Crate）** 一一对应拆分维护，帮助新加入的协作者快速理解架构边界、已落地能力、关键接口以及后续 Phase 7 的深化演进方向。

---

## 一、阶段里程碑文档（Phase 0 ~ Phase 6 已完成）

| 文档 | 覆盖阶段 | 核心交付 | 状态 |
| :--- | :--- | :--- | :--- |
| [phase-0-architecture.md](./phase-0-architecture.md) | **Phase 0** | GPL-3.0 协议、工作区独立 Crate 架构、依赖边界与约束 | 已完成 |
| [phase-1-ui-gpui.md](./phase-1-ui-gpui.md) | **Phase 1** | DevEco 风格工作区、NSH 控件库、GPUI 统一宿主、YAML 多语言与三端图标 | 已完成 |
| [phase-2-project-terminal.md](./phase-2-project-terminal.md) | **Phase 2** | 工程深度解析、SQLite 持久化、`$r()` 资源索引、大纲、`notify` 监听与 PTY 终端 | 已完成 |
| [phase-3-build-device-hilog.md](./phase-3-build-device-hilog.md) | **Phase 3** | `ohpm-core` / `arkdown` / 纯 Rust `hapsigner` 异步构建签名与 `hdc` / `hilog`、本地模拟器运行目标 | 已完成 |
| [phase-4-lsp-lint-format.md](./phase-4-lsp-lint-format.md) | **Phase 4** | `oxc_parser`/`oxc_formatter`、`json5` 校验、Stdio JSON-RPC Sidecar 与编辑器补全/诊断/跳转 | 已完成 |
| [phase-5-debugger.md](./phase-5-debugger.md) | **Phase 5** | 双模式 DAP / 内置 ArkJS CDP WebSocket 调试、行号槽断点、调用栈/变量与求值控制台 | 已完成 |
| [phase-6-preview-profiler-vcs.md](./phase-6-preview-profiler-vcs.md) | **Phase 6** | ArkUI 结构化预览与 SDK 探测、UI Inspector、`.cpuprofile`/FaultLog 分析、工作区全文检索、本地历史、Git、分作用域可停靠 OHPM 索引窗口、5 套工程模板与设置路径校验 | 已完成 |
| [phase-7-platform.md](./phase-7-platform.md) | **Phase 7** | 本地 Rust / Wasm 插件、Core 协议、宿主与 SDK、独立设置窗口和工具扩展 | 进行中 |

按工作流查阅 [DevEco Studio 能力矩阵](../PLAN.md#deveco-studio-能力矩阵)，或查看[分阶段开发计划](../PLAN.md)。

---

[ArkTS 原生服务构建、安装与 macOS 打包](arkts-server.md)

## 二、模块协作文档（按 Workspace Crate 划分）

> **模块隔离红线**（详见 [../AGENTS.md](../AGENTS.md)）：
> - `crates/core` 不得依赖任何业务模块；
> - 各业务模块之间禁止直接互引，一律通过 `crates/core` 的 Trait / DTO 或 `crates/desktop` 装配通信；
> - `crates/ui` 不直接执行子进程或绑定 OS 后端，只通过 `nsh-core` + `nsh-base` 与 `AppServices` 工作。

| 模块文档 | Crate 名 | 职责定位 | 当前成熟度 |
| :--- | :--- | :--- | :--- |
| [module-syntax.md](./module-syntax.md) | `open-deveco-syntax` | Tree-sitter 高亮、语法树、结构查询与插件语法隔离 | 内置与插件可用 |
| [module-plugin-sdk.md](./module-plugin-sdk.md) | `open-deveco-plugin-sdk` | Rust SDK、WIT 宿主调用、后台任务、通知、密钥、节点重构、覆盖率与 Git 示例 | v1.7 |
| [module-mcp.md](./module-mcp.md) | `open-deveco-mcp` | MCP 服务端、回环 HTTP、stdio、按工程授权与审计 | 默认关闭 |
| [module-ai.md](./module-ai.md) | `open-deveco-ai` | 模型配置、流式对话、代码建议与 MCP 工具 | 可选，需配置模型 |
| [module-plugin.md](./module-plugin.md) | `open-deveco-plugin` | 本地安装、Wasm、权限、扩展点与开发工具 | 本地可用 |
| [module-core.md](./module-core.md) | `open-deveco-core` | 领域模型 DTO、`CoreError` 与后端、插件服务契约 | 核心稳定 |
| [module-ui.md](./module-ui.md) | `open-deveco-ui` | 跨平台 NSH 视图、独立工具窗口、面板/弹窗、状态仓库、YAML 4 国语言、主题与高亮 | 核心可用 |
| [module-project.md](./module-project.md) | `open-deveco-project` | HarmonyOS/OHPM 分作用域管理、8 套工程模板、全文检索、SQLite（历史/设置/本地历史）、[Git 工作流](./module-project.md#git-工作流)及[远端、历史、储藏与补丁操作](./git-deveco-alignment.md)、工具链探测与 `notify` 监听 | 核心可用 |
| [module-json5-edit.md](./module-json5-edit.md) | `open-deveco-json5-edit` | 工程与签名配置共用的保留注释编辑器 | 可用 |
| [module-build.md](./module-build.md) | `open-deveco-build` | 构建执行、诊断与耗时分析、包体检查、产物检索及纯 Rust `hapsigner` 本地签名 | 可用（需本机 SDK/Arkdown） |
| [module-agc-adapter.md](./module-agc-adapter.md) | `open-deveco-agc-adapter` | 基于官方 AGC Connect API 的独立外部调试签名适配器 | 可用（需 AGC API 客户端） |
| [module-test.md](./module-test.md) | `open-deveco-test` | Hypium 本地测试、设备测试与调试、失败定位和行及分支覆盖率 | 已集成 |
| [module-device.md](./module-device.md) | `open-deveco-device` | `hdc` 无线连接、文件与应用管理、截屏与投屏控制、本地 QEMU 与 DevEco 模拟器、`hilog` 实时采集、`uitest dumpLayout` 布局与截屏快照抓取、bounds 解析与 Hit-Test、FaultLog 拉取与 `portable-pty` 终端 | 可用（PTY/解析完整，真机依赖 `hdc`） |
| [module-log.md](./module-log.md) | `open-deveco-log` | 三级 `.log` 文件记录、按天/体积轮转与标准 `log` 桥接 | 核心稳定 |
| [module-harmonyos.md](./module-harmonyos.md) | `open-deveco-harmonyos` | ArkUI 宿主、离线编辑和远程连接 | 实验性 |
| [module-companion.md](./module-companion.md) | `open-deveco-companion` | 配对、项目同步、远程构建、终端与设备调试 | 实验性 |
| [module-desktop.md](./module-desktop.md) | `open-deveco-desktop` | `nsh-platform-gpui` 桌面宿主入口、后端与插件全局注入与三端应用图标 | 核心可用 |
| [module-lsp.md](./module-lsp.md) | `open-deveco-lsp` | ArkTS 结构化重构、层级导航、离线 API 检索、ArkTS 与 NAPI 检查、Git 增量诊断、SARIF 报告、自动修复、OXC 格式化、JSON5 校验与 `arkts-lsp`、`clangd`、`rust-analyzer`、`LSPServer` JSON-RPC 客户端 | 核心可用 |
| [module-toolchain.md](./module-toolchain.md) | `open-deveco-toolchain` | 公共进程执行、取消、诊断定位和文件发现 | 已集成 |
| [module-interop.md](./module-interop.md) | `open-deveco-interop` | NAPI、Rust 和仓颉导出符号与声明位置 | 已集成 |
| [module-cj.md](./module-cj.md) | `open-deveco-cj` | cjpm 构建、测试、清理、互操作包同步与 cjfmt | 已集成 |
| [module-rs.md](./module-rs.md) | `open-deveco-rs` | ohpm-rs 原生构建、NAPI 产物与 rustfmt | 已集成 |
| [module-cpp.md](./module-cpp.md) | `open-deveco-cpp` | CMake 多架构构建、NAPI 绑定、CTest 与 clang-format | 已集成 |
| [module-dap.md](./module-dap.md) | `open-deveco-dap` | 标准 DAP（`arkts-dap` / `lldb-dap`）与内置 ArkJS CDP WebSocket 调试会话引擎 | 核心可用 |
| [module-preview.md](./module-preview.md) | `open-deveco-preview` | SDK 实时帧、多设备预览、局部热更新、独立字号、API Mock 与日志 | 可用 |
| [module-profiler.md](./module-profiler.md) | `open-deveco-profiler` | ArkTS 与原生 CPU 采样、内存与堆快照对比、HiTrace 帧与启动分析、网络速率及 FaultLog 摘要 | 可用 |

---

## 三、协同开发常用命令

以下命令使用 Cargo 默认编译并发或用户配置。

```bash
# 全工作区静态检查
cargo check --workspace

# 单独测试某一功能模块（无需 GUI 环境）
cargo test -p open-deveco-core
cargo test -p open-deveco-project
cargo test -p open-deveco-lsp -- --test-threads=1
cargo test -p open-deveco-cj
cargo test -p open-deveco-rs
cargo test -p open-deveco-cpp
cargo test -p open-deveco-dap -- --test-threads=1
cargo test -p open-deveco-build
cargo test -p open-deveco-device
cargo test -p open-deveco-preview
cargo test -p open-deveco-profiler
cargo test -p open-deveco-log -- --test-threads=1
cargo test -p open-deveco-ui -- --test-threads=1
cargo test -p open-deveco-desktop

# 全工作区单元测试（含 NSH 无头 UI 测试）
cargo test --workspace -- --test-threads=1

# 构建并无头校验桌面版装配
cargo build -p open-deveco-desktop
./target/debug/open-deveco --headless
```

> **CI 测试范围说明**：PR 流水线在 `.github/workflows/ci.yml` 中按变更的 `crates/*/src/<mod>.rs` 自动计算 `test_filters`（改动 `locales/` 时追加 `i18n::tests`），仅针对受影响模块运行单元测试，同时对受影响 crate 执行完整 `check` / `clippy`；合入 `main` 后仍运行全工作区测试。
