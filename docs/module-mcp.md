# MCP Server

[open-deveco-mcp](../crates/mcp) 让外部 MCP 客户端使用当前工程的模块、诊断、构建与测试能力。桌面端按工程启用服务，默认关闭。[AI 助手](module-ai.md)和[插件](module-plugin.md)也可以作为客户端访问其他 MCP 服务，两种角色独立配置。

## 从桌面连接

1. 打开要共享的工程，选择「设置 → 工具 → MCP 服务器」。勾选「启用 MCP 服务器」，填写未占用的本机端口。
2. 在「开放工具」按组或逐项取消不需要的工具。可见性和执行授权分别控制。即使某项工具可见，涉及写入、执行或读取设备日志时仍会逐次询问。
3. 点击「应用」。窗口显示的地址仅监听 IPv4 回环。切换项目、关闭工程或关闭服务器会使连接失效。再次启动会生成新令牌。更改开放工具或授权后重新复制配置。
4. 为检测到的客户端复制配置，或复制通用 HTTP 流、stdio 配置并自行导入。IDE 只检测常用配置目录是否存在。不会读取令牌或改写客户端配置文件。HTTP 配置内含凭据，应像密码一样保管，避免粘贴到工程文件、问题单、同步剪贴板或共享日志。
5. 在「最近调用」查看工具名、参数字段及字节数、耗时和结果。审计在窗口中最多保留 100 条。日志模块按当前日志级别记录相同摘要。审计摘要不包含参数值、源码或返回内容。

### 执行授权

确认窗口列出当前工程、工具名及参数。只有明确点击「仅允许一次」才会执行该次请求。拒绝、关闭、超时或关闭服务均不授予权限。一次有副作用的调用正在等待或执行时，其他此类调用会被拒绝。可在「允许免确认执行」中逐项授权当前服务的所有已认证客户端。取消开放也会清除对应的免确认授权。

只为可信工程和客户端授予执行权限。构建、测试、部署会运行本地工程脚本或安装应用。终端命令由独立的 IDE 本地终端以当前用户权限执行，可以访问工程以外的数据。文件读写工具的目录约束不适用于脚本和终端。即使只开放读取工具，工程源码、诊断、设备列表及日志也可能含有敏感信息。

[AI 助手](module-ai.md)的本地工具通过独立的 `AgentSession` 复用工具目录和参数校验。每次请求单独创建会话，不监听端口，遵守工具隐藏设置，并为每次写入重新请求确认。

## 从 stdio 连接

客户端可以启动独立子进程，按行收发 JSON-RPC 消息。通信通过父子进程的标准输入和标准输出完成，不监听网络，也不连接已打开的编辑器。进程结束即断开。默认拒绝需要确认的工具。

```sh
open-deveco --mcp-stdio <workspace>
open-deveco --mcp-stdio <workspace> --tools '-*,+AnalysisToolset.*,-build_project'
open-deveco --mcp-stdio <workspace> --tools '-*,+get_project_modules,+build_project' --allow-tool build_project
```

`--tools` 按顺序应用逗号分隔的规则。初始开放工具列表，`-*` 隐藏全部，`+组名.*` 开放整组，`+名称` 或 `-名称` 控制单项。隐藏工具的资源也随之隐藏。使用可重复的 `--allow-tool` 指定准确的工具名，仅对本次 stdio 进程生效。非法或不可见的授权目标会使启动失败。界面复制的 stdio 片段只包含可见性规则，不继承免确认授权。

## 协议

支持 MCP `2025-06-18` 的 `initialize`、`notifications/initialized`、`ping`、`tools/list`、`tools/call`、`resources/list`、`resources/read`、`resources/templates/list`、`prompts/list` 与 `prompts/get`。读取 `deveco://project/file/{+path}` 使用与 `read_file` 相同的路径限制及可见性。提示模板可用于分析工程诊断及构建错误，获取模板不会自动执行工具。每个工具同时声明输入和输出 JSON Schema，返回结构化数据和文本，调用错误以 `isError` 表示。请求上限 512 KiB。

HTTP 客户端向 `http://127.0.0.1:<port>/mcp` 发送带 `Authorization: Bearer <token>` 的 POST。Host 必须与监听地址匹配，来自其他来源的浏览器请求会被拒绝。初始化后带回 `Mcp-Session-Id` 与协商的 `MCP-Protocol-Version`。没有返回值的通知响应 202。默认返回 JSON，仅请求 `text/event-stream` 时返回单条 SSE 消息。使用 DELETE 关闭会话。服务没有主动推送流，GET 返回 405。HTTP 支持 `notifications/cancelled` 撤回待确认请求。取消或断开无法回滚已经完成的操作。

## 工具边界

| 工具组 | 用途 |
| --- | --- |
| `FileToolset`、`ReadToolset`、`TextToolset` | 目录树、文件名和 glob 查找、已打开编辑器、读取已保存文本、新建、重命名或删除文件、读取编辑缓冲区和替换唯一匹配项 |
| `SearchToolset` | 按文本或 Rust 正则搜索，最多返回 250 条结果，有截断时返回 `truncated` |
| `AnalysisToolset` | 模块、Product 与 Target、OHPM 依赖和锁文件、工程诊断、单文件诊断与 Code Linter、构建和近期输出 |
| `CodeInsightToolset` | `get_symbol_info` 查询悬浮信息、定义及引用，位置使用从零开始的行和 UTF-16 列 |
| `ExecutionToolset` | 查询运行配置，构建并在显式选择的在线设备上运行单模块或多模块配置，多模块全部构建成功后统一安装，执行指定模块的 Hypium 测试。省略设备时执行本地测试 |
| `TerminalToolset` | 在单独的 PTY 中执行一条经确认的命令，最长 30 秒、输出上限 64 KiB |
| `DeviceToolset` | 列出设备，从指定在线设备读取布局树或 HiLog 快照。日志支持 `pid`、最低级别 `level`、`tag`、`query` 和 1 至 1000 行的 `limit` |
| `FormattingToolset`、`RefactoringToolset` | `format_file` 格式化文档，`rename_symbol` 对单一文档内的符号执行 LSP 重命名。跨文档改动请使用 IDE 重构预览 |
| `VcsToolset` | 查询 Git 工作区状态和单文件暂存或未暂存差异 |
| `PreviewToolset`、`DebugToolset` | 获取已保存文件的 ArkUI 组件树或当前调试状态与工程内调用栈 |

文件路径使用工程相对路径和正斜杠。目录逐层打开，不跟随符号链接。读取只接受无其他硬链接、最大 256 KiB 的 UTF-8 常规文件，排除隐藏路径、常见凭据、签名配置及构建和依赖目录。新建文件必须指定已有目录且禁止覆盖。工程根目录的签名配置受保护，已识别模块的 `build-profile.json5` 经解析并检查敏感字段后可读取。

`replace_text_in_file` 的新旧文本各最多 64 KiB。编辑器已打开文件时，替换、格式化和符号重命名以当前未保存内容为准。写入前再次比对原文，内容改变时拒绝提交。修改保留在编辑器内，可通过撤销恢复。独立 stdio 进程没有编辑器桥接。关闭的文件在保存本地历史并核实原文后才发布变更，文件移动和删除要求先保存并关闭编辑器。

`deveco://project/modules`、`deveco://project/dependencies`、`deveco://project/editors` 和 `deveco://project/build` 提供与对应只读工具相同的 JSON 数据。stdio 模式没有活动编辑器，符号和诊断覆盖范围取决于配置的语言服务。

## 模块边界

`open_deveco_core::mcp` 定义配置、工具清单、确认和审计数据，以及 `Service` 与 `Session`。桌面宿主将工作区服务注入 `Host`。协议、监听器和目录能力均在本模块内。工作台仅在有请求时提供当前编辑器、运行配置和诊断快照。运行 `cargo test -p open-deveco-mcp --locked` 可检查协议、权限、文件访问和回环传输。
