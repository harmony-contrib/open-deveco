# Phase 4：多语言 LSP、Lint 与格式化

- **状态**：已完成
- **主要 Crate**：`crates/lsp`、`crates/core`、`crates/ui`、`locales/*.yaml`

---

## 1. 链路概览

Phase 4 为中间 `Editor` 构建了毫秒级本地分析与可选外部 LSP Sidecar 联动的全链路代码智能：

```text
Editor (crates/ui/src/workspace.rs)
   ├─► 文本输入 / 切换标签 ──► LspService::open_document / change_document / lint_document
   │                              ├─ 第一层：oxc_parser + ArkTS Rules + json5 Schema ──► 编辑器行内波浪线 & Problems 面板
   │                              └─ 第二层：Stdio JSON-RPC 2.0 (LspClient) ──► @arkts/language-server / clangd
   ├─► 输入触发 (`.` `@` `$` `"` `:`) ──► LspService::complete ──► present_completions 补全弹窗
   ├─► 鼠标悬浮 ──► LspService::hover ──► 状态栏语义与诊断提示
   ├─► F12 / Ctrl+Click (Ctrl+Hover 下划线) ──► LspService::goto_definition ──► present_definition_link / 光标跳转
   └─► Code -> 格式化代码 (Ctrl+Alt+L) ──► LspService::format_document ──► oxc_codegen / JSON5 美化
```

---

## 2. 关键实现细节

1. **核心服务抽象与 DTO（[../crates/core/](../crates/core/)）**：
   - `model/` 新增 `TextPosition`、`TextRange`、`CompletionKind`、`CompletionItem`、`LocationLink`、`HoverInfo`（0-based 行列对接编辑器 LSP 坐标）。
   - `LspService` 扩展 `configure_workspace`、`change_document`、`close_document`、`complete`、`hover`、`goto_definition`、`shutdown`。
2. **双层 LSP 引擎（[../crates/lsp/](../crates/lsp/)）**：
   - **Rust 原生层**：引入 `oxc_parser` / `oxc_codegen` / `oxc_allocator` / `oxc_span` (`0.153`) 实现离线零延迟 `.ets` / `.ts` 解析、ArkTS Lint 规则、代码格式化及本地符号/组件/装饰器补全与定义定位；`json5_validator.rs` 负责工程 JSON5 文件语法与 Schema 规则检查及格式化。
   - **嵌入式 `arkts-lsp` 语义层**：通过 git 依赖 `harmony-contrib/oxk-zed` 将 `arkts-lsp`（tsrs + ohos-rs/oxc fork）以进程内内存通道嵌入 `crates/lsp`，从 `ToolchainSettings` 映射 `ets.sdkPath` / `ets.hmsPath`，支持 push/pull 诊断与完整语义交互；启动失败时回退 `@arkts/language-server` Node Sidecar；`clangd` 仍作为外部 Sidecar 托管。
3. **IDE 编辑器联动与四语国际化（[../crates/ui/](../crates/ui/)）**：
   - `store.rs`（现按领域拆入 `store/`）在工程打开、标签切换/关闭、工具链保存与文本编辑期间维护 LSP 文档同步与实时诊断，新增 `format_active_file`、`request_completions`、`request_hover`、`lookup_definition`、`take_pending_jump`。
   - 深度 LSP 交互已补齐：`store/lsp.rs` 负责 `update_resource_index` 同步（`$r()` / `$rawfile()` 真实资源补全、Hover 与 F12 跳转）、折叠范围、查找引用（底部 `References` 面板）、符号重命名弹窗与多文件安全 `WorkspaceEdit` 应用（含本地历史快照）、Code Actions（快捷菜单 / 编辑器 `Mod+.`）、Signature Help 浮层与工作区符号跳转弹窗（`Ctrl+Shift+O`）。
   - `workspace.rs` 将 `Editor` 绑定 `diagnostics`、`completion`、`on_completion_request`、`on_definition_request`、`on_hover` 与 `Ctrl+Alt+L` / 菜单 `格式化代码`，并支持点击 `Problems` 报错或 `F12` 跳转时自动滚动聚焦光标到目标行列。
   - `locales/{zh-CN,zh-TW,en,ru}.yaml` 同步补充格式化、悬浮提示与跳转状态词条。
