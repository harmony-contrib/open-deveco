# Phase 3：构建、签名与设备/HiLog 全链路闭环

- **状态**：已完成
- **主要 Crate**：`crates/build`、`crates/device`、`crates/core`、`crates/ui`、`crates/desktop`

---

## 1. 链路概览

Phase 3 打通了从工具链配置到设备运行与日志查看的完整闭环：

```text
工具栏/菜单触发 (Sync / Build / Run)
   │
   ├─► BuildRunner (crates/build)
   │      ├─ ohpm-core → arkdown check / build (hap|hsp|har|app) / clean (后台线程流式输出)
   │      ├─ parser::parse_diagnostics  ──► 底部 Problems 面板（点击跳转文件）
   │      └─ BuildRunner::sign_artifact ──► hapsigner 签名与验签
   │
   └─► DeviceManager (crates/device)  [Run 成功产包后自动衔接]
          ├─ hdc::install_packages       ──► hdc -t <id> install -r <signed.hap>
          ├─ hdc::launch_ability        ──► hdc -t <id> shell aa start -a <ability> -b <bundle>
          └─ hilog::HiLogStream         ──► hdc -t <id> shell hilog ──► 底部 HiLog 面板实时着色过滤
```

---

## 2. 关键实现细节

1. **核心 Trait 与 DTO 扩展（[../crates/core/](../crates/core/)）**：
   - `model/` 新增 `SigningConfig`、`BuildRequest`、`BuildReport`、`HiLogLevel`、`HiLogEntry`、`LaunchConfig`。
   - `BuildService` 新增 `run_sync`、`run_build`、`drain_output`、`cancel_active`；`DeviceService` 新增 `configure_toolchain`、`launch_ability`、`port_forward`、`start_hilog`、`drain_hilog`、`stop_hilog`。
2. **构建与签名（[../crates/build/](../crates/build/)）**：
   - `runner.rs` 封装流式 `stdout`/`stderr` 读取、超时控制与取消信号，并注入 `DEVECO_SDK_HOME`、`OHOS_SDK_HOME`、`JAVA_HOME` 及工具链 `PATH`。
   - `parser.rs` 识别 ArkTS / Arkdown / TypeScript 的 `File: <path>:<line>:<col>` 与 `<path>(line,col): error TS...` 格式并检索 `.hap`/`.hsp`/`.har`/`.app` 产物。
   - `SigningProvider` 按产品读取签名配置，调用 `hapsigner` 生成密钥、签名和验签。宿主可注入 `RemoteSigner` 处理远端申请与分发。
3. **HDC 与 HiLog（[../crates/device/](../crates/device/)）**：
   - [本地模拟器](module-device.md)在虚拟机启动后调用 `hdc tconn`，确认目标在线后刷新工具栏。安装、运行、调试与日志沿用同一设备选择。
   - `hdc.rs` 解析 `hdc list targets -v` 的 `Online` / `Offline` / `Unauthorized` 与模拟器目标，安装、端口转发与 Ability 拉起均校验 `[Fail]` / `Failure` / `error:` 文本输出。
   - `hilog.rs` 解析标准 `MM-DD HH:MM:SS.mmm PID TID LEVEL DOMAIN/TAG: MESSAGE` 格式，后台队列上限 2000 条防止内存膨胀。
4. **UI 异步联动（[../crates/ui/src/store/](../crates/ui/src/store/mod.rs) & [../crates/ui/src/workspace.rs](../crates/ui/src/workspace.rs)）**：
   - 构建任务全部在工作线程执行，UI 通过 `120ms` `poll_runtime_streams` 定时器实时消费构建日志、完成状态与 HiLog 流，不阻塞界面渲染。
   - 底部 `Build` 新增「停止 / 清空日志」，`Problems` 支持点击报错跳转文件，`HiLog` 支持启停、日志级别、当前应用进程跟踪、关键字或正则、Domain 与 Tag 过滤、导出、清空和点击堆栈跳转。[设备管理](module-device.md)支持多设备切换、无线连接、文件与应用管理、截屏、投屏控制与 GIF 录制。

## 运行配置与依赖

工程同步先在进程内调用 ohpm-core。工具栏、构建菜单与独立配置窗口共用活动配置。部署前可以同步依赖和清理工程，所有选中模块构建成功才允许安装。详见[构建与工具限制](module-build.md)及[设备部署](module-device.md)。
