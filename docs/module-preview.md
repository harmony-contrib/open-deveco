# 模块文档：`open-deveco-preview`（`crates/preview`）

- **路径**：[../crates/preview/](../crates/preview/)
- **定位**：实现 `PreviewService` Trait（`ArkPreviewService`，兼容旧类型别名 `PlaceholderPreviewService`，后端名 `preview-service(arkui-ast+rich)`），负责探测本地 OpenHarmony/HarmonyOS SDK 中的 `rich_previewer` / `lite_previewer` 工具链、维护预览会话生命周期与快照缓存，并将 ArkTS `.ets` 源码解析为结构化 `PreviewSnapshot` 组件树供 UI 层渲染预览画布。
- **关键依赖**：`open-deveco-core`、`log`（零额外第三方解析依赖）。

---

## 1. 文件结构

| 文件 | 职责 |
| :--- | :--- |
| [../crates/preview/src/lib.rs](../crates/preview/src/lib.rs) | `ArkPreviewService` 实现 `PreviewService`（`state` / `start_preview` / `stop_preview` / `render_snapshot`），提供 `detect_previewer` 多目录布局探测（覆盖 `ide/tools/previewer`、`toolchains/previewer`、`previewer/common/bin`、OpenHarmony/HMS 及多 API 版本子目录）与最近快照查询 |
| [../crates/preview/src/parser.rs](../crates/preview/src/parser.rs) | `parse_arkui_source` 声明式 ArkTS/ArkUI 语法解析器：提取 `@Entry` / `@Component` struct 名称、`@State` / `@Prop` / `@Link` / `@Watch` 等状态变量及其初始值，以及 `build()` 块中的组件树节点、嵌套深度与链式修饰符属性（`.fontSize` / `.fontColor` / `.width` / `.height` / `.backgroundColor` / `.padding` / `.margin` 等） |

---

## 2. 工作机制与容错设计

1. **零依赖结构化预览**：无论宿主机是否已安装 SDK `rich_previewer`，`render_snapshot` 均可直接从内存编辑缓冲（`source: Option<&str>`）或磁盘文件解析 `.ets` 组件树，正确跳过行注释/块注释、字符串/模板字面量内花括号及 `@Builder` 辅助块，并展开 `if` / `ForEach` 块中的 UI 节点。
2. **SDK Previewer 探测**：结合 `ToolchainSettings::sdk_path` 优先匹配 `rich_previewer`，未找到时回退探测 `lite_previewer`，并在 `PreviewSnapshot::rich_previewer_path` 与 `notes` 中回报探测状态。
3. **后续演进（`PLACEHOLDER-02` 深度补齐）**：
   - 参考 `ohosvscode/previewer-frontend` 协议托管 `rich_previewer` 子进程，建立真实离屏帧缓冲图像流与双向交互事件（点击/滚动）转发；
   - 支持保存后增量热重载（Hot Reload）与深色模式/字号缩放联动。

---

## 3. 独立测试验证

```bash
cargo test -p open-deveco-preview -j 1
```
