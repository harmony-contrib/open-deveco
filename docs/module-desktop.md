# 模块文档：`open-deveco-desktop`（`crates/desktop`）

- **路径**：[../crates/desktop/](../crates/desktop/)
- **定位**：**Windows / Linux / macOS** 统一桌面宿主入口，负责实例化所有独立功能 Crate 并通过 `nsh-platform-gpui` 启动桌面窗口。
- **关键依赖**：`nsh-core`、`nsh-platform-gpui`、`log` 以及全部 `open-deveco-*` 业务 Crate。

---

## 1. 文件结构

| 文件 | 职责 |
| :--- | :--- |
| [../crates/desktop/src/main.rs](../crates/desktop/src/main.rs) | 装配 `AppServices`、初始化文件日志、处理 `--headless` 检测并启动 `platform::run_app` |
| [../crates/desktop/nsh.json](../crates/desktop/nsh.json) | NSH 应用打包清单（`id: "com.opendeveco.desktop"`、`appearance: "dark"` 及按平台声明的 `icon` 资源映射） |

---

## 2. 宿主装配流程与 NSH 应用图标

1. `assemble_services()`：
   - 创建 `ProjectManager`，从 SQLite `settings` 读取 `log.level`（默认 `Error`），初始化 `open_deveco_log::init_global_logger`（若数据目录不可写则回退至系统临时目录）。
   - 创建 `DeviceManager` 并立即注入 SQLite 中已保存的 `ToolchainSettings`。
   - 实例化其余模块（包括 `ArkPreviewService`、`ArkProfilerService`、`LspManager`、`BuildRunner`、`DapManager`、`PtyTerminalManager` 及 `CangjieManager` / `RustOhosManager` / `CppNdkManager`）并打包为 `AppServices`。
2. `--headless` 模式：打印全部 12 个服务后端名称（`lsp`, `project`, `build`, `device`, `dap`, `preview`, `profiler`, `terminal`, `log`, `cj`, `rs`, `cpp`）后直接退出，供无图形环境冒烟检查。
3. **NSH 应用图标机制**：
   - 应用安装/桌面启动/任务栏与 Dock 图标统一在 [../crates/desktop/nsh.json](../crates/desktop/nsh.json) 的 `"icon"` 字段声明（覆盖 `macos`、`windows`、`linux`、`ios`、`web` 以及 `android` / `harmonyos` 分层图标，全部指向 `assets/app-icon*.png` 1024×1024 资源），由 `nsh run` / `nsh package` 按目标平台自动生成 `.icns`、Win32 `.ico` / 嵌入资源、Linux `.desktop` 与各移动端图标资产，不再手工维护 PowerShell 脚本、`crates/desktop/build.rs` 或手写 `.desktop` 安装逻辑。
   - 欢迎页（36 px）与工作区顶栏（18 px）共用 [`controls::app_icon`](../crates/ui/src/controls.rs)，通过 `APP_ICON_SVG` 渲染与桌面图标同款的双色圆环和代码括号。[应用内 SVG](../assets/icon.svg) 省略阴影与 `<filter>`，保留小尺寸下的笔画清晰度。
4. 启动 `nsh_platform_gpui::run_app`，以 `open_deveco_ui::App` 为根组件。界面图标由 UI 层直接绘制，宿主无需注册图标字体。

---

## 3. 测试与运行命令

- 单元测试：`cargo test -p open-deveco-desktop -j 1`
- 构建二进制：`cargo build -p open-deveco-desktop -j 1`
- 无头检查：`./target/debug/open-deveco --headless`
- 图形启动：`./target/debug/open-deveco`
