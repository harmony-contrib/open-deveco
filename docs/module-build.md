# 构建与依赖管理

[BuildRunner](../crates/build/src/service.rs) 实现核心层的 `BuildService`。工程扫描由 project 负责，UI 在发起任务时取一份配置快照。构建服务只读取请求和构建所需的磁盘文件。

## 工具链

在设置的「SDK 与工具链」中配置 HarmonyOS SDK、Node.js 和 Arkdown。可通过 `npm install -g @ohos-rs/arkdown` 安装 CLI。macOS 从 Finder 启动时若无法解析命令，请为 Node.js 和 Arkdown 选择绝对路径。应用打包使用 Arkdown，依赖管理已内置。工具链中的 Rust 原生构建路径仅用于独立的 `ohpm-rs build`，Stage 预览路径仅用于 SDK 的 `PreviewBuild`。

## 同步与依赖事务

- [ohpm_rs.rs](../crates/build/src/ohpm_rs.rs) 在任务线程上创建 Tokio 运行时，读取工程与用户配置，调用 `ohpm_core::install::{install, update, uninstall}`。不需要在 PATH 中安装包管理器。项目自己的生命周期钩子仍由上游库处理。
- 工程同步在存在根清单时使用项目作用域和 `all` 选项，再执行 `arkdown check`。上一步失败或被取消时不会启动下一步。独立模块安装使用 `ModuleScope::Package`。用户启用私服时将 registry 传入本次操作。
- 包窗口将生产、开发、动态依赖映射为三个互斥的保存选项。指定版本通过安装请求更新，「更新依赖」按声明范围更新当前模块。库的卸载操作覆盖所有分组，发现同名包跨组时提示用户单独编辑清单。编辑器已修改的清单不会被后台刷新覆盖。
- 依赖版本和授权范围见 [DEPENDENCIES.md](../DEPENDENCIES.md)。依赖解析的取消和五分钟超时在异步让出执行权时生效，无法抢占库内部的同步操作。

## 构建

[arkdown.rs](../crates/build/src/arkdown.rs) 按参数数组构造单次命令。以模块逻辑名称为 entry 的工程为例。

```sh
arkdown check --project . --module entry --target hap
arkdown build --project . --target hap --product pro --build-target-name lite --mode release --clearScreen false --module entry
arkdown clean --project .
```

HAP、HSP 和 HAR 使用模块名，APP 使用工程范围。重建先执行 clean，成功后继续构建原目标。关闭缓存对应 `--no-cache`。并行度通过 `RAYON_NUM_THREADS` 和 `CMAKE_BUILD_PARALLEL_LEVEL` 传给读取这些变量的工具。额外参数使用 shell-words 分词，不通过 shell 启动。环境变量仅传给当前 Arkdown 子进程。

[runner.rs](../crates/build/src/runner.rs) 负责流式日志、超时及取消。[parser.rs](../crates/build/src/parser.rs) 解析编译诊断与本轮产物，结合模块实际 srcPath、product 和 target 定位输出。选中「要求签名产物」后优先使用 Arkdown 已签名的产物，必要时由 [signing.rs](../crates/build/src/signing.rs) 根据产品的 signingConfig 用 hapsigner 对 HAP/HSP 补签。缺少签名材料时报告错误。APP 依赖 Arkdown 完成签名。

### Hot Reload

在调试 HAP 的配置窗口选择 Hot Reload 并启动监听，构建服务会执行带有 `--action hot-reload-build` 的 Arkdown 命令。保存源码时，Arkdown 在模块的 `build/<product>/open-deveco/<target>/patch` 下生成补丁。监听最长持续一小时，可从顶部或构建面板停止。此流程只生成本地补丁，尚未向设备推送。

[hot_reload.rs](../crates/build/src/hot_reload.rs) 优先使用模块已有的 `build/config/buildConfig.json`，其中须包含有效的热重载配置。文件不存在时为本次监听临时创建，退出时仅清理内容仍与创建时一致的临时文件。

## 当前工具边界

Arkdown 0.1.7 支持 debug、release 和 test。工程声明的其他模式原样传递，失败时保留 CLI 诊断。关闭「要求签名产物」只改变产物优先级，不能禁止 CLI 读取签名配置。上游跟踪了[原子化服务校验](https://github.com/richerfu/arkdown/issues/32)、[自定义模式](https://github.com/richerfu/arkdown/issues/33)、[签名策略](https://github.com/richerfu/arkdown/issues/34)与 [DebugLine](https://github.com/richerfu/arkdown/issues/35)。

原子保存产生的临时文件可能被监听器判为缺失的源文件，见 [Arkdown #36](https://github.com/richerfu/arkdown/issues/36)。

本地回归执行 `cargo test --locked -p open-deveco-build -j 1 -- --test-threads=1`。测试使用临时工程、文件依赖和可记录参数的测试工具，独立验证作用域、错误中止、签名与输出定位。实机运行仍需可用的 HDC 设备及匹配签名。
