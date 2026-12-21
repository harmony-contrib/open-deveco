# 仓颉子工程

[CangjieManager](../crates/cj/src/lib.rs) 在配置的 SDK、`CANGJIE_HOME` 和系统 `PATH` 中检索 `cjc`、`cjpm`、`cjfmt` 和 `LSPServer`。可执行文件分别位于 `bin`、`tools/bin` 或工具链根目录。配置的 SDK 根目录会通过子进程的 `CANGJIE_HOME` 传给工具与服务。语言服务由 [LSP 模块](module-lsp.md) 托管。

从构建菜单选择目标 `cjpm.toml`，即可在对应目录执行 `cjpm build`、`cjpm test` 或 `cjpm clean`。构建按模块的 `abiFilters` 分别传入 `--target aarch64-linux-ohos` 或 `--target x86_64-linux-ohos`，默认使用前者。测试和清理沿用项目配置。执行前解析 TOML，识别 `[package]` 与 `[workspace]`，报告清单错误。构建日志列出包含 `@Interop[ArkTS]` 的仓颉源文件，忽略注释和普通字符串。绑定识别是词法检查，实际产物由项目工具链生成。编译诊断支持单行位置和带 `==>` 的多行定位。

格式化把当前缓冲区写入单独的临时目录，使用 [cjfmt 单文件模式](https://docs.cangjie-lang.cn/cjnative/tools/source_zh_cn/tools/cjfmt_manual.html) 的 `-f input.cj -o output.cj`，结果只回写编辑器。

## 发布互操作包

选择带 `[package]` 的 `cjpm.toml` 并执行“生成绑定”。工程需要包含 `@Interop[ArkTS]` 源文件，并配置好由 `cjpm build` 产生声明和动态库的编译选项。生成器从 `target`、`dist` 或 `build` 中读取包对应的 `<包名>.d.ts`、`lib<包名>.d.ts` 或同名包目录中的 `index.d.ts`，以及 `lib<包名>.so`。

优先使用最近的宿主模块。原生工程与应用并列时，依据工程清单选择唯一的入口模块。所有目标构建成功后才会发布。声明和类型包清单位于 `types/lib<包名>`，动态库按 ELF 架构放到 `libs/<ABI>`。模块依赖使用 `file:./types/lib<包名>`。已有依赖指向其他位置、目标文件不属于生成器、同一 ABI 存在多个输出或跨架构声明不一致时停止同步。
