use std::path::Path;

use open_deveco_core::{CoreResult, OutlineSymbol};

#[derive(Clone, Copy)]
struct Scope {
    sym_idx: usize,
    open_depth: usize,
    is_type: bool,
}

#[derive(Default)]
struct ScannerState {
    in_block_comment: bool,
    in_template: bool,
    template_braces: Vec<usize>,
    in_string: Option<u8>,
    brace_depth: usize,
    paren_depth: usize,
    allow_single_quote_string: bool,
}

/// 提取源代码文件的结构化大纲符号（Structure 面板消费）。
pub fn extract_outline(file_path: &Path, content: &str) -> CoreResult<Vec<OutlineSymbol>> {
    let ext = file_path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    match ext.as_str() {
        "json" | "json5" => Ok(extract_json_outline(content)),
        _ => Ok(extract_code_outline(&ext, content)),
    }
}

fn extract_json_outline(content: &str) -> Vec<OutlineSymbol> {
    let mut symbols = Vec::new();
    let mut scopes: Vec<Scope> = Vec::new();
    let mut lexer = ScannerState::default();

    for (idx, raw_line) in content.lines().enumerate() {
        let line_no = (idx + 1) as u32;
        let indent = raw_line.chars().take_while(|c| *c == ' ').count();
        let trimmed = raw_line.trim();
        let was_comment = lexer.in_block_comment;
        let depth_before = lexer.brace_depth;

        let mut added_sym = None;
        if !was_comment
            && indent <= 4
            && trimmed.starts_with('"')
            && let Some((key, _)) = trimmed[1..].split_once('"')
        {
            let sym_idx = symbols.len();
            symbols.push(OutlineSymbol {
                name: key.to_owned(),
                kind: "key".to_owned(),
                line: line_no,
                depth: usize::from(indent >= 2).max(scopes.len()),
                start_line: Some(line_no),
                end_line: None,
                range_exact: false,
            });
            added_sym = Some(sym_idx);
        }

        let mut opened_for_key = false;
        scan_json_line(raw_line, &mut lexer, |opened, depth_after| {
            if opened {
                if let Some(sym_idx) = added_sym.take() {
                    scopes.push(Scope {
                        sym_idx,
                        open_depth: depth_before,
                        is_type: false,
                    });
                    opened_for_key = true;
                }
            } else {
                while let Some(top) = scopes
                    .last()
                    .filter(|s| s.open_depth >= depth_after)
                    .copied()
                {
                    scopes.pop();
                    symbols[top.sym_idx].end_line = Some(line_no);
                    symbols[top.sym_idx].range_exact = true;
                }
            }
        });

        if let Some(sym_idx) = added_sym
            && !opened_for_key
        {
            symbols[sym_idx].end_line = Some(line_no);
            symbols[sym_idx].range_exact = true;
        }
    }
    symbols
}

fn scan_json_line(line: &str, state: &mut ScannerState, mut on_container: impl FnMut(bool, usize)) {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if state.in_block_comment {
            if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/') {
                state.in_block_comment = false;
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        if let Some(q) = state.in_string {
            if bytes[i] == b'\\' {
                i += 2;
            } else if bytes[i] == q {
                state.in_string = None;
                i += 1;
            } else {
                i += 1;
            }
            continue;
        }
        match bytes[i] {
            b'/' if bytes.get(i + 1) == Some(&b'/') => break,
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                state.in_block_comment = true;
                i += 2;
            }
            b'"' | b'\'' => {
                state.in_string = Some(bytes[i]);
                i += 1;
            }
            b'{' | b'[' => {
                state.brace_depth += 1;
                on_container(true, state.brace_depth);
                i += 1;
            }
            b'}' | b']' => {
                state.brace_depth = state.brace_depth.saturating_sub(1);
                on_container(false, state.brace_depth);
                i += 1;
            }
            _ => i += 1,
        }
    }
    state.in_string = None;
}

fn extract_code_outline(ext: &str, content: &str) -> Vec<OutlineSymbol> {
    let mut symbols = Vec::new();
    let mut scopes: Vec<Scope> = Vec::new();
    let mut pending_decorators: Vec<(u32, String)> = Vec::new();
    let mut pending_open: Option<(usize, bool, bool)> = None;
    let mut lexer = ScannerState {
        allow_single_quote_string: !matches!(
            ext,
            "rs" | "c" | "cc" | "cpp" | "cxx" | "h" | "hh" | "hpp" | "hxx"
        ),
        ..Default::default()
    };

    for (idx, raw_line) in content.lines().enumerate() {
        let line_no = (idx + 1) as u32;
        let trimmed = raw_line.trim();
        let can_parse_decl = !lexer.in_block_comment && !lexer.in_template;

        if can_parse_decl
            && !trimmed.is_empty()
            && !trimmed.starts_with("//")
            && !trimmed.starts_with("/*")
        {
            if trimmed.starts_with('@') {
                let dec = trimmed
                    .split(['(', ' '])
                    .next()
                    .unwrap_or(trimmed)
                    .to_owned();
                pending_decorators.push((line_no, dec));
                if let Some((sym_kind, sym_name, is_type, is_field)) =
                    parse_member_after_decorator(trimmed)
                {
                    let start_line = pending_decorators.first().map_or(line_no, |(l, _)| *l);
                    let sym_idx = symbols.len();
                    symbols.push(OutlineSymbol {
                        name: sym_name,
                        kind: sym_kind,
                        line: line_no,
                        depth: scopes.len(),
                        start_line: Some(start_line),
                        end_line: None,
                        range_exact: false,
                    });
                    pending_open = Some((sym_idx, is_type, is_field));
                    pending_decorators.clear();
                }
            } else {
                let in_type_scope = scopes.iter().any(|s| s.is_type);
                let in_fn_scope = scopes.iter().any(|s| !s.is_type);
                let decl = strip_modifiers(trimmed);
                if let Some((kw, name)) = parse_type_decl(decl) {
                    let start_line = pending_decorators.first().map_or(line_no, |(l, _)| *l);
                    let kind = if pending_decorators.is_empty() {
                        kw.to_owned()
                    } else {
                        let decs = pending_decorators
                            .iter()
                            .map(|(_, d)| d.as_str())
                            .collect::<Vec<_>>();
                        format!("{} {kw}", decs.join(" "))
                    };
                    let sym_idx = symbols.len();
                    symbols.push(OutlineSymbol {
                        name,
                        kind,
                        line: line_no,
                        depth: scopes.len(),
                        start_line: Some(start_line),
                        end_line: None,
                        range_exact: false,
                    });
                    pending_open = Some((sym_idx, true, false));
                    pending_decorators.clear();
                } else if let Some(fn_name) = parse_fn_decl(trimmed, in_type_scope, in_fn_scope) {
                    let start_line = pending_decorators.first().map_or(line_no, |(l, _)| *l);
                    let kind = if pending_decorators.is_empty() {
                        if in_type_scope {
                            "method".to_owned()
                        } else {
                            "function".to_owned()
                        }
                    } else {
                        let decs = pending_decorators
                            .iter()
                            .map(|(_, d)| d.as_str())
                            .collect::<Vec<_>>();
                        format!("{} method", decs.join(" "))
                    };
                    let sym_idx = symbols.len();
                    symbols.push(OutlineSymbol {
                        name: fn_name,
                        kind,
                        line: line_no,
                        depth: scopes.len(),
                        start_line: Some(start_line),
                        end_line: None,
                        range_exact: false,
                    });
                    pending_open = Some((sym_idx, false, false));
                    pending_decorators.clear();
                }
            }
        }

        scan_code_line(raw_line, &mut lexer, |event| match event {
            CodeEvent::OpenBrace(depth_before) => {
                if let Some((sym_idx, is_type, _)) = pending_open.take() {
                    scopes.push(Scope {
                        sym_idx,
                        open_depth: depth_before,
                        is_type,
                    });
                }
            }
            CodeEvent::CloseBrace(depth_after) => {
                while let Some(top) = scopes
                    .last()
                    .filter(|s| s.open_depth >= depth_after)
                    .copied()
                {
                    scopes.pop();
                    symbols[top.sym_idx].end_line = Some(line_no);
                    symbols[top.sym_idx].range_exact = true;
                }
            }
            CodeEvent::Semicolon(depth_now, paren_now) => {
                if paren_now == 0
                    && let Some((sym_idx, _, _)) = pending_open
                {
                    let expected = scopes.last().map_or(0, |s| s.open_depth + 1);
                    if depth_now == expected {
                        symbols[sym_idx].end_line = Some(line_no);
                        symbols[sym_idx].range_exact = true;
                        pending_open = None;
                    }
                }
            }
        });

        if let Some((sym_idx, _, true)) = pending_open
            && lexer.paren_depth == 0
            && lexer.brace_depth == scopes.last().map_or(0, |s| s.open_depth + 1)
        {
            symbols[sym_idx].end_line = Some(line_no);
            symbols[sym_idx].range_exact = true;
            pending_open = None;
        }
    }
    symbols
}

enum CodeEvent {
    OpenBrace(usize),
    CloseBrace(usize),
    Semicolon(usize, usize),
}

fn scan_code_line(line: &str, state: &mut ScannerState, mut on_event: impl FnMut(CodeEvent)) {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if state.in_block_comment {
            if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/') {
                state.in_block_comment = false;
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        if state.in_template {
            if bytes[i] == b'\\' {
                i += 2;
            } else if bytes[i] == b'`' {
                state.in_template = false;
                i += 1;
            } else if bytes[i] == b'$' && bytes.get(i + 1) == Some(&b'{') {
                state.template_braces.push(state.brace_depth);
                state.brace_depth += 1;
                state.in_template = false;
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        if let Some(q) = state.in_string {
            if bytes[i] == b'\\' {
                i += 2;
            } else if bytes[i] == q {
                state.in_string = None;
                i += 1;
            } else {
                i += 1;
            }
            continue;
        }
        match bytes[i] {
            b'/' if bytes.get(i + 1) == Some(&b'/') => break,
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                state.in_block_comment = true;
                i += 2;
            }
            b'"' => {
                state.in_string = Some(b'"');
                i += 1;
            }
            b'`' => {
                state.in_template = true;
                i += 1;
            }
            b'\'' => {
                if state.allow_single_quote_string {
                    state.in_string = Some(b'\'');
                    i += 1;
                } else if let Some(after_char) = skip_char_literal(line, i) {
                    i = after_char;
                } else {
                    i += 1;
                }
            }
            b'(' => {
                state.paren_depth += 1;
                i += 1;
            }
            b')' => {
                state.paren_depth = state.paren_depth.saturating_sub(1);
                i += 1;
            }
            b'{' => {
                let depth_before = state.brace_depth;
                state.brace_depth += 1;
                on_event(CodeEvent::OpenBrace(depth_before));
                i += 1;
            }
            b'}' => {
                state.brace_depth = state.brace_depth.saturating_sub(1);
                if state.template_braces.last() == Some(&state.brace_depth) {
                    state.template_braces.pop();
                    state.in_template = true;
                } else {
                    on_event(CodeEvent::CloseBrace(state.brace_depth));
                }
                i += 1;
            }
            b';' => {
                on_event(CodeEvent::Semicolon(state.brace_depth, state.paren_depth));
                i += 1;
            }
            _ => i += 1,
        }
    }
    state.in_string = None;
}

fn skip_char_literal(line: &str, quote_pos: usize) -> Option<usize> {
    let rest = line.get(quote_pos + 1..)?;
    if let Some(after_esc) = rest.strip_prefix('\\') {
        let mut chars = after_esc.chars();
        let esc = chars.next()?;
        let body = &after_esc[esc.len_utf8()..];
        if esc == 'u'
            && let Some(brace) = body.strip_prefix('{')
            && let Some((hex, _)) = brace.split_once('}')
            && !hex.is_empty()
            && hex.len() <= 6
            && hex.chars().all(|c| c.is_ascii_hexdigit())
        {
            let close = quote_pos + 1 + 2 + 1 + hex.len() + 1;
            return line
                .as_bytes()
                .get(close)
                .is_some_and(|&b| b == b'\'')
                .then_some(close + 1);
        }
        if esc == 'x' && body.len() >= 2 && body.as_bytes().get(2) == Some(&b'\'') {
            return Some(quote_pos + 1 + 4 + 1);
        }
        if body.starts_with('\'') {
            return Some(quote_pos + 1 + 1 + esc.len_utf8() + 1);
        }
        return None;
    }
    let ch = rest.chars().next()?;
    (ch != '\'' && line.as_bytes().get(quote_pos + 1 + ch.len_utf8()) == Some(&b'\''))
        .then_some(quote_pos + 1 + ch.len_utf8() + 1)
}

fn strip_modifiers(mut line: &str) -> &str {
    loop {
        let prev = line;
        for prefix in [
            "export default ",
            "export ",
            "pub(crate) ",
            "pub(super) ",
            "pub ",
            "public ",
            "private ",
            "protected ",
            "internal ",
            "open ",
            "static ",
            "override ",
            "abstract ",
            "virtual ",
            "inline ",
            "async ",
            "unsafe ",
        ] {
            if let Some(rest) = line.strip_prefix(prefix) {
                line = rest.trim_start();
                break;
            }
        }
        if line == prev {
            return line;
        }
    }
}

fn parse_type_decl(line: &str) -> Option<(&'static str, String)> {
    for kw in ["struct", "class", "interface", "enum", "trait", "namespace"] {
        if let Some(rest) = line.strip_prefix(kw)
            && rest.starts_with(char::is_whitespace)
        {
            let ident = rest
                .trim_start()
                .split(|c: char| !c.is_alphanumeric() && c != '_')
                .next()
                .unwrap_or("")
                .to_owned();
            if !ident.is_empty() {
                return Some((kw, ident));
            }
        }
    }
    None
}

fn strip_line_comment(line: &str) -> &str {
    let bytes = line.as_bytes();
    let mut quote: Option<u8> = None;
    let mut i = 0;
    while i < bytes.len() {
        if let Some(q) = quote {
            if bytes[i] == b'\\' {
                i += 2;
                continue;
            }
            if bytes[i] == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        if matches!(bytes[i], b'"' | b'\'' | b'`') {
            quote = Some(bytes[i]);
            i += 1;
            continue;
        }
        if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'/') {
            return line[..i].trim();
        }
        i += 1;
    }
    line.trim()
}

fn parse_fn_decl(raw_trimmed: &str, in_type_scope: bool, in_fn_scope: bool) -> Option<String> {
    let line = strip_modifiers(raw_trimmed);
    for kw in ["function* ", "function ", "func ", "fn "] {
        if let Some(rest) = line.strip_prefix(kw) {
            let ident = rest
                .trim_start()
                .split(|c: char| !c.is_alphanumeric() && c != '_')
                .next()
                .unwrap_or("")
                .to_owned();
            if !ident.is_empty() {
                return Some(ident);
            }
        }
    }
    if in_fn_scope {
        return None;
    }
    let header = strip_line_comment(line);
    let (before_paren, _) = header.split_once('(')?;
    let before_paren = before_paren.trim();
    if before_paren.is_empty()
        || before_paren.contains(['=', '.', ';', '?', '!', '"', '\''])
        || is_control_keyword(before_paren)
    {
        return None;
    }
    let opens_brace = header.contains('{');
    let multi_line_sig = !header.ends_with(';')
        && (header.ends_with('(')
            || header.ends_with(',')
            || header.ends_with(')')
            || in_type_scope);
    if !opens_brace && !multi_line_sig {
        return None;
    }
    let candidate = if in_type_scope
        && before_paren
            .chars()
            .all(|c| c.is_alphanumeric() || c == '_')
    {
        before_paren
    } else if !in_type_scope && before_paren.contains(char::is_whitespace) {
        // Require a return/qualifier prefix at top level so bare `call(...) {` is never matched.
        before_paren
            .rsplit(|c: char| c.is_whitespace() || matches!(c, '*' | '&' | ':'))
            .find(|part| !part.is_empty())?
    } else {
        return None;
    };
    (!candidate.is_empty()
        && !is_control_keyword(candidate)
        && candidate.chars().all(|c| c.is_alphanumeric() || c == '_'))
    .then(|| candidate.to_owned())
}

fn is_control_keyword(word: &str) -> bool {
    let first = word
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .next()
        .unwrap_or("");
    matches!(
        first,
        "if" | "else"
            | "for"
            | "while"
            | "switch"
            | "catch"
            | "match"
            | "return"
            | "throw"
            | "await"
            | "yield"
            | "new"
            | "delete"
            | "sizeof"
            | "typeof"
    )
}

fn parse_member_after_decorator(trimmed: &str) -> Option<(String, String, bool, bool)> {
    let (dec, rest) = trimmed.split_once(char::is_whitespace)?;
    let rest = rest.trim_start();
    if let Some((kw, name)) = parse_type_decl(strip_modifiers(rest)) {
        return Some((format!("{dec} {kw}"), name, true, false));
    }
    if let Some(name) = parse_fn_decl(rest, true, false) {
        return Some((dec.to_owned(), name, false, false));
    }
    let field_name = rest
        .split([':', '=', ' '])
        .next()
        .unwrap_or("")
        .trim()
        .to_owned();
    if !field_name.is_empty() && field_name.chars().all(|c| c.is_alphanumeric() || c == '_') {
        return Some((dec.to_owned(), field_name, false, true));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_exact_spans_for_adjacent_short_long_nested_comment_and_eof_symbols() {
        let mut lines = vec![
            "// comment with fake } brace".to_owned(),
            "export function shortOne(): number {".to_owned(),
            "  return 1;".to_owned(),
            "}".to_owned(),
            "export function nextSibling(): string {".to_owned(),
            "  const text = \"literal } {\";".to_owned(),
            "  const tmpl = `a ${ { k: 1 } } }`;".to_owned(),
            "  return text + tmpl;".to_owned(),
            "}".to_owned(),
            "@Component".to_owned(),
            "struct Widget {".to_owned(),
            "  @State count: number = 0".to_owned(),
            "  build() {".to_owned(),
            "    Row() {".to_owned(),
            "      Text('hi }')".to_owned(),
            "    }".to_owned(),
            "  }".to_owned(),
            "}".to_owned(),
            "export function longTail(): number {".to_owned(),
            "  let acc = 0;".to_owned(),
        ];
        for i in 1..=25 {
            lines.push(format!("  acc += {i};"));
        }
        lines.push("  return acc;".to_owned());
        lines.push("}".to_owned());

        let src = lines.join("\n");
        let symbols = extract_outline(Path::new("Sample.ets"), &src).unwrap();
        let by_name = |name: &str| symbols.iter().find(|s| s.name == name).unwrap().clone();

        let short_one = by_name("shortOne");
        assert_eq!(
            (
                short_one.start_line,
                short_one.line,
                short_one.end_line,
                short_one.range_exact
            ),
            (Some(2), 2, Some(4), true)
        );

        let sibling = by_name("nextSibling");
        assert_eq!(
            (
                sibling.start_line,
                sibling.line,
                sibling.end_line,
                sibling.range_exact
            ),
            (Some(5), 5, Some(9), true)
        );

        let widget = by_name("Widget");
        assert_eq!(
            (
                widget.start_line,
                widget.line,
                widget.end_line,
                widget.range_exact
            ),
            (Some(10), 11, Some(18), true)
        );
        let count = by_name("count");
        assert_eq!(
            (count.line, count.end_line, count.range_exact),
            (12, Some(12), true)
        );
        let build = by_name("build");
        assert_eq!((build.line, build.end_line, build.depth), (13, Some(17), 1));
        assert!(symbols.iter().all(|s| s.name != "Row" && s.name != "Text"));

        let long_tail = by_name("longTail");
        let last_line = lines.len() as u32;
        assert_eq!(
            (
                long_tail.start_line,
                long_tail.line,
                long_tail.end_line,
                long_tail.range_exact
            ),
            (Some(19), 19, Some(last_line), true)
        );
    }

    #[test]
    fn handles_rust_lifetimes_cpp_functions_json5_and_unclosed_eof_fallback() {
        let rust_src = "\
pub fn borrowed<'a>(s: &'a str) -> &'a str {
    let ch = '{';
    let _ = ch;
    s
}

fn unclosed_eof() {
    let x = 1;";
        let rs_syms = extract_outline(Path::new("lib.rs"), rust_src).unwrap();
        assert_eq!(
            (
                rs_syms[0].name.as_str(),
                rs_syms[0].end_line,
                rs_syms[0].range_exact
            ),
            ("borrowed", Some(5), true)
        );
        assert_eq!(
            (
                rs_syms[1].name.as_str(),
                rs_syms[1].end_line,
                rs_syms[1].range_exact
            ),
            ("unclosed_eof", None, false)
        );

        let cpp_src = "\
int short_add(int a, int b) {
    return a + b;
}
";
        let cpp_syms = extract_outline(Path::new("math.cpp"), cpp_src).unwrap();
        assert_eq!(cpp_syms.len(), 1);
        assert_eq!(
            (
                cpp_syms[0].name.as_str(),
                cpp_syms[0].end_line,
                cpp_syms[0].range_exact
            ),
            ("short_add", Some(3), true)
        );

        let json5_src = "\
{
  \"app\": {
    \"bundleName\": \"com.example\",
  },
  \"tag\": \"ok\"
}";
        let json_syms = extract_outline(Path::new("app.json5"), json5_src).unwrap();
        assert_eq!(
            (
                json_syms[0].name.as_str(),
                json_syms[0].end_line,
                json_syms[0].range_exact
            ),
            ("app", Some(4), true)
        );
        assert_eq!(
            (
                json_syms[1].name.as_str(),
                json_syms[1].end_line,
                json_syms[1].range_exact
            ),
            ("bundleName", Some(3), true)
        );
        assert_eq!(
            (
                json_syms[2].name.as_str(),
                json_syms[2].end_line,
                json_syms[2].range_exact
            ),
            ("tag", Some(5), true)
        );
    }
}
