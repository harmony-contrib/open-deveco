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

设备套件和用例支持调试。以 `aa test -D` 启动后，通过设备服务获取进程并转发 Ark 调试端口，[调试会话](../crates/test/src/debug.rs) 将断点、监视表达式和异常设置交给 DAP 服务。完成后断开会话并移除转发。Local Test 通过 Hvigor 运行，暂不提供调试入口。

## 结果与覆盖率

- [输出解析器](../crates/test/src/output.rs) 处理 Hypium 日志、`OHOS_REPORT_STATUS`、原生结果和 JUnit XML。进程成功退出时仍要检查断言状态。未完成的用例、无结果或选择范围不匹配会显示运行错误。
- 失败过滤只保留失败的用例，重跑时沿用用例标识。右侧显示当前用例的耗时、输出与错误信息。源码链接优先指向工程内的断言帧，缺少有效帧时转到用例声明。
- 「运行本地测试并统计覆盖率」读取本轮生成的 `coverageReport.json`，也支持 Istanbul JSON 与 LCOV。[覆盖率解析器](../crates/test/src/coverage.rs) 按可执行行和分支分别统计，复用 Core 的 `CoverageFile`。点击文件跳至未覆盖位置，编辑器同时标识未覆盖、部分覆盖和已覆盖的行。
- 测试和构建共用工作区任务状态。停止任务时取消当前子进程并放弃后续任务。切换工程后，旧任务的事件不能覆盖新工程的结果。
