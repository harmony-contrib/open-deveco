# 模块文档：`open-deveco-cpp`（`crates/cpp`）

- **路径**：[../crates/cpp/](../crates/cpp/)
- **定位**：实现 `LanguageToolchainService`（`LanguageId::Cpp`），负责 OpenHarmony / HarmonyOS Native NDK（`clang++`、`cmake`、`clangd`、`lldb-dap`）探测、`CMakeLists.txt` 识别与 `compile_commands.json` 索引。
- **关键依赖**：`open-deveco-core`、`log`。

---

## 1. 文件结构

| 文件 | 职责 |
| :--- | :--- |
| [../crates/cpp/Cargo.toml](../crates/cpp/Cargo.toml) | 独立 Crate 清单，仅依赖 `open-deveco-core` 与 `log` |
| [../crates/cpp/src/lib.rs](../crates/cpp/src/lib.rs) | `CppNdkManager` 实现 `LanguageToolchainService`、`ndk_root` / `discover_cpp_files` 探测与带 `ohos.toolchain.cmake` 的 CMake 构建命令预览 |

---

## 2. 核心能力与后续扩展

- **工具链探测**：检索配置 SDK 下的 `native/`（`llvm/bin`、`build-tools/cmake/bin`）、`OHOS_NDK_HOME` 与 `PATH` 中的 `clang++`、`cmake`、`clangd`。
- **工程识别**：定位 `CMakeLists.txt`、`entry/src/main/cpp/CMakeLists.txt` 及 `.cxx/.../compile_commands.json`，为 `crates/lsp` 的 `clangd` Sidecar 与 `crates/dap` 的 `lldb-dap` Native 调试提供构建元数据。
- **后续扩展**：可增加自动触发 CMake 生成 `compile_commands.json`、ABI 目标切换（`arm64-v8a` / `armeabi-v7a` / `x86_64`）与 Native 符号导出分析。
- **独立测试命令**：`cargo test --offline -p open-deveco-cpp -j 1`
