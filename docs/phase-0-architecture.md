# Phase 0：工程规范、许可证与模块化架构基线

- **状态**：已完成
- **涉及文件**：[../LICENSE](../LICENSE)、[../AGENTS.md](../AGENTS.md)、[../DEPENDENCIES.md](../DEPENDENCIES.md)、[../Cargo.toml](../Cargo.toml)、[../crates/core/](../crates/core/)

---

## 1. 核心目标与达成情况

1. **开源协议（GPL-3.0）**：
   - 根目录配置 GNU GPL v3.0 许可证（[../LICENSE](../LICENSE)）。
   - 所有依赖引入前须核对许可证兼容性；涉及华为专有闭源 SDK / 工具链（如 `hap-sign-tool.jar`、`hdc`、Node Sidecar 等）均通过外部进程或独立适配层隔离，不混入核心源码。
2. **多 Crate 严格隔离**：
   - 在根目录 [../Cargo.toml](../Cargo.toml) 建立 `resolver = "3"`、Rust Edition `2024` Workspace，目前包含 11 个独立成员 Crate：
     `core`、`ui`、`lsp`、`project`、`build`、`device`、`dap`、`log`、`preview`、`profiler`、`desktop`。
   - 架构约束见 [../AGENTS.md](../AGENTS.md)：
     - `crates/core` 仅包含薄抽象（`error.rs`、`model.rs`、`services.rs`），严禁依赖业务 Crate；
     - 业务 Crate 之间禁止直接互相依赖，跨模块协作通过 `core` Trait 或 `desktop` 装配层完成；
     - 每个业务 Crate 须支持 `cargo test -p <crate> -j 1` 无头独立编译测试。
3. **技术栈与占位盘点**：
   - 已在 [../DEPENDENCIES.md](../DEPENDENCIES.md) 整理来自 `ohos-rs`（如 `oxc-ark`）、`ohosvscode`（如 `@arkts/language-server`、`project-detector`、`arkts-dap`）及 Rust 生态的选型清单与 `PLACEHOLDER-01 ~ 08` 占位标注。

---

## 2. 协作者注意事项

- 新增第三方 Crate 时，请先在 [../Cargo.toml](../Cargo.toml) `[workspace.dependencies]` 统一声明版本并同步更新 [../DEPENDENCIES.md](../DEPENDENCIES.md)。
- 本地所有编译、检查与测试命令必须遵守 `-j 1` 并发限制（详见 [../AGENTS.md](../AGENTS.md)）。
