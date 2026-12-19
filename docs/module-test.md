# Hypium 测试运行器（`open-deveco-test`）

[桌面宿主](module-desktop.md) 将 `HypiumRunner` 注册为 `AppServices.tests`。它通过 [Core 的测试契约](../crates/core/src/model/testing.rs) 发布发现结果、用例状态、日志和覆盖率。内置测试和插件的 `test.runner` 分别管理结果与生命周期。

## 发现与选择

打开工程后，[扫描器](../crates/test/src/discover.rs) 遍历各模块的 `src/test` 和 `src/ohosTest`。Tree-sitter 解析 `.test.ets` 中名称为字符串字面量的 `describe`、`it`，记录所属套件、相对路径和从 1 开始的行号。动态生成的名称只能由测试框架在执行时解析。打开工程和刷新列表只读取源码。

在「测试」工具窗口，可运行全部测试，或按模块和本地 / 设备分组运行。每个套件和用例也有单独的运行按钮。编辑器行内操作使用同一选择规则。运行前应保存修改，避免测试磁盘文件时显示未保存内容的位置。

`TestId` 使用模块、测试种类、套件名和可选用例名。省略用例名可选中整个套件。Hypium 通过 `Suite#Case` 区分用例，同一模块的同类测试应使用唯一的套件与用例组合。刷新后找不到所选名称时会拒绝执行。

## 运行与调试

| 类型 | 运行过程 | 前置条件 |
| --- | --- | --- |
| Local Test | 用 Hvigor 的 `test` 任务运行选定 product 和模块目标，通过 `scope` 缩小范围 | 可用的 Hvigor、Node 和带本地测试引擎的 SDK，模块已引入 Hypium |
| Instrument Test | 为 `<module>@ohosTest` 执行 `assembleHap`，安装本次生成的签名 HAP，再通过 `aa test` 启动 `OpenHarmonyTestRunner` | 已选择设备或模拟器，产品签名适用于目标设备，测试模块注册了对应套件 |

[运行器](../crates/test/src/lib.rs) 优先使用工具链中的 Hvigor 包装器，其次查找工程包装器和 PATH。设备测试使用设备服务解析的 HDC 和打包清单中的模块名。需要由宿主签名时，构建服务使用所选产品的签名配置处理本轮生成的未签名包。一次重跑中同一模块只安装一次。

在测试树或源码的套件、用例旁选择调试。设备测试以 `aa test -D` 启动后，通过设备服务获取进程并转发 Ark 调试端口，[调试会话](../crates/test/src/debug.rs) 将断点、监视表达式和异常设置交给 DAP 服务。完成后断开会话并移除转发。

本地测试仍由 Hvigor 的 `test` 任务准备产物、执行指定范围并汇总报告。[本地参数适配器](../crates/test/src/local_test.cjs) 仅在这次调试的 Hvigor 进程树中加载，向 Local Test 模式的 Previewer 传入 `-p` 调试端口。SDK 启动监听后，调试服务连接本机 Ark CDP，通过 `.test/<product>/intermediates/assets` 中的 Source Map 映射源码，在脚本加载后绑定断点。此模式依赖 Node 支持 `--require` 和 SDK 的 Previewer 本地调试接口。一次调试选择一个套件或用例，覆盖率需另行运行。

## 生成和注册

在已保存的业务 `.ets` 中右键点击导出的具名函数或类，选择「创建本地测试」「创建设备测试」或「创建模拟测试」。[生成器](../crates/test/src/generate.rs) 通过 OXC 读取当前声明和公开方法的参数、返回类型，在 `src/test` 或 `src/ohosTest/ets/test` 写入 `.test.ets`，并注册到同目录的 `List.test.ets`。已有 `src/ohosTest/List.test.ets` 的工程沿用该入口。生成前检查命名冲突，保留现有用例。

也可将光标放在导出声明上，从「代码」菜单选择相应的生成操作。模拟测试包含调用计数。只依赖基本类型的签名可直接生成方法存根，引用业务类型的签名保留在注释中以便补充导入。生成的断言用于占位，应按实际预期补充行为和边界测试。

## 结果与覆盖率

- [输出解析器](../crates/test/src/output.rs) 处理 Hypium 日志、`OHOS_REPORT_STATUS`、原生结果和 JUnit XML。进程成功退出时仍要检查断言状态。未完成的用例、无结果或选择范围不匹配会显示运行错误。
- 失败过滤只保留失败的用例，重跑时沿用用例标识。右侧显示当前用例的耗时、输出与错误信息。源码链接优先指向工程内的断言帧，缺少有效帧时转到用例声明。
- 工具栏的覆盖率操作只执行本地测试。要单独统计设备测试的覆盖率，在相应用例或套件旁选择「运行测试并统计覆盖率」。本地覆盖率读取本轮生成的 `coverageReport.json`，也支持 Istanbul JSON 与 LCOV。[覆盖率解析器](../crates/test/src/coverage.rs) 按可执行行和分支分别统计，复用 Core 的 `CoverageFile`。点击文件跳至未覆盖位置，编辑器同时标识未覆盖、部分覆盖和已覆盖的行。
- 测试和构建共用工作区任务状态。停止任务时取消当前子进程并放弃后续任务。切换工程后，旧任务的事件不能覆盖新工程的结果。
- 设备覆盖率通过 Hvigor 的 `ohos-test-coverage` 启用插桩。HDC 从指定调试应用的沙箱接收 `js_coverage.json`。BJC 使用原始源码位置，生成脚本的 LCOV 记录通过 `outputs/ohosTest/mapping/sourceMaps.map` 映射到源码，再按工程相对路径合并计数。设备需支持调试应用的 `hdc shell -b` 和 `hdc file recv -b`。每个用例执行前后都会检查报告的文件编号、大小与修改时间。文件未更新、传输时变化或无法校验时，保留测试结果并报告覆盖率错误，不会删除设备上的文件。
- 模块或工程根目录可放置 `coverage-filter.json` 或 `coverage-filter.json5`。模块配置优先，`include` 和 `exclude` 接受目录、文件或 glob 路径数组，排除规则优先。例如 `{"include":["src/main"],"exclude":["**/generated/**"]}`。
- 测试结束后，可在测试工具栏将当前结果导出为 JUnit XML 或 HTML。报告写入工程下的 `build/reports/tests`，每次使用独立文件。
