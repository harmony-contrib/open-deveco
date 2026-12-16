# 模块文档：Phase 5~6 独立扩展/占位模块（`dap` / `preview` / `profiler`）

以下 3 个 Crate 已按 [../AGENTS.md](../AGENTS.md) 拆分为独立 Workspace 成员并完成 `core` Trait 骨架与基础 `log` 埋点，协作者可在不修改其他模块内部实现的前提下并行认领开发（原在此文档中的 `open-deveco-lsp` 已于 Phase 4 完成落地，独立文档见 [./module-lsp.md](./module-lsp.md)）：

- **当前实现**：`DapManager` 实现 `DapService`（`start_session` / `stop_session`）。
- **协同规划（见 [../PLAN.md](../PLAN.md) Phase 5）**：
  1. 实现标准 DAP 客户端并对接 `ohosvscode/arkts-dap`（DAP ↔ ArkJS CDP `ark:<pid>@Debugger` + SourceMap）；
  2. 可选串联 `lldb-dap` 支持 NDK C++/Rust Native 混合调试；
  3. 通过 `desktop` 协调 `DeviceService::launch_ability`（带调试参数）与 `DeviceService::port_forward`。
- **测试命令**：`cargo test -p open-deveco-dap -j 1`

---

## 3. `open-deveco-preview`（[../crates/preview/](../crates/preview/) — Phase 6，`PLACEHOLDER-02`）

- **当前实现**：`PlaceholderPreviewService` 实现 `PreviewService`（`state` / `start_preview` / `stop_preview`）。
- **协同规划（见 [../PLAN.md](../PLAN.md) Phase 6）**：
  - 对接 OpenHarmony SDK `rich_previewer` / `lite_previewer` 渲染帧与热重载刷新，向 `crates/ui` 右侧 `Previewer` 面板输送图像帧数据。
- **测试命令**：`cargo test -p open-deveco-preview -j 1`

---

## 4. `open-deveco-profiler`（[../crates/profiler/](../crates/profiler/) — Phase 6，`PLACEHOLDER-07`）

- **当前实现**：`PlaceholderProfilerService` 实现 `ProfilerService`（`start_capture` / `stop_capture`）。
- **协同规划（见 [../PLAN.md](../PLAN.md) Phase 6）**：
  - 解析 `.cpuprofile` / `.heapsnapshot` / `hitrace` / `rawheap` 与设备 `/data/log/faultlog/`，为 `crates/ui` 的 Profiler 火焰图与 FaultLog 反解面板提供数据模型。
- **测试命令**：`cargo test -p open-deveco-profiler -j 1`
