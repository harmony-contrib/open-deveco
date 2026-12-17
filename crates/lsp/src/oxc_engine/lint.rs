use std::path::Path;

use open_deveco_core::{Diagnostic, DiagnosticSeverity, LanguageId};
use oxc_allocator::Allocator;
use oxc_parser::{ParseOptions, Parser};
use oxc_span::SourceType;

use super::text::{byte_offset_to_line_col_1based, strip_simple_strings};

/// 对 `.ets` 做等字节长度的 ArkTS `struct` 语法预归一化（保持行列与字节偏移完全一致）。
fn preprocess_arkts_for_oxc(source: &str) -> String {
    // Replace top-level/decorated `struct <Name>` with `class  <Name>` (exact same byte length = 7!)
    // wait: "struct" = 6 bytes, "class " = 6 bytes -> exact 1:1 byte-for-byte replacement!
    let bytes = source.as_bytes();
    let mut out = source.to_owned();
    let out_bytes = unsafe { out.as_bytes_mut() };

    let mut i = 0;
    while i + 7 <= bytes.len() {
        if &bytes[i..i + 6] == b"struct" {
            let prev_ok = i == 0 || (!bytes[i - 1].is_ascii_alphanumeric() && bytes[i - 1] != b'_');
            let next_ok = bytes[i + 6].is_ascii_whitespace();
            if prev_ok && next_ok {
                out_bytes[i..i + 6].copy_from_slice(b"class ");
                i += 6;
                continue;
            }
        }
        i += 1;
    }
    out
}

/// 判断该语法错误行是否为 ArkUI DSL 尾随闭包语法（如 `Column() { ... }` / `Row({ ... }) { ... }`）导致的 TS 误报。
fn is_arkui_trailing_builder_line(source: &str, line_1based: u32) -> bool {
    let Some(line_text) = source.lines().nth(line_1based.saturating_sub(1) as usize) else {
        return false;
    };
    let trimmed = line_text.trim();
    // Examples: `Column() {`, `Column({ space: 12 }) {`, `ForEach(...) {`, `NavDestination() {`
    if let Some(before_brace) = trimmed.strip_suffix('{') {
        let before = before_brace.trim_end();
        if before.ends_with(')') {
            let first_ident = before
                .split('(')
                .next()
                .unwrap_or("")
                .trim();
            if !first_ident.is_empty()
                && !matches!(
                    first_ident,
                    "if" | "else if" | "for" | "while" | "switch" | "catch" | "function"
                )
            {
                return true;
            }
        }
    }
    false
}

/// 运行 `oxc_parser` + ArkTS Code Linter 检查，返回精确行列号诊断列表。
pub fn lint_arkts_or_ts(path: &Path, language: LanguageId, content: &str) -> Vec<Diagnostic> {
    let mut diags = Vec::new();
    let is_ets = language == LanguageId::ArkTs;
    let normalized = if is_ets {
        preprocess_arkts_for_oxc(content)
    } else {
        content.to_owned()
    };

    let allocator = Allocator::default();
    let source_type = SourceType::ts().with_jsx(false);
    let ret = Parser::new(&allocator, &normalized, source_type)
        .with_options(ParseOptions {
            parse_regular_expression: true,
            ..ParseOptions::default()
        })
        .parse();

    for err in &ret.diagnostics {
        let offset = err
            .labels
            .first()
            .map(|l| l.offset() as usize)
            .unwrap_or(0);
        let (line, column) = byte_offset_to_line_col_1based(content, offset);
        if is_ets && is_arkui_trailing_builder_line(content, line) {
            continue;
        }
        let msg = err.to_string();
        if is_ets && msg.contains("Expected `;` or line break") && line > 1 {
            // ArkUI trailing closure blocks can occasionally spill onto the next line's `}`
            if is_arkui_trailing_builder_line(content, line - 1) {
                continue;
            }
        }
        diags.push(Diagnostic {
            file: path.to_path_buf(),
            line,
            column,
            severity: DiagnosticSeverity::Error,
            code: err
                .code
                .is_some()
                .then(|| err.code.to_string())
                .or_else(|| Some("oxc-parse".to_owned())),
            message: msg,
            range: None,
        });
    }

    // ArkTS Code Linter 规则检查
    run_arkts_lint_rules(path, is_ets, content, &mut diags);
    diags
}

fn run_arkts_lint_rules(
    path: &Path,
    is_ets: bool,
    content: &str,
    out: &mut Vec<Diagnostic>,
) {
    let mut has_entry = false;
    let mut has_build = false;
    let mut entry_line = 1u32;

    for (idx, raw_line) in content.lines().enumerate() {
        let line_num = (idx + 1) as u32;
        let trimmed = raw_line.trim();
        if trimmed.starts_with("//") || trimmed.starts_with('*') || trimmed.starts_with("/*") {
            if trimmed.contains("@ts-ignore") {
                out.push(Diagnostic {
                    file: path.to_path_buf(),
                    line: line_num,
                    column: 1,
                    severity: DiagnosticSeverity::Warning,
                    code: Some("arkts-no-ts-ignore".to_owned()),
                    message: "Avoid '@ts-ignore' in ArkTS/TypeScript; use explicit types instead."
                        .to_owned(),
                        range: None,
                    });
            }
            continue;
        }

        if trimmed.starts_with("@Entry") {
            has_entry = true;
            entry_line = line_num;
        }
        if trimmed.contains("build()") || trimmed.contains("build ()") {
            has_build = true;
        }

        // Strip quoted strings roughly before token heuristics
        let code_only = strip_simple_strings(raw_line);

        if let Some(col) = find_keyword_token(&code_only, "var") {
            out.push(Diagnostic {
                file: path.to_path_buf(),
                line: line_num,
                column: col,
                severity: DiagnosticSeverity::Error,
                code: Some("arkts-no-var".to_owned()),
                message: "Use 'let' or 'const' instead of 'var' (arkts-no-var).".to_owned(),
                range: None,
            });
        }

        if is_ets {
            if let Some(col) = find_type_annotation_keyword(&code_only, "any") {
                out.push(Diagnostic {
                    file: path.to_path_buf(),
                    line: line_num,
                    column: col,
                    severity: DiagnosticSeverity::Warning,
                    code: Some("arkts-no-any-unknown".to_owned()),
                    message: "Explicit 'any' violates strict ArkTS typing (arkts-no-any-unknown)."
                        .to_owned(),
                        range: None,
                    });
            }
        }

        if let Some(col) = find_loose_equality(&code_only) {
            out.push(Diagnostic {
                file: path.to_path_buf(),
                line: line_num,
                column: col,
                severity: DiagnosticSeverity::Warning,
                code: Some("arkts-no-loose-eq".to_owned()),
                message: "Prefer strict equality ('===' / '!==') over '==' / '!='.".to_owned(),
                range: None,
            });
        }
    }

    if is_ets && has_entry && !has_build {
        out.push(Diagnostic {
            file: path.to_path_buf(),
            line: entry_line,
            column: 1,
            severity: DiagnosticSeverity::Error,
            code: Some("arkui-entry-build".to_owned()),
            message: "@Entry component must define a 'build()' method.".to_owned(),
            range: None,
        });
    }
}

fn find_keyword_token(line: &str, kw: &str) -> Option<u32> {
    let bytes = line.as_bytes();
    let kw_bytes = kw.as_bytes();
    let mut i = 0;
    while i + kw_bytes.len() <= bytes.len() {
        if &bytes[i..i + kw_bytes.len()] == kw_bytes {
            let prev_ok = i == 0 || (!bytes[i - 1].is_ascii_alphanumeric() && bytes[i - 1] != b'_');
            let next_ok = i + kw_bytes.len() == bytes.len()
                || (!bytes[i + kw_bytes.len()].is_ascii_alphanumeric()
                    && bytes[i + kw_bytes.len()] != b'_');
            if prev_ok && next_ok {
                return Some(i as u32 + 1);
            }
        }
        i += 1;
    }
    None
}

fn find_type_annotation_keyword(line: &str, kw: &str) -> Option<u32> {
    let bytes = line.as_bytes();
    let kw_bytes = kw.as_bytes();
    let mut i = 0;
    while i + kw_bytes.len() <= bytes.len() {
        if &bytes[i..i + kw_bytes.len()] == kw_bytes {
            let prev_ok = i == 0 || (!bytes[i - 1].is_ascii_alphanumeric() && bytes[i - 1] != b'_');
            let next_ok = i + kw_bytes.len() == bytes.len()
                || (!bytes[i + kw_bytes.len()].is_ascii_alphanumeric()
                    && bytes[i + kw_bytes.len()] != b'_');
            if prev_ok && next_ok {
                let prefix = line[..i].trim_end();
                if prefix.ends_with(':') || prefix.ends_with("as") {
                    return Some(i as u32 + 1);
                }
            }
        }
        i += 1;
    }
    None
}

fn find_loose_equality(line: &str) -> Option<u32> {
    let bytes = line.as_bytes();
    for i in 0..bytes.len().saturating_sub(1) {
        let pair = &bytes[i..i + 2];
        if pair == b"==" || pair == b"!=" {
            let next_is_eq = bytes.get(i + 2) == Some(&b'=');
            let prev_is_eq = i > 0 && (bytes[i - 1] == b'=' || bytes[i - 1] == b'!');
            if !next_is_eq && !prev_is_eq {
                return Some(i as u32 + 1);
            }
        }
    }
    None
}
