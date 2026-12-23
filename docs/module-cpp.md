# C/C++ NDK 子工程

[CppNdkManager](../crates/cpp/src/lib.rs) 检索 SDK 内的 `native`、`OHOS_NDK_HOME` 与系统 `PATH`。选择目标 `CMakeLists.txt` 后在其所在目录执行以下步骤。

1. 以 `cmake -S <源码目录> -B <源码目录>/build/ohos-cpp -DCMAKE_EXPORT_COMPILE_COMMANDS=ON` 配置工程。存在 NDK 时传入其 `ohos.toolchain.cmake`、`arm64-v8a` 和可用的 Ninja。没有 NDK 时使用系统 CMake 的默认工具链。
2. 执行 `cmake --build <构建目录>`，清理时追加 `--target clean`。配置失败会停止后续编译。Clang 诊断保留文件、行列和严重性，输出面板列出编译数据库及动态库。
3. [clangd](module-lsp.md) 按模块选择编译数据库，支持 Hvigor 的 `.cxx` 和独立构建目录。服务开启后台索引，构建后刷新并重放缓冲区。默认只在手动请求时配置。对可信工程可以在开发者工具中勾选“为此项目自动配置 CMake”，允许在打开工程和清单变化后运行配置脚本。

格式化通过 `clang-format --assume-filename=<源文件路径>` 读取编辑器文本，以源文件路径选择风格。

## 多架构构建与主机测试

从模块 `build-profile.json5` 的 `buildOption`、匹配构建模式的 `buildOptionSet` 和选定目标中读取 `externalNativeOptions`。若 `path` 指向当前工程，构建按 `abiFilters` 分别配置 `build/ohos-cpp/<ABI>` 并生成各自的 `compile_commands.json`。未指定 ABI 列表时沿用默认构建目录。通过 `targets` 指定构建目标。可通过 `arguments` 传入带引号的 `-D名称=值` 定义、`-U名称`、警告和跟踪选项，通过 `cFlags`、`cppFlags` 设置编译选项。IDE 管理输出目录、工具链、ABI 和编译数据库开关。设置构建并发数后，IDE 通过 `--parallel` 传给 CMake，否则使用构建工具默认值。

“运行测试”优先使用 `tests/CMakeLists.txt`，否则使用当前工程，以主机工具链在 `build/ohos-cpp/host` 构建，执行 `ctest --output-on-failure --no-tests=error`。依赖设备 API 的测试应提供主机替身。

## 生成 NAPI 绑定

在 `types/lib<模块>/index.d.ts` 的导出函数名处调用“显示代码动作”，选择“生成原生实现”。在 C++ 注册项处可反向生成 TypeScript 声明。单次修改保留在目标编辑器中，支持撤销。生成器按签名生成基础类型的参数读取、占位返回值和类构造入口。反向生成时参考回调中的 N-API 类型提取。需要自行实现业务逻辑并核对未知类型。

保存工程后，在构建菜单选择对应的 `CMakeLists.txt` 和“生成绑定”，可批量补齐两侧缺失项并写入磁盘。遇到多个候选注册表时需先明确目标。支持的声明形式见[原生互操作符号](module-interop.md)。

## 编辑与新建

在工程树的原生源码目录使用“新建 → C++ 类”“C/C++ 源文件”或“C/C++ 头文件”。新建类可输入以双冒号分隔的命名空间，选择文件后缀、头文件保护及是否只创建头文件。类的头文件和实现默认分开。单个可用目标默认选中，存在多个目标时可以逐项选择。

[创建服务](../crates/cpp/src/assistant.rs)从选中目录向上查找到工程边界内最近的 `CMakeLists.txt`。[目标解析](../crates/cpp/src/source_lists.rs)识别直接声明的 `add_library` 和 `target_sources`，对同一目标优先追加到已有的源文件列表。保留换行、注释和其他目标，仅添加生成的源文件相对路径。动态目标名、导入库、别名和文件集不会作为可编辑源列表。保存前检查重名、符号链接、未保存的清单及目标变化。清单在原目录暂存后替换，创建失败时清理本次新增的文件。

在 `CMakeLists.txt` 编辑器使用“插入源文件路径”从当前目录树选择工程文件，路径插入当前光标处。保存清单后使用“构建 → 对应 CMake 工程 → 刷新 C++ 工程”，只运行配置步骤，成功后重载 clangd 和打开的缓冲区。CMake 可以执行工程脚本，应对可信工程使用此操作。

[原生编辑服务](module-lsp.md#cc-编辑辅助)提供头源切换、包含层次结构、成员生成、C++ 重构与 NAPI 绑定脚手架。

## Clang-Tidy 检查

工程根或子目录中的 `.clang-tidy` 会被识别并解析 `Checks`、`HeaderFilterRegex`、`WarningsAsErrors` 与 `InheritParentConfig`。检查从源文件所在目录向上查找，不越过当前工作区；`InheritParentConfig: true` 会继续合并父级配置中尚未设置的字段。`clang-tidy` 可执行文件优先从 NDK 和 SDK 的 `llvm/bin` 查找，其次使用 `PATH`。

在 Code Linter 与 Problems 面板运行检查时，未打开的 C++ 文件由 `clang-tidy` 执行，优先使用包含该文件的 `compile_commands.json` 目录，单次运行限制在 30 秒内；打开的文件使用 clangd 已发布的 Clang-Tidy 诊断。缺少可执行文件或配置时检查保持可用并跳过 Clang-Tidy 规则。诊断代码使用 `clang-tidy/<检查名>`，可在编辑器、Problems 行内灯泡或 Code Linter 的快速修复中通过 clangd 应用修复。
