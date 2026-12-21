# 原生互操作符号

[`open-deveco-interop`](../crates/interop/src/lib.rs) 只读取调用方提供的源文本。它返回导出名、实现名和 UTF-8 字节范围，供 [C++ 生成器](module-cpp.md) 和 [语言服务](module-lsp.md) 共享。屏蔽注释和字符串时保留原始偏移，编辑器边界使用 UTF-16 行列。

| 来源 | 支持的导出 |
| --- | --- |
| TypeScript 声明 | 导出的函数、函数类型的变量、类、接口、枚举和成员 |
| C++ | `DECLARE_NAPI_FUNCTION`、直接初始化的 `napi_property_descriptor`、`napi_define_class` 和同模块不同源文件中的唯一回调实现 |
| Rust | `#[napi]`、`#[ohos_ability]` 修饰的函数、`#[napi]` 结构体和实现块，包含显式导出别名 |
| 仓颉 | `@Interop[ArkTS]` 修饰的函数和类 |

模块同时提供纯源码签名解析（`declaration_signatures`、`cpp_signatures`、`rust_signatures`、`cangjie_signatures`），提取参数个数、可选/可空性与 `Promise` 返回形状。语言服务在 `types/lib<模块>/index.d.ts` 与原生实现之间执行一致性校验，报告未注册导出或签名不一致（`@interop/unregistered-export`、`@interop/signature-mismatch`），并提供同步更新 `.d.ts` 的 Quick Fix。

在 ArkTS 文件中对 `lib<模块>.so` 或本地包导入的调用执行“转到定义”。语言服务按模块和导出名匹配，优先返回实现，其次是类型声明和注册位置。也可以从原生定义查找 ArkTS 用法。模块名来自类型目录、NAPI 模块名、CMake 共享库目标或 Cargo、CJPM 清单。搜索优先采用编辑器中的未保存文本。

重命名会联动可解析的 ArkTS 调用、类型声明、注册项和实现，保留显式导入别名和共享回调。先在预览中检查跨文件改动。本地包支持 `types`、`typings`、`file:` 依赖和静态转导出。

这里按源码中直接可见的声明和调用匹配。动态属性访问、自定义宏展开及运行时注册需要通过相应工具链进一步确认。
