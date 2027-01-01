# 构建与依赖管理

[BuildRunner](../crates/build/src/service.rs) 实现核心层的 `BuildService` 和 `SigningProvider`。工程扫描由 project 负责，UI 在发起任务时取一份配置快照。构建服务只读取请求和构建所需的磁盘文件。

## 工具链

在设置的「SDK 与工具链」中配置 HarmonyOS SDK、Node.js 和 Arkdown。可通过 `npm install -g @ohos-rs/arkdown` 安装 CLI。macOS 从 Finder 启动时若无法解析命令，请为 Node.js 和 Arkdown 选择绝对路径。默认使用 Arkdown。需要 TypeScript 构建钩子的工程可以选择 Hvigor，配置 `hvigorw` 路径。运行配置可覆盖这个默认选择。带 ArkGuard 的发布向导使用 SDK Hvigor，工具链路径还用于 Stage 预览、测试和发布构建。Rust 原生子工程继续使用 `ohpm-rs build`。

## 同步与依赖事务

- [ohpm_rs.rs](../crates/build/src/ohpm_rs.rs) 在任务线程上创建 Tokio 运行时，读取工程与用户配置，调用 `ohpm_core::install::{install, update, uninstall}`。不需要在 PATH 中安装包管理器。项目自己的生命周期钩子仍由上游库处理。
- 工程同步在存在根清单时使用项目作用域和 `all` 选项，再执行 `arkdown check` 或 Hvigor 的工程级 `init`。上一步失败或被取消时不会启动下一步。独立模块安装使用 `ModuleScope::Package`。用户启用私服时将 registry 传入本次操作。
- 包窗口将生产、开发、动态依赖映射为三个互斥的保存选项。指定版本通过安装请求更新，「更新依赖」按声明范围更新当前模块。库的卸载操作覆盖所有分组，发现同名包跨组时提示用户单独编辑清单。编辑器已修改的清单不会被后台刷新覆盖。
- 依赖版本和授权范围见 [DEPENDENCIES.md](../DEPENDENCIES.md)。依赖解析的取消和五分钟超时在异步让出执行权时生效，无法抢占库内部的同步操作。
- 同步结果同时生成 `BuildSyncReport`（[sync.rs](../crates/build/src/sync.rs)）：按依赖安装、Hvigor 初始化/检查、模块同步与 CMake 配置组织阶段树，阶段状态取自真实任务状态、诊断与退出结果，不会把前期失败或警告覆盖成成功。失败阶段附带原始错误、分类原因、可跳转的配置文件行号（`hvigorfile.ts`、`build-profile.json5`、`oh-package.json5`、模块配置与 `CMakeLists.txt`）以及修复动作（安装缺失 SDK、配置签名、同步 OHPM 依赖、配置 CMake）。

## 构建

[arkdown.rs](../crates/build/src/arkdown.rs) 按参数数组构造单次命令。以模块逻辑名称为 entry 的工程为例。

```sh
arkdown check --project . --module entry --target hap
arkdown build --project . --target hap --product pro --build-target-name lite --mode release --module entry
arkdown clean --project .
```

HAP、HSP 和 HAR 使用模块名，APP 使用工程范围。重建先执行 clean，成功后继续构建原目标。关闭缓存对应 `--no-cache`。并行度通过 `RAYON_NUM_THREADS` 和 `CMAKE_BUILD_PARALLEL_LEVEL` 传给读取这些变量的工具。额外参数使用 shell-words 分词，不通过 shell 启动。运行配置中的环境变量传给所选后端的子进程。

[runner.rs](../crates/build/src/runner.rs) 负责流式日志、超时及取消。[parser.rs](../crates/build/src/parser.rs) 解析编译诊断与本轮产物，结合模块实际 srcPath、product 和 target 定位输出。构建器按产品签名策略和当前运行配置处理产物签名。

### Hvigor 任务

[Hvigor 后端](../crates/build/src/hvigor.rs) 优先使用显式配置的可执行文件，再查找工程根目录的包装器、SDK 同级工具目录、工具链目录与 PATH。构建使用 `--daemon`，关闭缓存时另传 `--no-incremental`。工程任务使用 `--mode project`，模块任务使用 `--mode module -p module=模块@目标`，均传入所选产品与构建模式。

内存设置中的最大堆会实际传给 Hvigor：普通构建使用 Hvigor 最大堆并通过 `--max-old-space-size=<MB>` 传入，守护进程构建使用守护进程最大堆并同时传给 `--max-old-space-size` 与 `--Xmx <MB>`（Java 守护进程）。`--max-old-space-size` 会进入 Hvigor 守护进程的身份参数，因此修改守护进程堆大小后下一次守护进程构建会启动新的守护进程；普通构建不受守护进程状态影响。Hvigor 与守护进程都不支持初始堆设置，设置页禁用对应输入框并说明原因，不向进程传入 `-Xms`。发布构建的 `--no-daemon` Hvigor 命令同样带上 Hvigor 最大堆。

使用 Hvigor 后端时，在运行/调试配置的安装选项中勾选「启用 DebugLine」会为构建添加 `-p debugLine=true`。关闭时省略该参数。其他后端与 ArkUI-X 目标不显示此选项。

启动前步骤中的 Hvigor 任务按步骤选择的模块与配置产品解析仍适用的模块目标，工程级步骤保持项目作用域；任务选择器沿用内置任务与已发现任务，不会隐式执行任务发现。右侧 Hvigor 面板按工程、模块和任务组组织任务，首次打开只展开工程根以露出任务、运行配置和各模块入口，手动展开的层级在刷新任务列表与切换工具窗口后保留。工具栏与节点右键菜单的全部折叠只收起工程根以下的各层级，工程根保持展开；手动折叠工程根仍是隐藏第一层入口的独立操作。点击刷新才会在当前工程和产品适用的模块目标上执行 `hvigorw tasks` 以发现自定义任务，首次打开不会自动执行发现。此操作会加载工程脚本，请先确认工程来源可信。内置任务提供本地化的默认用途说明；发现结果按模块/目标和任务名与内置条目合并，优先采用项目的分组与说明，空字段保留默认值，未发现时保留内置安全默认。不同模块或目标的同名任务各自保留说明，刷新后按任务身份保留当前选中项。双击任务或点击运行按钮执行，也可通过命令框输入 `hvigor 任务名` 或 `hvigor 模块@目标:任务名`。任务名作为独立参数传递，命令框不执行 shell 命令。模块任务始终以当前活动运行配置的产品和构建模式发起，且其目标必须仍然适用于该产品；切换产品或构建模式会清空已发现任务并取消进行中的任务发现，不再适用的任务执行入口和构建重跑会被禁用并提示重新选择目标。任务的「保存为运行配置」会创建 Hvigor 任务类型的配置，它们集中显示在任务树的「运行配置」节点中，与普通应用运行配置分开管理。

[构建面板](../crates/ui/src/panels/build_logs.rs)分别为同步和构建保留最近 10,000 行输出。诊断按文件分组，点击文件可查看该文件的全部可见诊断。同步时按 `BuildSyncReport` 展示阶段树、失败原因和修复链接，并提供「重新运行」「仅警告与错误」与模块筛选；选中阶段可在右侧详情区查看位置跳转和修复动作。普通构建的「重新运行」沿用上一次请求的模块、产物类型和构建参数。Hvigor 任务的重跑始终使用当前活动配置的产品和构建模式；切换产品后原任务目标不再适用时，重跑入口失效并提示重新选择任务目标。选中任务可查看耗时和相关日志，选中诊断可查看完整消息；单击诊断仅高亮选中，双击诊断（500 ms 内）或使用「上一个问题」「下一个问题」跳转到源码。构建失败时保留当前面板，编译诊断也可在「问题」中查看。构建流水线与工具安装错误文案已接入四语言本地化。

### CLI 工具一键安装

当本机未检测到 `arkdown` 或 `ohpm-rs` 时，构建输出面板与设置页提供一键安装按钮。安装过程流式输出日志并展示进度百分比。Arkdown 的自动升级与手动安装始终通过 `--prefix` 写入 Open-DevEco 用户数据目录下的 `tools`（便携配置和 `OPEN_DEVECO_HOME` 隔离为 `OPEN_DEVECO_HOME/data/tools`），不写入 DevEco Studio 应用包或随附 SDK，也不依赖其中 npm 全局前缀是否可写；安装后直接解析用户目录中的可执行文件并校验 `--version`，不使用 PATH 中可能优先出现的随附工具。Arkdown 产物解析会剥离输出中的 `[unsigned]` / `[signed]` 状态后缀，避免将已签名状态误判为产物路径。

启动时只探测一次已安装 `arkdown` 的版本，不启动安装进程。检测到版本低于 `MIN_ARKDOWN_VERSION` 时，界面展示需确认的全局工具更新提示：当前版本、所需版本、`BuildService::arkdown_install_plan` 给出的执行命令与目标目录，以及延迟、取消、更新三个选择。该计划由 `ToolInstallPlan` 描述并与实际安装复用同一命令参数和前缀回退逻辑，构造过程不调用 npm。只有用户明确选择更新后才会启动 npm；打开工程或确认项目可信不会视作更新授权，也不会触发安装。

安装进程在独立进程组中启动（Windows 使用进程树终止），主循环定时轮询取消标志、整体超时与子进程状态，不依赖安装器输出新行；取消、静默超时或宿主退出钩子都会终止并回收整个子进程树，避免 npm 及其子进程以 PPID 1 残留。同一目标前缀通过预留在前缀内的锁文件跨进程串行化，覆盖安装命令与安装后校验阶段，结束或失败后释放锁。宿主退出钩子只取消已经运行的安装进程，不会自动启动安装；默认安装超时为 600 秒。

可拖动分隔线调整任务树和输出区的宽度，也可切换到纯文本视图。筛选和复制仅作用于当前显示的内容。清空当前页的日志会保留任务、诊断和构建分析历史。

未签名产物按产品策略使用内置签名器。使用本地凭据库签名的 HAP 和 HSP 会关闭增量缓存，确保本轮生成未签名包。遇到 Hvigor 的空口令错误 `00303116` 时，仅当所选模块的 HAP 或 HSP 已完成新一轮打包、失败仅发生在对应签名任务且本地凭据可用时才接管签名。其他错误按原样报告，构建日志中的敏感字段会被遮盖。

### APP 预检

[包一致性检查](../crates/build/src/paccheck.rs) 在调用构建工具前校验目标产品的应用与模块清单。构建完成后、签名前再读取 APP 的 `pack.info` 和内嵌 HAP/HSP 的 `module.json`。校验项包括发布模式、调试标记、包名、版本号、版本名称、最低与目标 API 版本、模块名唯一性、同设备类型的入口冲突以及签名证书一致性。全部未签名的内包允许进入后续签名阶段，混合签名状态会被拒绝。冲突信息带有 `paccheck` 前缀及冲突字段。

### 构建分析器

从构建菜单或底部构建面板打开分析器。左边列出当前工程的构建记录，右边可以切换概览、任务、优化洞察、插件与构建对比。概览显示总耗时、关键路径耗时、缓存命中数与类别耗时环图；任务视图按耗时降序排列，支持按模块或类别分组、搜索、选择任务和按级别筛选日志；洞察视图列出缓存未命中及原因、始终重跑任务、守护进程内存压力、慢速任务与插件耗时占比，并列出构建日志中的警告；插件视图提供环图、矩形树图与类别占比。

任务时间轴是支持缩放的甘特图：按钮、`Ctrl/Cmd` + 滚轮或框选区间可放大到指定时间段，滚轮与拖动平移（`Shift` + 拖动）移动窗口，范围过滤同时作用于时间轴和任务排行。选中任务显示上下游依赖链接，点击可跳到关联任务；关键路径任务以高亮显示并在详情中标注。复制、缓存和失败状态来自 profile 的 `UP-TO-DATE` / `FROM-CACHE` / `EXECUTED` / `FAILED` 记录，未提供依赖关系的报告只高亮最长任务，不推测依赖。构建对比选择两条历史记录，按任务展示前后耗时与差值。窗口导航逻辑由核心层的 `GanttWindow` 统一提供。

[耗时解析](../crates/build/src/parser/timings.rs)读取 Arkdown 的阶段计时以及 Hvigor 的任务结束与缓存命中记录、任务依赖、插件、未命中原因与守护进程内存行。工具只报告整条命令时显示实测步骤耗时。工作台还会读取工程下最近的 20 份 `.hvigor/report/report-*.json`，可手动导入 Hvigor 事件报告或带有完整时长事件的 Chrome Trace JSON。单份报告上限为 32 MiB。关键路径、洞察、插件占比与构建对比由 `crates/core/src/analysis.rs` 的 DTO 方法计算，供无头测试和界面共用。

时间轴只使用包含开始时间的跨度。Hvigor 的工作线程子跨度用于展示并行活动，不重复计入主任务。各项占比使用任务累计耗时作分母，并行任务的累计耗时可能超过构建总时长。

### 包体分析

在工程树打开 HAP、HSP、HAR 或 APP，或使用构建菜单中的「分析 HAP/APP…」选择外部包。构建成功后可以从构建面板打开产物。文件树显示原始大小、压缩后大小和原始大小占比，点击列名可排序，并可按路径实时筛选。顶部统计条按 `.abc`、`.so`、resources、rawfile 和其他类别汇总比例。条目右键菜单可解压单个条目、复制包内路径，或按条目后缀反查并跳转到工程源码。下方提供文本/图像预览、按类别汇总的概览、模块清单以及签名信息。

预览区对 PNG/JPG/WebP 等位图按像素解码并以原比例居中展示，SVG 以内联矢量图渲染；两者都显示像素尺寸。原始字节超过 4 MiB 或累计解码超过 8 MiB 的图像不进入报告。`module.json` 等元数据与文本仍按对应语言高亮。

通过工具栏的「Compare with Another Package...」可选择另一个包作为基线，逐文件比较`Old Size`、`New Size`、`Diff Bytes`与`Diff %`，支持按新增、移除、增大、减小筛选，并高亮 `.abc` 或 `.so` 中增幅最大的条目。比较通过 `BuildService::compare_packages` 完成。

[归档分析器](../crates/build/src/analyzer.rs)在内存中检查 ZIP 和 TAR/GZIP 格式的 HAR，不解压到磁盘。对 APP 中的 HAP 和 HSP，外层条目显示模块包自身的大小，分类统计只累加模块内部文件。整体压缩的 HAR 无法提供逐文件压缩大小。压缩率表示压缩后字节数与原始字节数之比。`BuildService::extract_package_entry` 校验条目路径后经递归解压读取单个文件，并拒绝目录穿越。

单个归档和内嵌模块累计读取上限分别为 512 MiB，最多处理十万个文件。单份模块清单上限为 2 MiB。签名页通过 `ApplicationVerifier` 检查包内容完整性并列出证书信息，同时解析签名块内的 `.p7b` Provisioning Profile，展示绑定包名、应用分发类型、Profile 与证书主体/指纹、有效期、允许的 ACL、受限权限、授权能力以及调试设备 UDID 列表。该结果不代表签发机构受到设备信任。

### Hot Reload

在调试 HAP 的配置窗口选择 Hot Reload 并启动监听，构建服务会执行带有 `--action hot-reload-build` 的 Arkdown 命令。保存源码时，Arkdown 在模块的 `build/<product>/open-deveco/<target>/patch` 下生成补丁。监听最长持续一小时，可从顶部或构建面板停止。独立监听用于本地生成补丁。向设备推送补丁时，在运行配置中开启「保存时自动应用热重载」再运行或调试应用，或手动点击工具栏的「应用更改」。

[hot_reload.rs](../crates/build/src/hot_reload.rs) 优先使用模块已有的 `build/config/buildConfig.json`，其中须包含有效的热重载配置。文件不存在时为本次监听临时创建，退出时仅清理内容仍与创建时一致的临时文件。

## 当前工具边界

Arkdown 0.1.7 支持 debug、release 和 test。工程声明的其他模式原样传递，失败时保留 CLI 诊断。关闭「要求签名产物」后仍遵循产品策略，无法禁止 CLI 读取签名配置。上游跟踪了[原子化服务校验](https://github.com/richerfu/arkdown/issues/32)、[自定义模式](https://github.com/richerfu/arkdown/issues/33)、[签名策略](https://github.com/richerfu/arkdown/issues/34)与 [DebugLine](https://github.com/richerfu/arkdown/issues/35)。

原子保存产生的临时文件可能被监听器判为缺失的源文件，见 [Arkdown #36](https://github.com/richerfu/arkdown/issues/36)。

本地回归执行 `cargo test --locked -p open-deveco-build -- --test-threads=1`。测试使用临时工程、文件依赖和可记录参数的测试工具，独立验证作用域、错误中止、签名与输出定位。实机运行仍需可用的 HDC 设备及匹配签名。

## 产品与签名材料

[设备测试](module-test.md) 通过 `BuildService::sign_hap` 复用产品签名配置。调用方提供工程根目录、产品名和本次打包的未签名 HAP。构建服务负责解析凭据并返回带签名状态的产物。

`BuildRequest.product_name` 指定 `app.products` 中的产品。请求签名时，构建器精确查找该产品的 `signingConfig`，再按名称查找 `app.signingConfigs`。多个产品可共用配置，也可以分别指定调试和发布材料。配置缺失、重名、材料无效或签名失败均会中止签名构建。普通构建在所选产品启用「构建时签名」或当前配置勾选「要求签名产物」时请求签名。运行和调试需要安装时始终请求签名。HAR 不参与安装与应用签名。

对于要求签名的 HAP、HSP 和 APP，构建器核对构建后端已签名产物的签名者指纹，或使用 [hapsigner](../crates/build/src/signing.rs) 为未签名产物签名。写入正式文件前，`ApplicationVerifier` 检查签名块与内容摘要，构建器检查证书与 Profile 的有效期及签名者指纹。验签结果表示内容完整和证书匹配，设备信任策略与商店审核仍由对应平台决定。

[配置读写](../crates/build/src/signing/config.rs) 使用 [JSON5 局部编辑](../crates/json5-edit/src/lib.rs) 保留注释、未改动的字段与模块结构。保存会检查读取时的版本，再解析修改结果并通过同目录临时文件替换。工程在其他编辑器中发生修改时需重新打开签名配置。

[本地凭据](../crates/build/src/signing/vault.rs) 存放在[应用数据目录](module-core.md)下的 `signing`。新增或修改材料时，工程中的两个密码字段写为空字符串。凭据用 AES-256-GCM 加密，并绑定工程路径和材料标识。主密钥也保存在该用户目录，保护依赖系统用户权限。移动工程、换机或使用外部工具签名时需单独配置凭据。未编辑的旧配置保留原样。密钥库、凭据文件和主密钥应留在版本控制之外。

## 证书与远端服务

[密钥与证书](../crates/build/src/signing/certificates.rs) 使用 `hapsigner::cert_tools` 生成 P-256 密钥库和 PKCS#10 CSR，也支持使用现有密钥创建 CSR。新文件拒绝覆盖。OpenHarmony 调试套件使用独立的本地根 CA、应用证书及 Profile 签名证书。仅保留根证书、应用密钥库、证书链与签名后的调试 Profile。设备需信任对应的调试根证书。

宿主可用 `BuildRunner::with_remote_signer` 注入 `RemoteSigner`。提供者管理登录和授权，`provision` 返回带 `agc:<alias>` 别名、证书和 Profile 路径的配置。构建器通过 `hapsigner::ExternalSigner` 获取证书链，并将 DER 编码的认证属性和算法交给提供者签名。分发前重新核对包摘要、签名与发布类型。桌面宿主使用同一 [AGC 适配器](#agc-云服务适配器) 提供云服务与签名能力。

### 调试签名适配协议

由适配器使用用户授权的 Connect API 客户端及安全凭据存储完成认证。请勿把 Client Secret 或令牌写入项目或运行配置。IDE 在「项目结构 → 签名配置」中显示当前设备及数据用途。主动点击申请后才会读取设备 UDID，在本机生成私钥和 CSR。适配器按顺序注册设备、签发证书和申请调试 Profile。IDE 核对公钥、有效期、应用包名、设备范围和 Profile 签名，再填入配置草稿。点击「应用」或「确定」提交配置，私钥与口令保留在本机。

适配器接收一个操作名参数，从标准输入读取一个 JSON 对象，并向标准输出返回一个 JSON 对象。二进制字段采用字节数组，证书链采用 PEM 字符串。单次调用最多 90 秒，返回内容上限为 4 MiB。退出码非零或响应无效时停止流程。适配器的原始响应及错误流不进入构建日志。

| 操作 | 输入字段 | 成功响应字段 |
| --- | --- | --- |
| `register-device` | `team`, `udid` | `registered` 为 true |
| `issue-debug-certificate` | `team`, `csr` | `certificate` |
| `issue-debug-profile` | `team`, `bundle`, `name`, `udid`, `certificate` | `profile` 为已签名 Profile |
| `certificates` | `alias` | `certificate` |
| `sign` | `alias`, `algorithm`, `attributes` | `signature` |
| `distribute` | `team`, `app` | `accepted` 为 true |

[命令行适配器](../crates/build/src/signing/agc.rs) 只支持 `provision_debug` 的设备绑定调试签发。协议尚未定义发行证书和 Profile 的申请操作，直接调用 `provision` 返回 `CoreError::NotImplemented`，不会发送请求。发布时请使用已配置的发行证书和 Profile。表中后三项支持使用既有远程密钥签名与显式分发。申请调试证书不会发布应用。

## ArkTS 增量补丁

[reload.rs](../crates/build/src/reload.rs) 在 Debug 模式安装并启动 HAP 时通过 Arkdown 的 `hot-reload-compile` 准备符号表。初次部署的 HAP 和符号表使用 `--no-cache` 重新生成，避免将缓存包的时间戳当成这次部署的起点。首轮编译完成后停止监听，仅当符号表是本轮生成且非空时才启用「应用更改」。构建期间临时合并模块的 `build/config/buildConfig.json`，构建结束后恢复原始内容。检测到外部同时修改时会报告冲突并保留外部修改。

`build_patch` 根据模块的 `srcPath`、产品与目标定位已部署的 HAP 和符号表。它收集 `src/main/ets` 下修改时间晚于 HAP 的 `.ets`、`.ts`、`.js` 文件，写入变更清单并执行 Arkdown 的 `package-quickfix`。删除文件、资源和原生代码改动需要重新构建部署。

生成补丁前先确认当前产品的签名证书与部署时的 HAP 一致。仅接受本轮生成的单个未签名 HQF，检查 `patch.json` 与非空的 `ets/modules.abc` 后使用产品签名配置签名，签名成功再递增补丁版本号。若包内有 `ets/sourceMaps.map`，将映射一并返回调试会话。

自动应用只接受当前运行模块内成功保存的源文件。连续保存会合并，尚有脏缓冲区时暂缓。生成补丁后复查配置、运行进程和目标设备，使用 `DeviceService::apply_patch` 推送已签名的 HQF。有调试会话与新映射时调用 `DapService::update_source_map`。状态栏显示耗时和结果。使用 Hvigor 构建基础包时，增量补丁仍需安装 Arkdown。

## 工程配置协作

项目结构保存签名配置时通过 [JSON5 编辑器](module-json5-edit.md) 更新指定产品和签名项。工程向导使用同一编辑器追加模块。两个调用方分别校验写回前的原始内容，避免用过期文档覆盖新字段。

## 多产品 Release 归档

[发布任务](../crates/build/src/release/mod.rs)接收工程服务生成的产品和模块目标清单。先在工程结构中为每个产品绑定签名配置，提供发行证书及其签发链、对应密钥与包名匹配的已签名 release profile。密钥库口令由本地签名服务读取。已用 DevEco 专用格式加密的口令需要在签名配置中重新设置。验签检查签发关系、有效期、证书指纹、profile 和内容摘要，不提供应用市场信任或吊销状态判定。

任务在各自的临时目录中准备源码与依赖，剥离根清单的签名配置，跳过旧输出和密钥库。请先完成依赖安装，确保依赖、构建脚本和资源可以在工程目录内独立解析。指向工程外的符号链接不受支持。通过 Hvigor 针对每个产品以 release 模式非增量执行 `assembleApp`。原工程的配置保持不变。独立 Rust 原生构建继续使用 `ohpm-rs`。

[产物检查](../crates/build/src/release/package.rs)交叉核对 `pack.info`、内嵌模块清单、版本和包名，拒绝路径异常、缺包、重复权限和调试产物。存在 SDK 的 `PermissionDefinitions.json` 时，还按权限级别和 profile 中的 ACL 检查受限权限。签名服务分别签署 APP 与从中提取的独立 HAP/HSP 并验签。

构建服务还提供 `BuildService::apply_whitescan_rules`，按工程 `build-profile.json5` 定位模块与所选构建模式的 ArkGuard 规则文件，通过核心受管块合并 WhiteScan 勾选的信任条目并保留注释；默认规则文件为 `./obfuscation-rules.txt`，路径限制在模块目录内。

所有产品通过后，整批归档出现在 `build/releases/<批次>/<产品>/`。每个产品包含已签名的包，模块子目录保存本轮目标的 `nameCache.json` 和 `sourceMaps.map`，`symbols/<模块>/` 保存临时构建目录中未裁剪的原生 `.so`/`.so.debug`（跳过 `stripped_native_libs` 等已剥离目录）。`ReleaseArchive` 记录已签名包列表和符号目录，供发布向导联动包分析与设备安装。取消任务、缺少映射或校验失败均不会发布本批次。映射含有源码信息，应与分发用的安装包分开保管。

## 本地云函数

[CloudRuntime](../crates/build/src/cloud.rs)从工具链设置或系统路径选择工作区之外的 Node.js。工作目录为 `CloudProgram/cloudfunctions/<name>`。请求体通过标准输入传入，最多 256 KiB。函数可导出 `handler`、`main`、`default` 或函数本身。第一个参数为请求 JSON，第二个参数包含 `functionName`。运行器等待 Promise 完成，返回 JSON 结果，普通运行超时 30 秒，调试超时 10 分钟。调试通过[本机 Node Inspector](module-dap.md#node-inspector)接入。

本地运行会执行工程中的 JavaScript，拥有当前用户的文件和网络权限。请仅运行受信任的工程。运行器不会主动安装依赖，已有工程的依赖需先行准备。

## AGC 云服务适配器

在「设置 → 构建、执行、部署 → AppGallery Connect → AGC 适配器路径」中选择工程外受信任的可执行文件。使用绝对路径，不附加参数。macOS 和 Linux 要求文件有执行权限，Windows 使用 `.exe`。路径检查和应用设置不会启动程序，也不会验证账号或远端权限。应用后，云服务与远程签名的后续调用立即使用新配置。未连接适配器时仍可运行本地云函数和使用本地签名。

桌面宿主通过 [`BuildRunner::with_agc_settings`](../crates/build/src/adapter.rs) 恢复用户偏好 `IdePreferences.agc_cli`。该路径优先于启动时的环境变量 `OPEN_DEVECO_AGC_CLI`。清空路径并应用时恢复环境变量，若环境变量未设置或路径无效则停用适配器。已有偏好路径失效时，启动后保持未配置状态，需重新选择或清空路径。IDE 不从工程文件或 PATH 搜索适配器。

登录、令牌更新和注销由适配器负责，令牌只保存在操作系统凭据库。工程和 IDE 仅使用账号显示名及应用标识。不要把令牌写入文件、命令行、日志或响应。

云操作以操作名作为唯一参数，每次调用接收一个标准输入 JSON 对象并输出一行 `{"ok":true,"result":...}`。无返回值的操作可省略 `result`。失败时返回 `{"ok":false}` 或非零退出码。响应不超过 4 MiB，超时 120 秒。适配器应在读取文件时重新检查目录边界，拒绝链接和不属于指定资源的内容。

云测试预检只读，不编译、不上传；测试服务构建签名 APP 后，`cloud-test-submit` 只接受不超过 4 GiB 的 `.app` 包，设备与检查项来自预检确认的范围。包路径、任务 ID、账号和应用字段都会校验，不合法时拒绝。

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
| `cloud-test-preflight` | `bundle` | `{"status":"ready","account":"…","app":{…},"devices":[…]}`, `{"status":"signed-out"}`, `{"status":"permission","reason":"app-not-registered"}` 或 `{"status":"permission","appId":"…","reason":"missing-permission"}`；`{"status":"unavailable"}` 表示适配器未实现该能力 |
| `cloud-test-submit` | `app`、`package`、`bundle`、`product`、`module`、`buildMode`、`categories`、`deviceIds` | `{"id":"…","status":"queued|running|completed|failed|cancelled","message":"…"}` |
| `cloud-test-status` | `app`、`taskId` | 与提交返回相同的任务对象，任务 ID 必须与查询一致 |

“上传产品”复核发布签名、包摘要和签名类型后，由 `AppDistributionProvider` 执行 `paccheck` 并调用适配器的 `distribute` 操作。缺少分发提供者时操作失败。进度显示开始、包预检通过和上传完成三个阶段。关闭窗口可取消本地进程，无法撤回已由远端接受的包。

## ArkUI-X 构建

跨平台构建使用外部 ACE，并按 Android 或 iOS 桥接目录检查目标。支持 APK、AAB、模拟器应用、设备应用和 Framework。构建服务解析编译诊断和产物位置。模拟器应用禁用签名，iOS 设备签名由 Xcode 工程及构建配置决定。跨平台目标不使用 HAP 签名流程。

同步项目时，有 `oh-package.json5` 的工程先安装 OHPM 依赖，Android 通过项目 Gradle wrapper 执行 `dependencies`，iOS 桥接目录存在 Podfile 时执行 `pod install`。在跨平台构建参数中可选填 `--flavor demo`。ACE 准备共享资源后，Gradle 按构建模式运行目标变体的 assemble 或 bundle 任务。存在多个匹配产物时需要指定唯一变体。

对 APK 或 AAB 启用签名时，配置 `ARKUIX_KEYSTORE` 为密钥库绝对路径，`ARKUIX_KEY_ALIAS` 为别名。通过宿主环境提供 `ARKUIX_STORE_PASS` 和 `ARKUIX_KEY_PASS`，避免将密码写入运行配置或命令行。APK 使用 Android SDK 的 apksigner，AAB 使用 JDK 的 jarsigner。验证签名通过后，将签名产物发布到同级 `signed/` 子目录，并保留原始产物。
