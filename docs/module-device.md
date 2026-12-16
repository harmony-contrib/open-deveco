# 模块文档：`open-deveco-device`（`crates/device`）

- **路径**：[../crates/device/](../crates/device/)
- **定位**：实现 `DeviceService` 与 `TerminalService` Trait，承担真机/模拟器通信、包安装、Ability 拉起、HiLog 实时采集与交互式伪终端会话。
- **关键依赖**：`open-deveco-core`、`portable-pty`、`log`。

---

## 1. 文件结构

| 文件 | 职责 |
| :--- | :--- |
| [../crates/device/src/lib.rs](../crates/device/src/lib.rs) | `DeviceManager` 实现 `DeviceService`（持动态 `ToolchainSettings` 与 `HiLogStream`） |
| [../crates/device/src/hdc.rs](../crates/device/src/hdc.rs) | `hdc` 路径解析、设备列表解析（`list targets -v`）、安装（`install -r`）、`aa start` 拉起与 `fport` 端口转发 |
| [../crates/device/src/hilog.rs](../crates/device/src/hilog.rs) | `HiLogStream` 后台子进程采集 `hdc shell hilog` 与 `parse_hilog_line` 结构化解析 |
| [../crates/device/src/terminal.rs](../crates/device/src/terminal.rs) | `PtyTerminalManager` 基于 `portable-pty` 的跨平台终端会话管理 |

---

## 2. 协作者注意事项

- **工具链同步**：修改设置中的 `hdc_path` / `sdk_path` 后需调用 `DeviceService::configure_toolchain(&settings)` 才会即时切换 `hdc` 查找路径（`ui::store::save_toolchain_modal` 与 `desktop` 入口均已接入）。
- **`hdc` 失败识别**：许多 `hdc` 子命令即使失败也会返回退出码 0 并在 stdout 打印 `[Fail]` / `Failure` / `error:`；`hdc::check_hdc_output_error` 已做统一检测拦截。
- **后续扩展**：
  - 可在 `hdc.rs` 下引入 `hdc_rs` 原生协议客户端作为 `hdc` CLI 的同级传输后端；
  - 预留扫描与启停 OpenHarmony QEMU 模拟器（可结合 [`harmony-contrib/ohos-qemu`](https://github.com/harmony-contrib) 开源镜像方案与 `@arkts/image-manager` 启停管理）。
- **测试命令**：`cargo test -p open-deveco-device -j 1`
