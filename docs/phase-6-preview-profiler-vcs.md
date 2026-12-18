# Phase 6：预览器、UI 检查器、Profiler、工作区检索与 VCS

- **状态**：已完成
- **主要 Crate**：`crates/preview`、`crates/profiler`、`crates/device`、`crates/project`、`crates/core`、`crates/ui`、`crates/desktop`、`locales/*.yaml`

---

## 1. 链路概览

Phase 6 将右侧辅助分析面板、左侧全文检索、独立工具窗口及欢迎页/编辑器弹窗全部接入真实后端服务，补齐 DevEco 差异化工具链与日常工程管理闭环：

```text
编辑器保存 / 切换标签 ──► PreviewService::render_snapshot (crates/preview)
   ├─► ArkUI 声明式解析器 (@Entry/@Component/@State/build()) ──► Previewer 面板（Phone / Foldable / Tablet 画布）
   └─► ProjectService::save_local_history (SQLite local_history) ──► 标签右键本地历史 Diff 对比与恢复

右侧辅助栏 (Inspector) 与底部工具窗口 (Profiler)
   ├─► DeviceService::capture_ui_inspector (hdc uitest dumpLayout + snapshot_display) ──► Inspector 截屏叠加、组件树、盒模型与源码定位
   ├─► DeviceService::pull_fault_logs (/data/log/faultlog/faultlogger) ──► Profiler FaultLog 摘要列表
   └─► ProfilerService::start_capture / stop_capture / parse_cpuprofile ──► CPU 热点占比条与本地 .cpuprofile 导入

左侧检索 & 版本控制 & 工程管理 (crates/project + crates/ui)
   ├─► ProjectService::search_workspace ──► Search 面板分组检索与定位
   ├─► preview_workspace_replace / replace_workspace_text ──► 确认替换与本地历史
   ├─► resource_catalog / upsert_resource / resource_thumbnail ──► 资源限定符对照、编辑与预览
   ├─► ProjectService::git_{branch,clone,vcs,line_changes}
   │      └──► 状态栏分支菜单 + 左侧提交树 + 底部 Git 图与分支树 + 编辑区 Diff + 独立合并窗口 + 欢迎页克隆
   ├─► ProjectService::create_project (5 套工程模板) ──► 欢迎页 / 菜单新建项目弹窗
   ├─► ProjectService::update_ohpm_dependency_scoped + ohpm.custom_host ──► 独立 OHPM 工具窗口
   └─► 工具链独立设置窗口 ──► 原生 OpenDialog 目录/文件选择 + 实时路径状态校验徽章
```

---

## 2. 关键实现细节

1. **核心抽象与 DTO 扩展（[../crates/core/](../crates/core/)）**：
   - `model/`（`project.rs` / `device.rs` / `event.rs`）新增 `OhpmDepScope`、`ProjectTemplateKind`、`NewProjectConfig`、`WorkspaceSearchMatch`、`LocalHistoryEntry`、`GitCommitEntry`、`UiInspectorNode`、`FaultLogSummary`、`PreviewNode`、`PreviewSnapshot`、`ProfileHotspot`、`ProfileReport`；`OhpmModuleDeps` 扩展 `dev_dependencies` 与 `dynamic_dependencies`。
   - `services.rs` 扩展 `ProjectService`（分作用域 OHPM 依赖、私服地址持久化、最近项目删除、多模板创建、全文检索、本地历史、Git 全套接口）、`DeviceService`（`dump_ui_layout`、`pull_fault_logs`）、`PreviewService`（`render_snapshot`）与 `ProfilerService`（`latest_report`、`parse_cpuprofile`）。
2. **ArkUI 结构化预览与 SDK 探测（[../crates/preview/](../crates/preview/)）**：
   - 落地 `ArkPreviewService`（保留 `PlaceholderPreviewService` 兼容别名）与零依赖声明式解析器 `parser.rs`，解析 `@Entry`/`@Component`、`@State`/`@Prop`/`@Link`/`@Watch` 与 `build()` 节点树及链式修饰符。
   - `detect_previewer` 覆盖 OpenHarmony/HMS 与多 API 版本目录布局探测 `rich_previewer` / `lite_previewer`。
3. **UI 布局检查与设备 FaultLog 拉取（[../crates/device/](../crates/device/)）**：
   - `inspector.rs` 通过 `hdc shell uitest dumpLayout -p /data/local/tmp/opendeveco_layout.json` 抓取并经自研迭代栈式 JSON 解析器（防超深嵌套栈溢出）输出 `Vec<UiInspectorNode>`，同时通过 `hdc shell snapshot_display` + `hdc file recv` 拉取截屏并编码为 PNG 组装 `UiInspectorSnapshot`；`UiRect::parse` 与 `hit_test_ui_nodes` 提供 bounds 解析和画布点击命中。
   - 通过 `hdc shell ls -1t /data/log/faultlog/faultlogger` + `head -n 40` 拉取并摘要化 `jscrash` / `cppcrash` / `appfreeze` / `syswarning`。
4. **Profiler 热点聚合与 FaultLog 摘要（[../crates/profiler/](../crates/profiler/)）**：
   - 引入 `serde_json` 落地 `ArkProfilerService`（保留 `PlaceholderProfilerService` 兼容别名），支持 CPU/Heap/Trace 采集状态机、`cpuprofile.rs` 解析标准 V8/ArkCompiler `.cpuprofile`（含 CDP 包装格式与递归去重统计）及 `faultlog.rs` 故障文本解析。
5. **工程模板、全文检索、本地历史、Git 与分作用域 OHPM（[../crates/project/](../crates/project/)）**：
   - `scanner/` 新增 `templates.rs`（5 套工程模板脚手架：`EmptyAbility`、`AtomicService`、`NativeCpp`、`RustNative`、`CangjieInterop`）与 `search.rs`（工作区全文检索，自动跳过缓存目录、符号链接与二进制文件）。
   - `db.rs` 新增 `local_history` 表（单文件滚动保留 50 条）、`ohpm.custom_host` 持久化与 `remove_recent_project`。
   - `ohpm.rs` 支持 `dependencies` / `devDependencies` / `dynamicDependencies` 分作用域读写。
   - `git.rs` 以独立 CLI 封装实现带超时控制、防参数注入与工作区边界校验的分支查询、克隆、单文件历史、Diff、提交内容查看与回滚。
6. **模块化 UI 装配、独立工具窗口与桌面入口（[../crates/ui/](../crates/ui/) & [../crates/desktop/](../crates/desktop/)）**：
   - `crates/desktop/src/main.rs` 切换装配 `ArkPreviewService` 与 `ArkProfilerService`（`--headless` 验证全部 12 个后端服务）。
   - `crates/ui` 将 Previewer / Inspector / Profiler / Search 落地到 `panels/`，在 `windows/ohpm.rs` 合并分作用域管理与手动添加/过滤/分页能力，在 `windows/settings.rs` 集成原生路径选择与实时校验，并在 `modals/` 挂载新建项目、克隆仓库、本地历史对比。Git 见[工作流](module-project.md#git-工作流)，同时在状态栏接入 Git 分支、光标位置与诊断计数并同步 4 国语言 YAML 词条。

---

## 3. 独立测试验证

```bash
cargo test -p open-deveco-core -j 1
cargo test -p open-deveco-preview -j 1
cargo test -p open-deveco-profiler -j 1
cargo test -p open-deveco-device -j 1
cargo test -p open-deveco-project -j 1
cargo test -p open-deveco-ui -j 1 -- --test-threads=1
cargo test -p open-deveco-desktop -j 1
```
