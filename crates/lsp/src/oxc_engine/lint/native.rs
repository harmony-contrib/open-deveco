//! Conservative Node-API checks on complete statements. No preprocessor,
//! include resolution or execution of project tooling is involved.
use super::*;

#[derive(Clone, Copy)]
struct Token<'s> {
    word: &'s str,
    span: Span,
}

fn tokens(source: &str) -> Vec<Token<'_>> {
    let mut result = Vec::new();
    let mut offset = 0;
    while offset < source.len() {
        let rest = &source[offset..];
        let bytes = rest.as_bytes();
        if rest.starts_with("//") || bytes[0] == b'#' {
            offset += rest.find('\n').unwrap_or(rest.len());
            continue;
        }
        if let Some(body) = rest.strip_prefix("/*") {
            offset += body.find("*/").map_or(rest.len(), |end| end + 4);
            continue;
        }
        if bytes[0].is_ascii_whitespace() {
            offset += 1;
            continue;
        }
        if matches!(bytes[0], b'\'' | b'"') {
            let mut n = 1;
            while n < bytes.len() {
                let b = bytes[n];
                n += 1;
                if b == bytes[0] {
                    break;
                }
                if b == b'\\' && n < bytes.len() {
                    n += 1;
                }
            }
            offset += n;
            continue;
        }
        let ident = |b: &u8| b.is_ascii_alphanumeric() || *b == b'_';
        let n = if ident(&bytes[0]) {
            bytes.iter().take_while(|b| ident(b)).count()
        } else {
            rest.chars().next().unwrap().len_utf8()
        };
        result.push(Token {
            word: &rest[..n],
            span: Span::new(offset as u32, (offset + n) as u32),
        });
        offset += n;
    }
    result
}

impl Checker<'_> {
    pub(super) fn native(&mut self) {
        if !self.text.contains("napi_") {
            return;
        }
        let words = tokens(self.text);
        let mut scopes = Vec::new();
        let mut environment_names = Vec::new();
        let mut depth = 0usize;
        let mut parens = 0usize;
        let mut pending = None;
        for (i, token) in words.iter().enumerate() {
            let previous = i.checked_sub(1).map(|n| words[n].word);
            let next = words.get(i + 1).map(|t| t.word);
            match token.word {
                "(" => parens += 1,
                ")" => {
                    parens = parens.saturating_sub(1);
                    if parens == 0
                        && let Some(span) = pending.take()
                        && next == Some(";")
                    {
                        self.emit(
                            Rule::Status,
                            span,
                            "Check the returned napi_status and handle failures before continuing.",
                            None,
                        );
                    }
                }
                "{" => depth += 1,
                "}" => {
                    scopes.retain(|&(level, _, span)| {
                        if level == depth {
                            self.unclosed(span);
                            false
                        } else {
                            true
                        }
                    });
                    environment_names.retain(|&(level, _)| level < depth);
                    depth = depth.saturating_sub(1);
                }
                "napi_env"
                    if parens == 0
                        && (depth == 0 || previous == Some("static"))
                        && !matches!(previous, Some("typedef" | "extern"))
                        && words
                            .get(i + 2)
                            .is_some_and(|t| matches!(t.word, ";" | "=")) =>
                {
                    self.emit(
                        Rule::Environment,
                        token.span,
                        "Keep napi_env on its owning JS thread. Use a thread-safe callback.",
                        None,
                    );
                }
                "napi_env" if let Some(name) = next => {
                    // A parameter belongs to the function body that follows it.
                    environment_names.push((depth + usize::from(parens > 0), name));
                }
                "[" if previous == Some("(")
                    && words[i.saturating_sub(3)..i]
                        .iter()
                        .any(|t| matches!(t.word, "thread" | "jthread" | "async"))
                    && let Some(capture) = words[i + 1..]
                        .iter()
                        .take_while(|t| t.word != "]")
                        .find(|t| environment_names.iter().any(|&(_, name)| name == t.word)) =>
                {
                    self.emit(
                        Rule::Environment,
                        capture.span,
                        "Do not capture napi_env in a worker thread.",
                        None,
                    );
                }
                name if name.starts_with("napi_") && next == Some("(") => {
                    if parens == 0
                        && matches!(previous, None | Some(";" | "{" | "}"))
                        && !matches!(name, "napi_module_register" | "napi_fatal_error")
                    {
                        pending = Some(token.span);
                    }
                    // Only match simple identifiers. Pair opens and closes by
                    // handle, never by the mere presence of a close elsewhere.
                    let mut args = words[i + 2..].iter().map(|t| t.word);
                    if matches!(name, "napi_open_handle_scope" | "napi_close_handle_scope")
                        && args.next().is_some()
                        && args.next() == Some(",")
                    {
                        let open = name == "napi_open_handle_scope";
                        if open && args.next() != Some("&") {
                            continue;
                        }
                        if let Some(handle) = args.next()
                            && args.next() == Some(")")
                        {
                            if open {
                                scopes.push((depth, handle, token.span));
                            } else if let Some(index) =
                                scopes.iter().rposition(|&(_, key, _)| key == handle)
                            {
                                scopes.remove(index);
                            } else {
                                self.emit(
                                    Rule::Scope,
                                    token.span,
                                    "Only close a matching handle opened in this function.",
                                    None,
                                );
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        for (_, _, span) in scopes {
            self.unclosed(span);
        }
    }
    fn unclosed(&mut self, span: Span) {
        self.emit(
            Rule::Scope,
            span,
            "Call napi_close_handle_scope for this handle before leaving the block.",
            None,
        );
    }
}
