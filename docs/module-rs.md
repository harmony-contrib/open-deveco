# 鸿蒙 Rust 子工程

[RustOhosManager](../crates/rs/src/lib.rs) 实现 [LanguageToolchainService](module-core.md)。从“构建”或工具栏模块下拉菜单选择目标 `Cargo.toml`，然后选择“构建子工程”。构建使用已保存的文件。

## 环境和产物

安装支持原生构建的 [ohpm-rs 0.7.0 或更新版本](https://github.com/harmony-contrib/ohpm-rs/releases/tag/ohpm-cli-v0.7.0)、OpenHarmony SDK、Rust 的 `aarch64-unknown-linux-ohos` 目标、`rustfmt` 和 `rust-analyzer`。可将工具链的 OHPM 路径设为 `ohpm-rs` 的绝对路径。配置为普通 `ohpm` 时，原生构建单独从 `CARGO_HOME/bin` 与 `PATH` 查找 `ohpm-rs`。只调用外部程序。

在清单所在目录执行 `ohpm-rs build --arch arm64 --sdk-native <NDK> -- -j 1`。未指定 NDK 时交由 CLI 发现。该命令同时生成 NAPI 声明和动态库，`generate_bindings` 复用同一路径。输出面板列出 `dist` 下的 `.so` 和 `.d.ts`。清理使用 `cargo clean`，保留已导出的 `dist`。适配器识别 rustc 文本诊断和 Cargo JSON 的主跨度。

编辑器使用清单中的 Rust edition 和 `rustfmt --emit stdout` 格式化内存文本。语言服务器的 OHOS 目标和清单列表见 [LSP 模块](module-lsp.md)。

## 验证

`cargo test -p open-deveco-rs -j 1` 验证参数、清单、产物及诊断。设置 `OHPM_RS` 为 CLI 绝对路径、`OHOS_SDK_ROOT` 为 SDK 根目录后，执行 `cargo test -p open-deveco-rs -j 1 native_rust_smoke -- --ignored` 实测编译、错误定位和格式化。
