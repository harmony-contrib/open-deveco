# Open-DevEco Rust 插件 SDK

本 SDK 供插件作者在 IDE 仓库之外编写 Rust 插件。运行时代码编译成 WebAssembly 组件，宿主通过 [WIT 接口](wit/extension.wit) 调用。只提供主题、文件类型或片段的插件可以省略 Rust 和 Wasm。

## SDK、宿主与 WIT

编写插件只依赖 `open-deveco-plugin-sdk`。应用通过 `open-deveco-plugin` 提供 Wasmtime、本机安装目录和权限管理。两者分别复用 `open_deveco_core::plugin` 的请求与响应，插件构建无需启用 Core 的 `ide` 特性。

WIT（WebAssembly Interface Types）约定组件入口 `invoke-v1` 接收一个字符串，返回成功字符串或错误字符串。SDK 在编译 Wasm 时生成绑定，把 JSON 解码为 Rust 类型并分发到 `Extension`。作者实现回调，再调用一次 `register_extension!` 即可。添加命令、主题或右键菜单无需手写 WIT。

## 第一个命令

在 `open-deveco/` 旁新建 `my-tools/`，准备以下三个文件。示例把选中的文本转为大写。

### `Cargo.toml`

```toml
[package]
name = "my-tools"
version = "0.1.0"
edition = "2024"

[lib]
name = "extension"
crate-type = ["cdylib"]

[dependencies]
open-deveco-plugin-sdk = { path = "../open-deveco/crates/plugin-sdk" }
```

### `extension.toml`

```toml
id = "example.my-tools"
name = "My Tools"
version = "0.1.0"
schema_version = 1
api_version = "1"
component = "extension.wasm"
permissions = ["editor.read-selection", "editor.replace-selection"]

[[commands]]
id = "example.my-tools.uppercase"
title = "Uppercase"
titles = { zh-CN = "转为大写", zh-TW = "轉為大寫", ru = "В верхний регистр" }
when = "editor.hasSelection"
enable_when = "!editor.readOnly"

[[menus]]
location = "editor.context"
command = "example.my-tools.uppercase"
group = "edit"
order = 10
```

### `src/lib.rs`

```rust
use open_deveco_plugin_sdk::{Extension, Request, Response, register_extension};

struct MyTools;

impl Extension for MyTools {
    fn command(request: Request) -> Result<Response, String> {
        match request.command.as_str() {
            "example.my-tools.uppercase" => Ok(Response {
                replace_selection: Some(request.selection.to_uppercase()),
                ..Response::default()
            }),
            _ => Err("Unknown command".into()),
        }
    }
}

register_extension!(MyTools);
```

## 编译和加载

在 `my-tools/` 执行以下命令，或先用 `ode-plugin init my-tools` 生成骨架。

```sh
rustup target add wasm32-wasip2
ode-plugin build my-tools --release
ode-plugin check my-tools
ode-plugin dev my-tools --watch
```

`ode-plugin build` 编译 `wasm32-wasip2` 组件并复制到清单声明的 `component`；存在 `grammar.js` 时同时构建 Tree-sitter `.wasm`。`ode-plugin dev --watch` 监听源目录，保存并重建后自动写入插件配置目录，IDE 会热重载已安装的本地插件并保留打开中的插件面板。通过 IDE 的插件管理入口或 `dev` 安装包含清单的目录，检查权限并启用。打开可编辑文件，选中 `abc` 后执行右键命令，结果应为 `ABC`。Windows PowerShell 同样使用上述 CLI，无需手工复制组件。

## 可实现的回调

在 `[[languages]]` 的 `providers` 中声明需要的语言能力，并在 `impl Extension` 中覆盖对应方法。所有语言回调需申请 `editor.read-document`。格式化、重命名和代码操作另需 `editor.edit-document`。

| 清单字段 | Rust 方法 | 结果 |
| --- | --- | --- |
| `completion` | `completion` | `Vec<Completion>` |
| `diagnostics` | `diagnostics` | `Vec<Diagnostic>` |
| `hover` | `hover` | `String` |
| `format` | `format` | 完整文档 `String` |
| `definition` | `definition` | `Option<Range>` |
| `references` | `references` | `Vec<Range>` |
| `rename` | `rename` | `Vec<TextEdit>` |
| `codeAction` | `code_actions` | `Vec<CodeAction>` |
| `signatureHelp` | `signature_help` | `Option<SignatureHelp>` |
| `inlayHint` | `inlay_hints` | `Vec<InlayHint>` |
| `foldingRange` | `folding_ranges` | `Vec<FoldingRange>` |
| `semanticTokens` | `semantic_tokens` | `Vec<SemanticToken>` |
| `documentSymbol` | `document_symbols` | `Vec<DocumentSymbol>` |

文档符号等 LSP 位置使用从零开始的行号和 UTF-16 列号，区间为左闭右开。语义高亮 `SemanticToken` 则使用文档内的 UTF-8 字节偏移，必须按起点递增、互不重叠并落在字符边界。命令可以用 `Panel::new(title, text).row(label, value).into()` 返回结构化面板。

默认只提供当前文档。跨文件跳转、引用和重命名需要在对应 `[[languages]]` 内声明 `workspace = true`，并在清单根级申请 `editor.read-workspace`。重命名还需 `editor.edit-workspace`。覆盖 `workspace_definition`、`workspace_references` 或 `workspace_rename` 可接收同一工作区中已打开的同语言文档 `Vec<WorkspaceDocument>`。当前文档仍通过 `request.text` 提供。返回 `Location` 或 `WorkspaceEdit` 时使用 `CURRENT_DOCUMENT` 或本次请求提供的文档 URI，不能自行构造文件路径或复用上次的 URI。

要为宿主自定义扩展点提供实现，在 `[[extensions]]` 中声明 `id`、`point`、`version` 和 `executable = true`。宿主按扩展点名称和版本选择贡献项。插件在 `Extension::provider` 中按 `request.command` 匹配贡献项 ID，通过 `handle_provider` 将输入和输出映射到双方约定的 Rust 类型。扩展点需要宿主调用方才能生效。

## 1.5 版的主动调用

`open_deveco_plugin_sdk::host` 通过可选的 WIT 导入 `host-call-v1` 发起同步调用。清单中同时声明权限和访问范围。以下片段应放在首个 `[[commands]]` 之前。

```toml
api_version = "^1.5"
permissions = ["workspace.read", "workspace.write", "project.read", "host.events"]
[host]
read = ["entry/src"]
write = ["generated"]
persistent = true
```

在一个命令中统计文件，并写入新的报告。示例要求工程里已经有 `entry/src` 和 `generated` 两个目录。

```rust
use open_deveco_plugin_sdk::{host, json, Response};

fn report() -> Result<Response, String> {
    let project = host::project()?;
    let count = host::list_dir("entry/src")?.len();
    let text = format!("{} has {count} entries", project.name);
    host::write_file("generated/report.txt", &text)?;
    host::emit("report.created", &json!({ "count": count }))?;
    Ok(Response { message: Some(text), ..Response::default() })
}
```

- `host::context()` 提供本次调用的插件 ID、代际、工作区是否打开、请求种类和命令 ID。`host::log(message)` 写入一行诊断日志。不要记录用户内容或密钥。
- `host::project()` 使用 `project.read` 读取内存中的工程、模块与构建目标，不含目录或工具链路径。`host::read_file(path)` 和 `host::list_dir(path)` 要求 `workspace.read` 与 `host.read`。路径从工作区根目录开始，用 `/` 分隔。
- `host::syntax_tree("arkts")` 或 `host::syntax_tree("plugin:demots")` 对当前请求的非空文档文本进行只读解析。需要同时申请 `editor.read-document` 和 `syntax.read`。文本上限 512 KiB，节点上限 4096。用 `host::children(&tree, index)` 或 `host::ancestors(&tree, index)` 遍历，通过 `node.text(&request.text)` 提取源码。节点范围是 UTF-8 字节偏移。
- `host::write_file(path, text)` 只允许显式命令在 `host.write` 范围内新建源码或资源文件。写入立即生效，后续步骤失败也不会自动撤销。需要维护内部状态时首选 `Storage`。
- 在根级权限数组加入 `network.https`，在 `[host]` 加入 `hosts = ["example.org"]` 后，可用 `host::get("https://example.org/data")?` 获取 UTF-8 文本，或用 `host::download(url)?` 获取字节。`host::request(HttpMethod::Post, url, &[("Authorization", "Bearer …"), ("Content-Type", "application/json")], Some(body))?` 以及 `host::post`/`put`/`delete` 支持 GET/POST/PUT/DELETE；仅允许安全白名单请求头，每次调用最多 8 个请求，流式响应上限 1 MiB。插件不能设置 `Host`/`Cookie`、跟随重定向或指定输出路径。
- `host::emit(topic, &data)` 需要 `host.events`。接收方通过 `plugin.events` 声明来源与主题，在 `Extension::event` 区分 `request.data["point"]` 为 `"ide.events"` 或 `"plugin.events"`。跨插件通知携带 `source`、`topic` 和 `data`。
- `persistent = true` 仅用于可丢弃的内存缓存。UI 快速调用并发时会立即返回忙碌错误；后台任务通道按插件排队。错误、超时、插件重载、禁用或代际切换都会使缓存失效。持久化数据仍需 `storage.private`。

### 补充已有语言与编辑器标记

`[[languages]]` 使用 `targets = ["arkts"]` 与 `providers = ["completion"]` 可以为已有语言添加补全。这类声明省略 `extensions` 和 `filenames`。在 `Extension::completion` 里按 `request.language` 区分提供方 ID。

声明 `ui.editorAnnotations` 版本 1、`executable = true`、`config = { extensions = ["demo"] }` 并授予 `editor.read-document` 后，实现 `Extension::annotations` 返回 `Vec<Annotation>`。支持 `lens`、`gutter`、`decoration` 三种类型。行列从零开始，列按 UTF-16 计算。文本装饰需要填写 `end_line`、`end_column`。每个文档最多 256 条，交互动作只能引用本插件的命令。

## 1.4 版的语法扩展

声明 `api_version = "^1.4"` 后，`[[languages]]` 可用 `grammar = "typescript"` 复用内置语法，也可用 `grammar_wasm` 提供 Tree-sitter 模块。`[languages.queries]` 下的 `highlights`、`folds`、`outline`、`injections` 均为包内 `.scm` 文件路径。旧的内联 `languages.highlights` 需要移入查询文件。插件命令的 `invoke-v1` 接口不变。参见 [Tree Notes](../../examples/plugins/tree-notes/extension.toml) 和[语法模块](../../docs/module-syntax.md)。

## 1.3 版的扩展能力

使用以下功能的插件在清单根级设置 `api_version = "^1.3"`。组件入口仍为 `invoke-v1`。

- 纯资源语言可以在 `[[languages]]` 中用 `grammar_file` 指向 TextMate JSON 的 `patterns` 规则子集，用 `snippet_file` 加载 JSON 代码片段。正则采用 Oniguruma 语法。多个语言可以共用同一份片段文件。
- 除 `workspace = true` 和工作区读取权限外，加上 `index_workspace = true` 和 `editor.index-workspace` 可以索引工程中未打开的同语言文件。跨文件回调最多接收 64 个文档、1 MiB。编辑由用户预览后应用到缓冲区。
- 声明 `ui.editor` 并实现 `Extension::editor`。读取 `request.data["event"]` 区分打开、刷新、提交和关闭。可编辑视图在 `submit` 时用 `Panel::replace_document` 提议全文修改。将按钮的 `when` 限定为 `'editor.view == "example.my-tools.editor"'`，并用 `enable_when = '!editor.readOnly'` 禁用只读提交。
- 声明 `ide.events`、申请 `extension.ide.events` 并在 `Extension::event` 读取 `request.data["event"]` 和 `request.data["file"]`。事件只提供工作区或文档元数据。
- 在 `[[dependencies]]` 写明插件 ID、版本约束和 `optional`。调用依赖服务需要 `service.call.<插件 ID>` 权限和提供方 `plugin.service` 的 `clients` 许可。回调直接返回 `call_service(plugin, id, input)`，再在 `Extension::service_result` 处理 `request.data["result"]`。同一次请求只允许一次转发。
- 在 `Extension::provider` 中通过 `tool_report(ToolReport::Tests { cases })` 或 `tool_report(ToolReport::Changes { changes })` 上报结果。测试与版本控制分别对应 `test.runner` 和 `vcs.action`。需要声明 `executable = true` 和相应的 `extension.<扩展点>` 权限。路径相对于工程根目录，测试行号从 1 开始。

### 运行单个测试

`test.runner` 的 `config` 里设置 `cases = true` 后，用 `test_request(&request)?` 取得 `TestRequest`。`Discover` 只列出用例，全部设为 `TestStatus::Discovered`。`Run` 执行全部。`RunCase { suite, name }` 只执行并返回匹配项。用例以组名和名称联合标识，每次返回的列表内不得重复。同一插件还可通过 `ide.events` 订阅 `document.saved`，用户就能开启保存时自动发现。

## 运行边界

- 接口版本 `1` 导出 `invoke-v1`。SDK 将请求和结果编码为 JSON。默认每次调用使用独立实例。使用 1.5 的 `[host]` 选项可复用实例。
- 宿主仅提供获准的上下文。插件不能直接读取环境、文件系统、网络和标准输入输出。WASI 导入函数一旦调用会终止本次执行。
- 快速调用限制 64 MiB 线性内存、2 秒和 1 亿个 Wasmtime fuel 单位；后台任务通道限制 30 秒和 50 亿个 fuel 单位，并可协作取消。请求和返回的 JSON 各最多 4 MiB。插件可通过 `Err(String)` 返回错误，避免包含源码或敏感信息。

## 版本与权限

`schema_version = 1` 控制清单格式，`api_version` 是宿主 API 的 SemVer 约束。当前版本为 `1.7.0`。只需初版能力的插件可继续声明 `"1"`，使用设置、表单或语义高亮时声明 `"^1.1"`，使用私有存储或跨文件语言能力时声明 `"^1.2"`，使用后台任务、通知、系统密钥库或多方法 HTTPS 时声明 `"^1.7"`。每个 `[[extensions]]` 的正整数 `version` 独立控制该扩展点的数据格式。

宿主可以通过 `ExtensionPoint::COMPATIBLE_VERSIONS` 接受额外的数据版本，使用 `parse_config` 迁移旧配置。设置 `REQUIRES_APPROVAL = true` 时，宿主只向该扩展点暴露已经启用并获准访问的贡献项。插件清单需要同时声明扩展点与对应权限。例如，在清单根级的 `permissions` 中加入 `extension.tools.check`，再声明 `[[extensions]]` 的 `point = "tools.check"`。新增权限后必须重新授权。声明扩展点本身不会授予文件、网络或进程权限。

## 跨调用私有存储

在根级 `permissions` 中加入 `"storage.private"`，并在 `impl Extension` 内覆盖以下方法。这里记录第一个示例中命令的成功调用次数，保留原有回调路由。

```rust
fn invoke_with_storage(
    request: Request,
    storage: &mut open_deveco_plugin_sdk::Storage,
) -> Result<Response, String> {
    let count = request.kind == "command" && request.command == "example.my-tools.uppercase";
    let response = Self::invoke(request)?;
    if count {
        let n = storage.get::<u64>("count")?.unwrap_or_default();
        storage.set("count", n.saturating_add(1))?;
    }
    Ok(response)
}
```

`available()` 可检测授权，`remove(key)` 和 `clear()` 分别删除单项和全部值。每个插件安装实例拥有独立的明文 JSON 存储，同一安装在获授权的工作区间共享。禁用、重启或刷新后保留，卸载时删除。请勿保存密钥或敏感源码。每个插件最多 256 个键，键名为 1 至 128 字节且不能包含控制字符，全部键值序列化后最多 64 KiB。

宿主在调用开始时读取快照，成功返回后统一校验并原子提交变更。返回错误、超限、执行期间撤销授权或并发写入冲突时，本次写入整体失败。后续调用可读取最新快照。只读调用无需写盘。

## 动态偏好设置

每个 `[[settings]]` 声明一个插件内唯一的键。默认值或可选 `kind` 决定类型，支持布尔值、有符号整数、浮点、字符串和数组。数组可用 `choices` 组成多选，或用 `items` 指定元素类型；`min_items`/`max_items` 限制数量。`format` 支持 `password`（掩码输入）、`file`、`folder` 和 `path`（原生路径选择器）。`section`、`subsection`、`order` 以及 `section_titles`/`subsection_titles` 生成设置树与子分段。每个插件最多 64 个字段；键名最多 128 字节，字符串最多 4096 字节，候选值最多 32 项。以下内容可附加到示例清单，同时将根级 `api_version` 改为 `"^1.1"`。

```toml
[[settings]]
key = "lineEnding"
title = "Line endings"
titles = { zh-CN = "换行符", zh-TW = "換行符", ru = "Окончания строк" }
default = "Auto"
choices = ["Auto", "LF", "CRLF"]
section = "general"
section_titles = { zh-CN = "常规", zh-TW = "一般", ru = "Общие" }

[[settings]]
key = "maxWarnings"
title = "Maximum warnings"
default = 100
min = 1
max = 500
section = "warnings"
order = 10

[[settings]]
key = "ratio"
title = "Confidence ratio"
default = 0.5
min = 0.0
max = 1.0
section = "warnings"

[[settings]]
key = "tags"
title = "Enabled tags"
default = ["lint"]
choices = ["lint", "format", "docs"]
section = "filters"

[[settings]]
key = "secretToken"
title = "Access token"
default = ""
format = "password"

[[settings]]
key = "reportFolder"
title = "Report folder"
default = ""
format = "folder"
```

设置页在「设置 → 插件」下为每个插件生成独立 Configurable 子页和分节节点，保存时校验字段类型、候选项、数值范围和项目数量。每次调用只注入目标插件当前工作区生效的配置，例如 `request.settings.get("lineEnding").and_then(|v| v.as_str())`。配置可保存在全局与当前工作区两层：工作区覆盖写入工程根目录 `.open-deveco/plugin-settings.json`，内容为团队共享的普通明文数据，密码框只做界面掩码，敏感凭据请使用 `storage.secrets`。插件升级删除或修改设置 schema 时，兼容旧值保留，数值钳位到新范围，无效值回退到新默认值。

## 交互面板

命令可以返回可编辑表单。以下代码可放在 `Extension::command` 的分支中，处理同一插件声明的 `example.my-tools.preview` 命令。

```rust
use open_deveco_plugin_sdk::{Panel, Request, Response};

fn preview(request: Request) -> Response {
    let fields = &request.data["panel"]["values"];
    let phrase = fields["phrase"].as_str().unwrap_or("hello");
    let uppercase = fields["uppercase"].as_bool().unwrap_or(true);
    let result = if uppercase { phrase.to_uppercase() } else { phrase.to_owned() };
    Panel::new("Preview", "Text")
        .row("Result", result)
        .input("phrase", "Text", phrase)
        .checkbox("uppercase", "Uppercase", uppercase)
        .action("example.my-tools.preview")
        .into()
}
```

选择框可用 `Panel::select` 构造。按钮只能调用同一插件的命令，用户输入通过 `request.data["panel"]["values"]` 传回。表单输入和插件偏好设置相互独立。

## 原生 MockHost 测试

在宿主机 `cargo test` 中无需 Wasmtime 即可驱动插件逻辑。`MockHost` 保存内存文件/目录、设置、私有存储、HTTPS 桩、语法树/PSI 查询记录、通知/进度/事件/密钥记录与命令响应。

```rust
use open_deveco_plugin_sdk::{Extension, MockHost, Request, Response, host, json};

struct Demo;
impl Extension for Demo {
    fn command(_request: Request) -> Result<Response, String> {
        let text = host::read_file("src/input.ets")?;
        host::write_file("generated/out.txt", &text.to_uppercase())?;
        host::notify("plugins", "info", "Done", "Generated", &[])?;
        Ok(Response::default())
    }
}

#[test]
fn runs_without_wasmtime() -> Result<(), String> {
    let mock = MockHost::new()
        .with_dir("src")
        .with_dir("generated")
        .with_file("src/input.ets", "hello")
        .with_settings(std::collections::BTreeMap::from([("mode".into(), json!("test"))]));
    mock.run_command::<Demo>("demo.run", Request::default())?;
    assert_eq!(mock.file("generated/out.txt").as_deref(), Some("HELLO"));
    assert_eq!(mock.notifications().len(), 1);
    Ok(())
}
```

`MockHost::invoke`/`run_command` 自动激活宿主、注入配置并提交成功调用的私有存储，同时把结果记录到 `command_responses()`。直接调用 `host::*` 时用 `mock.run(|| ...)` 或 `mock.activate()`；嵌套激活在守卫释放后恢复上一层。

## 离线签名分发

发布时可用 `ode-plugin keygen --out release.key` 生成密钥、`ode-plugin sign DIR --key release.key` 写入 `extension.sig`，或调用宿主库 `open_deveco_plugin::package_digest(dir)`。该函数读取清单及其引用的资源，返回 64 个小写十六进制字符。使用 Ed25519 对返回字符串的 ASCII 字节签名，签名输入不附加换行。将 64 字节签名编码为 128 个十六进制字符写入清单同级的 `extension.sig`。签名私钥只留在发布端。

用户通过可信渠道单独获取公钥，在用户配置目录的 `open-deveco/plugin-sources.toml` 中将插件 ID 绑定到一个绝对目录及公钥。例如，替换以下目录和公钥占位符。

```toml
[[sources]]
id = "example.my-tools"
directory = "/opt/plugins/my-tools"
public_key = "<64 hexadecimal digits>"
```

配置源后，用户通过离线源列表安装该 ID 的插件。本地开发版不会自动被签名版替换。已安装的签名版固定公钥和目录，可在源目录离线时从本地副本启动。发布更新时须提高 SemVer 版本，单独改变构建元数据无效。刷新或升级时宿主会重新验签。增加权限的版本需要重新批准。

## 1.6 版的编辑与工具扩展

在清单中声明 `api_version = "^1.6"`。从 [Demo Tools](../../examples/plugins/demo-tools/src/lib.rs) 查看回调接线。

- `Extension::refactor` 接收带选区和可选跨文件快照的输入。使用 `PsiEditor::new(&request.text, &nodes).replace(i, name).finish()?` 和 `refactor::Plan::current` 返回节点编辑。参见[权限、注册和预览](../../docs/module-plugin-sdk.md#api-16-的节点级重构)。
- `test.runner` 声明 `coverage = true` 后可以处理 `TestRequest::Coverage` 并返回 `ToolReport::Coverage { files }`。详见[覆盖率计数](../../docs/module-plugin.md#测试覆盖率)。
- `Extension::vcs` 可返回只读数据或 `vcs::Response::DelegateGit`。详见[授权和 Git 操作](../../docs/module-plugin.md#版本控制提供方api-16)。

## 1.7 版的后台任务、通知、密钥与 HTTPS

在清单中声明 `api_version = "^1.7"`，并按需申请权限。新增权限会使旧版本授权失效，需要用户重新确认。

```toml
api_version = "^1.7"
permissions = ["host.progress", "host.notifications", "storage.secrets"]
[host]
hosts = ["api.example.org"]
```

- `host::report_progress(task_id, fraction, message, cancellable)` 需要 `host.progress`。首次调用把当前命令提升到可取消的后台通道，并在 IDE 状态栏「进程」窗格显示百分比、消息和取消按钮。任务在调用结束时自动移除；插件在被取消时收到错误并应停止后续写入。
- `host::notify(group, severity, title, body, &[NotificationAction::new("Open", "example.tools.report")])` 需要 `host.notifications`。分组为 `general`/`build`/`toolchain`/`git`/`device`/`debug`/`learn`/`plugins`，级别为 `info`/`success`/`warning`/`error`。动作只能引用当前插件声明的命令，IDE 在点击时重新校验并调度。
- `Secrets::get/set/delete`（或 `host::secret_get/set/delete`）需要 `storage.secrets` 和活动工作区，通过操作系统密钥库按插件 ID 与工作区隔离保存 1–4096 字节凭据；`storage.private` 仍为明文 JSON，不得保存令牌。
- `host::request`/`post`/`put`/`delete` 需要 `network.https` 与 `[host] hosts` 精确白名单，支持 GET/POST/PUT/DELETE 和白名单请求头（`Authorization`、`Content-Type`、`Accept`、`X-Api-Key` 等）。请求体最多 256 KiB；响应为 UTF-8 文本、状态码与有限响应头，最多 1 MiB；3xx、压缩响应、代理、非公网地址和非 443 端口均被拒绝。
- 后台通道每次调用最多 1024 个宿主请求和 16 MiB 传输；持久插件上的并发后台调用排队执行。详见[宿主 API 1.7](../../docs/module-plugin.md#api-17-后台任务通知密钥与-https)。

## 工程视图、模板与全局搜索

声明 `ui.projectViewDecorator`、`ui.treeProvider` 或 `ui.searchEverywhere`（版本 1、`executable = true`）并在根级加入对应 `extension.<point>` 权限后，在 `Extension::provider` 中实现回调。`request.data["point"]` 标识请求；宿主发送批量节点、目录列表或搜索词，要求返回 `{"decorations":[...]}`、`{"nodes":[...]}` 或 `{"results":[...]}`。DTO 与校验函数位于 `open_deveco_core::plugin::ui`（SDK 可通过 `api::ui` 访问）。`project.template` 版本 2 与 `project.fileTemplate` 为纯声明式扩展，分别注册多文件模块/工程骨架（支持 `{{project}}`/`{{module}}` 等占位符与 `fields` 向导字段）以及 `New` 菜单文件模板组。

加入 `host.context` 权限后可在回调中调用 `host::set_context("example.ready", true)?` 或发布字符串/整数值，供 `when`/`enable_when` 使用自定义上下文键；`workspace.*`、`resource.*`、`debug.*`、`build.*`、`setting.*` 等内置键与 `os`/`language` 不可覆盖。`[[action_groups]]` 声明嵌套子菜单，命令的 `icon`/`description` 显示在菜单和搜索中；所有命令自动出现在“设置 → 键盘映射”，支持 Chord 与自定义绑定。`MockHost::context_values()`/`with_context_value` 可在宿主机测试中验证这些回调。

## 发布准备与许可评估

当前 `crates/plugin-sdk` 与 `crates/plugin/wit/extension.wit` 仍通过 `open_deveco_core::plugin` 复用宿主协议类型，且 Core 遵循 GPL-3.0。为了让第三方闭源或 MIT 插件只链接宽松许可接口层，计划把纯协议类型（请求/响应、宿主调用消息、存储封装、WIT）拆分为独立、仅依赖 `serde`/`serde_json` 的协议 crate，并将 SDK 与 WIT 改为 `MIT OR Apache-2.0`，主程序与协议 crate 之外的宿主代码继续 GPL-3.0（对齐 Zed `extension_api` 模式）。在完成该拆分前，SDK 尚不进行 crates.io 发布，避免在 GPL 依赖边界未隔离时声明宽松许可。当前发布元数据仍需保留 GPL-3.0；协议拆分完成后再调整 `license` 字段、补充版权文件并发布。

## 发布到静态插件仓库

仓库只需提供 HTTPS 静态文件。索引、签名、ZIP 和截图必须同源，且直接返回文件，不能依赖重定向、查询参数、URL 凭据或 HTTP 内容编码。回环调试可使用 `http://127.0.0.1`。索引以 UTF-8 JSON 保存，在地址后追加 `.sig` 即为独立签名地址。请使用受保护的 Ed25519 签名密钥，另行分发 32 字节原始公钥的 64 位十六进制表示。客户端在验签前不信任索引中的发布者信息。

- `schema_version` 固定为 `1`。`revision` 为严格递增的正整数，每次改动都要提高。`releases` 最多包含 4096 条记录，同一插件的同一版本只能出现一次。整个索引上限为 2 MiB。
- `id`、`name`、`version`、`api_version`、`permissions`、`host` 必须与 ZIP 中的清单对应。`version` 是 SemVer 版本，`api_version` 是宿主 API 范围，可选的 `ide_version` 是 IDE 版本范围。`host` 省略时采用空的宿主访问配置。`publisher`、`category`、`description` 和 `license` 描述发布者、分类、说明和 SPDX 许可证。
- `url` 指向含根目录 `extension.toml` 和 `extension.sig` 的 ZIP，`sha256` 是最终 ZIP 原始字节的 SHA-256，`key_sha256` 是仓库原始公钥字节的 SHA-256，均为小写十六进制。ZIP 上限为 34 MiB、512 项，插件资源合计上限为 32 MiB。
- `yanked` 必填。撤回时保留旧版本记录并改为 `true`，发布新的索引修订。不要直接移除记录或覆盖相同版本的包。已知撤回的本地版本不能重新启用或用于回滚，需要发布更高版本。
- `released_at` 是可选的 Unix 秒时间戳，`notes` 是版本说明。`screenshots` 是可选的 `[{"url":"https://plugins.example.org/theme.png","sha256":"…"}]`，最多八张 PNG，每张不超过 2 MiB，宽和高不超过 4096。

### CI 发布示例

下例展示在受保护的 Linux 发布任务中生成一份单插件索引，要求 OpenSSL 3、`xxd`、`zip`、`jq` 和 `ode-plugin`。`SIGNING_KEY` 指向临时挂载的私钥文件，`PUBLIC_KEY_HEX` 由独立渠道核实。`BASE_URL` 是静态目录的 HTTPS 地址，末尾不带斜线。`REVISION` 由发布流水线递增。示例清单声明主题 `studio.aqua`、版本 `1.0.0`、API 范围 `1` 和空权限。

```bash
set -euo pipefail
mkdir -p public
ode-plugin pack theme package > pack.log
digest=$(awk '/^SHA-256 / { print $2 }' pack.log)
test "${#digest}" = 64
printf '%s' "$digest" > package.digest
openssl pkeyutl -sign -rawin -inkey "$SIGNING_KEY" -in package.digest |
  xxd -p -c 64 > package/extension.sig
(cd package && zip -q -X -r ../public/aqua-1.0.0.zip .)
zip_hash=$(sha256sum public/aqua-1.0.0.zip | cut -d' ' -f1)
key_hash=$(printf '%s' "$PUBLIC_KEY_HEX" | xxd -r -p | sha256sum | cut -d' ' -f1)
jq -n --argjson revision "$REVISION" --arg hash "$zip_hash" \
  --arg key "$key_hash" --arg url "$BASE_URL/aqua-1.0.0.zip" \
  '{schema_version:1,revision:$revision,releases:[
     {id:"studio.aqua",name:"Aqua",version:"1.0.0",api_version:"1",
      publisher:"Studio",category:"Themes",description:"Light editor theme",
      license:"MIT",permissions:[],yanked:false,
      url:$url,sha256:$hash,key_sha256:$key}
  ]}' > public/index.json
openssl pkeyutl -sign -rawin -inkey "$SIGNING_KEY" -in public/index.json |
  xxd -p -c 64 > public/index.json.sig
```

也可直接执行 `ode-plugin index PACKAGE_DIR... --key release.key --base-url "$BASE_URL" --out public --revision "$REVISION"` 生成 ZIP、合并已有索引并签署 `index.json` 与 `index.json.sig`。仅发布 `public` 中的文件。先上传不可变的版本包和截图，再成对发布索引与签名。多版本仓库应从已验证的上一修订合并记录。索引签名覆盖原始 JSON 字节，签名后不能重排或重新格式化。包签名覆盖 `ode-plugin pack` 打印的 64 位小写十六进制摘要的 ASCII 字节，不含换行。两种签名均编码为 128 个十六进制字符。
