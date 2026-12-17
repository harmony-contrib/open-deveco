# 模块文档：`open-deveco-profiler`（`crates/profiler`）

- **路径**：[../crates/profiler/](../crates/profiler/)
- **定位**：实现 `ProfilerService` Trait（`ArkProfilerService`，兼容旧类型别名 `PlaceholderProfilerService`，后端名 `profiler-service(cpuprofile+faultlog)`），负责 CPU/Heap/Trace 采样会话生命周期状态机、V8/ArkCompiler `.cpuprofile` 热点函数聚合排序，以及设备侧 FaultLog 崩溃/冻屏文本摘要解析。
- **关键依赖**：`open-deveco-core`、`serde_json`、`log`。

---

## 1. 文件结构

| 文件 | 职责 |
| :--- | :--- |
| [../crates/profiler/src/lib.rs](../crates/profiler/src/lib.rs) | `ArkProfilerService` 实现 `ProfilerService`（`start_capture` / `stop_capture` / `latest_report` / `parse_cpuprofile`），并提供 `parse_cpuprofile_file`、`ingest_cpuprofile`、`parse_faultlog`、`is_capturing`、`active_session` |
| [../crates/profiler/src/cpuprofile.rs](../crates/profiler/src/cpuprofile.rs) | `parse_cpuprofile_json` 解析标准 V8 / ArkCompiler `.cpuprofile` JSON（及 CDP `Profiler.stop` 返回的 `{ "profile": ... }` / `{ "result": { "profile": ... } }` 包装格式），计算函数 `self_ms` / `total_ms` / `percent` 并降序输出 `ProfileHotspot` |
| [../crates/profiler/src/faultlog.rs](../crates/profiler/src/faultlog.rs) | `parse_faultlog_text` 解析设备侧 `jscrash` / `cppcrash` / `appfreeze` 故障日志，提取故障类型、时间戳、进程/模块名、异常原因与前 24 行原文节选 |

---

## 2. 统计语义与后续演进

1. **`.cpuprofile` 热点聚合细节**：
   - 同时支持 `samples` + `timeDeltas` 时间片加权统计，以及缺少 `samples` 数组时基于 `hitCount` 的回退统计；
   - 沿调用链向上累加 `total_ms` 时通过已计入集合去重，避免递归调用单次采样被重复计算；
   - 自动过滤无自身耗时的 `(root)` 节点并规范化 `file://` URL 与匿名函数名 `(anonymous)`。
2. **后续演进（`PLACEHOLDER-07` 深度补齐）**：
   - 接入 `.heapsnapshot` / `rawheap` 堆内存快照分析与对象保留树；
   - 接入 `hdc shell hitrace` / SmartPerf 数据流以呈现帧率（ArkUI Jank）、启动耗时、网络与能耗时间轴；
   - 集成编译产物 `sourcemap.json` 与 NDK `llvm-addr2line` 自动完成 JS/Native 崩溃堆栈符号反解。

---

## 3. 独立测试验证

```bash
cargo test -p open-deveco-profiler -j 1
```
