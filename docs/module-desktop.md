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

[tools.rs](../crates/desktop/src/tools.rs) 实现 `core::plugin::ToolService`，将已授权的本地任务与 MCP 操作交给插件宿主，调试器交给 `DapManager`。桌面端在启动时读取用户配置目录下的 `open-deveco/plugin-tools.toml` 和 `open-deveco/plugin-sources.toml`。配置示例见[宿主文档](module-plugin.md)。注册表代号变化时重新校验调试会话并刷新语言服务。

工作区激活时，桌面端将已获权的 `run.task`、`test.runner` 和 `vcs.action` 加入工具列表。Wasm 动作通过 `PluginService` 调用。本机动作只使用用户配置的路径、参数与工作区。测试和变更报告由宿主统一校验，再通过 `ToolResult::Report` 交给工作台。调试适配器支持 launch 和 attach，插件权限失效后结束对应会话。

## 3. 语法工作进程和原生语言服务

`AppServices.syntax` 与 LSP 插件适配器共享[语法服务](module-syntax.md)。宿主在装配服务之前识别内部 `--syntax-worker` 参数，子进程只处理经过长度限制的语法请求。禁用、卸载或重新加载插件会清除对应缓存。`--headless` 显示内置语法数量。

在 IDE 旁放置 [arkts-lsp](arkts-server.md) 即可启用 OHOS OXC 与 tsrs。macOS 应用使用 `scripts/package-macos.sh` 一起打包和签名。开发时可以指定 `ARKTS_LSP_PATH` 和 `OXK_PATH` 绝对路径。桌面版也会探测程序目录和系统路径中的 `oxk`。

## 4. 测试与运行命令

- 单元测试：`cargo test -p open-deveco-desktop -j 1`
- 构建二进制：`cargo build -p open-deveco-desktop -j 1`
- 无头检查：`./target/debug/open-deveco --headless`
- 图形启动：`./target/debug/open-deveco`

## 插件 API 1.6

宿主装配语法树读取器和重构服务，通过 `Tools` 接入覆盖率，并将版本控制操作交由 [VCS 调度器](../crates/desktop/src/vcs.rs)。调度器核对工作区、授权代次及操作种类。读取 Git 数据需要显式配置和 `vcs.read`。用户确认后只执行预览时选中的操作。

### 多工程窗口

[桌面宿主](../crates/desktop/src/main.rs)在创建第一组服务后通过 `set_workspace_factory` 提供后续工程的服务工厂。各工程单独创建文件监听、语言服务、插件上下文、构建、调试和终端服务，复用应用日志与本地配置数据库。NSH 维护原生窗口的创建、聚焦与关闭，关闭最后一个窗口后结束桌面应用。
