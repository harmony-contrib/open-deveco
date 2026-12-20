# 原生互操作符号

[`open-deveco-interop`](../crates/interop/src/lib.rs) 只读取调用方提供的源文本。它返回导出名、实现名和 UTF-8 字节范围，供 [C++ 生成器](module-cpp.md) 和 [语言服务](module-lsp.md) 共享。屏蔽注释和字符串时保留原始偏移，编辑器边界使用 UTF-16 行列。

| 来源 | 支持的导出 |
| --- | --- |
| TypeScript 声明 | 导出的函数、函数类型的变量 |
| C++ | `DECLARE_NAPI_FUNCTION`、直接初始化的 `napi_property_descriptor` 和同文件回调 |
| Rust | `#[napi]`、`#[ohos_ability]` 修饰的函数，包含显式导出别名 |
| 仓颉 | `@Interop[ArkTS]` 修饰的函数 |

模块同时提供纯源码签名解析（`declaration_signatures`、`cpp_signatures`、`rust_signatures`、`cangjie_signatures`），提取参数个数、可选/可空性与 `Promise` 返回形状。语言服务在 `types/lib<模块>/index.d.ts` 与原生实现之间执行一致性校验，报告未注册导出或签名不一致（`@interop/unregistered-export`、`@interop/signature-mismatch`），并提供同步更新 `.d.ts` 的 Quick Fix。

在 ArkTS 文件中对 `lib<模块>.so` 导入的调用执行“转到定义”。语言服务按模块和导出名匹配，优先返回实现，其次是类型声明和注册位置。也可以从原生定义查找 ArkTS 用法。模块名来自类型目录、NAPI 模块名、CMake 共享库目标或 Cargo、CJPM 清单。搜索优先采用编辑器中的未保存文本。

这里按源码中直接可见的声明和调用匹配。动态属性访问、自定义宏展开及运行时注册需要通过相应工具链进一步确认。
