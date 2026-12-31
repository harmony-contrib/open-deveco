# ArkUI 预览器

[open-deveco-preview](../crates/preview/) 实现 [PreviewService](../crates/core/src/services.rs)。SDK 的编译器、预览器和运行库均来自使用者的本地安装。IDE 通过外部进程调用它们。

[鸿蒙宿主](module-harmonyos.md)通过 `ArkPreviewService::in_process()` 选择应用内解析模式。此模式保留结构化预览，即使配置了桌面 SDK，也不会启动外部预览器。

## 打开预览

打开 Stage 工程的 ArkTS 页面，在工作区右侧选择 Previewer。页面名旁的菜单可切换同一文件里的 `@Entry` 和多个 `@Preview` 目标。支持常量参数 `title`、`deviceType`、`width`、`height`、`dpi`、`colorMode` 和 `locale`。组件预览按结构体名加载。卡片根据模块中表单扩展的配置文件或 `WidgetCard.ets` 入口识别。

画布支持点击、拖动和滚轮。点击输入框后可使用键盘，输入法能力取决于 SDK。打开组件树或检查器后，保留实际渲染画面。检查器中点选画面、树节点或对应源码，可联动查看选中组件的边界与运行时属性。没有源码映射的节点仍可检查属性。只有缺失 SDK 或预览启动失败时才以结构图代替实际画面。工具栏支持将当前设备的 SDK 原始帧另存为 PNG，并直接打开 PreviewerLog。

## 设备配置

点击工具栏的「配置」，开启「多配置预览」。手机、展开的折叠屏和平板会同时显示。通过「可用配置」添加设备，或从「运行中的配置」移出设备。Stage 预览最多同时运行四个独立视口。创建与内置设备尺寸相同的自定义配置，可分别比较深浅色、横竖屏或不同语言。设备上方的旋转按钮和更多菜单仅作用于当前设备。启用「同步操作多台设备」后，触摸、滚动和键盘输入会分发给其他运行中的设备，坐标与滚动距离按各自屏幕尺寸换算。设备配置中可选择方形手表、电视和车机。选择阿拉伯语、希伯来语或波斯语时，由 SDK 决定从右到左的排版。单设备模式下，在折叠、半折叠和展开配置之间切换会保留字号、配色、语言和方向。支持 `FoldStatus` 的引擎可在当前运行时切换屏幕尺寸。

「新建配置」可以保存设备类型、分辨率、DPI、语言、配色和圆角半径。宽高取 20–3000 个物理像素，DPI 取 120–640，圆角半径最多为短边的一半。编辑字段或切换设备类型时立即更新校验，修正后清除旧的校验提示。自定义配置保存在当前工程的本地设置中，可在列表中编辑和删除；保存失败时保留当前表单草稿并直接显示失败原因，可重试保存。

「设备设置」中的字体大小支持 85%–200%。预览器优先尝试 SDK 的 `FontScale` 命令。引擎不支持该命令时，Stage 页面可通过组件局部更新调整数值字号、`fp` 字号和检查器提供的默认字号。依赖资源或表达式计算的字号可能无法调整。缩放保持设备 DPI 和 `vp` 宽度不变。

Lite 入口为应用 `pages` 下的 JS 或 HML 文件，应用目录需要 `app.js` 和 `manifest.json`。Lite 使用单个手表画布，支持触控、表冠滚动和语言切换。

## LivePreview

开启 LivePreview 后保存页面，所有视口共用一次增量构建。对于 SDK 提供源码映射和 TypeScript 编译缓存的 Stage 页面，IDE 比较 `build()` 中的组件树，调用 SDK 编译器生成变更子树的字节码，再按各视口中的实际组件标识通过 `MemoryRefresh` 发送。未替换的输入框和滚动容器保留状态，页面的 `@State` 仍在原运行时中。

服务卡片在切换源码时重新生成 `widgets.abc`，避免复用中断任务留下的空输出。仅切换卡片画布尺寸时会复用已有构建产物。

在分支和循环逻辑不变时，支持多组件、`@Builder`、`@Preview` 及跨文件组件的局部更新。同一源码映射对应多个可见实例时逐个更新。调试暂停时保存的修改推迟到恢复后处理。若资源、依赖或控制流发生变化，变更依赖局部闭包变量，缺少缓存和源映射，或 SDK 拒绝局部更新，预览器用新产物重启。重启会重置运行时状态。关闭 LivePreview 后可手动重新加载。停止、收起面板或关闭工程会结束预览会话。

## API Mock 和日志

在模块的 `src/mock/mock-config.json5` 中配置预览专用实现。例如：

```json5
{
  'libentry.so': { source: 'src/mock/entry.mock.ets' },
  '@ohos.example': { source: 'src/mock/example.mock.ets' }
}
```

`source` 相对模块根目录。实现文件需提供被导入的成员和默认导出。预览构建由 Hvigor 根据 SDK 支持的模块名解析 Native、`@ohos.*` 和 `@kit.*` 映射。预览器会检查文件路径和生成的绑定表。若 SDK 将 `@kit.*` 的具名导入转换为底层模块，预览器按源码和编译缓存的局部绑定名补齐运行时映射，并保留 SDK 已生成的显式映射。若底层模块使用默认导出，Mock 文件也需提供相应默认导出。

在预览器「选项」中选择「生成 API Mock 桩代码」。从当前页面沿模块内的相对导入查找 `lib*.so`、`@ohos.*` 和 `@kit.*` 依赖。该操作补充缺失的映射和 `.mock.ets` 文件，保留已有映射、注释和实现。生成的基础返回值仅供起步，需要按应用实际接口补充行为。

底部「PreviewerLog」是独立的工具窗口，可从底部工具条、视图菜单或 `Alt+8` 打开。日志、失败原因和重试目标保存在工程会话中，收起 Previewer 或切换右侧工具不会丢失。非模块文件、SDK 不可用、预览编译失败和运行异常分别显示具体原因；编译失败优先展示构建输出中的真实错误行。日志与错误详情中的源码路径和堆栈位置可点击跳转。工具栏提供复制、重试、打开出错文件、打开 SDK 设置，以及过滤系统日志、普通或正则搜索、自动换行、滚动到底部和清除；不可用的操作保持禁用。日志中的异常堆栈按异常与视口分别归组，点击可定位的源码帧会打开对应文件的行列；工具栏和右键菜单提供「上移堆栈跟踪」「下移堆栈跟踪」（`Ctrl+Alt+↑/↓`），在上一帧与下一帧间跳转，当前帧处于边界或选中行不可定位时对应方向禁用。筛选、过滤或清除日志会同步更新可用状态，搜索框聚焦时按 `Esc` 清空查询并返回日志，日志聚焦时 `Esc` 先清除选中帧，再收起日志并返回预览。

## 模块边界

| 入口 | 职责 |
| --- | --- |
| [lib.rs](../crates/preview/src/lib.rs) | 根据工具链的 `sdk_path` 和入口选择引擎。ArkTS 使用 `Previewer` 或 `rich_previewer`，Lite 使用 `Simulator` 或 `lite_previewer`。 |
| [parser.rs](../crates/preview/src/parser.rs) | 从源文本提取组件、状态变量、声明式节点和预览目标。没有匹配的引擎时提供结构化视图。 |
| [project.rs](../crates/preview/src/project.rs) | 解析模块、产品、路由和资源，通过工具链中的「Stage 预览」路径调用 Hvigor 的 `PreviewBuild` 或 SDK 的 Lite 构建工具。Stage 跟随当前产品和模块目标，未选择时按模块绑定推断。 |
| [session.rs](../crates/preview/src/session.rs) | 在后台管理编译、进程、命令通道、回环 WebSocket 和心跳。新请求替换旧任务。已收到帧的会话异常断开时，用原产物重新启动一次。 |
| [quick.rs](../crates/preview/src/quick.rs) 和 [quick.cjs](../crates/preview/src/quick.cjs) | 通过外部 Node 和 SDK 的 TypeScript 解析器与 `es2abc` 生成局部更新。在宿主中只解析页面源码。 |
| [mock.rs](../crates/preview/src/mock.rs) | 校验 Mock 路径和构建产物，为 Native 和系统 API 导入生成桩代码。 |
| [protocol.rs](../crates/preview/src/protocol.rs) | 校验并解码整帧 RGBA、JPEG 或 PNG，转换输入事件和组件位置。 |
| [previewer.rs](../crates/ui/src/panels/previewer.rs) | 通过 NSH 展示最新画面，处理焦点、选取、缩放、设备设置和结构视图。Previewer 卸载时日志与失败状态保留在 [store/preview.rs](../crates/ui/src/store/preview.rs)。 |

Stage 构建产物位于模块的 `.preview` 缓存中。DevEco Studio 写入的监视模式配置会固定编译入口。构建期间暂时隔离这份生成文件，结束后恢复原件。若其他实例在此期间写入了新配置，保留新文件和原件备份。两个 IDE 同时编译同一模块仍会共用产物目录。

[工作区监听器](../crates/project/src/watcher.rs) 合并源码和资源变更，忽略构建产物、包缓存与版本控制目录。UI 通过 `reload_profiles` 提交 [PreviewRequest](../crates/core/src/model/preview.rs)，通过 `poll_profile` 取走各视口的最新帧、组件范围、日志与错误。画布显示的位图可以降采样，`send_profile_input` 和检查器始终使用原始屏幕像素坐标。

[工作区监听器](../crates/project/src/watcher.rs) 合并源码和资源变更，忽略构建产物、包缓存与版本控制目录。UI 通过 `reload_preview` 提交 [PreviewRequest](../crates/core/src/model/preview.rs)，通过 `poll_preview` 取走最新帧、组件范围、日志与错误。画布显示的位图可以降采样，`send_input` 和检查器始终使用原始屏幕像素坐标。

## 调试 ArkTS 页面

在支持调试的 SDK 中打开 Stage 工程，保存页面并在 `.ets` 的点击回调中设置断点。点击预览器工具栏的「预览器（调试）」，待画面就绪后触发回调，可在下方调试器查看调用栈与局部变量，使用单步、继续及运行到光标处。调试时切换调用栈不会自动换页。修改源码后重新启动调试，使源码映射与编译产物同步。

图像通道与调试通道各用一个本机端口。预览服务从模块配置解析主 Ability 和入口，在图像握手完成后附加 Ark CDP，并使用当前预览产物的 `sourceMaps.map` 定位源码。SDK 发出的初始化暂停由调试器继续执行，用户断点按脚本加载顺序绑定。停止、关闭或重新加载预览时一并释放调试会话。结构预览、卡片和轻量应用不提供此调试通道。

## 编辑器快速启动

ArkUI 源码中的 `@Entry` / `@Preview` 行号栏图标调用 `store::preview::request_target` 打开预览器，在解析出的 `PreviewTarget` 列表中选择匹配组件与标题的目标并重新加载预览。请求保留一次性序号，切换文件或关闭预览器后不会复用过期目标。
