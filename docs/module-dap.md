# 模块文档：`open-deveco-dap`（`crates/dap`）

- **路径**：[../crates/dap/](../crates/dap/)
- **定位**：实现 `DapService` Trait，采用双模式后端管理 ArkTS 与 Native 调试会话：
  1. 标准 DAP JSON-RPC 客户端（Stdio/TCP），兼容 `ohosvscode/arkts-dap` 与 LLVM `lldb-dap`；
  2. 内置纯 Rust RFC 6455 WebSocket + ArkJS CDP 桥接器（直接连接 `hdc fport tcp:<port> ark:<pid>@Debugger`）。
- **关键依赖**：`open-deveco-core`、`serde_json`、`log`。

---

## 1. 文件结构

| 文件 | 职责 |
| :--- | :--- |
| [../crates/dap/src/lib.rs](../crates/dap/src/lib.rs) | `DapManager` 实现 `DapService`（会话生命周期、断点管理、继续/暂停/步过/步入/跳出、帧切换、表达式求值与实时快照） |
| [../crates/dap/src/dap_client.rs](../crates/dap/src/dap_client.rs) | 标准 DAP `Content-Length` 帧读写与 Stdio/TCP 客户端 `DapClient`，自动探测 `arkts-dap` / `lldb-dap` 并拉取 `stopped` 栈帧/作用域/变量 |
| [../crates/dap/src/cdp_bridge.rs](../crates/dap/src/cdp_bridge.rs) | 纯 Rust WebSocket 握手/帧编解码与 ArkJS CDP `CdpClient`（`Debugger.enable` / `setBreakpointByUrl` / `paused` / `resume` / `evaluateOnCallFrame`） |

---

## 2. 独立测试验证

```bash
cargo test --offline -p open-deveco-dap -j 1 -- --test-threads=1
```
