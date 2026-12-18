# 原生工具链共享执行层

[open-deveco-toolchain](../crates/toolchain) 为仓颉、Rust 和 C++ 提供进程与文件发现工具。各适配器单独选择命令、参数与产物，通过 [core](module-core.md) 与桌面宿主协作。共享层不启动语言服务器，也不链接厂商工具。

- [runner.rs](../crates/toolchain/src/runner.rs) 在调用方的后台线程启动命令，使用独立参数和工作目录。两条管道并发读取，按行通过有界通道交给调用方。编译失败仍返回诊断。启动失败、超时和取消返回错误。
- 构建超时为 30 分钟，格式化超时为 15 秒。Unix 给子进程创建独立进程组，Windows 用系统的 `taskkill /T` 终止进程树。格式化使用临时文件句柄隔离输入、标准输出和错误。
- [lib.rs](../crates/toolchain/src/lib.rs) 限制遍历深度与目录数，跳过依赖缓存和符号链接。清单扫描排除构建目录，查找产物时允许进入构建目录。诊断行列从 1 开始。
- 运行 `cargo test -p open-deveco-toolchain -j 1` 可在 Unix 验证收到首条输出后取消长任务。
