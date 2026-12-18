# 仓颉子工程

[CangjieManager](../crates/cj/src/lib.rs) 在配置的 SDK、`CANGJIE_HOME` 和系统 `PATH` 中检索 `cjc`、`cjpm`、`cjfmt` 和 `LSPServer`。可执行文件分别位于 `bin`、`tools/bin` 或工具链根目录。配置的 SDK 根目录会通过子进程的 `CANGJIE_HOME` 传给工具与服务。语言服务由 [LSP 模块](module-lsp.md) 托管。

从构建菜单选择目标 `cjpm.toml`，即可在对应目录执行 `cjpm build`、`cjpm test` 或 `cjpm clean`。执行前解析 TOML，识别 `[package]` 与 `[workspace]`，报告清单错误。构建日志列出包含 `@Interop[ArkTS]` 的仓颉源文件，忽略注释和普通字符串。绑定识别是词法检查，实际产物由项目工具链生成。编译诊断支持单行位置和带 `==>` 的多行定位。

格式化把当前缓冲区写入单独的临时目录，使用 [cjfmt 单文件模式](https://docs.cangjie-lang.cn/cjnative/tools/source_zh_cn/tools/cjfmt_manual.html) 的 `-f input.cj -o output.cj`，结果只回写编辑器。

执行 `cargo test -p open-deveco-cj -j 1` 验证清单、互操作声明和诊断。Unix 测试还通过模拟可执行文件验证三种操作、格式化输出与磁盘源文件隔离。
