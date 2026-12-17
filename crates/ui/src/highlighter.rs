//! ArkTS / TypeScript 增量语法高亮器，为 NSH `Editor` 补充 `import` / `from` / `as` / `@kit.*` 包名字符串与 ArkUI 装饰器高亮。

use std::{ops::Range, time::{Duration, Instant}};

use nsh_base::editor::{
    EditorHighlighter, EditorLanguage, EditorText, EditorTextEdit, EditorToken, EditorTokens,
    register_highlighter, register_language,
};

static ARKTS_LANGUAGE: EditorLanguage = EditorLanguage::new("ArkTS")
    .aliases(&["arkts", "ets"])
    .extensions(&["ets"])
    .line_comment("//")
    .block_comment("/*", "*/")
    .brackets(&[('(', ')'), ('[', ']'), ('{', '}'), ('<', '>')])
    .auto_close(&[
        ('(', ')'),
        ('[', ']'),
        ('{', '}'),
        ('"', '"'),
        ('\'', '\''),
        ('`', '`'),
    ])
    .word_chars("$@")
    .string_quotes("\"'`")
    .tab_size(2);

static TYPESCRIPT_LANGUAGE: EditorLanguage = EditorLanguage::new("TypeScript")
    .aliases(&["typescript", "ts", "typescriptreact", "tsx"])
    .extensions(&["ts", "tsx", "mts", "cts"])
    .line_comment("//")
    .block_comment("/*", "*/")
    .brackets(&[('(', ')'), ('[', ']'), ('{', '}'), ('<', '>')])
    .auto_close(&[
        ('(', ')'),
        ('[', ']'),
        ('{', '}'),
        ('"', '"'),
        ('\'', '\''),
        ('`', '`'),
    ])
    .word_chars("$@")
    .string_quotes("\"'`")
    .tab_size(2);

/// 在 NSH 引擎初始化期间注册 ArkTS / TypeScript 语言定义与增量高亮器。
pub fn register_ide_languages() {
    register_language(&ARKTS_LANGUAGE);
    register_language(&TYPESCRIPT_LANGUAGE);
    register_highlighter("arkts", || Box::new(ArkTsHighlighter::new()));
    register_highlighter("typescript", || Box::new(ArkTsHighlighter::new()));
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum LexState {
    #[default]
    Normal,
    BlockComment,
    TemplateString,
}

#[derive(Debug, Clone, Copy, Default)]
struct LineMeta {
    start: LexState,
    done: bool,
}

/// 面向 ArkTS（`.ets`）与 TypeScript（`.ts`）的增量行级词法高亮器。
#[derive(Debug, Default)]
pub struct ArkTsHighlighter {
    lines: Vec<LineMeta>,
    frontier: usize,
    line_buf: String,
}

impl ArkTsHighlighter {
    pub fn new() -> Self {
        Self::default()
    }
}

impl EditorHighlighter for ArkTsHighlighter {
    fn edited(&mut self, edit: &EditorTextEdit) {
        let start = edit.first_line.min(self.lines.len());
        let old_end = start.saturating_add(edit.old_line_count).min(self.lines.len());
        self.lines.splice(
            start..old_end,
            std::iter::repeat_n(LineMeta::default(), edit.new_line_count),
        );
        self.frontier = self.frontier.min(start);
    }

    fn highlight(
        &mut self,
        text: &EditorText,
        last_line: usize,
        budget: Duration,
        tokens: &mut EditorTokens,
    ) -> bool {
        let total_lines = text.rope().len_lines();
        if total_lines == 0 {
            self.lines.clear();
            self.frontier = 0;
            return true;
        }
        if self.lines.len() != total_lines {
            self.lines.resize(total_lines, LineMeta::default());
        }
        let target = last_line.min(total_lines - 1);
        if self.frontier > target {
            return true;
        }

        let started = Instant::now();
        let start_line = self.frontier;
        let mut offset = text.rope().line_to_byte(start_line);

        for line_idx in start_line..=target {
            let in_state = if line_idx == 0 {
                LexState::Normal
            } else {
                self.lines[line_idx].start
            };
            let has_nl = text.read_line(offset, &mut self.line_buf);
            let raw_len = self.line_buf.len();
            let content = if has_nl {
                self.line_buf.strip_suffix('\n').unwrap_or(&self.line_buf)
            } else {
                self.line_buf.as_str()
            };

            let (line_tokens, out_state) = tokenize_arkts_line(content, in_state);
            tokens.line(line_idx, line_tokens);
            self.lines[line_idx].done = true;
            self.frontier = line_idx + 1;
            offset += raw_len;

            if line_idx + 1 < total_lines {
                if self.lines[line_idx + 1].start != out_state {
                    self.lines[line_idx + 1].start = out_state;
                    self.lines[line_idx + 1].done = false;
                } else if self.lines[line_idx + 1].done {
                    while self.frontier < total_lines && self.lines[self.frontier].done {
                        offset += text.rope().line(self.frontier).len_bytes();
                        self.frontier += 1;
                    }
                    if self.frontier > target {
                        break;
                    }
                }
            }

            if line_idx > start_line && started.elapsed() >= budget {
                break;
            }
        }

        self.frontier > target || self.frontier >= total_lines
    }

    fn frontier(&self) -> usize {
        self.frontier
    }

    fn guess(
        &mut self,
        text: &EditorText,
        first_line: usize,
        offset: usize,
        last_line: usize,
        tokens: &mut EditorTokens,
    ) -> bool {
        let mut cur_offset = offset;
        let mut state = LexState::Normal;
        for line_idx in first_line..=last_line {
            if cur_offset >= text.len() {
                break;
            }
            let has_nl = text.read_line(cur_offset, &mut self.line_buf);
            let raw_len = self.line_buf.len();
            if raw_len == 0 {
                break;
            }
            let content = if has_nl {
                self.line_buf.strip_suffix('\n').unwrap_or(&self.line_buf)
            } else {
                self.line_buf.as_str()
            };
            let (line_tokens, next_state) = tokenize_arkts_line(content, state);
            tokens.line(line_idx, line_tokens);
            state = next_state;
            cur_offset += raw_len;
        }
        true
    }
}

fn tokenize_arkts_line(line: &str, mut state: LexState) -> (Vec<(Range<usize>, EditorToken)>, LexState) {
    let mut out = Vec::new();
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut prev_non_ws: Option<u8> = None;

    while i < len {
        match state {
            LexState::BlockComment => {
                if let Some(rel) = line[i..].find("*/") {
                    let end = i + rel + 2;
                    out.push((i..end, EditorToken::Comment));
                    i = end;
                    state = LexState::Normal;
                    prev_non_ws = Some(b'/');
                } else {
                    out.push((i..len, EditorToken::Comment));
                    return (out, LexState::BlockComment);
                }
            }
            LexState::TemplateString => {
                let start = i;
                let (end, closed) = scan_string_body(line, i, b'`');
                out.push((start..end, EditorToken::String));
                i = end;
                if closed {
                    state = LexState::Normal;
                    prev_non_ws = Some(b'`');
                } else {
                    return (out, LexState::TemplateString);
                }
            }
            LexState::Normal => {
                let b = bytes[i];
                if b == b' ' || b == b'\t' || b == b'\r' {
                    i += 1;
                    continue;
                }
                if b == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
                    out.push((i..len, EditorToken::Comment));
                    return (out, LexState::Normal);
                }
                if b == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
                    if let Some(rel) = line[i + 2..].find("*/") {
                        let end = i + 2 + rel + 2;
                        out.push((i..end, EditorToken::Comment));
                        i = end;
                        prev_non_ws = Some(b'/');
                        continue;
                    } else {
                        out.push((i..len, EditorToken::Comment));
                        return (out, LexState::BlockComment);
                    }
                }
                if b == b'"' || b == b'\'' {
                    let start = i;
                    let (end, _) = scan_string_body(line, i + 1, b);
                    out.push((start..end, EditorToken::String));
                    i = end;
                    prev_non_ws = Some(b);
                    continue;
                }
                if b == b'`' {
                    let start = i;
                    let (end, closed) = scan_string_body(line, i + 1, b'`');
                    out.push((start..end, EditorToken::String));
                    i = end;
                    if closed {
                        prev_non_ws = Some(b'`');
                        continue;
                    } else {
                        return (out, LexState::TemplateString);
                    }
                }
                if b == b'@' && i + 1 < len && is_ident_start_at(line, i + 1) {
                    let end = scan_ident_end(line, i + 1);
                    out.push((i..end, EditorToken::Attr));
                    i = end;
                    prev_non_ws = Some(b'a');
                    continue;
                }
                if b.is_ascii_digit()
                    || (b == b'.' && i + 1 < len && bytes[i + 1].is_ascii_digit())
                {
                    let end = scan_number_end(bytes, i);
                    out.push((i..end, EditorToken::Number));
                    i = end;
                    prev_non_ws = Some(b'0');
                    continue;
                }
                if is_ident_start_at(line, i) {
                    let end = scan_ident_end(line, i);
                    let word = &line[i..end];
                    let prev_was_dot = prev_non_ws == Some(b'.');
                    let next_is_lparen = bytes[end..]
                        .iter()
                        .copied()
                        .find(|&c| c != b' ' && c != b'\t')
                        == Some(b'(');
                    if let Some(tok) = classify_word(word, prev_was_dot, next_is_lparen) {
                        out.push((i..end, tok));
                    }
                    i = end;
                    prev_non_ws = Some(b'a');
                    continue;
                }

                let ch_len = line[i..].chars().next().map_or(1, char::len_utf8);
                prev_non_ws = if ch_len == 1 { Some(b) } else { None };
                i += ch_len;
            }
        }
    }

    (out, state)
}

fn scan_string_body(line: &str, mut i: usize, quote: u8) -> (usize, bool) {
    let bytes = line.as_bytes();
    let len = bytes.len();
    while i < len {
        let b = bytes[i];
        if b == b'\\' {
            i += 1;
            if i < len {
                let ch_len = line[i..].chars().next().map_or(1, char::len_utf8);
                i += ch_len;
            }
            continue;
        }
        if b == quote {
            return (i + 1, true);
        }
        let ch_len = line[i..].chars().next().map_or(1, char::len_utf8);
        i += ch_len;
    }
    (len, false)
}

fn scan_number_end(bytes: &[u8], mut i: usize) -> usize {
    let len = bytes.len();
    if bytes[i] == b'0' && i + 1 < len {
        match bytes[i + 1] {
            b'x' | b'X' => {
                i += 2;
                while i < len && (bytes[i].is_ascii_hexdigit() || bytes[i] == b'_') {
                    i += 1;
                }
                return i;
            }
            b'b' | b'B' => {
                i += 2;
                while i < len && (matches!(bytes[i], b'0' | b'1' | b'_')) {
                    i += 1;
                }
                return i;
            }
            b'o' | b'O' => {
                i += 2;
                while i < len && (matches!(bytes[i], b'0'..=b'7' | b'_')) {
                    i += 1;
                }
                return i;
            }
            _ => {}
        }
    }
    while i < len && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
        i += 1;
    }
    if i + 1 < len && bytes[i] == b'.' && bytes[i + 1].is_ascii_digit() {
        i += 1;
        while i < len && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
            i += 1;
        }
    }
    if i < len && (bytes[i] == b'e' || bytes[i] == b'E') {
        let exp_start = i;
        i += 1;
        if i < len && (bytes[i] == b'+' || bytes[i] == b'-') {
            i += 1;
        }
        let digit_start = i;
        while i < len && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
            i += 1;
        }
        if i == digit_start {
            i = exp_start;
        }
    }
    if i < len && bytes[i] == b'n' {
        i += 1;
    }
    i
}

fn is_ident_start_at(line: &str, i: usize) -> bool {
    let Some(ch) = line[i..].chars().next() else {
        return false;
    };
    ch.is_ascii_alphabetic() || ch == '_' || ch == '$' || (!ch.is_ascii() && ch.is_alphabetic())
}

fn scan_ident_end(line: &str, mut i: usize) -> usize {
    while let Some(ch) = line[i..].chars().next() {
        if ch.is_ascii_alphanumeric()
            || ch == '_'
            || ch == '$'
            || (!ch.is_ascii() && ch.is_alphanumeric())
        {
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    i
}

fn classify_word(word: &str, prev_was_dot: bool, next_is_lparen: bool) -> Option<EditorToken> {
    if prev_was_dot {
        return Some(if next_is_lparen {
            EditorToken::Title
        } else {
            EditorToken::Attr
        });
    }

    if matches!(
        word,
        "import"
            | "from"
            | "as"
            | "export"
            | "default"
            | "type"
            | "struct"
            | "class"
            | "interface"
            | "enum"
            | "function"
            | "const"
            | "let"
            | "var"
            | "return"
            | "if"
            | "else"
            | "for"
            | "while"
            | "do"
            | "switch"
            | "case"
            | "break"
            | "continue"
            | "try"
            | "catch"
            | "finally"
            | "throw"
            | "new"
            | "delete"
            | "typeof"
            | "instanceof"
            | "void"
            | "in"
            | "of"
            | "async"
            | "await"
            | "yield"
            | "extends"
            | "implements"
            | "public"
            | "private"
            | "protected"
            | "readonly"
            | "static"
            | "abstract"
            | "override"
            | "declare"
            | "namespace"
            | "module"
            | "keyof"
            | "infer"
            | "is"
            | "asserts"
            | "satisfies"
            | "get"
            | "set"
            | "constructor"
            | "super"
            | "this"
            | "build"
            | "aboutToAppear"
            | "aboutToDisappear"
            | "onPageShow"
            | "onPageHide"
            | "onBackPress"
    ) {
        return Some(EditorToken::Keyword);
    }

    if matches!(word, "true" | "false" | "null" | "undefined" | "NaN" | "Infinity") {
        return Some(EditorToken::Number);
    }

    if matches!(
        word,
        "string"
            | "number"
            | "boolean"
            | "object"
            | "any"
            | "unknown"
            | "never"
            | "bigint"
            | "symbol"
            | "Resource"
            | "ResourceStr"
            | "ResourceColor"
            | "Length"
            | "NavPathStack"
            | "Promise"
            | "Array"
            | "Record"
            | "Map"
            | "Set"
            | "Partial"
            | "Required"
            | "Readonly"
            | "Pick"
            | "Omit"
            | "Error"
            | "BusinessError"
    ) {
        return Some(EditorToken::Built);
    }

    if next_is_lparen || word.chars().next().is_some_and(|c| c.is_ascii_uppercase()) {
        return Some(EditorToken::Title);
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn highlights_arkts_imports_from_and_package_names() {
        let line1 = r#"import { common } from "@kit.AbilityKit";"#;
        let (toks1, st1) = tokenize_arkts_line(line1, LexState::Normal);
        assert_eq!(st1, LexState::Normal);

        let slice = |toks: &[(Range<usize>, EditorToken)], line: &str, text: &str| {
            toks.iter()
                .find(|(r, _)| &line[r.clone()] == text)
                .map(|(_, k)| *k)
        };
        assert_eq!(slice(&toks1, line1, "import"), Some(EditorToken::Keyword));
        assert_eq!(slice(&toks1, line1, "from"), Some(EditorToken::Keyword));
        assert_eq!(
            slice(&toks1, line1, r#""@kit.AbilityKit""#),
            Some(EditorToken::String)
        );

        let line3 = r#"import { bindLaunchSurface, NshSurface } from "@nsh/harmonyos";"#;
        let (toks3, _) = tokenize_arkts_line(line3, LexState::Normal);
        assert_eq!(slice(&toks3, line3, "from"), Some(EditorToken::Keyword));
        assert_eq!(slice(&toks3, line3, "NshSurface"), Some(EditorToken::Title));
        assert_eq!(
            slice(&toks3, line3, r#""@nsh/harmonyos""#),
            Some(EditorToken::String)
        );

        let line4 = r#"import hilog from "@ohos.hilog";"#;
        let (toks4, _) = tokenize_arkts_line(line4, LexState::Normal);
        assert_eq!(slice(&toks4, line4, "from"), Some(EditorToken::Keyword));
        assert_eq!(
            slice(&toks4, line4, r#""@ohos.hilog""#),
            Some(EditorToken::String)
        );

        let line5 = r#"import axios from "@ohos/axios";"#;
        let (toks5, _) = tokenize_arkts_line(line5, LexState::Normal);
        assert_eq!(slice(&toks5, line5, "from"), Some(EditorToken::Keyword));
        assert_eq!(
            slice(&toks5, line5, r#""@ohos/axios""#),
            Some(EditorToken::String)
        );
    }

    #[test]
    fn highlights_arkui_decorators_and_multiline_comments() {
        let (t1, st1) = tokenize_arkts_line("/* block comment", LexState::Normal);
        assert_eq!(st1, LexState::BlockComment);
        assert_eq!(t1[0].1, EditorToken::Comment);

        let (t2, st2) = tokenize_arkts_line("still comment */ @Component struct Index {", st1);
        assert_eq!(st2, LexState::Normal);
        assert_eq!(t2[0].1, EditorToken::Comment);
        assert_eq!(t2[1].1, EditorToken::Attr);
        assert_eq!(t2[2].1, EditorToken::Keyword);
        assert_eq!(t2[3].1, EditorToken::Title);
    }
}
