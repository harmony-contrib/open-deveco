# Open-DevEco 协同开发文档中心

本目录按 **阶段（Phase）** 与 **独立模块（Crate）** 拆分维护，帮助新加入的协作者快速理解架构边界、已落地能力、关键接口以及后续 Phase 4~6 的扩展接入点。

---

## 一、阶段里程碑文档（Phase 0 ~ Phase 5 已完成）

| 文档 | 覆盖阶段 | 核心交付 | 状态 |
| :--- | :--- | :--- | :--- |
| [phase-0-architecture.md](./phase-0-architecture.md) | **Phase 0** | GPL-3.0 协议、工作区 11 个独立 Crate、依赖边界与约束 | 已完成 |
| [phase-1-ui-gpui.md](./phase-1-ui-gpui.md) | **Phase 1** | DevEco 4.1 经典界面、NSH 控件库、GPUI 统一宿主、YAML 多语言与三端图标 | 已完成 |
| [phase-2-project-terminal.md](./phase-2-project-terminal.md) | **Phase 2** | 工程深度解析、SQLite 持久化、`$r()` 资源索引、大纲、`notify` 监听与 PTY 终端 | 已完成 |
| [phase-3-build-device-hilog.md](./phase-3-build-device-hilog.md) | **Phase 3** | `ohpm` / `hvigorw` / `hap-sign-tool` 异步构建签名与 `hdc` / `hilog` 全链路闭环 | 已完成 |
| [phase-4-lsp-lint-format.md](./phase-4-lsp-lint-format.md) | **Phase 4** | `oxc_parser`/`oxc_codegen`、`json5` 校验、Stdio JSON-RPC Sidecar 与编辑器补全/诊断/跳转 | 已完成 |
| [phase-5-debugger.md](./phase-5-debugger.md) | **Phase 5** | 双模式 DAP / 内置 ArkJS CDP WebSocket 调试、行号槽断点、调用栈/变量与求值控制台 | 已完成 |

完整远期路线图见根目录 [../PLAN.md](../PLAN.md)。

---

## 二、模块协作文档（按 Workspace Crate 划分）

> **模块隔离红线**（详见 [../AGENTS.md](../AGENTS.md)）：
> - `crates/core` 不得依赖任何业务模块；
> - 各业务模块之间禁止直接互引，一律通过 `crates/core` 的 Trait / DTO 或 `crates/desktop` 装配通信；
> - `crates/ui` 不直接执行子进程或绑定 OS 后端，只通过 `nsh-core` + `nsh-base` 与 `AppServices` 工作。

| 模块文档 | Crate 名 | 职责定位 | 当前成熟度 |
| :--- | :--- | :--- | :--- |
| [module-core.md](./module-core.md) | `open-deveco-core` | 领域模型 DTO、`CoreError` 与全部 Service Trait | 核心稳定 |
| [module-ui.md](./module-ui.md) | `open-deveco-ui` | 跨平台 NSH 视图、状态仓库、YAML 4 国语言、主题与控件 | 核心可用 |
| [module-project.md](./module-project.md) | `open-deveco-project` | Hvigor/OHPM 解析、SQLite 存储、工具链探测、`notify` 监听 | 核心可用 |
| [module-build.md](./module-build.md) | `open-deveco-build` | 异步流式命令执行器、诊断解析、产物检索与本地签名 | 可用（需本机 SDK/Hvigor） |
| [module-device.md](./module-device.md) | `open-deveco-device` | `hdc` 设备/安装/拉起、`hilog` 实时采集、`portable-pty` 终端 | 可用（PTY 完整 / HDC 需 CLI） |
| [module-log.md](./module-log.md) | `open-deveco-log` | 三级 `.log` 文件记录、按天/体积轮转与标准 `log` 桥接 | 核心稳定 |
| [module-desktop.md](./module-desktop.md) | `open-deveco-desktop` | `nsh-platform-gpui` 桌面宿主入口、全局注入与三端应用图标 | 核心可用 |
| [module-lsp.md](./module-lsp.md) | `open-deveco-lsp` | `oxc_parser`/`oxc_codegen`、JSON5 校验与 `@arkts/language-server`/`clangd` JSON-RPC 客户端 | 核心可用 |
| [module-cj.md](./module-cj.md) | `open-deveco-cj` | 仓颉（`cjc` / `cjpm` / `LSPServer`）工具链探测、`cjpm.toml` 识别与互操作适配 | 骨架可用 |
| [module-rs.md](./module-rs.md) | `open-deveco-rs` | 鸿蒙 Rust 工具链（`ohrs` / `cargo-ohos` / `rust-analyzer`）与 `Cargo.toml` 识别 | 骨架可用 |
| [module-cpp.md](./module-cpp.md) | `open-deveco-cpp` | C/C++ Native NDK（`clang++` / `cmake` / `clangd`）与 `compile_commands.json` 识别 | 骨架可用 |
| [module-dap.md](./module-dap.md) | `open-deveco-dap` | 标准 DAP（`arkts-dap` / `lldb-dap`）与内置 ArkJS CDP WebSocket 调试会话引擎 | 核心可用 |
| [module-stubs-p4-p6.md](./module-stubs-p4-p6.md) | `preview` / `profiler` | Phase 6 独立占位 Crate 与待对接协议说明 | 骨架 / 占位 |

---

## 三、协同开发常用命令

为避免多线程并发编译导致内存溢出，**本地所有 `cargo` 命令须携带 `-j 1`**：

```bash
# 全工作区静态检查
cargo check --workspace -j 1

# 单独测试某一功能模块（无需 GUI 环境）
cargo test -p open-deveco-project -j 1
cargo test -p open-deveco-lsp -j 1 -- --test-threads=1
cargo test -p open-deveco-cj -j 1
cargo test -p open-deveco-rs -j 1
cargo test -p open-deveco-cpp -j 1
cargo test -p open-deveco-dap -j 1 -- --test-threads=1
cargo test -p open-deveco-build -j 1
cargo test -p open-deveco-device -j 1
cargo test -p open-deveco-log -j 1 -- --test-threads=1
cargo test -p open-deveco-ui -j 1

# 全工作区单元测试（含 NSH 无头 UI 测试）
cargo test --workspace -j 1 -- --test-threads=1

# 构建并无头校验桌面版装配
cargo build -p open-deveco-desktop -j 1
./target/debug/open-deveco --headless
```
