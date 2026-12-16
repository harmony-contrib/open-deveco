# Phase 1：NSH UI 定型、GPUI 统一桌面宿主与多语言国际化

- **状态**：已完成
- **主要 Crate**：`crates/ui`、`crates/desktop`、`locales/`、`assets/`

---

## 1. 界面框架与跨平台方案

- **UI 层（[../crates/ui/](../crates/ui/)）**：基于 **NSH（`nsh-core` + `nsh-base` 0.9.0）** 编写，不直接依赖操作系统 API。
- **桌面宿主（[../crates/desktop/](../crates/desktop/)）**：统一基于 **`nsh-platform-gpui` 0.9.0**（`gpui-fast` 渲染后端），单一代码同时支持 **Windows / Linux (Wayland/X11) / macOS**，并为未来新增 `harmonyos` 宿主复用同一套 `crates/ui` 保留扩展位。
- **集成标题栏**：采用 `TitleBarStyle::Hidden` + `nsh_base::title_bar()`（34px 高度），解决 Linux Wayland 环境下双窗口或窗口控制按钮缺失问题，支持拖拽移动与原生最小化/最大化/关闭。

---

## 2. 已落地的界面能力

1. **主题与图标资产**：
   - [../crates/ui/src/theme.rs](../crates/ui/src/theme.rs)：DevEco 4.1 Classic（Darcula）暗色语义主题 Token。
   - [../assets/](../assets/)：内嵌 `lucide.woff2` 矢量图标字体与 Open-DevEco 品牌图标（`icon.svg`、`icon.png`、`icon.ico`）。
2. **欢迎启动页（[../crates/ui/src/welcome.rs](../crates/ui/src/welcome.rs)）**：
   - 包含 `项目 / 自定义 / 诊断 / 学习` 四个页签。
   - 支持最近打开项目检索、原生目录选择器导入工程、克隆仓库占位入口、各模块后端诊断展示，以及「自定义」页中的界面语言切换、日志记录等级切换与 SDK/工具链设置入口。
3. **DevEco 4.1 经典三栏工作区（[../crates/ui/src/workspace.rs](../crates/ui/src/workspace.rs)）**：
   - 顶部集成菜单标题栏（文件/视图/代码/构建/运行/工具/帮助）+ 面包屑与运行配置栏（Module/Target 切换、产物类型 HAP/HSP/APP 切换、设备选择与 Sync/Build/Run/Debug/Lint 按钮）。
   - 左侧工具栏（`Project` 目录树、`Resource ($r)` 索引、`Structure` 文件大纲）。
   - 中间多标签代码编辑器（固定标签页、向右/向下拆分、路径复制、文件重命名、本地打开位置、`Ctrl+S` / `Ctrl+F4` 快捷键）。
   - 底部可折叠工具区（`Build / Problems / HiLog / Terminal`）与底部快捷切换条、全局状态栏。
   - 右侧辅助栏（`Previewer / Inspector / Profiler / Device`）。
4. **YAML 多语言支持（[../crates/ui/src/i18n.rs](../crates/ui/src/i18n.rs) + [../locales/](../locales/)）**：
   - 一语言一独立 YAML 文件：`zh-CN.yaml`（简体中文，默认）、`zh-TW.yaml`（繁體中文）、`en.yaml`（English）、`ru.yaml`（Русский），使用 `serde-saphyr` 解析并接入 NSH 响应式 `t!()`，支持运行时热切换与 SQLite 持久化。
5. **三端应用图标绑定（[../crates/desktop/](../crates/desktop/)）**：
   - Windows：通过 [../crates/desktop/build.rs](../crates/desktop/build.rs) 嵌入 `assets/icon.ico` 到 Win32 `RT_GROUP_ICON`。
   - Linux：在 [../crates/desktop/src/main.rs](../crates/desktop/src/main.rs) 启动时自动写入匹配 `app_id`（`com.opendeveco.desktop`）的 `.desktop` 与 `hicolor` 图标。
   - macOS / NSH 打包：配置 [../crates/desktop/nsh.json](../crates/desktop/nsh.json)。
