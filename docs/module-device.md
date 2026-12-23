# 模块文档：`open-deveco-device`（`crates/device`）

- **路径**：[../crates/device/](../crates/device/)
- **定位**：实现 `DeviceService`、`EmulatorService` 与 `TerminalService` Trait，承担真机/模拟器通信、包安装、Ability 拉起（含调试模式）、PID 解析与端口转发、HiLog 实时采集、ArkUI 布局树抓取（`uitest dumpLayout`）、设备截屏抓取（`snapshot_display`）、bounds 解析与 Hit-Test、设备 FaultLog 崩溃/冻屏日志拉取以及交互式伪终端会话。
- **关键依赖**：`open-deveco-core`、`portable-pty`、`log`。

---

## IP 连接与设备连接助手

从工具栏的设备列表或「工具」菜单打开「IP 连接」。在设备开启无线调试并与开发机网络互通后，输入 IP 地址和端口。连接由 HDC 建立，不能替代设备端授权。已连接设备和最近连接共用列表，可断开或重新连接。断开不会删除历史记录。

刷新设备时，详细列表命令和旧版 HDC 的兼容列表命令分别限时 8 秒。若命令超时，刷新就此结束，状态栏和日志显示出错的命令。可重新扫描或继续使用 IP 连接。

设备管理器与连接助手共用[设备列表解析](../crates/device/src/hdc/targets.rs)。详细列表只将明确处于 Connected 或 Online 状态的设备列为在线，未授权和未知状态不能用于部署。旧版单列列表可识别 USB 序列号及 IPv4、IPv6 端点。发现命令报错或输出异常时清除本次无法确认的运行目标并显示错误，可点击刷新重试。针对单台设备的重新连接使用 HDC `reconnect` 或 `tconn`，重启通过 `-t <serial> target boot` 绑定目标，均不重启本地 HDC 服务。

「排查设备连接问题」打开[设备连接助手](../crates/ui/src/windows/troubleshoot.rs)。[分步检查](../crates/device/src/hdc/diagnostics.rs)按顺序验证客户端可执行文件和版本、服务状态及 USB 和网络目标。先处理失败步骤再重新扫描。检查本身不重启服务，手动确认重启会中断所有设备会话。诊断输出只在当前窗口展示，不随环境诊断报告导出。

## 1. 文件结构

| 文件 | 职责 |
| :--- | :--- |
| [../crates/device/src/lib.rs](../crates/device/src/lib.rs) | `DeviceManager` 实现 `DeviceService`（持动态 `ToolchainSettings` 与 `HiLogStream`，对外提供设备、日志、布局抓取与 FaultLog 拉取能力） |
| [emulator.rs](../crates/device/src/emulator.rs) | 模拟器服务、持久化配置、实例隔离与命令调度 |
| [emulator/images.rs](../crates/device/src/emulator/images.rs) | 镜像清单、发现、下载、校验与解包 |
| [emulator/providers.rs](../crates/device/src/emulator/providers.rs) | QEMU 硬件参数、独立磁盘以及本机 DevEco 实例适配 |
| [emulator/runtime.rs](../crates/device/src/emulator/runtime.rs) | 子进程、启动日志、HDC 就绪检测和终止回收 |
| [../crates/device/src/hdc.rs](../crates/device/src/hdc.rs) | `hdc` 路径解析、设备列表解析（`list targets -v`）、安装（`install -r`）、`aa start`（含 `-D` 调试模式）、`pidof` 解析、`fport` 端口转发及通用 `exec_hdc_shell` |
| [files.rs](../crates/device/src/files.rs) | 解析 `ls -la`、校验远程路径、传输文件、管理目录与生成预览 |
| [management.rs](../crates/device/src/management.rs) | 无线调试、HDC 重启、单设备重新连接/重启与已安装应用管理 |
| [screen.rs](../crates/device/src/screen.rs) | 全分辨率截屏、屏幕镜像、GIF 和 MP4 录制、触控与导航键 |
| [view_debugging.rs](../crates/device/src/view_debugging.rs) | 实时视图调试开关：读写过度绘制与刷新区域提示对应的设备参数 |
| [../crates/device/src/hilog.rs](../crates/device/src/hilog.rs) | `HiLogStream` 后台子进程采集 `hdc shell hilog` 与 `parse_hilog_line` 结构化解析 |
| [../crates/device/src/inspector.rs](../crates/device/src/inspector.rs) | 基于 `hdc shell uitest dumpLayout` 抓取与无额外依赖栈式 JSON 解析（产出扁平有序 `Vec<UiInspectorNode>`，含 `UiRect` bounds 解析与像素 Hit-Test），通过 `hdc shell snapshot_display` + `hdc file recv` 拉取并规范化设备截屏 PNG（清理端侧临时文件），组装 `UiInspectorSnapshot`，以及拉取解析 `/data/log/faultlog/faultlogger` 故障日志摘要（`FaultLogSummary`） |
| [../crates/device/src/terminal.rs](../crates/device/src/terminal.rs) | `PtyTerminalManager` 基于 `portable-pty` 的跨平台终端会话管理 |

---

## 2. 协作者注意事项

- **终端环境**。新会话从工具链设置读取 `OHOS_SDK_HOME`、`JAVA_HOME`、`CANGJIE_HOME`、`CARGO_HOME` 和 `OHOS_NDK_HOME`。终端设置可覆盖这些变量。已配置的 hdc、ohpm-rs、hvigorw、Node、Arkdown、CMake 和 clangd 所在目录，以及 Java、仓颉、Cargo 的 `bin` 目录，去重后排在自定义或继承的 `PATH` 之前。变量只设置在本地子进程上。
- **设备会话**。选择 HDC Shell 时，服务解析 hdc 程序路径，分别传入 `-t`、设备标识和 `shell` 参数。会话绑定创建时选择的设备，切换设备不会重定向已有会话。
- **终端生命周期**。Unix 从系统 Shell 列表和 `SHELL` 获取候选程序。Windows 检查 `COMSPEC`、命令提示符和 PowerShell。通过 `CommandBuilder::cwd` 设置工作目录，按网格尺寸创建与缩放 PTY。读取线程保留原始字节，退出后先返回剩余输出，再报告 EOF。关闭时从会话表移除，在后台终止并回收进程。

- 选中设备上的故障记录时，`DeviceService::read_fault_log_full` 只接受故障目录中受支持的文件名，通过同一设备的 HDC 读取全文。摘要和全文共用文件名检查。
- **工具链同步**：修改设置中的 `hdc_path` / `sdk_path` 后需调用 `DeviceService::configure_toolchain(&settings)` 才会即时切换 `hdc` 查找路径（`ui::store::save_toolchain_modal` 与 `desktop` 入口均已接入）。
- **`hdc` 失败识别**：许多 `hdc` 子命令即使失败也会返回退出码 0 并在 stdout 打印 `[Fail]` / `Failure` / `error:`；`hdc::check_hdc_output_error` 与 `hdc::exec_hdc_shell` 已做统一检测拦截，同时对 `cat` 布局文件内容关闭正文关键字误判（防止 UI 文本包含 `"Error:"` 触发假失败）。
- **Inspector 与 FaultLog 安全限制**：`inspector.rs` 自研迭代栈式 JSON 解析器避免递归爆栈，限制最大 JSON 嵌套深度（2048）与节点树深度（128）；FaultLog 拉取按 `ls -1t` 倒序筛选 `jscrash` / `cppcrash` / `appfreeze` / `syswarning` 并截断摘要字节上限（4096B / 40 行）。
- **实时布局检查**通过 [Inspector 通道](../crates/device/src/inspector/channel.rs)建立临时 HDC 转发，将本机回环端口连接至所选进程的 `arkchannel`。会话通过 `WMS.windowList` 刷新窗口列表。选择应用弹窗或子窗口后，布局树和三维图层使用同一窗口 ID。一个 WebSocket 会话按帧请求布局树与截屏，可按需接收 RS 节点、图层纹理、状态绑定和窗口事件。关闭检查面板或切换设备后停止请求并释放转发。首帧未能建立时回退到静态抓取。运行时未提供的属性不作估算。
- **离线布局归档**由 [archive.rs](../crates/device/src/inspector/archive.rs) 读写。Open-DevEco 使用版本化 ZIP 容器保存 `layout.json`、可选的 `screen.png` 和 `layers/<序号>.png`，布局 JSON 保存图层与组件的对应关系。读取按固定文件名在内存中完成，限制解码像素、节点数量和解压数据大小，写入经临时文件替换目标。
- **Inspector 快照与截屏**：`DeviceService::capture_ui_inspector` 在一次抓取中先执行 `uitest dumpLayout` 获取布局树，再执行 `snapshot_display -f /data/local/tmp/opendeveco_screen_<uuid>.jpeg` 并用 `hdc file recv` 拉回临时目录，经 `image` 解码后统一编码为 PNG 存入 `UiInspectorSnapshot::screenshot_png`，同时记录屏幕像素宽高与抓取时间；无论成功失败都会清理设备端临时截图文件。`[bounds]` 字符串由 `UiRect::parse` 解析为 `left/top/right/bottom`，`hit_test_ui_nodes` 按可见节点深度返回最内层命中索引。
- 后续可在 `hdc.rs` 中接入 `hdc_rs` 原生协议客户端，与 HDC CLI 共用传输接口。
- **测试命令**：`cargo test -p open-deveco-device`

## AppAnalyzer 采集

[设备采集解析](../crates/device/src/quality.rs) 用 `aa dump -a` 的 Ability 前台状态确认目标归属，忽略只表示进程在前台的 `app state`。无法确认唯一前台包时终止自动输入。设备服务还会从 DisplayManagerService 读取当前逻辑密度，列出 FaultLog 文件名，从 PowerManagerService 读取持锁状态，并请求 RenderService 的 `RSTree`。所有命令绑定选定的 HDC 目标。

[体检执行器](module-profiler.md) 复用布局与截图、手势、PSS、HiTrace 和 Ability 启动接口。仅在用户主动选用自动模式时才重启目标应用并发送滑动。

## 设备文件与应用

设备文件浏览器按需列出目录，展示文件大小、权限与修改时间，并提供面包屑路径、常用路径收藏与后台传输队列。普通路径使用 HDC 的现有权限，预览支持 UTF-8 文本和图片。调试沙盒入口绑定设备、项目、当前产品和包名。通过 `hdc shell -b` 和 `hdc file send/recv -b` 访问调试挂载中的 `/data/storage/el2/base`。切换目标后需重新打开沙盒。访问被拒时终止操作，不会提升权限。

普通目录和调试沙盒共用[下载预检](../crates/device/src/files/download.rs)。保存单个文件时选择文件名，保存目录或多选时选择目标目录。下载前检查同批重名和本地子目录冲突。可以取消整批下载，或跳过冲突项、自动改名保留两个版本、确认覆盖可写普通文件。有重名、链接或受保护路径时不允许批量覆盖。下载跳过设备端链接，在本地逐级打开目录且不跟随链接，提交文件前复核目标版本。结果显示保存、跳过、改名和失败的数量。

在调试沙盒中，打开文本可编辑并保存。保存及覆盖上传前会检查原文件版本，发生变化时请重新打开文件并核对内容。支持重命名的挂载使用同目录原子替换。生产设备的受限调试挂载上，保存时使用已核实的文件描述符并保留原文备份，写入异常会尝试恢复，无法保证断电时的原子性。可通过上下文菜单重命名和修改八进制权限。递归删除非空目录需要确认。沙盒拒绝越界路径及符号链接，根目录不可改名或删除。

在线设备支持 `tconn <ip:port>` 和 `tconn <ip:port> -remove`。开启无线调试使用 `tmode port`，默认端口为 5555，会断开连接并重启设备。重启本机 HDC 使用 `kill -r`。应用列表来自 `bm dump -a`，通过 `aa force-stop`、`bm clean -c/-d` 和 `hdc uninstall` 操作已选设备上的包。管理窗口在执行前展示目标和确认框。

### 设备规格和外部设备提供方

在线设备行的详情按钮按需查询型号、API、ABI 和屏幕尺寸。文件、投屏和终端按钮会先选择对应设备，再打开工具窗口。

可将 `OPEN_DEVECO_DEVICE_PROVIDER` 设置为已信任的外部可执行文件的绝对路径，启用「远程和云端设备」页。提供方接收一个参数，`list` 获取设备目录，`discover` 发现局域网服务，`pair-pin` 和 `pair-qr` 分别启动提供方自己的 PIN 码或二维码配对流程。凭据和设备授权由提供方处理。操作成功后向标准输出写入 JSON 数组，例如 `[{"name":"Phone","endpoint":"127.0.0.1:5555"}]`。每项必须提供唯一的 IP 和端口。用户点击连接后才执行 HDC 连接。

## HiLog 会话

每个标签可独立选择在线设备、运行中的进程或历史进程。清空当前视图仅影响本地缓冲区。清空设备日志需要确认设备和范围，此操作会清除设备端的默认易失日志。

每个标签默认保留最多 50,000 行，可在采集设置中调整为 1,000 至 100,000 行，并受缓冲区字节上限约束。设备端类型、等级和域过滤器会改变采集范围。视图支持保存筛选条件、高亮、书签、JSON、堆栈跳转和读取有权限访问的压缩归档。关闭正则表达式后可用 `-tag:名称` 排除标签。

## 截屏与屏幕镜像

通过 `snapshot_display` 和 `hdc file recv` 采集屏幕，每次抓取使用独立临时路径。截屏保存原分辨率 PNG。镜像按比例缩放至长边不超过 960 像素。界面将触控位置换算为设备像素，忽略留白区。点击、长按、滑动和滚轮操作依赖设备的 `uitest uiInput`。双指捏合会将起始中心与指距变化换算为设备像素及缩放比例，需要设备支持 `uinput -P -p`，且宿主提供双触点事件。旋转会先探测显示管理服务，并回读实际方向。将一个本地 HAP 拖入画面，核对目标并确认后即可安装。

右侧 **Simulator** 工具窗复用同一镜像帧流，但不暴露新的设备协议：电源、音量、旋转和折叠通过 `EmulatorService` 的受限控件或真机设备输入/外观接口发送，截屏走 `DeviceService::take_screenshot`，扩展控制打开既有模拟器控制对话框。模拟器启动后绑定其 HDC Serial，并作为底部 Simulator Profiler 的默认目标。

要使用连续帧源，可将 `OPEN_DEVECO_MIRROR_PROVIDER` 指向受信任的可执行文件绝对路径。IDE 传入 `--hdc <路径> --device <设备 ID>`。提供方应向标准输出连续写入完整的 PNG 帧，单帧最大 16 MiB。画面刷新上限约为 30 帧每秒，实际速率取决于来源和解码性能。未配置时使用 HDC 逐帧抓取。

将录制文件保存为 `.gif` 可使用内置编码器。保存为 `.mp4` 需在主机安装提供 `libx264` 的 FFmpeg。录制器使用抓取时钟，结束后才发布目标文件。

## 运行配置

[Hypium 设备测试](module-test.md) 通过 `DeviceService::hdc_executable` 与安装流程共用 HDC 路径。调试结束时，`remove_port_forward` 只移除该测试会话建立的转发。

`install_packages` 将主 HAP 和附加 HAP/HSP 组成一条安装命令。`[-r]` 由保留应用数据选项控制，额外支持 `-s`、`-g`、`-w` 和 `-u`。启动参数逐项引用。单实例重新运行只对本次 IDE 启动且 PID 未变的同一设备、同一包生效。允许多个实例时保留旧进程，实际启动方式取决于设备和应用声明。

启用自动 WebView 调试后，在启动后两分钟内仅匹配当前应用进程的调试套接字。映射成功后构建输出显示本地端口。原生调试需先在设备侧提供附加到目标进程的 lldb-server。

## 实时视图调试

[视图调试模块](../crates/device/src/view_debugging.rs)通过同一台所选设备的 HDC Shell 读写实时 ArkUI 调试开关。`Overdraw` 使用 `param get debug.graphic.overdraw` 读取，返回去除空白后的 `true` 表示开启；设置使用 `param set debug.graphic.overdraw true|false`。`ShowViewBoundary` 使用 `persist.ace.debug.boundary.enabled`，读写 `true` 与 `false`。`ShowViewUpdates` 使用 `rosen.dirtyregiondebug.enabled`，依据去除空白后的 `6` 判断开启，设置写入 `6` 或 `0`。`ColorCache` 使用 `rosen.drawingCache.enabledDfx`，依据去除空白后的 `1` 判断开启，设置写入 `1` 或 `0`。各开关都只在设备返回包含 `success` 的结果时视为成功，并复用 HDC 失败输出检测、在调用前校验设备 ID。

## 进程与端侧调试服务

[设备调试模块](../crates/device/src/debug.rs) 根据 `ps -ef` 表头定位用户、PID 和命令列，列出应用进程并保留 `:worker` 等进程后缀。选中进程后，调用方在附加前再核对一次 PID、进程名与用户。设备列出进程并不代表允许调试该进程。

`push_file` 要求本地文件存在、设备路径为绝对路径。`exec_shell` 只接受独立的字面量参数。`start_lldb_server` 为每个会话创建独立的临时目录，上传调试服务并将其绑定在设备回环地址，使用就绪管道确认监听。停止时核对服务进程的可执行文件路径，清理该会话的文件。应用签名、设备调试策略和端口权限仍由目标系统检查，失败时返回错误并释放已创建的资源。

签名配置申请调试证书时，`signing_udid` 通过所选设备的 `bm get -u` 获取唯一 UDID。无法识别或结果不唯一时停止申请。设备连接序列号不参与注册。

## 3. 应用 HQF

`DeviceService::apply_patch` 接收设备 ID 与本地 HQF 路径。HDC 将文件发往该设备的独立临时路径，再执行 `bm quickfix -a -f`。设备返回成功后才报告应用完成，失败路径同样尝试清理远端文件。补丁的构建和签名由[构建服务](module-build.md)负责。

## 4. 本地模拟器

从工具栏设备菜单打开「设备管理器 → 本地模拟器」。在右下角选择「新建模拟器」，依次选择硬件、已安装的系统镜像和设备参数。未安装时可先下载。可选机型取决于对应架构的镜像，当前内置目录提供 Phone 与 2in1。启动时需要可用的 HDC 和对应架构的 QEMU。工具栏的设备菜单也可以直接启动已有实例。

### 扩展控制

在「本地模拟器」中点击运行中实例旁的滑杆按钮，或从工具栏的设备菜单进入「扩展控制」。只有当前 IDE 启动且已就绪的实例接受命令。停止实例会结束轨迹回放并断开该会话的控制通道。能力取决于提供方、设备类型、系统 API 和可用命令。面板会标出当前镜像不支持的项目。

- [DevEco 适配器](../crates/device/src/emulator/controls/scenario.rs)读取外部 `Emulator -help` 的公开选项。传感器数值控制取已安装工具支持的参数与其 `sensorList.json` 对应 API 和机型的交集。可用操作包括光照、步数、心率、摇一摇、旋转和不同折叠形态。步行与静止预设分别将步数设为 1000 和 0。
- 支持位置注入的实例可以输入经纬度、可选海拔，或导入 [GPX 轨迹](../crates/device/src/emulator/controls/gpx.rs)。按文档顺序读取 `trkpt` 和 `rtept`，支持 `ele`。文件上限 4 MiB，一次最多 1000 个点。1 倍速每秒发送一个点，可选 2、4、8 倍速及循环。可以暂停、继续或停止，手动设置位置也会结束回放。
- [QEMU 控制通道](../crates/device/src/emulator/qmp.rs)由本机 QEMU 进程连接 IDE 临时绑定的回环端口。网络开关、音量键和电源键经 QMP 发送。断开虚拟网络可能影响 HDC，仍可通过 QMP 重新接通。电池调试、超级省电及导航键依赖镜像的 `BatteryService`、`power-shell` 和 `uitest` 接口。缺少定位注入接口的镜像不能设置位置或播放轨迹。

- [显示控制](../crates/device/src/emulator/controls/display.rs)通过来宾系统的 DisplayManagerService 探测旋转和折叠选项。折叠锁定或命令缺失时不提供对应操作，发送后重新读取屏幕状态。
- [硬件桥接](../crates/device/src/emulator/controls/guest.rs)使用镜像自带的 `/vendor/bin/qemu-hw-bridge`。根据状态和传感器数据开放定位、光照、加速度、陀螺仪、磁场、距离、气压、温度、虚拟相机测试图案和模拟网络延迟。网络延迟表示桥接服务报告的模拟值，实际流量整形取决于镜像。仅支持 QMP 的镜像仍可使用按键和网络开关。
- 创建或编辑 QEMU 实例时可选择使用主机音频设备。下次启动使用 macOS CoreAudio、Windows DirectSound 或 Linux PulseAudio 后端，需要本机 QEMU 构建包含相应驱动。默认关闭。

#### 快照与快速启动

安装 `qemu-img` 后，QEMU 实例使用 [qcow2 差分磁盘](../crates/device/src/emulator/snapshots.rs)保存运行时变更。已有实例以原始磁盘作为基础，差分数据位于实例的 `data/snapshots/` 中。此后仍需保留基础磁盘和 `qemu-img`。清空用户数据会同时移除该实例的快照。

「保存快照」替换快速启动槽位。开启快速启动后，普通启动会恢复该槽位，冷启动跳过恢复。「新建快照」按名称保存独立的内存和磁盘状态，最长 32 字节，可用字母、数字、下划线与连字符。恢复会丢弃保存以来的更改。恢复和删除均需确认。硬件配置、音频后端、加速器、镜像或 QEMU 版本变化可能使快照不兼容。

### 目录与镜像

- 默认目录为平台本地数据目录下的 `open-deveco/emulator`，可用绝对路径 `OPEN_DEVECO_EMULATOR_HOME` 指定。停止所有托管实例后可以在窗口底部更换目录。选择结果写入原默认目录的 `location.json`。原目录的数据保留，切回即可使用。
- [ohos-qemu](https://github.com/harmony-contrib/ohos-qemu/releases) 镜像可放在 `~/.ohos-qemu` 或 `OHOS_QEMU_PREFIX`。支持直接指定包含 `manifest.json` 和 `images/` 的包目录及按版本组织的包。镜像版本使用发行标签，API 优先读取元数据，连接后通过 `const.ohos.apiversion` 确认。
- 启动 IDE 时只扫描本地文件与[内置发行清单](../crates/device/src/emulator/catalog.json)。镜像页可刷新 GitHub Releases，刷新失败时保留已知版本。下载在 `downloads/` 保留部分文件，再次下载可续传。校验长度和 SHA-256 后只提取指定文件，验证清单与磁盘，再发布到 `images/<版本>/<包名>`。不执行压缩包中的脚本。只有本目录中由 IDE 安装且没有实例引用的镜像可以删除。
- 本机 DevEco 适配器扫描 `~/.Huawei/Emulator/deployed`、`HarmonyOSEmulator/deployed` 和平台 Huawei 用户数据目录，也可将 `DEVECO_EMULATOR_HOME` 指向包含各实例子目录的 deployed 目录。适配器读取 `config.ini` 并从已配置 SDK 或本地安装路径查找外部 `Emulator`，不修改、复制或删除用户的 DevEco 配置和镜像。

### 实例与生命周期

1. QEMU 设备配置保存在 `devices/<UUID>/device.json`。每台设备都有独立的 `data/`。克隆复制硬件配置，首次启动生成独立磁盘。停止后可修改配置，数据盘仅允许扩容。清空用户数据会移除实例的可写磁盘，保留配置与基础镜像。
2. 启动时查找 `qemu-system-aarch64` 或 `qemu-system-x86_64`，按宿主架构和支持情况选择 HVF、KVM、WHPX 或 TCG。QEMU 默认从内核启动并保留用户数据，启用快速启动后可恢复兼容的快照。DevEco 的普通启动与冷启动分别使用 `snapshot` 与 `coldboot`。
3. 为每个进程分配回环地址上的空闲端口，执行 `hdc tconn`，并以 `hdc list targets -v` 显示在线为就绪条件。等待超过 180 秒会终止进程并报告错误。启动日志位于 `logs/<ID>.log`，界面显示末尾 64 KiB。停止、重启和 IDE 退出只处理本次托管的进程，不终止用户的 HDC 服务。

### 可选集成测试

前两条命令在临时目录创建独立实例。需要同架构的 Phone 或 2in1 镜像、QEMU 和 HDC，快照测试还需要 `qemu-img`。设置 `OHOS_QEMU_PREFIX` 可限定镜像目录，`OPEN_DEVECO_QEMU_HEADLESS` 关闭 QEMU 图形输出。最后一条命令需要访问上游校验文件。

```sh
OPEN_DEVECO_QEMU_HEADLESS=1 cargo test -p open-deveco-device local_boot_and_hdc -- --ignored --nocapture
OPEN_DEVECO_QEMU_HEADLESS=1 cargo test -p open-deveco-device local_checkpoint_boot -- --ignored --nocapture
cargo test -p open-deveco-device published_catalog_has_digests -- --ignored
```

## 调试应用的数据库与偏好设置

[沙箱检查器](../crates/device/src/inspection/mod.rs)通过包管理器确认所选包为调试版本，文件访问只使用 HDC 的 `shell -b` 和 `file recv/send -b`。未挂载调试目录时，先启动应用。检查器从 EL1 和 EL2 中可访问的 `base`、`database` 子目录查找 RDB、SQLite 格式的 KV 数据库及 XML Preferences，忽略辅助文件和不安全的路径。加密库和非 SQLite 存储需要对应的应用侧数据接口。

打开数据库时复制主文件和 WAL 到私有临时目录，核对传输前后的文件标识、时间和大小。若应用在复制时写入，等写入结束后刷新。只读连接执行单条查询，拒绝修改、附加数据库和扩展加载。快照上限为 256 MiB，每页最多 100 行。刷新表格时重新拉取快照，关闭面板或断开连接时释放快照。

可查看 `sqlite_schema` 中的建表语句和索引，开启实时更新后每三秒刷新当前查询。选中单元格时暂停刷新。CSV 和 JSON 按完整查询结果导出，上限 16 MiB。二进制值以 `base64:` 开头。CSV 会转义可能被电子表格识别为公式的文本，JSON 将列名与行数组分开以保留重复列名。

编辑单元格或执行单条 INSERT、UPDATE、DELETE 后须确认写入。检查器仅对已连接的调试应用 RDB 开放此操作。它先在只读快照中预编译语句并检查授权，再确认设备主文件和 WAL 的版本，用设备自带的 `sqlite3` 执行事务。单元格编辑要求可用的 rowid，并在更新条件中核对原行的全部列。设备缺少命令或文件过期时拒绝写入。设备上的数据库文件和 WAL 始终由 SQLite 管理。部分非 Root 真机允许通过 HDC 读取调试文件，但不允许设备端 SQLite 打开数据库或取得偏好设置锁。这些情况下可以查看快照，对应的写入操作会报告错误。

偏好设置支持增删键、编辑标量和以 JSON 数组形式编辑有类型的 XML 集合。保存时再次检查键、类型和旧值，在设备上取得锁，核对摘要后原子替换文件。缺少锁文件时会以仅限所有者访问的权限创建。保存会修改调试应用的数据，应用内已有的缓存可能需要重新加载。对于频繁写入或无锁的应用，应使用应用自身的数据接口。

## ArkUI-X 部署

Android 目标要求可用的 adb、Android 构建工具和在线设备。APK 安装后按应用进程读取日志。macOS 下使用 xcrun simctl 在已启动的模拟器中安装并运行 iOS 应用。停止运行会结束当前会话的日志采集和应用。已配对且在线的 iOS 设备通过 Xcode 的 `xcrun devicectl` 列出、安装并启动已签名应用。运行时连接应用控制台，停止时中断当前进程。AAB 和 Framework 仅用于构建。

## 性能分析数据源

设备服务通过 HDC 采集电量、应用活动和后台持锁统计。拉取 OOM 转储按指定应用名匹配系统内存泄漏目录中的最新动态堆转储，写入新的本地临时文件。取消或失败时释放中间文件，设备原件保持不变。
