# 模块文档：`open-deveco-cj`（`crates/cj`）

- **路径**：[../crates/cj/](../crates/cj/)
- **定位**：实现 `LanguageToolchainService`（`LanguageId::Cangjie`），负责仓颉（Cangjie）SDK / 工具链（`cjc`、`cjpm`、`cjfmt`、`LSPServer`）探测、工程清单识别与 HarmonyOS ArkTS `@Interop` / `ohos.ark_interop` 互操作工程适配。
- **关键依赖**：`open-deveco-core`、`log`。

---

## 1. 文件结构

| 文件 | 职责 |
| :--- | :--- |
| [../crates/cj/Cargo.toml](../crates/cj/Cargo.toml) | 独立 Crate 清单，仅依赖 `open-deveco-core` 与 `log` |
| [../crates/cj/src/lib.rs](../crates/cj/src/lib.rs) | `CangjieManager` 实现 `LanguageToolchainService`、`cangjie_home` / `discover_cangjie_manifests` 探测与 `cjpm build` 命令预览 |

---

## 2. 核心能力与后续扩展

- **工具链探测**：按 `CANGJIE_HOME`、SDK 配置路径及系统 `PATH` 自动检索 `cjc`、`cjpm`、`LSPServer`。
- **工程清单检索**：识别根目录、`entry/cjpm.toml`、`entry/src/main/cangjie/cjpm.toml` 及子模块中的 `cjpm.toml`。
- **后续扩展**：可在此模块内继续接入 `cjfmt` 源码格式化、仓颉 `LSPServer` Sidecar 启动与 `.d.ts` `@Interop` 绑定检查，并与 `crates/lsp` 通过 `crates/core` 协作。
- **独立测试命令**：`cargo test --offline -p open-deveco-cj -j 1`
