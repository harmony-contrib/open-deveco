# C/C++ NDK 子工程

[CppNdkManager](../crates/cpp/src/lib.rs) 检索 SDK 内的 `native`、`OHOS_NDK_HOME` 与系统 `PATH`。选择目标 `CMakeLists.txt` 后在其所在目录执行以下步骤。

1. 以 `cmake -S <源码目录> -B <源码目录>/build/ohos-cpp -DCMAKE_EXPORT_COMPILE_COMMANDS=ON` 配置工程。存在 NDK 时传入其 `ohos.toolchain.cmake`、`arm64-v8a` 和可用的 Ninja。没有 NDK 时使用系统 CMake 的默认工具链。
2. 执行 `cmake --build <构建目录>`，清理时追加 `--target clean`。配置失败会停止后续编译。Clang 诊断保留文件、行列和严重性，输出面板列出编译数据库及动态库。
3. [clangd](module-lsp.md) 启动时查找工程内的编译数据库，包括 Hvigor 的 `.cxx` 和独立构建目录，选取最近修改的一份。构建后刷新服务并重放缓冲区。打开工程本身不会执行 CMake。

格式化通过 `clang-format --assume-filename=<源文件路径>` 读取编辑器文本，以源文件路径选择风格。

运行 `cargo test -p open-deveco-cpp -j 1` 检查路径、参数和诊断。设置 `OHOS_SDK_ROOT` 后运行 `cargo test -p open-deveco-cpp -j 1 native_cpp_smoke -- --ignored` 可验证真实 SDK 编译、失败诊断、格式化与清理。
