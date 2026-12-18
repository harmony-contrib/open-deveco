# 模块文档 `open-deveco-json5-edit`

[编辑器](../crates/json5-edit/src/lib.rs)只处理内存中的 JSON5 字符串。工程和构建模块各自负责文档结构校验、并发修改检查与磁盘写入。

`patch(input: &str, old: &Value, new: &Value) -> Result<String, &'static str>` 使用解析自原文的 `old` 确定变更范围。支持对象字段增删改、具名元素按名称更新、向数组末尾追加字符串或对象。未触及的文本保留原有注释、引号和换行。返回前重新解析并对照 `new`，无法安全表示的改动返回错误。严格 JSON 文件由调用者另行校验。

运行 `cargo test -p open-deveco-json5-edit -j 1` 验证文本编辑。工程向导和签名的集成测试分别位于 `project` 与 `build`。
