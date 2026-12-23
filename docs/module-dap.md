# 模块文档：`open-deveco-dap`（`crates/dap`）

- **路径**：[../crates/dap/](../crates/dap/)
- **定位**：实现 `DapService` Trait，采用双模式后端管理 ArkTS 与 Native 调试会话：
  1. 标准 DAP 客户端（Stdio/TCP），兼容 `ohosvscode/arkts-dap`、LLVM `lldb-dap` 与用户配置的本机插件适配器。
  2. 内置纯 Rust RFC 6455 WebSocket + ArkJS CDP 桥接器（直接连接 `hdc fport tcp:<port> ark:<pid>@Debugger`）。
- **关键依赖**：`open-deveco-core`、`serde_json`、`log`、`base64`。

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
| [native.rs](../crates/dap/src/native.rs) | 选择目标架构的 LLDB 服务端、查找符号和 sysroot、生成附加命令 |
| [orchestration.rs](../crates/dap/src/orchestration.rs) | 通过设备服务管理转发和附加，关联两套调试器，合并断点与控制台 |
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

`thread_stacks` 在给定暂停版本下读取各线程的调用栈，供调试面板导出线程转储；读取栈不会切换当前线程、帧或活动停止状态，版本过期时返回上下文失效。`variable_json_at` 可直接编码 Evaluate 与悬浮树中的任意变量引用，无需先把变量放进 Watch。

DAP 通过 `threads` 和 `stackTrace` 选取线程。CDP 将支持 `Target.setAutoAttach` 的运行时提供的子会话映射为线程，并按目标隔离脚本、对象和栈帧 ID。仅暴露主调试通道的运行时只能显示主线程。对象树包含运行时返回的普通、内部和私有属性，集合元素取决于运行时提供的属性描述。

DAP 写入使用 `setVariable`。CDP 对作用域内的变量使用 `Debugger.setVariableValue`，对对象属性使用 `Runtime.callFunctionOn`。写入成功后重新读取当前帧。悬浮求值使用 DAP 的 `hover` 上下文或 CDP 的 `throwOnSideEffect`，与用户主动执行的控制台表达式分开。采样得到的 ArkTS 调用栈仍按只读帧处理。

## 5. 源码定位与补丁

支持独立 `sourcemap.json` 和按脚本键分组的 Hvigor `sourceMaps.map`。调试启动时按产品读取输出和中间目录。VLQ 映射内部使用从 0 开始的行列，查找只在同一行进行，遇到无映射片段时保留生成位置。脚本按完整键或唯一的路径后缀匹配。

CDP 设置断点时反查生成脚本和列。DAP 保留适配器的源码断点语义。两个后端都可把生成位置还原到工程源码。应用 HQF 后，`update_source_map` 用补丁中的映射覆盖相应脚本，并重新绑定断点。构建与设备操作分别由 [构建服务](module-build.md) 和 [设备服务](module-device.md) 执行。

## 原生与混合调试

通过 `DapManager::with_device` 注入[设备服务](module-device.md)。启动应用后传入设备、包名和 PID，也可从进程列表选择已有目标。调用方已提供本机转发端口时，单引擎会话沿用现有连接，转发仍由调用方管理。

1. Native 根据设备架构在 SDK 中查找对应的签名版 `lldb-server`，或从 NDK 的 `llvm/lib/clang/<版本>` 中选择匹配的服务端。设备服务负责推送、附加和确认监听。设备端口默认为 1234，本机转发端口动态分配。
2. 主机端优先使用 NDK 的 `lldb-dap` 或 `lldb-vscode`。`initCommands` 设置可用的 OHOS sysroot，将显式符号目录和发现的构建目录加入 `target.exec-search-paths` 与 `target.debug-file-search-paths`。C/C++、Rust 和仓颉需要与设备产物匹配的调试信息。可在运行配置中补充工程外的符号目录。若产物只对应一个 Cargo 工程根目录，LLDB 将相对源码路径映射到该目录，使编辑器的绝对路径断点能匹配 Rust 的调试信息。
3. `attachCommands` 通过 `gdb-remote` 连接转发端口。远端 PID 仅交给设备服务。附加到运行中的 ArkTS 应用时，调试服务请求 `aa attach` 并转发对应的 Ark 运行时端点，停止时释放该请求。
4. Dual 共用一个会话句柄。ArkTS 和 JS 断点交给脚本引擎，原生源码断点交给 LLDB。任一引擎新暂停时切到该引擎，也可在调试面板手动切换。两个引擎保留各自的变量引用、单步状态和 Watch 结果。停止会话或启动中途失败时释放已创建的适配器、端口转发和端侧服务。

## 调试能力与异常断点

每个 `DebugSessionSnapshot` 都带有当前引擎的 `DebugCapabilities` 和实际应用的 `exception_mode`。DAP 从 `initialize` 的响应读取能力，收到 `capabilities` 事件后仅更新变动项。未声明的能力默认关闭。切换 Dual 引擎后，按新引擎的能力重新判断可用操作。离线转储和仅供查看的采样调用帧不能设置数据断点或智能步入。

- `supported_exception_filters` 保存适配器返回的过滤器标识。「未捕获」需要 `uncaught`，「全部」需要 `all` 或同时具备 `caught` 和 `uncaught`。只提供其他过滤器的适配器不启用这两项。若启动时不支持保存的选择，本次会话跳过该设置并保留本地偏好。
- ArkJS CDP 使用 `Debugger.setPauseOnExceptions` 控制异常暂停，支持全部和未捕获两种模式。它没有 DAP 数据断点接口。

## 调用栈与步入目标

- 两个引擎报告同一线程暂停时，调用栈按 Native、ArkTS 顺序显示。若只有 LLDB 报告暂停，优先使用它返回的混合栈，否则按暂停线程号向 ArkTS DAP 查询上层调用帧。该适配器须支持读取外部暂停线程的栈，无法读取时只显示已确认的帧。CDP 的主上下文对应进程主线程。无法确认对应关系的 Worker 保持独立。选择带来源标记的帧时，调试器切换到相应引擎并读取该帧的作用域。
- CDP 为主线程和各 Worker 请求异步调用栈。运行时在暂停事件中提供的异步发起方按因果顺序显示，点击可查看源码。历史异步帧没有可编辑的活动变量。
- 暂停时使用「运行 → 调试操作 → 智能步入」或 `Shift+F7` 选择调用点。DAP 需声明 `supportsStepInTargetsRequest`，先调用 `stepInTargets` 取得当前帧的目标，再用选定的 `targetId` 执行 `stepIn`。切换帧或恢复运行后不能再用旧目标。CDP 要求当前帧有可定位的脚本，使用 `Debugger.getPossibleBreakpoints` 返回的同行调用位置，先到达所选位置，再发起步入。没有调用点时返回空的 `DebugResponse::StepTargets`，保留当前暂停位置。

## Native 检查与离线转储

[帧检查命令](../crates/dap/src/commands.rs) 绑定当前会话和暂停版本。当 LLDB 或其他 DAP 适配器声明 `supportsDataBreakpoints` 时，暂停后可在变量上右键选择监视读取、写入或读写，通过「数据断点」页移除。适配器通过 `dataBreakpointInfo` 提供地址标识和可用访问方式，`setDataBreakpoints` 一次更新整个集合。支持的访问方式和断点数量受硬件与适配器限制。

「内存」页按十六进制和字符显示字节，标注不可读范围。「反汇编」页按地址展示指令。两者默认使用当前帧的指令指针，可输入其他地址并前后翻页。「反汇编」可在当前指令附近混排当前帧源码，并支持按地址创建或移除指令断点。「寄存器」页展开 LLDB 返回的寄存器作用域。部分 SDK 的 `lldb-vscode` 未提供 DAP 内存或反汇编请求，此时使用 LLDB 的对应读取命令，只接受数值地址。AArch64 可双向翻页，变长指令集向前查阅时需输入起始地址。

选择「运行 → 打开核心转储」，指定本地 CoreDump 或 `.dmp` 文件，可补充符号目录。LLDB 使用 `target create --core` 打开其支持的转储格式，无需在线设备。选择线程和帧可查看保存的栈、变量和内存，具体信息由转储内容与匹配的符号决定。离线会话不可写入变量、继续或单步执行。

4. Dual 共用一个会话句柄。ArkTS 和 JS 断点交给脚本引擎，原生源码断点交给 LLDB。任一引擎新暂停时切到该引擎，也可在调试面板手动切换。线程、栈帧、变量引用和单步操作属于当前引擎，两个引擎分别刷新 Watch。停止会话或启动中途失败时释放已创建的适配器、端口转发和端侧服务。

## Node Inspector

云函数运行器使用 `--inspect-brk=127.0.0.1:0` 启动 Node.js。`DapService::attach_node` 仅接受本机临时端口和合法目标 UUID，在该 WebSocket 上复用 CDP 的断点、调用栈、变量和继续执行操作。连接时先提交已有断点，再释放启动等待。首次暂停可能位于启动脚本中，继续执行会进入函数。请求结束或取消时关闭关联会话。

## 执行控制

在程序暂停时，从「运行 → 调试操作」或编辑器右键菜单选择「运行到光标处」。强制运行会暂时移除当前引擎的其他源码断点。调试器在下一次暂停时恢复它们，临时断点无法验证或继续执行失败时也会恢复。异常仍按会话设置暂停。

- 在调用栈右键选择「重新执行栈帧」。DAP 需要 `supportsRestartFrame` 且栈帧允许重启。ArkTS 使用 CDP 的 `Debugger.restartFrame`，上报 `dropFrame` 的 Ark 运行时仅允许丢弃有调用者的顶层帧。此操作不会回滚之前的副作用。
- 适配器上报 `supportsGotoTargetsRequest` 时，可将执行点设置到指定行。调试器先请求 `gotoTargets`，只对行号相符的目标发出 `goto`。跳过初始化语句会影响后续代码读取的值。反汇编行使用 `DebugExecutionControl::SetExecutionPointToAddress` 发送扩展 `setExecutionPoint` 请求，并以 `instructionReference` 指定指令地址。
- `DapService::evaluate_code_fragment` 为多语句代码段提供求值入口；未实现专用求值器的适配器默认复用当前帧的 REPL 表达式求值，并去掉首尾空白。
- 变量面板的更多菜单可切换整数十六进制、变量类型、栈帧参数类型、模块和源文件。暂停求值会保留调用栈并停止自动获取变量和监视表达式。右键「复制为 JSON」按适配器提供的属性树展开，遇到循环、深度达到 12 层或总数超过 512 个节点时报告错误。

在 Native 会话中，若适配器提供内存引用或十六进制地址，可在变量上右键选择「检查内存」，直接打开对应地址的内存页。

## 使用 VS Code 本机 C++ 配置

从「运行 → 运行 launch.json 中的配置」读取工作区 `.vscode/launch.json`，选择 `request: "launch"` 的 `lldb` 或 `cppdbg` 项。程序和工作目录必须位于工作区内，支持 `${workspaceFolder}`。参数 `args`、`environment` 数组或 `env` 对象以及 `stopAtEntry` 或 `stopOnEntry` 会映射到本机调试配置。其他字段列在确认窗口，构建任务和初始化命令不会执行。

先自行构建可信程序。确认后，调试器重新读取配置并检查程序、工作目录，再调用已配置的 `lldb-dap` 启动进程。环境变量和参数会影响被调试程序的行为，请在启动前核对配置。

## Inspector 请求订阅

调试服务为选定应用开通 ArkJS Inspector Network 域。建立转发前后都核对目标进程。无法确认唯一进程、目标已退出或 Network 域不可用时返回明确错误。释放订阅会关闭独占连接和本次创建的转发。
