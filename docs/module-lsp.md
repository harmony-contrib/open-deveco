# 模块文档：`open-deveco-lsp`（`crates/lsp`）

- **路径**：[../crates/lsp/](../crates/lsp/)
- **定位**：实现 `LspService` Trait，采用“Rust 原生第一层 + JSON-RPC 2.0 Sidecar 第二层”的混合多语言智能引擎，支持离线零依赖响应与外挂完整语义服务扩展。
- **关键依赖**：`open-deveco-core`、`oxc_allocator` / `oxc_parser` / `oxc_codegen` / `oxc_span` (`0.153`, MIT)、`json5`、`serde`、`serde_json`、`log`。

---

## 1. 文件结构

| 文件 | 职责 |
| :--- | :--- |
| [../crates/lsp/src/lib.rs](../crates/lsp/src/lib.rs) | 模块入口：声明 `json5_validator` / `jsonrpc` / `oxc_engine` 公共模块与内部 `manager` / `service` 子模块，重导出 `LspManager`，并保留跨层集成测试 |
| [../crates/lsp/src/manager.rs](../crates/lsp/src/manager.rs) | `LspManager` 状态与 `OpenDoc` / `Sidecars` 定义，提供语言推断、打开文档快照与 Sidecar 惰性探测启动等内部方法 |
| [../crates/lsp/src/service.rs](../crates/lsp/src/service.rs) | `impl LspService for LspManager`，实现文档生命周期、格式化、诊断、补全、悬浮与跳转接口，并协调双层结果聚合 |
| [../crates/lsp/src/oxc_engine/mod.rs](../crates/lsp/src/oxc_engine/mod.rs) | 第一层 Rust 原生引擎入口：声明各职责子模块并 `pub use` 重导出 `lint_arkts_or_ts` / `format_source_code` / `complete_arkts` / `hover_arkts` / `goto_definition_local` / `byte_offset_to_line_col_1based` |
| [../crates/lsp/src/oxc_engine/lint.rs](../crates/lsp/src/oxc_engine/lint.rs) | `.ets` 等字节长度 `struct` 预处理、`oxc_parser` 解析诊断与 ArkTS Code Linter 规则检查（`arkts-no-var` / `arkts-no-any-unknown` / `arkts-no-loose-eq` / `arkts-no-ts-ignore` / `arkui-entry-build`） |
| [../crates/lsp/src/oxc_engine/format.rs](../crates/lsp/src/oxc_engine/format.rs) | TypeScript 经 `oxc_codegen` 规范化与保留 ArkTS 语法/注释的结构化缩进格式化 |
| [../crates/lsp/src/oxc_engine/complete.rs](../crates/lsp/src/oxc_engine/complete.rs) | ArkTS / ArkUI 本地补全：装饰器、组件、链式属性、资源 `$r`、关键字与工作区符号索引 |
| [../crates/lsp/src/oxc_engine/hover.rs](../crates/lsp/src/oxc_engine/hover.rs) | 悬浮提示：装饰器、组件、链式方法、关键字、工作区符号与导入模块说明 |
| [../crates/lsp/src/oxc_engine/goto.rs](../crates/lsp/src/oxc_engine/goto.rs) | 本地符号、导入符号与模块路径跳转定义 |
| [../crates/lsp/src/oxc_engine/imports.rs](../crates/lsp/src/oxc_engine/imports.rs) | import/export 语句解析、相对路径与 OHPM（`oh_modules` / `.ohpm` / `oh-package.json5` / `oh-package-lock.json5`）包解析及导入路径补全 |
| [../crates/lsp/src/oxc_engine/symbols.rs](../crates/lsp/src/oxc_engine/symbols.rs) | 工作区声明符号索引（`struct` / `class` / `interface` / `function` / `const` 与 `@State` 等装饰器属性） |
| [../crates/lsp/src/oxc_engine/constants.rs](../crates/lsp/src/oxc_engine/constants.rs) | 装饰器、ArkUI 组件、链式方法、关键字与 `@kit.*` / `@ohos.*` 模块常量表及查询 |
| [../crates/lsp/src/oxc_engine/text.rs](../crates/lsp/src/oxc_engine/text.rs) | 字节偏移与行列换算、字符串剥离、单词/标识符与补全前缀提取等通用文本工具 |
| [../crates/lsp/src/json5_validator.rs](../crates/lsp/src/json5_validator.rs) | JSON5 语法解析、鸿蒙关键工程文件（`module.json5` / `app.json5` / `build-profile.json5` / `oh-package.json5`）字段规则校验、键名补全与美化格式化 |
| [../crates/lsp/src/jsonrpc.rs](../crates/lsp/src/jsonrpc.rs) | 第二层标准 LSP `Content-Length` JSON-RPC 2.0 Stdio 客户端（`LspClient`），自动探测并拉起 `@arkts/language-server` 与 `clangd` Sidecar |

---

## 2. 双层运行与容错设计

1. **第一层（毫秒级本地离线能力）**：
   - `.ets` / `.ts` / `.js`：对 ArkTS `@Entry` / `struct` 与尾随 UI 闭包块做等字节偏移预处理后交由 `oxc_parser` 解析（行列精确映射，不改变字符位置），并叠加 ArkTS Code Linter 规则（`arkts-no-var`、`arkts-no-any-unknown`、`arkts-no-loose-eq`、`arkts-no-ts-ignore`、`arkui-entry-build`）；备份方案可引入 [`harmony-contrib/tree-sitter-arkts`](https://github.com/harmony-contrib) 承担增量结构大纲与代码折叠范围计算。
   - `.json5`：基于 `json5` 校验语法错误行列，并对 `module.json5` / `app.json5` / `build-profile.json5` / `oh-package.json5` 执行必需字段检查及属性补全。
2. **第二层（JSON-RPC 2.0 Sidecar 增强）**：
   - `configure_workspace` 配置工程根目录与 `ToolchainSettings`（如 `node_path` / `sdk_root`）；按需惰性探测 `arkts-language-server` / `@arkts/language-server` 与 SDK NDK `clangd`（仅当存在 `compile_commands.json` 或检测到对应二进制时启动）。
   - 未安装 Sidecar 时优雅回退第一层引擎，不报错阻塞编辑流程。

---

## 3. 独立测试验证

```bash
cargo test -p open-deveco-lsp -j 1 -- --test-threads=1
```
