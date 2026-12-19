# 模块文档：`open-deveco-desktop`（`crates/desktop`）

- **路径**：[../crates/desktop/](../crates/desktop/)
- **定位**：**Windows / Linux / macOS** 统一桌面宿主入口，负责实例化所有独立功能 Crate 并通过 `nsh-platform-gpui` 启动桌面窗口。
- **关键依赖**：`nsh-core`、`nsh-platform-gpui`、`log` 以及全部 `open-deveco-*` 业务 Crate。
- **渲染后端**：NSH 0.10.0 通过 `nsh-platform-gpui` 引入 `gpui-fast` 和 `gpui-fast-platform`，具体版本由工作区 `Cargo.lock` 锁定。

---

## 1. 文件结构

| 文件 | 职责 |
| :--- | :--- |
| [../crates/desktop/src/main.rs](../crates/desktop/src/main.rs) | 装配 `AppServices`、初始化文件日志、安装 panic hook、处理 `--headless` 检测并启动 `platform::run_app` |
| [../crates/desktop/src/maintenance.rs](../crates/desktop/src/maintenance.rs) | `AppMaintenanceService` 实现：GitHub Releases 更新检查（Stable/Preview）、诊断包导出、崩溃报告、插件诊断与内存占用 |
| [../crates/desktop/nsh.json](../crates/desktop/nsh.json) | NSH 应用打包清单（`id: "com.opendeveco.desktop"`、`appearance: "system"` 跟随系统明暗偏好，按平台声明 `icon` 资源映射） |

---

## 2. 宿主装配流程与 NSH 应用图标

1. `assemble_services()`：
   - 创建 `ProjectManager`，从 SQLite `settings` 读取 `log.level`（默认 `Error`），初始化 `open_deveco_log::init_global_logger`（若数据目录不可写则回退至系统临时目录）。
   - 创建 `DeviceManager` 并立即注入 SQLite 中已保存的 `ToolchainSettings`。通过 `DapManager::with_device` 将同一设备服务交给调试模块，用于附加进程和管理端口转发。桌面窗口退出时，先通过 `shutdown_device_sessions` 释放设备调试会话，再关闭托管的模拟器。
   - 实例化其余模块（包括 `ArkPreviewService`、`ArkProfilerService`、`LspManager`、`BuildRunner`、`DapManager`、`PtyTerminalManager` 及 `CangjieManager` / `RustOhosManager` / `CppNdkManager`）并打包为 `AppServices`。
   - [HypiumRunner](module-test.md) 与工作区共享构建、设备和调试服务，负责调度本地与设备测试。
2. `--headless` 模式：输出插件启用与安装数量、13 个服务后端名称（`lsp`, `project`, `tests`, `build`, `device`, `dap`, `preview`, `profiler`, `terminal`, `log`, `cj`, `rs`, `cpp`）以及维护服务名称后直接退出，供无图形环境冒烟检查。
3. **NSH 应用图标机制**：
   - 应用安装/桌面启动/任务栏与 Dock 图标统一在 [../crates/desktop/nsh.json](../crates/desktop/nsh.json) 的 `"icon"` 字段声明（覆盖 `macos`、`windows`、`linux`、`ios`、`web` 以及 `android` / `harmonyos` 分层图标，全部指向 `assets/app-icon*.png` 1024×1024 资源），由 `nsh run` / `nsh package` 按目标平台自动生成 `.icns`、Win32 `.ico` / 嵌入资源、Linux `.desktop` 与各移动端图标资产，不再手工维护 PowerShell 脚本、`crates/desktop/build.rs` 或手写 `.desktop` 安装逻辑。
   - 欢迎页（36 px）与工作区顶栏（18 px）共用 [`controls::app_icon`](../crates/ui/src/controls.rs)，通过 `APP_ICON_SVG` 渲染与桌面图标同款的双色圆环和代码括号。[应用内 SVG](../assets/icon.svg) 省略阴影与 `<filter>`，保留小尺寸下的笔画清晰度。
4. 启动 `nsh_platform_gpui::run_app`，以 `open_deveco_ui::App` 为根组件。界面图标由 UI 层直接绘制，宿主无需注册图标字体。事件循环退出时调用 `EmulatorService::shutdown`，回收本次启动的模拟器进程。

---

[plugins.rs](../crates/desktop/src/plugins.rs) 从用户应用数据目录加载[本地插件宿主](module-plugin.md)，同时嵌入 [ArkTS](../plugins/arkts/extension.toml)、[C/C++](../plugins/cpp/extension.toml)、[Rust](../plugins/rust/extension.toml) 和[仓颉](../plugins/cangjie/extension.toml) 清单。四项均可在设置中独立停用，用户包不能注册内置适配器。宿主通过弱引用连接只读语法树回调，启动有界事件队列，并将同一注册表注入 LSP 与 UI。宿主通过 `LspManager::with_toolchains` 复用注入 UI 的三种工具链实例。第三方语言服务器使用用户单独指定的绝对路径与参数。插件清单不能提供可执行路径。

[tools.rs](../crates/desktop/src/tools.rs) 实现 `core::plugin::ToolService`，将已授权的本地任务与 MCP 操作交给插件宿主，调试器交给 `DapManager`。桌面端在启动时读取用户配置目录下的 `open-deveco/plugin-tools.toml` 和 `open-deveco/plugin-sources.toml`。配置示例见[宿主文档](module-plugin.md)。注册表代号变化时重新校验调试会话并刷新语言服务。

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

## 自身运维与更新

`maintenance.rs` 实现 `core::AppMaintenanceService`，由 `crates/desktop` 注入并在 `AppServices.maintenance` 中提供：

- **更新检查**：UI 启动时在 `auto_check` 开启的情况下经 `AppMaintenanceService` 发起一次异步检查（`--headless` 不启动窗口，因此不发起）；读取 `OPEN_DEVECO_UPDATE_URL`（默认 `harmony-contrib/open-deveco` 的 GitHub Releases），按 Stable/Preview 通道与语义化版本选择较新的正式或预发布版本，支持忽略某个版本。只提示并打开下载页，不替换二进制。离线错误静默记录日志。HTTP 代理取自 `IdePreferences.http_proxy`。
- **诊断包导出**：通过 `open-deveco-log` 的 `export_bundle` 生成 ZIP，仅含 `manifest.json`（应用版本、操作系统、已启用插件清单）与经脱敏的日志文件；脱敏替换用户主目录与常见令牌字段，排除工程源码。导出文件经临时文件原子写入。
- **崩溃报告**：启动时安装 panic hook，将脱敏后的崩溃信息写入日志目录 `crash-report.json`；下次启动读取该文件，由 UI 顶部提示异常退出，用户可跳转报告问题或关闭。
- **插件诊断**：`PluginService::diagnostics()` 返回各插件的加载耗时、最近错误、超时与陷阱计数（计数随本次运行重置），宿主合并为 `PluginDiagnosticEntry`。
- **内存提示**：Linux 读取 `/proc/self/status` 的 `VmRSS` 与 `/proc/meminfo`，其他平台返回 `None`；状态栏开关仅影响显示。

维护设置保存在用户配置目录的 `maintenance.json`（自动检查、通道、忽略版本、内存显示）。