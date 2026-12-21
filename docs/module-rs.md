# 鸿蒙 Rust 子工程

[RustOhosManager](../crates/rs/src/lib.rs) 实现 [LanguageToolchainService](module-core.md)。从“构建”或工具栏模块下拉菜单选择目标 `Cargo.toml`，然后选择“构建子工程”。构建使用已保存的文件。

## 环境和产物

安装支持原生构建的 [ohpm-rs 0.7.0 或更新版本](https://github.com/harmony-contrib/ohpm-rs/releases/tag/ohpm-cli-v0.7.0)、OpenHarmony SDK、Rust 的相应 OHOS 目标（如 `aarch64-unknown-linux-ohos`、`x86_64-unknown-linux-ohos`）、`rustfmt` 和 `rust-analyzer`。可将工具链的「Rust 原生构建」路径设为 `ohpm-rs` 的绝对路径。配置为普通 `ohpm` 时，原生构建单独从 `CARGO_HOME/bin` 与 `PATH` 查找 `ohpm-rs`。只调用外部程序。

在清单所在目录按宿主模块的 `abiFilters` 执行构建。未配置时默认使用 arm64。真机和模拟器一起构建时，命令形如 `ohpm-rs build --arch arm64 --arch x86_64 --sdk-native <NDK>`。编译并发由工具链配置决定。未指定 NDK 时交由 CLI 发现。该命令同时生成 NAPI 声明和动态库，`generate_bindings` 复用同一路径。输出面板列出 `dist` 下的 `.so` 和 `.d.ts`。清理使用 `cargo clean`，保留已导出的 `dist`。适配器识别 rustc 文本诊断和 Cargo JSON 的主跨度。

选择“生成绑定”后，若存在明确的宿主模块，生成器会核对各架构动态库的 ELF 类型和声明一致性，再同步到宿主的 `libs/<ABI>`、`types/lib<库名>` 和 `oh-package.json5`。独立工程保留 `dist` 产物。宿主不明确、依赖路径冲突或已有文件不属于生成器时停止同步。

编辑器使用清单中的 Rust edition 和 `rustfmt --emit stdout` 格式化内存文本。语言服务器的 OHOS 目标和清单列表见 [LSP 模块](module-lsp.md)。

## 宿主机测试

在「构建」或工具栏模块菜单中选择 Rust 子工程的 `Cargo.toml`，点击「在宿主机上运行测试」。先保存该子工程的改动。测试会编译并执行项目代码及其构建脚本，请仅针对受信任的工程运行。

[测试运行器](../crates/rs/src/host.rs) 在清单目录执行 `cargo test --manifest-path Cargo.toml --target host-tuple --no-fail-fast --color never`。使用支持 `host-tuple` 的 Cargo，该参数会覆盖工程默认的 OHOS 编译目标。工作区根清单遵循 Cargo 的默认成员规则。测试无需连接设备，依赖 OHOS 专用库的代码需提供宿主机实现或通过条件编译隔离。

「构建」面板显示测试输出及退出结果，支持停止和重新运行。「问题」面板列出带位置的编译诊断和测试 panic，点击条目可定位到源文件。未报告位置的错误保留在输出中。
