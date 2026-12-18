# 模块文档：`open-deveco-build`（`crates/build`）

- **路径**：[../crates/build/](../crates/build/)
- **定位**：实现 `BuildService` 和 `SigningProvider`，负责 `ohpm` / `ohpm-rs`、`hvigorw` 同步与打包、构建诊断解析、产物定位与基于 `hapsigner` 的纯 Rust 本地签名（零 JRE 依赖）。
- **关键依赖**：`open-deveco-core`、`hapsigner`（`harmony-contrib/hapsigner-rs`, MIT）、`json5`、`serde_json`、`x509-cert`、`sha2`、`ring`、`uuid`、`tempfile`、`dirs`、`regex`、`log`。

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

## 3. 产品与签名材料

`BuildRequest.product_name` 指定 `app.products` 中的产品。请求签名时，构建器精确查找该产品的 `signingConfig`，再按名称查找 `app.signingConfigs`。多个产品可共用配置，也可以分别指定调试和发布材料。配置缺失、重名、材料无效或签名失败均会中止签名构建。普通构建遵循所选产品的「构建时签名」，运行与调试始终请求签名。

构建器通过 Hvigor 的 `-c properties.enableSignTask=false` 获取未签名包。签名和验签在 Rust 进程中完成。写入正式文件前，`ApplicationVerifier` 检查签名块与内容摘要，构建器检查证书与 Profile 的有效期及签名者指纹。验签结果表示内容完整和证书匹配，设备信任策略与商店审核仍由对应平台决定。

[配置读写](../crates/build/src/signing/config.rs) 使用 [JSON5 局部编辑](../crates/build/src/signing/edit.rs) 保留注释、未改动的字段与模块结构。保存会检查读取时的版本，再解析修改结果并通过同目录临时文件替换。工程在其他编辑器中发生修改时需重新打开签名配置。

[本地凭据](../crates/build/src/signing/vault.rs) 存放在用户数据目录下的 `open-deveco/signing`。新增或修改材料时，工程中的两个密码字段写为空字符串。凭据用 AES-256-GCM 加密，并绑定工程路径和材料标识。主密钥也保存在该用户目录，保护依赖系统用户权限。移动工程、换机或使用外部 Hvigor 签名时需单独配置凭据。未编辑的旧配置保留原样。密钥库、凭据文件和主密钥应留在版本控制之外。

## 4. 证书与远端服务

[密钥与证书](../crates/build/src/signing/certificates.rs) 使用 `hapsigner::cert_tools` 生成 P-256 密钥库和 PKCS#10 CSR，也支持使用现有密钥创建 CSR。新文件拒绝覆盖。OpenHarmony 调试套件使用独立的本地根 CA、应用证书及 Profile 签名证书。仅保留根证书、应用密钥库、证书链与签名后的调试 Profile。设备需信任对应的调试根证书。

宿主可用 `BuildRunner::with_remote_signer` 注入 `RemoteSigner`。提供者管理登录和授权，`provision` 返回带 `agc:<alias>` 别名、证书和 Profile 路径的配置。构建器通过 `hapsigner::ExternalSigner` 获取证书链，并将 DER 编码的认证属性和算法交给提供者签名。分发前重新核对包摘要、签名与发布类型。默认宿主未装配 AGC 账号服务，远端申请和分发按钮会显示接入提示。

## 5. 外部工具与测试

- **`ohpm-rs` 许可边界说明**：已核查 [`harmony-contrib/ohpm-rs`](https://github.com/harmony-contrib/ohpm-rs) 中 `crates/ohpm-core/LICENSE` 为 `All rights reserved`（未开放二次集成/分发授权），因此严格遵守 GPL-3.0 隔离准则，**禁止**将其作为 Rust crate 依赖编译进本项目；仅支持由用户自行安装并在 `ohpm_path` / `$CARGO_HOME/bin` / `PATH` 中提供 `ohpm-rs` 可执行文件后由外部子进程调度执行。
- **测试命令**：`cargo test -p open-deveco-build -j 1`
