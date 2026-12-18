# 构建与依赖管理

[BuildRunner](../crates/build/src/service.rs) 实现核心层的 `BuildService` 和 `SigningProvider`。工程扫描由 project 负责，UI 在发起任务时取一份配置快照。构建服务只读取请求和构建所需的磁盘文件。

## 工具链

在设置的「SDK 与工具链」中配置 HarmonyOS SDK、Node.js 和 Arkdown。可通过 `npm install -g @ohos-rs/arkdown` 安装 CLI。macOS 从 Finder 启动时若无法解析命令，请为 Node.js 和 Arkdown 选择绝对路径。常规应用打包使用 Arkdown，带 ArkGuard 的发布向导使用 SDK Hvigor。依赖管理已内置。工具链中的 Rust 原生构建路径仅用于独立的 `ohpm-rs build`，Hvigor 路径用于 Stage 预览、测试和发布构建。

## 同步与依赖事务

- [ohpm_rs.rs](../crates/build/src/ohpm_rs.rs) 在任务线程上创建 Tokio 运行时，读取工程与用户配置，调用 `ohpm_core::install::{install, update, uninstall}`。不需要在 PATH 中安装包管理器。项目自己的生命周期钩子仍由上游库处理。
- 工程同步在存在根清单时使用项目作用域和 `all` 选项，再执行 `arkdown check`。上一步失败或被取消时不会启动下一步。独立模块安装使用 `ModuleScope::Package`。用户启用私服时将 registry 传入本次操作。
- 包窗口将生产、开发、动态依赖映射为三个互斥的保存选项。指定版本通过安装请求更新，「更新依赖」按声明范围更新当前模块。库的卸载操作覆盖所有分组，发现同名包跨组时提示用户单独编辑清单。编辑器已修改的清单不会被后台刷新覆盖。
- 依赖版本和授权范围见 [DEPENDENCIES.md](../DEPENDENCIES.md)。依赖解析的取消和五分钟超时在异步让出执行权时生效，无法抢占库内部的同步操作。

## 构建

[arkdown.rs](../crates/build/src/arkdown.rs) 按参数数组构造单次命令。以模块逻辑名称为 entry 的工程为例。

```sh
arkdown check --project . --module entry --target hap
arkdown build --project . --target hap --product pro --build-target-name lite --mode release --clearScreen false --module entry
arkdown clean --project .
```

HAP、HSP 和 HAR 使用模块名，APP 使用工程范围。重建先执行 clean，成功后继续构建原目标。关闭缓存对应 `--no-cache`。并行度通过 `RAYON_NUM_THREADS` 和 `CMAKE_BUILD_PARALLEL_LEVEL` 传给读取这些变量的工具。额外参数使用 shell-words 分词，不通过 shell 启动。环境变量仅传给当前 Arkdown 子进程。

[runner.rs](../crates/build/src/runner.rs) 负责流式日志、超时及取消。[parser.rs](../crates/build/src/parser.rs) 解析编译诊断与本轮产物，结合模块实际 srcPath、product 和 target 定位输出。构建器按产品签名策略和当前运行配置处理产物签名。

### Hot Reload

在调试 HAP 的配置窗口选择 Hot Reload 并启动监听，构建服务会执行带有 `--action hot-reload-build` 的 Arkdown 命令。保存源码时，Arkdown 在模块的 `build/<product>/open-deveco/<target>/patch` 下生成补丁。监听最长持续一小时，可从顶部或构建面板停止。此监听只生成本地补丁。将改动推送到已运行的应用使用工具栏的「应用更改」。

[hot_reload.rs](../crates/build/src/hot_reload.rs) 优先使用模块已有的 `build/config/buildConfig.json`，其中须包含有效的热重载配置。文件不存在时为本次监听临时创建，退出时仅清理内容仍与创建时一致的临时文件。

## 当前工具边界

Arkdown 0.1.7 支持 debug、release 和 test。工程声明的其他模式原样传递，失败时保留 CLI 诊断。关闭「要求签名产物」后仍遵循产品策略，无法禁止 CLI 读取签名配置。上游跟踪了[原子化服务校验](https://github.com/richerfu/arkdown/issues/32)、[自定义模式](https://github.com/richerfu/arkdown/issues/33)、[签名策略](https://github.com/richerfu/arkdown/issues/34)与 [DebugLine](https://github.com/richerfu/arkdown/issues/35)。

原子保存产生的临时文件可能被监听器判为缺失的源文件，见 [Arkdown #36](https://github.com/richerfu/arkdown/issues/36)。

本地回归执行 `cargo test --locked -p open-deveco-build -j 1 -- --test-threads=1`。测试使用临时工程、文件依赖和可记录参数的测试工具，独立验证作用域、错误中止、签名与输出定位。实机运行仍需可用的 HDC 设备及匹配签名。

## 产品与签名材料

[设备测试](module-test.md) 通过 `BuildService::sign_hap` 复用产品签名配置。调用方提供工程根目录、产品名和本次打包的未签名 HAP。构建服务负责解析凭据并返回带签名状态的产物。

`BuildRequest.product_name` 指定 `app.products` 中的产品。请求签名时，构建器精确查找该产品的 `signingConfig`，再按名称查找 `app.signingConfigs`。多个产品可共用配置，也可以分别指定调试和发布材料。配置缺失、重名、材料无效或签名失败均会中止签名构建。普通构建在所选产品启用「构建时签名」或当前配置勾选「要求签名产物」时请求签名。运行和调试需要安装时始终请求签名。HAR 不参与安装与应用签名。

对于要求签名的 HAP、HSP 和 APP，构建器核对 Arkdown 已签名产物的签名者指纹，或使用 [hapsigner](../crates/build/src/signing.rs) 为未签名产物签名。写入正式文件前，`ApplicationVerifier` 检查签名块与内容摘要，构建器检查证书与 Profile 的有效期及签名者指纹。验签结果表示内容完整和证书匹配，设备信任策略与商店审核仍由对应平台决定。

[配置读写](../crates/build/src/signing/config.rs) 使用 [JSON5 局部编辑](../crates/json5-edit/src/lib.rs) 保留注释、未改动的字段与模块结构。保存会检查读取时的版本，再解析修改结果并通过同目录临时文件替换。工程在其他编辑器中发生修改时需重新打开签名配置。

[本地凭据](../crates/build/src/signing/vault.rs) 存放在用户数据目录下的 `open-deveco/signing`。新增或修改材料时，工程中的两个密码字段写为空字符串。凭据用 AES-256-GCM 加密，并绑定工程路径和材料标识。主密钥也保存在该用户目录，保护依赖系统用户权限。移动工程、换机或使用外部工具签名时需单独配置凭据。未编辑的旧配置保留原样。密钥库、凭据文件和主密钥应留在版本控制之外。

## 证书与远端服务

[密钥与证书](../crates/build/src/signing/certificates.rs) 使用 `hapsigner::cert_tools` 生成 P-256 密钥库和 PKCS#10 CSR，也支持使用现有密钥创建 CSR。新文件拒绝覆盖。OpenHarmony 调试套件使用独立的本地根 CA、应用证书及 Profile 签名证书。仅保留根证书、应用密钥库、证书链与签名后的调试 Profile。设备需信任对应的调试根证书。

宿主可用 `BuildRunner::with_remote_signer` 注入 `RemoteSigner`。提供者管理登录和授权，`provision` 返回带 `agc:<alias>` 别名、证书和 Profile 路径的配置。构建器通过 `hapsigner::ExternalSigner` 获取证书链，并将 DER 编码的认证属性和算法交给提供者签名。分发前重新核对包摘要、签名与发布类型。默认宿主未装配 AGC 账号服务，远端申请和分发按钮会显示接入提示。

## ArkTS 增量补丁

[reload.rs](../crates/build/src/reload.rs) 在 Debug 模式安装并启动 HAP 时通过 Arkdown 的 `hot-reload-compile` 准备符号表。初次部署的 HAP 和符号表使用 `--no-cache` 重新生成，避免将缓存包的时间戳当成这次部署的起点。首轮编译完成后停止监听，仅当符号表是本轮生成且非空时才启用「应用更改」。构建期间临时合并模块的 `build/config/buildConfig.json`，构建结束后恢复原始内容。检测到外部同时修改时会报告冲突并保留外部修改。

`build_patch` 根据模块的 `srcPath`、产品与目标定位已部署的 HAP 和符号表。它收集 `src/main/ets` 下修改时间晚于 HAP 的 `.ets`、`.ts`、`.js` 文件，写入变更清单并执行 Arkdown 的 `package-quickfix`。删除文件、资源和原生代码改动需要重新构建部署。

生成补丁前先确认当前产品的签名证书与部署时的 HAP 一致。仅接受本轮生成的单个未签名 HQF，检查 `patch.json` 与非空的 `ets/modules.abc` 后使用产品签名配置签名，签名成功再递增补丁版本号。若包内有 `ets/sourceMaps.map`，将映射一并返回调试会话。

## 工程配置协作

项目结构保存签名配置时通过 [JSON5 编辑器](module-json5-edit.md) 更新指定产品和签名项。工程向导使用同一编辑器追加模块。两个调用方分别校验写回前的原始内容，避免用过期文档覆盖新字段。

## 多产品 Release 归档

[发布任务](../crates/build/src/release/mod.rs)接收工程服务生成的产品和模块目标清单。先在工程结构中为每个产品绑定签名配置，提供发行证书及其签发链、对应密钥与包名匹配的已签名 release profile。密钥库口令由本地签名服务读取。已用 DevEco 专用格式加密的口令需要在签名配置中重新设置。验签检查签发关系、有效期、证书指纹、profile 和内容摘要，不提供应用市场信任或吊销状态判定。

任务在各自的临时目录中准备源码与依赖，剥离根清单的签名配置，跳过旧输出和密钥库。请先完成依赖安装，确保依赖、构建脚本和资源可以在工程目录内独立解析。指向工程外的符号链接不受支持。通过 Hvigor 针对每个产品以 release 模式非增量执行 `assembleApp`。原工程的配置保持不变。独立 Rust 原生构建继续使用 `ohpm-rs`。

[产物检查](../crates/build/src/release/package.rs)交叉核对 `pack.info`、内嵌模块清单、版本和包名，拒绝路径异常、缺包、重复权限和调试产物。存在 SDK 的 `PermissionDefinitions.json` 时，还按权限级别和 profile 中的 ACL 检查受限权限。签名服务分别签署 APP 与从中提取的独立 HAP/HSP 并验签。

所有产品通过后，整批归档出现在 `build/releases/<批次>/<产品>/`。每个产品包含已签名的包，模块子目录保存本轮目标的 `nameCache.json` 和 `sourceMaps.map`。取消任务、缺少映射或校验失败均不会发布本批次。映射含有源码信息，应与分发用的安装包分开保管。
