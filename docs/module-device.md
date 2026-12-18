# 模块文档：`open-deveco-device`（`crates/device`）

- **路径**：[../crates/device/](../crates/device/)
- **定位**：实现 `DeviceService` 与 `TerminalService` Trait，承担真机/模拟器通信、包安装、Ability 拉起（含调试模式）、PID 解析与端口转发、HiLog 实时采集、ArkUI 布局树抓取（`uitest dumpLayout`）、设备 FaultLog 崩溃/冻屏日志拉取以及交互式伪终端会话。
- **关键依赖**：`open-deveco-core`、`portable-pty`、`log`。

---

## 1. 文件结构

| 文件 | 职责 |
| :--- | :--- |
| [../crates/device/src/lib.rs](../crates/device/src/lib.rs) | `DeviceManager` 实现 `DeviceService`（持动态 `ToolchainSettings` 与 `HiLogStream`，对外提供设备、日志、布局抓取与 FaultLog 拉取能力） |
| [../crates/device/src/hdc.rs](../crates/device/src/hdc.rs) | `hdc` 路径解析、设备列表解析（`list targets -v`）、安装（`install -r`）、`aa start`（含 `-D` 调试模式）、`pidof` 解析、`fport` 端口转发及通用 `exec_hdc_shell` |
| [../crates/device/src/hilog.rs](../crates/device/src/hilog.rs) | `HiLogStream` 后台子进程采集 `hdc shell hilog` 与 `parse_hilog_line` 结构化解析 |
| [../crates/device/src/inspector.rs](../crates/device/src/inspector.rs) | 基于 `hdc shell uitest dumpLayout` 抓取与无额外依赖栈式 JSON 解析（产出扁平有序 `Vec<UiInspectorNode>`），以及拉取解析 `/data/log/faultlog/faultlogger` 故障日志摘要（`FaultLogSummary`） |
| [../crates/device/src/terminal.rs](../crates/device/src/terminal.rs) | `PtyTerminalManager` 基于 `portable-pty` 的跨平台终端会话管理 |

---

## 2. 协作者注意事项

- **终端生命周期**。Unix 从系统 Shell 列表和 `SHELL` 获取候选程序。Windows 检查 `COMSPEC`、命令提示符和 PowerShell。通过 `CommandBuilder::cwd` 设置工作目录，按网格尺寸创建与缩放 PTY。读取线程保留原始字节，退出后先返回剩余输出，再报告 EOF。关闭时从会话表移除，在后台终止并回收进程。

- **工具链同步**：修改设置中的 `hdc_path` / `sdk_path` 后需调用 `DeviceService::configure_toolchain(&settings)` 才会即时切换 `hdc` 查找路径（`ui::store::save_toolchain_modal` 与 `desktop` 入口均已接入）。
- **`hdc` 失败识别**：许多 `hdc` 子命令即使失败也会返回退出码 0 并在 stdout 打印 `[Fail]` / `Failure` / `error:`；`hdc::check_hdc_output_error` 与 `hdc::exec_hdc_shell` 已做统一检测拦截，同时对 `cat` 布局文件内容关闭正文关键字误判（防止 UI 文本包含 `"Error:"` 触发假失败）。
- **Inspector 与 FaultLog 安全限制**：`inspector.rs` 自研迭代栈式 JSON 解析器避免递归爆栈，限制最大 JSON 嵌套深度（2048）与节点树深度（128）；FaultLog 拉取按 `ls -1t` 倒序筛选 `jscrash` / `cppcrash` / `appfreeze` / `syswarning` 并截断摘要字节上限（4096B / 40 行）。
- **后续扩展**：
  - 可在 `hdc.rs` 下引入 `hdc_rs` 原生协议客户端作为 `hdc` CLI 的同级传输后端；
  - 预留设备文件浏览器（Device File Explorer）与 OpenHarmony QEMU 模拟器完整生命周期管理（可结合 [`harmony-contrib/ohos-qemu`](https://github.com/harmony-contrib) 开源镜像方案与 `@arkts/image-manager`）。
- **测试命令**：`cargo test -p open-deveco-device -j 1`

## 运行配置

`install_packages` 将主 HAP 和附加 HAP/HSP 组成一条安装命令。`[-r]` 由保留应用数据选项控制，额外支持 `-s`、`-g`、`-w` 和 `-u`。启动参数逐项引用。单实例重新运行只对本次 IDE 启动且 PID 未变的同一设备、同一包生效。允许多个实例时保留旧进程，实际启动方式取决于设备和应用声明。

启用自动 WebView 调试后，在启动后两分钟内仅匹配当前应用进程的调试套接字。映射成功后构建输出显示本地端口。原生调试需先在设备侧提供附加到目标进程的 lldb-server。

## 3. 应用 HQF

`DeviceService::apply_patch` 接收设备 ID 与本地 HQF 路径。HDC 将文件发往该设备的独立临时路径，再执行 `bm quickfix -a -f`。设备返回成功后才报告应用完成，失败路径同样尝试清理远端文件。补丁的构建和签名由[构建服务](module-build.md)负责。
