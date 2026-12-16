//! 第一层语言引擎：基于 `oxc_parser` / `oxc_codegen` 的极速 ArkTS/TS 解析、
//! ArkTS Code Linter 静态规则检查、代码格式化与本地补全/悬浮/跳转符号解析。

mod complete;
mod constants;
mod format;
mod goto;
mod hover;
mod imports;
mod lint;
mod symbols;
mod text;

pub use complete::complete_arkts;
pub use format::format_source_code;
pub use goto::goto_definition_local;
pub use hover::hover_arkts;
pub use lint::lint_arkts_or_ts;
pub use text::byte_offset_to_line_col_1based;
