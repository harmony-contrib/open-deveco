# 模块文档：`open-deveco-ui`（`crates/ui`）

- **路径**：[../crates/ui/](../crates/ui/)
- **定位**：基于 **NSH（`nsh-core` + `nsh-base` 0.9.0）** 的平台无关 IDE 界面层，严禁直接启动子进程、解析底层 AST 或绑定特定 OS 渲染后端。
- **关键依赖**：`open-deveco-core`、`nsh-core`、`nsh-base`、`serde-saphyr`、`serde_json`、`log`（开发测试依赖 `nsh-engine`、`nsh-testing`）。

---

## 1. 文件结构

| 文件 | 职责 |
| :--- | :--- |
| [../crates/ui/src/lib.rs](../crates/ui/src/lib.rs) | NSH `App()` 根组件、`desktop_window`（`QuitMode::LastWindowClosed` / `TitleBarStyle::Hidden` / `min_size`）属性设置、主题/ArkTS 语言高亮/i18n 初始化、欢迎页与全局弹窗挂载及无头 UI 测试 |
| [../crates/ui/src/highlighter.rs](../crates/ui/src/highlighter.rs) | `ArkTsHighlighter` 增量行级高亮器（通过 `register_language` / `register_highlighter` 覆盖 `import`/`from`/`as`、包名字符串、装饰器与 ArkTS 类型关键字） |
| [../crates/ui/src/store/](../crates/ui/src/store/mod.rs) | `IdeState` 全局响应式信号仓库，按域拆分为 `project` / `editor` / `build` / `device` / `debug` / `lsp` / `ohpm` / `settings`（含搜索页签、Git 分支、光标位置、预览版本、本地历史保存、OHPM 分作用域与私服地址持久化），由 `mod.rs` 统一 `pub use` 导出 |
| [../crates/ui/src/services.rs](../crates/ui/src/services.rs) | `set_app_services` / `app_services` 注入点、`WorkspaceShellState` 与无头默认 `FallbackStub` |
| [../crates/ui/src/welcome.rs](../crates/ui/src/welcome.rs) | 欢迎启动页（`项目 / 自定义 / 诊断 / 学习`、新建/打开/克隆工程入口、最近项目搜索与移除、语言与日志等级卡片） |
| [../crates/ui/src/workspace.rs](../crates/ui/src/workspace.rs) | DevEco 4.1 三栏工作区骨架装配（菜单标题栏、配置条、左/右工具条、底栏容器、状态栏 Git 分支/光标/诊断计数及弹窗挂载） |
| [../crates/ui/src/panels/](../crates/ui/src/panels/mod.rs) | 工作区停靠功能面板（`project_tree`、`resource_index`、`structure_outline`、`search`、`build_logs`、`problems`、`hilog`、`debug`、`terminal`、`references`、`previewer`、`inspector`、`profiler`） |
| [../crates/ui/src/editor/](../crates/ui/src/editor/mod.rs) | 多标签主/分屏代码编辑器（`pane.rs`，绑定 LSP 诊断、补全、Hover、定义跳转、折叠范围、光标行列同步、Code Action 请求、Signature Help 浮层与断点装饰）与标签右键菜单（`tab_menu.rs`） |
| [../crates/ui/src/modals/](../crates/ui/src/modals/mod.rs) | 模态弹窗（`entry.rs`：文件重命名/新建/删除确认；`lsp.rs`：符号重命名、Code Actions 菜单与工作区符号跳转；`dialogs.rs`：多模板新建项目、Git 仓库克隆、本地历史 Diff 恢复、Git 历史差异与回滚） |
| [../crates/ui/src/windows/](../crates/ui/src/windows/mod.rs) | 独立工具窗口宿主（`ohpm.rs` 分作用域依赖/手动添加/过滤/分页管理、`device.rs` 设备与 HiLog 调度、`settings.rs` 原生路径选择与实时路径校验） |
| [../crates/ui/src/controls.rs](../crates/ui/src/controls.rs) | 复用 NSH 基础控件封装（按钮、标签、图标按钮、下拉菜单、右键上下文菜单） |
| [../crates/ui/src/theme.rs](../crates/ui/src/theme.rs) | DevEco 暗色语义主题 Token（`apply_ide_theme`） |
| [../crates/ui/build.rs](../crates/ui/build.rs) | 从锁定的 Lucide SVG 图集生成具名常量，输出到 Cargo 的 `OUT_DIR` |
| [../crates/ui/src/icons.rs](../crates/ui/src/icons.rs) | 定义 `Lucide` 图标类型，支持响应式切换并内嵌品牌标识 `assets/icon.svg` |
| [../crates/ui/src/i18n.rs](../crates/ui/src/i18n.rs) | 多语言 YAML 加载器（[../locales/](../locales/) 下 `zh-CN.yaml` / `zh-TW.yaml` / `en.yaml` / `ru.yaml`）与响应式 `tr` / `tr_string` |

---

## 2. 协作者开发指南

1. **NSH 响应式规则**：
   - 组件与 `each()` 闭包只执行一次；凡需随语言、主题或状态热更新的文本、颜色、可见性，必须传响应式闭包（如 `tr("key")` 或 `move || ...`），不要传一次性静态 `&str`。
   - 凡调用 `global::<IdeState>()` 或 `nsh_core::t!()` 均只能在 UI 线程上进行；后台线程结果请通过 `mpsc` + `set_interval`（如 `store::poll_runtime_streams`）回到 UI 线程更新状态。
2. **新增界面文案**：
   - 必须同步添加到 [../locales/zh-CN.yaml](../locales/zh-CN.yaml)、[../locales/zh-TW.yaml](../locales/zh-TW.yaml)、[../locales/en.yaml](../locales/en.yaml)、[../locales/ru.yaml](../locales/ru.yaml) 4 份文件。
   - `i18n::tests::all_four_locale_yaml_files_parse_with_matching_keys` 会校验四语种键名完全对齐。
3. **测试命令**：`cargo test -p open-deveco-ui -j 1`（包含无头界面、4 语种实时切换与独立设置窗口测试）。
4. **LSP 深度交互入口**：`Code` 菜单与快捷键提供查找引用（`Shift+F12`，结果进入底部 `References` 面板）、符号重命名（`F2`，弹窗输入后多文件安全应用 `WorkspaceEdit` 并写入本地历史快照）、Code Actions（编辑器 `Mod+.` 或菜单）、Signature Help（输入 `(` / `,` 自动浮层）与工作区符号跳转（`Ctrl+Shift+O`）；资源索引在工程打开与工作区刷新时通过 `LspService::update_resource_index` 同步给 LSP。
