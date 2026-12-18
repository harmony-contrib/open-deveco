# 模块文档：`open-deveco-dap`（`crates/dap`）

- **路径**：[../crates/dap/](../crates/dap/)
- **定位**：实现 `DapService` Trait，采用双模式后端管理 ArkTS 与 Native 调试会话：
  1. 标准 DAP 客户端（Stdio/TCP），兼容 `ohosvscode/arkts-dap`、LLVM `lldb-dap` 与用户配置的本机插件适配器。
  2. 内置纯 Rust RFC 6455 WebSocket + ArkJS CDP 桥接器（直接连接 `hdc fport tcp:<port> ark:<pid>@Debugger`）。
- **关键依赖**：`open-deveco-core`、`serde_json`、`log`。

---

## 1. 文件结构

| 文件 | 职责 |
| :--- | :--- |
| [../crates/dap/src/lib.rs](../crates/dap/src/lib.rs) | 模块声明、`pub use manager::DapManager` 公开重导出与原有集成测试 |
| [../crates/dap/src/manager.rs](../crates/dap/src/manager.rs) | `DapManager` 会话注册表与固有实现（`connect_dap_tcp` / 内部 `start_dap_session` / `start_cdp_session`）、`TransportHandle` 与 `ManagedDebugSession` 内部类型、`group_breakpoints` 断点分组 |
| [../crates/dap/src/service.rs](../crates/dap/src/service.rs) | `DapManager` 实现 `DapService`（会话生命周期、断点管理、继续/暂停/步过/步入/跳出、帧切换、表达式求值与实时快照） |
| [../crates/dap/src/dap_client.rs](../crates/dap/src/dap_client.rs) | 标准 DAP `Content-Length` 帧读写与 Stdio/TCP 客户端 `DapClient`，自动探测 `arkts-dap` / `lldb-dap` 并拉取 `stopped` 栈帧/作用域/变量 |
| [../crates/dap/src/adapter.rs](../crates/dap/src/adapter.rs) | 用户配置的插件 DAP 适配器启动握手、条件断点、取消和超时 |
| [../crates/dap/src/cdp_bridge.rs](../crates/dap/src/cdp_bridge.rs) | 纯 Rust WebSocket 握手/帧编解码与 ArkJS CDP `CdpClient`（`Debugger.enable` / `setBreakpointByUrl` / `paused` / `resume` / `evaluateOnCallFrame`） |
| [inspection.rs](../crates/dap/src/inspection.rs) | 两种协议共用的暂停、切帧、作用域与 Watch 刷新策略 |
| [source_map.rs](../crates/dap/src/source_map.rs) | 加载 Hvigor 和独立 Source Map v3，建立生成位置与源码位置的双向索引 |

---

## 2. 插件调试适配器

桌面宿主先核对用户配置、工作区、插件权限和版本，再把本机适配器路径及参数交给调试服务。适配器作为独立本机进程运行，拥有当前用户的系统权限。插件的 Wasm 模块无法通过此接口自行提供进程路径或命令行。

```rust
pub fn start_adapter(
    &self,
    executable: &Path,
    args: &[String],
    adapter_id: &str,
    method: &str,
    params: serde_json::Value,
    config: DebugSessionConfig,
    cancelled: impl Fn() -> bool,
) -> CoreResult<DebugSessionHandle>
```

- `DapManager::start_adapter` 只接受已存在文件的绝对路径。它直接将参数逐项交给进程，工作目录取自 `config.workspace_root`，不查找 PATH 中的替代程序。
- `initialize` 完成后发送 `launch` 或 `attach`，参数为 `params` JSON 对象。需要配置时会先等待 `initialized`，保留早到的输出和暂停事件，按文件分组设置断点与条件。仅在适配器声明支持时发送 `configurationDone`。启动响应可以先于 `initialized`，也可以延迟到配置结束后。
- 所有握手步骤共用 12 秒期限。等待期间每隔最多 20 毫秒检查取消条件，宿主可提前结束操作。独立写线程使适配器停止读取标准输入时也能取消。启动失败会终止并等待适配器子进程退出，不注册会话。
- 启动成功的快照使用 `DebugBackendKind::Plugin`，后续断点、单步、求值及停止操作继续使用 `DapService`。停止 `attach` 会话时用 `terminateDebuggee: false` 脱离，只有 `launch` 请求终止被调试程序。客户端不提供反向终端或嵌套调试请求。
- [plugin_adapter.rs](../crates/dap/tests/plugin_adapter.rs) 以测试程序自身作为 stdio 适配器，覆盖早到与延迟响应、条件断点、控制台输出、求值、停止语义、失败和取消后的进程回收。无需设备或外部 SDK。

## 3. 断点与异常

`DapService::set_source_breakpoints` 按文件替换整组断点。空列表清除该文件的断点，禁用项保留在编辑器中。源码行号从 1 开始，`enabled` 默认为真。

- DAP 传递 `condition`、`hitCondition` 和 `logMessage`。适配器负责执行条件、计数和日志插值。异常过滤器按适配器声明选择。
- CDP 用 `Debugger.setBreakpointByUrl` 设置条件。普通日志断点通过返回假的条件打印含 `{表达式}` 的消息。指定命中次数时按目标和断点计数，只有满足条件的第 N 次触发动作。未达到次数和仅输出日志时自动继续，异常暂停单独处理。
- 异常模式有关闭、仅未捕获和全部三种。CDP 分别对应 `none`、`uncaught`、`all`。

## 4. 线程、栈帧与变量引用

暂停后读取线程和调用栈，默认选择首帧。切换帧会载入各作用域的顶层变量，并在新帧重算 Watch。子节点按需通过 `expand_variables` 加载。继续运行、重新暂停或切换帧后，调用方须丢弃之前的变量引用。快照的 `revision` 用于识别过期操作。

DAP 通过 `threads` 和 `stackTrace` 选取线程。CDP 将支持 `Target.setAutoAttach` 的运行时提供的子会话映射为线程，并按目标隔离脚本、对象和栈帧 ID。仅暴露主调试通道的运行时只能显示主线程。对象树包含运行时返回的普通、内部和私有属性，集合元素取决于运行时提供的属性描述。

DAP 写入使用 `setVariable`。CDP 对作用域内的变量使用 `Debugger.setVariableValue`，对对象属性使用 `Runtime.callFunctionOn`。写入成功后重新读取当前帧。悬浮求值使用 DAP 的 `hover` 上下文或 CDP 的 `throwOnSideEffect`，与用户主动执行的控制台表达式分开。

## 5. 源码定位与补丁

支持独立 `sourcemap.json` 和按脚本键分组的 Hvigor `sourceMaps.map`。调试启动时按产品读取输出和中间目录。VLQ 映射内部使用从 0 开始的行列，查找只在同一行进行，遇到无映射片段时保留生成位置。脚本按完整键或唯一的路径后缀匹配。

CDP 设置断点时反查生成脚本和列。DAP 保留适配器的源码断点语义。两个后端都可把生成位置还原到工程源码。应用 HQF 后，`update_source_map` 用补丁中的映射覆盖相应脚本，并重新绑定断点。构建与设备操作分别由 [构建服务](module-build.md) 和 [设备服务](module-device.md) 执行。

## 运行配置中的原生调试

指定 Native 时，通过 HDC 映射用户指定的设备端口，LLDB DAP 使用 gdb-remote 连接该本机端口。符号目录按配置顺序加入搜索路径，可切换全局变量和 gdb-remote 报文日志。禁止把远端 PID 作为本机进程 ID 附加。
