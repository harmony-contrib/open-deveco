# AGENTS.md — Open-DevEco 工程规范与架构约束

本文档为面向 `open-deveco` 仓库的开发者与 AI Agent 协作指南。所有新增代码、重构与依赖引入均须遵守以下原则。

---

## 1. 许可证规范（GPL-3.0）

- 本项目采用 **GNU General Public License v3.0 (GPL-3.0)** 开源协议，完整文本见根目录 [LICENSE](./LICENSE)。
- 引入第三方依赖（Crate、NPM 包、二进制工具或衍生修改代码）时，必须核对许可证兼容性（避免引入与 GPL-3.0 冲突的闭源或互斥协议代码）。
- 如需对接闭源官方组件（如华为专有 SDK、HarmonyOS NEXT 闭源工具链、AGC 服务等），**严禁将闭源二进制或专有代码直接混入核心源码**，必须通过独立的外部进程调度 / 协议接口 / Trait 适配层解耦。

---

## 2. 核心架构原则：功能按独立模块隔离

> **核心要求：每个功能域必须做成完全独立的模块（Cargo Workspace 独立 Crate 或明确边界的独立子包），禁止把多领域逻辑混写在一个单体 crate 中。**

### 2.1 推荐的模块化目录结构

```text
open-deveco/
├── Cargo.toml                 # Workspace 根配置
├── LICENSE                    # GPL-3.0 版权文件
├── AGENTS.md                  # 本规范文件
├── DEPENDENCIES.md            # 依赖调研与占位清单
├── PLAN.md                    # 分阶段开发计划与路线图
├── docs/                      # 协同开发文档中心（按 Phase 与按独立 Crate 一一对应拆分）
└── crates/
    ├── core/                  # 公共抽象层：领域模型、通用 Trait、事件/消息总线、错误类型（极薄，不含具体实现）
    ├── ui/                    # 【独立模块】基于 NSH (nsh-core + nsh-base) 的跨平台 IDE 界面、编辑器视图、面板与控件库（只依赖 core 抽象，不直接绑定平台后端）
    ├── lsp/                   # 【独立模块】多语言 LSP 管理、oxc_parser/oxc_codegen 集成、@arkts/language-server、clangd 调度
    ├── cj/                    # 【独立模块】仓颉（Cangjie）工具链探测、cjpm.toml 识别与 @Interop 互操作适配
    ├── rs/                    # 【独立模块】Rust 鸿蒙原生开发工具链（ohrs / cargo-ohos / rust-analyzer / openharmony-ability）适配
    ├── cpp/                   # 【独立模块】C/C++ Native NDK（clang++ / cmake / clangd / compile_commands.json）适配
    ├── project/               # 【独立模块】Hvigor 工程识别、oh-package.json5 / module.json5 解析、$r() 资源索引、SQLite 与磁盘监听
    ├── build/                 # 【独立模块】hvigorw / ohpm / restool / hap-sign-tool 构建与签名流水线
    ├── device/                # 【独立模块】hdc_rs / hdc CLI 通信、设备管理、hilog 采集、QEMU 模拟器管理、PTY 终端
    ├── dap/                   # 【独立模块】arkts-dap / CDP 桥接、lldb-dap Native 调试会话管理
    ├── log/                   # 【独立模块】三级文件日志（Info/Warning/Error）与轮转记录模块
    ├── preview/               # 【独立模块 / 占位】ArkUI Previewer 抽象接口与后端适配（预留热重载 / PC 预览实现）
    ├── profiler/              # 【独立模块 / 占位】CPU/Heap 采样解析、Trace 采集与分析数据适配
    └── desktop/               # 桌面版宿主入口（Windows / Linux / macOS，统一基于 nsh-platform-gpui 装配并启动各独立模块；未来鸿蒙版可独立新增 harmonyos 宿主入口）
```

### 2.2 模块边界与依赖规则（强制）

1. **单向依赖、禁止循环依赖**：
   - `core` 不得依赖任何业务模块（`ui`、`lsp`、`build`、`device` 等）。
   - 各功能模块（`lsp`、`cj`、`rs`、`cpp`、`project`、`build`、`device`、`dap`、`log`、`preview`、`profiler`）之间**默认互相不可直接依赖**；若确需协作（例如 `dap` 需要调用 `device` 进行端口转发，`build` 需要读取 `project` 解析结果），应通过 `core` 中定义的 Trait / DTO / 事件总线解耦，或由最上层 `desktop`（或未来其它宿主 crate）进行编排。
2. **UI 与底层能力彻底分离**：
   - `crates/ui` **只负责界面渲染、交互状态与视图组件**，严禁在 `ui` 中直接执行 `hdc`、`hvigorw` 子进程、解析 AST 或直接处理底层 socket/LSP 协议细节。
   - `ui` 统一基于 **NSH（`nsh-core` + `nsh-base`）** 构建，不直接依赖具体平台的 `nsh-platform-*` crate；只能通过 `core` 定义的 Service Trait / Command & Event 通道与后端模块通信，从而做到：
     - 核心业务模块支持无头运行（CLI / 测试模式）；
     - `crates/desktop` 统一通过 **`nsh-platform-gpui`**（覆盖 Windows / Linux / macOS）负责桌面版运行；
     - 未来接入 `nsh-platform-harmonyos` 即可直接复用同一套 `crates/ui` 适配鸿蒙版。
3. **LSP 独立成块**：
   - 语法分析、Formatting/Lint（如 `oxc-ark`）、Node Sidecar 托管（`@arkts/language-server`）、C++ `clangd`、JSON5 Schema 校验全部封装在 `crates/lsp` 内，对外仅暴露标准的文档同步、补全、诊断、跳转等服务接口。
4. **可插拔与占位模块规范**：
   - 对 [DEPENDENCIES.md](./DEPENDENCIES.md) 中标注为占位的能力（如 `preview`、`profiler`、HarmonyOS NEXT 闭源 SDK 适配、AGC 签名等），必须先在对应独立 crate（或 `core` trait）中定义清晰接口与 Mock/Stub 实现，不得将临时硬编码逻辑散落到其他模块中。
5. **独立测试与可验证性**：
   - 每个功能 crate 必须能够独立编译与执行单元测试（`cargo test -p <crate-name> -j 1`），不依赖 GUI 环境即可验证业务逻辑（如 `lsp`、`project`、`build`、`device`、`dap` 均应支持无头测试）。

---

## 3. 代码与工程协作约定

- **先查清单再引库**：新增依赖前请先对照 [DEPENDENCIES.md](./DEPENDENCIES.md)，优先复用已规划的组件（如 `ohos-rs/oxc-ark`、`hdc_rs`、`ohosvscode/arkts-dap` 等），并在引入后同步更新 `DEPENDENCIES.md`。
- **外部进程隔离**：调用 `hvigorw`、`ohpm`、`hdc`、`hap-sign-tool.jar`、`@arkts/language-server` 等外部 CLI / Sidecar 时，统一收口在各自模块的 runner 封装中，做好超时、取消（Cancellation）、标准输出/错误流解析与跨平台路径处理。
- **分阶段与分模块同步沉淀文档（`docs/`）**：每完成一个阶段（Phase）或新增/重构一个独立模块（Crate），必须在 [docs/](./docs/README.md) 目录下按「一阶段一个 `.md` 文件（`phase-<N>-*.md`）、一模块一个 `.md` 文件（`module-<name>.md`）」的原则新增或更新对应文档，并同步维护 [docs/README.md](./docs/README.md) 与 [PLAN.md](./PLAN.md)，明确模块职责边界、核心接口、目录文件说明、占位/扩展点及独立验证命令，方便多人协同开发。
- **构建与测试并发限制**：在本地执行 `cargo build`、`cargo check`、`cargo test`、`cargo clippy` 等命令时，默认附加 `-j 1` 以避免并发编译导致内存溢出。
