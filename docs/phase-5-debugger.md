# Phase 5：ArkTS & Native 断点调试系统

- **状态**：已完成
- **主要 Crate**：`crates/dap`、`crates/device`、`crates/core`、`crates/ui`、`locales/*.yaml`

---

## 1. 链路概览

Phase 5 打通了「断点切换 → 构建签名部署 → `aa start -D` 调试拉起 → PID 探测与 `fport` 转发 → DAP/CDP 附加与单步变量查看」的完整链路：

```text
编辑器行号槽点击 ──► toggle_breakpoint_at_line ──► 红点 Gutter Decoration + DapService::set_breakpoints
工具栏 / 菜单 Debug ──► 后台异步流水线：
   ├─► BuildRunner::run_build (sign=true)
   ├─► DeviceService::install_package
   ├─► DeviceService::launch_ability(debug_mode=true) ──► hdc shell aa start -D
   ├─► DeviceService::resolve_pid + port_forward       ──► tcp:<port> -> ark:<pid>@Debugger
   └─► DapService::start_session (arkts-dap / lldb-dap / 内置 ArkJS CDP WebSocket)
          └──► 120ms 轮询 snapshot() ──► Debug 面板（调用栈 / 变量 / 断点 / 表达式求值 / 控制台）+ 暂停行高亮跳转
```

---

## 2. 关键实现细节

1. **核心抽象与设备支撑（[../crates/core/](../crates/core/) & [../crates/device/](../crates/device/)）**：
   - `model.rs` 新增 `DebugBackendKind`、`SourceBreakpoint`、`DebugStackFrame`、`DebugScope`、`DebugVariable`、`DebugSessionStatus`、`DebugSessionSnapshot`；`LaunchConfig` 新增 `debug_mode` 字段。
   - `services.rs` 扩展 `DapService`（断点、继续/暂停/单步、栈帧选择、求值与快照）与 `DeviceService::resolve_pid`。
   - `crates/device/src/hdc.rs` 支持 `aa start -D` 与 `hdc shell pidof <bundle>`。
2. **双模式调试引擎（[../crates/dap/](../crates/dap/)）**：
   - `dap_client.rs` 实现标准 DAP Stdio/TCP 客户端（可托管 `arkts-dap` 或 NDK `lldb-dap`）。
   - `cdp_bridge.rs` 实现零外网依赖的 WebSocket + ArkJS CDP 协议直连客户端，保证本地无独立 `arkts-dap` 二进制时也能通过 `hdc fport` 进行断点和变量调试。
3. **IDE 调试 UI（[../crates/ui/](../crates/ui/)）**：
   - `Editor` 绑定 `on_line_number_press` 与 `decorations` 绘制断点红点与当前暂停黄线高亮。
   - 底部新增 `Debug`（调试）工具栏与窗格，提供控制按钮、调用栈切换、作用域变量/断点列表、表达式求值输入框及控制台输出，并同步四语 YAML 词条。
