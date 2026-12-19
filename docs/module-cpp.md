# C/C++ NDK 子工程

[CppNdkManager](../crates/cpp/src/lib.rs) 检索 SDK 内的 `native`、`OHOS_NDK_HOME` 与系统 `PATH`。选择目标 `CMakeLists.txt` 后在其所在目录执行以下步骤。

1. 以 `cmake -S <源码目录> -B <源码目录>/build/ohos-cpp -DCMAKE_EXPORT_COMPILE_COMMANDS=ON` 配置工程。存在 NDK 时传入其 `ohos.toolchain.cmake`、`arm64-v8a` 和可用的 Ninja。没有 NDK 时使用系统 CMake 的默认工具链。
2. 执行 `cmake --build <构建目录>`，清理时追加 `--target clean`。配置失败会停止后续编译。Clang 诊断保留文件、行列和严重性，输出面板列出编译数据库及动态库。
3. [clangd](module-lsp.md) 启动时查找工程内的编译数据库，包括 Hvigor 的 `.cxx` 和独立构建目录，选取最近修改的一份。构建后刷新服务并重放缓冲区。打开工程本身不会执行 CMake。

格式化通过 `clang-format --assume-filename=<源文件路径>` 读取编辑器文本，以源文件路径选择风格。

## 多架构构建与主机测试

若最近的模块 `build-profile.json5` 中的 `buildOption.externalNativeOptions.path` 指向当前目标，构建按 `abiFilters` 分别配置 `build/ohos-cpp/<ABI>` 并生成各自的 `compile_commands.json`。未指定 ABI 列表时沿用默认构建目录。可通过 `arguments` 传入带引号的 `-D名称=值` 定义，通过 `cFlags`、`cppFlags` 设置编译选项。IDE 管理输出目录、工具链、ABI 和编译数据库开关。设置构建并发数后，IDE 通过 `--parallel` 传给 CMake，否则使用构建工具默认值。

“运行测试”优先使用 `tests/CMakeLists.txt`，否则使用当前工程，以主机工具链在 `build/ohos-cpp/host` 构建，执行 `ctest --output-on-failure --no-tests=error`。依赖设备 API 的测试应提供主机替身。

## 生成 NAPI 绑定

在 `types/lib<模块>/index.d.ts` 的导出函数名处调用“显示代码动作”，选择“生成原生实现”。在 C++ 注册项处可反向生成 TypeScript 声明。单次修改保留在目标编辑器中，支持撤销。新回调初始返回 `undefined`，反向生成的通用签名应按业务参数类型调整。

保存工程后，在构建菜单选择对应的 `CMakeLists.txt` 和“生成绑定”，可批量补齐两侧缺失项并写入磁盘。遇到多个候选注册表时需先明确目标。支持的声明形式见[原生互操作符号](module-interop.md)。
