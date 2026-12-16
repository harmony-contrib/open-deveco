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
   │      ├─ ohpm install & hvigorw --sync / assembleHap|Hsp|App (后台线程流式输出)
   │      ├─ parser::parse_diagnostics  ──► 底部 Problems 面板（点击跳转文件）
   │      └─ signing::sign_artifact     ──► hap-sign-tool.jar 本地签名
   │
   └─► DeviceManager (crates/device)  [Run 成功产包后自动衔接]
          ├─ hdc::install_package       ──► hdc -t <id> install -r <signed.hap>
          ├─ hdc::launch_ability        ──► hdc -t <id> shell aa start -a <ability> -b <bundle>
          └─ hilog::HiLogStream         ──► hdc -t <id> shell hilog ──► 底部 HiLog 面板实时着色过滤
```

---

## 2. 关键实现细节

1. **核心 Trait 与 DTO 扩展（[../crates/core/](../crates/core/)）**：
   - `model.rs` 新增 `SigningConfig`、`BuildRequest`、`BuildReport`、`HiLogLevel`、`HiLogEntry`、`LaunchConfig`。
   - `BuildService` 新增 `run_sync`、`run_build`、`drain_output`、`cancel_active`；`DeviceService` 新增 `configure_toolchain`、`launch_ability`、`port_forward`、`start_hilog`、`drain_hilog`、`stop_hilog`。
2. **构建与签名（[../crates/build/](../crates/build/)）**：
   - `runner.rs` 封装流式 `stdout`/`stderr` 读取、超时控制与取消信号，并注入 `DEVECO_SDK_HOME`、`OHOS_SDK_HOME`、`JAVA_HOME` 及工具链 `PATH`。
   - `parser.rs` 识别 ArkTS / Hvigor / TypeScript 的 `File: <path>:<line>:<col>` 与 `<path>(line,col): error TS...` 格式并检索 `.hap`/`.hsp`/`.app` 产物。
   - `signing.rs` 解析 `build-profile.json5` `app.signingConfigs`，定位 SDK 中的 `hap-sign-tool.jar` 执行 `-mode localSign` 本地签名（预留 `PLACEHOLDER-06` 纯 Rust / AGC 签名位）。
3. **HDC 与 HiLog（[../crates/device/](../crates/device/)）**：
   - `hdc.rs` 解析 `hdc list targets -v` 的 `Online` / `Offline` / `Unauthorized` 与模拟器目标，安装、端口转发与 Ability 拉起均校验 `[Fail]` / `Failure` / `error:` 文本输出。
   - `hilog.rs` 解析标准 `MM-DD HH:MM:SS.mmm PID TID LEVEL DOMAIN/TAG: MESSAGE` 格式，后台队列上限 2000 条防止内存膨胀。
4. **UI 异步联动（[../crates/ui/src/store.rs](../crates/ui/src/store.rs) & [../crates/ui/src/workspace.rs](../crates/ui/src/workspace.rs)）**：
   - 构建任务全部在工作线程执行，UI 通过 `120ms` `poll_runtime_streams` 定时器实时消费构建日志、完成状态与 HiLog 流，不阻塞界面渲染。
   - 底部 `Build` 新增「停止 / 清空日志」，`Problems` 支持点击报错跳转文件，`HiLog` 支持启停/等级过滤（`All/I/W/E/F`）/关键字过滤/清空，右侧 `Device` 支持多设备切换目标。
