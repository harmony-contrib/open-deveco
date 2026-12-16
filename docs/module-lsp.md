# 模块文档：`open-deveco-lsp`（`crates/lsp`）

- **路径**：[../crates/lsp/](../crates/lsp/)
- **定位**：实现 `LspService` Trait，采用“Rust 原生第一层 + JSON-RPC 2.0 Sidecar 第二层”的混合多语言智能引擎，支持离线零依赖响应与外挂完整语义服务扩展。
- **关键依赖**：`open-deveco-core`、`oxc_allocator` / `oxc_parser` / `oxc_codegen` / `oxc_span` (`0.153`, MIT)、`tree-sitter` + `tree-sitter-arkts`（MIT，ArkUI 折叠范围 AST 解析）、`json5`、`serde`、`serde_json`、`log`。

---

## 1. 文件结构

| 文件 | 职责 |
| :--- | :--- |
| [../crates/lsp/src/lib.rs](../crates/lsp/src/lib.rs) | 模块入口：声明 `json5_validator` / `jsonrpc` / `oxc_engine` 公共模块与内部 `manager` / `service` 子模块，重导出 `LspManager`，并保留跨层集成测试 |
| [../crates/lsp/src/manager.rs](../crates/lsp/src/manager.rs) | `LspManager` 状态与 `OpenDoc` / `Sidecars` 定义，提供语言推断、打开文档快照与 Sidecar 惰性探测启动等内部方法 |
| [../crates/lsp/src/service.rs](../crates/lsp/src/service.rs) | `impl LspService for LspManager`，实现文档生命周期、格式化、诊断、补全、悬浮与跳转接口，并协调双层结果聚合 |
| [../crates/lsp/src/oxc_engine/mod.rs](../crates/lsp/src/oxc_engine/mod.rs) | 第一层 Rust 原生引擎入口：声明各职责子模块并 `pub use` 重导出 `lint_arkts_or_ts` / `format_source_code` / `complete_arkts` / `hover_arkts` / `goto_definition_local` / `references_local` / `rename_local` / `code_actions_local` / `signature_help_local` / `inlay_hints_local` / `folding_ranges_arkts` / `workspace_symbols_local` / `byte_offset_to_line_col_1based` |
| [../crates/lsp/src/oxc_engine/lint.rs](../crates/lsp/src/oxc_engine/lint.rs) | `.ets` 等字节长度 `struct` 预处理、`oxc_parser` 解析诊断与 ArkTS Code Linter 规则检查（`arkts-no-var` / `arkts-no-any-unknown` / `arkts-no-loose-eq` / `arkts-no-ts-ignore` / `arkui-entry-build`） |
| [../crates/lsp/src/oxc_engine/format.rs](../crates/lsp/src/oxc_engine/format.rs) | TypeScript 经 `oxc_codegen` 规范化与保留 ArkTS 语法/注释的结构化缩进格式化 |
| [../crates/lsp/src/oxc_engine/complete.rs](../crates/lsp/src/oxc_engine/complete.rs) | ArkTS / ArkUI 本地补全：装饰器、组件、链式属性、资源 `$r` / `$rawfile` 真实索引补全、ArkUI Live Templates（`@Entry @Component`、`@State`、`ForEach`、`LazyForEach`、`aboutToAppear`）、关键字与工作区符号索引 |
| [../crates/lsp/src/oxc_engine/hover.rs](../crates/lsp/src/oxc_engine/hover.rs) | 悬浮提示：`$r()` / `$rawfile()` 资源多限定符值、装饰器、组件、链式方法、关键字、工作区符号与导入模块说明 |
| [../crates/lsp/src/oxc_engine/goto.rs](../crates/lsp/src/oxc_engine/goto.rs) | 本地符号、导入符号、模块路径与 `$r()` / `$rawfile()` 资源定义行跳转 |
| [../crates/lsp/src/oxc_engine/imports.rs](../crates/lsp/src/oxc_engine/imports.rs) | import/export 语句解析、相对路径与 OHPM（`oh_modules` / `.ohpm` / `oh-package.json5` / `oh-package-lock.json5`）包解析及导入路径补全 |
| [../crates/lsp/src/oxc_engine/symbols.rs](../crates/lsp/src/oxc_engine/symbols.rs) | 工作区声明符号索引（`struct` / `class` / `interface` / `function` / `const` 与 `@State` 等装饰器属性）与 `workspace_symbols_local` |
| [../crates/lsp/src/oxc_engine/constants.rs](../crates/lsp/src/oxc_engine/constants.rs) | 装饰器、ArkUI 组件、链式方法、关键字与 `@kit.*` / `@ohos.*` 模块常量表及查询 |
| [../crates/lsp/src/oxc_engine/resources.rs](../crates/lsp/src/oxc_engine/resources.rs) | 注入 `ResourceEntry` 驱动的 `$r('app.string.xxx')` / `$rawfile('...')` 补全（按已输入前缀过滤）、多限定符 Hover 预览与 F12 资源定义跳转 |
| [../crates/lsp/src/oxc_engine/references.rs](../crates/lsp/src/oxc_engine/references.rs) | 本地查找引用（`references_local`）与跨文档符号重命名（`rename_local`，返回 `WorkspaceEdit`） |
| [../crates/lsp/src/oxc_engine/actions.rs](../crates/lsp/src/oxc_engine/actions.rs) | 本地 Code Actions 快速修复与 Auto-Import、函数参数签名帮助（`signature_help_local`）、字面量类型推断 Inlay Hints（`inlay_hints_local`） |
| [../crates/lsp/src/oxc_engine/folding.rs](../crates/lsp/src/oxc_engine/folding.rs) | ArkTS / ArkUI 折叠范围：基于 `tree-sitter-arkts` AST 计算 struct / class / function / block / comment 范围，失败时回退括号与注释扫描 |
| [../crates/lsp/src/oxc_engine/snippets.rs](../crates/lsp/src/oxc_engine/snippets.rs) | ArkUI 常用 Live Templates（LSP snippet 语法，由 NSH Editor 原生展开占位符） |
| [../crates/lsp/src/oxc_engine/text.rs](../crates/lsp/src/oxc_engine/text.rs) | 字节偏移与行列换算、字符串剥离、单词/标识符与补全前缀提取等通用文本工具 |
| [../crates/lsp/src/json5_validator.rs](../crates/lsp/src/json5_validator.rs) | JSON5 语法解析、鸿蒙关键工程文件（`module.json5` / `app.json5` / `build-profile.json5` / `oh-package.json5`）字段规则校验、键名补全与美化格式化 |
| [../crates/lsp/src/jsonrpc.rs](../crates/lsp/src/jsonrpc.rs) | 第二层标准 LSP 3.17 `Content-Length` JSON-RPC 2.0 Stdio 客户端（`LspClient`），自动探测并拉起 `@arkts/language-server` 与 `clangd` Sidecar，封装 `references` / `rename` / `codeAction` / `signatureHelp` / `inlayHint` / `foldingRange` / `workspace/symbol` 请求与响应解析 |

---

## 2. 双层运行与容错设计

1. **第一层（毫秒级本地离线能力）**：
   - `.ets` / `.ts` / `.js`：对 ArkTS `@Entry` / `struct` 与尾随 UI 闭包块做等字节偏移预处理后交由 `oxc_parser` 解析（行列精确映射，不改变字符位置），并叠加 ArkTS Code Linter 规则（`arkts-no-var`、`arkts-no-any-unknown`、`arkts-no-loose-eq`、`arkts-no-ts-ignore`、`arkui-entry-build`）；折叠范围已接入 [`harmony-contrib/tree-sitter-arkts`](https://github.com/harmony-contrib/tree-sitter-arkts)（MIT），解析失败时回退括号/注释扫描。
   - **深度 LSP 交互本地兜底**：`references` / `rename`（跨已打开文档生成 `WorkspaceEdit`）、`code_actions`（Lint 快速修复 + 跨文档 Auto-Import）、`signature_help`（ArkUI 内建与用户函数签名）、`inlay_hints`（`const` / `let` 字面量类型）、`workspace_symbols`；通过 `update_resource_index(Vec<ResourceEntry>)` 注入工程资源索引后，为 `$r('app.<kind>.<name>')` 与 `$rawfile('...')` 提供真实资源补全、多限定符 Hover 预览与 F12 跳转到 `string.json` / `color.json` / 媒体文件定义行，并内置 ArkUI Live Templates 代码片段。
   - `.json5`：基于 `json5` 校验语法错误行列，并对 `module.json5` / `app.json5` / `build-profile.json5` / `oh-package.json5` 执行必需字段检查及属性补全。
2. **第二层（JSON-RPC 2.0 Sidecar 增强）**：
   - `configure_workspace` 配置工程根目录与 `ToolchainSettings`（如 `node_path` / `sdk_root`）；按需惰性探测 `arkts-language-server` / `@arkts/language-server` 与 SDK NDK `clangd`（仅当存在 `compile_commands.json` 或检测到对应二进制时启动）。
   - `LspClient` 已实现 `textDocument/references`、`textDocument/rename`、`textDocument/codeAction`、`textDocument/signatureHelp`、`textDocument/inlayHint`、`textDocument/foldingRange` 与 `workspace/symbol` 的标准 LSP 3.17 请求及响应解析（兼容 `WorkspaceEdit.changes` 与 `documentChanges`）。
   - 未安装 Sidecar 或请求失败/无结果时优雅回退第一层本地引擎，不报错阻塞编辑流程。

---

## 3. 独立测试验证

```bash
cargo test -p open-deveco-lsp -j 1 -- --test-threads=1
```
