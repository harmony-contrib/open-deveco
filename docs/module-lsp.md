# 模块文档：`open-deveco-lsp`（`crates/lsp`）

- **路径**：[../crates/lsp/](../crates/lsp/)
- **定位**：实现 `LspService` Trait，采用“Rust 原生第一层 + JSON-RPC 2.0 Sidecar 第二层”的混合多语言智能引擎，支持离线零依赖响应与外挂完整语义服务扩展。
受应用沙箱限制的宿主可调用 `LspManager::in_process()`，只使用应用内解析和语义检查，避免启动外部语言服务器。

[原生服务构建说明](arkts-server.md)记录了 OXC 锁定规则。IDE 离线解析和原生服务都使用 OHOS OXC 提交 `1526b2c9`。`oxc_span`、`oxc_allocator`、`oxc_parser` 为 0.159.0。`oxc_formatter` 的包版本为 0.79.0，与解析器来自同一提交。`cargo tree --locked -i oxc_span` 可检查工作区中的实际使用方。

- **关键依赖**：`open-deveco-core`、`oxc_allocator` / `oxc_parser` / `oxc_ast` / `oxc_semantic` / `oxc_formatter` / `oxc_span` (`OHOS 1526b2c9`, MIT)、`tree-sitter` + `tree-sitter-arkts`（MIT，ArkUI 折叠范围 AST 解析）、`json5`、`jsonschema` 0.66.1（MIT）、`serde`、`serde_json`、`toml`、`log`。

---

## 1. 文件结构

| 文件 | 职责 |
| :--- | :--- |
| [../crates/lsp/src/lib.rs](../crates/lsp/src/lib.rs) | 模块入口：声明 `json5_validator` / `jsonrpc` / `oxc_engine` 公共模块与内部 `manager` / `service` 子模块，重导出 `LspManager`，并保留跨层集成测试 |
| [../crates/lsp/src/manager.rs](../crates/lsp/src/manager.rs) | `LspManager` 状态与 `OpenDoc` / `Sidecars` 定义，提供语言推断、打开文档快照、嵌入式 `arkts-lsp` 惰性启动（含 SDK/HMS 路径归一化与打开文档重放）及 `clangd` Sidecar 探测 |
| [../crates/lsp/src/service.rs](../crates/lsp/src/service.rs) | `impl LspService for LspManager`，实现文档生命周期、格式化、诊断、补全、悬浮与跳转接口，并协调双层结果聚合 |
| [../crates/lsp/src/oxc_engine/mod.rs](../crates/lsp/src/oxc_engine/mod.rs) | 第一层 Rust 原生引擎入口：声明各职责子模块并 `pub use` 重导出 `lint_arkts_or_ts` / `format_source_code` / `complete_arkts` / `hover_arkts` / `goto_definition_local` / `references_local` / `rename_local` / `code_actions_local` / `signature_help_local` / `inlay_hints_local` / `folding_ranges_arkts` / `workspace_symbols_local` / `byte_offset_to_line_col_1based` |
| [i18n](../crates/lsp/src/i18n/) | 限定符资源检查、按资源键缓存、CLDR 复数类别、编辑器快速修复和批量编辑 |
| [inspection.rs](../crates/lsp/src/inspection.rs) | 确定配置根目录、遍历工程、合并编辑器快照、校验修复结果 |
| [oxc_engine/policy.rs](../crates/lsp/src/oxc_engine/policy.rs) | 解析与缓存配置，编译路径模式，注册规则及别名，生成格式化选项 |
| [oxc_engine/lint.rs](../crates/lsp/src/oxc_engine/lint.rs) | 用 OXC 分析 ArkUI 结构、作用域、引用及注释，生成诊断和修复补丁 |
| [../crates/lsp/src/oxc_engine/format.rs](../crates/lsp/src/oxc_engine/format.rs) | OHOS `oxc_formatter` 格式化 ArkTS、TS、JS、TSX、JSX，保留注释和组件链 |
| [../crates/lsp/src/oxc_engine/complete.rs](../crates/lsp/src/oxc_engine/complete.rs) | ArkTS / ArkUI 本地补全：装饰器、组件、链式属性、资源 `$r` / `$rawfile` 真实索引补全、ArkUI Live Templates（`@Entry @Component`、`@State`、`ForEach`、`LazyForEach`、`aboutToAppear`）、关键字与工作区符号索引 |
| [../crates/lsp/src/oxc_engine/hover.rs](../crates/lsp/src/oxc_engine/hover.rs) | 悬浮提示：`$r()` / `$rawfile()` 资源多限定符值、装饰器、组件、链式方法、关键字、工作区符号与导入模块说明 |
| [../crates/lsp/src/oxc_engine/goto.rs](../crates/lsp/src/oxc_engine/goto.rs) | 本地符号、导入符号、模块路径与 `$r()` / `$rawfile()` 资源定义行跳转 |
| [../crates/lsp/src/oxc_engine/imports.rs](../crates/lsp/src/oxc_engine/imports.rs) | import/export 语句解析、相对路径与 OHPM（`oh_modules` / `.ohpm` / `oh-package.json5` / `oh-package-lock.json5`）包解析及导入路径补全 |
| [../crates/lsp/src/oxc_engine/symbols.rs](../crates/lsp/src/oxc_engine/symbols.rs) | 工作区声明符号索引（`struct` / `class` / `interface` / `function` / `const` 与 `@State` 等装饰器属性）与 `workspace_symbols_local` |
| [../crates/lsp/src/oxc_engine/constants.rs](../crates/lsp/src/oxc_engine/constants.rs) | 装饰器、ArkUI 组件、链式方法、关键字与 `@kit.*` / `@ohos.*` 模块常量表及查询 |
| [../crates/lsp/src/oxc_engine/resources.rs](../crates/lsp/src/oxc_engine/resources.rs) | 注入 `ResourceEntry` 驱动的 `$r('app.string.xxx')` / `$rawfile('...')` 补全（按已输入前缀过滤）、多限定符 Hover 预览与 F12 资源定义跳转 |
| [../crates/lsp/src/oxc_engine/references.rs](../crates/lsp/src/oxc_engine/references.rs) | 本地查找引用与重命名（`references_local` / `rename_local`），以及基于工作区索引的跨未打开文件与重导出链（`Index.ets` / `export * from`）引用与重命名（`references_in_workspace` / `rename_in_workspace`） |
| [../crates/lsp/src/usages.rs](../crates/lsp/src/usages.rs) | Find Usages 标注与上下文：按源码行上下文区分声明、读取、写入、导入和类型引用；按 `RenameOptions` 扫描注释、字符串与文本出现位置并合并到重命名编辑 |
| [../crates/lsp/src/oxc_engine/index.rs](../crates/lsp/src/oxc_engine/index.rs) | 增量感知磁盘变化的 ArkTS/TS 离线符号与模块图索引：缓存导出、重导出（`export { ... } from`、`export * from`）、导入与 `extends`/`implements` 继承边 |
| [../crates/lsp/src/oxc_engine/actions.rs](../crates/lsp/src/oxc_engine/actions.rs) | 本地 Code Actions 快速修复与 Auto-Import、函数参数签名帮助（`signature_help_local`）、字面量类型推断 Inlay Hints（`inlay_hints_local`） |
| [../crates/lsp/src/oxc_engine/folding.rs](../crates/lsp/src/oxc_engine/folding.rs) | ArkTS / ArkUI 折叠范围：基于 `tree-sitter-arkts` AST 计算 struct / class / function / block / comment 范围，失败时回退括号与注释扫描 |
| [../crates/lsp/src/oxc_engine/snippets.rs](../crates/lsp/src/oxc_engine/snippets.rs) | ArkUI 常用 Live Templates（LSP snippet 语法，由 NSH Editor 原生展开占位符） |
| [../crates/lsp/src/oxc_engine/text.rs](../crates/lsp/src/oxc_engine/text.rs) | 字节偏移与行列换算、单词/标识符与补全前缀提取等通用文本工具 |
| [../crates/lsp/src/json5_validator.rs](../crates/lsp/src/json5_validator.rs) | JSON5 语法解析与美化格式化；基于 `jsonschema` 的 Schema 校验与精确行列诊断、上下文键名/枚举/权限/资源补全、字段 Hover，以及 `abilities[*].srcEntry`、`main_pages.json` 页面路径与 `$string:` / `$color:` / `$media:` 资源引用交叉检查 |
| [schema.rs](../crates/lsp/src/json5_validator/schema.rs) | 内置工程配置和资源规则，支持本地 SDK 与自定义覆盖 |
| [../crates/lsp/src/json5_validator/locate.rs](../crates/lsp/src/json5_validator/locate.rs) | JSON5 词法扫描器：生成 JSON Pointer → 源码字节区间的映射（支持注释、单引号、无引号键与尾逗号），将 Schema 路径定位为 UTF-16 行列范围，并解析光标所在对象路径用于补全 |
| [../crates/lsp/src/json5_validator/permissions.rs](../crates/lsp/src/json5_validator/permissions.rs) | 从 SDK 声明提取的 OpenHarmony 系统权限清单（862 项），供 `module.json5` 权限枚举校验与补全使用 |
| [../crates/lsp/src/jsonrpc.rs](../crates/lsp/src/jsonrpc.rs) | 第二层标准 LSP 3.17 `Content-Length` JSON-RPC 2.0 Stdio 客户端（`LspClient`），处理服务端配置请求、带版本的诊断与取消，封装 `references` / `rename` / `codeAction` / `signatureHelp` / `inlayHint` / `foldingRange` / `workspace/symbol` 请求与响应解析 |
| [../crates/lsp/src/codescanner.rs](../crates/lsp/src/codescanner.rs) | 纯 Rust CodeScanner 静态引擎：按模块与排除路径扫描 ArkTS/TS/C++，输出隐私合规、安全漏洞与 API 合规三类发现项、风险等级、位置、建议修复和 JSON/SARIF/HTML/Markdown 便携报告；并提供 SDK 与外部工具可用性状态 |
| [../crates/lsp/src/whitescan.rs](../crates/lsp/src/whitescan.rs) | ArkGuard WhiteScan 信任名单静态分析：扫描动态属性访问、反射、JSON/ASON 模型、Router 路由表、Worker 与动态导入路径、HAR/HSP 公开导出、命名空间、Record/ValuesBucket 属性以及 NAPI/C++ 导出符号 |
| [../crates/lsp/src/scan_support.rs](../crates/lsp/src/scan_support.rs) | CodeScanner 与 WhiteScan 共用的模块发现、安全路径解析、源码行号定位与模块构建配置读取 |

---

## 2. 双层运行与容错设计

1. **第一层（毫秒级本地离线能力）**：
   - `.ets` / `.ts` / `.js`：使用 OHOS 分支的 `SourceType::ets()` 解析原始 ArkTS 文本，JS/TS 系列按扩展名选择解析模式，并按工程配置执行 Code Linter。折叠范围已接入 [`harmony-contrib/tree-sitter-arkts`](https://github.com/harmony-contrib/tree-sitter-arkts)（MIT），解析失败时回退括号/注释扫描。
   - ArkTS 的本地引用和重命名优先使用 OXC 的声明和引用关系，区分不同作用域中的同名变量。跨文件查询限于已打开文档中的直接命名导入与对应导出。无法绑定的成员表达式只在当前文档回退到全词匹配，仍需核对同名成员。
   - 本地签名帮助按 UTF-16 列定位调用点，优先使用内置签名，随后查找当前文件与其余已打开文件。只收集首个匹配文件内的不同重载，避免合并其他模块里的同名声明。
   - **深度 LSP 交互本地兜底**：`references` / `reference_usages`（附加用法类型与代码行上下文）/ `rename` / `rename_with_options`（可选注释、字符串和文本出现位置，按已解析的引用生成 `WorkspaceEdit`）、`code_actions`（Lint 快速修复 + 跨文档 Auto-Import）、`signature_help`（ArkUI 内建与用户函数签名）、`inlay_hints`（`const` / `let` 字面量类型）、`workspace_symbols`；通过 `update_resource_index(Vec<ResourceEntry>)` 注入工程资源索引后，为 `$r('app.<kind>.<name>')` 与 `$rawfile('...')` 提供真实资源补全、多限定符 Hover 预览与 F12 跳转到 `string.json` / `color.json` / 媒体文件定义行，并内置 ArkUI Live Templates 代码片段。
   - JSON 与 JSON5 共用配置文件校验、补全和悬浮提示。工程检查还会根据配置引用检查资源名称、源码路径和本地依赖。
2. **第二层（JSON-RPC 2.0 Stdio）**

   [路由与生命周期](../crates/lsp/src/manager/backend.rs) 使用 `configure_workspace` 提供的根目录和工具链。未配置工程的独立文档使用内置引擎。首次打开对应语言时，后台启动进程，同一工程内按服务复用，启动期间的多次输入合并为最近一次 `didOpen`。切换工程或返回欢迎页后释放进程、文档与资源缓存。修改 SDK 时重启受影响的服务，重放所有未保存的打开文档。

   | 语言 | 服务 | 能力 |
   | --- | --- | --- |
   | ArkTS、TypeScript、JavaScript | `arkts-lsp --stdio`（OXC + tsrs） | 类型诊断、补全、悬浮、定义、引用、重命名、符号、代码动作、签名、折叠与内联提示 |
   | `module.json5`、`app.json5` 及对应 JSON 文件 | 同一 `arkts-lsp` | 资源补全、缺失资源诊断、资源定义跳转、权限名提示；配置结构校验与大纲保留本地实现 |
   | Rust | `rust-analyzer` | `cargo.target` 设为 `aarch64-unknown-linux-ohos`，`linkedProjects` 列出 Cargo 清单 |
   | 仓颉 | `LSPServer` | 按文档最近的 `cjpm.toml` 分包启动，按 `cangjie` 同步文档 |
   | C、C++ | SDK 或 `PATH` 中的 `clangd` | 原生代码语义请求、格式化、工程符号 |
   | ArkTS、TypeScript、JavaScript、JSON 和 JSON5 | `oxk format --lsp` | 格式化 |
   | ArkTS | `oxk lint --lsp` | 诊断与代码动作 |

   桌面端扫描到清单后调用 `prepare_native` 预启动已启用的服务。clangd 按模块隔离后台索引，使用模块内的编译数据库目录作为 `--compile-commands-dir`。重载时重放 C/C++ 未保存的文档。

   **格式化与工具链设置**

   Rust、仓颉和 C/C++ 优先用 `rustfmt`、`cjfmt` 和 `clang-format` 格式化缓冲区。找不到命令时，同步文档还可使用已启用的语言服务。若没有提供方接手，`CoreError::MissingFormatter` 会指出缺失的命令。点击通知中的「工具链设置」可直接检查语言与框架页的 `CARGO_HOME`、`CANGJIE_HOME` 或 NDK 路径。配对计算机上的工具需在该计算机上配置。

   当插件语言或纯文本没有可用的格式化提供方，或相关语言服务已禁用，格式化请求返回 `CoreError::UnsupportedFormatting`。仅当格式化器成功返回后才应用 EditorConfig，结果未变化时编辑器提示无需更改，保留原来的修改状态。保存时缺少格式化器不阻止写入，也不丢弃已完成的导入优化和代码清理。语言代码样式分别用 `indent_width` 生成每级缩进、用 `tab_width` 渲染和按制表位转换混合缩进；`.editorconfig` 的 `indent_size` 与 `tab_width` 分别覆盖两者。ArkTS/TypeScript 样式格式化在 OXC 格式化与 import 排序后应用 `BlankLineRules`：先通过标记保留 OXC 会折叠的连续空行，再按 `keep_blank_lines_in_code` 截断过量空行，并在导入后、类/接口/结构体声明及方法/字段/函数周围补足配置的最小空行，使实际格式化与设置页预览保持一致。ArkTS 格式化还按语法位置应用圆括号前（声明/调用/控制条件）、运算符两侧与左大括号前的空格选项，并沿用对象字面量花括号内空格；仅修改对应位置的同行空白，保留换行、注释与字符串内容，其它语言不受这些选项影响。 当插件语言或纯文本没有可用的格式化提供方，或相关语言服务已禁用，格式化请求返回 `CoreError::UnsupportedFormatting`。仅当格式化器成功返回后才应用 EditorConfig，结果未变化时编辑器提示无需更改，保留原来的修改状态。保存时缺少格式化器不阻止写入，也不丢弃已完成的导入优化和代码清理。语言代码样式分别用 `indent_width` 生成每级缩进、用 `tab_width` 渲染和按制表位转换混合缩进；`.editorconfig` 的 `indent_size` 与 `tab_width` 分别覆盖两者。 ArkTS 与 TypeScript 的 OXC 样式化路径在基础格式化后应用持久化的分语法换行规则：数组（括号换行位置、对齐与策略）、对象字面量/类型成员、多变量声明、ES6 命名 import/export（含 re-export）以及联合与相交类型分别按各自策略改变布局，并共享 `core` 的列表/联合/声明渲染辅助函数与设置页预览保持一致。`chop if long` 以 `line_width` 计算单行宽度，`wrap always` 强制逐项换行，`do not wrap` 在无注释时保持单行；含注释的构造保留 OXC 布局。修改一种语法规则不会改变其他构造，JSON5 与其他语言不经过该换行阶段，默认规则配置保持既有格式化输出。

   rust-analyzer 加载工作区时可能对未编辑的文档返回 `ContentModified`。客户端仅在版本未变时于原请求期限内重发悬浮、定义、补全及诊断查询，最多三次。

   通过 [构建脚本](../scripts/build-arkts-lsp.sh) 可将独立的 `arkts-lsp` 放到 IDE 可执行文件旁。`LspManager::with_arkts_lsp(self, executable: PathBuf, hms_path: Option<PathBuf>) -> Self` 接受绝对路径，显式路径无效时回退本地能力。未指定时，[探测器](../crates/lsp/src/jsonrpc/discovery.rs) 依次检查 `ARKTS_LSP_PATH`、IDE 同目录、`PATH` 中的可执行文件。仅在无原生服务且设置了 `OPEN_DEVECO_ARKTS_LS` 绝对脚本路径时，才使用旧版 Node 服务。打开项目不会自动执行其 `node_modules` 下的脚本。

   [Oxk 启动器](../crates/lsp/src/oxk.rs) 支持显式配置 `OXK_PATH` 绝对路径。桌面端调用 `LspManager::with_system_oxk(self) -> Self` 启用同目录和系统 `PATH` 自动探测。独立使用 `LspManager` 时默认只接受显式配置。ArkTS 与 TypeScript 系列优先采用语言服务器返回的类型诊断，包括空结果。服务未就绪或响应失败时才使用本地语法诊断。未配置 `code-linter.json5` 时合并 Oxk 规则诊断。存在工程配置时由内置规则决定诊断级别与开关。

   `ToolchainSettings.sdk_path` 支持直接指向 OpenHarmony SDK 或含 `default/openharmony`、`openharmony` 的上层目录。初始化选项 `ets.sdkPath` 使用解析后的路径，`ets.hmsPath` 优先使用显式 HMS 目录，否则尝试 SDK 旁的 `hms` 目录。未指定时，原生服务可读取 `SDK_HOME`、`OHOS_SDK_HOME`、`HMS_HOME` 和 `HMS_SDK_HOME`。

   [文档同步](../crates/lsp/src/jsonrpc/sync.rs) 采用 UTF-16 行列。每个文件只发送一次打开通知，原样切回标签不会重复同步。服务声明增量模式时，客户端发送一段最小连续替换，保留完整代理对和 CRLF 边界；其他模式发送完整文本。单个后台写入线程按序发送帧。读取线程独立处理 `workspace/configuration`、工作区目录和版本化的推送诊断。支持 `textDocument/diagnostic` 的服务通过主动查询获取诊断，推送模式最多等待 250 毫秒。请求超时发送 `$/cancelRequest`。

   高亮由独立的 [语法模块](../crates/syntax/src/lib.rs) 和 `SyntaxService::highlight` 负责。语言服务无需启动即可使用 Tree-sitter 渲染。`LspService` 通过 `SyntaxService::structure` 复用插件语法生成的折叠和符号。

---

### SDK 配置与权限检查

[SDK 读取器](../crates/lsp/src/json5_validator/sdk.rs) 从工具链指定的 SDK 读取配置。工程优先使用名为 `default` 的产品，无此产品时使用第一项。按 `compileSdkVersion` 查找 API 目录，再查普通目录。HarmonyOS 产品优先使用 HMS 的应用和模块规则，其余规则回退到 OpenHarmony。自定义 `schemas/` 覆盖优先于安装目录下的 `toolchains/{modulecheck,configcheck,syscapcheck,paccheck}`。SDK 未安装时仍可使用内置的基础校验。

[配置绑定](../crates/lsp/src/json5_validator/profiles.rs) 读取已保存的模块和应用清单。页面、卡片、启动窗口等配置可使用自定义的 `$profile:` 名称。校验、补全与悬浮说明共用同一份规则。FA 工程按设备类型选择 rich 或 lite 配置。

[语义检查](../crates/lsp/src/json5_validator/semantics.rs) 使用 SDK 的 `PermissionDefinitions.json` 检查授权方式和受限等级。对缺失的 `reason` 或 `usedScene`，通过问题行的灯泡或 `Alt+Enter` 补全骨架。保存前请核对实际使用场景，并为生成的字符串引用添加面向用户的说明。ACL 提示依据默认产品 Profile 的声明，无法确定授权时保留告警。发布仍需验证签名和证书链。

### 工程检查与格式化

在工程根目录创建 `code-linter.json5`。配置保存后，编辑器诊断和已生成的工程报告会刷新。每次工程扫描使用同一份配置快照。下面的例子启用严格、性能和安全检查，并指定格式化样式。

```json5
{
  files: ['**/*.{ets,ts,tsx,js,jsx}'],
  ignore: ['**/generated/**', 'entry/src/mock'],
  ruleSet: ['strict', 'performance', 'security'],
  rules: {
    'arkts-no-var': 'error',
    'eqeqeq': 'warn',
    '@typescript-eslint/no-explicit-any': 'off',
  },
  overrides: [
    {
      files: ['tests/**'],
      rules: { 'arkts-no-var': 'warn' },
    },
  ],
  formatter: {
    indentWidth: 2,
    lineWidth: 100,
    quoteStyle: 'single',
    trailingComma: 'es5',
    semi: false,
  },
}
```

- `files` 和 `ignore` 使用相对工程根目录的 glob 路径，分隔符为 `/`。省略 `files` 或设置空数组会包含所有支持的脚本、C/C++ 源码、`module.json5` 和 `resources/*/element/*.{json,json5}`。`ignore` 可排除目录或文件。扫描跳过符号链接、`oh_modules`、`node_modules`、`build`、`target`、`.git` 等目录。编辑器保留被排除文件的语法和类型诊断。
- 省略 `ruleSet` 时使用 `recommended`。`strict` 包含 `recommended`，其余规则集可叠加。空数组只启用 `rules` 显式指定的规则。`plugin:@arkts/recommended` 与 `plugin:@typescript-eslint/recommended` 映射到推荐组，两者的 `strict` 或 `all` 映射到严格组。其他规则组使用 `plugin:@组名/预设名`，如 `plugin:@correctness/recommended`、`plugin:@previewer/recommended` 与 `plugin:@compatibility/recommended`。`private` 预设属于厂商私有检查，开源分析器跳过该项。工程中完全没有配置文件时，默认使用推荐组和下表新增的 ArkUI、Web、权限、合规、预览器、兼容性及 NAPI 检查。
- `rules` 按规则名或别名覆盖预设。`off`、`warn`、`error` 也可写为 `0`、`1`、`2`，数组只读取首项。`eqeqeq` 对应 `arkts-no-loose-eq`。显式指定 `arkts-no-any-unknown` 会同时覆盖 `any` 和 `unknown`，更具体的单项设置优先。使用别名覆盖后，报告显示配置中的名称。未知规则名会跳过，不支持的预设、无效级别、非法 glob 或格式化参数会返回配置错误。
- `formatter` 是 Open-DevEco 的可选配置。设置后由本地 OHOS OXC 处理 ArkUI 尾随闭包、注释和修饰符链。`quoteStyle` 支持 `single`、`double`，`trailingComma` 支持 `all`、`es5`、`none`。省略该节时沿用原有格式化服务选择。
- `overrides` 按数组顺序匹配 `files`（工程相对 glob），并可用 `excluded` / `excludedFiles` 排除路径。匹配文件先继承顶层 `rules`，再由作用域覆写级别或开关；同一文件命中多个作用域时使用列表中第一个显式设置该规则的作用域，未覆盖的规则继续继承默认级别。设置界面保存的规则范围覆盖写入对应 `overrides` 项，移除覆盖时删除该规则在此作用域中的设置，不保留空作用域块。非法 glob、空 `files` 或无效级别会返回配置错误。
- `LspService::load_lint_rules` 与 `LspService::save_lint_rules` 向设置中心的「编辑器 › 代码检查」提供按分组整理的规则元数据（含默认状态、严重级别与按声明顺序排列的文件范围覆写），并将与默认值不同的覆写项回写到 `code-linter.json5` 的 `rules` 与 `overrides` 字段。
- `LspService::default_lint_rules` 不读取任何工作区 `code-linter.json5`，返回内置规则表与插件规则的默认启用状态、默认严重级别；未打开工程时设置页用它展示全局默认规则，通用默认实现回退到空根路径的 `load_lint_rules` 以兼容测试替身。
- `LspService::load_lint_rules` 与 `LspService::save_lint_rules` 向设置中心的「编辑器 › 代码检查」提供按分组整理的规则元数据（含默认状态与严重级别），并将与默认值不同的覆写项回写到 `code-linter.json5` 的 `rules` 字段。设置中心按方案保存的「默认禁用新增检查」策略只作用于规则列表和方案快照；应用后新增规则的禁用状态以 `off` 写入 `code-linter.json5`，编辑器与工程检查共用同一份结果。
- `LspService::lint_rule_docs` 与 `LspService::lint_rule_doc` 返回离线规则参考（标题、描述、修复建议、默认严重级别、规则集、配置示例、别名、文档地址及错误/正确代码示例），供 Code Linter 说明面板按规则码或别名展示。目录覆盖内置规则表的全部规则；未提供文档服务的主机返回空列表，由界面显示不可用状态。

#### 内置规则

下表列出本地规则。预设别名仅映射到表中规则，外部工具可能实现更多检查。

| 规则集 | 本组新增规则 |
| --- | --- |
| `recommended` | `arkts-no-var`、`arkts-no-any-unknown`、`arkts-no-loose-eq`、`arkts-no-ts-ignore`、`arkui-entry-build`、`no-debugger` |
| `strict` | `@arkts/no-unknown`、`@typescript-eslint/no-non-null-assertion`、`@typescript-eslint/no-unused-vars`、`prefer-const`、`@arkts/no-delete`、`@arkts/no-with`、`@arkts/no-for-in`、`@arkts/no-intersection-types`、`@arkts/no-mapped-types`、`@arkts/no-obj-literals-as-types`、`@arkts/no-symbol` |
| `performance` | `@performance/no-sync-in-build`、`@performance/no-new-in-build`、`@performance/prefer-lazy-foreach`、`@arkui/foreach-key`、`@performance/reuse-list-item`、`@performance/avoid-deep-layout` |
| `security` | `@security/no-hardcoded-credentials`、`@security/no-weak-crypto`、`@security/no-new-func`、`@security/no-implied-eval`、`@security/no-eval`、`@security/restrict-web-file-access`、`@security/no-insecure-random`、`@security/check-exported-ability`、`@security/no-unsafe-js-proxy`、`@security/validate-want-parameters`、`@security/check-privacy-permission` |
| `previewer` | `@previewer/no-top-level-side-effect`、`@previewer/no-unsupported-native-import` |
| `compatibility` | `@compatibility/no-deprecated-api`、`@compatibility/check-device-api` |
| `correctness` | `@correctness/no-state-write-in-build`、`@correctness/observe-nested-state`、`@correctness/reusable-lifecycle` |
| `cross-device-app-dev` | `@cross-device-app-dev/no-fixed-screen-size` |
| `hw-stylistic` | `@hw-stylistic/component-name` |
| `cppaudit` | `@cppaudit/close-handle-scope`、`@cppaudit/no-shared-env`、`@cppaudit/check-napi-status` |

[ArkUI 规则](../crates/lsp/src/oxc_engine/lint/arkui.rs)按所在组件区分 `build()` 直接写入与延后执行的回调。布局从第六层容器开始提示，固定尺寸规则检查缺少响应式栅格的容器上至少 320 的数值、px 或 vp 字面量。列表复用检查关注同文件中的自定义组件。Web 的文件访问和跨域设置必须出现在同一个组件上。模块清单的权限提示仅提示复核，运行时鉴权仍需开发者确认。

[Node-API 检查](../crates/lsp/src/oxc_engine/lint/native.rs)按源码中的直接调用、句柄名称和词法块检查常见误用。它不执行预处理器，不能推断宏封装、跨函数资源所有权或所有控制流路径。

[报告模块](../crates/lsp/src/reports.rs)按项目相对路径导出 SARIF 2.1.0，位置从 1 开始，列以 Unicode 码点计数。回读支持直接 URI 和运行记录内的 artifact 索引，拒绝联网地址、越界路径和不存在的源文件。外部消息按纯文本处理。

工程扫描与编辑器快速修复共用分析结果的生成逻辑。批量修复会检查 `var` 声明所在作用域、重声明和声明前引用，并可处理未重新赋值的 `let`、`debugger` 和宽松相等运算。与 `null` 或 `undefined` 的宽松比较、`any` 类型替换以及移除 `@ts-ignore` 留给单项操作。存在语法错误时停用修复，批量修改后重新解析以校验语法。严格相等和块级声明可能改变运行时行为，保存前应检查改动。

#### 国际化资源与 RTL 布局

在 Problems 中运行工程检查，按 `@i18n/` 筛选，再点一条结果跳转到对应的 JSON、JSON5 或 ArkTS 源码。编辑器和工程检查共用 `code-linter.json5`。默认推荐规则包含下表中除混合语言外的七项，`i18n` 与 `plugin:@i18n/all` 可单独启用全部八项。`plugin:@i18n/recommended` 只启用七项推荐检查。

| 规则（前缀 `@i18n/`） | 默认级别 | 检查内容 |
| --- | --- | --- |
| `translation-not-provided` | 警告 | 当前语言缺少 `base` 定义的条目 |
| `redundant-translation` | 错误 | 当前语言定义的条目没有对应的 `base` 键 |
| `inconsistent-formatting-arguments` | 警告 | 参数序号、类型与出现次数，允许 `%2$d %1$s` 调换 `%s %d` 的显示顺序 |
| `quantity-translation` | 错误 | 目标语言 CLDR 基数复数类别是否齐全 |
| `inconsistent-array-length` | 警告 | `strarray` 的元素个数 |
| `hybrid-string` | 关闭 | 混用目标语言文字与其他文字，排除格式占位符和允许的词 |
| `left-right-attribute` | 警告 | 使用物理方向的属性，建议改用 `start` 和 `end` |
| `padding-margin-symmetry` | 警告 | 左右边距不对称 |

可使用 `@i18n/*` 设置整组级别，再覆盖个别规则。以下配置额外检查混合语言，允许保留产品名。

```json5
{
  ruleSet: ['recommended'],
  rules: {
    '@i18n/hybrid-string': ['warn', { allow: ['OpenHarmony'] }],
    '@i18n/inconsistent-formatting-arguments': 'error'
  }
}
```

检查器在同一个 `resources` 目录中按资源种类和名称配对各语言 `element/*.json`、`element/*.json5` 文件。编辑器缓冲区优先于磁盘。更改值时只重新计算受影响的键，行列从当前文本重新定位。新增或移除文件、变更规则会重建对应索引。只有工程包含从右到左书写的语言目录时，才对 `.ets` 的 `margin`、`padding`、`align` 等调用检查方向。

在诊断旁点灯泡可以复制 `base` 值、删除冗余条目或补全复数类别。同一组操作也可通过文件或工程批量修复执行。已有资源文件的单条修复与批量修复都只更新编辑缓冲，立即刷新工程报告，支持单步撤销。字符串的 `[TODO]` 标记保存在 `comment`，保留原值和已有说明。数组及复数占位项的标记保存在值开头，发布前应替换为实际译文。批量修复会删除冗余条目，请检查编辑结果并按需撤销。

若目标语言缺少整个资源文件，问题定位到 `base` 中的名称。点灯泡选择目标语言可创建对应的 `string.json`、`strarray.json` 或 `plural.json`。该操作需要逐项选择，批量修复只编辑现有文件。遇到格式错误的来源数据时，会暂停相应范围的翻译检查，避免误删已有译文。

### 语言服务的注册、组合和替换

[注册表](../crates/lsp/src/registry.rs) 为每个插件目录版本生成一份按语言和方法分组的有序索引。内置的 [ArkTS 与 Oxk](../plugins/arkts/extension.toml)、[C/C++](../plugins/cpp/extension.toml)、[Rust](../plugins/rust/extension.toml) 和[仓颉](../plugins/cangjie/extension.toml) 从随应用发布的清单注册。原生 `adapter` 同时核对内置插件 ID 和适配器 ID，普通扩展无法指定宿主命令。独立使用 `LspManager::new()` 时读取同一份内嵌清单。通过 `LspManager::with_plugins` 接入设置了 `Catalog.builtin_languages` 的宿主后，只使用已启用的目录条目。停用内置插件会释放相关服务并关闭对应的本地解析回退，重新启用后会同步仍打开的缓冲区。

[语言适配器](../crates/lsp/src/plugin.rs) 通过 `extensions`、`filenames` 声明新语言，内置文件类型保持原有标识。给已有语言扩展能力时，使用独立的提供方 ID 和 `targets`，无需再次声明扩展名。例如，下面的条目为 ArkTS、JSX 和插件语言 demo 提供补全及悬浮信息。

```toml
[[languages]]
id = "example.assist"
name = "Example Assist"
targets = ["arkts", "javascriptreact", "demo"]
priority = 20
exclusive = false
providers = ["completion", "hover"]
```

- `targets` 可以指向语言族 `arkts`、`typescript`、`cpp`、`json5`、`rust`、`cangjie`、`plaintext`，或更具体的 `ets`、`javascript`、`javascriptreact`、`typescriptreact`、`c`、`json`，也可以指向第三方语言 ID。一个文件同时匹配多个目标时只调用一次。Wasm 的 `Request.language` 为注册 ID，`Request.data.languageId` 为匹配的目标。外部服务器收到的 `didOpen.languageId` 保留文件实际语言，例如 `ets`。
- [分派器](../crates/lsp/src/dispatch.rs) 按 `priority` 降序选择，默认值为 0。同优先级的扩展先于内置服务，扩展之间按 ID 排序。悬浮、定义、重命名、签名和格式化采用首个有效响应。补全、诊断、引用、代码动作、内联提示、折叠及大纲合并各方结果并保留高优先级的重复项。设置 `exclusive = true` 的提供方返回非空结果时跳过后续提供方和本地回退，返回空列表或 `null` 时继续。每次文档请求最多访问 32 个扩展并合并 8,192 个条目。插件版本发生变化时丢弃旧响应。插件编辑校验失败会终止请求。
- `providers` 声明 Wasm 回调。外部进程使用 `server = true`、`process.language-server` 授权和宿主单独指定的插件 ID、提供方 ID、绝对路径及参数。可通过 `methods` 限制服务器提供的能力，包括 `completion`、`diagnostics`、`format`、`hover`、`signatureHelp`、`definition`、`references`、`rename`、`codeAction`、`inlayHint`、`documentHighlight`、`codeLens`、`implementation`、`linkedEditingRange`、`foldingRange`、`documentSymbol` 和 `workspaceSymbol`。同条目同时声明两种方式时，已声明的 Wasm 方法优先。外部服务器的工作区符号限定在匹配的打开文档或授权的工程清单内。显式声明 `workspaceSymbol` 可在首次搜索时启动服务器，省略 `methods` 时仅查询已连接且声明支持的服务器。
- [注册表单测](../crates/lsp/src/registry/tests.rs) 覆盖附加提供方的优先级、去重、空值、重新加载与授权范围。[内置服务](../crates/lsp/tests/builtin_sidecar.rs) 和 [外部服务](../crates/lsp/tests/plugin_sidecar.rs) 集成测试使用本地测试程序模拟真实的 Stdio JSON-RPC 会话。详见[插件宿主](module-plugin.md)。

### 光标高亮、引用计数与导入整理

- [语法选区](../crates/lsp/src/selection.rs)根据当前文本和 UTF-16 光标位置返回由内到外的选区。ArkTS、TypeScript、C++、CSS 和 HML 使用本地语法树，JSON5 使用对象与属性的范围。缺少语法支持时，编辑器沿用自身的选区操作。
- `CodeLens::display_line` 指定引用计数的显示行，`range` 仍指向声明。这样带装饰器的声明可以在首个装饰器上方显示引用计数，跳转时仍定位到符号。

- `documentHighlight` 返回文本、读和写三类范围。`linkedEditingRange` 仅在语言服务声明支持时启用，范围采用 UTF-16，修改前校验各段内容、边界和服务端提供的单词模式。移动光标会取消失效的请求。
- `codeLens` 和 `codeLens/resolve` 提供声明上方的提示。宿主识别引用和实现计数，其他提示只显示文本，不运行服务端指定的命令。没有对应服务时，脚本使用 OXC 的作用域和语义绑定计算文件内引用，区分词法遮蔽和不同组件的同名成员。点击本地计数会列出产生对应计数的实际位置。外部服务的引用计数请求排除声明，实现计数通过 `textDocument/implementation` 定位。
- 优化导入只请求 `source.organizeImports`。客户端校验当前文档的 URI、可选版本号和编辑范围，拒绝跨文件操作。ArkTS、TypeScript、JavaScript 的本地实现保留副作用导入和注释边界，整理兼容的相邻声明。C/C++ 依赖 clangd 提供相应的代码操作。
- 保存时先对原始文档整理导入，再应用允许自动执行的脚本检查修复。中间文本使用快照格式化，避免把针对旧内容的语言服务器编辑套在新内容上。

### 独立语法文件和代码片段

可以在清单中添加无执行代码的语言。扩展包内的 [语法示例](../examples/plugins/demo-tools/languages/demo.tmLanguage.json) 和 [片段示例](../examples/plugins/demo-tools/languages/demo.code-snippets) 可直接用于 [示例源文件](../examples/plugins/demo-tools/sample.demolite)。

```toml
[[languages]]
id = "demolite"
name = "Demo Lite"
extensions = ["demolite"]
line_comment = "//"
grammar_file = "languages/demo.tmLanguage.json"
snippet_file = "languages/demo.code-snippets"
patterns = { "constant.numeric" = '[0-9]+' }
```

- [语法模块](../crates/syntax/src/lib.rs) 支持内置 Tree-sitter、独立进程中的插件 Wasm 语法和查询。未配置 Tree-sitter 的插件可以使用 [TextMate JSON 解释器](../crates/syntax/src/textmate.rs)，支持 Oniguruma 表达式、捕获组、递归规则、动态结束边界与跨行上下文。
- [片段加载器](../crates/lsp/src/plugin/assets.rs) 接受 VS Code 格式的标准 JSON，支持 `prefix` 多别名、`body` 多行数组、`description` 和逗号分隔的 `scope`。与内联 `snippets` 重名的前缀使用内联内容。NSH 编辑器解析 `${1:name}` 与 `$0` 占位符，可用 Tab / Shift+Tab 跳转。按插件代次缓存片段，资源文件各以 512 KiB 为限。

### 第三方语法和符号

在语言的 `providers` 里声明 `semanticTokens`、`documentSymbol`，并获得当前工作区的 `editor.read-document` 授权。参考 [Rust 插件示例](../examples/plugins/demo-tools/src/lib.rs) 和 [SDK 类型](../crates/plugin-sdk/src/language.rs)。插件可以把兼容 Wasm 的 Rust 词法器或解析器编译到自己的模块中，IDE 无需新增对应语法依赖。

- **高亮**。NSH 高亮工作线程通过 `SyntaxService::highlight` 请求当前文本。插件收到 `Request.language`、`text` 和匿名 URI `open-deveco:current`，`target` 为空。示例中 `fn main()` 的前两个标记可表示为 `[{"start":0,"end":2,"scope":"keyword"},{"start":3,"end":7,"scope":"function"}]`。区间使用 UTF-8 字节偏移，左闭右开，按起点排序且不相交。支持 NSH 的捕获名及标准 LSP 标记类型。
- **LSP 编码**。直接实现协议的插件也可在 `Response.data` 返回 `{"data":[0,0,2,15,0,0,3,4,12,0]}`。每五个整数为增量行、增量列、长度、类型索引和修饰符位集。换行时列从 0 起算，列与长度按 UTF-16 码元计算，索引与位集以 `Request.data.legend` 为准。修饰符目前仅校验，颜色由类型决定。[解码器](../crates/syntax/src/semantic.rs) 校验字符边界、区间顺序、数值溢出与文档边界。单次最多 32,768 个标记。
- **大纲与搜索**。Wasm 的 `documentSymbol` 或经用户授权的语言服务器 `textDocument/documentSymbol` 可返回嵌套的 `DocumentSymbol[]` 或平铺的 `SymbolInformation[]`。结构面板依据 `children` 展开层级，跳转采用 `selectionRange`，缺失时使用 `range`。单次最多 4,096 个符号、32 层，名称最多 512 字节。[索引](../crates/lsp/src/plugin/symbols.rs) 只绑定当前文件，不采用插件返回的文件名。工作区符号搜索合并已分析的打开文档、授权的工程索引和内置结果，逐字输入查询不触发额外 Wasm 调用。打开文档使用实时缓冲区结果，覆盖同路径的磁盘记录。

### Lite Wearable 和 FA 关联文件

[本地提供器](../crates/lsp/src/lite.rs)补全 HML 标签、属性、事件、双花括号绑定和 CSS 媒体特征、样式属性。同目录同名的 JS、TS 文件由 Oxc 提取声明，打开文件优先使用内存中的编辑内容。HML 的 `class`、`id` 值与 CSS 选择器通过 Tree-sitter 进行双向定位。可从 CSS 的 `@import` 和 HML 的 `<element src>` 跳转到工程内的静态路径。样式导入最多遍历 32 个文件，单个文件上限 2 MiB，累计上限 8 MiB。支持悬浮、语法检查和保留内容的格式化，语法错误时保留原文。

JSON5 支持 `mock-config.json5` 和 `oh-package-lock.json5` 的结构校验。离线定义跳转可解析资源名、`srcEntry` 和页面配置。内置格式化保留注释。

### 工程文件索引

需要处理未打开文件时，在对应语言启用 `workspace = true` 和 `index_workspace = true`，并申请 `editor.read-document`、`editor.read-workspace`、`editor.index-workspace`。打开项目、文件树变化或插件重载时，宿主以 `LspService::set_workspace_files` 提交工程扫描清单，随后在后台调用 `index_workspace`。声明 `documentSymbol` 的语言可生成全工程符号结果。插件只接收单个文档的文本和匿名 URI，未打开文件的名称与磁盘路径均留在宿主。

[磁盘索引](../crates/lsp/src/plugin/index.rs) 限定于工作区内的常规 UTF-8 文件，跳过符号链接、隐藏路径、常见依赖和构建目录及二进制。内置语言文件也可由已授权的附加提供方索引。每个候选提供方独立检查授权，同一文件上的其他提供方不会继承读取权限。单文件最多 512 KiB，缓存上限为 1,024 个文档、16 MiB 源文本和 32,768 个符号。重新扫描时先清除可见结果，再根据内容复用未改变的文件，旧代次的工作线程不能覆盖新结果。

### 跨文档引用与重命名

语言默认仅接收当前文档。需要跨文档查找时，在该语言上设置 `workspace = true`，声明 `definition`、`references` 或 `rename`，并申请 `editor.read-workspace` 和 `editor.read-document`。跨文档重命名还需要 `editor.edit-workspace` 和 `editor.edit-document`。宿主完成工作区授权后，[适配器](../crates/lsp/src/plugin/workspace.rs) 才为声明的方法构造快照。

1. 范围限于同一工作区、同一个插件和同一语言。优先使用打开文档的最新内存内容。额外授权工程索引时，也纳入宿主清单里符合上述条件的未打开文档。最多 64 个文档，文本合计不超过 1 MiB。超限会终止请求，避免产生不完整的重命名。
2. 主文档由 `Request.text` 和 `data.textDocument` 表示，URI 为 `open-deveco:current`。其余文档位于 `data.workspaceDocuments`，每个元素包含 `uri`、`version`、`text`。跨文档请求的 `target` 为空。插件可使用 SDK 的 `workspace_definition`、`workspace_references`、`workspace_rename`，只能原样返回本次请求的 URI。
3. 重命名返回 `WorkspaceEdit.changes` 或 `documentChanges`。只接受文本替换，拒绝未知 URI、资源操作、版本冲突、重复文档、重叠或越界区间。所有位置均按 LSP UTF-16 行列换算。
4. 重命名窗口按文件预览每一处行列、旧文本和替换内容，确认时只提交已预览的变更。宿主通过 `WorkspaceEdit.snapshot` 记录各输入版本和内容，正数标识缓冲区版本，负数标识磁盘清单版本。提交前再次调用 `LspService::validate_workspace_edit`。任一输入修改、文件清单刷新、关页重开、授权变化或工作区切换均使快照失效。
5. 编辑器在一次状态更新内打开未打开的目标并应用整批替换，仅标记为已修改，由用户保存到磁盘。代码菜单可一次撤销最近一组插件编辑。撤销时自动关闭仅由此次重命名打开且未保存、未固定、未激活的标签。任一相关缓冲区被关闭或继续输入后将不再可用。

### 结构大纲

[结构分析](../crates/lsp/src/selection/structure.rs)区分声明的完整范围和名称的选择范围。使用 UTF-16 行列定位同一行中的多个成员。ArkTS 声明保留装饰器和可见性修饰符，JSON5 键可跳转到引号中的名称。ArkTS 中带子节点的 ArkUI 容器表达式（如 `RelativeContainer`、`Column`）作为 `component` 子符号挂在所属方法下，保留嵌套深度与容器名称的选择位置；普通叶子调用不进入结构树。

## 安全合规扫描与 WhiteScan

- **CodeScanner**：`LspService::code_scanner_status` 报告内置静态引擎、HarmonyOS SDK 与可选外部工具可用性。`LspService::scan_code` 按 `CodeScannerConfig` 选择的模块、类别和排除路径分析工程；类别包括隐私合规（剪贴板、位置、通讯录、相机、麦克风、媒体、设备标识等敏感 API 与权限审计）、安全漏洞（硬编码密钥、明文 HTTP、不安全加密算法、WebView 桥接、调试与 TLS 校验绕过、动态执行）和 API 合规（废弃 API、权限声明与原因）。发现项包含风险等级、位置、代码片段、可选建议修复、参考编号及可选的引擎上报执行轨迹；引擎不推断不存在的调用链，内置静态规则未上报轨迹时该字段为空。`LspService::export_code_scan` 仅输出工程相对路径的 JSON、SARIF 2.1.0、HTML 或 Markdown 报告，SARIF 导出的轨迹映射为 `codeFlows/threadFlows/locations`。
- **外部工具边界**：核心静态规则不依赖外部工具。可选的 SDK/专有扫描 CLI 通过 `open_deveco_core::ExternalCodeScanner` 与状态字段隔离，缺少 SDK 或外部工具时保持内置规则并返回明确状态，不执行未配置的外部进程。
- **WhiteScan**：`LspService::scan_whitescan` 按模块发现 `build-profile.json5`、`module.json5`、`router_map.json`、`oh-package.json5` 与源码，生成带模块、位置、原因、指令（`-keep-property-name` / `-keep-file-name` / `-keep-global-name` / `-keep`）的分类信任条目和无法静态解析的人工确认项；`LspService::merge_whitescan_rules` 与核心 `merge_whitescan_rules` 在保留注释、已有指令和其他内容的基础上维护单一受管块，支持幂等更新和 CRLF。

## 3. 独立测试验证

```bash
cargo test -p open-deveco-lsp -- --test-threads=1
```


[工程检查测试](../crates/lsp/tests/inspection.rs) 覆盖配置重载、作用域、路径过滤、未保存文档、UTF-16 修复范围、注释保留和格式化幂等性。

[协议回归测试](../crates/lsp/tests/builtin_sidecar.rs) 通过测试程序本身模拟两个真实子进程，覆盖语言标识、服务端配置回调、进程复用、切换工程与文本同步，无需 SDK。真实服务测试需要先准备对应的可执行文件，然后分别执行以下命令。

```bash
ARKTS_LSP_PATH="$PWD/target/debug/arkts-lsp" cargo test -p open-deveco-lsp --test arkts_lsp -- --ignored --test-threads=1
cargo test -p open-deveco-lsp --test rust_analyzer --test clangd -- --ignored --test-threads=1
OXK_PATH="$(command -v oxk)" cargo test -p open-deveco-lsp --test oxk -- --ignored --test-threads=1
```

## 插件 API 1.6

`LspService::refactor` 解析提供方，校验工作区和文档版本，以临时 URI 组织同语言快照。`Scope::resolve` 对照原文解析节点计划或文本替换，检查范围、重叠、无效更改和语法错误。每文件最多 256 项文本编辑，全计划最多 1024 项。编辑结果携带预览快照，提交前由 `validate_workspace_edit` 重新验证。插件调用只依赖语法服务，无需启动语言服务器。

## API 变更助手与系统能力检查

每个项目窗口通过 `LspService::set_workspace_product` 明确指定当前产品。编辑器的 API 兼容性诊断、代码操作和工程检查使用该产品的编译与兼容版本。未指定产品时使用 `default` 或首个产品。切换产品会重新检查当前文件、撤销旧的快捷修复候选并清空助手报告，保留模块筛选和内存设置。

在 **工具 → API 变更助手** 中选择模块、起始版本和目标版本，点击 **开始扫描**。版本列表来自已配置 SDK 的设备描述和包信息，也包含工程声明的 API 等级。保存根 `build-profile.json5` 时，如果活动产品的编译或兼容等级改变，助手会按变更前后的范围扫描工程。设置中的内存预算用于限制源文件和保留的结果，默认 3072 MB。

`LspService::api_migration` 扫描选中模块的 `src` 目录，已打开的文档优先采用编辑器缓冲区。报告按模块分组，点击条目可定位到文件、行和列。扫描可取消，切换工程会废弃旧任务。版本对比使用本机声明和注解。若只安装当前 SDK，助手可推断带版本标签的变化，无法还原已从当前 SDK 删除的声明或旧签名。

- ArkTS 和 TypeScript 通过导入解析 SDK 声明，支持 Kit 转导出和本地别名。索引根据文件修订更新，读取 `@since`、`@syscap`、`@deprecated`、`@useinstead`、权限、元服务及跨平台标签。
- 设备集合取自模块清单或 `syscap.json`。检查每个有本地定义的设备及自定义能力增删项，报告缺少所需能力的设备。未知设备缺少比较依据时不推断缺失。
- 使用 **Alt+Enter** 为可独立包裹的表达式添加匹配的 `canIUse` 分支，或按声明中的建议替换同一接收者上的名称。需要更换对象或调用方式时保留迁移提示。保护条件不会消除权限要求或让编译 SDK 支持未来的 API。
- 原生检查解析包含的 SDK 头文件和直接调用，并读取 NDK 的库与头文件能力映射。安装对应的两个版本时可比较能力变化。宏展开、间接调用和复杂重导出仍需人工核对。


API 变更扫描允许在返回 `ApiMigrationReport` 时附带 `changes`：对每个文件中互不重叠的 `canIUse` 包裹与废弃 API 替换快速修复，应用到一个完整文件快照，生成带 `before`/`after` 的 `MigrationChange`。仅权限相关问题归为 `Permission` 类别，其余归为 `API`；共享界面据此提供代码级批量预览与应用。扫描仍遵守内存预算与取消标记，单个文件内重叠的修复会跳过较后项以避免冲突。

## 原生导航与接口编译

[原生互操作符号](module-interop.md)支持从 ArkTS 跳转至对应实现，以及从实现反查用法。

Rust 和 CMake 使用 Tree-sitter 提供本地结构，仓颉使用词法分块。`.idl` 和 `.taihe` 使用独立解析器提供高亮、大纲、折叠、诊断和本地导入导航。

保存 `.idl` 或 `.taihe` 后，右键单击项目树中的文件或在命令面板选择“生成接口代码”。SDK 可指向包含 `default/openharmony` 的根目录或 OpenHarmony 目录。输出位于工程的 `build/generated/<源文件相对路径>/`，重新生成会替换该目录，请将自行编写的实现放在其他位置。编译失败时保留上次成功结果，定位信息进入问题面板。

- IDL 通过 `toolchains/idl` 分别生成 TypeScript 接口和 C++ Stub、Proxy。
- Taihe 通过 `toolchains/taihe/bin/taihec` 生成 ABI、C++ 接口与实现模板。IDE 追踪本地导入，按目录结构投影函数、结构体、接口、枚举和联合类型的 ArkTS 声明。SDK 提供 `ani-bridge` 后端时同时生成 ANI 桥接代码。完整语义和平台注解由 SDK 校验。

## ArkTS 编辑与 SDK 文档

[`source`](../crates/lsp/src/source/) 在一次请求内解析 OXC 语法树并收集组件、方法、字段和词法绑定。提取组件时，普通字段作为属性传入，读取的状态生成 `@Prop`，需要回写的状态生成 `@Link`。无法确定类型的局部变量须先显式标注。移动时调整相对导入、导出和动态导入的字面量，保留原先省略扩展名的写法。路由和模块配置通过 JSON5 结构补丁更新。

实现和类型跳转、调用与类型层级使用当前语言启用的原生 LSP 服务。在没有服务结果时，ArkTS 和 TypeScript 使用本地声明、继承与调用关系。离线匹配不具备完整的跨模块类型推导，同名方法可能有多个候选项。

API Reference 从已保存的 SDK 路径读取 `ets/kits` 和 `ets/api` 中的声明及 Kit 关联。查询使用与工程产品编译等级匹配的 OpenHarmony 和 HMS 目录。未指定编译等级时可传入 SDK 管理器启用的版本。直接指定 `ets` 目录时也会核对版本。未标明版本的单套 SDK 可以直接查询，已知版本与请求等级不符时则提示配置 SDK。

首次查询生成内存索引，后续按名称和模块匹配，优先显示精确命中和前缀命中，最多返回 100 项。切换 SDK 路径、变更声明目录或更新 SDK 包信息后，下一次查询重建索引。SDK 管理器在原路径升级组件时会重新配置语言服务，使旧索引失效。未找到声明时不缓存空索引。

## Kit 助手的 SDK 信息和代码编辑

从 `@kit` 导出跟踪到 SDK 成员声明，读取 `@since`、`@syscap` 和 `@permission`。模板的最低版本与 SDK 声明取较高值。文档中的备选权限仅供展示，避免把多个可选权限一并申请。

插入时使用 ArkTS 语法树定位包含 `build()` 的组件。成员放在 `build()` 前，界面子节点放进构建器。复用已有导入或生成命名导入，遇到绑定冲突会停止并报告原因。编辑坐标采用 UTF-16。语言插件可在现有 `snippets` 中用 `@kit.ArkUI/示例名称` 作为标签，将代码作为界面片段添加到已存在的分类。插件片段不会自动改写权限清单。

## C/C++ 编辑辅助

在 C/C++ 文件中使用“导航 → 切换头文件与源文件”或 `Alt+O`（macOS 的 DevEco 键位方案使用 `F10`，VS Code 方案使用 `Control+Option+Shift+O`）。语言服务先向已启用的 clangd 请求 `textDocument/switchSourceHeader`，再查找同目录、同名文件及直接包含关系。所有候选结果均受当前工作区文件清单限制。

“导航 → 包含层次结构”从当前文件打开右侧层次结构面板。默认显示包含它的文件，可切换到它包含的文件。树会标记循环并停止继续展开该分支，支持展开、折叠、刷新和跳转。双击节点打开文件，开启“单击跳转”后点击一次即可打开。索引使用未保存的缓冲区、Tree-sitter 识别的字面量包含指令、clangd 文档链接和 `compile_commands.json` 的包含目录。宏生成的头文件名、工程外的系统库和未纳入工作区的文件不会作为本地跳转目标。

编辑器的“生成”菜单提供构造函数、Getter、Setter、成对生成、Copy/Move Members 与 NAPI Binding。构造函数和访问器选择类或结构体的字段后，[成员解析器](../crates/lsp/src/cpp/members.rs)为当前文档生成 `WorkspaceEdit`。Copy/Move Members 只需类或结构体，为尚不存在的拷贝/移动构造函数和赋值运算符写入 `= default` 声明及定义（存在实现文件时分开写入）。操作保留已有缓冲区的未保存修改，提交前复核两个文件的文本。仅支持可安全解析的非模板类或结构体，跳过静态字段、数组和位域，常量字段不生成 Setter。

NAPI Binding 从光标所在自由函数生成 `napi_value` 回调、参数读取、返回值转换和属性注册脚手架，并向模块已有的 `types/lib<名称>/index.d.ts` 追加对应的 `export const` 声明。只支持可映射的基础类型、`bool`、`std::string` 与 `napi_value`；指针、可变参数、重载与已有回调名会明确报告为不可用。已有 `napi_define_properties` 列表会安全追加描述项并调整计数；未包含注册代码时生成完整的 `Init` 与模块注册脚手架。

“重构”菜单与编辑器上下文菜单提供 [C++ 重构](../crates/lsp/src/cpp/refactor.rs)：Define Inline（把实现文件中的成员定义移入头文件类内并替换对应声明）、Define Outline（把头文件类内联成员移入对应源文件，保留签名与换行风格）、Expand Auto Type（从字面量、构造表达式、`make_unique`/`make_shared`、类型转换及同文件符号推断类型）、Extract Variable、Inline（局部变量或单一 `return` 函数）、Extract #define、Swap If Branches、Convert Raw String、Add using namespace 与 Remove using namespace。跨文件变换使用成对的头/源文件编辑；无法推断类型、无法安全求值、目标已存在或选择不完整时返回具体校验错误，不写入部分结果。Extract Variable、Extract #define 和 Add using namespace 在输入名称的对话框中提交。编辑器 `Alt+Enter` 的代码动作列表会合并 clangd 返回的快速修复和当前光标可用的本地 C++ 重构（其中 Expand Auto Type 与 Swap If Branches 作为首选动作），无法应用的重构不会出现在列表中。

Clang-Tidy 通过 `.clang-tidy` 配置启用。语言服务启动 clangd 时附加 `--clang-tidy`，把 clangd 推送的 Clang-Tidy 诊断规范化为 `clang-tidy/<check>`；编辑器的代码动作继续使用 clangd 的快速修复。Clang-Tidy 规则在 Code Linter 中归入“C/C++ Clang-Tidy”分组，[工程检查](../crates/lsp/src/inspection.rs)对非打开文件通过 NDK 或 PATH 中的 `clang-tidy` 执行检查，并通过 `fix_lint_findings` 汇总 clangd 快速修复。

新建类和 CMake 目标更新见 [C++ 工程辅助](module-cpp.md#编辑与新建)。

## Postfix 补全、实时模板与 ArkUI 智能编辑

`postfix` 模块提供 `.if`、`.else`、`.for`、`.fori`、`.forof`、`.log`、`.var`、`.let`、`.const`、`.return`、`.await`、`.not`、`.null`、`.nn` 等后缀补全，支持成员链、调用链与下标接收者，并允许用户在自定义偏好中通过 `$EXPR$` 覆盖或追加模板。补全列表在输入 `.` 后同时给出当前接收者的后缀候选。`templates` 模块实现多语境实时模板运行时，支持 `$SELECTION$`、`$END$`、`$CLASS_NAME$`、`$FILE_NAME$`、`$PROJECT_NAME$`、`$$` 转义以及 `${1:默认值}` / `$1` / `$0` 制表位；自定义模板的 `$VAR$` 变量按配置的默认值展开并依照变量停靠顺序生成制表位，重复变量共享同一制表位索引，转义美元不参与变量替换。默认模板覆盖 ArkUI 页面、ArkUI 组件、ArkTS 类、接口、函数、语句、表达式与 TypeScript 八个语境组，自定义实时模板按语言合并到同一目录，并携带其 `reformat` 偏好供编辑器和模板目录插入路径使用。`statement` 模块实现 Complete Current Statement，根据未闭合定界符补全括号、花括号与分号，并在控制语句或代码块后换入缩进行。

`source` 模块新增 ArkUI `Wrap With`（`Column` / `Row` / `Stack` / `Flex` / `Scroll` / `If` / `ForEach` / `@Builder`）与 `Remove Wrap`，选择或光标所在的组件树经解析模型确认后包裹或剥离容器。`Generate ArkTSDoc` 为类、组件、接口、方法或属性生成含 `@param` / `@returns` 的文档注释；`Introduce Parameter Object` 将方法参数替换为接口对象并更新方法体内的引用；`Apply Code Linter Code Style` 应用全部 Code Linter 快速修复；`Create Resource` 支持显式选择 `string` / `color` / `float` 类型与限定词目录，写入对应 `element/<kind>.json` 并原位替换为 `$r('app.<kind>.<name>')`。以上动作同时作为编辑器 `Alt+Enter` 意图和重构/生成菜单入口暴露。

## Quick Documentation、Quick Definition 与 Type Info

`LspService` 提供结构化文档扩展接口，同时保持原有 `hover` / `goto_definition` / `signature_help` 兼容：

- `documentation(path, content, pos)` 返回 `DocumentationInfo`（标题、签名、摘要、参数、示例、声明位置、符号链接与 `DocMetadata`）。`crates/lsp/src/source/docs.rs` 统一解析 ArkTSDoc 注释中的 `@since`、`@syscap`、`@permission`、`@atomicservice`、`@form`、`@crossplatform`、`@deprecated`、`@param` 与 `@example`，并把 `{@link ...}` 转为 `symbol:` 内部 Markdown 链接。未提供结构化数据的后端回退到 `hover` 内容并提取其中的元数据标签。
- `documentation_for_symbol(path, symbol)` 在离线工作区与 SDK 索引中按符号名解析声明，供文档内链接跳转和 Back / Forward 历史使用；支持限定名称与同名父级优先匹配。
- `quick_definition(path, content, pos)` 返回主声明先于实现的 `QuickDefinition` 源码片段列表（含文件、标识符范围、语言、1-based 起始行与声明种类），供快速定义浮层的多实现选择器与语法高亮只读预览使用。SDK `.d.ets` 声明同样参与索引。
- `type_info(path, content, pos)` 在本地 AST/语义作用域上推导字面量、标识符、成员、调用、二元/条件/断言与 `await` 表达式类型；导入的 SDK/工作区成员通过索引声明签名中的返回类型回退。
- `signature_help` 在本地 `(` / `,` 触发之外支持光标位于任意实参位置的手动查询；本地开放文档未命中时使用索引中的声明与重载集合，并解析参数文档。
## Gutter 语义标记

`LspService::gutter_tests`、`gutter_previews` 与 `gutter_navigation` 返回当前内存缓冲区的行号栏标记，不依赖已保存文件或外部语言服务。`crates/lsp/src/source/gutter.rs` 使用 OXC 索引解析 ArkTS/TypeScript 的 Override、Implemented、Subclass 与 Supermethod 关系，并在查询时先解析当前文档，若无类型声明则立即返回；随后按类型与父级标识符子串预过滤候选工作区文件，再调用 `Model::parse`。`crates/lsp/src/cpp/gutter.rs` 使用 Tree-sitter C++ 解析头文件/源文件的声明与定义配对、类继承与方法重写。`crates/lsp/src/gutter.rs` 与 `crates/lsp/src/oxc_engine/folding.rs` 通过线程局部 `tree_sitter::Parser` 复用解析器实例以降低重复初始化开销。每个目标携带文件与 UTF-16 范围，UI 在单目标时直跳，多目标时弹出选择器。

## 深度插件 CodeInsight 扩展点

- **`index.provider`（SQLite 持久化 Stub 索引）**：[stub_index.rs](../crates/lsp/src/plugin/stub_index.rs) 使用 `rusqlite`（WAL 模式）持久化按文件内容指纹、插件版本与 `stub_version` 追踪的索引键，支持打开/保存/文件监听增量失效与无唤醒工作区符号查询。
- **`lsp.read` 跨语言语义桥**：[lsp_bridge.rs](../crates/lsp/src/lsp_bridge.rs) 为插件提供只读、非重入的内置语义桥（定义、引用、悬浮、文档符号），仅返回规范化后的活动工作区内部路径。
- **`inspection.provider` 与 Inspect Code**：插件检查规则纳入 `load_lint_rules`、`save_lint_rules`（持久化 `code-linter.json5` 自定义规则级别/开关）、`lint_selection` 分组筛选、`fix_lint_findings` 局部修复与 `// noinspection` / `// codelinter-disable-next-line` 行内抑制。
- **跨文件 `codeAction` 与深度编辑器扩展**：具备 `workspace = true` 与 `editor.read-workspace` / `editor.edit-workspace` 权限的插件可产出多文件 `WorkspaceEdit`（带快照校验与预览）及命令型 `IntentionAction`（`execute_code_action` / `resolve_code_action`）；同时支持插件 `completionItem/resolve`、`completion.weigher` 排序权重、`codeInsight.liveTemplate` / `codeInsight.postfixTemplate` 与 `editor.typedHandler` / `editor.enterHandler`。
