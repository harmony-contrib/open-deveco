# 模块文档：`open-deveco-build`（`crates/build`）

- **路径**：[../crates/build/](../crates/build/)
- **定位**：实现 `BuildService` Trait，负责 `ohpm`、`hvigorw` 同步与打包、构建诊断解析、产物定位与 `hap-sign-tool.jar` 本地签名。
- **关键依赖**：`open-deveco-core`、`json5`、`serde_json`、`log`。

---

## 1. 文件结构

| 文件 | 职责 |
| :--- | :--- |
| [../crates/build/src/lib.rs](../crates/build/src/lib.rs) | `BuildRunner` 实现 `run_sync`、`run_build`、`drain_output`、`cancel_active` |
| [../crates/build/src/runner.rs](../crates/build/src/runner.rs) | 跨平台流式命令调度器 `run_streaming_command`、超时与取消信号控制、环境变量与工具链 `PATH` 注入 |
| [../crates/build/src/parser.rs](../crates/build/src/parser.rs) | `parse_diagnostics` 解析 Hvigor/ArkTS/TS 报错为 `Diagnostic`，`discover_artifact` 检索 `.hap`/`.hsp`/`.app` |
| [../crates/build/src/signing.rs](../crates/build/src/signing.rs) | `parse_signing_configs` 解析 `build-profile.json5`，`locate_hap_sign_tool` + `sign_artifact` 调用 `hap-sign-tool.jar` |

---

## 2. 工具链解析优先级

1. **`hvigorw`**：优先使用工程根目录下的 `./hvigorw`（Windows 为 `hvigorw.bat` / `hvigorw.cmd`），其次读取 `ToolchainSettings::hvigorw_path`，最后回退到系统 `PATH`。
2. **`ohpm`**：优先使用 `ToolchainSettings::ohpm_path`（可指向官方 `ohpm` 或纯 Rust 替代实现 [`harmony-contrib/ohpm-rs`](https://github.com/harmony-contrib/ohpm-rs)），其次 SDK `toolchains` 与系统 `PATH`；若工程无 `oh-package.json5` 或未找到可执行文件会记录告警并跳过安装步骤。
3. **环境变量注入**：自动根据 `ToolchainSettings` 设置 `DEVECO_SDK_HOME`、`OHOS_SDK_HOME`、`JAVA_HOME` 并前置 `node` / `ohpm` / `java/bin` / `toolchains` 到子进程 `PATH`。

---

## 3. 占位与后续扩展

- **`PLACEHOLDER-06`（签名）**：目前通过外部 `java -jar hap-sign-tool.jar sign-app -mode localSign` 签名；后续可在 `signing.rs` 直接集成纯 Rust 零 JRE 方案 [`harmony-contrib/hapsigner-rs`](https://github.com/harmony-contrib/hapsigner-rs)（支持 HAP V2/V3、`fs-verity` 代码签名与 `ExternalSigner` 远端/AGC 云签名扩展）。
- **`ohpm-rs` 纯 Rust 替换**：后续可直接内嵌 [`harmony-contrib/ohpm-rs`](https://github.com/harmony-contrib/ohpm-rs) 的 `ohpm-core` crate 或调用 `ohpm-rs` CLI 替代 Node.js 版官方 `ohpm`（支持硬链接缓存与免交互环境变量认证发布）。
- **测试命令**：`cargo test -p open-deveco-build -j 1`
