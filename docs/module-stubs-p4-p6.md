# 模块文档：Phase 4~6 独立扩展/占位模块（`lsp` / `dap` / `preview` / `profiler`）

以下 4 个 Crate 已按 [../AGENTS.md](../AGENTS.md) 拆分为独立 Workspace 成员并完成 `core` Trait 骨架与基础 `log` 埋点，协作者可在不修改其他模块内部实现的前提下并行认领开发：

---

## 1. `open-deveco-lsp`（[../crates/lsp/](../crates/lsp/) — Phase 4）

- **当前实现**：`LspManager` 实现 `LspService`（`open_document` / `format_document` / `lint_document`）。
- **协同规划（见 [../PLAN.md](../PLAN.md) Phase 4 & [../DEPENDENCIES.md](../DEPENDENCIES.md)）**：
  1. 嵌入 `ohos-rs/oxc-ark` 提供 `.ets` / `.ts` 快速语法解析、Code Linter 与格式化；
  2. 基于 JSON-RPC 2.0 Stdio 客户端托管 `@arkts/language-server`（Node Sidecar + `ohos-typescript`）实现补全、Hover、跳转定义、重命名；
  3. 集成 `json5` + JSON Schema 校验与 NDK `clangd`（`compile_commands.json`）。
- **测试命令**：`cargo test -p open-deveco-lsp -j 1`

---

## 2. `open-deveco-dap`（[../crates/dap/](../crates/dap/) — Phase 5）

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
