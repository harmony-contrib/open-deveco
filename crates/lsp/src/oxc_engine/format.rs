use open_deveco_core::{CoreError, CoreResult, LanguageId};
use oxc_allocator::Allocator;
use oxc_codegen::{Codegen, CodegenOptions};
use oxc_parser::Parser;
use oxc_span::SourceType;

use super::text::strip_simple_strings;

/// 格式化 TypeScript / ArkTS / C++ 源码：
/// - 纯 TS 且无语法错误且不含评论时可由 `oxc_codegen` 规范生成，或采用保留 ArkTS 语法与注释的结构化缩进器。
pub fn format_source_code(language: LanguageId, content: &str) -> CoreResult<String> {
    if language == LanguageId::TypeScript && !content.contains("//") && !content.contains("/*") {
        let allocator = Allocator::default();
        let ret = Parser::new(&allocator, content, SourceType::ts()).parse();
        if ret.diagnostics.is_empty() {
            let built = Codegen::new()
                .with_options(CodegenOptions::default())
                .build(&ret.program);
            if !built.code.is_empty() {
                return Ok(built.code);
            }
        } else {
            return Err(CoreError::InvalidInput(format!(
                "cannot format TypeScript with {} syntax error(s)",
                ret.diagnostics.len()
            )));
        }
    }

    Ok(format_brace_indented(content, 2))
}

fn format_brace_indented(content: &str, indent_width: usize) -> String {
    let mut out = Vec::new();
    let mut depth: usize = 0;

    for raw in content.lines() {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            if out.last().is_some_and(|l: &String| !l.is_empty()) {
                out.push(String::new());
            }
            continue;
        }

        let leading_closes = trimmed
            .chars()
            .take_while(|&c| c == '}' || c == ')' || c == ']')
            .count();
        let line_depth = depth.saturating_sub(leading_closes);
        let indent = " ".repeat(line_depth * indent_width);
        out.push(format!("{indent}{trimmed}"));

        let code = strip_simple_strings(trimmed);
        let opens = code.chars().filter(|&c| c == '{').count();
        let closes = code.chars().filter(|&c| c == '}').count();
        depth = depth.saturating_add(opens).saturating_sub(closes);
    }

    while out.last().is_some_and(|l| l.is_empty()) {
        out.pop();
    }
    let mut joined = out.join("\n");
    if !joined.is_empty() {
        joined.push('\n');
    }
    joined
}
