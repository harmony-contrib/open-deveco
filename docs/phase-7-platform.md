# Phase 7 · 插件与设置

本阶段首先交付 [#50](https://github.com/harmony-contrib/open-deveco/issues/50) 的本地插件功能。其他领域的阶段目标见[开发计划](../PLAN.md)。插件作者可以从[编译与安装示例](module-plugin-sdk.md)开始。

## 用户操作与状态

「文件 → 设置…」、欢迎页齿轮和 `Mod+,` 打开同一个独立窗口。窗口以实际发起操作的欢迎页或项目窗口为父窗口。反复打开、关闭设置应保留原窗口，不额外创建欢迎页。左侧按分类名和关键词筛选，右侧显示当前分类。输入 `wasm` 可直达插件页。工具菜单与欢迎页的插件入口也直接选中该页。

| 分类 | 操作 | 生效时间 |
| --- | --- | --- |
| 外观与行为 | 切换界面语言、选择内置或插件主题 | 立即生效 |
| 插件 | 搜索、从本地目录安装、检查签名源、授权、编辑和重置偏好、停用、刷新、卸载 | 后台操作成功后发布新快照 |
| SDK 与工具链 | 自动探测或手动选择路径 | 切换标签保留草稿，保存后提交，关闭窗口放弃未保存修改 |
| 日志 | 切换日志级别、查看目录 | 立即生效 |

在项目中可将授权范围限制在该工作区。插件升级需要额外权限时会停用，用户需重新确认。插件卸载保留开发目录。桌面端只加载用户已安装的插件，打开陌生项目不会自动安装项目中的代码。

## 插件如何进入 IDE

1. [独立宿主](module-plugin.md)校验清单和组件，复制资源并维护安装索引。无代码包可以只提供主题、语言配置或图标。
2. [协议](module-core.md#4-插件协议)提供不可变注册表快照。UI 使用快照生成菜单和工具窗口，语言服务根据当前文档选择插件。渲染菜单不调用 Wasm。
3. 用户触发命令或请求语言功能时，宿主依据权限选择上下文，在独立实例中执行。应用编辑前再次核对注册表和文档状态。停用、切换项目或修改文档后，过期结果不能写回。
4. 嵌入其他应用时，直接使用 `open-deveco-plugin`。新领域可以通过 `ExtensionPoint` 约定配置、输入、输出和版本。宿主仍须实现触发时机、授权、结果校验和生命周期管理。

## 本地插件能力验收

参照 [Zed 的扩展类型](https://zed.dev/docs/extensions/developing-extensions)、[语言与语法](https://zed.dev/docs/extensions/languages)、[片段](https://zed.dev/docs/extensions/snippets) 和 IntelliJ 平台的[扩展点](https://plugins.jetbrains.com/docs/intellij/intellij-platform-extension-point-list.html)、[依赖关系](https://plugins.jetbrains.com/docs/intellij/plugin-dependencies.html)和[事件订阅](https://plugins.jetbrains.com/docs/intellij/plugin-listeners.html)组织验收。市场和 MCP 不在本轮范围。插件使用 Open-DevEco 的 Rust SDK 和组件协议。既有 JetBrains JAR 和 Zed 扩展二进制无法直接加载。

| 场景 | 可操作的验收步骤 | 范围 |
| --- | --- | --- |
| 多提供者 | 启用 Demo Tools，在 `.ets` 里触发 `demoGreeting` 补全，然后分别停用示例和内置 ArkTS | 第三方与内置补全可以共存，停用仅撤销该插件的能力，Tree-sitter 高亮保留 |
| 宿主 API | 在临时工程的 `demo-tools/input/sample.demo` 写入文本，创建空的 `demo-tools/output`，运行报告命令 | 显示工程和模块摘要，只能新建 `report.txt`。再次运行保留原文件并报错 |
| 编辑器扩展 | 打开包含函数和 TODO 的 `.demo`，再打开含函数的 `.demots` | 行内提示、行号栏标记、装饰和结构选择可用，运行入口按语法树列出函数，停用后移除 |
| 独立语法与原生语言服务 | 运行 [Tree Notes](module-syntax.md) 和 [ArkTS 服务](arkts-server.md)的集成测试 | 17 种 Tree-sitter 模式、仓颉与 CMake 词法高亮、Wasm 语法及折叠、大纲、注入，OHOS OXC + tsrs、oxk、clangd、rust-analyzer 与 LSPServer |
| 语言、片段和解析 | 安装 Demo Tools，打开 `sample.demo` 和 `sample.demolite`，检查高亮、补全、诊断和大纲 | Wasm 语言回调和独立重构入口、外部 LSP、内置语法、TextMate JSON 规则子集、标准 JSON 片段 |
| 可写 PSI 和重构 | 启用新版 Demo Tools，在 `.demots` 的 `return price * quantity` 选中 `price * quantity`，从代码菜单提取局部函数。将光标放在顶层函数名上预览重命名，确认后撤销和重做 | [节点变换和跨文件事务](module-plugin-sdk.md#api-16-的节点级重构)。更改只进编辑缓冲区，冲突或过期拒绝整批 |
| 测试覆盖率 | 将 [示例输入](../examples/plugins/demo-tools/fixtures/sample.demo) 放在项目的 `demo-tools/input/sample.demo`。选择 Demo Tools 的覆盖率操作，筛选未覆盖文件并点击跳转 | [行、函数、分支统计](module-plugin.md#测试覆盖率)，支持 Wasm、JSON 和 LCOV。改动后重新运行 |
| Git 和提供方 | 在临时 Git 仓库通过工具菜单打开版本控制，查看 Demo Git 与内置 Git。用内置提供方预览暂存，修改磁盘文件再确认 | [Git 预览与授权](module-plugin.md#版本控制提供方api-16)，过期操作不执行，Demo Git 只读 |
| 工程符号和重构 | 在同一工程创建 `fn greet() {}` 及另一文件 `greet()`，只打开其一，搜索符号、查引用、预览重命名并撤销 | 另需索引授权。索引上限 1024 个文件和 16 MiB，跨文件调用限同语言、64 个文档及 1 MiB。不会自动保存 |
| 外观、命令和视图 | 切换主题，检查图标、主菜单、右键菜单、快捷键、命令面板、工具窗口与选择器。用 Demo Designer 修改首行后切回源码 | 宿主渲染表单、列表及编辑器视图。自定义编辑器限 512 KiB 文本，写入需要单独授权 |
| 事件、依赖与服务 | 在设置页查看 Demo Tools 的可选依赖，停用 Sea Glass 后继续使用编辑器。保存 `.demo` 后在“代码 → 预览文本”查看保存次数 | 已安装依赖按版本及工作区生效。服务依赖需双向授权，只允许一次转发 |
| 运行、测试、调试 | 在运行菜单发现 Demo Tools 的语言测试，打开保存时自动发现，按用例或整组运行、筛选失败项。用 Local developer tools 绑定本地程序或 DAP 适配器 | Wasm 回调和用户指定的本机程序分离。调试支持 launch、attach，单项调试需本机绑定指定用例 |
| 版本控制 | 将 `vcs.action` 绑定到用户指定的 Git 程序，查看分组变更并导航到文件 | 支持 JSON 报告和 Git porcelain v1 的 NUL 分隔输出。比较复用现有 Git 文件差异视图 |
| 本地管理 | 安装、按工程授权、搜索、配置、刷新、停用、卸载。以错误签名升级并检查原版本 | 本地目录、离线签名源、明文私有存储与声明式偏好 |

### 兼容边界

Tree-sitter 提供与原文绑定的节点，`PsiEditor` 用这些节点生成可写计划。插件获得的是单次请求快照。宿主执行重解析、冲突检查、预览与撤销。语法校验不证明语义等价，插件仍需依据目标语言处理作用域、类型和副作用。没有 IntelliJ 的持久 PSI 对象图、全语言引用解析或任意文件系统重构。TextMate JSON 支持本地规则和 Oniguruma 表达式，暂不支持跨语言全局规则仓库。自定义视图使用宿主控件。

覆盖率来自运行器提供的实际计数，不为任意语言自动插桩。测试自动发现由订阅的保存事件触发。Git 插件可提供读模型或委托原始用户操作。仓库写入限宿主支持的 Git 动作，未开放任意命令、远程同步或自定义后端的写入。

## 回归入口

- [独立语法测试](../crates/syntax/src/tests.rs)覆盖内置语法与 Unicode 增量编辑。[语法工作进程](../crates/desktop/tests/grammar_wasm.rs)通过 `scripts/test-grammar.sh` 运行。真实语言服务器的验证命令见[服务文档](arkts-server.md)。
- [窗口归属测试](../crates/ui/src/lib.rs)覆盖父窗口关闭和重新打开。[设置窗口测试](../crates/ui/src/workspace.rs)覆盖文件菜单、搜索、导航和关闭。另有[插件交互测试](../crates/ui/src/plugins/controller/tests.rs)覆盖权限与命令。
- [注册表测试](../crates/plugin/tests/registration.rs)覆盖安装、权限变化、冲突、工作区和回滚。[语言适配测试](../crates/lsp/src/plugin/tests.rs)覆盖提供方与语法查询。
- [依赖和授权测试](../crates/plugin/tests/dependencies.rs)覆盖版本、循环、生命周期、事件、跨插件调用和语言文件复用。[本机工具测试](../crates/plugin/tests/tool_process.rs)覆盖超时、取消、参数和非零退出结果。
- 在安装 `wasm32-wasip2` 目标后运行 [scripts/test-plugin.sh](../scripts/test-plugin.sh)，单独验证真实 Rust 组件经过桌面宿主和语言服务的调用。
