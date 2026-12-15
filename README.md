# Open-DevEco

一个致力于对标 **DevEco Studio** 的开源鸿蒙应用开发集成开发环境（IDE），面向 **Windows / Linux / macOS** 桌面平台（暂不考虑鸿蒙系统运行版本），基于 **Rust + GPUI** 模块化架构打造，整合社区高性能语言工具链与官方命令行工具，提供轻量、高帧率、可扩展且核心能力可无头验证的开发体验。

> **当前状态**：项目处于早期规划与架构设计阶段（已完成依赖调研、架构约束与模块边界定义）。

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
├── AGENTS.md          # 工程架构约束与协作规范
├── DEPENDENCIES.md    # 技术栈选型、开源库清单与缺口占位分析
└── crates/            # （规划中）按功能域隔离的独立模块
    ├── core/          # 公共领域模型、Trait 抽象、事件/消息总线
    ├── ui/            # 基于 GPUI 的桌面宿主、编辑器视图、面板与交互界面
    ├── lsp/           # 多语言 LSP、oxc-ark 集成、格式化与 Lint
    ├── project/       # Hvigor 工程模型、配置解析与资源索引
    ├── build/         # hvigorw / ohpm / 签名构建流水线
    ├── device/        # hdc 通信、设备与模拟器管理、hilog 采集
    ├── dap/           # ArkTS / Native 调试会话管理
    ├── preview/       # [占位] ArkUI Previewer 适配层
    ├── profiler/      # [占位] 性能与内存分析适配层
    └── app/           # 应用装配与启动入口
```

---

## 相关文档

- [DEPENDENCIES.md](./DEPENDENCIES.md) — 所需开源库、工具链依赖及闭源缺口占位清单
- [AGENTS.md](./AGENTS.md) — 模块边界规则、GPL-3.0 协议规范与开发约定

---

## 开源协议

本项目基于 **GNU General Public License v3.0 (GPL-3.0)** 协议开源，完整条款请参见 [LICENSE](./LICENSE)。
