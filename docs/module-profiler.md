# 模块文档：`open-deveco-profiler`（`crates/profiler`）

- **路径**：[../crates/profiler/](../crates/profiler/)
- **定位**：`ArkProfilerService` 通过 `DeviceService` 与 `DapService` 采集设备数据，提供无界面的离线分析、调用树、堆快照、帧与启动时间轴及 FaultLog 堆栈分析。
- **关键依赖**：`open-deveco-core`、`serde`、`serde_json`、`oxc_sourcemap`、`walkdir`、`regex`、`tempfile`、`log`、`json5`、`zip`、`flate2`。

## 1. 采集与导入

点击左侧工具条下半部的 **Profiler** 可打开或隐藏底部工具窗口。双击标题栏或点击最大化按钮可在停靠和最大化之间切换。会话区与主工具栏共用设备选择，报告区按可用宽度绘制图表。放大图表后可横向滚动，点击倍率可恢复原始比例。

在会话区选择在线设备和应用或进程，选择场景并开始录制。实时监控和一个洞察场景可同时录制。会话列表可切回最近的分析，堆快照另有对比标记。依赖运行进程的场景默认使用当前产品的包名，也可以输入其他包名。录制期间切换主工具栏设备不会更换采集目标。停止后显示报告，丢弃会断开连接并清理本次采集资源。

| 场景 | 数据源和使用方式 |
| --- | --- |
| CPU | 运行可调试的 ArkTS 应用。独占 Ark 调试连接，开始前先结束同一进程的调试会话。通过 CDP `Profiler.start` / `Profiler.stop` 采集。 |
| 原生 CPU | 设备端 `hiperf` 对目标 PID 以 100 Hz 采样，可选择帧指针或 DWARF 解栈，输出 HiPerf JSON。毫秒值由线程采样次数与事件权重估算，多线程的累计 CPU 时间可能大于墙钟耗时。 |
| 内存、网络 | 分别从 `hidumper --mem <pid>` 读取进程 PSS（MiB，只有表头时从 `/proc/<pid>/smaps_rollup` 获取 `Pss:`），从 `hidumper --net <pid>` 的收发字节增量计算所选应用的双向流量（KiB/s）。每秒采集，保留最近 3600 个点。 |
| 实时监控 | 采集前后核对包名及 PID。CPU、PSS、ArkTS 堆、原生堆、帧率、整机放电功率和应用流量共享横轴。帧率来自设备 SmartPerf。充电、流量计数器重置或遥测缺失时相应数据留空。拖选区间后选择「创建会话」保存所选样本。 |
| 内存分配 | ArkTS 使用 CDP `HeapProfiler.startSampling` 和 `stopSampling` 获取分配采样树，按调用栈显示字节数。原生分配要求设备支持 `hiprofiler_cmd` 的 `nativehook` 插件。它为所选进程记录 10 秒，按分配或映射的调用链汇总。 |
| Heap | 从 CDP `HeapProfiler.takeHeapSnapshot` 接收分块快照。连续抓取或导入两份快照可按类查看对象数、自身大小和保留大小的增减。 |
| 帧分析、应用启动、Trace | 采集设备端 `hitrace` 文本。帧分析按运行中进程过滤。冷启动前先开始录制，再在设备上启动应用，首帧出现后停止。启动与 Trace 提取设备范围的事件，避免重启应用时丢失跨进程阶段。 |

跟踪与 CPU 场景针对同一个应用同时启动 HiTrace 与 HiPerf。泳道按 PID、TID 及调用深度分组。只有事件标明相同 VSync ID 时才并列显示应用和 RenderService 的超时跨度。CPU 视图可在工程内查找 Source Map、ArkGuard `nameCache.json` 以及符号库，也可以手动选择。原生反解依赖采样器提供模块相对地址和匹配的主机端 LLVM 工具。

[会话归档](../crates/profiler/src/archive.rs)保留原始采样数据，可通过「导出」单独保存或封装为 `.insight` ZIP。导出前请检查应用数据是否敏感。归档元数据使用带版本的 `open-deveco.json`。兼容导入可识别归档内独立的 CPU、堆或 Trace 文件，无法解释的专有容器会报错。二进制 `.htrace` 使用 DevEco 自带的外部 `trace_streamer`。可通过 `OPEN_DEVECO_TRACE_STREAMER` 指定可执行文件绝对路径。Perfetto 的 `.pftrace`、`.perfetto-trace` 或二进制 `.trace` 需要支持 `export sqlite` 的 `trace_processor_shell`，可通过 `OPEN_DEVECO_TRACE_PROCESSOR` 指定。转换超时为 90 秒，临时数据库上限为 1 GiB。

离线分析可导入 `.cpuprofile`、`.heapsnapshot`、HiPerf JSON 和 HiTrace 文本（`.ftrace`、`.trace`、`.txt`）。这些文件与 CDP 堆快照的单份上限为 256 MiB。设备端工具及其访问权限由系统镜像提供。未提供采集服务的 `ArkProfilerService::new()` 支持离线导入或通过 `ingest_cpuprofile` 注入 CPU 数据，不生成空的计时报告。

## 2. 分层与统计语义

- [采集会话](../crates/profiler/src/capture.rs) 由桌面宿主通过 `ArkProfilerService::with_sources` 装配。[设备适配](../crates/device/src/acquisition.rs) 管理 HDC 命令、独立临时文件与回收，[调试适配](../crates/dap/src/cdp_bridge.rs) 处理 CDP 请求和快照分块。[NSH 面板](../crates/ui/src/panels/profiler/analysis.rs) 通过服务异步录制、导入、对比和展示报告。
- [CPU 分析](../crates/profiler/src/cpuprofile.rs) 按 `timeDeltas` 累计样本自身耗时，缺少样本时使用 `hitCount`。后序遍历计算调用点总耗时。同名同模块的递归调用仅由最外层计入函数总耗时。火焰图按总耗时分配宽度，悬浮查看耗时和占比，单击已索引的工程源码跳转。调用树和自底向上视图可展开调用关系并搜索函数，右键可聚焦火焰图、复制调用栈、按模块过滤或请求 AI 优化；时间轴与 Trace 选区可携带时间窗跳转并按 Trace 符号过滤调用树。
- [堆分析](../crates/profiler/src/heap.rs) 读取快照元数据声明的字段布局，忽略弱引用，用直接支配树计算保留大小。同类嵌套对象的保留大小只计一次，不同类之间的保留大小可能重叠。支配树从根对象展开，按保留大小排序。两次快照的增长是排查线索，不能单独证明内存泄漏。详情检查维护 Back/Forward 与历史面包屑，最短路径视图按强引用入边执行多分支 BFS，类/实例菜单可复制路径或切到支配树。
- [时间轴](../crates/profiler/src/timeline.rs) 按线程配对同步跨度，按进程、名称及 cookie 配对异步跨度，提取 VSync、RenderFrame 和启动标记。图表可缩放，按 60 / 120 Hz 对超过 16.6 / 8.3 ms 的耗时标红。
- [FaultLog 摘要](../crates/profiler/src/faultlog.rs) 提取设备崩溃、冻屏日志的类型、时间、进程、异常原因与原文节选。

### FaultLog 堆栈分析

[日志面板](../crates/ui/src/panels/faultlog.rs)与 Profiler 共用故障列表和分析结果。刷新后可按包名、进程或类型筛选，选中记录时再向设备请求全文。也可导入本地文本文件，或切到堆栈分析页粘贴文本。从「代码 → 分析堆栈跟踪或线程转储…」可直接打开该页并聚焦输入框，保留已有草稿；未连接设备时也能粘贴并开始分析。两个页签分别保留分析结果。可手动指定 Source Map、名称缓存及符号目录，也可从「归档发版版本」下拉选择自动关联三者。来自发布向导或归档的符号绑定会同时设置未裁剪 `.so` 符号目录，并保留当前设备记录或粘贴页签，不强制切换。故障信息保留原文，故障分析列出结构化栈帧。工程内的可定位帧可直接打开对应文件与行列。导出操作写出所选日志原文。

- [ArkTS 映射](../crates/profiler/src/faultlog/script.rs)读取构建目录中的 `sourcemap.json`、`sourceMaps.json`、`sourceMaps.map` 和 `nameCache.json`。日志行列从 1 开始，查表时转换为从 0 开始。仅使用同一生成行上的有效映射。符号优先取自 Source Map，名称缓存存在歧义时保留原符号。
- [Native 反解](../crates/profiler/src/faultlog/native.rs)将模块相对 PC 按库名分组，优先使用带调试信息的构建目录。通过外部 LLVM 工具批量解析，支持取消和超时。NDK 或 SDK 的 `llvm/bin` 优先于 PATH。
- 线下分析可指定与故障版本匹配的 Source Map 和符号目录，清除选择即可恢复自动查找。若多个工程文件同名，只有路径后缀能唯一定位时才启用跳转。缺少符号时可切回原文查看设备地址。

## 应用体检与图形分析

[AppAnalyzer](../crates/profiler/src/quality/) 使用活动运行配置的产品、应用包名、模块与构建模式，检查已安装的应用。构建模式选项来自工程 `build_modes`（与 Hvigor 一致，可包含自定义模式）；若活动配置的模式不在工程定义中，分析请求会明确报告不支持而不会回退到 Debug，产品和目标同样按工程模型校验。更换构建模式不会触发构建或部署。自动模式停止并重新启动所选应用，确认前台归属后在应用区域内向上滑动 1 至 5 次。手动模式要求目标已在前台，在 1 至 60 秒内分六次采集，适合由操作者自行切换页面。取消会停止后续输入并释放采集。只选择包合规、兼容性或安全性时可离线运行。

AppAnalyzer 另提供独立的远程真机选择入口，与本地设备选择和云测试卡片分离。选择器通过 `TestService::remote_real_device_state` 读取提供方状态，明确区分本地已连接、远程已连接（账号与设备列表）、需要登录、权限不足、未配置和无可用远程设备；仅列出提供方返回的设备并按名称、ID 或设备类型筛选，未配置或空列表时不显示任何虚构目标。刷新或取消不会修改运行工具栏的本地真机目标；选中远程真机后本地体检会明确提示改用本地设备或云测试。弹窗支持键盘打开、Esc 与取消返回原入口焦点。

云测试是与本地体检、自动全面体检和手动体检独立的入口：启动前先通过 `TestService::cloud_test_preflight` 展示将构建的 APP 包（包名、产品、模块、构建模式）、可用云设备、模块设备类型和所选检查项，以及连接要求。未配置 AGC 适配器、适配器不支持、`compatibleSdkVersion` 高于 23、未登录或缺少应用/权限时只显示对应引导，不会回退为本地任务或执行构建。确认对话框显示上传范围与敏感信息提示，仅在就绪并确认后由 `cloud_test_start` 构建签名 APP、上传 AGC 并创建任务；取消或按 Esc 不会上传或发起任务。已创建任务保留最近 5 项，可再次查看并刷新状态。

| 分类 | 检查口径 |
| --- | --- |
| 体验与无障碍 | 对每次快照分别计数。用逻辑密度换算 48 vp 热区，检查同级可交互控件和文本重叠、边界裁剪、截断标记、无障碍标签、不透明文字与背景对比度低于 4.5，以及填充图片相对原始宽高比偏差超过 5%。设备密度不可读时可在设置中指定每 vp 的像素数。 |
| 性能 | 只读取目标 PID 主线程的同步 HiTrace 区间。自动模式从启动阶段起点计至首帧标记结束，缺失标记时取首个完整帧区间。按帧预算统计超时帧比例，取最长主线程区间。图片解码字节数、后台持锁时长依赖设备提供相应字段。 |
| 稳定性 | 对照开始、结束两次 FaultLog 文件清单，仅统计目标包新增的 JS 崩溃、原生崩溃及冻屏。任一新增事件判为不通过。PSS 增长反映采样期间变化，判断泄漏还需结合堆快照。 |
| 兼容性 | 检查目标产品兼容 API 与目标 API 的范围、设备类型声明，并提示固定方向或只支持全屏的折叠屏适配风险。仍需在目标设备上验证折叠与展开时的布局。 |
| 安全性 | 检查未声明调用权限的公开 Ability 和 ExtensionAbility，排除仅提供主屏启动入口的 Ability。结果为静态配置检查，需结合业务授权逻辑判断。 |
| 包合规与隐私 | 静态读取模块发布混淆开关、调试标记与声明使用场景却未填写原因的权限。选择 HAP 后校验包名和模块名，再读取包大小、资源目录压缩方式和清单。 |

可设置通过和警告上限。测量值在上限内分别计 100 或 50 分，超过警告上限计 0 分。体验检查按每项问题数计分，0 个通过，1 个警告，更多则不通过。总分为可用检查项的平均值取整，`AppQualityReport::category_summaries` 按同样的计分口径生成六个分类的得分、结论与通过/警告/失败/无数据计数。缺少证据的项显示无数据，排除在计分之外，同时阻止报告判定为全部通过。JSON 中的 `outcome` 为总体结论，自动门禁应检查该字段，避免仅依赖分数。`QualityCheck::threshold_scale` 将实测值相对通过上限与警告上限换算为对比条比例，实测值超过警告上限时会扩展坐标。`ProfilerService::analyze_quality_with_progress` 在安装检查、场景执行与数据聚合三个阶段回调 `QualityStage`，未实现进度回调的宿主回退到 `analyze_quality`。截图和布局原文留在内存，不进入导出报告。应用数据目录按工程保存最近 50 份报告摘要。体检历史中可将一份报告标为基线，打开同一应用的另一份报告即可查看相同检查项的数值差。

图形分析在前台应用采集一次 RenderService 节点树与相邻设备截屏。以节点 ID 高位中的进程号筛选，按绝对绘制矩形和遍历顺序展示步骤。过度绘制使用最长边最多 96 格的网格统计当前步骤之前及当前步骤覆盖的区域，按 1、2、3、4 次及以上着色。未提供节点耗时、纹理和帧缓冲字节数时显示横线。缺少目标绘制树时明确标出按布局估算。区域叠加用于定位重叠，无法替代 GPU 片元计数或底层命令重放。

### Graphics Profiler 与共享时间导航

右侧 **Graphics Profiler** 工具窗通过 `ProfilerService::capture_graphics_profiler` 采集帧流。解析与 `crates/profiler/src/graphics.rs` 中的 AppAnalyzer 图形分析共用同一份 RenderService 解析器：节点生成为 Render Pass / Draw Call 树，并汇总帧耗时、GPU 耗时、GPU 功耗、Draw Call、三角形、顶点、纹理和帧缓冲内存等计数器；设备未上报的字段保留为空值并在界面显示不可用。纹理按节点纹理字节数或图片节点记录，Shader 来自节点上的着色器/管线名，帧缓冲汇总帧缓冲字节与屏幕尺寸。`verify_buffer_access` 会检查解析出的绘制矩形是否位于截屏范围内。缺少 RenderService 树时保留布局估算并明确标注 GPU 计时与 Draw Call 不可用。

`GraphicsProfilerPreferences` 保存于开发者工具偏好：捕获帧数限制为 1 至 10，范围区分下一次呈现与相关呈现，可开关引用全部资源与缓冲区访问校验。外部可执行文件路径为可选预留配置；内置采集不依赖外部工具。捕获结果保存在当前工程会话的帧列表中，可切换帧并切换绘制边界或过度绘制叠加，画布支持缩放与滚动，资源检查器分纹理、着色器和帧缓冲三类展示元数据与预览。

Profiler 首页使用 `PROFILE_SCENARIO_TEMPLATES` 场景模板库展示各采集场景的泳道图例、采样参数和进程要求。Trace、CPU、Graphics Profiler 与 Simulator Profiler 共用 `panels/profiler/time.rs` 的同步时间视图：鼠标悬停更新跨泳道垂直游标并显示毫秒读数，拖动标尺建立区段并显示区段摘要，滚轮或按钮缩放时间标尺，双击重置缩放；用户可在游标或区段处添加时间标记（Flags）并在各视图间同步显示。会话工具栏可选择另一份采样作为对比基线，比较摘要显示时长、采样点、峰值、平均值和慢帧差值，时间轴叠加基线柱形。

## 3. 独立测试验证

```bash
cargo test -p open-deveco-profiler
```

## ArkTS 快照

选择快照场景，打开一至十份堆快照，或从设备拉取指定应用的最新 OOM 转储。拉取使用 HDC 访问系统的内存泄漏日志目录，设备必须允许读取。导入的原始报告按顺序保留，标记轨道可切换当前快照。默认与前一份快照比较，Comparison 中可切换对比基准。内存中最多保留十份，清除快照会释放报告。

[二进制解析器](../crates/profiler/src/rawheap.rs)支持 ArkVM 动态堆的 v1 和 v2 `.rawheap` 文件，单份上限为 1 GiB。解析还按对象数、边数和字符串大小限制内存。原始堆与 JSON 快照共用支配树和最短强引用路径模型。对象保留大小反映其支配子树的总量。增长列表是排查线索，需要结合对象存活路径判断泄漏。

## 能耗时间轴

选择运行中的应用并在能耗场景创建会话。设备服务通过 HDC 读取电池、进程和调度统计。CPU 与定位估算使用目标应用的活动时间，屏幕、无线网络、GPU 和电池总功率使用设备数据。不能把这些值相加作为应用功率。充电或遥测数据缺失时，缺失的分项保留为空。后台长时间持锁、高频计时器和频繁定位会在时间轴上标记，AppAnalyzer 可复用相应检查。

## 应用请求分析

在网络场景选择正在运行且允许调试的应用。手动开始录制后，[请求分析器](../crates/profiler/src/network.rs)通过 ArkJS Inspector 订阅 Network 域，将请求、响应、完成与正文事件合并。请求详情仅展示运行时实际上报的阶段耗时和文本内容。预览会遮蔽常见认证字段，仍可能含有敏感数据。停止录制会释放该进程的调试连接。设备吞吐量监控与应用请求录制分别启停。

若运行时不支持 Network 域，可手动切换为 HiLog 模式。这种模式读取应用已输出的单行 HTTP 或 HTTPS 诊断记录。两种模式均无需更改设备代理、证书或 TLS 配置。

事件使用 JSON 字段 `url`、`method`、`status`、`durationMs` 和可选的 `startTime`（毫秒）。缺少开始时间时从 HiLog 时间和耗时推算。请求与响应详情可以通过 `requestHeaders`、`requestBody`、`responseHeaders`、`responseBody` 传入，也可以使用嵌套的 `request` 和 `response` 对象。应用应在生成日志前移除敏感数据。解析器额外隐藏常见认证字段，无法恢复已被系统隐藏、截断或未上报的内容。

## 运维分析

线上故障通过 `ProfilerService::symbolicate_cloud_fault` 复用 [FaultLog 反解](../crates/profiler/src/faultlog.rs)。报告保留服务端的时间、类型、标题与原始堆栈。可选择 `build/releases/<batch>/<product>/<module>` 中的 `sourceMaps.map` 和同目录的 `nameCache.json`。映射目录及文件必须位于当前工程且不经过符号链接。仅经校验的工程内源码位置可以跳转。不同发布版本的行列位置可能不同，应按对应批次、产品和模块选择映射。
