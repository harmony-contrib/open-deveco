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
    content: &str,
    pos: TextPosition,
    open_docs: &[(PathBuf, String)],
) -> Vec<CompletionItem> {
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
    content: &str,
    pos: TextPosition,
    open_docs: &[(PathBuf, String)],
) -> Option<HoverInfo> {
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
    for sym in collect_workspace_symbols(open_docs) {
        if sym.name == word {
            return Some(HoverInfo {
                contents: sym.signature,
                range: Some(sym.range),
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
    let word = extract_word_at(content, pos)?;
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
    ("export", "ES module export statement."),
    ("async", "Asynchronous function modifier."),
    ("await", "Awaits a Promise result."),
];
