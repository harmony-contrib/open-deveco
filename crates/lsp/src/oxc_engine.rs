//! 第一层语言引擎：基于 `oxc_parser` / `oxc_codegen` 的极速 ArkTS/TS 解析、
//! ArkTS Code Linter 静态规则检查、代码格式化与本地补全/悬浮/跳转符号解析。

use std::path::{Path, PathBuf};

use open_deveco_core::{
    CompletionItem, CompletionKind, CoreError, CoreResult, Diagnostic, DiagnosticSeverity,
    HoverInfo, LanguageId, LocationLink, TextPosition, TextRange,
};
use oxc_allocator::Allocator;
use oxc_codegen::{Codegen, CodegenOptions};
use oxc_parser::{ParseOptions, Parser};
use oxc_span::SourceType;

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

pub fn byte_offset_to_line_col_1based(source: &str, byte_offset: usize) -> (u32, u32) {
    let clamped = byte_offset.min(source.len());
    let prefix = &source[..clamped];
    let mut line = 1u32;
    let mut last_nl = 0usize;
    for (idx, b) in prefix.bytes().enumerate() {
        if b == b'\n' {
            line += 1;
            last_nl = idx + 1;
        }
    }
    let col = prefix[last_nl..].chars().count() as u32 + 1;
    (line, col)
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
        });
    }
}

fn strip_simple_strings(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut quote: Option<char> = None;
    let mut escape = false;
    for ch in line.chars() {
        if escape {
            escape = false;
            out.push(' ');
            continue;
        }
        if let Some(q) = quote {
            if ch == '\\' {
                escape = true;
            } else if ch == q {
                quote = None;
            }
            out.push(' ');
            continue;
        }
        if ch == '\'' || ch == '"' || ch == '`' {
            quote = Some(ch);
            out.push(' ');
        } else {
            out.push(ch);
        }
    }
    out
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

/// 从源码与已打开文档中提取当前词前缀并生成 ArkTS / ArkUI 补全建议。
pub fn complete_arkts(
    current_path: &Path,
    content: &str,
    pos: TextPosition,
    open_docs: &[(PathBuf, String)],
) -> Vec<CompletionItem> {
    if let Some(spec_prefix) = extract_import_specifier_prefix(content, pos) {
        return complete_import_specifiers(current_path, &spec_prefix);
    }

    let (prefix, trigger_char) = extract_completion_prefix(content, pos);
    let mut items = Vec::new();

    if trigger_char == Some('@') || prefix.starts_with('@') {
        for (label, doc) in ARKTS_DECORATORS {
            items.push(CompletionItem {
                label: (*label).to_owned(),
                kind: CompletionKind::Keyword,
                detail: Some("ArkUI Decorator".to_owned()),
                documentation: Some((*doc).to_owned()),
                insert_text: Some(label.trim_start_matches('@').to_owned()),
            });
        }
    } else if trigger_char == Some('.') {
        for (label, snippet, doc) in ARKUI_CHAIN_METHODS {
            items.push(CompletionItem {
                label: (*label).to_owned(),
                kind: CompletionKind::Method,
                detail: Some("ArkUI CommonAttr".to_owned()),
                documentation: Some((*doc).to_owned()),
                insert_text: Some((*snippet).to_owned()),
            });
        }
    } else if trigger_char == Some('$') {
        items.push(CompletionItem {
            label: "$r('app.string.name')".to_owned(),
            kind: CompletionKind::Function,
            detail: Some("Resource Lookup".to_owned()),
            documentation: Some("Reference localized string/color/media resource.".to_owned()),
            insert_text: Some("r('app.string.${1:name}')".to_owned()),
        });
    } else {
        for (label, detail, doc) in ARKUI_COMPONENTS {
            items.push(CompletionItem {
                label: (*label).to_owned(),
                kind: CompletionKind::Struct,
                detail: Some((*detail).to_owned()),
                documentation: Some((*doc).to_owned()),
                insert_text: None,
            });
        }
        for (label, doc) in ARKTS_KEYWORDS {
            items.push(CompletionItem {
                label: (*label).to_owned(),
                kind: CompletionKind::Keyword,
                detail: Some("ArkTS Keyword".to_owned()),
                documentation: Some((*doc).to_owned()),
                insert_text: None,
            });
        }
        for sym in collect_workspace_symbols(open_docs) {
            items.push(CompletionItem {
                label: sym.name.clone(),
                kind: sym.kind,
                detail: Some(format!(
                    "{}:{}",
                    sym.file
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("file"),
                    sym.range.start.line + 1
                )),
                documentation: Some(sym.signature),
                insert_text: None,
            });
        }
    }

    let query = prefix.trim_start_matches('@').to_ascii_lowercase();
    if !query.is_empty() {
        items.retain(|it| it.label.to_ascii_lowercase().contains(&query));
    }

    // Deduplicate by label while keeping priority order
    let mut seen = std::collections::HashSet::new();
    items.retain(|it| seen.insert(it.label.clone()));
    items.truncate(40);
    items
}

pub fn hover_arkts(
    current_path: &Path,
    content: &str,
    pos: TextPosition,
    open_docs: &[(PathBuf, String)],
) -> Option<HoverInfo> {
    if let Some(spec) = extract_import_specifier_at(content, pos) {
        return Some(describe_import_specifier(current_path, &spec, open_docs));
    }

    let word = extract_word_at(content, pos)?;
    for (label, doc) in ARKTS_DECORATORS {
        if label.trim_start_matches('@') == word || *label == word {
            return Some(HoverInfo {
                contents: format!("{label} — {doc}"),
                range: None,
            });
        }
    }
    for (label, detail, doc) in ARKUI_COMPONENTS {
        if *label == word {
            return Some(HoverInfo {
                contents: format!("{label} ({detail})\n{doc}"),
                range: None,
            });
        }
    }
    for (label, _, doc) in ARKUI_CHAIN_METHODS {
        if *label == word {
            return Some(HoverInfo {
                contents: format!(".{label}() — {doc}"),
                range: None,
            });
        }
    }
    if let Some(spec) = find_imported_specifier_for_symbol(content, &word) {
        if let Some(target_file) = resolve_import_file(current_path, &spec, open_docs) {
            if let Some(target_text) = load_doc_text(&target_file, open_docs) {
                let target_docs = [(target_file.clone(), target_text)];
                for sym in collect_workspace_symbols(&target_docs) {
                    if sym.name == word {
                        return Some(HoverInfo {
                            contents: format!(
                                "{} (from \"{}\")\n{}",
                                sym.signature,
                                spec,
                                target_file.display()
                            ),
                            range: Some(sym.range),
                        });
                    }
                }
            }
            return Some(HoverInfo {
                contents: format!("import {{ {word} }} from \"{spec}\"\nResolved: {}", target_file.display()),
                range: None,
            });
        }
        let kit_extra = find_harmony_kit(&spec)
            .map(|(detail, doc)| format!("\n{detail}: {doc}"))
            .unwrap_or_default();
        return Some(HoverInfo {
            contents: format!("import {{ {word} }} from \"{spec}\"{kit_extra}"),
            range: None,
        });
    }
    for sym in collect_workspace_symbols(open_docs) {
        if sym.name == word {
            return Some(HoverInfo {
                contents: sym.signature,
                range: Some(sym.range),
            });
        }
    }
    for (kw, doc) in ARKTS_KEYWORDS {
        if *kw == word {
            return Some(HoverInfo {
                contents: format!("{kw} (ArkTS Keyword)\n{doc}"),
                range: None,
            });
        }
    }
    None
}

pub fn goto_definition_local(
    current_path: &Path,
    content: &str,
    pos: TextPosition,
    open_docs: &[(PathBuf, String)],
) -> Option<LocationLink> {
    if let Some(spec) = extract_import_specifier_at(content, pos) {
        if let Some(target_file) = resolve_import_file(current_path, &spec, open_docs) {
            return Some(LocationLink {
                file: target_file,
                range: TextRange::default(),
            });
        }
        return None;
    }

    let word = extract_word_at(content, pos)?;
    if let Some(spec) = find_imported_specifier_for_symbol(content, &word) {
        if let Some(target_file) = resolve_import_file(current_path, &spec, open_docs) {
            if let Some(target_text) = load_doc_text(&target_file, open_docs) {
                let target_docs = [(target_file.clone(), target_text)];
                for sym in collect_workspace_symbols(&target_docs) {
                    if sym.name == word {
                        return Some(LocationLink {
                            file: sym.file,
                            range: sym.range,
                        });
                    }
                }
            }
            return Some(LocationLink {
                file: target_file,
                range: TextRange::default(),
            });
        }
    }

    let mut docs = vec![(current_path.to_path_buf(), content.to_owned())];
    for (p, c) in open_docs {
        if p != current_path {
            docs.push((p.clone(), c.clone()));
        }
    }

    for sym in collect_workspace_symbols(&docs) {
        if sym.name == word {
            return Some(LocationLink {
                file: sym.file,
                range: sym.range,
            });
        }
    }
    None
}

struct WorkspaceSymbol {
    name: String,
    kind: CompletionKind,
    signature: String,
    file: PathBuf,
    range: TextRange,
}

fn collect_workspace_symbols(docs: &[(PathBuf, String)]) -> Vec<WorkspaceSymbol> {
    let mut out = Vec::new();
    for (path, content) in docs {
        for (idx, raw) in content.lines().enumerate() {
            let trimmed = raw.trim();
            if trimmed.starts_with("//") || trimmed.starts_with("/*") {
                continue;
            }
            let decl_prefixes = [
                ("export declare struct ", CompletionKind::Struct),
                ("export declare class ", CompletionKind::Class),
                ("export declare interface ", CompletionKind::Interface),
                ("export declare function ", CompletionKind::Function),
                ("export declare enum ", CompletionKind::Class),
                ("export declare const ", CompletionKind::Variable),
                ("export declare type ", CompletionKind::Interface),
                ("declare struct ", CompletionKind::Struct),
                ("declare class ", CompletionKind::Class),
                ("declare interface ", CompletionKind::Interface),
                ("declare function ", CompletionKind::Function),
                ("declare enum ", CompletionKind::Class),
                ("declare const ", CompletionKind::Variable),
                ("declare type ", CompletionKind::Interface),
                ("export struct ", CompletionKind::Struct),
                ("struct ", CompletionKind::Struct),
                ("export class ", CompletionKind::Class),
                ("class ", CompletionKind::Class),
                ("export interface ", CompletionKind::Interface),
                ("interface ", CompletionKind::Interface),
                ("export function ", CompletionKind::Function),
                ("function ", CompletionKind::Function),
                ("export enum ", CompletionKind::Class),
                ("enum ", CompletionKind::Class),
                ("export type ", CompletionKind::Interface),
                ("type ", CompletionKind::Interface),
                ("export const ", CompletionKind::Variable),
                ("const ", CompletionKind::Variable),
                ("let ", CompletionKind::Variable),
            ];
            for (prefix, kind) in decl_prefixes {
                if let Some(rest) = trimmed.strip_prefix(prefix) {
                    if let Some(ident) = take_ident(rest) {
                        let col = raw.find(ident).unwrap_or(0) as u32;
                        out.push(WorkspaceSymbol {
                            name: ident.to_owned(),
                            kind,
                            signature: trimmed.to_owned(),
                            file: path.clone(),
                            range: TextRange {
                                start: TextPosition {
                                    line: idx as u32,
                                    column: col,
                                },
                                end: TextPosition {
                                    line: idx as u32,
                                    column: col + ident.len() as u32,
                                },
                            },
                        });
                    }
                    break;
                }
            }
            // Also detect `@State propName: ...` / `@Prop propName: ...` / `methodName(...) {`
            if let Some(rest) = trimmed
                .strip_prefix("@State ")
                .or_else(|| trimmed.strip_prefix("@Prop "))
                .or_else(|| trimmed.strip_prefix("@Link "))
                .or_else(|| trimmed.strip_prefix("@Provide "))
                .or_else(|| trimmed.strip_prefix("@Consume "))
            {
                if let Some(ident) = take_ident(rest) {
                    let col = raw.find(ident).unwrap_or(0) as u32;
                    out.push(WorkspaceSymbol {
                        name: ident.to_owned(),
                        kind: CompletionKind::Property,
                        signature: trimmed.to_owned(),
                        file: path.clone(),
                        range: TextRange {
                            start: TextPosition {
                                line: idx as u32,
                                column: col,
                            },
                            end: TextPosition {
                                line: idx as u32,
                                column: col + ident.len() as u32,
                            },
                        },
                    });
                }
            }
        }
    }
    out
}

fn take_ident(s: &str) -> Option<&str> {
    let trimmed = s.trim_start();
    let len = trimmed
        .bytes()
        .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_' || *b == b'$')
        .count();
    (len > 0).then(|| &trimmed[..len])
}

fn extract_word_at(content: &str, pos: TextPosition) -> Option<String> {
    let line = content.lines().nth(pos.line as usize)?;
    let chars: Vec<char> = line.chars().collect();
    if chars.is_empty() {
        return None;
    }
    let idx = (pos.column as usize).min(chars.len().saturating_sub(1));
    let is_word = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '$' || c == '@';
    if !is_word(chars[idx]) && idx > 0 && is_word(chars[idx - 1]) {
        return extract_word_range(&chars, idx - 1, is_word);
    }
    if !is_word(chars[idx]) {
        return None;
    }
    extract_word_range(&chars, idx, is_word)
}

fn extract_word_range(chars: &[char], idx: usize, is_word: impl Fn(char) -> bool) -> Option<String> {
    let mut start = idx;
    while start > 0 && is_word(chars[start - 1]) {
        start -= 1;
    }
    let mut end = idx + 1;
    while end < chars.len() && is_word(chars[end]) {
        end += 1;
    }
    let s: String = chars[start..end].iter().collect();
    (!s.is_empty()).then_some(s)
}

fn extract_completion_prefix(content: &str, pos: TextPosition) -> (String, Option<char>) {
    let Some(line) = content.lines().nth(pos.line as usize) else {
        return (String::new(), None);
    };
    let chars: Vec<char> = line.chars().collect();
    let end = (pos.column as usize).min(chars.len());
    let mut start = end;
    while start > 0 {
        let ch = chars[start - 1];
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '$' || ch == '@' {
            start -= 1;
        } else {
            break;
        }
    }
    let trigger = if start > 0 && chars[start - 1] == '.' {
        Some('.')
    } else if start < end && chars[start] == '@' {
        Some('@')
    } else if start > 0 && chars[start - 1] == '@' {
        Some('@')
    } else if start < end && chars[start] == '$' {
        Some('$')
    } else {
        None
    };
    let prefix: String = chars[start..end].iter().collect();
    (prefix, trigger)
}

const ARKTS_DECORATORS: &[(&str, &str)] = &[
    ("@Entry", "Marks the root UI component of an ArkUI page."),
    ("@Component", "Defines a reusable ArkUI custom component struct (V1)."),
    ("@ComponentV2", "Defines an ArkUI custom component using V2 state observation."),
    ("@State", "Reactive component-owned state variable."),
    ("@Prop", "One-way reactive property passed from parent component."),
    ("@Link", "Two-way reactive binding with parent component state."),
    ("@Provide", "Provides reactive state to descendant components."),
    ("@Consume", "Consumes reactive state provided by an ancestor component."),
    ("@Observed", "Enables deep property observation on a class (V1)."),
    ("@ObjectLink", "Binds to an @Observed class instance from parent."),
    ("@Watch", "Registers a callback when a state variable changes."),
    ("@Builder", "Defines a lightweight reusable ArkUI UI builder function."),
    ("@Styles", "Defines reusable component style declarations."),
    ("@Extend", "Extends built-in ArkUI component style attributes."),
    ("@Local", "V2 reactive local component state."),
    ("@Param", "V2 reactive input parameter for @ComponentV2."),
];

const ARKUI_COMPONENTS: &[(&str, &str, &str)] = &[
    ("Column", "ArkUI Container", "Vertical linear layout container."),
    ("Row", "ArkUI Container", "Horizontal linear layout container."),
    ("Stack", "ArkUI Container", "Layered stack layout container."),
    ("Flex", "ArkUI Container", "Flexible box layout container."),
    ("List", "ArkUI Scrollable", "Scrollable list container."),
    ("ListItem", "ArkUI Scrollable", "Item inside a List container."),
    ("Grid", "ArkUI Scrollable", "2D grid layout container."),
    ("Scroll", "ArkUI Scrollable", "Scrollable single-child container."),
    ("Text", "ArkUI Basic", "Displays styled text content."),
    ("Button", "ArkUI Basic", "Interactive push button component."),
    ("Image", "ArkUI Basic", "Renders local/network/resource images."),
    ("TextInput", "ArkUI Input", "Single-line text input field."),
    ("Navigation", "ArkUI Router", "Root navigation container with NavPathStack."),
    ("NavDestination", "ArkUI Router", "Destination page inside Navigation."),
    ("Tabs", "ArkUI Container", "Tabbed page switcher container."),
    ("TabContent", "ArkUI Container", "Content page inside Tabs."),
    ("ForEach", "ArkUI Control", "Renders array items declaratively."),
    ("LazyForEach", "ArkUI Control", "Lazily renders large data sources via IDataSource."),
    ("FlexAlign", "ArkUI Enum", "Main-axis alignment enum (Start, Center, End, SpaceBetween)."),
    ("FontWeight", "ArkUI Enum", "Text font weight enum (Normal, Medium, Bold)."),
    ("Color", "ArkUI Enum", "Built-in color palette constants."),
];

const ARKUI_CHAIN_METHODS: &[(&str, &str, &str)] = &[
    ("width", "width('100%')", "Sets component width."),
    ("height", "height('100%')", "Sets component height."),
    ("fontSize", "fontSize(16)", "Sets text font size in fp/vp."),
    ("fontWeight", "fontWeight(FontWeight.Medium)", "Sets text font weight."),
    ("fontColor", "fontColor(Color.Black)", "Sets text foreground color."),
    ("padding", "padding(12)", "Sets inner padding around content."),
    ("margin", "margin(8)", "Sets outer margin around component."),
    ("backgroundColor", "backgroundColor('#FFFFFF')", "Sets background fill color."),
    ("borderRadius", "borderRadius(8)", "Sets corner radius."),
    ("justifyContent", "justifyContent(FlexAlign.Center)", "Sets main-axis alignment."),
    ("alignItems", "alignItems(HorizontalAlign.Center)", "Sets cross-axis alignment."),
    ("onClick", "onClick(() => {\n  \n})", "Handles tap/click events."),
];

const ARKTS_KEYWORDS: &[(&str, &str)] = &[
    ("struct", "ArkUI custom component declaration."),
    ("build", "Component UI declaration method."),
    ("const", "Immutable binding declaration."),
    ("let", "Mutable block-scoped variable declaration."),
    ("function", "Function declaration."),
    ("class", "Class declaration."),
    ("interface", "Interface type declaration."),
    ("enum", "Enumeration declaration."),
    ("import", "ES module import statement."),
    ("from", "Specifies the source module or package specifier in an import/export declaration."),
    ("as", "Creates an import/export alias or performs a type assertion."),
    ("export", "ES module export statement."),
    ("async", "Asynchronous function modifier."),
    ("await", "Awaits a Promise result."),
];

const HARMONY_KIT_MODULES: &[(&str, &str, &str)] = &[
    ("@kit.AbilityKit", "HarmonyOS AbilityKit", "Provides UIAbility, common, Want, Context and stage ability lifecycle APIs."),
    ("@kit.ArkUI", "HarmonyOS ArkUI Kit", "Provides declarative UI components, KeyboardAvoidMode, window, router, promptAction and animations."),
    ("@kit.ArkTS", "HarmonyOS ArkTS Kit", "Provides ArkTS containers, collections, worker/taskpool, buffer, xml and utility modules."),
    ("@kit.ArkData", "HarmonyOS ArkData Kit", "Provides relationalStore, preferences, distributedDataObject and UDMF data APIs."),
    ("@kit.NetworkKit", "HarmonyOS NetworkKit", "Provides http, socket, webSocket, connection and netQuality networking APIs."),
    ("@kit.CoreFileKit", "HarmonyOS CoreFileKit", "Provides fileIo (fs), fileUri, picker, environment and storage statistics APIs."),
    ("@kit.BasicServicesKit", "HarmonyOS BasicServicesKit", "Provides pasteboard, deviceInfo, emitter, power, settings and request upload/download APIs."),
    ("@kit.PerformanceAnalysisKit", "HarmonyOS PerformanceAnalysisKit", "Provides hilog, hiTraceMeter, hiAppEvent and faultLogger diagnostics APIs."),
    ("@kit.MediaKit", "HarmonyOS MediaKit", "Provides AVPlayer, AVRecorder, soundPool and media session APIs."),
    ("@kit.ImageKit", "HarmonyOS ImageKit", "Provides image decoding, PixelMap and image packing APIs."),
    ("@kit.NotificationKit", "HarmonyOS NotificationKit", "Provides notificationManager, reminderAgent and badge APIs."),
    ("@kit.PushKit", "HarmonyOS PushKit", "Provides pushService token and notification messaging APIs."),
    ("@kit.LocationKit", "HarmonyOS LocationKit", "Provides geoLocationManager positioning and geocoding APIs."),
    ("@kit.AccountKit", "HarmonyOS AccountKit", "Provides Huawei ID authentication, login button and quick login APIs."),
    ("@kit.ShareKit", "HarmonyOS ShareKit", "Provides systemShare, knock share and gesture share capabilities."),
    ("@kit.ScanKit", "HarmonyOS ScanKit", "Provides scanBarcode, scanCore and customScan QR/barcode APIs."),
    ("@kit.MapKit", "HarmonyOS MapKit", "Provides MapComponent, mapController and POI/route services."),
    ("@kit.CryptoArchitectureKit", "HarmonyOS CryptoArchitectureKit", "Provides cryptoFramework cipher, digest, MAC and key generation APIs."),
];

const HARMONY_OHOS_MODULES: &[(&str, &str, &str)] = &[
    ("@ohos.hilog", "OpenHarmony HiLog", "Provides structured system/app logging (debug, info, warn, error, fatal)."),
    ("@ohos.router", "OpenHarmony Router", "Provides page navigation (pushUrl, replaceUrl, back, getParams)."),
    ("@ohos.window", "OpenHarmony Window", "Provides window creation, immersive mode, orientation and avoidArea management."),
    ("@ohos.promptAction", "OpenHarmony PromptAction", "Provides showToast, showDialog and custom dialog APIs."),
    ("@ohos.arkui.UIContext", "OpenHarmony UIContext", "Provides UIContext-scoped router, promptAction, window and focus controllers."),
    ("@ohos.app.ability.UIAbility", "OpenHarmony UIAbility", "Provides Stage model UIAbility base class and lifecycle callbacks."),
    ("@ohos.app.ability.common", "OpenHarmony Ability Common", "Provides UIAbilityContext and AbilityStageContext definitions."),
    ("@ohos.app.ability.Want", "OpenHarmony Want", "Provides Want parameter object for cross-ability launching."),
    ("@ohos.file.fs", "OpenHarmony FileIO", "Provides synchronous and asynchronous file/directory read, write and stat APIs."),
    ("@ohos.net.http", "OpenHarmony HTTP", "Provides HTTP client request creation and response handling."),
    ("@ohos.data.preferences", "OpenHarmony Preferences", "Provides lightweight key-value persistent storage."),
    ("@ohos.data.relationalStore", "OpenHarmony RDB Store", "Provides SQLite-backed relational database operations."),
    ("@ohos.base", "OpenHarmony Base", "Provides BusinessError, AsyncCallback and ErrorCallback types."),
    ("@ohos.deviceInfo", "OpenHarmony DeviceInfo", "Provides device model, OS version, SDK API version and ABI queries."),
    ("@ohos.pasteboard", "OpenHarmony Pasteboard", "Provides system clipboard read and write APIs."),
    ("@ohos.i18n", "OpenHarmony i18n", "Provides system locale, language and calendar utilities."),
    ("@ohos.intl", "OpenHarmony Intl", "Provides locale-aware DateTimeFormat and NumberFormat APIs."),
    ("@ohos.multimedia.image", "OpenHarmony Image", "Provides ImageSource, PixelMap and ImagePacker APIs."),
    ("@ohos.notificationManager", "OpenHarmony Notification", "Provides local notification publishing and slot management."),
    ("@ohos.geoLocationManager", "OpenHarmony Location", "Provides GNSS/network location and reverse geocoding APIs."),
    ("@ohos.worker", "OpenHarmony Worker", "Provides multi-thread WebWorker-style background actor execution."),
    ("@ohos.taskpool", "OpenHarmony TaskPool", "Provides thread-pool concurrent task scheduling for @Concurrent functions."),
    ("@ohos.util", "OpenHarmony Util", "Provides TextEncoder, TextDecoder, LRUCache and ArkTS helpers."),
    ("@ohos.buffer", "OpenHarmony Buffer", "Provides binary byte buffer allocation and encoding conversions."),
    ("@ohos.uri", "OpenHarmony URI", "Provides RFC-compliant URI parsing and query manipulation."),
    ("@ohos.url", "OpenHarmony URL", "Provides WHATWG URL and URLSearchParams utilities."),
];

fn find_harmony_kit(spec: &str) -> Option<(&'static str, &'static str)> {
    HARMONY_KIT_MODULES
        .iter()
        .chain(HARMONY_OHOS_MODULES.iter())
        .find(|(name, _, _)| *name == spec)
        .map(|(_, detail, doc)| (*detail, *doc))
}

fn is_import_or_export_from_line(trimmed: &str) -> bool {
    trimmed.starts_with("import ")
        || trimmed.starts_with("import{")
        || trimmed.starts_with("import*")
        || (trimmed.starts_with("export ") && trimmed.contains("from"))
}

fn extract_import_specifier_at(content: &str, pos: TextPosition) -> Option<String> {
    let line = content.lines().nth(pos.line as usize)?;
    if !is_import_or_export_from_line(line.trim_start()) {
        return None;
    }
    let chars: Vec<(usize, char)> = line.char_indices().collect();
    let target_col = pos.column as usize;
    let target_byte = chars
        .get(target_col)
        .map(|(b, _)| *b)
        .unwrap_or(line.len());

    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let q = bytes[i];
        if q == b'"' || q == b'\'' {
            let start = i + 1;
            let mut j = start;
            while j < bytes.len() {
                if bytes[j] == b'\\' {
                    j += 2;
                    continue;
                }
                if bytes[j] == q {
                    if target_byte >= i && target_byte <= j {
                        let spec = &line[start..j];
                        return (!spec.is_empty()).then(|| spec.to_owned());
                    }
                    i = j + 1;
                    break;
                }
                j += 1;
            }
            if j >= bytes.len() {
                break;
            }
        } else {
            i += 1;
        }
    }
    None
}

fn extract_import_specifier_prefix(content: &str, pos: TextPosition) -> Option<String> {
    let line = content.lines().nth(pos.line as usize)?;
    if !is_import_or_export_from_line(line.trim_start()) {
        return None;
    }
    let chars: Vec<(usize, char)> = line.char_indices().collect();
    let byte_end = chars
        .get(pos.column as usize)
        .map(|(b, _)| *b)
        .unwrap_or(line.len());
    let before = &line[..byte_end];
    let bytes = before.as_bytes();

    // Find unclosed quote before cursor on an import line.
    let mut open_quote: Option<(usize, u8)> = None;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some((_, q)) = open_quote {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == q {
                open_quote = None;
            }
        } else if b == b'"' || b == b'\'' {
            open_quote = Some((i, b));
        }
        i += 1;
    }
    let (quote_idx, _) = open_quote?;
    let prefix_before_quote = before[..quote_idx].trim_end();
    if prefix_before_quote.ends_with("from") || prefix_before_quote.ends_with("import") {
        Some(before[quote_idx + 1..].to_owned())
    } else {
        None
    }
}

fn find_imported_specifier_for_symbol(content: &str, symbol: &str) -> Option<String> {
    for raw in content.lines() {
        let trimmed = raw.trim();
        if !trimmed.starts_with("import ") && !trimmed.starts_with("import{") {
            continue;
        }
        let Some((left, right)) = trimmed.split_once("from") else {
            continue;
        };
        let spec = right
            .trim()
            .trim_end_matches(';')
            .trim()
            .trim_matches(|c| c == '"' || c == '\'');
        if spec.is_empty() {
            continue;
        }
        let clause = left.trim_start_matches("import").trim();
        let clause = clause.strip_prefix("type ").unwrap_or(clause).trim();
        if let (Some(open), Some(close)) = (clause.find('{'), clause.rfind('}')) {
            let inside = &clause[open + 1..close];
            for part in inside.split(',') {
                let p = part.trim().strip_prefix("type ").unwrap_or(part.trim()).trim();
                if p == symbol {
                    return Some(spec.to_owned());
                }
                if let Some((orig, alias)) = p.split_once(" as ") {
                    if orig.trim() == symbol || alias.trim() == symbol {
                        return Some(spec.to_owned());
                    }
                }
            }
        }
        if let Some(ns) = clause.strip_prefix('*').and_then(|s| s.trim().strip_prefix("as ")) {
            if ns.trim() == symbol {
                return Some(spec.to_owned());
            }
        }
        let default_ident = clause.split(',').next().unwrap_or("").trim();
        if default_ident == symbol {
            return Some(spec.to_owned());
        }
    }
    None
}

fn load_doc_text(path: &Path, open_docs: &[(PathBuf, String)]) -> Option<String> {
    if let Some((_, text)) = open_docs.iter().find(|(p, _)| p == path) {
        return Some(text.clone());
    }
    std::fs::read_to_string(path).ok()
}

fn resolve_import_file(
    current_path: &Path,
    spec: &str,
    open_docs: &[(PathBuf, String)],
) -> Option<PathBuf> {
    if spec.starts_with("./") || spec.starts_with("../") {
        let base_dir = current_path.parent()?;
        let raw_target = base_dir.join(spec);
        return probe_arkts_entry_file(&raw_target, open_docs);
    }

    // Walk ancestors for `oh_modules/<pkg>` or `oh_modules/.ohpm/*/oh_modules/<pkg>`.
    let mut dir = current_path.parent();
    while let Some(cur) = dir {
        if let Some(pkg_dir) = find_ohpm_pkg_dir(cur, spec) {
            if let Some(entry) = resolve_ohpm_package_entry(&pkg_dir, open_docs) {
                return Some(entry);
            }
            let pkg_manifest = pkg_dir.join("oh-package.json5");
            if pkg_manifest.exists() {
                return Some(pkg_manifest);
            }
        }
        dir = cur.parent();
    }
    None
}

fn find_ohpm_pkg_dir(ancestor: &Path, spec: &str) -> Option<PathBuf> {
    let direct = ancestor.join("oh_modules").join(spec);
    if direct.exists() {
        return Some(direct);
    }
    let store = ancestor.join("oh_modules").join(".ohpm");
    if let Ok(entries) = std::fs::read_dir(&store) {
        for entry in entries.flatten() {
            let nested = entry.path().join("oh_modules").join(spec);
            if nested.exists() {
                return Some(nested);
            }
        }
    }
    None
}

fn probe_arkts_entry_file(candidate: &Path, open_docs: &[(PathBuf, String)]) -> Option<PathBuf> {
    let exists_or_open = |p: &Path| -> bool {
        open_docs.iter().any(|(d, _)| d == p) || p.is_file()
    };

    if exists_or_open(candidate) {
        return Some(candidate.to_path_buf());
    }
    for ext in ["ets", "d.ets", "ts", "d.ts"] {
        let with_ext = PathBuf::from(format!("{}.{ext}", candidate.display()));
        if exists_or_open(&with_ext) {
            return Some(with_ext);
        }
    }
    for idx_name in ["Index.ets", "index.ets", "index.d.ets", "index.d.ts", "index.ts"] {
        let child = candidate.join(idx_name);
        if exists_or_open(&child) {
            return Some(child);
        }
    }
    None
}

fn resolve_ohpm_package_entry(pkg_dir: &Path, open_docs: &[(PathBuf, String)]) -> Option<PathBuf> {
    let manifest_path = pkg_dir.join("oh-package.json5");
    if let Ok(raw) = std::fs::read_to_string(&manifest_path) {
        if let Ok(val) = json5::from_str::<serde_json::Value>(&raw) {
            for field in ["types", "main"] {
                if let Some(rel) = val.get(field).and_then(|v| v.as_str()) {
                    let candidate = pkg_dir.join(rel.trim_start_matches("./"));
                    if let Some(found) = probe_arkts_entry_file(&candidate, open_docs) {
                        return Some(found);
                    }
                }
            }
        }
    }
    probe_arkts_entry_file(pkg_dir, open_docs)
}

fn describe_import_specifier(
    current_path: &Path,
    spec: &str,
    open_docs: &[(PathBuf, String)],
) -> HoverInfo {
    if let Some((detail, doc)) = find_harmony_kit(spec) {
        return HoverInfo {
            contents: format!("{spec} ({detail})\n{doc}"),
            range: None,
        };
    }

    if let Some(resolved) = resolve_import_file(current_path, spec, open_docs) {
        if let Some(pkg_info) = read_ohpm_package_summary(current_path, spec) {
            return HoverInfo {
                contents: format!("{pkg_info}\nEntry: {}", resolved.display()),
                range: None,
            };
        }
        return HoverInfo {
            contents: format!("Module \"{spec}\"\nResolved: {}", resolved.display()),
            range: None,
        };
    }

    if let Some(pkg_info) = read_ohpm_package_summary(current_path, spec) {
        return HoverInfo {
            contents: pkg_info,
            range: None,
        };
    }

    HoverInfo {
        contents: format!("Module specifier \"{spec}\""),
        range: None,
    }
}

fn read_ohpm_package_summary(current_path: &Path, spec: &str) -> Option<String> {
    let mut dir = current_path.parent();
    while let Some(cur) = dir {
        if let Some(pkg_dir) = find_ohpm_pkg_dir(cur, spec) {
            let mod_manifest = pkg_dir.join("oh-package.json5");
            if let Ok(raw) = std::fs::read_to_string(&mod_manifest) {
                if let Ok(val) = json5::from_str::<serde_json::Value>(&raw) {
                    let ver = val.get("version").and_then(|v| v.as_str()).unwrap_or("unknown");
                    let desc = val
                        .get("description")
                        .and_then(|v| v.as_str())
                        .unwrap_or("OHPM package");
                    return Some(format!("{spec}@{ver} — {desc}"));
                }
            }
        }
        let manifest = cur.join("oh-package.json5");
        if let Ok(raw) = std::fs::read_to_string(&manifest) {
            if let Ok(val) = json5::from_str::<serde_json::Value>(&raw) {
                for section in ["dependencies", "devDependencies", "dynamicDependencies", "overrides"] {
                    if let Some(ver) = val
                        .get(section)
                        .and_then(|d| d.get(spec))
                        .and_then(|v| v.as_str())
                    {
                        return Some(format!(
                            "{spec} ({ver}) declared in {}",
                            manifest.display()
                        ));
                    }
                }
            }
        }
        let lock_path = cur.join("oh-package-lock.json5");
        if let Ok(raw) = std::fs::read_to_string(&lock_path) {
            if let Ok(val) = json5::from_str::<serde_json::Value>(&raw) {
                if let Some(pkgs) = val.get("packages").and_then(|p| p.as_object()) {
                    for (key, entry) in pkgs {
                        if lock_key_pkg_name(key) == Some(spec) {
                            let ver = entry.get("version").and_then(|v| v.as_str()).unwrap_or("locked");
                            return Some(format!("{spec}@{ver} (oh-package-lock.json5)"));
                        }
                    }
                }
            }
        }
        dir = cur.parent();
    }
    None
}

fn lock_key_pkg_name(key: &str) -> Option<&str> {
    let at_idx = key.rfind('@')?;
    if at_idx == 0 {
        None
    } else {
        Some(&key[..at_idx])
    }
}

fn scan_oh_modules_dir(oh_modules: &Path, seen: &mut std::collections::HashSet<String>, out: &mut Vec<(String, String)>) {
    let Ok(entries) = std::fs::read_dir(oh_modules) else {
        return;
    };
    for entry in entries.flatten() {
        let fname = entry.file_name().to_string_lossy().to_string();
        if fname.starts_with('.') {
            continue;
        }
        if fname.starts_with('@') {
            if let Ok(sub) = std::fs::read_dir(entry.path()) {
                for child in sub.flatten() {
                    let pkg = format!("{fname}/{}", child.file_name().to_string_lossy());
                    if seen.insert(pkg.clone()) {
                        out.push((pkg, "oh_modules".to_owned()));
                    }
                }
            }
        } else if seen.insert(fname.clone()) {
            out.push((fname, "oh_modules".to_owned()));
        }
    }
}

fn collect_ohpm_package_names(current_path: &Path) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut dir = current_path.parent();
    while let Some(cur) = dir {
        let manifest = cur.join("oh-package.json5");
        if let Ok(raw) = std::fs::read_to_string(&manifest) {
            if let Ok(val) = json5::from_str::<serde_json::Value>(&raw) {
                for section in ["dependencies", "devDependencies", "dynamicDependencies", "overrides"] {
                    if let Some(obj) = val.get(section).and_then(|d| d.as_object()) {
                        for (name, ver) in obj {
                            if seen.insert(name.clone()) {
                                let v = ver.as_str().unwrap_or("*").to_owned();
                                out.push((name.clone(), v));
                            }
                        }
                    }
                }
            }
        }
        let lock_path = cur.join("oh-package-lock.json5");
        if let Ok(raw) = std::fs::read_to_string(&lock_path) {
            if let Ok(val) = json5::from_str::<serde_json::Value>(&raw) {
                if let Some(pkgs) = val.get("packages").and_then(|p| p.as_object()) {
                    for (key, entry) in pkgs {
                        if let Some(name) = lock_key_pkg_name(key) {
                            if seen.insert(name.to_owned()) {
                                let v = entry
                                    .get("version")
                                    .and_then(|x| x.as_str())
                                    .unwrap_or("locked")
                                    .to_owned();
                                out.push((name.to_owned(), v));
                            }
                        }
                    }
                }
            }
        }
        let oh_modules = cur.join("oh_modules");
        scan_oh_modules_dir(&oh_modules, &mut seen, &mut out);
        if let Ok(entries) = std::fs::read_dir(oh_modules.join(".ohpm")) {
            for entry in entries.flatten() {
                scan_oh_modules_dir(&entry.path().join("oh_modules"), &mut seen, &mut out);
            }
        }
        dir = cur.parent();
    }
    out
}

fn complete_import_specifiers(current_path: &Path, prefix: &str) -> Vec<CompletionItem> {
    let mut items = Vec::new();
    let q = prefix.to_ascii_lowercase();

    if prefix.starts_with("./") || prefix.starts_with("../") {
        if let Some(base_dir) = current_path.parent() {
            let (rel_dir, file_prefix) = match prefix.rsplit_once('/') {
                Some((d, f)) => (d, f.to_ascii_lowercase()),
                None => (".", String::new()),
            };
            let scan_dir = base_dir.join(rel_dir);
            if let Ok(entries) = std::fs::read_dir(&scan_dir) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    let name = entry.file_name().to_string_lossy().to_string();
                    if name.starts_with('.') {
                        continue;
                    }
                    if path.is_dir() {
                        if file_prefix.is_empty() || name.to_ascii_lowercase().starts_with(&file_prefix) {
                            let label = format!("{rel_dir}/{name}");
                            items.push(CompletionItem {
                                label,
                                kind: CompletionKind::Interface,
                                detail: Some("Directory".to_owned()),
                                documentation: None,
                                insert_text: None,
                            });
                        }
                    } else if let Some(stem) = name
                        .strip_suffix(".d.ets")
                        .or_else(|| name.strip_suffix(".ets"))
                        .or_else(|| name.strip_suffix(".d.ts"))
                        .or_else(|| name.strip_suffix(".ts"))
                    {
                        if file_prefix.is_empty() || stem.to_ascii_lowercase().starts_with(&file_prefix) {
                            let label = format!("{rel_dir}/{stem}");
                            items.push(CompletionItem {
                                label,
                                kind: CompletionKind::Interface,
                                detail: Some(format!("Module ({name})")),
                                documentation: None,
                                insert_text: None,
                            });
                        }
                    }
                }
            }
        }
        items.truncate(40);
        return items;
    }

    for (pkg, ver) in collect_ohpm_package_names(current_path) {
        if q.is_empty() || pkg.to_ascii_lowercase().contains(&q) {
            items.push(CompletionItem {
                label: pkg,
                kind: CompletionKind::Interface,
                detail: Some(format!("OHPM Package ({ver})")),
                documentation: Some("Dependency declared in oh-package.json5 or oh_modules.".to_owned()),
                insert_text: None,
            });
        }
    }

    for (name, detail, doc) in HARMONY_KIT_MODULES.iter().chain(HARMONY_OHOS_MODULES.iter()) {
        if q.is_empty() || name.to_ascii_lowercase().contains(&q) {
            items.push(CompletionItem {
                label: (*name).to_owned(),
                kind: CompletionKind::Interface,
                detail: Some((*detail).to_owned()),
                documentation: Some((*doc).to_owned()),
                insert_text: None,
            });
        }
    }

    items.truncate(40);
    items
}
