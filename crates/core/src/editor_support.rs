//! Editor ecosystem contracts: EditorConfig options, copyright headers,
//! TODO patterns and spell-check diagnostics shared by project, lsp and ui.
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum IndentStyle {
    Tab,
    Space,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EndOfLine {
    Lf,
    Crlf,
    Cr,
}

impl EndOfLine {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Lf => "\n",
            Self::Crlf => "\r\n",
            Self::Cr => "\r",
        }
    }
}

/// Effective `.editorconfig` properties for one file. Unset keys fall back to
/// IDE defaults; values follow the EditorConfig specification.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EditorConfigOptions {
    pub indent_style: Option<IndentStyle>,
    pub indent_size: Option<u32>,
    pub tab_width: Option<u32>,
    pub end_of_line: Option<EndOfLine>,
    pub charset: Option<String>,
    pub trim_trailing_whitespace: Option<bool>,
    pub insert_final_newline: Option<bool>,
    pub max_line_length: Option<u32>,
}

impl EditorConfigOptions {
    /// Indentation width and spaces/tabs, applying `indent_size = tab`.
    pub fn indentation(&self, default_width: u32, default_spaces: bool) -> (u32, bool) {
        let spaces = match self.indent_style {
            Some(IndentStyle::Tab) => false,
            Some(IndentStyle::Space) => true,
            None => default_spaces,
        };
        let width = self
            .indent_size
            .or(self.tab_width)
            .unwrap_or(default_width)
            .clamp(1, 16);
        (width, spaces)
    }

    /// Columns occupied by a tab character, falling back to `indent_size`.
    pub fn tab_width(&self, default_width: u32) -> u32 {
        self.tab_width
            .or(self.indent_size)
            .unwrap_or(default_width)
            .clamp(1, 16)
    }
}

/// Infer indentation width and spaces/tabs from the leading whitespace of
/// non-empty lines. Returns `None` when the content lacks consistent evidence;
/// tab-indented files keep `fallback_width` because tabs do not encode a width.
pub fn detect_indent(text: &str, fallback_width: u32) -> Option<(u32, bool)> {
    let fallback = fallback_width.clamp(1, 16);
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut tab_lines = 0u32;
    let mut space_lines = 0u32;
    let mut widths = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let bytes = line.as_bytes();
        let leading = bytes
            .iter()
            .take_while(|byte| matches!(byte, b' ' | b'\t'))
            .count();
        if leading == 0 {
            continue;
        }
        if bytes[0] == b'\t' {
            // Tabs followed by alignment spaces still identify tab indentation.
            tab_lines += 1;
        } else if bytes[..leading].iter().all(|byte| *byte == b' ') {
            space_lines += 1;
            widths.push(leading as u32);
        }
    }
    if tab_lines + space_lines < 2 {
        return None;
    }
    if tab_lines > space_lines {
        return Some((fallback, false));
    }
    if space_lines < 2 || tab_lines >= space_lines {
        return None;
    }
    let mut unit = 0u32;
    for width in &widths {
        unit = gcd(unit, *width);
    }
    if unit == 0 {
        return None;
    }
    let width = if unit == 1 {
        widths.iter().copied().min().unwrap_or(1)
    } else {
        unit
    };
    (1..=16).contains(&width).then_some((width, true))
}

fn gcd(mut a: u32, mut b: u32) -> u32 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

/// Per-project copyright header template. `{year}`, `{author}` and
/// `{project}` expand when the header is inserted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CopyrightSettings {
    pub enabled: bool,
    pub template: String,
    pub author: String,
    /// Workspace-relative globs (e.g. `**/*.ets`). Empty means all text files.
    pub scope: Vec<String>,
}

impl Default for CopyrightSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            template: "Copyright (c) {year} {author}".into(),
            author: String::new(),
            scope: Vec::new(),
        }
    }
}

/// A user-configurable TODO marker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TodoPattern {
    pub name: String,
    pub pattern: String,
    pub regex: bool,
}

impl TodoPattern {
    pub fn defaults() -> Vec<Self> {
        ["TODO", "FIXME"]
            .into_iter()
            .map(|tag| Self {
                name: tag.into(),
                pattern: tag.into(),
                regex: false,
            })
            .collect()
    }
}

/// One matched TODO marker in a file. Lines and columns are 1-based.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TodoMatch {
    pub path: PathBuf,
    pub line: u32,
    pub column: u32,
    pub name: String,
    pub text: String,
}

/// Result of a workspace copyright-year refresh.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CopyrightUpdate {
    pub updated: Vec<PathBuf>,
}

#[cfg(test)]
mod indent_detection_tests {
    use super::detect_indent;

    #[test]
    fn detect_indent_handles_spaces_tabs_and_insufficient_content() {
        let spaced = "class A {\n    fun f() {\n        return;\n    }\n}\n";
        assert_eq!(detect_indent(spaced, 2), Some((4, true)));
        let spaced2 = "class A {\n  fun f() {\n    return;\n  }\n}\n";
        assert_eq!(detect_indent(spaced2, 4), Some((2, true)));
        let tabs = "class A {\n\tfun f() {\n\t\treturn;\n\t}\n}\n";
        assert_eq!(detect_indent(tabs, 4), Some((4, false)));
        let aligned_tabs = "call(\n\tfirst,\n\t    second\n);\n";
        assert_eq!(detect_indent(aligned_tabs, 2), Some((2, false)));
        assert_eq!(
            detect_indent("\u{feff}a\r\n    b\r\n        c\r\n", 2),
            Some((4, true))
        );
        assert_eq!(detect_indent("a\n    b\n     c\n", 2), Some((4, true)));
        assert_eq!(detect_indent("a\n    b\n      c\n", 2), Some((2, true)));
        assert_eq!(detect_indent("", 2), None);
        assert_eq!(detect_indent("single line\n", 2), None);
        assert_eq!(detect_indent("first\n  only one indented line\n", 2), None);
        assert_eq!(detect_indent("a\n\tb\n  c\n", 2), None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editorconfig_distinguishes_indent_size_from_tab_width() {
        let options = EditorConfigOptions {
            indent_style: Some(IndentStyle::Space),
            indent_size: Some(2),
            tab_width: Some(4),
            ..Default::default()
        };
        assert_eq!(options.indentation(8, false), (2, true));
        assert_eq!(options.tab_width(8), 4);

        let only_indent = EditorConfigOptions {
            indent_size: Some(3),
            ..Default::default()
        };
        assert_eq!(only_indent.indentation(8, true), (3, true));
        assert_eq!(only_indent.tab_width(8), 3);

        let defaults = EditorConfigOptions::default();
        assert_eq!(defaults.indentation(2, false), (2, false));
        assert_eq!(defaults.tab_width(2), 2);
    }
}

/// Largest allowed value for any ArkTS blank-line setting.
pub const MAX_BLANK_LINES: u8 = 10;

/// ArkTS/TypeScript blank-line rules shared by the settings preview and the
/// script formatter. Defaults mirror DevEco Studio's ArkTS Blank Lines page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlankLineRules {
    pub keep_in_code: u8,
    pub after_imports: u8,
    pub around_class: u8,
    pub around_field: u8,
    pub around_method: u8,
    pub around_function: u8,
    pub around_field_in_interface: u8,
    pub around_method_in_interface: u8,
    pub around_field_in_struct: u8,
    pub around_method_in_struct: u8,
}

impl Default for BlankLineRules {
    fn default() -> Self {
        Self {
            keep_in_code: 2,
            after_imports: 1,
            around_class: 1,
            around_field: 0,
            around_method: 1,
            around_function: 1,
            around_field_in_interface: 0,
            around_method_in_interface: 1,
            around_field_in_struct: 0,
            around_method_in_struct: 1,
        }
    }
}

impl BlankLineRules {
    pub fn valid(self) -> bool {
        [
            self.keep_in_code,
            self.after_imports,
            self.around_class,
            self.around_field,
            self.around_method,
            self.around_function,
            self.around_field_in_interface,
            self.around_method_in_interface,
            self.around_field_in_struct,
            self.around_method_in_struct,
        ]
        .into_iter()
        .all(|value| value <= MAX_BLANK_LINES)
    }
}

#[derive(Clone, Debug)]
struct BlankLine {
    text: String,
    ending: String,
    code: String,
    blank: bool,
    comment_only: bool,
    indent: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TemplateFrame {
    Raw,
    Interp(i32),
}

struct BlankLineLexer {
    block_comment: bool,
    frames: Vec<TemplateFrame>,
}

fn split_blank_lines(text: &str) -> Vec<(&str, &str)> {
    let mut result = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        if let Some(position) = rest.find('\n') {
            let line = &rest[..=position];
            let (body, ending) = if let Some(body) = line.strip_suffix("\r\n") {
                (body, "\r\n")
            } else {
                (&line[..line.len() - 1], "\n")
            };
            result.push((body, ending));
            rest = &rest[position + 1..];
        } else {
            result.push((rest, ""));
            rest = "";
        }
    }
    result
}

fn mask_blank_line(raw: &str, lexer: &mut BlankLineLexer) -> (String, bool, bool) {
    let protected = lexer.block_comment || !lexer.frames.is_empty();
    let in_template = !lexer.frames.is_empty();
    let chars: Vec<char> = raw.chars().collect();
    let mut code = String::with_capacity(raw.len());
    let mut index = 0;
    while index < chars.len() {
        if lexer.block_comment {
            if chars[index] == '*' && chars.get(index + 1) == Some(&'/') {
                code.push_str("  ");
                lexer.block_comment = false;
                index += 2;
            } else {
                code.push(' ');
                index += 1;
            }
            continue;
        }
        if matches!(lexer.frames.last(), Some(TemplateFrame::Raw)) {
            code.push(' ');
            match chars[index] {
                '\\' => {
                    if index + 1 < chars.len() {
                        code.push(' ');
                        index += 2;
                    } else {
                        index += 1;
                    }
                }
                '`' => {
                    lexer.frames.pop();
                    index += 1;
                }
                '$' if chars.get(index + 1) == Some(&'{') => {
                    code.push(' ');
                    lexer.frames.push(TemplateFrame::Interp(0));
                    index += 2;
                }
                _ => index += 1,
            }
            continue;
        }
        let current = chars[index];
        if current == '/' && chars.get(index + 1) == Some(&'/') {
            while index < chars.len() {
                code.push(' ');
                index += 1;
            }
            break;
        }
        if current == '/' && chars.get(index + 1) == Some(&'*') {
            code.push_str("  ");
            lexer.block_comment = true;
            index += 2;
            continue;
        }
        if current == '`' {
            code.push(' ');
            lexer.frames.push(TemplateFrame::Raw);
            index += 1;
            continue;
        }
        if matches!(current, '\'' | '"') {
            let quote = current;
            code.push(' ');
            index += 1;
            while index < chars.len() {
                code.push(' ');
                if chars[index] == '\\' {
                    if index + 1 < chars.len() {
                        code.push(' ');
                        index += 2;
                    } else {
                        index += 1;
                    }
                } else {
                    let end = chars[index] == quote;
                    index += 1;
                    if end {
                        break;
                    }
                }
            }
            continue;
        }
        if matches!(lexer.frames.last(), Some(TemplateFrame::Interp(_))) {
            if current == '{' {
                if let Some(TemplateFrame::Interp(depth)) = lexer.frames.last_mut() {
                    *depth += 1;
                }
                code.push(' ');
                index += 1;
                continue;
            }
            if current == '}' {
                let closes = matches!(lexer.frames.last(), Some(TemplateFrame::Interp(0)));
                if closes {
                    lexer.frames.pop();
                } else if let Some(TemplateFrame::Interp(depth)) = lexer.frames.last_mut() {
                    *depth -= 1;
                }
                code.push(' ');
                index += 1;
                continue;
            }
        }
        code.push(current);
        index += 1;
    }
    let trimmed_raw = raw.trim();
    let comment_only = !in_template && code.trim().is_empty() && !trimmed_raw.is_empty();
    (code, protected, comment_only)
}

fn blank_lines(text: &str) -> Vec<BlankLine> {
    let mut lexer = BlankLineLexer {
        block_comment: false,
        frames: Vec::new(),
    };
    split_blank_lines(text)
        .into_iter()
        .map(|(raw, ending)| {
            let (code, protected, comment_only) = mask_blank_line(raw, &mut lexer);
            let blank = raw.trim().is_empty() && !protected;
            let indent = raw
                .bytes()
                .take_while(|byte| matches!(byte, b' ' | b'\t'))
                .count();
            BlankLine {
                text: raw.to_owned(),
                ending: ending.to_owned(),
                code,
                blank,
                comment_only,
                indent,
            }
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ScriptItemKind {
    Import,
    Class,
    Interface,
    Struct,
    Method,
    Field,
    Function,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ScriptContext {
    File,
    Class,
    Interface,
    Struct,
}

#[derive(Clone, Debug)]
struct ScriptItem {
    start: usize,
    end: usize,
    kind: ScriptItemKind,
    body_open: Option<usize>,
    body_close: Option<usize>,
}

#[derive(Clone, Debug)]
struct BlankBoundary {
    prev_end: usize,
    next_start: usize,
    required: usize,
}

fn strip_leading_decorators(text: &str) -> &str {
    let mut rest = text.trim_start();
    loop {
        if !rest.starts_with('@') {
            return rest;
        }
        let after_at = &rest[1..];
        let name_len = after_at
            .find(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '$' | '.')))
            .unwrap_or(after_at.len());
        if name_len == 0 {
            return rest;
        }
        let mut tail = after_at[name_len..].trim_start();
        if tail.starts_with('(') {
            let mut depth = 0usize;
            let mut end = None;
            for (index, c) in tail.char_indices() {
                match c {
                    '(' => depth += 1,
                    ')' => {
                        depth -= 1;
                        if depth == 0 {
                            end = Some(index + 1);
                            break;
                        }
                    }
                    _ => {}
                }
            }
            let Some(end) = end else {
                return "";
            };
            tail = tail[end..].trim_start();
        }
        rest = tail;
    }
}

fn continuation_end(text: &str) -> bool {
    let text = text.trim_end();
    if text.is_empty() {
        return true;
    }
    if text.chars().last().is_some_and(|c| {
        matches!(
            c,
            ',' | '='
                | ':'
                | '('
                | '['
                | '{'
                | '|'
                | '&'
                | '?'
                | '.'
                | '+'
                | '-'
                | '*'
                | '/'
                | '\\'
        )
    }) {
        return true;
    }
    ["=>", "&&", "||", "??"].iter().any(|op| text.ends_with(op))
}

fn continuation_start(text: &str) -> bool {
    let text = text.trim_start();
    if text.starts_with(['.', '?', ':', '|', '&', ',', ')', ']', '}', '>'])
        || text.starts_with("=>")
        || text.starts_with("&&")
        || text.starts_with("||")
        || text.starts_with("??")
    {
        return true;
    }
    ["extends", "implements"].iter().any(|keyword| {
        text == *keyword
            || text
                .strip_prefix(keyword)
                .is_some_and(|tail| tail.starts_with(|c: char| c.is_whitespace()))
    })
}

fn header_text(lines: &[BlankLine], start: usize, end: usize) -> String {
    let mut parts = String::new();
    for line in &lines[start..=end.min(lines.len().saturating_sub(1))] {
        let code = strip_leading_decorators(line.code.trim());
        if code.is_empty() {
            continue;
        }
        if let Some(position) = code.find('{') {
            parts.push_str(&code[..position]);
            parts.push(' ');
            break;
        }
        parts.push_str(code);
        parts.push(' ');
    }
    parts.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn leading_keyword(header: &str) -> Option<String> {
    const MODIFIERS: &[&str] = &[
        "export",
        "default",
        "declare",
        "abstract",
        "async",
        "public",
        "private",
        "protected",
        "static",
        "readonly",
        "override",
    ];
    header
        .split_whitespace()
        .find(|token| !MODIFIERS.contains(token))
        .map(|token| token.trim_end_matches('*').to_owned())
}

fn declaration_kind(header: &str) -> Option<ScriptItemKind> {
    match leading_keyword(header).as_deref() {
        Some("class" | "enum") => Some(ScriptItemKind::Class),
        Some("interface") => Some(ScriptItemKind::Interface),
        Some("struct") => Some(ScriptItemKind::Struct),
        _ => None,
    }
}

fn is_import_header(header: &str) -> bool {
    let Some(token) = header.split_whitespace().next() else {
        return false;
    };
    token == "import"
}

fn is_method_header(header: &str) -> bool {
    let Some(paren) = header.find('(') else {
        return false;
    };
    let stop = header
        .char_indices()
        .filter(|(_, c)| matches!(c, ':' | '='))
        .map(|(index, _)| index)
        .min()
        .unwrap_or(header.len());
    paren < stop
}

fn classify_item(
    lines: &[BlankLine],
    start: usize,
    end: usize,
    context: ScriptContext,
) -> ScriptItemKind {
    let header = header_text(lines, start, end);
    if context == ScriptContext::File {
        if is_import_header(&header) {
            return ScriptItemKind::Import;
        }
        if let Some(kind) = declaration_kind(&header) {
            return kind;
        }
        if leading_keyword(&header).as_deref() == Some("function") {
            return ScriptItemKind::Function;
        }
        return ScriptItemKind::Other;
    }
    if let Some(kind) = declaration_kind(&header) {
        return kind;
    }
    if is_method_header(&header) {
        ScriptItemKind::Method
    } else {
        ScriptItemKind::Field
    }
}

fn scrape_script_items(
    lines: &[BlankLine],
    start: usize,
    end: usize,
    context: ScriptContext,
) -> Vec<ScriptItem> {
    let mut items = Vec::new();
    let mut index = start;
    let mut previous_end: Option<usize> = None;
    while index < end {
        if lines[index].code.trim().is_empty() {
            index += 1;
            continue;
        }
        let decl_start = index;
        let mut paren = 0i32;
        let mut bracket = 0i32;
        let mut brace = 0i32;
        let mut seen_brace = false;
        let mut body_open = None;
        let mut body_close = None;
        let mut has_declaration = false;
        let mut item_end = decl_start;
        let mut cursor = decl_start;
        while cursor < end {
            let code = lines[cursor].code.trim();
            if !code.is_empty() {
                let stripped = strip_leading_decorators(code);
                if !stripped.is_empty() {
                    has_declaration = true;
                }
                for c in lines[cursor].code.chars() {
                    match c {
                        '(' => paren += 1,
                        ')' => paren -= 1,
                        '[' => bracket += 1,
                        ']' => bracket -= 1,
                        '{' => {
                            if brace == 0 && !seen_brace {
                                body_open = Some(cursor);
                            }
                            brace += 1;
                            seen_brace = true;
                        }
                        '}' => {
                            brace -= 1;
                            if seen_brace && brace == 0 {
                                body_close = Some(cursor);
                            }
                        }
                        _ => {}
                    }
                }
                if paren == 0 && bracket == 0 && brace == 0 && has_declaration {
                    let mut complete = seen_brace || code.ends_with(';');
                    if !complete && !continuation_end(code) {
                        let mut next = cursor + 1;
                        while next < end && lines[next].code.trim().is_empty() {
                            next += 1;
                        }
                        if next >= end {
                            complete = true;
                        } else {
                            let next_code = lines[next].code.trim();
                            complete = lines[next].indent <= lines[cursor].indent
                                && !continuation_start(next_code);
                        }
                    }
                    if complete {
                        item_end = cursor;
                        break;
                    }
                }
            }
            item_end = cursor;
            cursor += 1;
        }
        let kind = classify_item(lines, decl_start, item_end, context);
        let mut item_start = decl_start;
        while item_start > start && lines[item_start - 1].comment_only {
            if previous_end.is_some_and(|previous| item_start - 1 <= previous) {
                break;
            }
            item_start -= 1;
        }
        items.push(ScriptItem {
            start: item_start,
            end: item_end,
            kind,
            body_open,
            body_close,
        });
        previous_end = Some(item_end);
        index = item_end + 1;
    }
    items
}

fn probe_script_items(
    lines: &[BlankLine],
    start: usize,
    end: usize,
    context: ScriptContext,
    rules: &BlankLineRules,
    boundaries: &mut Vec<BlankBoundary>,
) {
    if start >= end {
        return;
    }
    let items = scrape_script_items(lines, start, end, context);
    let rule = |kind: ScriptItemKind| match kind {
        ScriptItemKind::Import | ScriptItemKind::Other => 0,
        ScriptItemKind::Class | ScriptItemKind::Interface | ScriptItemKind::Struct => {
            rules.around_class
        }
        ScriptItemKind::Function => rules.around_function,
        ScriptItemKind::Method => match context {
            ScriptContext::Interface => rules.around_method_in_interface,
            ScriptContext::Struct => rules.around_method_in_struct,
            ScriptContext::Class | ScriptContext::File => rules.around_method,
        },
        ScriptItemKind::Field => match context {
            ScriptContext::Interface => rules.around_field_in_interface,
            ScriptContext::Struct => rules.around_field_in_struct,
            ScriptContext::Class | ScriptContext::File => rules.around_field,
        },
    };
    for pair in items.windows(2) {
        let previous = &pair[0];
        let next = &pair[1];
        let mut required = rule(previous.kind).max(rule(next.kind)) as usize;
        if previous.kind == ScriptItemKind::Import {
            if next.kind == ScriptItemKind::Import {
                required = 0;
            } else {
                required = required.max(rules.after_imports as usize);
            }
        }
        boundaries.push(BlankBoundary {
            prev_end: previous.end,
            next_start: next.start,
            required,
        });
    }
    for item in &items {
        let nested = match item.kind {
            ScriptItemKind::Class => Some(ScriptContext::Class),
            ScriptItemKind::Interface => Some(ScriptContext::Interface),
            ScriptItemKind::Struct => Some(ScriptContext::Struct),
            _ => None,
        };
        let Some(nested) = nested else {
            continue;
        };
        if let (Some(open), Some(close)) = (item.body_open, item.body_close)
            && close > open + 1
        {
            probe_script_items(lines, open + 1, close, nested, rules, boundaries);
        }
    }
}

/// Apply ArkTS/TypeScript blank-line rules to already indented script text.
/// Runs of blank lines are capped by `keep_in_code`; imported groups followed
/// by code and declarations/members receive the configured minimum spacing.
/// Blank lines inside block comments, templates and strings are untouched.
pub fn normalize_blank_lines(text: &str, rules: &BlankLineRules) -> String {
    let lines = blank_lines(text);
    if lines.is_empty() {
        return text.to_owned();
    }
    let mut boundaries = Vec::new();
    probe_script_items(
        &lines,
        0,
        lines.len(),
        ScriptContext::File,
        rules,
        &mut boundaries,
    );

    let mut removed = vec![false; lines.len()];
    let keep = rules.keep_in_code as usize;
    let mut run = 0usize;
    for (index, line) in lines.iter().enumerate() {
        if line.blank {
            run += 1;
            if run > keep {
                removed[index] = true;
            }
        } else {
            run = 0;
        }
    }

    let mut insertions = vec![0usize; lines.len() + 1];
    for boundary in boundaries {
        if boundary.required == 0 {
            continue;
        }
        let low = (boundary.prev_end + 1).min(lines.len());
        let high = boundary.next_start.min(lines.len());
        let existing = (low..high)
            .filter(|&index| lines[index].blank && !removed[index])
            .count();
        if existing < boundary.required {
            insertions[high.min(lines.len())] += boundary.required - existing;
        }
    }

    let newline = lines
        .iter()
        .find(|line| !line.ending.is_empty())
        .map(|line| line.ending.as_str())
        .unwrap_or("\n");
    let mut output = String::with_capacity(text.len() + 64);
    for index in 0..=lines.len() {
        for _ in 0..insertions[index] {
            output.push_str(newline);
        }
        if index < lines.len() && !removed[index] {
            output.push_str(&lines[index].text);
            output.push_str(&lines[index].ending);
        }
    }
    output
}

/// Replace blank lines with own-line marker comments before delegating to a
/// formatter that collapses consecutive blank lines. Runs are capped at
/// `keep`, leading/trailing blank lines are dropped, and blank lines inside
/// block comments or template literals are left untouched. Pair with removing
/// each marker-only output line to restore one blank line.
pub fn encode_blank_lines(text: &str, keep: u8, marker: &str) -> String {
    let lines = blank_lines(text);
    let first = lines.iter().position(|line| !line.blank);
    let last = lines.iter().rposition(|line| !line.blank);
    let (Some(first), Some(last)) = (first, last) else {
        return String::new();
    };
    let keep = keep as usize;
    let mut output = String::with_capacity(text.len());
    let mut run = 0usize;
    for (index, line) in lines.iter().enumerate() {
        if index < first || index > last {
            continue;
        }
        if line.blank {
            run += 1;
            if run <= keep {
                output.push_str(marker);
                output.push_str(&line.ending);
            }
            continue;
        }
        run = 0;
        output.push_str(&line.text);
        output.push_str(&line.ending);
    }
    output
}

#[cfg(test)]
mod blank_line_tests {
    use super::*;

    fn gap_before(text: &str, marker: &str) -> usize {
        let lines: Vec<&str> = text.lines().collect();
        let index = lines
            .iter()
            .position(|line| line.trim_start().starts_with(marker))
            .unwrap_or_else(|| panic!("missing marker {marker:?} in:\n{text}"));
        let mut count = 0;
        let mut cursor = index;
        while cursor > 0 && lines[cursor - 1].trim().is_empty() {
            count += 1;
            cursor -= 1;
        }
        count
    }

    #[test]
    fn blank_line_defaults_match_deveco_and_validate_range() {
        let defaults = BlankLineRules::default();
        assert_eq!(defaults.keep_in_code, 2);
        assert_eq!(defaults.after_imports, 1);
        assert_eq!(defaults.around_class, 1);
        assert_eq!(defaults.around_field, 0);
        assert_eq!(defaults.around_method, 1);
        assert_eq!(defaults.around_function, 1);
        assert_eq!(defaults.around_field_in_interface, 0);
        assert_eq!(defaults.around_method_in_interface, 1);
        assert_eq!(defaults.around_field_in_struct, 0);
        assert_eq!(defaults.around_method_in_struct, 1);
        assert!(defaults.valid());
        let invalid = BlankLineRules {
            keep_in_code: MAX_BLANK_LINES + 1,
            ..defaults
        };
        assert!(!invalid.valid());
    }

    #[test]
    fn caps_consecutive_blank_lines_and_preserves_indentation() {
        let rules = BlankLineRules {
            keep_in_code: 2,
            ..Default::default()
        };
        let input = "function f() {\n  a();\n   \n\n\n\n  b();\n}\n";
        let output = normalize_blank_lines(input, &rules);
        assert_eq!(gap_before(&output, "b();"), 2, "{output:?}");
        assert!(output.contains("   \n\n  b();"), "{output:?}");
        assert_eq!(normalize_blank_lines(&output, &rules), output);
        let zero = BlankLineRules {
            keep_in_code: 0,
            ..Default::default()
        };
        let compact = normalize_blank_lines(input, &zero);
        assert_eq!(gap_before(&compact, "b();"), 0, "{compact:?}");
    }

    #[test]
    fn enforces_spacing_around_imports_classes_interfaces_structs_and_methods() {
        let rules = BlankLineRules {
            keep_in_code: 3,
            after_imports: 2,
            around_class: 1,
            around_field: 1,
            around_method: 2,
            around_function: 3,
            around_field_in_interface: 2,
            around_method_in_interface: 2,
            around_field_in_struct: 2,
            around_method_in_struct: 2,
        };
        let source = concat!(
            "import { zeta } from './zeta';\n",
            "import { alpha } from './alpha';\n",
            "abstract class A {\n",
            "  x: number;\n",
            "  y: number;\n",
            "  foo() {\n",
            "    return this.x;\n",
            "  }\n",
            "  bar() {\n",
            "    return this.y;\n",
            "  }\n",
            "}\n",
            "interface I {\n",
            "  x: number;\n",
            "  foo(): void;\n",
            "  bar(): void;\n",
            "}\n",
            "@Component\n",
            "struct S {\n",
            "  @State x: number = 1;\n",
            "  @State y: number = 2;\n",
            "  build() {\n",
            "    Text('x');\n",
            "  }\n",
            "}\n",
            "function f() {\n",
            "  return 1;\n",
            "}\n",
        );
        let output = normalize_blank_lines(source, &rules);
        // imports stay grouped; after imports and around class combine to the larger rule
        assert_eq!(gap_before(&output, "import { alpha }"), 0, "{output:?}");
        assert_eq!(gap_before(&output, "abstract class A"), 2, "{output:?}");
        assert_eq!(gap_before(&output, "interface I"), 1, "{output:?}");
        assert_eq!(gap_before(&output, "@Component"), 1, "{output:?}");
        assert_eq!(gap_before(&output, "function f()"), 3, "{output:?}");
        // class fields and methods
        assert_eq!(gap_before(&output, "y: number;"), 1, "{output:?}");
        assert_eq!(gap_before(&output, "foo() {"), 2, "{output:?}");
        assert_eq!(gap_before(&output, "bar() {"), 2, "{output:?}");
        // interface fields and methods
        assert_eq!(gap_before(&output, "foo(): void;"), 2, "{output:?}");
        assert_eq!(gap_before(&output, "bar(): void;"), 2, "{output:?}");
        // struct fields and component statement
        assert_eq!(gap_before(&output, "@State y"), 2, "{output:?}");
        assert_eq!(gap_before(&output, "build() {"), 2, "{output:?}");
        assert_eq!(normalize_blank_lines(&output, &rules), output);
    }

    #[test]
    fn ignores_blank_lines_inside_comments_and_templates() {
        let rules = BlankLineRules {
            keep_in_code: 0,
            ..Default::default()
        };
        let source = concat!(
            "function f() {\n",
            "  /*\n",
            "\n",
            "  */\n",
            "  const text = `a\n",
            "\n",
            "b`;\n",
            "}\n",
        );
        let output = normalize_blank_lines(source, &rules);
        assert!(output.contains("/*\n\n  */"), "{output:?}");
        assert!(output.contains("`a\n\nb`"), "{output:?}");
    }

    #[test]
    fn encodes_blank_lines_for_formatters_that_collapse_them() {
        let input = "\nimport a from 'a';\n\n\n\nconst x = 1;\n\n";
        let encoded = encode_blank_lines(input, 2, "/*mark*/");
        assert_eq!(
            encoded,
            "import a from 'a';\n/*mark*/\n/*mark*/\nconst x = 1;\n"
        );
        let empty = encode_blank_lines("\n\n", 2, "/*mark*/");
        assert!(empty.is_empty());
    }
}
