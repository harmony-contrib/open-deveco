# Phase 5：ArkTS & Native 断点调试系统

- **状态**：已完成
- **主要 Crate**：`crates/dap`、`crates/device`、`crates/build`、`crates/project`、`crates/core`、`crates/ui`、`locales/*.yaml`

---

## 1. 链路概览

Phase 5 打通了「断点切换 → 构建签名部署 → `aa start -D` 调试拉起 → PID 探测与 `fport` 转发 → DAP/CDP 附加与单步变量查看」的完整链路：

```text
编辑器行号槽点击 ──► toggle_breakpoint_at_line ──► 红点 Gutter Decoration + DapService::set_source_breakpoints
工具栏 / 菜单 Debug ──► 后台异步流水线：
   ├─► BuildService::run_reloadable (sign=true)
   ├─► DeviceService::install_package
   ├─► DeviceService::launch_ability(debug_mode=true) ──► hdc shell aa start -D
   ├─► DeviceService::resolve_pid + port_forward       ──► tcp:<port> -> ark:<pid>@Debugger
   └─► DapService::start_session (arkts-dap / lldb-dap / 内置 ArkJS CDP WebSocket)
          └──► 轮询 snapshot() ──► Debug 面板（线程 / 调用栈 / 变量树 / Watch / 控制台）+ 暂停行高亮跳转
```

---

## 2. 关键实现细节

1. **核心抽象与设备支撑（[../crates/core/](../crates/core/) & [../crates/device/](../crates/device/)）**：
   - `model/` 新增 `DebugBackendKind`、`SourceBreakpoint`、`DebugStackFrame`、`DebugScope`、`DebugVariable`、`DebugSessionStatus`、`DebugSessionSnapshot`；`LaunchConfig` 新增 `debug_mode` 字段。
   - `services.rs` 扩展 `DapService`（断点、继续/暂停/单步、栈帧选择、求值与快照）与 `DeviceService::resolve_pid`。
   - `crates/device/src/hdc.rs` 支持 `aa start -D` 与 `hdc shell pidof <bundle>`。
2. **双模式调试引擎（[../crates/dap/](../crates/dap/)）**：
   - `dap_client.rs` 实现标准 DAP Stdio/TCP 客户端（可托管 `arkts-dap` 或 NDK `lldb-dap`）。
   - `cdp_bridge.rs` 实现零外网依赖的 WebSocket + ArkJS CDP 协议直连客户端，保证本地无独立 `arkts-dap` 二进制时也能通过 `hdc fport` 进行断点和变量调试。
3. **IDE 调试 UI（[../crates/ui/](../crates/ui/)）**：
   - `Editor` 绑定 `on_line_number_press` 与 `decorations` 绘制断点红点与当前暂停黄线高亮。
   - 运行菜单和行号槽可打开断点窗口，编辑条件、命中次数、日志与异常选项。暂停后可切换线程和帧、展开对象、修改变量及悬浮求值。Watch 表达式由 `ProjectService` 按工程保存。
   - [调试服务](module-dap.md) 负责 Source Map 双向定位及会话快照。编辑器跟随选中帧跳转，切换帧和变量写入后刷新 Watch。

## 3. 运行和调试期间应用修改

使用 Debug 模式安装并启动 HAP 时，构建服务通过 Arkdown 为所选模块准备符号表。工具栏和运行菜单共用「应用更改」动作。工作区、产品、模块和设备需与本次部署相符。

1. 确认目标进程存在，调用 `BuildService::build_patch` 编译并签名 HQF。
2. 确认构建期间 PID 未改变，调用 `DeviceService::apply_patch` 发送补丁并执行 quick fix。
3. 调试会话存在且补丁带有映射时，调用 `DapService::update_source_map`。应用补丁不会触发重新安装或启动 Ability。
