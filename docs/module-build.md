# 模块文档：`open-deveco-build`（`crates/build`）

- **路径**：[../crates/build/](../crates/build/)
- **定位**：实现 `BuildService` Trait，负责 `ohpm` / `ohpm-rs`、`hvigorw` 同步与打包、构建诊断解析、产物定位与基于 `hapsigner` 的纯 Rust 本地签名（零 JRE 依赖）。
- **关键依赖**：`open-deveco-core`、`hapsigner`（`harmony-contrib/hapsigner-rs`, MIT）、`json5`、`serde_json`、`log`。

---

## 1. 文件结构

| 文件 | 职责 |
| :--- | :--- |
| [../crates/build/src/lib.rs](../crates/build/src/lib.rs) | 模块声明与 `BuildRunner` 重导出，并包含 `parser` / `signing` 集成测试 |
| [../crates/build/src/build_runner.rs](../crates/build/src/build_runner.rs) | `BuildRunner` 结构体定义与固有方法（`new`、`resolve_hvigorw`、`resolve_ohpm`） |
| [../crates/build/src/service.rs](../crates/build/src/service.rs) | `impl BuildService for BuildRunner`，实现 `run_sync`、`run_build`、`run_ohpm_install`、`drain_output`、`cancel_active` |
| [../crates/build/src/runner.rs](../crates/build/src/runner.rs) | 跨平台流式命令调度器 `run_streaming_command`、超时与取消信号控制、环境变量与工具链 `PATH` 注入 |
| [../crates/build/src/parser.rs](../crates/build/src/parser.rs) | `parse_diagnostics` 解析 Hvigor/ArkTS/TS 报错为 `Diagnostic`，`discover_artifact` 检索 `.hap`/`.hsp`/`.app` |
| [../crates/build/src/signing.rs](../crates/build/src/signing.rs) | `parse_signing_configs` 解析 `build-profile.json5`，`sign_artifact` 使用纯 Rust `hapsigner`（`FileSigningMaterial` + `HapSigner`）执行 V2/V3 与 `fs-verity` 本地签名 |

---

## 2. 工具链解析优先级

1. **`hvigorw`**：优先使用工程根目录下的 `./hvigorw`（Windows 为 `hvigorw.bat` / `hvigorw.cmd`），其次读取 `ToolchainSettings::hvigorw_path`，最后回退到系统 `PATH`。
2. **`ohpm` / `ohpm-rs`**：优先使用 `ToolchainSettings::ohpm_path`，其次探测 SDK `toolchains`、`$CARGO_HOME/bin` 与系统 `PATH`（依次匹配 `ohpm` 与 `ohpm-rs`）；若工程无 `oh-package.json5` 或未找到可执行文件会记录告警并跳过安装步骤。
3. **环境变量注入**：自动根据 `ToolchainSettings` 设置 `DEVECO_SDK_HOME`、`OHOS_SDK_HOME`、`JAVA_HOME` 并前置 `node` / `ohpm` / `java/bin` / `toolchains` / `$CARGO_HOME/bin` 到子进程 `PATH`。

---

## 3. 占位与后续扩展

- **`PLACEHOLDER-06`（签名）**：本地签名已替换为纯 Rust 零 JRE 方案 [`harmony-contrib/hapsigner-rs`](https://github.com/harmony-contrib/hapsigner-rs)（支持 HAP V2/V3、`fs-verity` 代码签名，彻底移除 `hap-sign-tool.jar` / `JAVA_HOME` 强制依赖）；后续可在 `signing.rs` 基于 `hapsigner::ExternalSigner` 扩展远端/AGC 云签名。
- **`ohpm-rs` 许可边界说明**：已核查 [`harmony-contrib/ohpm-rs`](https://github.com/harmony-contrib/ohpm-rs) 中 `crates/ohpm-core/LICENSE` 为 `All rights reserved`（未开放二次集成/分发授权），因此严格遵守 GPL-3.0 隔离准则，**禁止**将其作为 Rust crate 依赖编译进本项目；仅支持由用户自行安装并在 `ohpm_path` / `$CARGO_HOME/bin` / `PATH` 中提供 `ohpm-rs` 可执行文件后由外部子进程调度执行。
- **测试命令**：`cargo test -p open-deveco-build -j 1`
