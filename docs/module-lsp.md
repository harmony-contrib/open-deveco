# 模块文档：`open-deveco-lsp`（`crates/lsp`）

- **路径**：[../crates/lsp/](../crates/lsp/)
- **定位**：实现 `LspService` Trait，采用“Rust 原生第一层 + 嵌入式 `arkts-lsp` 第二层”的混合多语言智能引擎：ArkTS/TypeScript 语义由 `harmony-contrib/oxk-zed` 的 `arkts-lsp`（tsrs TypeScript 7 移植 + ohos-rs/oxc fork，进程内通道嵌入）提供，格式化/Lint 与无 Sidecar 回退由本地 OXC 引擎提供；C/C++ 仍通过 `clangd` Sidecar。
- **关键依赖**：`open-deveco-core`、`oxc_allocator` / `oxc_parser` / `oxc_codegen` / `oxc_span` (`0.153`, MIT)、`tree-sitter` + `tree-sitter-arkts`（MIT，ArkUI 折叠范围 AST 解析）、`arkts-lsp`（git 依赖 `harmony-contrib/oxk-zed`，MIT；传递引入 `tsrs` Apache-2.0 与 ohos-rs/oxc fork MIT）、`json5`、`serde`、`serde_json`、`log`。
- **依赖版本锁定说明**：`tsrs` 精确锁定 `unicode-id-start =1.1.2` 与 `icu_normalizer =2.3.0`，与部分新版传递依赖存在版本冲突，且其在 `ohos` 分支上的 `tsrs`/`oxc` 依赖需固定 commit；因此仓库现已跟踪 `Cargo.lock`（`tsrs` 固定 `fd5328b1`、`oxc` fork 固定 `1526b2c9`，`unicode-id-start` 1.1.2 / `icu_segmenter` 2.3.0），更新依赖时请同步提交锁文件。

---

## 1. 文件结构

| 文件 | 职责 |
| :--- | :--- |
| [../crates/lsp/src/lib.rs](../crates/lsp/src/lib.rs) | 模块入口：声明 `json5_validator` / `jsonrpc` / `oxc_engine` 公共模块与内部 `manager` / `service` 子模块，重导出 `LspManager`，并保留跨层集成测试 |
| [../crates/lsp/src/manager.rs](../crates/lsp/src/manager.rs) | `LspManager` 状态与 `OpenDoc` / `Sidecars` 定义，提供语言推断、打开文档快照、嵌入式 `arkts-lsp` 惰性启动（含 SDK/HMS 路径归一化与打开文档重放）及 `clangd` Sidecar 探测 |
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
| [../crates/lsp/src/jsonrpc.rs](../crates/lsp/src/jsonrpc.rs) | 第二层标准 LSP 3.17 JSON-RPC 2.0 客户端（`LspClient`）：支持外部子进程（`clangd`、遗留 `@arkts/language-server` 回退）与进程内通道嵌入 `arkts-lsp`（`arkts_lsp::run`），响应服务端 `workspace/configuration` 等反向请求，封装 `references` / `rename` / `codeAction` / `signatureHelp` / `inlayHint` / `foldingRange` / `workspace/symbol` / `textDocument/diagnostic`（pull）请求与响应解析 |

---

## 2. 双层运行与容错设计

1. **第一层（毫秒级本地离线能力）**：
   - `.ets` / `.ts` / `.js`：对 ArkTS `@Entry` / `struct` 与尾随 UI 闭包块做等字节偏移预处理后交由 `oxc_parser` 解析（行列精确映射，不改变字符位置），并叠加 ArkTS Code Linter 规则（`arkts-no-var`、`arkts-no-any-unknown`、`arkts-no-loose-eq`、`arkts-no-ts-ignore`、`arkui-entry-build`）；折叠范围已接入 [`harmony-contrib/tree-sitter-arkts`](https://github.com/harmony-contrib/tree-sitter-arkts)（MIT），解析失败时回退括号/注释扫描。
   - **深度 LSP 交互本地兜底**：`references` / `rename`（跨已打开文档生成 `WorkspaceEdit`）、`code_actions`（Lint 快速修复 + 跨文档 Auto-Import）、`signature_help`（ArkUI 内建与用户函数签名）、`inlay_hints`（`const` / `let` 字面量类型）、`workspace_symbols`；通过 `update_resource_index(Vec<ResourceEntry>)` 注入工程资源索引后，为 `$r('app.<kind>.<name>')` 与 `$rawfile('...')` 提供真实资源补全、多限定符 Hover 预览与 F12 跳转到 `string.json` / `color.json` / 媒体文件定义行，并内置 ArkUI Live Templates 代码片段。
   - `.json5`：基于 `json5` 校验语法错误行列，并对 `module.json5` / `app.json5` / `build-profile.json5` / `oh-package.json5` 执行必需字段检查及属性补全。
2. **第二层（嵌入式 `arkts-lsp` + JSON-RPC 2.0 增强）**：
   - `configure_workspace` 配置工程根目录与 `ToolchainSettings`；ArkTS/TypeScript 请求首次到达（或设置更新后）通过 `arkts_lsp::run` 在后台线程异步启动 `harmony-contrib/oxk-zed` 的 `arkts-lsp`（tsrs 类型检查 + OXC ArkTS 补充），初始化期间自动回退本地引擎、完成后重放已打开文档，使用内存通道传输标准 LSP JSON-RPC 2.0 帧，无需 Node/外部可执行文件；`crates/ui` 启动时若 SQLite 未保存工具链则自动探测常见路径（含 `/opt/devecostudio/sdk`）回填。
   - `initializationOptions` 由 `ToolchainSettings::sdk_path` 自动归一化 `ets.sdkPath`（兼容 `<sdk>`、`<sdk>/ets` 与 DevEco `default/openharmony` 布局）并派生 `ets.hmsPath`；无有效 SDK 时仍提供普通 ArkTS/TS 语义能力。
   - `LspClient` 支持服务端反向请求（`workspace/configuration`、`client/registerCapability` 等）、push `publishDiagnostics` 与 pull `textDocument/diagnostic` 诊断合并，并封装 `references` / `rename` / `codeAction` / `signatureHelp` / `inlayHint` / `foldingRange` / `workspace/symbol` 请求（兼容 `WorkspaceEdit.changes` 与 `documentChanges`）。
   - 嵌入式 `arkts-lsp` 启动失败时回退遗留 `@arkts/language-server` Node Sidecar；仍未启动或请求失败/无结果时优雅回退第一层本地引擎；格式化/Lint 始终由本地 OXC 引擎提供。C/C++ 由 `clangd` 外部 Sidecar 负责。

---

## 3. 独立测试验证

```bash
cargo test -p open-deveco-lsp -j 1 -- --test-threads=1
```
