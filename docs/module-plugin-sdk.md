# 插件作者指南 open-deveco-plugin-sdk

[独立 Rust SDK](../crates/plugin-sdk/README.md) 包含最小工程、语言回调签名和示例。`cdylib` 只需依赖 SDK，无需链接 GPUI、NSH、Wasmtime 或 IDE。仓库当前提供路径依赖；发布准备与 `MIT OR Apache-2.0` 许可拆分评估见 [SDK README](../crates/plugin-sdk/README.md#发布准备与许可评估)。

## 哪个包适合我

| 使用场景 | 入口 | 运行位置 |
| --- | --- | --- |
| 给 IDE 编写 Rust 插件 | `open-deveco-plugin-sdk` 的 `Extension` 和 `register_extension!` | `wasm32-wasip2` 组件 |
| 给应用接入插件管理、加载与执行 | `open-deveco-plugin` 的 `PluginHost` | 本机进程 |
| 在 UI、LSP 中消费插件 | [`core::plugin`](module-core.md#4-插件协议) 的 `PluginService` | IDE 通过服务调用 |

两个包分别依赖 Core 的同一份契约。插件作者无需引入宿主，宿主也无需链接插件 SDK。

## WIT 做什么

[`extension.wit`](../crates/plugin-sdk/wit/extension.wit) 用 WebAssembly Interface Types 描述组件导出的函数签名。原有组件保留同一个入口。API 1.5 新增主动调用宿主的可选导入。

```wit
import host-call-v1: func(request: string) -> result<string, string>;
export invoke-v1: func(request: string) -> result<string, string>;
```

SDK 在编译 Wasm 时用 `wit-bindgen` 生成绑定。`register_extension!` 把这个入口接到作者实现的 Rust `Extension`。宿主用 Wasmtime 校验导出名和参数类型，签名不符时拒绝加载。

例如，用户点击“选区转为大写”后，宿主把获准的选区和命令 ID 编码成 JSON 字符串。SDK 解码后调用 `Extension::command`，返回替换建议或错误。WIT 定义函数如何传递字符串，`core::plugin` 定义字符串中的请求和响应结构，`extension.toml` 声明菜单、权限和版本。增加一般命令或语言回调无需修改 WIT。纯主题包只需清单和主题文件。

## 快速运行

从仓库根目录执行以下命令。仅使用已编译插件的用户无需安装 Rust。

```bash
rustup target add wasm32-wasip2
./scripts/test-plugin.sh
cargo run -p open-deveco-plugin --bin ode-plugin -- check examples/plugins/demo-tools
cargo run -p open-deveco-plugin --bin ode-plugin -- pack examples/plugins/demo-tools target/demo-package
cargo run -p open-deveco-desktop
```

1. 从「文件 → 设置… → 插件」或欢迎页的「插件」进入管理页，安装 `examples/plugins/demo-tools`。在工作区中可将权限限于当前项目。安装 `examples/plugins/sea-glass` 可以单独体验无 Wasm 的主题包。
2. 在「设置 → 外观与行为 → 主题配色」选择 Ocean。把 [sample.demo](../examples/plugins/demo-tools/sample.demo) 放入一个测试工程并打开，检查 Demo 文件图标、高亮、补全、悬停、诊断与格式化。
3. 选中 `world`，右键选择“选区转为大写”，或使用 `Mod+Shift+U`。撤销一次恢复原文。按 `Mod+Shift+P` 打开命令面板。项目树与非活动标签的“查看所选项”应显示被点击的文件名。
4. 开发时使用 `ode-plugin dev DIR --watch` 或 `ode-plugin build DIR`：保存源码并重新构建后，IDE 会自动热重载已安装的本地插件并保留打开中的插件面板。命令 ID 以插件 ID 加点号开头，菜单、快捷键和面板动作都复用该 ID。使用 `titles` 表提供按语言标签索引的标题。
5. `ode-plugin pack` 输出目录必须尚不存在。它只导出清单和被引用的资源。卸载不会删除开发源目录。使用 `ode-plugin test DIR` 可在宿主机原生运行插件单元测试。

## 原生 MockHost 单元测试

`open_deveco_plugin_sdk::MockHost` 提供内存态宿主，在宿主机 `cargo test` 中直接驱动 SDK 的 `host::*` 调用，无需 Wasmtime 或 wasm32 工具链：

```rust
use open_deveco_plugin_sdk::{Extension, MockHost, Request, Response, host, json};

struct Demo;
impl Extension for Demo {
    fn command(_request: Request) -> Result<Response, String> {
        let input = host::read_file("src/input.ets")?;
        host::write_file("generated/report.txt", &input.to_uppercase())?;
        host::notify("plugins", "info", "Done", "Report generated", &[])?;
        Ok(Response::default())
    }
}

#[test]
fn command_reads_writes_and_notifies() -> Result<(), String> {
    let mock = MockHost::new()
        .with_dir("src")
        .with_dir("generated")
        .with_file("src/input.ets", "hello")
        .with_settings(std::collections::BTreeMap::from([("mode".into(), json!("test"))]));
    mock.run_command::<Demo>("demo.run", Request::default())?;
    assert_eq!(mock.file("generated/report.txt").as_deref(), Some("HELLO"));
    assert_eq!(mock.notifications().len(), 1);
    Ok(())
}
```

`MockHost` 支持内存文件与目录、插件设置注入、私有存储持久化、HTTPS 响应桩与请求记录、命令调用与响应记录（`invocations`/`command_responses`）、语法树/PSI 查询配置与记录、日志、通知、进度、事件与密钥记录。`activate()`/`run()` 为当前线程安装宿主，嵌套安装结束后自动恢复上一层。

## 可声明的界面能力

- `themes` 指向包内 JSON 文件。`id` 必须位于插件命名空间，`colors` 使用 NSH 语义色，`syntax` 可设置 keyword、string、comment、number、attribute、builtin、type。颜色为 `#RRGGBB`。缺失的语义色继承内置主题。
- `ui.toolWindow` 版本 1 的配置包括 `title`、`text`、`rows` 和同包命令 ID 数组 `actions`。命令也可以返回动态面板。宿主负责渲染和动作校验。
- `ui.quickPick` 的 `title` 和 `actions` 生成可搜索的命令选择器。工具窗口还可声明 `fields`，使用文本、复选框和选择框收集交互输入。
- `ui.fileIcon` 用 `filenames` 或 `extensions` 匹配，文件名优先。`ui.folderIcon` 用 `folders` 匹配文件夹名或 `*`。图标可以用 `icon` 选择[内置 Lucide 名称](../crates/ui/src/plugins/contributions.rs)，也可用 `path` 给出 24 × 24 坐标内的矢量路径。`color` 可选，文件夹展开时可用 `expandedIcon`、`expandedPath` 和 `expandedColor` 覆盖。
- `[[languages]]` 支持 `id`、`name`、`extensions`、`filenames`、`line_comment`、`tab_size`、`keywords`、`snippets`、`grammar`、`grammar_wasm`、`queries`、`grammar_file`、`patterns`、`snippet_file`、`providers`、`workspace`、`index_workspace`、`server`。内置文件类型优先，插件精确文件名优先于扩展名。无匹配时使用纯文本。语言提供方和权限见[宿主文档](module-plugin.md)。

## API 1.5 的宿主调用

[SDK 用法](../crates/plugin-sdk/README.md#15-版的主动调用)展示了如何从 Rust 回调调用宿主。在 `extension.toml` 根级声明 `api_version = "^1.5"` 和需要的权限。文件、网络操作还要列出具体目录或域名。范围变化后需要重新授权。

| Rust 接口 | 权限和范围 | 返回结果与限制 |
| --- | --- | --- |
| `host::context()`、`host::log(message)` | 当前调用 | 无绝对路径的调用元数据、最多 1024 字节的单行日志 |
| `host::project()` | `project.read` | 从宿主已载入的模型获取工程名、包名、模块类型、目标、Ability、设备类型与 SDK 版本。无磁盘扫描，未载入时返回错误 |
| `host::syntax_tree(language)` | `syntax.read` 和 `editor.read-document` | 当前请求提供的源码最多 512 KiB，树最多 4096 个节点，超限时返回错误 |
| `host::syntax_query`、`host::syntax_node_at`、`host::syntax_subtree` | `syntax.read` 和 `editor.read-document` | 宿主侧按 `.scm`、偏移与有界子树增量查询（原生文件最高支持 2 MiB），支持未命名节点、注释与空白 trivia，不受 4096 节点上限限制 |
| `host::lsp_definition`、`host::lsp_references`、`host::lsp_hover`、`host::lsp_document_symbols` | `lsp.read` | 只读查询当前活动工作区内置语义服务（`arkts-lsp`、`clangd`、`rust-analyzer` 及离线索引），严格限工作区相对路径并禁止重入 |
| `host::list_dir(path)`、`host::read_file(path)` | `workspace.read` 与 `host.read` | 目录最多 512 项，UTF-8 文件最多 256 KiB |
| `host::write_file(path, text)` | `workspace.write` 与 `host.write` | 仅允许命令新建最多 256 KiB 的源码或资源文件。父目录必须存在 |
| `host::download(url)`、`host::get(url)` | `network.https` 与 `host.hosts` | 受限 HTTPS GET，流式响应最多 1 MiB。分别返回字节或 UTF-8 字符串 |
| `host::request(method, url, headers, body)`、`post`/`put`/`delete` | `network.https` 与 `host.hosts` | 支持 GET/POST/PUT/DELETE，白名单请求头，每次调用最多 8 个请求，响应最多 1 MiB |
| `host::report_progress(task_id, fraction, message, cancellable)` | `host.progress` | 状态栏后台任务进度与取消；首次调用提升为 30 秒后台通道 |
| `host::notify(group, severity, title, body, actions)` | `host.notifications` | 气泡与 Notifications 通知；带动作的进入建议区，动作引用本插件命令 |
| `host::secret_get/set/delete(key)`、`Secrets::get/set/delete` | `storage.secrets` | 按插件 ID 与工作区隔离的操作系统密钥库凭据 |
| `host::emit(topic, &data)` | `host.events` | 发送最多 16 KiB 的 JSON 通知。队列已满或未启用时返回错误 |

路径必须是工程内的相对路径，不允许 `..`、隐藏目录、符号链接或跨目录前缀匹配。读取时拒绝多硬链接文件。写入使用独占创建，无法覆盖已有文件或运行脚本。HTTPS 仅接受精确的小写域名和默认 443 端口，直接校验连接所用 DNS 结果，禁用代理、重定向和内网地址。下载数据只交给调用者，不自动保存或执行。

快速调用最多发出 128 次宿主请求、累计 4 MiB；报告进度或使用后台通道后提升为 1024 次、16 MiB。单次请求上限 512 KiB。执行期间计时持续有效。已完成的文件创建、事件入队和网络请求不会因后续插件错误而回滚。请在非 UI 线程执行插件调用。

### API 1.7 的后台任务、通知与密钥

在清单根级声明 `api_version = "^1.7"` 并按需加入 `host.progress`、`host.notifications` 或 `storage.secrets`。`host::report_progress("sync", 0.5, "Applying", true)?` 会立即把当前命令接入状态栏「进程」窗格，取消按钮通过协作令牌中断 Wasm 与网络读取。`host::notify("plugins", "success", "Done", "Artifacts uploaded", &[NotificationAction::new("Open report", "example.tools.report")])?` 同时显示气泡和历史条目；动作命令必须属于当前插件。`Secrets::set("api.token", "…")?`、`Secrets::get` 与 `Secrets::delete` 使用系统密钥库，按插件 ID 与当前工作区隔离；缺少工作区或无权限时返回错误，明文存储不得保存凭据。`host::post(url, &[("Authorization", "Bearer …")], "{}")` 等请求只允许授权域名和安全白名单请求头，详见[宿主说明](module-plugin.md#api-17-后台任务通知密钥与-https)。

### 只读语法树

在拥有文档内容的回调中，插件可查询当前源码对应的语法树。语言参数使用内置名称（例如 `arkts`）或 `plugin:<语言 ID>`。插件不能指定路径或传入替代文本。服务与跨插件通知回调没有此能力。若当前请求没有文本、缺少权限、解析器不可用或超过上限，调用返回错误。

```rust
use open_deveco_plugin_sdk::{Request, host};

fn declared_names(request: &Request) -> Result<Vec<&str>, String> {
    let tree = host::syntax_tree("arkts")?;
    Ok(tree.iter()
        .filter(|node| node.field.as_deref() == Some("name"))
        .filter_map(|node| node.text(&request.text))
        .collect())
}
```

`SyntaxNode` 暴露节点种类 `kind`、可选字段名 `field`、父节点索引 `parent` 和 UTF-8 字节范围 `start..end`。根节点没有父节点。父节点总是先于子节点出现。用 `host::children(&tree, index)` 遍历直接子节点，或用 `host::ancestors(&tree, index)` 从父节点向根节点回溯。两者均返回节点索引和节点引用。传入编辑器标注前，须将字节偏移转换为从零开始的 UTF-16 行列坐标。

应用通过 `PluginHost::set_syntax_reader` 注册 `SyntaxReader` 回调提供解析能力。宿主会在进入回调前和返回结果前核验权限及代际。解析期间不持有注册表读锁。超出调用截止时间后宿主放弃等待并丢弃迟到的结果。解析回调本身应限制计算时间，超时尚未退出的回调仍占用并发名额，整个进程最多同时运行 8 个。

### 插件事件订阅

接收端清单需要声明发送端依赖、`extension.plugin.events` 权限和明确的主题。下面的片段适用于插件 `example.viewer`。

```toml
permissions = ["extension.plugin.events"]

[[dependencies]]
id = "example.report"
version = "^1"

[[extensions]]
id = "example.viewer.listen"
point = "plugin.events"
version = 1
executable = true
config = { source = "example.report", topics = ["report.created"] }
```

发送端使用 `host::emit("report.created", &payload)?`。接收端实现 `Extension::event` 并读取 `request.data["source"]`、`["topic"]` 和 `["data"]`。宿主从当前调用确定发送者和代际。禁用发送端、撤销订阅或切换工作区后，旧事件失效。跨插件服务与通知回调使用独立实例，并禁止通过宿主接口转发事件、读写工程或联网。

### 嵌入到其他应用

使用 `Arc<PluginHost>` 时，调用一次 `host.start_event_dispatch()?` 启动订阅分发。需要自行处理通知的应用可以选择 `host.set_event_sender(sender)?` 注册有界队列。通过 `PluginService::set_workspace` 指定当前工程，再用 `set_project(root, Some(project))` 同步工程模型。启用 Core 的 `ide` 特性后，可直接用 `Project::from(&project_info)` 生成无路径模型。

默认调用各自创建实例。在 `[host]` 中配置 `persistent = true` 后，同一插件在同一代际可以复用实例内存，忙碌时立即返回错误。每次重新初始化宿主权限上下文、fuel 预算和截止时间。出错、撤销、重载与代际变化会使缓存失效。需要跨会话保存的数据请使用 `Storage`。

无头验证可运行 `cargo test -p open-deveco-plugin --test host_api -- --test-threads=1`。[测试组件](../crates/plugin/tests/host_api.rs)通过真实 WIT 导入访问工程、创建文件并投递通知，网络拒绝用例不对外发起请求。

### 验证 Demo Tools 的宿主调用

1. 在已加载的鸿蒙工程内新建 `demo-tools/input` 和 `demo-tools/output` 目录，将 [sample.demo](../examples/plugins/demo-tools/sample.demo) 复制到输入目录。安装并授权 [Demo Tools](../examples/plugins/demo-tools/extension.toml)。
2. 选择命令面板里的“生成演示工程报告”。[命令实现](../examples/plugins/demo-tools/src/report.rs)从宿主读取工程名、模块和示例文本，在输出目录新建 `report.txt` 并发送 `report.created`。通知只包含行数和模块数。再次运行会拒绝覆盖。示例不申请网络权限，也不启用常驻实例。
3. 打开 `sample.demo`，查看函数上方的命令、TODO 所在行的标记及文本装饰。插件通过 `ui.editorAnnotations` 的文件选择器和 `Extension::annotations` 返回最多 256 个 `Annotation`。位置从零开始，列按 UTF-16 计算。命令必须属于当前插件。
4. 在 `.ets` 文件中输入 `demo`，检查额外的 `demoGreeting` 补全。清单的 `targets = ["arkts"]` 只增补现有能力，原有 ArkTS 文件类型保持不变。禁用 Demo Tools 后此项消失。
5. `.demots` 使用内置 TypeScript 语法与 [runnables.scm](../examples/plugins/demo-tools/languages/runnables.scm) 查找可操作的函数声明。查询只引用本插件声明的命令。

从仓库根目录运行 `./scripts/test-plugin.sh` 将重新编译真实 Rust 组件并执行[桌面集成测试](../crates/desktop/tests/plugin_wasm.rs)。

## 验证 API 1.5

`name`、`description` 是插件名称和简介的默认文本。用 `names`、`descriptions` 按区域提供译文，设置页也可按译文检索。见[内置 ArkTS 清单](../plugins/arkts/extension.toml)。

[Demo Tools](../examples/plugins/demo-tools/extension.toml) 声明补全目标 `arkts`。打开已有的 `.ets` 文件即可同时获得内置补全和 `demoGreeting`。打开 [sample.demots](../examples/plugins/demo-tools/sample.demots)，点击函数上方的运行入口。插件通过 `host::syntax_tree` 遍历节点，列出当前文件中的函数。打开 `sample.demo` 可检查行内提示、TODO 的行号栏标记和文档装饰。

## 验证自定义语法

[Tree Notes 插件](../examples/plugins/tree-notes/extension.toml)提供可编译语法和七类查询。运行 `scripts/test-grammar.sh` 生成 Wasm 语法并通过实际桌面工作进程验证加载、编辑与卸载。查询字段、内置语法名称及上限见[语法模块](module-syntax.md)。

## 验证 API 1.3

[Demo Tools 清单](../examples/plugins/demo-tools/extension.toml)和 [Rust 实现](../examples/plugins/demo-tools/src/lib.rs)展示了下列流程。安装后也可按照[验收表](phase-7-platform.md#本地插件能力验收)逐项检查。

1. 点击 `sample.demo` 的 Demo Designer，修改首行并点击“应用首行修改”，切回源码后可撤销。保存文档后打开“代码 → 预览文本”检查保存事件计数。
2. 打开 [sample.demolite](../examples/plugins/demo-tools/sample.demolite)，对照[语法文件](../examples/plugins/demo-tools/languages/demo.tmLanguage.json)和[片段文件](../examples/plugins/demo-tools/languages/demo.code-snippets)检查高亮及补全。该语言没有声明 Wasm 语言回调。
3. 从运行菜单选择 Demo Tools · Language tests 的“发现测试”，单独运行 Comment。检查该项通过，另外两项保持待运行。再运行整组，检查 3 个用例。结构化结果、依赖授权和服务调用见[宿主说明](module-plugin.md)。

## 工程视图、模板、全局搜索与上下文

需要扩展 IDE 工程树、脚手架和全局搜索的插件声明对应扩展点并授予相应 `extension.<point>` 权限：

```toml
api_version = "^1.7"
permissions = [
  "extension.ui.projectViewDecorator",
  "extension.ui.treeProvider",
  "extension.ui.searchEverywhere",
  "host.context",
]

[[extensions]]
id = "example.tools.decorate"
point = "ui.projectViewDecorator"
version = 1
executable = true
config = { paths = ["entry/src/main/ets"] }

[[extensions]]
id = "example.tools.tree"
point = "ui.treeProvider"
version = 1
executable = true
config = { title = "Dependencies", mode = "view" }

[[extensions]]
id = "example.tools.search"
point = "ui.searchEverywhere"
version = 1
executable = true
config = { title = "Docs", mode = "tab" }
```

`Extension::provider(request)` 按 `request.command` 区分贡献并在 `request.data["point"]` 判断请求类型：装饰请求收到 `nodes`，返回 `{"decorations":[...]}`；树提供方收到 `mode`（`virtual`/`view`）与 `parents`，返回 `{"nodes":[...]}`；Search Everywhere 收到 `query`/`limit`，返回 `{"results":[...]}`。`open_deveco_core::plugin::ui`（经 `open_deveco_plugin_sdk::api::ui`）公开这些 DTO 与校验函数，宿主会重新核对节点归属、颜色、路径与字符上限。树提供方的 `command` 只能为本插件声明命令；Search Everywhere 结果可提供工作区相对路径供单击预览、双击跳转，或提供命令供执行。

`project.template` 版本 2 与 `project.fileTemplate` 无需 Wasm，直接声明 `config` 即可注册多文件模块/工程骨架和文件模板组：

```toml
[[extensions]]
id = "example.tools.module"
point = "project.template"
version = 2
config = { title = "Feature Module", kind = "module", files = { "{{module}}/src/{{feature}}.ets" = "// {{project}} {{module}}" }, fields = [{ key = "feature", title = "Feature", default = "Demo" }] }

[[extensions]]
id = "example.tools.files"
point = "project.fileTemplate"
version = 1
config = { title = "ArkTS Templates", templates = [{ name = "Model", extension = "ets", text = "export class Model {}" }] }
```

清单 `[[action_groups]]` 支持 `parent`、`location`、`order`、`when`/`enable_when` 与 `titles`，嵌套显示为子菜单；`[[commands]]` 可添加 `description`、`descriptions` 与 `icon`（宿主提供的 Lucide 名称）。插件命令会自动注册到“设置 → 键盘映射”的「插件」分组，支持双段 Chord、鼠标键与自定义重绑。命令条件可使用 `workspace.open`、`workspace.hasFile`、`resource.extension`、`debug.active`、`debug.paused`、`build.running`、`os`、`setting.*`；在回调内调用 `host::set_context("example.ready", true)?`（或字符串/整数）把自定义键发布给 `when`/`enable_when`，保留命名空间或键名校验失败时返回错误。

## 参考

### 自托管市场

使用 `ode-plugin pack` 生成发布目录，再签署资源摘要和静态 JSON 索引。包校验通过后仍按原权限表授权。仓库管理员可以通过更高修订号的签名索引撤回特定版本。见[索引契约、CI 示例与回滚约束](../crates/plugin-sdk/README.md#发布到静态插件仓库)。

开发方式参考 [Zed 的 Rust 扩展](https://zed.dev/docs/extensions/developing-extensions)，命令的可见性、启用状态和复用参考 [IntelliJ Action System](https://plugins.jetbrains.com/docs/intellij/action-system.html)。Open-DevEco 定义自己的[协议](module-core.md#4-插件协议)，需要针对该协议重新编写或适配插件。

## API 1.6 的节点级重构

`refactor.provider` 让插件根据语法树提出重构计划。宿主复查当前文档和版本，按原文重新解析并逐项验证，再交给编辑器预览、应用或撤销。插件不写入磁盘。需要同时申请 `syntax.read`、`syntax.write`、`editor.read-document` 和 `editor.edit-document`，在匹配语言的 `providers` 中加入 `refactor`。下面是 `Extension::refactor` 的实现片段。

```rust
use open_deveco_plugin_sdk::{Extension, PsiEditor, Request, host, refactor};

struct Rename;
impl Extension for Rename {
    fn refactor(request: Request, input: refactor::Input) -> Result<refactor::Plan, String> {
        let nodes = host::syntax_tree(&input.syntax)?;
        let Some(i) = nodes.iter().position(|node| {
            node.kind == "identifier" && node.start <= input.selection.start
                && input.selection.start < node.end
        }) else {
            return Ok(refactor::Plan::conflict("Select an identifier"));
        };
        let edits = PsiEditor::new(&request.text, &nodes)
            .replace(i, input.parameter)
            .finish()?;
        Ok(refactor::Plan::current(edits))
    }
}
```

`PsiEditor` 以首份快照的节点序号为准。支持 `replace(i, text)`、`delete(i)`、`insert_before(i, text)`、`insert_after(i, text)`、`wrap(i, prefix, suffix)`，以及同一文档内的 `move_before(i, target)`、`move_after`、`copy_before`、`copy_after`。移动和复制保留节点的原始文本，分隔符与外部空白需单独处理。源节点和目标节点不能相互包含。每份文档最多 256 个操作，原文和结果各最多 512 KiB。重叠、同位置多次插入、在替换边界另行插入、空节点以及失效的节点内容或父子关系会使整个计划失败。

跨文档提供方还需声明 `workspace = true`，并获得 `editor.read-workspace` 和 `editor.edit-workspace`。仅在重构回调中对 `input.documents` 里的每个 `doc` 调用 `host::document_syntax_tree(&doc.syntax, &doc.uri)?`。使用相应的 `doc.text` 构建编辑器，向 `plan.changes` 追加 `refactor::Change::nodes(doc.uri, edits)`。URI 是本次请求内有效的文档编号。不能指定文件路径、替换语法或上传自定义文本。主文档仍使用 `host::syntax_tree(&input.syntax)?`。每次最多 64 份文档，含主文档的文本总量不超过 1 MiB。每份辅助文档的首次语法查询享有一个独立名额，其他请求仍受快速 128 次（后台通道 1024 次）调用上限约束。4 MiB（后台 16 MiB）总流量和截止时间仍适用。

嵌入式应用通过 `open_deveco_core::plugin::psi::resolve(text, nodes, edits)` 校验节点并生成按 UTF-8 字节起点升序排列的替换。必须传入宿主从当前原文重新解析得到的语法树，先核对授权、完整原文、版本和代际。在应用时重复检查并从后向前替换，避免位置偏移。

### 注册、冲突与预览

在清单根节点加入 `api_version = "^1.6"` 及所需权限。以下示例复用 IDE 的 JavaScript、TypeScript 和 ArkTS 语法。插件同样可以声明自己的语法。

```toml
[[languages]]
id = "project.local"
name = "Local refactorings"
targets = ["typescript", "arkts"]
providers = ["refactor"]

[[extensions]]
point = "refactor.provider"
id = "example.rename.local"
version = 1
executable = true
config = { language = "project.local", title = "Rename identifier", kind = "rename.local", parameter = true, default = "total" }
```

`kind` 是插件定义的分类。`parameter` 为真时宿主要求一个非空单行参数，`selection = true` 要求非空选区，`titles` 可按语言标签提供翻译。`input.selection` 是主文档的 UTF-8 字节区间。每份文档只提交一次，可用节点计划，也可以用 `Change::text(uri, Vec<Replacement>)` 指定同一快照的字节范围。`Plan::conflict(reason)` 会阻止整批修改，适合报告同名绑定等问题。宿主将校验通过的变换转换成 UTF-16 编辑，在用户确认后作为一个撤销单元应用。

[示例实现](../examples/plugins/demo-tools/src/refactor.rs)可对完整返回表达式提取变量或局部函数，内联唯一的局部字面量常量，重命名单一顶层函数，交换两个简单参数及直接调用中的字面量实参。后两种操作需要工作区权限和完整的同语言文件清单。遇到同名声明或不支持的引用会拒绝计划。示例刻意限制语法形式，不能推断跨模块绑定。

参见[测试覆盖率](module-plugin.md#测试覆盖率)与[版本控制提供方](module-plugin.md#版本控制提供方api-16)的配置和操作。使用 `sh scripts/test-plugin.sh` 可验证 Rust 组件、宿主、语言服务及磁盘文档版本检查。
