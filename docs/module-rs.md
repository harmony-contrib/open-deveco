# 模块文档：`open-deveco-rs`（`crates/rs`）

- **路径**：[../crates/rs/](../crates/rs/)
- **定位**：实现 `LanguageToolchainService`（`LanguageId::Rust`），负责鸿蒙 Rust 原生开发工具链（`ohos-rs/ohrs`、`cargo-ohos`、`cargo`、`rustc`、`rust-analyzer`）与 `.so` / Ability 混合工程适配。
- **关键依赖**：`open-deveco-core`、`log`。

---

## 1. 文件结构

| 文件 | 职责 |
| :--- | :--- |
| [../crates/rs/Cargo.toml](../crates/rs/Cargo.toml) | 独立 Crate 清单，仅依赖 `open-deveco-core` 与 `log` |
| [../crates/rs/src/lib.rs](../crates/rs/src/lib.rs) | `RustOhosManager` 实现 `LanguageToolchainService`、`discover_rust_manifests` 扫描与 `ohrs build` / `cargo build --target aarch64-unknown-linux-ohos` 命令预览 |

---

## 2. 核心能力与后续扩展

- **工具链探测**：扫描 `CARGO_HOME/bin` 与系统 `PATH` 中的 `ohrs` / `cargo-ohos`、`cargo`、`rustc`、`rust-analyzer`。
- **工程识别**：扫描根目录、`rust/Cargo.toml`、`native/Cargo.toml`、`ohos/Cargo.toml` 等子工程配置，支撑 `ohos-rs` (`napi-ohos`) 与 `harmony-contrib/openharmony-ability` 混合开发场景。
- **后续扩展**：可在此模块中封装 `ohrs init` 模板生成、`ohrs build` 产出的 `.so` 与 `.d.ts` 同步检查及 `rust-analyzer` Sidecar 参数装配。
- **独立测试命令**：`cargo test --offline -p open-deveco-rs -j 1`
