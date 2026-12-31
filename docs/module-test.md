# Hypium 测试运行器（`open-deveco-test`）

[桌面宿主](module-desktop.md) 将 `HypiumRunner` 注册为 `AppServices.tests`。它通过 [Core 的测试契约](../crates/core/src/model/testing.rs) 发布发现结果、用例状态、日志和覆盖率。内置测试和插件的 `test.runner` 分别管理结果与生命周期。

## 发现与选择

打开工程后，[扫描器](../crates/test/src/discover.rs) 遍历各模块的 `src/test` 和 `src/ohosTest`。Tree-sitter 解析 ETS、TS 和 JS 的测试声明，优先识别 `.test` 和 `.spec` 文件，其他文件需含 Hypium 引用。支持嵌套的 `describe`、`it`、`xdescribe` 和 `xit`，记录跳过状态、类型、大小、级别、相对路径和从 1 开始的行号。动态生成的名称只能由测试框架在执行时解析。打开工程和刷新列表只读取源码。

在「测试」工具窗口，可运行全部测试，或按模块和本地 / 设备分组运行。每个套件和用例也有单独的运行按钮。编辑器行内操作使用同一选择规则。运行前应保存修改，避免测试磁盘文件时显示未保存内容的位置。

`TestId` 使用模块、测试种类、套件名和可选用例名。省略用例名可选中整个套件。Hypium 通过 `Suite#Case` 或 `Outer.Inner#Case` 区分用例，同一模块的同类测试应使用唯一的套件与用例组合。刷新后找不到所选名称时会拒绝执行。

参数化结果保留完整名称。回到源码时优先匹配同名用例，再尝试数字后缀，如 `_0`、`[0]`、`(0)`。不同版本的 Hypium 对筛选名称有不同限制，工具链拒绝参数时应调整名称。

## 运行与调试

| 类型 | 运行过程 | 前置条件 |
| --- | --- | --- |
| Local Test | 用 Hvigor 的 `test` 任务运行选定 product 和模块目标，通过 `scope` 缩小范围 | 可用的 Hvigor、Node 和带本地测试引擎的 SDK，模块已引入 Hypium |
| Instrument Test | 默认构建被测模块、关联的本地 HSP 和 `<module>@ohosTest`，批量安装本次签名产物，再用 `aa test` 启动配置的测试运行器 | 已选择设备或模拟器，产品签名适用于目标设备，测试模块注册了对应套件 |

[运行器](../crates/test/src/lib.rs) 优先使用工具链中的 Hvigor 包装器，其次查找工程包装器和 PATH。设备测试使用设备服务解析的 HDC 和打包清单中的模块名。需要由宿主签名时，构建服务使用所选产品的签名配置处理本轮生成的未签名包。一次重跑中同一模块只安装一次。默认运行器为 `OpenHarmonyTestRunner`，可在测试模块的 `module.json5` 声明 `testRunner`。在测试配置里可选择只装测试包或跳过关联模块，此时需要自行保证设备上已安装的应用及依赖是目标版本。

测试配置支持按模块、文件、套件和方法选择范围；未选择目标时以模块与测试类型组合命名，选择范围后动态生成目标名称，自定义名称保持不变，两种测试类型的草稿分别保留。设备运行参数支持 `level`、`size` 和 `testType`。工具栏的自动测试开关只会在保存后重新运行选定的本地测试，不会自动部署设备包。

在测试树或源码的套件、用例旁选择调试。设备测试以 `aa test -D` 启动后，通过设备服务获取进程并转发 Ark 调试端口，[调试会话](../crates/test/src/debug.rs) 将断点、监视表达式和异常设置交给 DAP 服务。完成后断开会话并移除转发。

本地测试仍由 Hvigor 的 `test` 任务准备产物、执行指定范围并汇总报告。[本地参数适配器](../crates/test/src/local_test.cjs) 仅在这次调试的 Hvigor 进程树中加载，向 Local Test 模式的 Previewer 传入 `-p` 调试端口。SDK 启动监听后，调试服务连接本机 Ark CDP，通过 `.test/<product>/intermediates/assets` 中的 Source Map 映射源码，在脚本加载后绑定断点。此模式依赖 Node 支持 `--require` 和 SDK 的 Previewer 本地调试接口。一次调试选择一个套件或用例，覆盖率需另行运行。

## 生成和注册

在已保存的业务 `.ets` 或 `.ts` 中右键点击导出的具名函数或类，选择「创建本地测试」「创建设备测试」「创建 UI 测试」或「创建模拟测试」。[生成器](../crates/test/src/generate.rs) 通过 OXC 读取当前声明和公开方法的参数、返回类型，在 `src/test` 或 `src/ohosTest/ets/test` 写入 `.test.ets`，并注册到同目录的 `List.test.ets`。已有 `src/ohosTest/List.test.ets` 的工程沿用该入口。生成前检查命名冲突，保留现有用例。

也可将光标放在导出声明上，从「代码」菜单选择相应的生成操作。本地模拟测试通过 `@ohos/hamock` 与 `src/mock/mock-config.json5` 配置替身。生成器会补齐已有包清单中缺失的开发依赖，生成后请同步依赖。对于组件，可以选择生成 `@kit.TestKit` UI 测试，按实际界面补充定位条件和断言。

## 设备录制与失败信息

从测试工具栏启动录制后，在选中设备上完成操作，再停止录制。回放会向设备发送真实输入，请先确认前台应用和界面内容。只支持同项目、同设备、相同前台应用、分辨率和方向下的单指操作。若设备已有 `record.csv`，需先另行保存并移走该记录。按键、输入文本、多指和跨应用录制不支持回放。

启用失败采集后，运行器在收到失败事件时尝试采集设备画面和控件树。当前项目仅在内存中保留本次运行的有限快照，历史记录和导出报告不包含截图。

## 云测试

`TestService` 的云测试接口把 AppAnalyzer 的云端体检放在测试模块编排：[`cloud_test`](../crates/test/src/cloud_test.rs) 只调用 `BuildService` 和外部 `CloudTestProvider`，界面不直接执行构建或上传。`cloud_test_preflight` 读取工程模型和适配器状态，返回测试范围以及未配置、未登录、权限不足或无设备等状态；`cloud_test_sign_in` 只完成登录，不启动任务。

`cloud_test_start` 必须收到由就绪预检生成的 `CloudTestConfirmation`，且确认中的包名、产品、模块、目标、构建模式、检查项与设备范围必须与当前请求一致；状态变化或取消都会在构建前被拒绝。通过校验后才以 `BuildTarget::App` 构建已签名的 APP 包，检查产物为 `.app` 后提交云端任务。构建后若收到取消标记，不会上传或创建任务。`cloud_test_status` 通过任务所属应用和任务 ID 刷新状态，已创建的任务可重复查询。

AppAnalyzer 的远程真机选择器复用同一提供方的只读访问状态：`remote_real_device_state(bundle, cancel)` 在未配置提供方时返回 `Unavailable(NotConfigured)`，配置后返回提供方的未登录、权限不足或就绪设备列表；`remote_real_device_sign_in` 完成交互登录。该路径不构建包、不上传，也不读取或写入本地运行目标，取消时返回错误且不返回设备。

## 结果与覆盖率

- [输出解析器](../crates/test/src/output.rs) 处理 Hypium 日志、`OHOS_REPORT_STATUS`、原生结果和 JUnit XML。进程成功退出时仍要检查断言状态。未完成的用例、无结果或选择范围不匹配会显示运行错误。
- 失败过滤只保留失败的用例，重跑时沿用用例标识。右侧显示当前用例的耗时、输出与错误信息。源码链接优先指向工程内的断言帧，缺少有效帧时转到用例声明。
- 工具栏的覆盖率操作只执行本地测试。要单独统计设备测试的覆盖率，在相应用例或套件旁选择「运行测试并统计覆盖率」。本地覆盖率读取本轮生成的 `coverageReport.json`，也支持 Istanbul JSON 与 LCOV。[覆盖率解析器](../crates/test/src/coverage.rs) 按可执行行、分支和函数分别统计，复用 Core 的 `CoverageFile`。点击文件跳至未覆盖位置，编辑器同时标识未覆盖、部分覆盖和已覆盖的行。
- 测试和构建共用工作区任务状态。停止任务时取消当前子进程并放弃后续任务。切换工程后，旧任务的事件不能覆盖新工程的结果。
- 设备覆盖率通过 Hvigor 的 `ohos-test-coverage` 启用插桩。HDC 从指定调试应用的沙箱接收 `js_coverage.json`。BJC 使用原始源码位置，生成脚本的 LCOV 记录通过 `outputs/ohosTest/mapping/sourceMaps.map` 映射到源码，再按工程相对路径合并计数。设备需支持调试应用的 `hdc shell -b` 和 `hdc file recv -b`。每个用例执行前后都会检查报告的文件编号、大小与修改时间。文件未更新、传输时变化或无法校验时，保留测试结果并报告覆盖率错误，不会删除设备上的文件。
- 模块或工程根目录可放置 `coverage-filter.json` 或 `coverage-filter.json5`。模块配置优先，`include` 和 `exclude` 接受目录、文件或 glob 路径数组，排除规则优先。例如 `{"include":["src/main"],"exclude":["**/generated/**"]}`。
- 测试结束后，可在测试工具栏将当前结果导出为 JUnit XML 或 HTML。报告写入工程下的 `build/reports/tests`，每次使用独立文件。
- 覆盖率视图可导出独立 HTML、LCOV 或 Cobertura 报告，目录为 `build/reports/coverage`。LCOV 的分支项使用每行覆盖数和总数生成，不能还原每条分支的精确执行次数。
- 覆盖率为空时可在中央空态、工具栏、工具菜单或命令面板导入磁盘上的既有报告，例如 CI 收集的 LCOV、Istanbul JSON、`coverageReport.json` 或 Cobertura XML。导入只读取文件，不运行测试、构建或部署。报告中的 CI 绝对路径、模块相对路径和工作区相对路径按工程内实际存在的文件映射，未匹配路径会单独提示，工程外路径不会被采用。格式不支持、内容为空或损坏、无法读取以及没有任何文件匹配源码时会显示错误并保留当前有效报告；取消文件选择也不更改现有结果。导入成功后点击文件定位到首个未完全覆盖的位置，并继续使用编辑器的覆盖率标记。
- 历史视图在当前项目会话中保留最近十次运行的摘要。可以对比结果、耗时和状态变化，展开失败项查看预期值与实际值。
