//! 第一层语言引擎：基于 `oxc_parser` / `oxc_formatter` 的极速 ArkTS/TS 解析、
//! ArkTS Code Linter 静态规则检查、代码格式化与本地补全/悬浮/跳转符号解析。

mod actions;
pub(crate) mod kit;
pub use crate::{postfix, statement, templates};
pub(crate) use actions::configured_actions;
pub(crate) use format::format_with_options;
mod arkts_spacing;
mod sort_imports;
mod styled;
mod wrapping;
pub(crate) use styled::format_styled;
mod complete;
mod constants;
mod folding;
mod format;
mod goto;
mod hover;
mod imports;
pub(crate) use imports::load_doc_text;
pub(crate) mod index;
pub(crate) mod lint;
pub(crate) mod policy;
pub(crate) mod quick;
mod references;
pub(crate) mod resources;
pub(crate) mod rule_docs;
mod snippets;
mod symbols;
mod text;
pub(crate) mod type_info;
pub(crate) mod vision;

pub(crate) use actions::signature_help_indexed;
pub use actions::{code_actions_local, inlay_hints_local, signature_help_local};
pub use complete::{complete_arkts, refine_import_completions};
pub use folding::folding_ranges_arkts;
pub use format::format_source_code;
pub use goto::goto_definition_local;
pub(crate) use goto::goto_indexed;
pub use hover::hover_arkts;
pub(crate) use hover::{documentation_indexed, hover_indexed};
pub use lint::lint_arkts_or_ts;
pub(crate) use references::{references_in_workspace, rename_in_workspace};
pub use references::{references_local, rename_local};
pub use symbols::workspace_symbols_local;
pub use text::byte_offset_to_line_col_1based;

/// Keep native ArkUI parsing consistent with the OXC parser used by arkts-lsp.
pub(crate) fn source_type(
    path: &std::path::Path,
    language: open_deveco_core::LanguageId,
) -> oxc_span::SourceType {
    use oxc_span::SourceType;
    if language == open_deveco_core::LanguageId::ArkTs {
        SourceType::ets()
    } else {
        SourceType::from_path(path).unwrap_or_else(|_| SourceType::ts())
    }
}
