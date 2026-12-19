# 构建与依赖管理

[BuildRunner](../crates/build/src/service.rs) 实现核心层的 `BuildService` 和 `SigningProvider`。工程扫描由 project 负责，UI 在发起任务时取一份配置快照。构建服务只读取请求和构建所需的磁盘文件。

## 工具链

在设置的「SDK 与工具链」中配置 HarmonyOS SDK、Node.js 和 Arkdown。可通过 `npm install -g @ohos-rs/arkdown` 安装 CLI。macOS 从 Finder 启动时若无法解析命令，请为 Node.js 和 Arkdown 选择绝对路径。应用打包使用 Arkdown，依赖管理已内置。工具链中的 Rust 原生构建路径仅用于独立的 `ohpm-rs build`，Stage 预览路径仅用于 SDK 的 `PreviewBuild`。

## 同步与依赖事务

- [ohpm_rs.rs](../crates/build/src/ohpm_rs.rs) 在任务线程上创建 Tokio 运行时，读取工程与用户配置，调用 `ohpm_core::install::{install, update, uninstall}`。不需要在 PATH 中安装包管理器。项目自己的生命周期钩子仍由上游库处理。
- 工程同步在存在根清单时使用项目作用域和 `all` 选项，再执行 `arkdown check`。上一步失败或被取消时不会启动下一步。独立模块安装使用 `ModuleScope::Package`。用户启用私服时将 registry 传入本次操作。
- 包窗口将生产、开发、动态依赖映射为三个互斥的保存选项。指定版本通过安装请求更新，「更新依赖」按声明范围更新当前模块。库的卸载操作覆盖所有分组，发现同名包跨组时提示用户单独编辑清单。编辑器已修改的清单不会被后台刷新覆盖。
- 依赖版本和授权范围见 [DEPENDENCIES.md](../DEPENDENCIES.md)。依赖解析的取消和五分钟超时在异步让出执行权时生效，无法抢占库内部的同步操作。

## 构建

[arkdown.rs](../crates/build/src/arkdown.rs) 按参数数组构造单次命令。以模块逻辑名称为 entry 的工程为例。

```sh
arkdown check --project . --module entry --target hap
arkdown build --project . --target hap --product pro --build-target-name lite --mode release --module entry
arkdown clean --project .
```

HAP、HSP 和 HAR 使用模块名，APP 使用工程范围。重建先执行 clean，成功后继续构建原目标。关闭缓存对应 `--no-cache`。并行度通过 `RAYON_NUM_THREADS` 和 `CMAKE_BUILD_PARALLEL_LEVEL` 传给读取这些变量的工具。额外参数使用 shell-words 分词，不通过 shell 启动。环境变量仅传给当前 Arkdown 子进程。

[runner.rs](../crates/build/src/runner.rs) 负责流式日志、超时及取消。[parser.rs](../crates/build/src/parser.rs) 解析编译诊断与本轮产物，结合模块实际 srcPath、product 和 target 定位输出。构建器按产品签名策略和当前运行配置处理产物签名。

### 构建分析器

从构建菜单或底部构建面板打开分析器。左边列出当前工程的构建记录，右边可以切换概览与任务。概览按类别汇总耗时，任务视图按耗时降序排列，支持按模块或类别分组、搜索、选择任务和按级别筛选日志。点击已选任务可取消日志过滤。

[耗时解析](../crates/build/src/parser/timings.rs)读取 Arkdown 的阶段计时以及 Hvigor 的任务结束与缓存命中记录。工具只报告整条命令时显示实测步骤耗时。工作台还会读取工程下最近的 20 份 `.hvigor/report/report-*.json`，可手动导入 Hvigor 事件报告或带有完整时长事件的 Chrome Trace JSON。单份报告上限为 32 MiB。

时间轴只使用包含开始时间的跨度。Hvigor 的工作线程子跨度用于展示并行活动，不重复计入主任务。各项占比使用任务累计耗时作分母，并行任务的累计耗时可能超过构建总时长。

### 包体分析

在工程树打开 HAP、HSP、HAR 或 APP，或使用构建菜单中的「分析 HAP/APP…」选择外部包。构建成功后可以从构建面板打开产物。文件树显示原始大小、压缩后大小和原始大小占比，点击列名可排序。下方提供只读文本预览、按类别汇总的概览、模块清单以及签名信息。

[归档分析器](../crates/build/src/analyzer.rs)在内存中检查 ZIP 和 TAR/GZIP 格式的 HAR，不解压到磁盘。对 APP 中的 HAP 和 HSP，外层条目显示模块包自身的大小，分类统计只累加模块内部文件。整体压缩的 HAR 无法提供逐文件压缩大小。压缩率表示压缩后字节数与原始字节数之比。

单个归档和内嵌模块累计读取上限分别为 512 MiB，最多处理十万个文件。单份模块清单上限为 2 MiB。签名页通过 `ApplicationVerifier` 检查包内容完整性并列出证书信息。该结果不代表签发机构受到设备信任。

### Hot Reload

在调试 HAP 的配置窗口选择 Hot Reload 并启动监听，构建服务会执行带有 `--action hot-reload-build` 的 Arkdown 命令。保存源码时，Arkdown 在模块的 `build/<product>/open-deveco/<target>/patch` 下生成补丁。监听最长持续一小时，可从顶部或构建面板停止。此监听只生成本地补丁。将改动推送到已运行的应用使用工具栏的「应用更改」。

[hot_reload.rs](../crates/build/src/hot_reload.rs) 优先使用模块已有的 `build/config/buildConfig.json`，其中须包含有效的热重载配置。文件不存在时为本次监听临时创建，退出时仅清理内容仍与创建时一致的临时文件。

## 当前工具边界

Arkdown 0.1.7 支持 debug、release 和 test。工程声明的其他模式原样传递，失败时保留 CLI 诊断。关闭「要求签名产物」后仍遵循产品策略，无法禁止 CLI 读取签名配置。上游跟踪了[原子化服务校验](https://github.com/richerfu/arkdown/issues/32)、[自定义模式](https://github.com/richerfu/arkdown/issues/33)、[签名策略](https://github.com/richerfu/arkdown/issues/34)与 [DebugLine](https://github.com/richerfu/arkdown/issues/35)。

原子保存产生的临时文件可能被监听器判为缺失的源文件，见 [Arkdown #36](https://github.com/richerfu/arkdown/issues/36)。

本地回归执行 `cargo test --locked -p open-deveco-build -- --test-threads=1`。测试使用临时工程、文件依赖和可记录参数的测试工具，独立验证作用域、错误中止、签名与输出定位。实机运行仍需可用的 HDC 设备及匹配签名。

## 产品与签名材料

[设备测试](module-test.md) 通过 `BuildService::sign_hap` 复用产品签名配置。调用方提供工程根目录、产品名和本次打包的未签名 HAP。构建服务负责解析凭据并返回带签名状态的产物。

`BuildRequest.product_name` 指定 `app.products` 中的产品。请求签名时，构建器精确查找该产品的 `signingConfig`，再按名称查找 `app.signingConfigs`。多个产品可共用配置，也可以分别指定调试和发布材料。配置缺失、重名、材料无效或签名失败均会中止签名构建。普通构建在所选产品启用「构建时签名」或当前配置勾选「要求签名产物」时请求签名。运行和调试需要安装时始终请求签名。HAR 不参与安装与应用签名。

对于要求签名的 HAP、HSP 和 APP，构建器核对 Arkdown 已签名产物的签名者指纹，或使用 [hapsigner](../crates/build/src/signing.rs) 为未签名产物签名。写入正式文件前，`ApplicationVerifier` 检查签名块与内容摘要，构建器检查证书与 Profile 的有效期及签名者指纹。验签结果表示内容完整和证书匹配，设备信任策略与商店审核仍由对应平台决定。

[配置读写](../crates/build/src/signing/config.rs) 使用 [JSON5 局部编辑](../crates/build/src/signing/edit.rs) 保留注释、未改动的字段与模块结构。保存会检查读取时的版本，再解析修改结果并通过同目录临时文件替换。工程在其他编辑器中发生修改时需重新打开签名配置。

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

## 本地云函数

[CloudRuntime](../crates/build/src/cloud.rs)从工具链设置或系统路径选择工作区之外的 Node.js。工作目录为 `CloudProgram/cloudfunctions/<name>`。请求体通过标准输入传入，最多 256 KiB。函数可导出 `handler`、`main`、`default` 或函数本身。第一个参数为请求 JSON，第二个参数包含 `functionName`。运行器等待 Promise 完成，返回 JSON 结果，普通运行超时 30 秒，调试超时 10 分钟。调试通过[本机 Node Inspector](module-dap.md#node-inspector)接入。

本地运行会执行工程中的 JavaScript，拥有当前用户的文件和网络权限。请仅运行受信任的工程。运行器不会主动安装依赖，已有工程的依赖需先行准备。

## AGC 云服务适配器

宿主通过 `BuildRunner::with_cloud_cli` 指定受信任的绝对可执行文件路径。桌面环境变量为 `OPEN_DEVECO_AGC_CLI`。连接账号前不调用适配器。登录、令牌更新和注销由适配器负责，令牌只保存在操作系统凭据库。工程和 IDE 仅使用账号显示名及应用标识。不要把令牌写入文件、命令行、日志或响应。

云操作以操作名作为唯一参数，每次调用接收一个标准输入 JSON 对象并输出一行 `{"ok":true,"result":...}`。无返回值的操作可省略 `result`。失败时返回 `{"ok":false}` 或非零退出码。响应不超过 4 MiB，超时 120 秒。适配器应在读取文件时重新检查目录边界，拒绝链接和不属于指定资源的内容。

| 操作 | 输入字段 | 结果 |
| --- | --- | --- |
| `cloud-account`、`cloud-sign-in` | 空对象 | `{"label":"…"}`，未登录时前者返回 `null` |
| `cloud-sign-out`、`cloud-projects` | 空对象 | 注销无返回值，应用列表为含 `id`、`name`、`bundle` 的对象数组 |
| `cloud-deploy` | `app`、`kind`、`path` | 部署指定模块、函数、对象、数据或 UTD |
| `cloud-sync-schema` | `app`、`path` | 同步 `clouddb/objecttypes` 中的对象定义 |
| `apm-faults` | `app`、`days` | 含 `fingerprint`、`title`、`kind`、`timestamp`、`stack` 及版本和设备字段的故障数组 |
| `apm-metrics` | `app`、`days` | 含 `name`、`value`、`unit` 和 `timestamp` 的指标数组 |
| `apm-upload-mapping` | `app`、`sourceMap`、`nameCache` | 上传单个模块的映射，缺少名称缓存时 `nameCache` 为 `null` |
| `cloud-review-status` | `app` | `{"status":"…"}` |

“上传产品”复核发布签名、包摘要和签名类型后，经 `AppDistributionProvider` 委托已配置的 `RemoteSigner::distribute` 执行包预检和上传。缺少分发提供者时操作失败。上传进度由提供者回调报告，仅返回完成状态的适配器显示开始和完成两种进度。
