//! Complete Current Statement (Cmd+Shift+Enter).
//!
//! Closes open delimiters that belong to the statement at the caret, appends
//! a missing semicolon or block, and moves to an indented next line.
use open_deveco_core::{EditorTransform, TextPosition, TextRange};

use crate::text::offset_at;

fn advance(base: TextPosition, text: &str) -> TextPosition {
    let mut line = base.line;
    let mut column = base.column;
    for ch in text.chars() {
        if ch == '\n' {
            line += 1;
            column = 0;
        } else {
            column += ch.len_utf16() as u32;
        }
    }
    TextPosition { line, column }
}

fn boundary_before(prefix: &str) -> usize {
    let mut boundary = 0;
    let mut in_string: Option<char> = None;
    let mut escaped = false;
    let mut line_comment = false;
    let mut block_comment = false;
    let mut chars = prefix.char_indices().peekable();
    while let Some((idx, ch)) = chars.next() {
        if line_comment {
            if ch == '\n' {
                line_comment = false;
            }
            continue;
        }
        if block_comment {
            if ch == '*' && chars.peek().is_some_and(|(_, c)| *c == '/') {
                chars.next();
                block_comment = false;
            }
            continue;
        }
        if let Some(quote) = in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == quote {
                in_string = None;
            }
            continue;
        }
        if ch == '/' && chars.peek().is_some_and(|(_, c)| *c == '/') {
            line_comment = true;
            continue;
        }
        if ch == '/' && chars.peek().is_some_and(|(_, c)| *c == '*') {
            block_comment = true;
            continue;
        }
        if matches!(ch, '\'' | '"' | '`') {
            in_string = Some(ch);
            continue;
        }
        if matches!(ch, ';' | '{' | '}') {
            boundary = idx + ch.len_utf8();
        }
    }
    boundary
}

fn open_delimiters(prefix: &str) -> Vec<(char, usize)> {
    let mut stack: Vec<(char, usize)> = Vec::new();
    let mut line_comment = false;
    let mut block_comment = false;
    let mut in_string: Option<(char, bool)> = None;
    let mut chars = prefix.char_indices().peekable();
    while let Some((idx, ch)) = chars.next() {
        if line_comment {
            if ch == '\n' {
                line_comment = false;
            }
            continue;
        }
        if block_comment {
            if ch == '*' && chars.peek().is_some_and(|(_, c)| *c == '/') {
                chars.next();
                block_comment = false;
            }
            continue;
        }
        if let Some((quote, escaped)) = in_string {
            if escaped {
                in_string = Some((quote, false));
            } else if ch == '\\' {
                in_string = Some((quote, true));
            } else if ch == quote {
                in_string = None;
            }
            continue;
        }
        if ch == '/' && chars.peek().is_some_and(|(_, c)| *c == '/') {
            line_comment = true;
            continue;
        }
        if ch == '/' && chars.peek().is_some_and(|(_, c)| *c == '*') {
            block_comment = true;
            continue;
        }
        if matches!(ch, '\'' | '"' | '`') {
            in_string = Some((ch, false));
            continue;
        }
        match ch {
            '(' | '[' | '{' => stack.push((ch, idx)),
            ')' | ']' | '}' => {
                let open = match ch {
                    ')' => '(',
                    ']' => '[',
                    _ => '{',
                };
                if stack.last().is_some_and(|(c, _)| *c == open) {
                    stack.pop();
                }
            }
            _ => {}
        }
    }
    stack
}

fn control_header(trimmed: &str) -> bool {
    let start = trimmed
        .strip_prefix("else ")
        .or_else(|| trimmed.strip_prefix("async "))
        .unwrap_or(trimmed);
    let keyword = start
        .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
        .next()
        .unwrap_or_default();
    if matches!(
        keyword,
        "if" | "for" | "while" | "switch" | "catch" | "function" | "else" | "try" | "finally"
    ) {
        return true;
    }
    // Method or constructor signature: a return type or an explicit
    // constructor keyword distinguishes `run(x): number` from a call `foo(x)`.
    let is_constructor = trimmed.starts_with("constructor(");
    let has_return_type = trimmed.contains("):") && trimmed.trim_end().ends_with(')');
    (is_constructor || has_return_type)
        && !trimmed.contains('=')
        && !trimmed.contains(';')
        && !trimmed.starts_with("return ")
        && !trimmed.starts_with("throw ")
        && !trimmed.starts_with("const ")
        && !trimmed.starts_with("let ")
        && !trimmed.starts_with("var ")
        && !trimmed.starts_with("new ")
        && !trimmed.starts_with("await ")
}

/// Compute the transform for Complete Current Statement at `pos`.
pub fn complete_statement(content: &str, pos: TextPosition) -> Option<EditorTransform> {
    let offset = offset_at(content, pos).min(content.len());
    let line_start = content[..offset].rfind('\n').map_or(0, |i| i + 1);
    let line_end = content[offset..]
        .find('\n')
        .map_or(content.len(), |i| offset + i);
    let before_line = &content[line_start..offset];
    let rest_of_line = content[offset..line_end].trim_start();
    let trimmed_before = before_line.trim();
    let line_indent: String = before_line
        .chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .collect();
    // Completing a statement is an end-of-line command. Mid-line carets may
    // be editing an expression and must not receive inserted punctuation.
    if !rest_of_line.is_empty() {
        return None;
    }
    if trimmed_before.starts_with("//") || trimmed_before.starts_with('*') {
        return None;
    }
    let prefix = &content[..offset];
    let boundary = boundary_before(prefix);
    let mut closers = String::new();
    for (open, at) in open_delimiters(prefix).into_iter().rev() {
        if at < boundary {
            continue;
        }
        match open {
            '(' => closers.push(')'),
            '[' => closers.push(']'),
            '{' => closers.push('}'),
            _ => {}
        }
    }
    if trimmed_before.is_empty() && closers.is_empty() {
        let inserted = format!("\n{line_indent}");
        return Some(EditorTransform {
            range: TextRange {
                start: pos,
                end: pos,
            },
            new_text: inserted.clone(),
            caret: Some(advance(pos, &inserted)),
        });
    }
    let current = format!("{trimmed_before}{closers}");
    let trimmed_current = current.trim_end().to_owned();
    let mut inserted = closers.clone();
    let opens_block = trimmed_current.ends_with(')') && control_header(&trimmed_current);
    let ends_with_brace = trimmed_current.ends_with('{');
    let caret_split = if ends_with_brace {
        inserted.push_str(&format!("\n{line_indent}  "));
        inserted.len()
    } else if opens_block && !trimmed_current.contains("=>") {
        inserted.push_str(&format!(" {{\n{line_indent}  \n{line_indent}}}"));
        inserted.len() - format!("\n{line_indent}}}").len()
    } else {
        let needs_semicolon = !trimmed_current.is_empty()
            && !trimmed_current.ends_with([';', '{', '}', ':', ','])
            && !trimmed_current.ends_with("=>")
            && !trimmed_current.starts_with("case ")
            && !trimmed_current.starts_with("default")
            && !trimmed_current.starts_with('@');
        if needs_semicolon {
            inserted.push(';');
        }
        inserted.push_str(&format!("\n{line_indent}"));
        inserted.len()
    };
    if inserted.is_empty() {
        return None;
    }
    let caret = advance(pos, &inserted[..caret_split]);
    Some(EditorTransform {
        range: TextRange {
            start: pos,
            end: pos,
        },
        new_text: inserted,
        caret: Some(caret),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str, line: u32, column: u32) -> Option<EditorTransform> {
        complete_statement(text, TextPosition { line, column })
    }

    #[test]
    fn closes_delimiters_semicolon_and_moves_to_indented_line() {
        let t = at("  const x = compute(a, b(", 0, 26).unwrap();
        assert_eq!(t.new_text, "));\n  ");
        assert_eq!(t.caret.unwrap().column, 2);
        assert_eq!(t.caret.unwrap().line, 1);

        let t = at("    return value", 0, 16).unwrap();
        assert_eq!(t.new_text, ";\n    ");
        assert_eq!(t.caret.unwrap().line, 1);
    }

    #[test]
    fn leaves_existing_closers_untouched() {
        let text = "foo(bar)";
        let t = at(text, 0, 8).unwrap();
        assert_eq!(t.new_text, ";\n");
        let text = "foo(bar)";
        let t = at(text, 0, 4);
        // Caret in the middle of a statement is not completed.
        assert!(t.is_none());
        let t = at("foo(bar", 0, 7).unwrap();
        assert_eq!(t.new_text, ");\n");
    }

    #[test]
    fn control_headers_open_a_block_and_place_the_caret_inside() {
        let t = at("if (ready", 0, 9).unwrap();
        assert_eq!(t.new_text, ") {\n  \n}");
        assert_eq!(t.caret.unwrap(), TextPosition { line: 1, column: 2 });
        let t = at("  if (ready) {", 0, 14).unwrap();
        assert_eq!(t.new_text, "\n    ");
    }

    #[test]
    fn comments_and_blank_lines_do_not_gain_semicolons() {
        assert!(at("// note", 0, 7).is_none());
        let t = at("if (a) {\n  ", 1, 2).unwrap();
        assert_eq!(t.new_text, "\n  ");
    }
}
