# 模块文档：`open-deveco-profiler`（`crates/profiler`）

- **路径**：[../crates/profiler/](../crates/profiler/)
- **定位**：`ArkProfilerService` 通过 `DeviceService` 与 `DapService` 采集设备数据，提供无界面的离线分析、调用树、堆快照、帧与启动时间轴及 FaultLog 堆栈分析。
- **关键依赖**：`open-deveco-core`、`serde`、`serde_json`、`oxc_sourcemap`、`walkdir`、`regex`、`tempfile`、`log`、`json5`、`zip`、`flate2`。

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

### FaultLog 堆栈分析

[日志面板](../crates/ui/src/panels/faultlog.rs)与 Profiler 共用故障列表和分析结果。刷新后可按包名、进程或类型筛选，选中记录时再向设备请求全文。也可导入本地文本文件，或切到堆栈分析页粘贴文本。两个页签分别保留分析结果。可手动指定 Source Map、名称缓存及符号目录。故障信息保留原文，故障分析列出结构化栈帧。工程内的可定位帧可直接打开对应文件与行列。导出操作写出所选日志原文。

- [ArkTS 映射](../crates/profiler/src/faultlog/script.rs)读取构建目录中的 `sourcemap.json`、`sourceMaps.json`、`sourceMaps.map` 和 `nameCache.json`。日志行列从 1 开始，查表时转换为从 0 开始。仅使用同一生成行上的有效映射。符号优先取自 Source Map，名称缓存存在歧义时保留原符号。
- [Native 反解](../crates/profiler/src/faultlog/native.rs)将模块相对 PC 按库名分组，优先使用带调试信息的构建目录。通过外部 LLVM 工具批量解析，支持取消和超时。NDK 或 SDK 的 `llvm/bin` 优先于 PATH。
- 线下分析可指定与故障版本匹配的 Source Map 和符号目录，清除选择即可恢复自动查找。若多个工程文件同名，只有路径后缀能唯一定位时才启用跳转。缺少符号时可切回原文查看设备地址。

## 应用体检与图形分析

[AppAnalyzer](../crates/profiler/src/quality/) 使用活动运行配置的产品、应用包名和模块，检查已安装的应用。更换构建模式不会触发构建或部署。自动模式停止并重新启动所选应用，确认前台归属后在应用区域内向上滑动 1 至 5 次。手动模式要求目标已在前台，在 1 至 60 秒内分六次采集，适合由操作者自行切换页面。取消会停止后续输入并释放采集。只选择包合规时可离线运行。

| 分类 | 检查口径 |
| --- | --- |
| 体验与无障碍 | 对每次快照分别计数。用逻辑密度换算 48 vp 热区，检查同级可交互控件和文本重叠、边界裁剪、截断标记、无障碍标签、不透明文字与背景对比度低于 4.5，以及填充图片相对原始宽高比偏差超过 5%。设备密度不可读时可在设置中指定每 vp 的像素数。 |
| 性能 | 只读取目标 PID 主线程的同步 HiTrace 区间。自动模式从启动阶段起点计至首帧标记结束，缺失标记时取首个完整帧区间。按帧预算统计超时帧比例，取最长主线程区间。图片解码字节数、后台持锁时长依赖设备提供相应字段。 |
| 稳定性 | 对照开始、结束两次 FaultLog 文件清单，仅统计目标包新增的 JS 崩溃、原生崩溃及冻屏。任一新增事件判为不通过。PSS 增长反映采样期间变化，判断泄漏还需结合堆快照。 |
| 包合规与隐私 | 静态读取模块发布混淆开关、调试标记与声明使用场景却未填写原因的权限。选择 HAP 后校验包名和模块名，再读取包大小、资源目录压缩方式和清单。 |

可设置通过和警告上限。测量值在上限内分别计 100 或 50 分，超过警告上限计 0 分。体验检查按每项问题数计分，0 个通过，1 个警告，更多则不通过。总分为可用检查项的平均值取整。缺少证据的项显示无数据，排除在计分之外，同时阻止报告判定为全部通过。JSON 中的 `outcome` 为总体结论，自动门禁应检查该字段，避免仅依赖分数。截图和布局原文留在内存，不进入导出报告。

图形分析在前台应用采集一次 RenderService 节点树与相邻设备截屏。以节点 ID 高位中的进程号筛选，按绝对绘制矩形和遍历顺序展示步骤。过度绘制使用最长边最多 96 格的网格统计当前步骤之前及当前步骤覆盖的区域，按 1、2、3、4 次及以上着色。未提供节点耗时、纹理和帧缓冲字节数时显示横线。缺少目标绘制树时明确标出按布局估算。区域叠加用于定位重叠，无法替代 GPU 片元计数或底层命令重放。

## 3. 独立测试验证

```bash
cargo test -p open-deveco-profiler
```

## 应用请求分析

[请求分析器](../crates/profiler/src/network.rs)经设备服务为所选调试包的主进程建立独立 HiLog 流。它解析应用已经输出的单行 HTTP 或 HTTPS 诊断记录，不更改设备代理、证书或 TLS 配置。设备吞吐量监控与应用请求录制分别启停。

事件使用 JSON 字段 `url`、`method`、`status`、`durationMs` 和可选的 `startTime`（毫秒）。缺少开始时间时从 HiLog 时间和耗时推算。请求与响应详情可以通过 `requestHeaders`、`requestBody`、`responseHeaders`、`responseBody` 传入，也可以使用嵌套的 `request` 和 `response` 对象。应用应在生成日志前移除敏感数据。解析器额外隐藏常见认证字段，无法恢复已被系统隐藏、截断或未上报的内容。

## 运维分析

线上故障通过 `ProfilerService::symbolicate_cloud_fault` 复用 [FaultLog 反解](../crates/profiler/src/faultlog.rs)。报告保留服务端的时间、类型、标题与原始堆栈。可选择 `build/releases/<batch>/<product>/<module>` 中的 `sourceMaps.map` 和同目录的 `nameCache.json`。映射目录及文件必须位于当前工程且不经过符号链接。仅经校验的工程内源码位置可以跳转。不同发布版本的行列位置可能不同，应按对应批次、产品和模块选择映射。
