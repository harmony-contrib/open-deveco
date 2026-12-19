# C/C++ NDK 子工程

[CppNdkManager](../crates/cpp/src/lib.rs) 检索 SDK 内的 `native`、`OHOS_NDK_HOME` 与系统 `PATH`。选择目标 `CMakeLists.txt` 后在其所在目录执行以下步骤。

1. 以 `cmake -S <源码目录> -B <源码目录>/build/ohos-cpp -DCMAKE_EXPORT_COMPILE_COMMANDS=ON` 配置工程。存在 NDK 时传入其 `ohos.toolchain.cmake`、`arm64-v8a` 和可用的 Ninja。没有 NDK 时使用系统 CMake 的默认工具链。
2. 执行 `cmake --build <构建目录>`，清理时追加 `--target clean`。配置失败会停止后续编译。Clang 诊断保留文件、行列和严重性，输出面板列出编译数据库及动态库。
3. [clangd](module-lsp.md) 启动时查找工程内的编译数据库，包括 Hvigor 的 `.cxx` 和独立构建目录，选取最近修改的一份。构建后刷新服务并重放缓冲区。打开工程本身不会执行 CMake。

格式化通过 `clang-format --assume-filename=<源文件路径>` 读取编辑器文本，以源文件路径选择风格。

## 编辑与新建

在工程树的原生源码目录使用“新建 → C++ 类”“C/C++ 源文件”或“C/C++ 头文件”。新建类可输入以双冒号分隔的命名空间，选择文件后缀、头文件保护及是否只创建头文件。类的头文件和实现默认分开。单个可用目标默认选中，存在多个目标时可以逐项选择。

[创建服务](../crates/cpp/src/assistant.rs)从选中目录向上查找到工程边界内最近的 `CMakeLists.txt`。[目标解析](../crates/cpp/src/source_lists.rs)识别直接声明的 `add_library` 和 `target_sources`，对同一目标优先追加到已有的源文件列表。保留换行、注释和其他目标，仅添加生成的源文件相对路径。动态目标名、导入库、别名和文件集不会作为可编辑源列表。保存前检查重名、符号链接、未保存的清单及目标变化。清单在原目录暂存后替换，创建失败时清理本次新增的文件。

在 `CMakeLists.txt` 编辑器使用“插入源文件路径”从当前目录树选择工程文件，路径插入当前光标处。保存清单后使用“构建 → 对应 CMake 工程 → 刷新 C++ 工程”，只运行配置步骤，成功后重载 clangd 和打开的缓冲区。CMake 可以执行工程脚本，应对可信工程使用此操作。

[原生编辑服务](module-lsp.md#cc-编辑辅助)提供头源切换、包含层次结构和成员生成。
