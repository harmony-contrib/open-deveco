# HarmonyOS 原生宿主

[open-deveco-harmonyos](../crates/harmonyos/src/lib.rs) 把共享的欢迎页和工作区挂载到 ArkUI。入口由 [EntryAbility](../crates/harmonyos/template/EntryAbility.ets) 和 [Index](../crates/harmonyos/template/Index.ets) 组成。页面创建 NSH 表面，运行链接到动态库的 Rust 根组件，处理返回事件并在离开时释放表面。

## 本地能力

| 功能 | 端侧实现 |
| --- | --- |
| 打开工程和编辑 | 使用应用内目录选择器访问有权读写的目录，可通过“浏览”调用系统选择器。项目服务复用文件树、搜索、保存和最近项目功能 |
| 配置和日志 | 使用 Ability 的 `filesDir`。项目数据库位于 `open-deveco/projects.db`，日志写入 `open-deveco/logs` |
| 语法和诊断 | 内置 Tree-sitter 语法高亮，OXC 和 JSON5 检查均在应用内完成。不会启动语言服务器或 Wasm 语法子进程 |
| 预览 | 应用内解析 ArkUI 结构，不启动桌面 SDK 的预览器 |
| 桌面工具 | [沙箱适配层](../crates/harmonyos/src/sandbox.rs) 对桌面 SDK 管理、构建、设备桥接、本地终端、调试器和采样等操作返回能力不可用。需要远端能力时可在装配层替换服务 |

新建工程默认保存在 `filesDir/OpenDevEcoProjects`。选择“打开项目”后，点击子目录进入，也可以输入绝对路径并按回车。确认目录后加载工程。系统支持选择外部文件夹时，可通过“浏览”请求访问，应用不会申请全盘读写权限。卸载应用前请备份沙箱内的工程。

`open-deveco-ui` 的 `terminal` 特性用于带本地终端的宿主。桌面宿主显式启用，独立构建鸿蒙宿主时关闭。UI 通过 `embedded_app` 挂载到宿主已有的窗口中，二级窗口由 NSH 处理。

## 构建 ARM64 动态库

准备 Rust 的 OHOS 标准库、HarmonyOS SDK 的 Native 工具链、[ohpm-rs](module-rs.md) 0.7 或更高版本和 Python 3。将 `OHOS_NDK_HOME` 指向 SDK 中包含 `llvm` 和 `sysroot` 的 `native` 目录。在仓库根目录执行下列命令。

```sh
rustup target add aarch64-unknown-linux-ohos
ohpm-rs build --arch arm64 -p open-deveco-harmonyos \
  --sdk-native "$OHOS_NDK_HOME" --dist target/harmonyos-dist \
  --soname libnsh_platform_harmonyos.so -- --locked -j 1
```

## 生成宿主工程

[工程生成器](../crates/harmonyos/stage.py) 使用 Cargo 锁定版本的 NSH 工程模板和 ArkTS 运行库。生成的工程不含证书与签名配置。请传入新的目标目录，避免覆盖已定制的工程。在项目根目录传入上一步生成的 ARM64 动态库。

```sh
python3 crates/harmonyos/stage.py target/harmonyos-app \
  --library target/harmonyos-dist/arm64-v8a/libopen_deveco_harmonyos.so
cd target/harmonyos-app
ohpm-rs install
```

在 DevEco Studio 中打开生成的工程，选中 `entry`。在 Project Structure 中为应用配置匹配的开发签名，再运行到 2in1 设备或模拟器。工程中的 `entry/libs/arm64-v8a/libnsh_platform_harmonyos.so` 必须与 ArkTS 侧使用同一版本的 NSH。仅查看 ArkTS 模板时可省略 `--library`，这种工程在运行前仍要补齐动态库。

## 无头测试

```sh
cargo test -p open-deveco-harmonyos -j 1 -- --test-threads=1
```
