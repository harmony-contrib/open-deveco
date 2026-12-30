# 模块文档：`open-deveco-desktop`（`crates/desktop`）

- **路径**：[../crates/desktop/](../crates/desktop/)
- **定位**：**Windows / Linux / macOS** 统一桌面宿主入口，负责实例化所有独立功能 Crate 并通过 `nsh-platform-gpui` 启动桌面窗口。
- **关键依赖**：`nsh-core`、`nsh-platform-gpui`、`log` 以及全部 `open-deveco-*` 业务 Crate。
- **渲染后端**：NSH 0.10.0 通过 `nsh-platform-gpui` 引入 `gpui-fast` 和 `gpui-fast-platform`，具体版本由工作区 `Cargo.lock` 锁定。

---

## 1. 文件结构

| 文件 | 职责 |
| :--- | :--- |
| [../crates/desktop/src/main.rs](../crates/desktop/src/main.rs) | 装配 `AppServices`、初始化文件日志、处理 `--headless` 检测并启动 `platform::run_app` |
| [../crates/desktop/nsh.json](../crates/desktop/nsh.json) | NSH 应用打包清单（`id: "com.opendeveco.desktop"`、`appearance: "system"` 跟随系统明暗偏好，按平台声明 `icon` 资源映射） |
| [../crates/desktop/src/perf_trace.rs](../crates/desktop/src/perf_trace.rs) | 仅 `perf-trace` 特性编译：按 `OPEN_DEVECO_FRAME_TRACE` 将 GPUI 前台日志的呈现、输入、跳帧与空闲事件写成 JSONL 原始时间戳 |
| [../crates/desktop/src/perf_report.rs](../crates/desktop/src/perf_report.rs) | `--perf-report` 解析 trace，按精确刷新周期统计帧间隔分位、漏帧、输入延迟与空闲无重绘校验 |

---

## 2. 宿主装配流程与 NSH 应用图标

1. `assemble_services()`：
   - 创建 `ProjectManager`，从 SQLite `settings` 读取 `log.level`（默认 `Error`），初始化 `open_deveco_log::init_global_logger`（若数据目录不可写则回退至系统临时目录）。
   - 创建 `DeviceManager` 并立即注入 SQLite 中已保存的 `ToolchainSettings`。通过 `DapManager::with_device` 将同一设备服务交给调试模块，用于附加进程和管理端口转发。桌面窗口退出时，先通过 `shutdown_device_sessions` 释放设备调试会话，再关闭托管的模拟器。
   - 实例化其余模块（包括 `ArkPreviewService`、`ArkProfilerService`、`LspManager`、`BuildRunner`、`DapManager`、`PtyTerminalManager` 及 `CangjieManager` / `RustOhosManager` / `CppNdkManager`）并打包为 `AppServices`。
   - [HypiumRunner](module-test.md) 与工作区共享构建、设备和调试服务，负责调度本地与设备测试。
2. `--headless` 模式：输出插件启用与安装数量、13 个服务后端名称（`lsp`, `project`, `tests`, `build`, `device`, `dap`, `preview`, `profiler`, `terminal`, `log`, `cj`, `rs`, `cpp`）后直接退出，供无图形环境冒烟检查。
3. **NSH 应用图标机制**：
   - 应用安装/桌面启动/任务栏与 Dock 图标统一在 [../crates/desktop/nsh.json](../crates/desktop/nsh.json) 的 `"icon"` 字段声明（覆盖 `macos`、`windows`、`linux`、`ios`、`web` 以及 `android` / `harmonyos` 分层图标，全部指向 `assets/app-icon*.png` 1024×1024 资源），由 `nsh run` / `nsh package` 按目标平台自动生成 `.icns`、Win32 `.ico` / 嵌入资源、Linux `.desktop` 与各移动端图标资产，不再手工维护 PowerShell 脚本、`crates/desktop/build.rs` 或手写 `.desktop` 安装逻辑。
   - 欢迎页（36 px）与工作区顶栏（18 px）共用 [`controls::app_icon`](../crates/ui/src/controls.rs)，通过 `APP_ICON_SVG` 渲染与桌面图标同款的双色圆环和代码括号。[应用内 SVG](../assets/icon.svg) 省略阴影与 `<filter>`，保留小尺寸下的笔画清晰度。
4. 启动 `nsh_platform_gpui::run_app`，以 `open_deveco_ui::App` 为根组件。界面图标由 UI 层直接绘制，宿主无需注册图标字体。事件循环退出时调用 `EmulatorService::shutdown`，回收本次启动的模拟器进程。

---

[plugins.rs](../crates/desktop/src/plugins.rs) 从用户应用数据目录加载[本地插件宿主](module-plugin.md)，同时嵌入 [ArkTS](../plugins/arkts/extension.toml)、[C/C++](../plugins/cpp/extension.toml)、[Rust](../plugins/rust/extension.toml) 和[仓颉](../plugins/cangjie/extension.toml) 清单。四项均可在设置中独立停用，用户包不能注册内置适配器。宿主通过弱引用连接只读语法树回调，启动有界事件队列，并将同一注册表注入 LSP 与 UI。宿主通过 `LspManager::with_toolchains` 复用注入 UI 的三种工具链实例。第三方语言服务器使用用户单独指定的绝对路径与参数。插件清单不能提供可执行路径。

[tools.rs](../crates/desktop/src/tools.rs) 实现 `core::plugin::ToolService`，将已授权的本地任务与 MCP 操作交给插件宿主，调试器交给 `DapManager`。桌面端读取用户配置目录下的 `open-deveco/plugin-tools.toml`、`open-deveco/language-servers.toml` 和 `open-deveco/plugin-sources.toml`；前两者通过 `notify` 监听，保存后热替换工具配置与语言服务连接，无需重启。配置示例见[宿主文档](module-plugin.md)。注册表代号变化或本地开发插件重新构建时，宿主自动重新载入并保留打开中的插件面板，同时重新校验调试会话并刷新语言服务。

工作区激活时，桌面端将已获权的 `run.task`、`test.runner` 和 `vcs.action` 加入工具列表。Wasm 动作通过 `PluginService` 调用。本机动作只使用用户配置的路径、参数与工作区。测试和变更报告由宿主统一校验，再通过 `ToolResult::Report` 交给工作台。调试适配器支持 launch 和 attach，插件权限失效后结束对应会话。

设置 `OPEN_DEVECO_AGC_CLI` 可选择实现[签名适配协议](module-build.md#调试签名适配协议)的本机程序。宿主仅加载显式指定的绝对路径。认证由外部程序完成，未配置时仍可使用本地签名。

## 3. 语法工作进程和原生语言服务

`AppServices.syntax` 与 LSP 插件适配器共享[语法服务](module-syntax.md)。宿主在装配服务之前识别内部 `--syntax-worker` 参数，子进程只处理经过长度限制的语法请求。禁用、卸载或重新加载插件会清除对应缓存。`--headless` 显示内置语法数量。

在 IDE 旁放置 [arkts-lsp](arkts-server.md) 即可启用 OHOS OXC 与 tsrs。macOS 应用使用 `scripts/package-macos.sh` 一起打包和签名。开发时可以指定 `ARKTS_LSP_PATH` 和 `OXK_PATH` 绝对路径。桌面版也会探测程序目录和系统路径中的 `oxk`。

## 4. 测试与运行命令

- 单元测试：`cargo test -p open-deveco-desktop`
- 构建二进制：`cargo build -p open-deveco-desktop`
- 无头检查：`./target/debug/open-deveco --headless`
- 图形启动：`./target/debug/open-deveco`

## 桌面端 120 FPS 真窗口性能验收

目标是在系统报告 120 Hz 刷新且前台窗口需要连续更新时，每次刷新呈现一次新画面，同时保持静止工作台按需绘制。该验收机制由桌面宿主的可选 `perf-trace` 构建特性、GPUI 前台日志原始事件采集、`--perf-report` 离线统计和 `scripts/perf/acceptance.py` 固定场景脚本组成；不包含任何固定的 60 FPS 假设，也不在仓库文档中保存某次本机测量结果。

### 构建与采集

```bash
# 仅验收构建启用 GPUI 呈现/输入日志，默认 Release 构建不受影响
cargo build --release -p open-deveco-desktop --features perf-trace

# 生成可复现的大工程（默认 2000 个树/搜索文件与 5000 行编辑文件；可按需提高 --files）
python3 scripts/perf/acceptance.py fixture /tmp/open-deveco-perf-fixture --files 10000

# 启动固定时长场景并自动输出聚合报告
python3 scripts/perf/acceptance.py launch \
  --project /tmp/open-deveco-perf-fixture \
  --trace /tmp/open-deveco-perf-trace.jsonl \
  --phases /tmp/open-deveco-perf-phases.json
```

- 采集必须使用 Release 构建、可见且已聚焦的窗口，在真实 120 Hz 显示器上执行；记录系统实际刷新率、缩放、窗口像素尺寸与电源/热状态（报告的 `capture` 与 `refresh` 字段来自平台回报）。若显示器低于 120 Hz、窗口失焦或处于低电量/热节流，报告必须如实标注该边界，不能把其它刷新率下的数据当作 120 Hz 已验证。
- 打开工程后如出现首次信任提示，先信任该 fixture 工程；等待初始同步与后台查询结束后再进入固定场景。`NSH_FPS=1` 由脚本自动设置，如需交叉核对 `nsh::fps` 日志行，先在「设置 → 日志」开启 Info 级别；`nsh::fps` 统计 surface 绘制间隔、tick 与 paint，而原始 trace 记录 GPUI 平台提交完成时间，两者应分开报告。
- 脚本只生成并操作仓库外的临时工程与 trace；每次重复测量使用新的 trace 文件。`--files 50000` 可用于 #946 的大路径搜索场景，`--files 10000` 覆盖 #945 的万文件枚举规模。

### 固定操作序列

场景按固定阶段和时长执行，热身后再开始分段计时；各阶段由脚本记录 epoch 毫秒边界并写入 phases 文件：

| 阶段 | 时长 | 操作 |
| :--- | ---: | :--- |
| `idle-before` | 2 s | 暂停操作，验证静止时无持续重绘 |
| `editor-scroll` | 6 s | 在 `EditorLarge.ets` 中连续滚动 |
| `tree-scroll` | 6 s | 连续滚动项目树 |
| `splitter-drag` | 6 s | 连续拖动工作区分隔条 |
| `discrete-input` | 4 s | 在 `EditorLarge.ets` 中分段输入并退格单个字符，再点击项目树目录行，采集离散按键/点击到首个可见反馈的延迟 |
| `editor-scroll-file-change` | 8 s | 连续滚动编辑器的同时，脚本每 250 ms 改写已索引的 `RefreshTarget.ets`（覆盖 #945 单文件变更路径） |
| `search-files` | 8 s | 在 Search Everywhere 的 Files 页快速输入/退格、滚动结果并让最新查询稳定（覆盖 #946 的合并调度与结果刷新） |
| `search-close` | 1 s | 按 `Esc` 关闭 Search Everywhere，避免输入框光标闪烁干扰空闲校验 |
| `idle-after` | 2 s | 暂停操作，再次验证空闲无重绘 |

### 报告指标与判定口径

`OPEN_DEVECO_FRAME_TRACE` 写入 JSONL 原始时间戳：每帧的首次失效、平台帧信号、draw 起止、present 起止、平台刷新周期与绘制阶段；每次输入的开始/结束时间与是否引起失效；跳帧回调原因（如失焦、低电量、热节流、动画限速）；空闲边界、电源转换与日志不连续标记。所有时间均为相对采集起点的单调纳秒，`meta` 记录 epoch 毫秒、平台刷新周期、窗口尺寸/缩放/聚焦状态与电源模式，用于与 phases 文件对齐。

```bash
# 也可对已有 trace 单独统计，或输出 JSON
./target/release/open-deveco --perf-report /tmp/open-deveco-perf-trace.jsonl \
  --phases /tmp/open-deveco-perf-phases.json
./target/release/open-deveco --perf-report /tmp/open-deveco-perf-trace.jsonl --json
```

- **实际呈现帧率**：以 GPUI 平台提交返回的 `present_end_ns` 作为呈现时刻，按阶段内首末呈现时间跨度计算 `(帧数 - 1) / 跨度`，并与阶段平均帧数分开报告。
- **帧间隔**：连续两个呈现时刻之差，按最近秩定义输出 P50 / P95 / P99、最小、最大与均值。
- **错过的刷新次数与最长连续漏帧**：逐区间使用平台回报的精确 `refresh_ns`（平台缺失时才使用显式 `--refresh-ns` 或 `--refresh-hz`），按 `round(dt / refresh_ns) - 1` 计算错过的刷新时点；累计值为错过的刷新总数，单区间最大值为最长连续漏帧。使用精确报告周期而不是四舍五入的 8.33 ms 作为阈值；没有可用刷新周期的区间单独计数，不伪造漏帧结论。原始时间戳保留后可按实际刷新时点复核。
- **输入到首个可见反馈**：对每个 `caused_invalidation` 的输入，取输入结束后第一个呈现完成不早于该输入结束时刻的帧，分别统计输入开始到反馈、派发结束到反馈的延迟分布；非失效输入（如纯移动）不混入。阶段内最后一次失效输入到该阶段最后一帧的间隔作为最新结果到达时间参考，前提是该阶段以搜索等最新结果刷新收尾且空闲校验未发现额外重绘。
- **空闲无重绘**：名称以 `idle` 开头的阶段必须没有呈现帧；报告给出 `PASS` / `FAIL` 或 `NOT VERIFIED`（未提供 idle 阶段）。空闲阶段如出现帧，应结合输入事件与跳帧原因区分应用定时重绘和系统限频。
- **采集完整性**：`discontinuities` 非零表示事件环被覆盖、trace 不完整，应缩短阶段或重新采集；跳帧原因分布用于区分失焦/系统限频/热节流与应用本身阻塞，避免把窗口失焦计入 120 Hz 结论。

### 无头测试与验证边界

- 无头测试不测量真实呈现时间，而是确定性验证任务调度、失效范围与空闲不重绘：`crates/ui/src/workspace/perf_tests.rs` 覆盖编辑器和项目树连续滚动、分隔条拖动、滚动期间单文件变更不触发全量枚举，以及仅周期定时器运行时工作台不产生提交；`crates/ui/src/plugins/search.rs` 的大文件搜索测试覆盖快速输入合并、最新查询发布、分页与结果滚动。运行入口为 `cargo test -p open-deveco-ui -- --test-threads=1`。
- 报告的 present 时刻来自 GPUI 平台的提交完成回调，不等同于显示器扫描输出完成；需要硬件级核对时结合 `NSH_FPS=1` 的 `nsh::fps` 统计或平台呈现工具。任何自动化环境如果无法提供真实 120 Hz 聚焦窗口，只能运行无头测试和报告构建/统计逻辑，真实 120 Hz 呈现数据必须标注为未验证，不得用隔离微基准或帧间隔推算替代。

## 插件 API 1.6

宿主装配语法树读取器和重构服务，通过 `Tools` 接入覆盖率，并将版本控制操作交由 [VCS 调度器](../crates/desktop/src/vcs.rs)。调度器核对工作区、授权代次及操作种类。读取 Git 数据需要显式配置和 `vcs.read`。用户确认后只执行预览时选中的操作。

## 多工程窗口

[桌面宿主](../crates/desktop/src/main.rs)在创建第一组服务后通过 `set_workspace_factory` 提供后续工程的服务工厂。各工程单独创建文件监听、语言服务、插件上下文、构建、调试和终端服务，复用应用日志与本地配置数据库。NSH 维护原生窗口的创建、聚焦与关闭，关闭最后一个窗口后结束桌面应用。

## 桌面安装包

[发布工作流](../.github/workflows/release.yml) 在各目标平台原生构建。修改打包流程的 PR 和手动触发只生成工作流产物。推送形如 `v1.2.3` 或 `v1.2.3-rc.1` 的版本标签时，发布任务会核对四种架构组合的九个文件，再用 `gh release create` 将它们和 `SHA256SUMS.txt` 发布到对应标签。只有发布任务有仓库内容写权限。

[打包入口](../scripts/release/package.py) 使用 Python 3.11 以上版本，读取 [nsh.json](../crates/desktop/nsh.json) 和 Cargo 发行目录。设置 `RELEASE_TAG` 可指定版本，未设置时采用桌面清单中的版本。准备好[本机工具链](../.github/actions/setup-desktop/action.yml)后，从仓库根目录执行以下命令。Windows 的 shell 脚本使用 Git Bash。

```bash
cargo build --release --locked -p open-deveco-desktop
scripts/build-arkts-lsp.sh --profile release
python3 scripts/release/package.py
```

- 标签发布和手动打包会同时生成 macOS ARM64 与 Intel 应用。PR 的 macOS 打包检查仅在 ARM64 上执行。两种架构均使用系统的 `iconutil`、`codesign`、`ditto` 和 `hdiutil` 生成应用归档与 DMG。默认采用临时签名。标签工作流可从 `MACOS_CERTIFICATE` 与 `MACOS_CERTIFICATE_PASSWORD` 导入 Developer ID Application 身份。签名不包含 Apple 公证。
- Windows x64 需要 WiX Toolset 3.14，`WIX` 指向其安装根目录。安装包与便携 ZIP 使用同一份文件。设置 `WINDOWS_CERTIFICATE` 与 `WINDOWS_CERTIFICATE_PASSWORD` 后，标签工作流对两个程序及 MSI 执行 Authenticode 签名。未配置时产物不带发行者签名。
- 两个平台的证书均以 Base64 编码的 PKCS#12 存入 GitHub Actions Secrets，密码单独保存。手动运行和 PR 不读取签名凭据。
- Linux x86_64 使用 `dpkg-deb`、AppImage 工具和固定版本的运行时。将[工作流](../.github/workflows/release.yml)中指定的两个 AppImage 文件放在 `RUNNER_TEMP` 指向的目录中并校验其摘要。便携包仍需要系统的图形库，AppImage 直接挂载还需要 FUSE。

打包时从[语言服务构建脚本](../scripts/build-arkts-lsp.sh)输出目录读取宿主、语言服务和许可证。每个包附带根目录的 `LICENSE`、`README.md`、`locales/` 和 ArkTS 查询许可。使用 `python3 -m unittest discover -s scripts/release` 检查归档布局、清单完整性和安装器条目。将四个目标的产物汇集到 `dist/` 后可运行 `python3 scripts/release/checksums.py` 生成校验清单。

## [MCP 服务端](module-mcp.md)

桌面入口通过 `set_mcp_factory` 注入工作区级服务工厂。使用 `open-deveco --mcp-stdio <workspace>` 时宿主启动独立协议进程，跳过桌面窗口。

## 云开发适配器

桌面宿主从 `OPEN_DEVECO_AGC_CLI` 读取用户配置的绝对可执行文件路径。仅使用可信的外部程序，配置后重新启动 IDE。未配置时仍可生成端云工程并在本机运行 Node.js。远程操作及凭据保管约定见[构建服务](module-build.md#agc-云服务适配器)。

## 预览调试装配

宿主将同一份 `DapService` 注入 `ArkPreviewService::with_debugger` 和调试工具窗口。预览器管理进程生命周期，调试服务管理 Ark CDP 连接，两个功能模块通过 [core 契约](module-core.md) 协作。

## IDE 更新、内存提醒与异常退出

在「设置 → 外观与行为 → 系统设置 → 更新」选择正式版或预览版通道。自动检查默认关闭。启用后，桌面宿主首次打开窗口时查询 GitHub Releases，后续工程窗口复用同一宿主。手动检查可从「帮助 → 检查更新」或 macOS 应用菜单打开。设置页的手动检查使用当前草稿中的通道和 HTTP 代理，保存后才用于下次启动。

检查使用最近一百条发布记录，跳过草稿和无法解析为语义版本的标签。正式版还排除预发布标记和带预发布后缀的版本。检查只展示版本和更新说明，下载按钮打开对应的发布页。忽略一个版本后，自动检查仍会提示之后的新版本。手动检查可以重新查看被忽略的版本。启动时网络不可用会记入本地日志。

桌面宿主通过 `AppMaintenanceService::memory_sampling` 声明支持内存采样，窗口挂载后启动采样器。「系统设置」可启用状态栏内存显示并设置提醒阈值。桌面端读取当前进程的驻留内存，Windows 使用工作集。超过阈值时可关闭大型面板或重启 IDE。选择停用可关闭提醒。未注入维护服务的嵌入宿主不提供该监控，设置页会说明宿主缺少采样能力，且不会覆盖已保存的内存配置。

在 macOS 上，「帮助 → 捕获内存快照」经确认后使用系统的 `/usr/bin/leaks --noContent` 采集 IDE 进程的内存图。该选项省略分配内容描述，文件仍可能含有路径和符号等敏感信息。每次采集在日志目录下创建独立的私有子目录，成功后可在访达中定位 `Open-DevEco.memgraph`。快照不会自动上传或随诊断包导出。取消或超时后清理本次临时文件。

桌面进程的 panic hook 在日志目录写入经过筛选的报告。正常退出会清除已处理的 panic 标记。下次启动如发现遗留标记，会提示打开本地报告或预览问题草稿。打开 GitHub 草稿前先确认版本及平台信息，日志和报告由用户自行决定是否分享。

## 命令行与窗口恢复

使用 `open-deveco [--] [工程目录 | 文件[:行号]]...` 打开一个或多个工程和文件，行号从 1 开始。已有实例时，同一配置目录下的后续请求会转交给该实例。支持 `--help` 和 `--version`。桌面安装包提供 ArkTS、TypeScript、JavaScript、JSON 和 JSON5 文件的打开方式。

在欢迎页启用重新打开上次项目后，不带路径启动时按窗口恢复仍存在的工程目录。设置中的外部终端可填写可执行文件的绝对路径，macOS 还可指定应用包。留空使用系统默认终端。

## 鸿蒙宿主与远程开发

使用 `open-deveco --companion [端口]` 在交互终端以前台方式运行单次配对节点。仅绑定本机回环地址，复用桌面服务和已配置工具链。 连接过程和适用范围见[远程开发节点](module-companion.md)。
