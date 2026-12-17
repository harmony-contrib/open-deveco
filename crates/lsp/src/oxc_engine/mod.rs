//! 第一层语言引擎：基于 `oxc_parser` / `oxc_codegen` 的极速 ArkTS/TS 解析、
//! ArkTS Code Linter 静态规则检查、代码格式化与本地补全/悬浮/跳转符号解析。

mod actions;
mod complete;
mod constants;
mod folding;
mod format;
mod goto;
mod hover;
mod imports;
mod lint;
mod references;
mod resources;
mod snippets;
mod symbols;
mod text;

pub use actions::{code_actions_local, inlay_hints_local, signature_help_local};
pub use complete::{complete_arkts, refine_import_completions};
pub use folding::folding_ranges_arkts;
pub use format::format_source_code;
pub use goto::goto_definition_local;
pub use hover::hover_arkts;
pub use lint::lint_arkts_or_ts;
pub use references::{references_local, rename_local};
pub use symbols::workspace_symbols_local;
pub use text::byte_offset_to_line_col_1based;
