# 本地插件宿主 open-deveco-plugin

本模块实现 [#50](https://github.com/harmony-contrib/open-deveco/issues/50) 的本地插件开发与运行流程。宿主独立于 IDE，可嵌入 Rust 应用。插件编写从 [SDK](module-plugin-sdk.md) 开始，接口定义见 [Core 的插件协议](module-core.md#4-插件协议)。

## 模块与调用关系

```text
桌面应用 → ui、lsp → core::plugin
         → plugin（本机宿主）→ core::plugin
Rust 插件 → plugin-sdk（Wasm 客户端）→ core::plugin
```

| 文件 | 责任 |
| --- | --- |
| [package.rs](../crates/plugin/src/package.rs) | 校验清单、版本、权限、资源路径和大小，生成内容摘要 |
| [registry.rs](../crates/plugin/src/registry.rs) | 安装索引、跨进程写锁、注册冲突校验、不可变快照 |
| [dependency.rs](../crates/plugin/src/dependency.rs) | 解析必需依赖与可选依赖，识别依赖环，计算各插件是否生效 |
| [lifecycle.rs](../crates/plugin/src/lifecycle.rs) | 在注册变更提交后通知宿主激活、停用与刷新 |
| [service.rs](../crates/plugin/src/service.rs) | 验证插件间调用双方的身份、授权与版本，隔离请求和存储 |
| [editor.rs](../crates/plugin/src/editor.rs) | 自定义文件编辑器的选择器、事件和写入校验 |
| [events.rs](../crates/plugin/src/events.rs) | 校验工作区与文档事件的订阅范围，筛选可传递的元数据 |
| [lib.rs](../crates/plugin/src/lib.rs) | 安装、授权、刷新、停用、卸载、主题选择和调用分发 |
| [runtime.rs](../crates/plugin/src/runtime.rs) | Wasmtime 编译、ABI 校验、调用预算、取消和实例隔离 |
| [point.rs](../crates/core/src/plugin/point.rs) | 新宿主可自定义的强类型扩展点 |
| [source.rs](../crates/plugin/src/source.rs) | 校验离线源、固定公钥与签名、验证版本升级 |
| [storage.rs](../crates/plugin/src/storage.rs) | 插件私有 JSON 快照、并发提交和卸载清理 |
| [tools/](../crates/plugin/src/tools/) | 匹配本地工具配置、执行任务与 MCP 会话 |
| [plugins.rs](../crates/desktop/src/plugins.rs) | 可信目录、语言服务授权、注册变化时释放旧连接 |

独立应用可用 `PluginHost::open(profile)` 打开自己的专用目录，按需注册 `on_change`。引入 `open_deveco_plugin::api::PluginService` 后可以调用管理与执行接口。宿主服务与任意本地 UI 解耦。应用必须提供可信路径，显式处理授权，并在非 UI 线程调用阻塞方法。工作区切换只更新内存中的作用域；项目授权按绝对工程根路径持久化。

## 独立宿主扩展

[类型化扩展点](../crates/core/src/plugin/point.rs) 提供 `ExtensionPoint`。宿主定义 ID、版本和三种 Rust 类型 `Config`、`Input`、`Output`。插件用 `[[extensions]]` 声明配置和唯一贡献 ID。宿主通过 `bind` 固定快照，`providers` 获取可用实现，`invoke` 单播或 `broadcast` 按序收集每个实现的独立结果。跨版本调用失效后需要重新绑定。自定义调用方负责筛选可提供的输入，不应将文件内容、凭据或访问令牌放入通用扩展载荷。

可执行示例见 [Demo Tools](../examples/plugins/demo-tools/extension.toml) 中的 `example.text-metrics`。一个扩展点必须有消费方，声明新名称不会让 IDE 自动获得新的平台功能。

下面的宿主函数调用 Demo Tools 已声明的字数统计器。宿主依赖 `open-deveco-plugin` 和启用 `derive` 的 `serde`。传给 `invoke` 的是具体贡献 ID，`ID` 则标识多个插件可以共同实现的协议。

```rust
use open_deveco_plugin::{
    api::PluginService,
    point::{ExtensionPoint, PointError},
};

#[derive(serde::Deserialize)]
struct MetricsConfig { units: String }

struct Metrics;
impl ExtensionPoint for Metrics {
    const ID: &'static str = "example.text-metrics";
    const VERSION: u32 = 1;
    type Config = MetricsConfig;
    type Input = str;
    type Output = u64;
}

fn count(host: &dyn PluginService) -> Result<u64, PointError> {
    let point = Metrics::bind(host);
    point.invoke("example.demo-tools.word-count", "two words")
}
```

`VERSION` 标识扩展点自己的数据协议。兼容旧协议时，宿主可用 `COMPATIBLE_VERSIONS` 列出接受的版本，在 `parse_config` 中归一化配置。设置 `REQUIRES_APPROVAL = true` 后，绑定仅列出已授权 `extension.<ID>` 的插件。每个提供方的 `config` 独立返回解析结果。调用者应处理 `PointError::StaleCatalog` 并重新绑定，不要盲目重放可能产生副作用的调用。

## 插件依赖与服务

使用以下能力时，在清单根级指定 `api_version = "^1.3"`。依赖项的 `version` 是目标插件发行版本的 SemVer 约束，独立于宿主 API 和扩展点版本。下面是客户端 `example.client` 的清单片段。将权限合并到现有的根级 `permissions` 数组。

```toml
permissions = ["service.call.example.metrics"]

[[dependencies]]
id = "example.metrics"
version = "^1.2"

[[dependencies]]
id = "example.sea-glass"
version = "^1"
optional = true
```

宿主只查询本地已安装的插件。不会自动安装、启用或替用户授权依赖。重复依赖、自依赖和非法版本约束会使安装或刷新失败。缺失的必需依赖允许先安装再补齐。管理页可通过 `PluginInfo.authorized` 判断当前项目是否已授权，通过 `enabled` 判断插件是否实际生效；`global_authorized`、`workspace_authorized`、`workspace_grants` 与 `workspace_only` 分别表示全局授权、当前项目授权、项目授权总数及当前项目是唯一授权项目。每项 `Dependency` 包含声明、`installed_version` 和当前项目的 `state`。

| 状态 | 含义 |
| --- | --- |
| `Active` | 版本兼容且已生效 |
| `Missing` | 本地未安装 |
| `Disabled` | 已停用或未在此项目授权 |
| `Incompatible` | 已安装版本不在声明范围内 |
| `Cycle` | 此必需依赖边位于环内 |
| `Blocked` | 目标包无法加载，或目标自身受其他依赖阻塞 |

必需依赖失效时，所有受影响的下游插件暂停提供菜单、语言、主题与服务。停用、卸载、刷新、工作区切换均重新计算依赖。宿主保留下游插件原有授权，依赖恢复后重新注册。可选依赖不会阻塞激活，实际调用服务时仍须检查版本和授权。

提供者 `example.metrics` 在自己的清单中声明可执行服务，明确列出允许调用的插件 ID。

```toml
[[extensions]]
point = "plugin.service"
id = "example.metrics.words"
version = 1
executable = true
config = { clients = ["example.client"] }
```

1. 客户端在命令等回调中直接返回 `call_service("example.metrics", "example.metrics.words", "two words")`。宿主校验客户端身份、`service.call.example.metrics` 权限、已生效依赖和服务端的 `clients` 名单。
2. 宿主以 `kind = "service"` 调用目标。提供者在 `Extension::provider` 中按 `request.command` 选择服务，通过 `handle_provider(request, |text: String| Ok(text.split_whitespace().count()))` 返回结果。它只接收显式输入、自己的配置和已授权的只读私有存储。宿主不会附带客户端的文件、选区、设置或存储。
3. 客户端在 `Extension::service_result` 中读取 `request.data["result"]`。同一对象还包含 `plugin` 和 `id`。宿主恢复原始命令和已授权的编辑上下文，但用服务结果替换原 `data`。最终回复仍按初始事件验证编辑权限。

每次请求最多一次跨插件调用。中间回复及服务回复只允许传输数据。提供者不能修改私有存储或递归调用服务。客户端在调用前暂存的变更会传给自己的结果回调，最终成功后才整体提交。每段调用单独计算执行预算。接收跨插件服务及通知的实例始终独立，无法转发文件、工程、网络或事件权限。

## 插件设置

每个 `[[settings]]` 按 `section`（Configurable 分组）、可选 `subsection`（子分段）、`order` 和本地化 `section_titles`/`subsection_titles` 显示层级。默认值或显式 `kind` 决定布尔、整数、浮点、字符串与数组类型；数组可用 `choices` 形成多选，或用 `items` 指定元素类型，并以 `min_items`/`max_items` 限制数量。`format` 支持 `password`（掩码输入）、`file`、`folder` 和 `path`（原生路径选择器）。校验 schema 本身即拒绝不合法范围、候选项与嵌套数组。

设置树在「设置 → 插件」下为每个带配置的插件生成独立 Configurable 节点及分节子节点。插件卡片保留快速编辑入口；专用页面支持全局与当前工作区两层：全局覆盖项保存在插件注册表，工作区覆盖项保存在工程根目录 `.open-deveco/plugin-settings.json`（`schema_version = 1`，按插件 ID 分组）。工作区保存时只记录与全局层不同的键，清除或恢复为全局后继承全局值；每层均按完整 schema 校验。内部调用 `set_settings` 写全局层，`set_workspace_settings` 写当前工作区层，`PluginInfo` 同时发布 `values`（有效值）、`global_values` 和 `workspace_values`。

插件升级或降级时执行温和迁移：保留类型仍兼容的旧值，整数/浮点值钳位到新范围，删除的键、类型改变或不再匹配候选项的错误值回退到新默认值，与默认值相同的项不再作为覆盖保存。迁移后的全局与工作区值会在后续提交时写回。搜索、筛选或切换插件时，每个插件保留自己的输入和校验提示，直到成功保存、恢复默认值或关闭该设置页面。插件被卸载、版本或设置定义变化、已保存配置由其他操作更新时，旧草稿会失效。

嵌入宿主可通过 `PluginService::subscribe_changes` 注册目录变更监听，或调用 `take_catalog_change` 在事件循环中取得最新代号；`PluginHost` 的 `watch_profile` 使用 `notify` 监听其他窗口/进程提交的注册表，`watch_dev_sources` 监听已安装本地开发插件的源目录与构建产物，在重新构建后自动无损重载。重载时 UI 保留打开中的插件工具窗口及其当前分页，只有插件被停用或删除时才关闭对应页面。

## 生命周期与信任边界

1. 桌面版默认使用 `dirs::data_local_dir()/open-deveco/plugins`。[便携配置](module-core.md)使用 `OPEN_DEVECO_HOME/data/plugins`。仅加载用户安装索引，不扫描工程。路径按操作系统直接保存，包内路径使用相对路径，拒绝越界引用和符号链接。单项文本 512 KiB，包总计 32 MiB，最多 256 个贡献项。摘要覆盖资源名称、长度与字节。摘要检测本地内容变动，无法证明作者身份。
2. 安装时先验证组件与清单，复制清单显式引用的内容到摘要目录。刷新读取原始开发目录并校验完整候选版本。冲突或解析失败保留旧快照。写者持有独占文件锁，索引通过临时文件原子替换。多个窗口/进程同时管理时，写者在独占文件锁内重新读取磁盘索引并在最新快照上合并后提交，不再要求重启 IDE。新版本新增权限会撤销既有授权。
3. 无权限的资源包安装后可直接使用。有权限的插件须在管理页明确启用，可以只授权当前项目。`enable_in_workspace` 只为当前项目添加授权，不降级全局授权，也不修改其他项目；`disable_in_workspace` 只撤销当前项目的授权，其他项目继续保留授权；`set_enabled(false)` 保留原有全量撤销语义，清除全局和全部项目授权。停用或撤销后移除菜单、主题和语言注册项并取消执行。卸载清理已管理副本和该安装实例的私有存储，保留原始开发目录。多项目切换按绝对工程根路径匹配，冲突 ID 在所有已授权项目中保留。注册表继续用 `enabled` 表示全局授权、`workspaces` 保存项目授权，以兼容旧版本读取；加载时与全局授权并存的冗余项目授权会被归一化清除，不会在之后撤销全局授权时重新生效。
4. Wasm 按需实例化。默认每次调用使用新 Store。设置 `[host] persistent = true` 后，同一代的常规请求可复用实例。UI 快速调用占用时立即返回忙；后台任务通道按插件排队，不阻塞前序 UI 响应。陷阱、超时、撤销或切换工作区后释放实例。WASI 0.2 导入只提供触发 trap 的桩，不继承文件、环境、网络或进程权限。唯一可选的宿主导入是 `host-call-v1`。其余非 WASI 导入和签名错误在安装时拒绝。每次调用最多 64 MiB 线性内存；快速调用 1 亿 fuel 单位、2 秒，后台命令 50 亿 fuel 单位、30 秒，且可在运行中取消。请求和响应各 4 MiB。编译在执行预算之外。取消与越时通过 epoch 检查生效。
5. 快照代号隔离旧请求。语言适配层核对文件与内容，编辑器核对目标、选区、修订和原始文档。失败不会提交部分选区更改。命令输出使用原生结构化面板，无法传递任意 UI 代码。

嵌入应用可调用一次 `PluginHost::on_lifecycle` 注册回调，并通过 `catalog()` 获取初始状态。宿主提交变更、释放注册锁后批量发送 `Vec<Lifecycle>`。每项包含 `generation`、`plugin_id`、`version` 和 `kind`。注册开始生效时收到 `Activated`，失效时收到 `Deactivated`，已生效的组件被替换时收到 `Reloaded`。例如，必需依赖被停用也会触发下游的 `Deactivated`。不同线程的通知可能乱序，接收方应按快照代号重新核对当前状态。回调运行在发起变更的线程上，耗时工作应另行调度。

## API 1.5 宿主调用

`[host]` 限制插件可以访问的目录与主机。示例清单的顶层列出 `permissions`，设置页展示路径和域名。升级时新增权限或修改作用域均需重新授权。

```toml
permissions = ["project.read", "workspace.read", "workspace.write", "network.https", "host.events"]

[host]
read = ["demo-tools/input"]
write = ["demo-tools/output"]
hosts = ["docs.example.org"]
persistent = true
```

- `project.read` 只返回当前工程名称、包名、模块、目标、能力和 SDK 元数据。工程根路径由宿主维护。
- 文件路径从当前工作区根目录计算。只能在指定目录内列举或读取 UTF-8 文本，写入限命令新建文件，父目录必须存在。单文件上限 256 KiB。拒绝隐藏路径、符号链接与敏感文件。创建文件与发送事件会立即生效，不随后续插件错误回滚。
- `network.https` 升级为受限多方法请求：支持 `GET`、`POST`、`PUT`、`DELETE`，每次调用最多 8 次请求，单次响应流式读取上限 1 MiB。只允许授权域名的公网地址和 443 端口，禁止重定向、代理、压缩响应和内网地址。请求头严格使用白名单（如 `Authorization`、`Content-Type`、`Accept`、`X-Api-Key`），`Host`、`Cookie`、`Proxy-Authorization` 等一律拒绝。插件不得自行打开套接字。
- `syntax.read` 必须配合 `editor.read-document`。详见[只读语法树](module-syntax.md#结构查询和只读语法树)。
- 快速调用限 128 个宿主请求和 4 MiB 累计传输；报告后台进度后提升为 1024 个请求和 16 MiB。`host::context` 与 `host::log` 无需额外权限。接口见 [Rust SDK](module-plugin-sdk.md)。

### 插件事件

发布者需要 `host.events`，可用 `host::emit("report.created", &data)` 发送最多 16 KiB 的通知。订阅者须声明 `extension.plugin.events` 及匹配版本的依赖。以下片段用于订阅者清单。

```toml
[[dependencies]]
id = "example.demo-tools"
version = "^0.1"

[[extensions]]
point = "plugin.events"
id = "example.listener.onReport"
version = 1
executable = true
config = { source = "example.demo-tools", topics = ["report.created"] }
```

`PluginHost::start_event_dispatch` 为桌面宿主启动容量为 64 的串行通知队列。队列满时发布失败。服务端填入发送者身份和代号，仅向同代已启用的订阅者传递 `source`、`topic`、`data`。通知处理器不能递归发布或调用服务。独立应用可改用 `set_event_sender` 自行消费。

## API 1.7 后台任务、通知、密钥与 HTTPS

声明 `api_version = "^1.7"` 后可使用下列能力。新增权限会撤销旧版本授权，须由用户在插件管理页重新确认。

- **后台任务进度**：`host::report_progress(task_id, fraction, message, cancellable)` 需要 `host.progress`。首次调用把当前命令提升到可取消的后台任务通道，并在 IDE 状态栏「进程」窗格显示百分比、消息和取消按钮。同一插件同时最多 32 个活动任务；任务 ID 仅允许 1–64 字节的 ASCII 字母、数字和 `. _ -`，进度为 0–1 的有限数。运行结束时宿主自动移除任务。`PluginService::invoke_background` 显式使用后台通道，持久插件按顺序排队；取消通过 `PluginService::cancel_task` 设置协作取消令牌，在宿主调用与 Wasm epoch 检查中生效。嵌入应用可在 UI 线程轮询 `PluginService::drain_ui_events` 接收宿主绑定的任务与通知事件。
- **通知**：`host::notify(group, severity, title, body, actions)` 需要 `host.notifications`。`group` 取 `general`、`build`、`toolchain`、`git`、`device`、`debug`、`learn` 或 `plugins`，`severity` 取 `info`、`success`、`warning` 或 `error`。标题最多 256 字节单行，正文最多 4096 字节，最多 4 个动作。每个动作的 `command` 必须为本插件已声明的命令，IDE 在点击时重新核对插件启用状态与命令可用性，再以命令面板位置调度。通知同时进入右下角气泡和 Notifications 工具窗历史，带动作的通知显示在建议区并可在处理后保留在时间线中，并遵守免打扰与分组静音设置。
- **系统密钥库**：`host::secret_get/set/delete(key)`（SDK 同时提供 `Secrets::get/set/delete`）需要 `storage.secrets` 和活动工作区。宿主使用 `keyring` 写入操作系统密钥库，账户由「插件 ID + 工作区根路径 + 键名」的哈希派生，插件之间与工作区之间相互隔离。键名遵循私有存储键规则（1–128 字节、无控制字符），值限制 1–4096 字节且不含 NUL。无头宿主和测试可通过 `PluginHost::set_secret_vault` 注入 `SecretVault`（内置 `MemorySecretVault` 仅用于非持久测试）。明文 `storage.private` 仍不得保存凭据。
- **多方法受限 HTTPS**：`host::request(method, url, headers, body)` 以及便捷的 `post`/`put`/`delete` 需要 `network.https` 与 `[host] hosts` 精确域名白名单。仅允许 `GET`/`POST`/`PUT`/`DELETE`（请求体仅限 `POST`/`PUT`，最多 256 KiB），`Download`/`get` 保持向后兼容。响应返回状态码、最多 64 个响应头和 UTF-8 正文；3xx 重定向一律拒绝，4xx/5xx 作为响应返回。连接失败对幂等的 `GET`/`PUT`/`DELETE` 最多重试一次；单次请求超时取后台截止时间与 20 秒的较小值，响应分块读取并在每块检查截止时间与取消令牌。DNS 结果在连接前逐地址过滤，仍拒绝回环、私网、链路本地、文档与过渡地址以及非 443 端口。

## 文档事件、编辑器与语言资源

插件可用 `ide.events` v1 订阅元数据事件。例如，在根级申请 `extension.ide.events` 后加入以下声明。

```toml
[[extensions]]
id = "example.client.observe"
point = "ide.events"
version = 1
executable = true
config = { events = ["document.opened", "document.saved"], extensions = ["demo"] }
```

`ide.events` 发送元数据，不能替换编辑器选区。文档事件按可选 `extensions` 过滤，只传文件名。宿主再次检查当前授权、订阅和快照代号。

| 事件 | 载荷 |
| --- | --- |
| `workspace.activated`、`workspace.closed` | 无文件名。关闭通知由宿主在撤销后以无宿主权限的新实例投递，只接受日志消息 |
| `document.opened`、`document.activated`、`document.deactivated`、`document.dirty`、`document.changed`、`document.saved`、`document.closed` | `file`，连续编辑通知可以合并 |
| `build.started`、`build.finished` | `operation` 为 `sync`、`build`、`run` 或 `debug`，结束时附 `success` |
| `debug.changed` | `state` 为 `starting`、`running`、`paused`、`stopped` 或 `failed` |

`ui.editorAnnotations` v1 需要 `editor.read-document` 和 `extensions` 或 `filenames` 选择器。返回 `data.annotations`，最多 256 条。`lens` 需要标题，`decoration` 需要结束位置，`gutter` 可以带命令。坐标使用从零开始的 UTF-16 行列。宿主校验范围、颜色及命令归属，编辑器在点击时重新核对文档与命令状态。

自定义编辑器使用 `ui.editor` v1 可执行扩展点，在 `config` 中提供 `title` 和至少一项 `extensions` 或 `filenames` 选择器。`editable` 默认关闭。宿主检查文件名和选择器，向 `Extension::editor` 传递 `open`、`refresh`、`submit`、`close` 事件。关闭时清除文档内容。只有可写编辑器的 `submit` 允许返回 `data.editor.text`。提交必须引用同插件命令及当前编辑器面板，表单最多 16 项，每值可为布尔值或不超过 4096 字节的字符串。

在 `[[languages]]` 中可用 `patterns` 声明作用域到正则的映射。通过 `snippet_file` 和 `grammar_file` 引用包内片段和语法资源。宿主将每个文件作为 UTF-8 文本读取，分别放入 `snippet_source` 和 `grammar_source`。多种语言可用完全相同的相对路径共用同类资源。包摘要只计入一份文件，按语言展开后的资源总量上限为 32 MiB。语法解析由[独立语法模块](module-syntax.md)完成。API 1.4 使用 `grammar` 选择内置解析器，或添加 `grammar_wasm` 和 `editor.read-document` 权限提供独立语法。`[languages.queries]` 中的文件和语法模块都参与包摘要和撤销。

## 授权表

| 权限 | 允许的范围 |
| --- | --- |
| `editor.read-selection` | 读取命令触发时的选区 |
| `editor.replace-selection` | 请求替换原选区，不能改写其他文件 |
| `editor.read-document` | 读取本次调用的文档，Wasm 语言提供方必须申请 |
| `editor.edit-document` | 允许返回格式化、重命名、代码操作和可写编辑器的编辑建议 |
| `editor.read-workspace` | 同一工程已打开的同语言文档，须同时声明 `workspace = true` |
| `editor.edit-workspace` | 允许返回跨文档重命名建议，宿主逐一验证快照后统一应用 |
| `editor.index-workspace` | 允许语言模块将匹配的索引文档加入已有工作区上下文，另需 `workspace = true`、`index_workspace = true`、文档和工作区读取权限 |
| `lsp.read` | 查询内置语言服务器和离线语义索引（`definition` / `references` / `hover` / `documentSymbol`），受工作区路径边界与非重入守卫限制 |
| `service.call.<插件 ID>` | 调用一个已声明依赖的服务，服务端须明确接受客户端 |
| `storage.private` | 读写每个安装实例的私有明文 JSON，上限 256 键、64 KiB |
| `storage.secrets` | 通过操作系统密钥库按插件 ID 与工作区读写加密凭据 |
| `host.progress` | 在状态栏后台任务窗格报告可取消进度 |
| `host.notifications` | 显示带可选插件命令动作的 IDE 通知 |
| `extension.<point>` | 受限扩展点需要单独授权，原生程序还需用户配置 |
| `process.language-server` | 请求使用用户独立配置的语言服务器，插件不能指定进程路径与参数 |

原生 LSP 是独立的本机进程，享有当前用户的操作系统权限。只配置可信程序。用户在 `dirs::config_dir()/open-deveco/language-servers.toml` 中按插件 ID 和语言 ID 指定绝对路径；文件变更后桌面宿主原子替换映射并回收旧连接，无需重启。插件语言清单还必须声明 `server = true` 和对应权限。附加提供者通过 `targets = ["arkts", "typescript"]` 等语言 ID 注册，保持原文件类型。`providers` 选择 Wasm 回调，`methods` 限制外部语言服务器。按 `priority` 从大到小调度，`exclusive = true` 可在当前方法返回有效结果后终止合并。`adapter` 仅允许内置清单使用。见[语言分派](module-lsp.md)。

```toml
[[servers]]
plugin = "example.language"
language = "demo"
executable = "/absolute/path/to/trusted-language-server"
args = ["--stdio"]
```

## 本机工具与调试

[Local developer tools 示例](../examples/plugins/local-tools/extension.toml) 声明扩展点和权限。安装并启用后，用户还要在 `dirs::config_dir()/open-deveco/plugin-tools.toml` 中配置具体动作；文件修改后自动重新载入，无效编辑保留上一份有效配置。以下示例只打印一行文本，请替换项目和程序的绝对路径。

```toml
[[tools]]
id = "verify"
title = "Verify project"
plugin = "example.local-tools"
contribution = "example.local-tools.run.task"
point = "run.task"
workspace = "/absolute/path/to/project"
executable = "/bin/echo"
args = ["Verified local tool action"]
timeout_secs = 30
```

每个动作的 `id` 唯一。`plugin`、`contribution`、`point` 要与已启用的声明匹配，清单须声明对应的 `extension.<point>` 权限。工作区绝对路径要与当前工程一致。用户直接控制程序、参数和工作目录，原生进程享有本机用户权限。超时范围为 1 到 600 秒，默认 30 秒。取消仅管理直接启动的进程。

| 入口 | 扩展点 | 配置与效果 |
| --- | --- | --- |
| 运行 | `run.task`、`test.runner` | 启动本地任务，收集输出与退出状态 |
| 运行 | `debug.adapter` | 增加 `adapter = "lldb"`、`method = "launch"` 或 `"attach"`，`params` 传入 DAP 启动参数，接入[调试面板](module-dap.md) |
| 工具 | `vcs.action` | 执行用户配置的版本控制操作 |
| 工具 | `mcp.server` | 用 stdio 初始化，按 `method` 和 `params` 完成一次请求后结束，支持 `tools/list`、`tools/call`、`resources/list`、`resources/read`、`prompts/list`、`prompts/get` |

本机工具可由“工具”菜单取消。切换工程或撤销授权会使旧任务失效。调试器由桌面端交给 DAP 后端管理，停用插件时断开关联会话。完整运行范围见[阶段记录](phase-7-platform.md)。

### 测试树与版本控制列表

`test.runner` 和 `vcs.action` 可用两种方式交付。Wasm 插件声明 `executable = true`、`config.title` 以及对应的 `extension.<point>` 权限，点击后由 `Extension::provider` 返回 `tool_report(...)`。本机工具使用上述用户配置。`format` 默认是 `"text"`，使用 `"json"` 时标准输出应仅包含一个报告。

```json
{"kind":"tests","cases":[{"suite":"Editor","name":"Open","status":"failed","file":"sample.demo","line":2,"duration_ms":8,"message":"Missing title"}]}
```

```json
{"kind":"changes","changes":[{"path":"src/main.rs","status":"modified","staged":false}]}
```

用例状态为 `discovered`、`passed`、`failed` 或 `skipped`。测试程序正常退出且报告包含失败用例时，非零退出码仍保留测试树。变更状态可用 `added`、`modified`、`deleted`、`renamed`、`copied`、`untracked`、`conflicted`，可用 `previous` 携带原路径。报告最多 4096 行，位置用相对路径和从 1 开始的行号，导航只匹配当前项目已有文件。`Profile::run` 现返回 `Result<Output, String>`，调用方按 `Output::Text` 或 `Output::Report` 处理结果。

在 `plugin-tools.toml` 中按实际平台替换 Git 路径和工作区，保存后自动生效。选择“工具”菜单的对应动作，按暂存状态查看文件，点击文件名跳转。

```toml
[[tools]]
id = "status"
title = "Working tree"
plugin = "example.local-tools"
contribution = "example.local-tools.vcs.action"
point = "vcs.action"
workspace = "/absolute/path/to/project"
executable = "/usr/bin/git"
args = ["status", "--porcelain=v1", "-z", "--untracked-files=all"]
format = "git-status"
```

### 发现、运行和调试单个测试

[示例](../examples/plugins/demo-tools/extension.toml)在 Wasm `test.runner` 贡献项里设置 `config = { title = "Demo Tools · Language tests", cases = true }`。本机 JSON 测试工具在 `[[tools]]` 中设置 `test_cases = true`。两种模式下同一份报告的 `(suite, name)` 都须唯一。

| 操作 | 输入 JSON | 输出 |
| --- | --- | --- |
| 列出用例 | `{"action":"discover"}` | 全部用例，状态为 `discovered`，不执行测试 |
| 运行全部 | `{"action":"run"}` | 全部结果 |
| 运行一个 | `{"action":"runCase","suite":"Demo syntax","name":"Comment"}` | 只返回同组同名的一个结果，工作台保留其他用例 |

Wasm 通过 `test_request(&request)` 解析请求。本机工具使用环境变量 `OPEN_DEVECO_TEST_REQUEST` 读取同一段 JSON，参数列表固定。未启用 `test_cases` 的程序沿用原有参数。宿主拒绝伪造的用例名、重复标识和不匹配的报告。

当同一个 Wasm 插件同时订阅 `document.saved` 后，测试树可开启“保存时自动发现测试”。只有符合订阅后缀、授权仍有效、保存事件成功送达时才会重新发现。任务执行期间连续保存只排队一次。刷新不会切换底部面板，不自动运行测试或启动原生程序。切换工程、撤销权限、切换报告或手动停止会使原监听失效。

按用例调试时，在某个已有的本机 `debug.adapter` 配置中加入以下字段。该配置只在相应测试行显示。`runner` 使用本机测试配置的 `id`，或 `wasm:` 加 Wasm 贡献 ID。调试所需的程序和参数由本机配置提供。测试报告中的内容不会被插入参数。

```toml
test_debug = { runner = "wasm:example.demo-tools.tests", suite = "Demo syntax", name = "Comment" }
```

## 分发与演进

### 签名插件市场

未预置仓库的发行包默认打开「已安装」页。在「设置 → 插件 → 插件市场」中，可从磁盘安装本地插件目录，或按以下步骤添加团队或社区维护的签名仓库。

1. 向仓库维护者索取 HTTPS 索引地址和 Ed25519 原始公钥（32 字节，表示为 64 位十六进制数）。通过独立的可信渠道核对公钥。不要从待验证的索引中取得信任依据。
2. 在右栏填写仓库 ID、索引地址和公钥。ID 最长 128 个字符，使用英文字母、数字、短横线或下划线，允许用点分隔非空段。地址须直接指向索引文件，不含凭据、查询参数或片段。输入框中的示例只提示格式。宿主使用 `PluginService::validate_marketplace_source` 在本地检查格式、重复 ID 和已安装插件固定的来源。
3. 核对无误后勾选信任该公钥的选项，点击「添加仓库」。编辑任一字段都会取消本次确认。保存时宿主再次校验，在线时拉取索引及其 `.sig` 签名，验签成功后才展示插件。离线时仅保存配置。
4. 后续可通过齿轮菜单管理仓库、HTTP 代理和离线模式。最多配置 16 个仓库，包含发行包预置的仓库。移除自定义仓库会停止同步，仍保留现有安装。已安装插件固定仓库 ID、地址与公钥，无法被本地目录、其他仓库或替换后的密钥接管。同一插件 ID 出现在多个仓库时，仅实际安装来源显示已安装版本。其他仓库的详情标明 ID 冲突及实际来源。

发行方可在受保护的构建流程中成对提供 `OPEN_DEVECO_MARKETPLACE_INDEX`（HTTPS 索引地址）和 `OPEN_DEVECO_MARKETPLACE_KEY`（上述十六进制公钥）。构建时应从独立渠道确认二者，随发行包固化为只读的 `official` 仓库。缺少任一值、格式错误或使用 HTTP 时均不注册默认源。用户添加的仓库不能占用 `official`。索引由仓库为插件的发布者名称背书，私钥只保留在发布系统。

在「已安装」页点击更新数量，查看可升级的插件并检查当前选中版本的权限和更新记录。逐项更新后，列表会移除已升级的条目并选中下一项。取消勾选「有可用更新」可返回完整的已安装列表，点击「插件市场」可浏览全部候选项。

默认按需检查。打开市场时读取索引，启用自动检查后还会在启动时及此后每六小时查询一次，仅提示更新。离线模式禁止新的市场请求。请求使用保存的 HTTP 代理，回环测试服务直连。一个源发生连接、签名或格式错误时，其他验证成功的源仍可使用。协议和发布步骤见[静态仓库](../crates/plugin-sdk/README.md#发布到静态插件仓库)。

索引先验签再解析。每个仓库固定最高修订号与内容摘要，拒绝回放和同号修改。按 API 与 IDE 版本选择最高兼容且未撤回的版本。下载前再核对索引，将 ZIP 摘要、包签名、身份与权限和已展示的版本一一比对。只接受有界的同源内容，禁止重定向、链接和越界路径。升级提示会核对实际安装来源、插件 ID、已安装版本和目标版本。仅对应的候选版本显示新增权限提示。新的包通过原有 `PluginHost` 安装流程和原子注册表写入生效，不会自动授予新增权限。许可证按声明的 SPDX 标识给出初步兼容性提示，分发方仍须核对具体条款和依赖。

收到已签名的撤回标志后，立即清空该版本的全局与工作区授权并停用。桌面宿主调用 `PluginHost::link_windows`，同配置目录的其他窗口同步已提交的注册表，保持各自的工作区与运行时隔离。离线运行只知道上次已验证的撤回状态。升级保留一份可用旧包，回滚会重新检查摘要、公钥与签名；已知被撤回的版本不能回滚。

用户配置 `open-deveco/plugin-sources.toml` 后，可在插件页主动检查离线目录并选择安装或升级。`PluginHost::open_with_sources` 接收可信配置，按插件 ID、绝对目录和 Ed25519 公钥校验 `extension.sig`。安装时再次核对版本与摘要。详见[离线签名分发](../crates/plugin-sdk/README.md#离线签名分发)和[发布测试](../crates/plugin/tests/releases.rs)。

离线源配置按条目隔离：无效的 `[[sources]]` 项、缺失字段或保留 ID 不会禁用整个插件宿主，也不影响其他有效源、本地磁盘安装或插件管理。宿主通过 `PluginService::source_status` 返回 `PluginSourceStatus`（配置路径、文件级错误与逐条 `PluginSourceIssue`），市场页面据此显示可操作诊断并继续提供添加源和从磁盘安装。

新增一类能力应先用有版本的扩展点定义配置、输入和输出，再实现宿主调用与结果校验，并测试授权、停用、失效响应与错误隔离。涉及其他后端必须通过 core 契约和 desktop 编排。不得仅凭清单中的名字认定一项平台能力已实现。

## 开发者工具链

`ode-plugin`（[cli.rs](../crates/plugin/src/cli.rs)）提供完整本地开发流程：

- `init DIR [--template command|theme|zed]` 生成 Open-DevEco Rust 命令、主题或 Zed 扩展骨架；默认骨架附带可校验的占位组件，构建后覆盖。
- `check DIR` 与 `pack DIR NEW_DIRECTORY` 继续验证清单、贡献项与资源并生成可签名目录。
- `build DIR [--release] [--no-grammar]` 编译 `wasm32-wasip2` 组件并复制到清单声明的 `component`，存在 `grammar.js` 时调用 `tree-sitter` 生成并链接 `.wasm` 语法。
- `dev DIR [--watch]` 构建并安装/重载到当前用户插件配置目录；`--watch` 监听源文件变化，保存后自动重建并写入注册表，IDE 中的 Dev Extension 自动热重载。
- `keygen` 生成 PKCS#8 Ed25519 私钥并打印公钥；`sign DIR --key FILE` 写入 `extension.sig`；`index RELEASE_DIR... --key FILE --base-url URL --out DIR` 打包 ZIP、合并已有修订并签署 `index.json`/`index.json.sig`。
- `import-zed DIR` 校验 Zed 扩展清单与 `languages/*/config.toml`，输出转换预览（可选 `--out`/`--json`），不修改源目录。
- `test DIR` 在插件目录运行原生 `cargo test`，配合 SDK 的 `MockHost` 无需 Wasmtime 即可测试完整插件逻辑。

## 验证

[依赖与服务集成测试](../crates/plugin/tests/dependencies.rs) 覆盖作用域变更、权限升级、环与可选依赖、资源指纹、服务隔离、编辑器写入和生命周期通知。测试用 Wasm 组件直接构造协议消息，验证宿主的检查独立于 SDK。

```bash
cargo test -p open-deveco-plugin -- --test-threads=1
cargo test -p open-deveco-lsp -- --test-threads=1
cargo test -p open-deveco-ui -- --test-threads=1
./scripts/test-plugin.sh
```

最后一项先编译真实 Rust 插件，再运行 [Wasm 集成测试](../crates/desktop/tests/plugin_wasm.rs)。该测试单独运行，以便只开发宿主的环境仍可执行全工作区测试。

## API 1.6 的扩展点

`refactor.provider` 通过专用的 `refactor` 请求调度。清单和调用均校验所属语言、节点读写、文档读写及工作区范围。声明 `syntax.write` 不授予磁盘写入权。返回值只用于[重构预览](module-plugin-sdk.md#api-16-的节点级重构)，代码操作使用相同的快照确认流程。

### 测试覆盖率

API 1.6 的 `test.runner` 在原有测试和单用例发现之外，可处理 `TestRequest::Coverage`。授权仍为 `extension.test.runner`。以下示例使用独立的 Wasm 测试提供者。

```toml
[[extensions]]
point = "test.runner"
id = "example.tests.suite"
version = 1
executable = true
config = { title = "Suite", coverage = true }
```

用户从运行菜单或测试报告选择「运行并统计覆盖率」后，Wasm 通过 `test_request(&request)?` 得到 `TestRequest::Coverage`。返回 `tool_report(ToolReport::Coverage { files })`。下例展示与本机 JSON 测试运行器共用的报文。

```json
{
  "kind": "coverage",
  "files": [{
    "path": "src/sample.demo",
    "lines": [{"line": 1, "hits": 2}, {"line": 2, "hits": 0}],
    "branches": [{"line": 1, "covered": 1, "total": 2}],
    "functions": [{"line": 1, "name": "run", "hits": 2}]
  }]
}
```

- `CoverageFile.path` 使用工作区相对路径，以正斜杠分隔。行号从 1 开始，`hits` 是非负整数。每行最多一个命中计数和一个分支汇总。函数按行号和名称区分。三组中没有采集的维度可省略，界面显示「无数据」。报告须包含实际记录，最多 4096 个文件、总计 100000 条明细。
- 运行器在普通运行、发现、单个用例和覆盖率模式中须返回匹配的结果。未声明的覆盖率请求会被拒绝。宿主检查目录、重复计数和 `covered <= total`，使用 `CoverageSummary::of(&files)` 累加实际命中数和总数，不平均各文件的百分比。
- 本机 JSON 运行器在用户的 `plugin-tools.toml` 中配置 `format = "json"` 与 `test_coverage = true`。运行器从环境变量 `OPEN_DEVECO_TEST_REQUEST` 接收 `{"action":"coverage"}`，标准输出写入上述 JSON。可与 `test_cases = true` 并用。

本机 LCOV 运行器需匹配已授权的非 Wasm `test.runner` 声明。将下例中的路径替换为用户拥有的可执行文件及工作区，程序直接把 LCOV tracefile 写到标准输出，无需 JSON 包装。

```toml
[[tools]]
id = "local.coverage"
title = "Native tests"
plugin = "example.tests"
point = "test.runner"
contribution = "example.tests.native"
workspace = "/absolute/path/to/workspace"
executable = "/absolute/path/to/test-runner"
args = ["--coverage", "--lcov-stdout"]
format = "lcov"
```

LCOV 支持工作区相对路径及工作区内绝对路径。识别 `SF`、`DA`、`BRDA`、`FN`/`FNDA`、`FNL`/`FNA` 和 `end_of_record`。同一文件的多次记录按位置合并，未执行的分支计为未覆盖。程序必须正常退出，标准输出仍受 1 MiB 限制。运行器输出中的文件路径不会作为命令参数或文件读取请求传递给宿主。

报告可筛选未完全覆盖的文件，点击文件跳转到第一个未完全覆盖的位置。主编辑器与分屏用绿色、黄色和红色区分全部命中、部分命中和未命中，标记可隐藏。编辑报告所涉及的文件后，旧统计和跳转失效。磁盘监视器只能通知工作区变化，刷新文件树时也会保守地使报告失效。保存后可直接在原报告重新运行。切换工作区或变更插件授权会移除原报告。

### 版本控制提供方（API 1.6）

工具菜单中的「提交」及变更报告可打开左侧提交面板，标题栏可选择提供方。底部 Git 提交图使用内置 Git 服务。内置 Git 使用工作区根目录对应的本地仓库。插件可以通过 `vcs.provider` 添加自己的提供方。原有 `vcs.action` 仍可独立提交变更报告。以下为 `extension.toml` 中的相关条目。

```toml
permissions = ["extension.vcs.provider", "vcs.read", "vcs.write"]

[[extensions]]
id = "example.review.repository"
point = "vcs.provider"
version = 1
executable = true
config = { title = "Review", git = true, operations = ["status", "diff", "history", "branches", "conflict", "blame", "stage", "unstage", "commit", "resolve", "createBranch", "switchBranch", "mergeBranch", "merge"] }
```

- `status` 必填。只读提供方可省略 `vcs.write` 并仅声明前六类读取操作。扩展需要安装、启用并取得当前工作区的相应授权。每个提供方只能响应已声明的操作。用户可以随时选回内置 Git。
- 配置 `git = true` 并申请 `vcs.read` 后，桌面宿主只将当次用户所选读取操作的结果放入 `input.git`。插件可补充状态、筛选历史等。返回 `DelegateGit` 时沿用这份快照，避免重复读取。未配置时插件没有此快照。预览和确认写操作时，宿主不会向插件发送索引内容或确认信息。参见 [Demo Git 清单](../examples/plugins/demo-tools/extension.toml) 与 [Rust 回调](../examples/plugins/demo-tools/src/lib.rs)。
- SDK 通过 `Extension::vcs(request: Request, input: vcs::Request) -> Result<vcs::Response, String>` 分派。输入包含扩展 ID、授权代次与强类型 `Operation`。宿主在 `Request.data` 传入 `{"point":"vcs.provider","input":...}`。插件可直接返回 `Status`、`Diff`、`History`、`Branches`、`Blame` 或 `Conflict`，也可返回 `DelegateGit` 将原用户操作委派给 Git。宿主校验结果与操作类型及相对路径。插件不能替换命令、根目录、操作参数或确认快照。`vcs.write` 只允许委派宿主已有的变更操作。
- Git 使用无 shell 的参数列表及字面路径。单次输出限 1 MiB，最多显示 4,096 项变更和最近 100 条提交。展示暂存区与工作区差异，可单文件暂存和取消暂存。提交始终覆盖整个暂存区，执行前显示暂存差异与提交信息。创建本地分支不自动切换，切换要求干净的工作区及已保存的编辑缓冲区。操作遵循本地 Git 的作者、签名与钩子配置，仅应在受信任的仓库中确认操作。
- `mergeBranch` 仅允许本地快进合并。需要处理分叉时，在提供方清单中单独声明 `merge` 并取得当前工作区的 `vcs.write` 权限。插件只能委派用户所选的本地分支。两个操作都要求本地分支、干净的工作区与索引、已保存的编辑器和空闲的 Git 状态。
- 合并预览包含源与目标提交、待合入的提交及从共同祖先计算的补丁。确认时宿主再次核对提供方、授权代次、仓库和两端提交，使用确认过的提交 ID 执行操作。可快进时直接前移当前分支。分叉时 `merge` 准备合并并在提交前停止。冲突解决、提交或中止由用户在宿主中另行确认。插件不能传入 Git 参数、确认快照或合并结果。
- `blame` 逐行展示所选文件的提交、作者、摘要和文本，默认使用当前编辑文件在磁盘上的版本。最多 4,096 行，不转发邮件地址或原始 Git 元数据。新增的时间戳、`previous` 修订及路径字段带 serde 默认值，旧提供方响应可继续解析；宿主会校验这些路径与长度。
- `conflict` 分别展示共同祖先、当前版本与合入版本，缺失的阶段会明确标识。先用编辑器手动合并并保存，再点击“标记为已解决”。宿主拒绝仍含冲突标记的文件，用户确认后暂存已保存的结果，不自动选择任一分支覆盖文件。
- 所有变更均采用预览和确认两阶段。预览保留操作、授权代次、提供方、工作区、HEAD 和相关索引或文件版本，确认时重新计算。若内容或目标分支已改变，则拒绝旧预览。确认阶段不会再次调用插件。此机制防止使用过期的界面状态，无法阻止独立的 Git 进程在校验后并发修改仓库。
- [协议](../crates/core/src/plugin/vcs.rs)、[宿主校验](../crates/desktop/src/vcs.rs)、[Git 实现](../crates/project/src/git/vcs.rs)、[提交面板](../crates/ui/src/plugins/vcs.rs) 和 [临时仓库测试](../crates/project/src/git/vcs/tests.rs) 各自独立。可用 `cargo test -p open-deveco-project git::vcs::tests -- --test-threads=1` 验证真实的暂存、提交、分支切换、合并冲突与过期预览。

构建 Demo Tools 的 Wasm 组件后，运行 `cargo test -p open-deveco-desktop --bin open-deveco vcs_guest_reads_a_real_repository_and_loses_access_when_disabled -- --ignored --test-threads=1` 验证真实仓库、插件读取、禁用和权限拦截。

## 声明式插件发现

桌面宿主启动时默认检查 `~/.open-deveco/plugins/` 的直属子目录。[便携配置](module-core.md)只检查 `OPEN_DEVECO_HOME/config/plugins/`。每个插件使用一个目录，内含 `extension.toml`。自动发现仅接受无需权限的数据包，包括主题、`project.template`（v1/v2 工程或模块骨架）与 `project.fileTemplate` 文件模板组以及 JSON5 规则。可执行组件和工具仍需在设置中安装并审批。已签名来源、已停用状态和不同来源的同名安装均受保护。使用插件管理页的重载和卸载来更新或删除托管副本。

```toml
id = "example"
name = "Example"
version = "1.0.0"
api_version = "1"
schema_version = 1

[[extensions]]
id = "example.home"
point = "project.template"
version = 1
[extensions.config]
title = "Hello ArkUI"
index = """
@Entry
@Component
struct Index {
  build() { Text('Hello ArkUI') }
}
"""

[[extensions]]
id = "example.config"
point = "json5.schema"
version = 1
[extensions.config]
filename = "example.json5"
schema = { type = "object", required = ["title"], properties = { title = { type = "string" } } }
```

新建应用时可搜索模板标题。宿主按向导选择的模块名创建 Stage 模型的 Empty Ability 工程，插件只提供 `<模块名>/src/main/ets/pages/Index.ets` 内容。JSON5 规则精确匹配文件名，支持对象属性、必填字段、类型、枚举、常量、数组项、长度和数值边界。规则不允许远程引用或正则表达式。详见[清单类型](../crates/core/src/plugin/manifest.rs)。

## 工程视图、模板与 Search Everywhere 扩展

以下扩展点均由插件清单声明、安装与授权后在 IDE 中生效；回调结果在宿主校验后才进入界面，后台任务按代际、节流与最新请求丢弃过期结果。

- `ui.projectViewDecorator`（版本 1、可执行、权限 `extension.ui.projectViewDecorator`）按 `paths`（工作区相对路径前缀）、`extensions`、`filenames` 选择工程树节点，并向 `entry/src/main/ets` 等节点返回 `data.decorations`：`node`、`suffix`（灰色/彩色版本后缀）、`badge`（角标）、`color`/`badge_color`（`#RRGGBB`）和 `tooltip`。宿主批量发送当前可见节点并在 80 ms 内合并请求，只接受请求内节点的首个合法结果。
- `ui.treeProvider`（版本 1、可执行、权限 `extension.ui.treeProvider`）的 `config.mode = "virtual"` 在工程树现有目录下插入虚拟节点，`mode = "view"` 且 `title` 非空时在工程树视图菜单注册独立侧边树。请求在 `data.parents` 提供根或目录列表；节点可声明 `parent`（父目录或多个响应内节点）、`path`（打开工程文件）、`command`（仅运行本插件命令）、`icon`、`suffix`、`badge`、`color`、`tooltip`。嵌套节点、展开/折叠和调用顺序在 UI 线程校验与合并。
- `project.template` 版本 2（声明式）支持 `files` 多文件映射、`kind = "project" | "module"` 及 `fields` 自定义向导字段。占位符 `{{project}}`、`{{module}}`、`{{projectName}}`、`{{bundle}}` 与字段键在路径和内容中替换；未知 `{{...}}` 原样保留以兼容 ArkUI/HML 模板语法。渲染路径拒绝 `..`、绝对路径、控制字符和重复目标。`kind = "module"` 模板出现在工程树与文件菜单的 `New` 子菜单，点击后打开带自定义字段的向导并通过 `ProjectService::create_scaffold_files` 创建多级文件；`kind = "project"` 模板出现在新建工程向导并先生成基础工程后覆盖/追加模板文件（可同时提供模块文件和后置 `build-profile.json5` 配置）。v1 `{ title, index }` 继续可用。
- `project.fileTemplate`（版本 1、声明式）通过 `templates` 注入 `New` 菜单下的分组子菜单；每项声明 `name`、`extension`、`text`、可选 `children` 同目录兄弟文件以及 `live`/`reformat`，生成的模板沿用“新建文件”的内联文件名输入与占位符替换。
- `ui.searchEverywhere`（版本 1、可执行、权限 `extension.ui.searchEverywhere`）的 `config.mode = "tab"` 在随处搜索里注册独立页签（需要 `title`），`mode = "all"` 把命中混入“全部”结果。请求携带 `query`、`mode` 和 `limit`，响应 `data.results` 每项包含 `title`、可选 `subtitle`、`path`/`line`/`column`（工作区相对路径）、`command`（仅本插件命令）或 `icon`。单击路径结果先在当前编辑区预览，双击/回车执行跳转或命令；查询变化会取消旧定时器并丢弃过期代际或旧序号结果。

所有插件命令（含 `keybinding` 中的双段 Chord 与单修饰键）现在都出现在“设置 → 键盘映射”的「插件」分组，可录制新组合、移除或重置。覆盖项以 `plugin:<命令 ID>` 保存到现有键位映射预设中；冲突检查同时覆盖内置动作与插件命令。运行时 Chord 先匹配首段并在 1.5 秒窗口内等待次段；`host.context` 权限的 `host::set_context(key, value)` 只允许发布非保留命名空间。

## 插件诊断

从「帮助 → 诊断工具 → 插件诊断」或插件设置页打开当前工程窗口的插件诊断。列表展示插件名、版本、加载耗时、超时和 Wasm 陷阱次数以及最近错误。加载耗时包括读取安装包与按需编译的累计时间。超时和陷阱由宿主运行时分类。重新载入安装实例后重新计数。

点击「刷新」获取最新数据。禁用操作复用插件管理页的授权与目录刷新流程，重新启用需在插件设置页确认相应权限。
