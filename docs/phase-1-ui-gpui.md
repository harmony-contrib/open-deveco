# Phase 1：NSH UI 定型、GPUI 统一桌面宿主与多语言国际化

- **状态**：已完成
- **主要 Crate**：`crates/ui`、`crates/desktop`、`locales/`、`assets/`

---

## 1. 界面框架与跨平台方案

- **UI 层（[../crates/ui/](../crates/ui/)）**：基于 **NSH（`nsh-core` + `nsh-base` 0.10.0）** 编写，不直接依赖操作系统 API。
- **桌面宿主（[../crates/desktop/](../crates/desktop/)）**：统一基于 **`nsh-platform-gpui` 0.10.0**（`gpui-fast` 渲染后端），单一代码同时支持 **Windows / Linux (Wayland/X11) / macOS**，并为未来新增 `harmonyos` 宿主复用同一套 `crates/ui` 保留扩展位。
- **集成标题栏**：采用 `TitleBarStyle::Hidden` + `nsh_base::title_bar()`（欢迎页 34 px，工作区 40 px），解决 Linux Wayland 环境下双窗口或窗口控制按钮缺失问题，支持拖拽移动与原生最小化/最大化/关闭。

---

## 2. 已落地的界面能力

1. **主题与图标资产**：
   - [../crates/ui/src/theme.rs](../crates/ui/src/theme.rs)：明暗语义主题与图标颜色。
   - [界面图标](../crates/ui/src/icons.rs) 通过 `Lucide::Search` 等具名常量使用 SVG，颜色随主题变化。
   - [品牌资源](../assets/) 包含界面内标识 `icon.svg` 与按平台适配的 `app-icon*.svg` / `app-icon*.png`。
2. **欢迎启动页（[../crates/ui/src/welcome.rs](../crates/ui/src/welcome.rs)）**：
   - 包含 `项目 / 自定义 / 诊断 / 学习` 四个页签。
   - 支持最近打开项目检索、原生目录选择器导入工程、独立的 Git 克隆窗口和分步新建项目向导、各模块后端诊断展示，以及「自定义」页中的界面语言切换、日志记录等级切换与 SDK/工具链设置入口。
3. **DevEco 风格三栏工作区（[../crates/ui/src/workspace.rs](../crates/ui/src/workspace.rs)）**：
   - 标题栏集成可折叠菜单、工程与 Git 分支、模块与设备选择、同步、构建、运行、调试和检查。模块下拉菜单可切换 HAP/HSP。当前文件路径移至左下角。
   - [macOS 系统菜单](../crates/ui/src/app_menu.rs) 随欢迎页和工程切换。设置、设备管理、OHPM 索引与项目向导共用窗口标题栏，默认明暗外观跟随系统。
   - 左侧工具栏（`Project` 目录树、`Resource ($r)` 索引、`Structure` 文件大纲）。
   - 中间多标签代码编辑器（固定标签页、向右/向下拆分、路径复制、文件重命名、本地打开位置、`Ctrl+S` / `Ctrl+F4` 快捷键）。
   - 左侧工具条下半部分切换 `Build / Problems / HiLog / Profiler / Terminal` 等工具窗口。底部停靠区横跨三栏，下方是全局状态栏。
   - 右侧辅助栏（`Previewer / Inspector`），另有设备独立窗口入口与可停靠/独立切换的 OHPM 索引工具窗口。
4. **YAML 多语言支持（[../crates/ui/src/i18n.rs](../crates/ui/src/i18n.rs) + [../locales/](../locales/)）**：
   - 一语言一独立 YAML 文件：`zh-CN.yaml`（简体中文，默认）、`zh-TW.yaml`（繁體中文）、`en.yaml`（English）、`ru.yaml`（Русский），使用 `serde-saphyr` 解析并接入 NSH 响应式 `t!()`，支持运行时热切换与 SQLite 持久化。
5. **NSH 跨平台应用图标声明（[../crates/desktop/nsh.json](../crates/desktop/nsh.json)）**：
   - 统一在 `nsh.json` 的 `"icon"` 字段声明全平台 1024×1024 PNG 资产（`macos`、`windows`、`linux`、`ios`、`web`、`android` 与 `harmonyos` 前景/背景分层图标），由 `nsh run` / `nsh package` 按平台规范自动转换为 `.icns`、Win32 嵌入资源与 Linux `.desktop` 条目。
