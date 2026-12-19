# ArkUI 预览器

[open-deveco-preview](../crates/preview/) 实现 [PreviewService](../crates/core/src/services.rs)。SDK 的编译器、预览器和运行库均来自使用者的本地安装。IDE 通过外部进程调用它们。

[鸿蒙宿主](module-harmonyos.md)通过 `ArkPreviewService::in_process()` 选择应用内解析模式。此模式保留结构化预览，即使配置了桌面 SDK，也不会启动外部预览器。

## 打开预览

打开 Stage 工程的 ArkTS 页面，在工作区右侧选择 Previewer。页面名旁的菜单可切换同一文件里的 `@Entry` 和多个 `@Preview` 目标。支持常量参数 `title`、`deviceType`、`width`、`height`、`dpi`、`colorMode` 和 `locale`。组件预览按结构体名加载。卡片根据模块中表单扩展的配置文件或 `WidgetCard.ets` 入口识别。

- 选择设备可切换手机、折叠态、展开态、平板、二合一和手表。设备上方可旋转屏幕，更多菜单中可设置语言、配色、字体与显示大小。字号通过显示密度调整，布局也会随之缩放。
- 画布支持点击、拖动和滚轮。点击输入框后可使用键盘。输入法支持取决于 SDK。切换至选取模式后，点击组件跳到源码，在编辑器中定位对应行可高亮组件。源码映射需要 SDK 提供调试行信息。
- LivePreview 开启时，保存源码或更改资源会触发构建。普通页面使用增量构建，服务卡片在切换源码时重新生成 `widgets.abc`，以免复用中断任务留下的空输出。运行时仅切换卡片画布尺寸时会复用已有构建产物。重载会重新创建运行时并重置页面状态。关闭 LivePreview 后可手动刷新。停止、收起面板或关闭工程会结束预览会话。
- Lite 入口为应用 `pages` 下的 JS 或 HML 文件，应用目录需要 `app.js` 和 `manifest.json`。Lite 使用手表画布，支持触控、表冠滚动和语言切换。

## 模块边界

| 入口 | 职责 |
| --- | --- |
| [lib.rs](../crates/preview/src/lib.rs) | 根据工具链的 `sdk_path` 和入口选择引擎。ArkTS 使用 `Previewer` 或 `rich_previewer`，Lite 使用 `Simulator` 或 `lite_previewer`。 |
| [parser.rs](../crates/preview/src/parser.rs) | 从源文本提取组件、状态变量、声明式节点和预览目标。没有匹配的引擎时提供结构化视图。 |
| [project.rs](../crates/preview/src/project.rs) | 解析模块、产品、路由和资源，通过工具链中的「Stage 预览」路径调用 Hvigor 的 `PreviewBuild` 或 SDK 的 Lite 构建工具。Stage 优先使用模块首个 target 绑定的首个产品。 |
| [session.rs](../crates/preview/src/session.rs) | 在后台管理编译、进程、命令通道、回环 WebSocket 和心跳。新请求替换旧任务。已收到帧的会话异常断开时，用原产物重新启动一次。 |
| [protocol.rs](../crates/preview/src/protocol.rs) | 校验并解码整帧 RGBA、JPEG 或 PNG，转换输入事件和组件位置。 |
| [previewer.rs](../crates/ui/src/panels/previewer.rs) | 通过 NSH 展示最新画面，处理焦点、选取、缩放、设备设置和结构视图。 |

Stage 构建产物位于模块的 `.preview` 缓存中。DevEco Studio 写入的监视模式配置会固定编译入口。构建期间暂时隔离这份生成文件，结束后恢复原件。若其他实例在此期间写入了新配置，保留新文件和原件备份。两个 IDE 同时编译同一模块仍会共用产物目录。

[工作区监听器](../crates/project/src/watcher.rs) 合并源码和资源变更，忽略构建产物、包缓存与版本控制目录。UI 通过 `reload_preview` 提交 [PreviewRequest](../crates/core/src/model/preview.rs)，通过 `poll_preview` 取走最新帧、组件范围、日志与错误。画布显示的位图可以降采样，`send_input` 和检查器始终使用原始屏幕像素坐标。

## 调试 ArkTS 页面

在支持调试的 SDK 中打开 Stage 工程，保存页面并在 `.ets` 的点击回调中设置断点。点击预览器工具栏的「预览器（调试）」，待画面就绪后触发回调，可在下方调试器查看调用栈与局部变量，使用单步、继续及运行到光标处。调试时切换调用栈不会自动换页。修改源码后重新启动调试，使源码映射与编译产物同步。

图像通道与调试通道各用一个本机端口。预览服务从模块配置解析主 Ability 和入口，在图像握手完成后附加 Ark CDP，并使用当前预览产物的 `sourceMaps.map` 定位源码。SDK 发出的初始化暂停由调试器继续执行，用户断点按脚本加载顺序绑定。停止、关闭或重新加载预览时一并释放调试会话。结构预览、卡片和轻量应用不提供此调试通道。
