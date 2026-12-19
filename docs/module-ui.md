# 模块文档：`open-deveco-ui`（`crates/ui`）

- **路径**：[../crates/ui/](../crates/ui/)
- **定位**：基于 **NSH（`nsh-core` + `nsh-base` + `nsh-ghostty` 0.10.0）** 的平台无关 IDE 界面层，严禁直接启动子进程、解析底层 AST 或绑定特定 OS 渲染后端。
- **关键依赖**：`open-deveco-core`、`nsh-core`、`nsh-base`、`nsh-ghostty`、`serde-saphyr`、`serde_json`、`log`（开发测试依赖 `nsh-engine`、`nsh-testing`）。

---

`App` 创建桌面窗口。[鸿蒙宿主](module-harmonyos.md)通过 `embedded_app` 在已有表面显示同一套欢迎页和工作区。启用 `terminal` 特性时，终端面板链接 Ghostty 渲染器，禁用时明确提示本地终端不可用。

## 1. 文件结构

| 文件 | 职责 |
| :--- | :--- |
| [../crates/ui/src/lib.rs](../crates/ui/src/lib.rs) | NSH `App()` 根组件、`desktop_window`（`QuitMode::LastWindowClosed` / `TitleBarStyle::Hidden` / `min_size`）属性设置、主题/语法高亮/i18n 初始化、欢迎页与全局弹窗挂载及无头 UI 测试 |
| [../crates/ui/src/highlighter.rs](../crates/ui/src/highlighter.rs) | 通过 `SyntaxService` 注册内置和插件语法，在 NSH 后台高亮任务中将语法捕获映射为逐行色块及主题颜色 |
| [../crates/ui/src/store/](../crates/ui/src/store/mod.rs) | 按工程窗口隔离的 `IdeState` 响应式信号仓库，按域拆分为 `project` / `editor` / `build` / `device` / `debug` / `lsp` / `ohpm` / `terminal` / `settings`（含搜索页签、Git 分支、光标位置、预览版本、本地历史保存、OHPM 分作用域与私服地址持久化），由 `mod.rs` 统一 `pub use` 导出 |
| [../crates/ui/src/services.rs](../crates/ui/src/services.rs) | `set_app_services` / `app_services` 注入点、`WorkspaceShellState` 与无头默认 `FallbackStub` |
| [../crates/ui/src/welcome.rs](../crates/ui/src/welcome.rs) | 欢迎启动页（`项目 / 自定义 / 诊断 / 学习`、新建/打开/克隆工程入口、最近项目搜索与移除、语言与日志等级卡片） |
| [../crates/ui/src/workspace.rs](../crates/ui/src/workspace.rs) | 三栏工作区（单行菜单与运行工具栏、Git 分支、左右工具条、全宽停靠区、底部路径和状态信息） |
| [../crates/ui/src/panels/](../crates/ui/src/panels/mod.rs) | 工作区停靠功能面板（`project_tree`、`resource_index`、`structure_outline`、`search`、`build_logs`、`problems`、`hilog`、`debug`、`terminal`、`references`、`previewer`、`inspector`、`profiler`） |
| [../crates/ui/src/editor/](../crates/ui/src/editor/mod.rs) | 多标签主/分屏代码编辑器（`pane.rs`，绑定 LSP 诊断、补全、Hover、定义跳转、折叠范围、光标行列同步、Code Action 请求、Signature Help 浮层与断点装饰）与标签右键菜单（`tab_menu.rs`） |
| [../crates/ui/src/modals/](../crates/ui/src/modals/mod.rs) | 模态弹窗（`entry.rs`：文件重命名/新建/删除确认；`lsp.rs`：符号重命名、Code Actions 菜单与工作区符号跳转；`dialogs.rs`：多模板新建项目、Git 仓库克隆、本地历史 Diff 恢复） |
| [../crates/ui/src/windows/](../crates/ui/src/windows/mod.rs) | 独立工具窗口宿主（`ohpm.rs` 分作用域依赖/手动添加/过滤/分页管理、`device.rs` 设备与 HiLog 调度、`settings.rs` 原生路径选择与实时路径校验） |
| [../crates/ui/src/controls.rs](../crates/ui/src/controls.rs) | 复用 NSH 基础控件封装（按钮、标签、图标按钮、下拉菜单、右键上下文菜单） |
| [../crates/ui/src/theme.rs](../crates/ui/src/theme.rs) | 工作台外观、编辑器和终端配色、JSON 导入导出与热加载 |
| [../crates/ui/build.rs](../crates/ui/build.rs) | 从锁定的 Lucide SVG 图集生成具名常量，输出到 Cargo 的 `OUT_DIR` |
| [../crates/ui/src/icons.rs](../crates/ui/src/icons.rs) | 定义 `Lucide` 图标类型，支持响应式切换并内嵌品牌标识 `assets/icon.svg` |
| [icons/semantic.rs](../crates/ui/src/icons/semantic.rs) | 工具窗口、项目模板、文件、目录、资源、符号和诊断的图标与颜色映射 |
| [../crates/ui/src/i18n.rs](../crates/ui/src/i18n.rs) | 多语言 YAML 加载器（[../locales/](../locales/) 下 `zh-CN.yaml` / `zh-TW.yaml` / `en.yaml` / `ru.yaml`）与响应式 `tr` / `tr_string` |

---

### 工程窗口与工具栏

40 px 标题栏从左到右显示项目切换、Git 分支、同步与构建、模块和设备、运行、调试及检查。点击项目名可查看当前路径、切换最近项目、打开、新建或附加工程，也可返回欢迎页。设备下拉列出当前目标，支持切换、刷新和打开设备管理器。空间足够时右侧显示符号搜索与设置。macOS 在系统菜单栏列出常用命令，运行区右侧的「⋮」保留窗口内菜单及插件入口。Windows 和 Linux 在可用宽度达到 1200 px（俄语 1420 px）时直接显示七组菜单，窄窗口用左侧按钮展开相同命令及插件入口。

项目树和编辑器标签栏的标题区均高 40 px，左右工具条各宽 40 px。项目树以 20 px 行高显示可折叠的根节点、工程名和路径。首次打开只展开当前文件的上级目录，点击标签会在项目树中显示对应文件。窄面板将全部展开与折叠移至「项目视图选项」。使用 `⌘1`（Windows 和 Linux 为 `Ctrl+1`）切换项目树。32 px 状态栏左侧的路径支持悬停查看全文。

文件树与标签页都优先使用插件图标，未命中时按文件名、扩展名与语言回退。主题可通过 `project-badge`、`icon-code`、`icon-data`、`icon-success`、`icon-warning` 调整图标颜色。工具条与面板标题从同一份枚举映射取图标。`LoaderCircle` 由 NSH 的 `animate_spin` 驱动，操作结束后移除动画。启动和手动刷新设备均在后台调用 `DeviceService`，工具链变更后舍弃旧结果。

### 主题和配色方案

在欢迎页的「自定义」或设置的「外观与行为」选择浅色、深色、高对比度主题，也可以勾选「与系统同步」。跟随系统时，用右侧齿轮指定系统进入深色模式后使用普通深色或高对比度。欢迎页实时保存，设置页先预览，点击「应用」或「确定」保存。点击「取消」恢复上次保存的配色。

编辑器默认继承主题。设置里的终端可跟随编辑器，也可固定使用另一套配色。[语法高亮器](../crates/ui/src/highlighter.rs)将关键字、注释、装饰器等语法捕获映射到 NSH 颜色角色，切换主题时无需重新解析文档。终端用同一组颜色生成 Ghostty 的背景、选区、光标和 ANSI 色板。

在「编辑器配色方案」旁的齿轮菜单中可以导入和导出 JSON。可先导出，再修改需要的颜色。以下主题只覆盖指定字段，其余沿用内置主题。

~~~json
{
  "name": "Harbor",
  "cssVars": {
    "light": { "primary": "#1445AA", "syntax-comment": "#526378" },
    "dark": { "primary": "#82B7FF", "syntax-comment": "#A3BBCA" }
  },
  "syntax": { "keyword": "#9564BC", "decorator": "#AD5C79" }
}
~~~

颜色采用 `#RRGGBB` 格式。内置角色见[明暗配色](../crates/ui/src/theme/base.json)和[高对比度配色](../crates/ui/src/theme/contrast.json)。`cssVars` 还支持分别指定 `editor-background`、`terminal-background` 等颜色。`syntax` 同时覆盖明暗两套语法颜色，装饰器和属性共用 `syntax-attribute`。可选的 `ansi` 数组按照颜色编号提供 16 或 256 项。固定选择编辑器或终端方案后，对应的内置颜色优先。

应用只跟踪主动导入的文件。每秒检查文件版本，内容校验成功后刷新打开的窗口。文件删除、损坏或尚未写完时，保留上一次有效的配色并显示错误。重新保存有效文件即可恢复。文件约束见[主题服务](module-project.md#偏好与项目结构)。

### 系统菜单和二级窗口

[macOS 系统菜单](../crates/ui/src/app_menu.rs) 在欢迎页提供文件、编辑、工具、窗口和帮助。进入工程后增加视图、导航、代码、重构、构建、运行和 Git。菜单随语言、活动文档、构建状态和插件能力更新。模态窗口打开时，工作区命令暂停响应，撤销、剪切、复制、粘贴等原生编辑操作仍指向当前输入框。

[新建项目和克隆仓库](../crates/ui/src/modals/dialogs.rs) 使用独立对话框。[新建向导](../crates/ui/src/modals/dialogs/creation.rs) 可从欢迎页或文件菜单打开。第一步按应用或元服务筛选和搜索模板，查看说明与支持的设备，或从模板市场载入[外部模板清单](module-project.md#外部模板清单)。第二步填写项目名、包名、保存位置和模块名，选择兼容 SDK 和一种或多种设备。高级选项中可设置编译 SDK、应用模型、Node.js 和模板对应的语言版本。更改项目名时自动更新尚未手动编辑的包名。目标目录已存在或参数不合法时无法完成创建。返回上一步保留草稿，重新打开从模板页开始。克隆窗口在提交前显示本地路径。按 Esc 可取消向导或关闭设置。

[设置窗口](../crates/ui/src/windows/settings.rs) 可从 macOS 应用菜单、文件菜单、齿轮或 `Mod+,` 打开。拖动中间分隔线调整分类树宽度。输入设置名称或工具关键字时，左侧筛选分类，右侧切换到首个匹配页面。清空搜索后可继续编辑当前页。

语言、主题、日志、快捷键、编辑器、工具链、Git、终端和代理共用一份窗口草稿。「应用」保存并保留窗口，「确定」保存并关闭，「取消」或 Escape 丢弃上次应用后的修改。插件安装、授权和 SDK 安装有独立的操作按钮，不随窗口取消而回滚。

- 编辑器支持字体预览、行高、缩进、换行、保存时格式化与内嵌提示。提示由语言服务提供，不进入源文件。
- 语言和框架页可指定仓颉目录、Cargo 目录、ohpm-rs、NDK、CMake 和 clangd。终端 Shell 和环境变量只影响新会话，变量值以明文保存在本地，避免填写密钥。
- HTTP 代理用于 Git 和 SDK 下载，SDK 单独配置的代理优先。Git 默认仅快进，可在版本控制页选择合并、变基或读取 Git 配置。执行前请检查预览中的策略和远端提交。

### 服务卡片与清单编辑

在工程树或文件菜单中选择「新建 → 服务卡片」，选择静态或动态卡片。在[模板库](../crates/ui/src/windows/scaffold/widget.rs)中搜索并选中样式，进入下一步设置名称、说明、规格、默认规格、Ability 和目标模块。静态卡片使用 ArkTS，动态卡片还可选择 JS。选中卡片源码后，可在预览器的设备菜单中切换卡片规格。规格按行数乘列数排列。预览器使用对应的画布预设，实际设备布局由系统决定。

打开 `module.json5`、`app.json5`、`form_config.json`、`router_map.json` 或 `syscap.json`，通过[编辑器顶部的文本和表单按钮](../crates/ui/src/editor/manifest/mod.rs)切换视图。在模块表单里，可以筛选权限、选择用途资源、填写使用场景和编辑 Ability 的 Skills 与 URI。授权模式由 SDK 定义。设备能力表单分别管理开发时添加、生产时添加和生产时移除的能力。

切换回文本或选择「应用」将表单修改作为一次编辑写回当前缓冲区，可以撤销。保存文件时先应用表单。选择「取消」放弃表单草稿。打开表单后若源码已发生变化，取消后重新进入表单可载入新版本。

### 项目结构

从「文件 → 项目结构」打开[工程编辑器](../crates/ui/src/windows/signing/structure.rs)。在「项目」中设置应用包名和兼容 SDK，按产品配置编译 SDK、运行系统和签名关联，或在「依赖」中编辑根包的三个依赖作用域。签名材料由独立的签名服务管理，切入或离开「签名配置」前需要应用未保存的修改。

在「模块」中登记已有目录、修改构建目标并勾选适用产品。未勾选时目标适用于全部产品。「依赖」页可以选择其他模块。移除模块会解除工程关联并保留磁盘文件。若编辑期间工程清单发生变化，请重新打开窗口核对。

**SDK Manager 页签**：`SDK 管理` 页由 [store/sdk.rs](../crates/ui/src/store/sdk.rs) 驱动，提供 SDK 根目录选择、镜像源根地址（留空默认华为云 OpenHarmony 镜像目录，也可填 JSON 清单地址）、可选 HTTP 代理、已安装 API 版本与组件/磁盘占用列表（支持「设为当前版本」切换及卸载）、按 API 版本分组的在线包勾选列表（默认安装全部缺失项）、实时下载/校验/解压进度条与取消按钮；安装或切换当前版本后自动回填 SDK 根目录及该版本的 HDC / Previewer / NDK 路径并同步 `DeviceService` / `LspService`。打开工程时会扫描本地已安装版本，若 `build-profile.json5` 的 `compileSdkVersion` 对应版本缺失，在状态栏显示提示并点击直达 SDK Manager。文件菜单的「SDK 管理…」与 macOS 应用菜单的「SDK 管理…」直达该页；工具菜单的「SDK 与工具链设置…」打开工具链路径页。

[工具窗口](../crates/ui/src/windows/mod.rs) 共用 30 px 居中标题栏。[设备管理器](../crates/ui/src/windows/device.rs)在「在线设备」与「本地模拟器」之间切换。在线页仅允许选择已连接的目标。本地页提供实例列表、启动、停止、编辑和更多操作。底部可更改位置，或通过「新建模拟器」依次选择硬件、系统镜像并配置设备。关闭向导会丢弃未提交的表单。应用级任务持续跟踪启动状态，关闭设备管理器后仍能在 HDC 就绪时切换工具栏目标。OHPM 在顶部切换模块和依赖作用域，左右两栏分别用于检索与管理依赖。学习与诊断在独立窗口中展示，保留当前工程和编辑器。

[plugins/](../crates/ui/src/plugins/) 管理安装、工作区授权、主题选择、命令面板和右键交互。以 App 为异步任务所有者，按注册表代号、文档和选区验证延迟返回的编辑。通过 [PluginService](module-core.md#4-插件协议) 读取贡献和调度命令。

[项目结构与签名向导](../crates/ui/src/windows/signing/mod.rs) 从文件菜单或工具栏进入。选择产品，使用「+」新增配置，浏览密钥库、证书和描述文件，或生成 OpenHarmony 本地调试签名。勾选「构建时签名」后点击「应用」或「确定」。取消仅放弃未保存的配置，已经生成的密钥文件保留。构建、运行与调试共用所选产品。

[构建分析器](../crates/ui/src/panels/analyzer.rs)和构建输出共用底部工具窗口，按工程隔离历史记录。[包分析](../crates/ui/src/editor/package.rs)在只读编辑器页签展示构建服务返回的目录和元数据，跳过文本读取和 LSP 注册。操作与统计口径见[构建模块](module-build.md)。

构建菜单提供「生成密钥和 CSR」和「上传产品」。向导可创建密钥库或复用已有密钥，第二步选择 CSR 的保存位置。上传窗口可检查 HAP、HSP 和 APP 的签名块、有效期与 SHA-256 指纹。只有验签有效的发布版 APP 才能通过已接入的远端服务分发。

### 全局导航和键盘映射

- 按 `Mod+P`、连按两次 Shift 或点击工具栏的放大镜打开[随处搜索](../crates/ui/src/plugins/search.rs)。按 `Tab` 或 `Shift+Tab` 在全部、类、文件、符号、操作、文本和设置间切换。名称或路径支持连续字符和首字母匹配，在“全部”中输入 `/` 可筛选命令。“类”和“符号”使用工作区语言服务，“文本”按文件内容搜索。用上下方向键选择，回车打开或执行，Esc 关闭。底部显示所选项路径，可将已索引文件在右侧分屏打开。
- 按 `Mod+Shift+P` 打开命令面板，执行同步、构建、运行、调试、格式化、切换界面语言等操作。面板同时列出对当前上下文可见的插件命令。`Mod` 在 macOS 上表示 Command，其他桌面平台为 Ctrl。
- 在「设置 → 键盘映射」选择 DevEco (IntelliJ) 或 VS Code 预设，按名称或快捷键过滤命令。选中命令，按下组合键或输入如 `ctrl+shift+k`，点击「分配」。冲突时先移除原命令的绑定。「重置」恢复单个命令，「恢复默认值」清除当前预设的所有自定义项。点击「应用」后生效。
- [命令表](../crates/ui/src/workbench.rs) 为工作区键盘事件、系统菜单快捷键与搜索结果提供相同的命令 ID。新增命令时复用稳定的语言包键，并为两套预设检查按键冲突。

### 环境体检与依赖冲突

从欢迎页的「诊断」或帮助菜单的「开发环境诊断」查看检查结果。选择一行展开建议，从相应入口打开工具链设置、SDK 管理器或 OHPM 窗口。如果检测到可运行的内置工具，可以先将其路径填入设置，确认保存后才会生效。修改配置后点击「重新检测」，通过「导出诊断报告」保存脱敏 ZIP。

在 OHPM 的「依赖树与冲突」页按包名或版本筛选。展开模块查看声明版本与解析版本，并通过文件夹按钮打开对应锁文件。「仅看冲突」保留从模块到冲突项的路径。选择候选版本后，点击「统一版本并安装」写入根清单并运行全模块安装。若安装失败，先检查根清单的覆盖项、仓库连接和版本兼容性，再重新安装。

### 恢复工作区

[会话存储](../crates/ui/src/store/session.rs) 在切换工程、返回欢迎页和应用正常退出时保存布局。重新打开时只恢复当前工程扫描结果中仍可读取的文件，按原先顺序恢复标签、固定状态和活动位置。文件内容重新从磁盘读取，光标限制在现有文本范围内。快照只保留布局信息，未保存的编辑内容和终端进程不会写入快照。

### 源码导航与文件格式

- 底部的[面包屑](../crates/ui/src/editor/status.rs)按目录列出子项，可逐级浏览。点击文件名可选择同级文件，或从当前文件的大纲跳到声明处。
- 点击状态栏行列号或按 `Ctrl+G`（macOS 也可用 `⌘L`）打开[行列跳转](../crates/ui/src/editor/navigation.rs)。输入 `12`、`12:5` 或 `:5` 分别跳到第 12 行行首、第 12 行第 5 列或当前行第 5 列。行列从 1 开始，列按 UTF-16 代码单元计数。
- 导航菜单中的后退、前进在当前工程内按文件和光标位置跳转。默认快捷键是 `Alt+←`、`Alt+→`，macOS 上是 `⌘[`、`⌘]`。切换书签会在行号栏标记当前行，下一书签可跨文件循环定位。工程关闭时清空[导航记录和书签](../crates/ui/src/store/navigation.rs)。
- 用 `Alt+J`（macOS 用 `⌘D`）追加下一个同名选区，按住 Alt 点击可增加光标。代码编辑器按语言处理匹配括号、自动闭合和缩进，并在行号栏显示语言服务提供的折叠范围。
- 点击[状态栏文件格式](../crates/ui/src/store/format.rs)选择 LF、CRLF 或 CR，或者为 UTF-8 添加、移除 BOM。修改后保存才写入文件。缩进菜单可单独设置当前文件的空格或制表符宽度，选择「使用编辑器设置」恢复默认。锁形按钮控制本次工程会话中该文件的编辑器输入，磁盘权限保持原样。

### 编辑器媒体预览与代码编辑

打开 PNG/JPEG/WebP/GIF 或 SVG 文件时，主编辑区切换为[媒体预览](../crates/ui/src/editor/media.rs)：工具栏显示类型、自然尺寸与文件大小，并提供适应、100% 与 200% 缩放；图像叠加棋盘格背景，媒体文件不进入 LSP 诊断与分析流程。

### 查找、替换与资源管理

- 在主编辑器或分栏按 `Ctrl+F` 或 `Ctrl+H`（macOS 也可用 `⌘F` 或 `⌘R`）打开[查找条](../crates/ui/src/editor/find.rs)，单行选区自动带入。用 Enter 和 Shift+Enter 在匹配间移动，Esc 关闭。替换进入编辑器撤销栈。
- 在编辑菜单打开[文件搜索](../crates/ui/src/panels/search.rs)。可组合大小写、全词、正则与包含、排除模式。多个模式以逗号或分号分隔。点击文件名折叠结果，点击匹配项定位。列表最多显示 200 项，全部替换会预览完整查询。请核对文件和匹配总数再确认。涉及未保存文件时会阻止写入。
- 在[资源面板](../crates/ui/src/panels/resource_index.rs)选择模块资源目录与类型，按名称或内容筛选。选择条目对照各限定符的值，点击铅笔编辑或用加号补充新值。缺失翻译依据工程中已有的语言目录判断。未引用提示依据静态扫描结果，刷新可重新计算。
- 资源面板工具栏的表格按钮打开[资源对照表](../crates/ui/src/windows/resources/matrix.rs)，以限定符为列展示 string/color/float 条目，支持筛选、单元格编辑、保存与删除；媒体目录右键可打开[分层图标向导](../crates/ui/src/windows/resources/icon.rs)，选择前景图与可选背景图或背景色后生成前景、背景 PNG 与 `layered_image.json`。

### 工具窗口与终端

[测试面板](../crates/ui/src/panels/testing.rs) 在底部显示 Hypium 用例树、控制台和覆盖率。[工作区状态](../crates/ui/src/store/testing.rs) 统一接收菜单、工具栏和编辑器行内操作，后台通过 `TestService` 执行[测试任务](module-test.md)。

首次打开工程时预览器默认收起。点击右侧的预览器图标或使用「工具」菜单可打开预览器。[预览器](module-preview.md) 的工具栏可切换预览目标、设备形态、源码选取与缩放。收起时结束 SDK 会话。

左右两侧的工具条贯穿工作区。左侧上方切换工程等侧栏，下方切换默认收起的全宽底部工具窗口。双击工具窗口标题栏空白处可最大化及恢复。再次点击当前入口或按标题栏的减号可收起面板。深浅两种选中底色区分获得焦点和仍保持展开的工具窗口。

- `Alt+F12` 切换终端。加号打开本地会话，旁边的下拉按钮可选择 Shell、连接选中的设备或打开终端设置。双击标签修改名称，按 Enter 确认，按 Esc 取消。
- 从标签或窗格的右键菜单选择向右或向下拆分。拖动分隔线调整尺寸。工具栏中的查找和清空作用于当前窗格。终端获得焦点时按 `Ctrl+W` 关闭该窗格，关闭最后一个会话后面板自动收起。
- 按住 ⌘（macOS）或 Ctrl（其他桌面系统）点击本地输出中的 `路径:行号:列号`，跳转到当前工程索引中的文件。行号和列号从 1 开始，省略列号时跳到行首。设备输出不触发本地文件跳转。
- 在终端中按 `⌘F`（macOS）或 `Ctrl+Shift+F`（其他桌面系统）查找，按 `Esc` 回到输入。会话标签的右键菜单提供新建、重启和关闭操作。
- [会话状态](../crates/ui/src/store/terminal.rs) 按窗格 ID 和重启次数区分实例。[分屏布局](../crates/ui/src/panels/terminal/grid.rs) 独立计算各窗格尺寸，移动分隔线或关闭相邻窗格时保留其他 PTY 及滚动历史。[Ghostty 组件](../crates/ui/src/panels/terminal/session.rs) 使用 `TerminalRendererMode::Canvas`，通过 NSH 画布绘制网格。终端切至后台时继续读取 PTY 输出。关闭窗格、关闭标签或切换工程时释放对应的会话。

## 2. 协作者开发指南

1. **NSH 响应式规则**：
   - 组件与 `each()` 闭包只执行一次；凡需随语言、主题或状态热更新的文本、颜色、可见性，必须传响应式闭包（如 `tr("key")` 或 `move || ...`），不要传一次性静态 `&str`。
   - 凡调用 `projects::local::<IdeState>()` 或 `nsh_core::t!()` 均只能在 UI 线程上进行；后台线程结果请通过 `mpsc` + `set_interval`（如 `store::poll_runtime_streams`）回到 UI 线程更新状态。
2. **新增界面文案**：
   - 必须同步添加到 [../locales/zh-CN.yaml](../locales/zh-CN.yaml)、[../locales/zh-TW.yaml](../locales/zh-TW.yaml)、[../locales/en.yaml](../locales/en.yaml)、[../locales/ru.yaml](../locales/ru.yaml) 4 份文件。
   - `i18n::tests::all_four_locale_yaml_files_parse_with_matching_keys` 会校验四语种键名完全对齐。
3. **测试命令**：`cargo test -p open-deveco-ui`（包含无头界面、4 语种实时切换与独立设置窗口测试）。
4. **LSP 深度交互入口**：`Code` 菜单与快捷键提供查找引用（`Shift+F12`，结果进入底部 `References` 面板）、符号重命名（`F2`，弹窗输入后多文件安全应用 `WorkspaceEdit` 并写入本地历史快照）、Code Actions（编辑器 `Mod+.` 或菜单）、Signature Help（输入 `(` / `,` 自动浮层）与工作区符号跳转（`Ctrl+Shift+O`）；资源索引在工程打开与工作区刷新时通过 `LspService::update_resource_index` 同步给 LSP。

[工具窗口](../crates/ui/src/windows/mod.rs) 在渲染时绑定发起操作的真实窗口。项目中从文件菜单或快捷键打开设置时，macOS 应只显示原项目与设置窗口。关闭设置后原项目保持可见。

[工具交互](../crates/ui/src/store/tools.rs) 通过 `core::plugin::ToolService` 展示和取消已授权动作，界面只处理动作 ID 与结果。工作台支持主菜单、右键菜单、交互式工具窗口、快捷选择、可配置的文件及文件夹图标。跨文件编辑通过一次状态更新应用，用户可从“代码”菜单撤销最近一组仍有效的插件修改。


[后台请求](../crates/ui/src/store/requests.rs) 按操作类型在后台调度。每类同时保留一个执行中的请求和最新的待执行请求，连续输入时合并分析、补全、悬浮提示、签名和符号搜索。打开文件、主编辑器输入、对同一文件的分屏输入、格式化与保存都会触发诊断、折叠和大纲刷新。返回结果须匹配当前文件路径、原始缓冲区快照和适用的插件版本。返回欢迎页时撤销待处理请求并关闭工作区语言服务。

### 工程代码检查

在「代码」菜单选择「检查工程代码」后，[问题面板](../crates/ui/src/panels/problems.rs) 切换至「工程」。[检查状态](../crates/ui/src/store/inspection.rs) 按工作区根目录调度后台扫描，按文件与位置汇总、去重。切换文件或点击诊断跳转时保留工程报告。点击「当前文件」可查看编辑器实时诊断。保存或文件系统变化时会刷新已有的工程报告。

- 可折叠文件、切换严重级别、按规则名称过滤。导出通过系统保存对话框写入 `inspection-report.json`，包含当前范围的全部诊断，筛选仅影响面板显示。路径优先相对于主工程根目录。
- 文件标题上的修复操作会打开对应文件。工程级操作针对报告中全部文件。后台通过 `LspService::fix_document` 获取补丁，提交时再次核对文件和编辑器快照。过期批次会中止。
- 修复只更新编辑器缓冲区，整个批次可以一次撤销。检查修改后再保存文件。规则与格式化配置见[语言服务文档](module-lsp.md)。

## 3. 插件编辑器与预览

[自定义编辑器](../crates/ui/src/plugins/custom_editor.rs) 在工作区的主编辑器上方提供「源码」与匹配视图的切换按钮。插件可声明 `ui.editor` 版本 1 的可执行扩展点。以下配置为 `.demo` 文件及名为 `Demofile` 的文件添加视图。

```toml
[[extensions]]
point = "ui.editor"
id = "example.forms.card"
version = 1
executable = true
config = { title = "Card", extensions = ["demo"], filenames = ["Demofile"], editable = true, default = false }
```

- 插件需申请 `editor.read-document`。启用 `editable` 并取得 `editor.edit-document` 授权后可提交全文替换。文件名精确匹配，扩展名忽略 ASCII 大小写。超过 512 KiB 的文档继续使用源码编辑器。
- 若配置 `default = true`，进入匹配文件时优先打开首个获权的默认视图。用户可随时切回源码。同一文件内输入文本不会重新切换视图。
- 宿主调用 `kind = "editor"` 的请求，以扩展 ID 作为 `command`。打开、内容变更、提交与关闭分别对应 `data.event` 的 `open`、`refresh`、`submit`、`close`。关闭时只发元数据。切换文件、关闭视图或插件失效时，未完成的响应失效。
- 插件通过 `Response.data.panel` 返回与工具窗口相同的行、表单字段及同插件命令 ID 列表。按钮提交在 `data.action` 传命令 ID，在 `data.panel` 传视图 ID 与 `values`。只有提交事件允许通过 `Response.data.editor.text` 返回完整文本。
- 用 `when = 'editor.view == "example.forms.card"'` 将操作限定在该视图，用 `enable_when = '!editor.readOnly'` 控制可写条件。界面显示按钮和宿主提交时都会核对条件。
- 写回前复核授权、插件代号、原文件、编辑器修订号及原文。原 NSH 编辑器始终保留，写回作为一次可撤销编辑进入原缓冲区。保存沿用现有文件写入与本地历史流程。

### 插件测试和变更面板

[结果面板](../crates/ui/src/store/tools/results.rs)按测试组或暂存状态展示结果。运行单个用例只更新原组内的同名行。用户开启保存时发现后，已授权的 Wasm 订阅在保存事件处理完毕时刷新当前报告。后台刷新不会选中面板。本机调试绑定使用用户指定的名称。版本控制结果只能跳转到工程文件列表中的路径，文件比较打开中间编辑区的 Git 差异视图。操作字段和例子见[本机工具](module-plugin.md#发现运行和调试单个测试)。

## 4. 语法高亮

主编辑器、分屏、本地历史与 Git 对比都通过 [SyntaxService](../crates/core/src/syntax.rs) 选择语法。内置解析器按文件路径匹配，即使语言服务器未启动，也能区分 TypeScript、TSX、JavaScript、JSX 等语法。插件语法使用 `plugin:<language.id>` 请求同一服务。只提供关键字的语言保留轻量逐行着色。

[捕获映射](../crates/ui/src/highlighter/captures.rs) 校验 UTF-8 字节边界，优先保留嵌套范围中更精确的捕获。主题的 `syntax` 可以设置 `function.method` 等具体作用域。匹配时先查完整作用域，再查逐级父作用域，最后回落到已有通用颜色键。主编辑器和分屏通过[主题颜色缓存](../crates/ui/src/highlighter/overlay.rs)复用后台的同一次解析结果。切换文件、修改内容或重载插件时，仅当语言、原文与注册表版本一致才采用结果。

内置文档的高亮上限为 2 MiB，插件文档为 512 KiB。主题自定义颜色最多覆盖 64 KiB 以内文档的 512 个区间，超出后仍使用常规语法颜色。

### 编辑器内的语法操作与插件标记

[编辑器标记](../crates/ui/src/plugins/annotations.rs)在主编辑器上使用 NSH 的行内块、行号栏和文本区间着色。输入后等待 90 毫秒再处理，只保留正在处理的一次和最新一次请求。源文件超过 512 KiB 时不请求标记。切换文件、打开插件编辑器或撤销授权后，原来的按钮和异步结果均失效。

- ArkTS、TypeScript、TSX、JavaScript、JSX 以及提供对应语法查询的插件语言可在右键菜单中选择包含光标的语法对象和缩进块，或从括号跳转到配对位置。语法查询返回 UTF-8 字节区间。可运行对象要求插件具有 `editor.read-document` 权限，只可调用同插件的命令。启动时复查命令面板的条件，传入 `line`、`column` 及从原文提取的 `data.name`。
- 可执行扩展点 `ui.editorAnnotations` 版本 1 需要 `editor.read-document`，通过 `config.extensions` 或 `config.filenames` 指定匹配的文件。宿主通过 `target` 和 `text` 传入文件名和当前缓冲区，支持返回至多 256 个 `data.annotations`。每项位置使用从零开始的行号和 UTF-16 列号。声明 `kind = "lens"` 时，`title` 是可见文本，声明同插件 `command` 后才可点击。`gutter` 标记行号栏，`decoration` 使用半开区间，需要 `end_line` 和 `end_column`。这两种标记均支持 `#rrggbb` 颜色。
- 支持通过 `targets` 为既有语言附加提供者。启停后刷新原生文件的语法与诊断。插件重命名仍需预览，内容修改先进入可撤销的内存缓冲区，由用户保存。工程索引和改写范围由语言服务再次验证。

## 5. 插件事件、授权和工具窗口

[事件适配器](../crates/ui/src/plugins/events.rs)向获准的 `ide.events` 订阅者串行发送工作区激活、文档打开与关闭、激活与失活、首次脏标记、文本变化、保存、构建开始和完成及调试状态变化。文档事件只传文件名。构建事件携带 `operation`，完成时另有 `success`。调试事件只携带 `state`。工作区关闭事件由宿主发出。设置页显示插件申请的具体读写范围和 HTTPS 主机。内置包支持全局启停。

工具窗口的 `config` 或命令响应 `data.panel` 可用 `tabs` 声明 1 至 8 个标签。各标签使用唯一字符串 `id` 和 `title`，可独立声明 `text`、`rows`、`fields` 和 `actions`。切换时保留各自的草稿。提交时只传当前标签的 `data.panel.tab`、窗口的 `data.panel.id` 和该标签的 `data.panel.values`。响应重排标签时仍按 ID 恢复原标签。

## 插件 API 1.6

通过代码菜单或主编辑器右键菜单选择适用的重构。申请预览时保留原始文档和授权代次，参数变化使旧结果失效。确认后按事务更新缓冲区，保留最多 20 批撤销记录及 16 MiB 历史预算。用户编辑相关文件会使旧历史失效。测试报告可筛选未完全覆盖的文件、导航或重跑。左侧提交面板可选择提供方，写操作分预览和确认两步。

## Git 双入口

| 入口 | 行为 |
| --- | --- |
| 左侧「提交」或 `⌘K` / `Ctrl+K` | 和项目树共用侧栏。按冲突、已暂存、工作区更改、未跟踪分组，目录可折叠。勾选文件进入暂存或取消暂存预览。提交消息支持多行，可选修改上次提交。 |
| 左侧工具条下方的 Git 或 `⌘9` / `Ctrl+9` | 全宽工具窗口。左列按本地、远程、标签划分，按 `/` 逐级折叠。点击叶子筛选历史。中列绘制父子连线与合并节点。右列展示所选提交的文件。 |
| 项目树和编辑器标签的 Git 子菜单 | 单文件提交、暂存、取消暂存、历史、工作区比较、逐行追溯及撤销。 |
| 中间编辑区 | 文件名打开差异，可切换并排和统一视图。多块差异默认展示完整补丁，可进入逐块审阅。 |
| 解决冲突 | 冲突列表可接受当前或传入版本，也可进入独立的[三栏窗口](../crates/ui/src/plugins/vcs/merge.rs)。左右只读，中间是可编辑结果。未解决块会禁用应用，取消时提示丢弃手动编辑。 |
| 无仓库或多仓库 | 底部「版本控制」提供初始化及刷新。打开或追加多个文件夹后共享仓库选择，按最深工作树匹配文件，提交草稿分仓库保存。 |
| 状态栏分支 | 快速切换、创建分支、同步和当前行作者开关。主编辑器和分屏支持绿色新增、蓝色修改、红色删除标记。 |

[提交控制器](../crates/ui/src/plugins/vcs.rs)通过 `ProjectService` 访问内置 Git，仅插件提供方走插件服务。确认按钮留在侧栏，关闭差异或返回列表不会执行变更。独立的[提交图](../crates/ui/src/plugins/vcs/graph.rs)保留选中提交，图钉固定比较基准，随后选择另一个提交查看两者间的变更。[筛选栏](../crates/ui/src/plugins/vcs/graph/filters.rs)提供分支、用户、日期、路径和合并类型。多仓库在路径下勾选范围，具体分支属于活动仓库。文本搜索支持区分大小写和正则表达式，在已加载的提交中匹配作者、提交说明、哈希与引用。搜索结果用独立图标标明提交和合并，避免把不相邻的命中项错误连线。单文件历史沿文件的可见修订连线，通过路径菜单可解除过滤。

[后台任务](../crates/ui/src/store/git.rs)合并连续磁盘事件，分别对主编辑器和分屏做 180 ms 防抖。光标移动只需查询已缓存的行作者。切换工程后废弃过期响应，并清空上个工程的草稿、筛选和冲突结果。

[Git 工作流对照](git-deveco-alignment.md)列出分支、提交、历史和冲突处理的功能差异。

## 原生子工程

[原生构建状态](../crates/ui/src/store/native.rs) 从项目文件列表识别三类清单。构建菜单和工具栏模块下拉菜单按相对路径列出子工程。后台任务通过独立通道发送日志和结果，复用构建面板、停止按钮及插件事件。离开工作区时取消任务并丢弃通道。编译错误与当前编辑器分析分开保存，Problems 点击后按文件和行列定位。

## 运行与调试配置

[配置窗口](../crates/ui/src/windows/configurations.rs) 使用独立对话框，左侧管理配置，右侧固定名称与页签，表单独立滚动。常规页选择模块、产品、目标、安装和启动方式，并在 Arkdown 构建区设置产物和模式。其余页签管理调试器、多包部署和诊断。应用提交草稿，确定提交并关闭，取消和 Esc 丢弃尚未应用的修改。

工具栏和系统菜单复用同一个活动配置。[执行状态](../crates/ui/src/store/execution.rs) 区分同步、依赖操作、构建、运行和调试启动。当前操作在原按钮位置显示进度，构建面板与状态栏同步显示进度文本。请求停止后仍占用任务槽，直到工作线程结束。连接调试器后，工具栏和调试面板根据会话快照切换暂停、继续与停止按钮，结束或出错后恢复调试入口。

包管理窗口的安装、更新、移除操作调用内置 ohpm-core，后台操作完成后刷新依赖与打开的未修改清单。

在调试器页选择 ArkTS、Native 或混合调试。也可以从「运行 → [附加调试器到进程](../crates/ui/src/windows/attach.rs)…」选择设备和调试类型，按进程名或 PID 筛选。默认优先显示与工程包名匹配的进程。勾选「显示所有进程」后可以选择其他应用，此时窗口提示检查源码和符号。附加会直接连接运行中的进程，跳过构建、安装和重新启动。

混合调试时，调试面板提供 ArkTS 和 Native 两个入口，并标记暂停状态。切换入口会更新线程、栈帧、变量与单步操作的目标。断点列表和控制台保留两套引擎的信息。

## 设备管理与 HiLog

设备管理窗口提供在线设备、模拟器和应用管理。在线设备页可无线连接、断开、开启无线调试与重启 HDC。点击右侧工具栏的「设备文件浏览器」或左侧下部的「屏幕镜像」可开合相应面板，也可从「视图」的工具窗口列表或「工具」菜单打开。两个面板可同时使用，与应用管理共享当前设备。打开镜像面板后需手动开始投屏。切换设备或隐藏镜像面板会停止投屏和录制。

- 文件浏览器支持输入绝对路径、普通视图与沙箱视图。点击目录展开，双击文件预览。右键可同步目录、复制路径、新建目录、上传、另存为或删除。
- 应用管理支持按包名搜索。强停、清除缓存、清除数据与卸载均需确认。投屏时可点击、拖动、返回和回到主屏幕，也可保存截图或录制 GIF。
- HiLog 以级别、关键字或正则表达式、Domain、Tag 组合筛选。Domain 与 Tag 支持以逗号分隔的多个值。启用「仅当前应用」后，面板定期重新匹配当前产品包名及其子进程。导出将筛选后的原始日志写入 `.log` 或 `.txt`。点击包含 `Index.ets:42:5` 等源码位置的日志行时，仅打开工作区内可唯一匹配的文件。

## ArkUI Inspector

[Inspector 面板](../crates/ui/src/panels/inspector.rs) 通过 `DeviceService::capture_ui_inspector` 异步抓取 `UiInspectorSnapshot`，在右侧辅助栏依次呈现设备截屏画布、可折叠组件树与属性/盒模型检查器：

- **截屏画布与叠加**：将 `UiInspectorSnapshot::screenshot_png` 编码为 data URI 交给 NSH `image` 渲染，按 `screen_width/screen_height` 与当前缩放（适应窗口、0.8×/1.25× 或当前缩放值）绘制节点矩形叠加层；选中节点使用主题主色高亮，其余可见节点使用警告色细边框，并用徽章显示画布像素尺寸。未捕获到截屏时在画布占位区显示说明。
- **画布 ↔ 组件树双向联动**：画布 `on_touch` 将点击位置换算回设备像素坐标，调用 `open_deveco_core::hit_test_ui_nodes` 选择最内层可见节点并自动展开其祖先；组件树点击节点后画布同步高亮并滚动到该节点。
- **折叠树与过滤**：有子节点的行显示折叠按钮（`inspector-toggle-*`），折叠隐藏后代；过滤输入框在检索类型、ID、文本与 bounds 时忽略折叠状态并保留匹配节点。
- **属性与盒模型**：属性检查器展示节点核心字段，以及由 `rect` 计算的 `x/y/width/height` 与从 `attributes` 读取的 margin/padding/背景/圆角/透明度，并列出全部原始属性。
- **定位源码**：节点属性栏的「定位源码」按钮通过 `ProjectService::search_workspace_text` 按 `text`、`id`、`widget_type` 查询工程内 `.ets` 文件（优先 `.id()` / `text()` 匹配及 `pages` 目录），命中后调用 `store::open_diagnostic_location` 打开并滚动到对应行，未命中时显示提示。

## ArkTS 调试交互

从运行菜单打开[断点窗口](../crates/ui/src/windows/breakpoints.rs)，或右键单击行号槽编辑对应位置。左侧可按文件折叠和整组启停断点，也可以单独切换异常断点，右侧编辑条件、正整数命中次数和含 `{表达式}` 的日志消息。点击完成后同步到当前会话。

[调试面板](../crates/ui/src/panels/debug.rs) 通过线程下拉框和调用栈选择求值上下文。暂停时可展开变量，双击值后修改并回车提交。Watch 按工程保存，每次暂停、切帧或写入后重算。鼠标悬浮在编辑器标识符上时，优先在暂停帧中查询值。

运行或调试 HAP 后可使用工具栏或运行菜单的「应用更改」。操作会先保存当前文件，其他文件仍有未保存的修改时提示先保存。切换部署目标、停止调试或开始新的部署后，旧目标的补丁入口失效。

## 新建模块与源文件

从「文件 → 新建」、工程树加号或右键「新建」进入[向导](../crates/ui/src/windows/scaffold/mod.rs)。模块向导可按名称、HAR、HSP 或 Feature 搜索。空白 Ability 在第二步选 Feature 或 Entry，第三步配置 Ability 名称和导出权限。库模板在第二步完成。页面和组件沿用所选 `ets` 子目录，显示预期文件路径。回车执行当前主操作，Esc 放弃草稿。

[状态同步](../crates/ui/src/store/scaffold.rs)在后台调用 `ProjectService`。创建后刷新文件树、资源、受影响的干净标签和模块信息，自动定位并打开源文件。主工程新增模块时追加运行配置并保留当前选择。附加目录中的向导写入对应工程，顶部运行配置仍归主工程。顶部产品菜单按模块过滤目标，勾选当前组合，切换后按所选产品检查 SDK。

### Database Inspector 与网络请求

在右侧选择「数据库检查器」，确认设备和应用后连接数据库。依次选择数据库和表可展开字段与类型，点击单元格可查看其内容。选择「新建查询」可打开多个独立 SQL 标签，在连接之前也可以先编写查询。结果支持 20、50、100 条分页。选择偏好设置文件可查看键、类型和值，编辑后用「保存到设备」确认，取消则丢弃草稿。

在底部 Profiler 的「网络」页选择调试包并开始录制请求，按网址、方法或状态筛选，点击瀑布图中的请求查看请求头、响应头和正文。界面最多保留最近 256 条记录。切换目标或离开网络页会释放诊断流。可见请求取决于[应用上报的诊断信息](module-profiler.md#应用请求分析)。

### 工程窗口与欢迎页

[工程窗口](../crates/ui/src/projects.rs)使用 NSH 的窗口列表和响应式上下文，每个 `WorkspaceId` 拥有独立的编辑器、工程树、调试会话、后台任务接收端和子窗口标识。菜单跟随当前工程窗口，切换到已打开的工程会聚焦原窗口。语言、主题、快捷键、设置和最近项目在应用内共享。打开第二个工程时可以选择「当前窗口」或「新窗口」。要恢复询问，请在「自定义」的「打开项目方式」中选择「每次询问」。

[最近项目](../crates/ui/src/welcome/recent.rs)支持按名称和路径检索。使用行尾菜单置顶、移至分组、移出分组或重新定位目录。置顶后项目只显示一次，取消置顶后恢复原分组。自定义页可以切换外观、编辑器字体与字号、快捷键预设。

在「学习」或文件菜单的「导入示例」中[浏览示例](../crates/ui/src/welcome/samples.rs)。按类别和关键词筛选，查看来源及 README，选择父目录后完成克隆。导入会直接打开示例所在的工程目录，不自动安装依赖或执行构建。
