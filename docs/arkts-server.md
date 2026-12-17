# 构建并随桌面版分发 ArkTS 语言服务

桌面版通过标准输入输出启动独立的 `arkts-lsp --stdio`。服务来自 [oxk-zed 的原生服务 crate](https://github.com/harmony-contrib/oxk-zed/tree/177d6cc78a15005bae6455f79c33510a61fd5058/crates/arkts-lsp)，使用 OXC 和 tsrs。[构建脚本](../scripts/build-arkts-lsp.sh) 只构建该原生程序。IDE 本身和 Zed 插件组件各自独立构建。

## 依赖一致性

IDE 与服务是独立进程。IDE 的离线解析和格式化通过 Cargo 的 `rev` 锁定 OHOS OXC。服务按 oxk-zed 的 `Cargo.lock` 构建，使用同一提交的 `oxc_parser`、`oxc_span`、`oxc_allocator`，以及 OHOS tsrs `fd5328b1`。每次构建服务前脚本都会核对两个锁文件中所有 `oxc_*` 包的来源、提交和重复项。单独发布到 crates.io 的 `oxc_index` 也要匹配版本与校验值，当前锁定为 5.0.0。升级时同时更新 IDE 的工作区依赖、锁文件以及脚本中的 oxk-zed 提交。

```sh
scripts/build-arkts-lsp.sh --source ../../ohos-rs/oxk-zed --check-locks
cargo tree --locked -i oxc_span
```

服务首次启动会扫描系统资源文件。开发模式对 `arkts-services` 启用优化，减少安装了大型 SDK 时的初始化等待。`cargo build` 单独构建 IDE，只有下方的安装脚本会生成和放置服务。外部 `oxk` 与 `clangd` 由本机提供。

## 开发环境

从本仓库根目录执行。准备 Git、Python 3.11 或更新版本、Rust 1.100 或更新版本及目标平台所需的本地 C 编译工具。脚本从 IDE 根目录运行 Cargo，因此使用当前生效的 Rust 工具链。通过 rustup 管理工具链时可以给命令加上 `RUSTUP_TOOLCHAIN=stable` 选择已安装的稳定版。

使用自己的可信检出目录时，脚本读取该目录当前源码和 `Cargo.lock`。本地改动会参与构建。下例假设工作目录与本仓库相对位置为 `../../ohos-rs/oxk-zed`。

```sh
scripts/build-arkts-lsp.sh --source ../../ohos-rs/oxk-zed --profile dev
target/debug/arkts-lsp --version
cargo build -p open-deveco-desktop -j 1
target/debug/open-deveco
```

省略 `--source` 时，首次执行会从上游获取固定提交。脚本检查缓存检出的提交和工作树状态，拒绝使用被修改的缓存。依赖由该提交的锁文件固定，Cargo 使用 `--locked -p arkts-lsp --bin arkts-lsp -j 1`。离线构建还需要预先准备该版本所需的 Cargo Git 和注册表缓存。

```sh
scripts/build-arkts-lsp.sh --profile release
target/release/arkts-lsp --version
scripts/build-arkts-lsp.sh --profile release --offline
```

| 来源 | 固定提交 |
| --- | --- |
| [oxk-zed](https://github.com/harmony-contrib/oxk-zed/tree/177d6cc78a15005bae6455f79c33510a61fd5058) | `177d6cc78a15005bae6455f79c33510a61fd5058` |
| [OXC](https://github.com/ohos-rs/oxc/tree/1526b2c932d211c25d85dd172018889d0aeda776) | `1526b2c932d211c25d85dd172018889d0aeda776` |
| [tsrs](https://github.com/ohos-rs/tsrs/tree/fd5328b12436fdc044724fcfe1cb8896351cd46a) | `fd5328b12436fdc044724fcfe1cb8896351cd46a` |

默认 `dev` 输出到 `target/debug`，`release` 输出到 `target/release`，中间产物放在 `target/arkts-lsp`。指定 `CARGO_TARGET_DIR` 可整体替换 `target`。指定 `--output-dir DIR` 则把可执行文件放到该目录本身，适合向已经生成的应用分发目录追加服务。脚本使用 Cargo 报告的实际可执行文件路径，按平台保留 `.exe` 后缀。安装时使用同目录下的临时文件和原子替换。已有 IDE 会话可能仍使用旧进程，重新启动后再验证新版本。

## 发现与联调

[原生服务发现逻辑](../crates/lsp/src/jsonrpc/discovery.rs) 优先采用宿主通过 `with_arkts_lsp` 固定的绝对路径。未显式固定时，依次查找环境变量 `ARKTS_LSP_PATH`、IDE 可执行文件同目录和 `PATH`。使用绝对路径可以临时验证另一份可信构建。

```sh
ARKTS_LSP_PATH="$PWD/target/release/arkts-lsp" target/debug/open-deveco
```

在 IDE 配置 SDK 根目录后打开包含 `.ets` 文件的工程，检查补全、定义跳转及诊断。IDE 将 SDK 和可用的 HMS 声明目录通过初始化参数传给服务。服务进程享有当前用户的本地权限，请从可信源码构建。脚本不下载或捆绑鸿蒙 SDK。

## 真实进程回归

先构建开发版服务。下面三条命令分别验证 ArkTS、TS、JS、JSON5 的类型与资源能力，oxk 格式化和 lint，以及 LLVM 的 C/C++ 能力。测试使用独立临时工程。后两条命令需要本机已安装相应程序。

```sh
ARKTS_LSP_PATH="$PWD/target/debug/arkts-lsp" cargo test -p open-deveco-lsp --test arkts_lsp -j 1 -- --ignored --test-threads=1
OXK_PATH="$(command -v oxk)" cargo test -p open-deveco-lsp --test oxk -j 1 -- --ignored --test-threads=1
cargo test -p open-deveco-lsp --test clangd -j 1 -- --ignored --test-threads=1
```

`.ets` 离线语法模式与 oxk-zed 一致，使用 `SourceType::ets()`。不自动切换到 `ets-static`。没有可用的语言服务时，IDE 仍可解析 ArkUI、格式化和执行本地规则，工程级类型检查需要 tsrs。

## macOS 应用包

[打包脚本](../scripts/package-macos.sh) 使用 [桌面打包清单](../crates/desktop/nsh.json) 的应用名和包标识。需要在目标 Mac 上安装 NSH CLI 0.10.0、Rust、Python 3.11 或更新版本和 Xcode 命令行工具。以下两种方式任选一种。第一条使用固定提交，第二条使用指定的可信本地源码和输出目录。

```sh
scripts/package-macos.sh
scripts/package-macos.sh --source ../../ohos-rs/oxk-zed --out .nsh/out
```

NSH 0.10.0 默认生成未签名的 macOS 应用。脚本先在临时目录执行 `nsh package` 并传入 `--sign -` 进行本机临时签名，接着将发布版服务安装到 `Open-DevEco.app/Contents/MacOS`。签名服务后，脚本保留宿主的权限声明并重新签名应用。只有 `codesign --verify --deep --strict` 和服务版本检查都通过后，才替换对应包标识的旧应用。默认产物为 `.nsh/out/Open-DevEco.app`，可以直接检查其中的服务。

```sh
.nsh/out/Open-DevEco.app/Contents/MacOS/arkts-lsp --version
```

`--offline` 要求已有源代码与 Cargo 缓存。该脚本面向当前 Mac 的架构，不执行公证或上传。若打包多架构应用，需为各目标架构分别构建服务并在签名前合并，或按架构分别分发。对外发布时按项目的正式签名和公证流程处理嵌入的可执行文件和外层应用。

## 许可证

脚本从实际构建的源码中复制 oxk-zed 的 MIT 许可证、OXC 的 MIT 许可证和第三方声明，以及 tsrs 的 Apache-2.0 许可证和 `NOTICE`。通常输出在程序旁的 `arkts-lsp-licenses/`，macOS 应用包内则为 `Contents/Resources/arkts-lsp-licenses/`。发布时保留这些文件并复核其余传递依赖的声明。宿主的 GPL-3.0 许可证见[仓库根目录](../LICENSE)。
