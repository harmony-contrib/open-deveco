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

## 3. 独立测试验证

```bash
cargo test --offline -p open-deveco-dap -j 1 -- --test-threads=1
```

## 运行配置中的原生调试

指定 Native 时，通过 HDC 映射用户指定的设备端口，LLDB DAP 使用 gdb-remote 连接该本机端口。符号目录按配置顺序加入搜索路径，可切换全局变量和 gdb-remote 报文日志。禁止把远端 PID 作为本机进程 ID 附加。
