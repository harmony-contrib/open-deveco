# 模块文档：`open-deveco-desktop`（`crates/desktop`）

- **路径**：[../crates/desktop/](../crates/desktop/)
- **定位**：**Windows / Linux / macOS** 统一桌面宿主入口，负责实例化所有独立功能 Crate 并通过 `nsh-platform-gpui` 启动桌面窗口。
- **关键依赖**：`nsh-core`、`nsh-platform-gpui`、`log` 以及全部 `open-deveco-*` 业务 Crate。

---

## 1. 文件结构

| 文件 | 职责 |
| :--- | :--- |
| [../crates/desktop/src/main.rs](../crates/desktop/src/main.rs) | 装配 `AppServices`、初始化文件日志、处理 `--headless` 检测、注册 Linux 桌面图标并启动 `platform::run_app` |
| [../crates/desktop/build.rs](../crates/desktop/build.rs) | Windows MSVC 构建脚本：将 `../../assets/icon.ico` 写入 Win32 `RT_ICON` / `RT_GROUP_ICON`（ID=1）资源 |
| [../crates/desktop/nsh.json](../crates/desktop/nsh.json) | NSH 应用打包清单（`id: "com.opendeveco.desktop"`、`icon: "../../assets/icon.png"`） |

---

## 2. 宿主装配流程

1. `assemble_services()`：
   - 创建 `ProjectManager`，从 SQLite `settings` 读取 `log.level`（默认 `Error`），初始化 `open_deveco_log::init_global_logger`（若数据目录不可写则回退至系统临时目录）。
   - 创建 `DeviceManager` 并立即注入 SQLite 中已保存的 `ToolchainSettings`。
   - 实例化其余模块（包括 `ArkPreviewService`、`ArkProfilerService`、`LspManager`、`BuildRunner`、`DapManager`、`PtyTerminalManager` 及 `CangjieManager` / `RustOhosManager` / `CppNdkManager`）并打包为 `AppServices`。
2. `--headless` 模式：打印全部 12 个服务后端名称（`lsp`, `project`, `build`, `device`, `dap`, `preview`, `profiler`, `terminal`, `log`, `cj`, `rs`, `cpp`）后直接退出，供无图形环境冒烟检查。
3. 桌面图标绑定：
   - Linux 下启动 GUI 前调用 `ensure_linux_desktop_icon("com.opendeveco.desktop")`（仅 `#[cfg(target_os = "linux")]` 编译），将 `icon.png` / `icon.svg` 与 `.desktop` 写入 `$XDG_DATA_HOME`（默认 `~/.local/share/`），以匹配 Wayland `app_id` 与 X11 `StartupWMClass`。
4. 启动 `nsh_platform_gpui::run_app`，注入 `open_deveco_ui::LUCIDE_FONT` 与 `open_deveco_ui::App`。

---

## 3. 测试与运行命令

- 单元测试：`cargo test -p open-deveco-desktop -j 1`
- 构建二进制：`cargo build -p open-deveco-desktop -j 1`
- 无头检查：`./target/debug/open-deveco --headless`
- 图形启动：`./target/debug/open-deveco`
