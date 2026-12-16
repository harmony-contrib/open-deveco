# Open-DevEco

一个致力于对标 **DevEco Studio** 的开源鸿蒙应用开发集成开发环境（IDE），当前聚焦 **Windows / Linux / macOS** 桌面平台（`crates/desktop`），基于 **Rust + [NSH (Native Shell)](https://nsh.dev/docs/)** 模块化架构打造，先落地桌面版同时为未来无缝适配鸿蒙版打好 UI 跨端基础。

> **当前状态**：已完成 **Phase 0 ~ Phase 5**（NSH + `nsh-platform-gpui` 桌面端可运行；包含欢迎页、YAML 四语言切换、三级文件日志、SQLite 项目与工具链配置持久化、DevEco 4.1 三栏工作区、工程深度解析、`$r()` 资源索引、`notify` 文件监听、`portable-pty` 终端、`ohpm` / `hvigorw` / `hap-sign-tool` 异步构建签名、`hdc` / `hilog` 闭环、多语言 LSP/Lint/格式化，以及基于标准 DAP + 内置 ArkJS CDP WebSocket 的断点调试、调用栈、作用域变量与表达式求值系统）。各阶段与独立模块协同说明见 [docs/README.md](./docs/README.md)，远期规划见 [PLAN.md](./PLAN.md)。

---

## 核心特性规划

- **多语言智能编辑（LSP）**
  - ArkTS / `.ets` 语法解析、极速格式化与 Lint（基于 [`ohos-rs/oxc-ark`](https://github.com/ohos-rs/oxc-ark)）
  - 完整语义补全、跳转定义与诊断（集成 `@arkts/language-server` / `ohos-typescript`）
  - JSON5 配置校验（`app.json5`、`module.json5`、`build-profile.json5`、`oh-package.json5`）与 NDK C/C++（`clangd`）支持
- **工程与构建流水线**
  - Hvigor 工程识别与 `$r()` 资源索引（参考 `ohosvscode/project-detector`）
  - 封装 `ohpm`、`hvigorw`、`restool`、`hap-sign-tool` 实现依赖管理、编译打包与签名
- **设备管理与调试**
  - 基于 `hdc_rs` 与 `hdc` CLI 的真机/模拟器连接、`hilog` 实时日志与镜像管理
  - 基于 `ohosvscode/arkts-dap`（DAP ↔ Ark CDP 桥接）与 `lldb-dap` 的 ArkTS / Native 断点调试
- **可扩展占位能力**
  - 为 ArkUI 实时预览器（Previewer）、UI 布局检查器（Inspector）、性能与内存分析（Profiler）及闭源 SDK 适配预留独立模块与 Trait 接口

---

## 模块化架构

本项目遵循严格的功能隔离原则（详见 [AGENTS.md](./AGENTS.md)），各功能域按独立 Crate 拆分，通过 `core` 抽象层解耦：

```text
open-deveco/
├── LICENSE            # GNU GPL-3.0 许可证
├── PLAN.md            # 分阶段开发计划与路线图（Phase 0~6）
├── AGENTS.md          # 工程架构约束与协作规范
├── DEPENDENCIES.md    # 技术栈选型、开源库清单与缺口占位分析
└── crates/            # 按功能域隔离的独立模块
    ├── core/          # 公共领域模型、Trait 抽象、事件/消息总线
    ├── ui/            # 基于 NSH (nsh-core + nsh-base) 的跨平台 IDE 视图与控件库
    ├── lsp/           # 多语言 LSP、oxc_parser/oxc_codegen 集成、格式化与 Lint
    ├── cj/            # 仓颉（cjc / cjpm / LSPServer）工具链与 @Interop 适配
    ├── rs/            # 鸿蒙 Rust 原生工具链（ohrs / cargo-ohos / rust-analyzer）适配
    ├── cpp/           # C/C++ Native NDK（clang++ / cmake / clangd）工具链适配
    ├── project/       # Hvigor 工程模型、配置解析与资源索引
    ├── build/         # hvigorw / ohpm / 签名构建流水线
    ├── device/        # hdc 通信、设备与模拟器管理、hilog 采集、PTY 终端
    ├── dap/           # ArkTS / Native 调试会话管理
    ├── log/           # 三级文件日志（Info/Warning/Error）与轮转管理
    ├── preview/       # [占位] ArkUI Previewer 适配层
    ├── profiler/      # [占位] 性能与内存分析适配层
    └── desktop/       # 桌面版宿主入口（Windows / Linux / macOS，统一基于 nsh-platform-gpui）
```

---

## 相关文档

- [docs/README.md](./docs/README.md) — **协同开发文档中心（按 Phase 与按 Crate 拆分）**
- [PLAN.md](./PLAN.md) — 分阶段开发计划与路线图（Phase 0~6）
- [DEPENDENCIES.md](./DEPENDENCIES.md) — 所需开源库、工具链依赖及闭源缺口占位清单
- [AGENTS.md](./AGENTS.md) — 模块边界规则、GPL-3.0 协议规范与开发约定

---

## 开发者

- [Ding](https://github.com/michael-eddy)

---

## 开源协议

本项目基于 **GNU General Public License v3.0 (GPL-3.0)** 协议开源，完整条款请参见 [LICENSE](./LICENSE)。
