# 独立语法服务

[open-deveco-syntax](../crates/syntax/src/lib.rs) 只依赖核心契约和解析库。桌面宿主将同一实例注入编辑器与语言插件适配器。打开文件即可高亮，SDK、工程索引和语言服务可在随后就绪。ArkTS 类型推导、补全与导航见 [LSP 模块](module-lsp.md) 和 [ArkTS 原生服务](arkts-server.md)。

[鸿蒙宿主](module-harmonyos.md)保留内置 Tree-sitter 和 TextMate 解析，构建时排除独立的 Wasm 语法进程及其运行时。

## 语言选择

内置解析器列表和文件类型映射在 [builtin.rs](../crates/syntax/src/builtin.rs)。`SyntaxService::language_for_path` 选择高亮模式，`LanguageId` 选择语义服务。例如 `.tsx` 与 `.ts` 分别使用 TSX 和 TypeScript 语法，共享同一工程的 tsrs 进程。

| 语法名 | 文件示例 |
| --- | --- |
| `arkts` | `.ets`，使用 tree-sitter-arkts 和 [oxk-zed 177d6cc 的高亮规则](../crates/syntax/queries/arkts/highlights.scm)（[MIT](../crates/syntax/queries/arkts/LICENSE)） |
| `typescript`、`tsx`、`javascript`、`jsx` | `.ts`、`.mts`、`.cts`、`.tsx`、`.js`、`.mjs`、`.cjs`、`.jsx` |
| `c`、`cpp`、`rust`、`go`、`java`、`python` | `.c`、`.h`、`.cpp`、`.rs`、`.go`、`.java`、`.py` 等 |
| `cangjie`、`cmake` | [仓颉](../crates/syntax/queries/cangjie/grammar.json) 与 [CMake](../crates/syntax/queries/cmake/grammar.json) 使用内置 TextMate 词法规则，覆盖 `.cj`、`CMakeLists.txt` 和 `.cmake` |
| `json`、`json5`、`yaml` | JSON 使用专门的解析器。JSON5 和 JSONC 用 JavaScript 对象语法着色，由语言服务校验配置 |
| `hml` | `.hml` 使用 HTML 语法树并单独标注双花括号绑定和事件回调 |
| `html`、`css`、`bash` | `.html`、`.css`、`.sh` 和 `.bash`。HTML 内的 script 和 style 使用独立查询 |
| `markdown` | `.md`、`.markdown`、`.mdown`、`.mkd`、`.mkdn`、`.mdx`；使用 `tree-sitter-md` 与 `markdown_inline` 注入高亮，支持代码块语言注入、折叠与标题大纲 |
| `toml` | `.toml` 与 `Cargo.lock`；使用 `tree-sitter-toml-ng`，支持表与数组折叠及表大纲 |

## API 1.5 插件

要给新的扩展名套用现有语法，在 `[[languages]]` 设置 `grammar = "typescript"` 等内置名称即可。插件可以单独替换任意查询。要提供自己的解析器，使用 [Tree Notes](../examples/plugins/tree-notes/extension.toml) 的结构。

```toml
api_version = "^1.5"
permissions = ["editor.read-document"]

[[languages]]
id = "tree_notes"
name = "Tree Notes"
extensions = ["tnotes"]
grammar = "tree_notes"
grammar_wasm = "tree-sitter-tree-notes.wasm"

[languages.queries]
highlights = "queries/highlights.scm"
folds = "queries/folds.scm"
outline = "queries/outline.scm"
injections = "queries/injections.scm"
brackets = "queries/brackets.scm"
indents = "queries/indents.scm"
textobjects = "queries/textobjects.scm"
```

- `grammar_wasm` 使用 Tree-sitter 的核心 Wasm 语法模块，导出 `tree_sitter_tree_notes`。插件命令另用 Rust SDK 的 Wasm Component 和 `invoke-v1`。
- 原内联 `languages.highlights` 改为 `languages.queries.highlights`，值是包内 UTF-8 文件路径。`@keyword`、`@function.method` 等捕获名供主题映射，`@_` 前缀供查询内部使用。
- `@fold` 捕获多行节点。`@item` 包裹 `@name`，`(#set! kind "class")` 指定符号类型。按节点范围计算父级和大纲深度。折叠行从 0 开始，大纲行从 1 开始。符号使用从 0 开始的行和 UTF-16 列，着色片段使用 UTF-8 字节区间。
- `@injection.content` 的语法来自 `@injection.language` 或 `(#set! injection.language "arkts")`。仅允许注入内置语法，每次最多 64 个片段和 3 层嵌套。
- 选择 `grammar_file` 或 `patterns` 的插件使用 TextMate JSON 规则子集与 Oniguruma。支持本地仓库、递归、捕获、环视、反向引用和跨行块，不能同时声明 Tree-sitter 语法。可选的 `semanticTokens` 结果支持字节区间或 LSP 相对编码。

## 结构查询和只读语法树

| 查询文件 | 捕获与用途 |
| --- | --- |
| `brackets` | 同一匹配中的 `@open` 与 `@close` 定义一对括号 |
| `indents` | `@indent` 定义缩进区间，可用 `@end` 或 `@outdent` 标出结束位置 |
| `textobjects` | `@function.around`、`@entry.inside` 等捕获提供结构选择区间 |
| `runnables` | `@run`、可选 `@run.name` 和 `(#set! command "example.demo-tools.functions")` 生成操作。必须授权读取文档，命令只能来自同一个插件 |

[查询示例](../examples/plugins/demo-tools/languages/runnables.scm)将 `.demots` 函数绑定到命令。插件可调用 `host::syntax_tree("plugin:demots")` 或传入 `arkts` 等内置语法名称。需要 `syntax.read` 与 `editor.read-document`。宿主只为当前请求提供文档，复用已有树，按需返回最多 4096 个具名节点。节点含父索引、字段名、语法种类和 UTF-8 字节范围。超限直接报错。Wasm 语法使用独立工作进程，同一文档锁覆盖解析与节点读取。高亮请求无需序列化语法树。

## 生命周期与限制

[引擎](../crates/syntax/src/engine.rs) 复用编译后的查询和上一棵语法树。变更按字节级公共前后缀扫描并回退至 UTF-8 标量边界，计算安全的 `InputEdit`。相同文本的多个查询复用快照。按最近使用顺序最多缓存 12 个语法实例。内置语法输入上限为 2 MiB，插件为 512 KiB。每份查询结果最多 32,768 个着色区间、4,096 个折叠和 4,096 个大纲符号。

宿主校验相对路径、摘要、授权和目录代号。插件语法模块最大 12 MiB。宿主只以当前 IDE 程序和 `--syntax-worker` 参数运行[子进程](../crates/syntax/src/worker.rs)，经长度帧发送语法、查询和文档。初始化限时 30 秒，单次解析限时 3 秒。协议错误和超时会终止子进程。重新加载插件后重建相应缓存。工作进程隔离故障，不提供操作系统级文件系统沙箱。

## 验证

```sh
cargo test -p open-deveco-syntax -- --test-threads=1
scripts/test-grammar.sh
scripts/test-plugin.sh
```

[语法构建脚本](../scripts/build-plugin-grammar.sh)需要 Tree-sitter CLI、Node 和 Emscripten 或带 Wasm 后端的 Clang 与 wasm-ld。集成测试覆盖中文符号、注入的 ArkTS、增量编辑、停用插件及损坏模块重载。Rust 插件示例另需 `wasm32-wasip2` 目标。

## 插件 API 1.6

`SyntaxService::syntax_tree` 从同一次解析提取最多 4096 个命名节点，保留父节点序号、字段、类型和 UTF-8 区间。`SyntaxStructure::has_syntax_errors` 反映根节点的错误状态，增量修复后重新计算。宿主在接受[节点编辑](module-plugin-sdk.md#api-16-的节点级重构)前重解析候选文本，语法层不提交编辑。

为支持 5,000 行以上的大型文件与未命名标记/注释/空白分析，`SyntaxService` 额外提供三项宿主侧增量查询原语（原生与 Wasm `--syntax-worker` 均受支持，不再受整树 4,096 节点上限限制）：

- `SyntaxService::syntax_query`：在指定 UTF-8 字节区间上直接执行 Tree-sitter `.scm` 查询并按 `max_matches` 截断。
- `SyntaxService::syntax_node_at`：按字节偏移查找最深 CST/AST 节点，通过 `include_unnamed` 和 `include_trivia` 控制是否暴露未命名标记、注释与空白 trivia。
- `SyntaxService::syntax_subtree`：按节点 ID 或字节区间提取有界前序子树（支持 `depth`、`max_nodes`、`include_unnamed` 与 `include_trivia`）。

## Gutter 测试与预览解析

`SyntaxService::lexical_ranges` 为工作区文本搜索返回注释与字符串字面量的 UTF-8 字节区间，模板插值仍按代码处理；无语法支持的文件路径返回 `None`。内置 Tree-sitter 语法与 TextMate 语法分别从语法树和作用域 token 提取区间，`SyntaxManager` 通过 `SyntaxService::gutter_tests` 和 `gutter_previews` 在现有增量 Tree-sitter 文档上提取行号栏标记，内部通过 `with_document_tree` 仅读取增量语法树而跳过完整查询集合，不读取磁盘快照。ArkTS/TypeScript 解析 `describe`/`it` 及 `@Entry`/`@Preview` 装饰器，Rust 解析 `#[test]` 等测试属性，C/C++ 解析 `TEST`/`TEST_F`/`TEST_CASE` 等宏。行号和列使用零基行列，未保存的编辑在同一解析快照上持续更新。
