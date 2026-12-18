# 模块文档：`open-deveco-profiler`（`crates/profiler`）

- **路径**：[../crates/profiler/](../crates/profiler/)
- **定位**：`ArkProfilerService` 通过 `DeviceService` 与 `DapService` 采集设备数据，提供无界面的离线分析、调用树、堆快照、帧与启动时间轴及 FaultLog 摘要。
- **关键依赖**：`open-deveco-core`、`serde`、`serde_json`、`log`。

## 1. 采集与导入

点击左侧工具条下半部的 **Profiler** 可打开或隐藏底部工具窗口。双击标题栏或点击最大化按钮可在停靠和最大化之间切换。会话区与主工具栏共用设备选择，报告区按可用宽度绘制图表。放大图表后可横向滚动，点击倍率可恢复原始比例。

在会话区选择在线设备和应用或进程，选择场景并开始录制。实时监控菜单可直接开始内存或网络采集，助手页提供采集和导入提示。依赖运行进程的场景默认使用当前产品的包名，也可以输入其他包名。录制期间切换主工具栏设备不会更换采集目标。停止后显示报告，丢弃会断开连接并清理本次采集资源。

| 场景 | 数据源和使用方式 |
| --- | --- |
| CPU | 运行可调试的 ArkTS 应用。独占 Ark 调试连接，开始前先结束同一进程的调试会话。通过 CDP `Profiler.start` / `Profiler.stop` 采集。 |
| 原生 CPU | 设备端 `hiperf` 对目标 PID 以 100 Hz 采样，记录帧指针调用栈后输出 JSON。毫秒值由线程采样次数与事件权重估算，多线程的累计 CPU 时间可能大于墙钟耗时。 |
| 内存、网络 | 分别从 `hidumper --mem <pid>` 读取进程 PSS（MiB，只有表头时从 `/proc/<pid>/smaps_rollup` 获取 `Pss:`），从 `/proc/net/dev` 相邻计数器读取整机非回环接口的收发总速率（KiB/s）。每秒采集，保留最近 3600 个点。 |
| Heap | 从 CDP `HeapProfiler.takeHeapSnapshot` 接收分块快照。连续抓取或导入两份快照可按类查看对象数、自身大小和保留大小的增减。 |
| 帧分析、应用启动、Trace | 采集设备端 `hitrace` 文本。帧分析按运行中进程过滤。冷启动前先开始录制，再在设备上启动应用，首帧出现后停止。启动与 Trace 提取设备范围的事件，避免重启应用时丢失跨进程阶段。 |

离线分析可导入 `.cpuprofile`、`.heapsnapshot`、HiPerf JSON 和 HiTrace 文本（`.ftrace`、`.trace`、`.txt`）。单个导入文件与 CDP 堆快照上限均为 256 MiB。设备端工具及其访问权限由系统镜像提供。未提供采集服务的 `ArkProfilerService::new()` 支持离线导入或通过 `ingest_cpuprofile` 注入 CPU 数据，不生成空的计时报告。

## 2. 分层与统计语义

- [采集会话](../crates/profiler/src/capture.rs) 由桌面宿主通过 `ArkProfilerService::with_sources` 装配。[设备适配](../crates/device/src/acquisition.rs) 管理 HDC 命令、独立临时文件与回收，[调试适配](../crates/dap/src/cdp_bridge.rs) 处理 CDP 请求和快照分块。[NSH 面板](../crates/ui/src/panels/profiler/analysis.rs) 通过服务异步录制、导入、对比和展示报告。
- [CPU 分析](../crates/profiler/src/cpuprofile.rs) 按 `timeDeltas` 累计样本自身耗时，缺少样本时使用 `hitCount`。后序遍历计算调用点总耗时。同名同模块的递归调用仅由最外层计入函数总耗时。火焰图按总耗时分配宽度，悬浮查看耗时和占比，单击已索引的工程源码跳转。调用树和自底向上视图可展开调用关系并搜索函数。
- [堆分析](../crates/profiler/src/heap.rs) 读取快照元数据声明的字段布局，忽略弱引用，用直接支配树计算保留大小。同类嵌套对象的保留大小只计一次，不同类之间的保留大小可能重叠。支配树从根对象展开，按保留大小排序。两次快照的增长是排查线索，不能单独证明内存泄漏。
- [时间轴](../crates/profiler/src/timeline.rs) 按线程配对同步跨度，按进程、名称及 cookie 配对异步跨度，提取 VSync、RenderFrame 和启动标记。图表可缩放，按 60 / 120 Hz 对超过 16.6 / 8.3 ms 的耗时标红。
- [FaultLog 摘要](../crates/profiler/src/faultlog.rs) 提取设备崩溃、冻屏日志的类型、时间、进程、异常原因与原文节选。

## 3. 独立测试验证

```bash
cargo test -p open-deveco-profiler -j 1
```
