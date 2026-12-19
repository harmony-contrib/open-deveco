//! Recognize literal CMake source lists without interpreting project code.
use open_deveco_core::{TextEdit, TextPosition, TextRange};
use std::collections::BTreeMap;

#[derive(Debug)]
pub(super) struct Target<'a> {
    pub name: &'a str,
    pub line: usize,
    start: usize,
    end: usize,
    sources: Vec<&'a str>,
    private: bool,
}

impl Target<'_> {
    pub fn append(&self, text: &str, path: &str) -> Option<TextEdit> {
        if self
            .sources
            .iter()
            .any(|s| s.trim_start_matches("./") == path.trim_matches('"'))
        {
            return None;
        }
        let prefix = &text[..self.end];
        let line = prefix.rsplit('\n').next()?;
        let mut separator = " ".to_owned();
        if text[self.start..self.end].contains('\n') {
            let indent = &line[..line.len() - line.trim_start().len()];
            separator = format!(
                "{}{}",
                if prefix.contains("\r\n") {
                    "\r\n"
                } else {
                    "\n"
                },
                indent
            );
        }
        let pos = TextPosition {
            line: prefix.bytes().filter(|&c| c == b'\n').count() as u32,
            column: line.encode_utf16().count() as u32,
        };
        let scope = if self.private { "PRIVATE " } else { "" };
        Some(TextEdit {
            range: TextRange {
                start: pos,
                end: pos,
            },
            new_text: format!("{separator}{scope}{path}"),
        })
    }
}

// CMake bracket literals and bracket comments can contain arbitrary parentheses.
fn bracket(text: &str) -> Option<usize> {
    let rest = text.strip_prefix('[')?;
    let n = rest.bytes().take_while(|&c| c == b'=').count();
    let rest = rest[n..].strip_prefix('[')?;
    let delimiter = format!("]{}]", "=".repeat(n));
    Some(
        rest.find(&delimiter)
            .map_or(text.len(), |end| end + 2 * delimiter.len()),
    )
}

fn tokens(text: &str) -> Vec<(usize, &str)> {
    let b = text.as_bytes();
    let mut i = 0;
    let mut out = Vec::new();
    while i < b.len() {
        let start = i;
        match b[i] {
            b'#' => {
                i += 1;
                i += bracket(&text[i..])
                    .unwrap_or_else(|| text[i..].find('\n').unwrap_or(b.len() - i));
                continue;
            }
            b'(' | b')' => i += 1,
            b'[' if let Some(n) = bracket(&text[i..]) => i += n,
            c if c.is_ascii_whitespace() => {
                i += 1;
                continue;
            }
            _ => {
                let mut quoted = false;
                while let Some(&c) = b.get(i) {
                    if c == b'\\' {
                        i = (i + 2).min(b.len());
                        continue;
                    }
                    if c == b'"' {
                        quoted = !quoted;
                    }
                    if !quoted && (c.is_ascii_whitespace() || matches!(c, b'#' | b'(' | b')')) {
                        break;
                    }
                    i += 1;
                }
            }
        }
        out.push((start, &text[start..i]));
    }
    out
}

pub(super) fn targets(text: &str) -> Vec<Target<'_>> {
    let mut found = BTreeMap::new();
    let words = tokens(text);
    let mut i = 0;
    while i + 1 < words.len() {
        let (start, command) = words[i];
        if words[i + 1].1 != "(" {
            i += 1;
            continue;
        }
        i += 2;
        let first = i;
        let mut depth = 1;
        while i < words.len() && depth > 0 {
            match words[i].1 {
                "(" => depth += 1,
                ")" => depth -= 1,
                _ => {}
            }
            i += 1;
        }
        let list = command.eq_ignore_ascii_case("target_sources");
        if depth != 0 || i <= first + 1 || !(list || command.eq_ignore_ascii_case("add_library")) {
            continue;
        }
        let args = &words[first..i - 1];
        let name = args[0].1.trim_matches('"');
        if name.is_empty()
            || !name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_.+-".contains(&c))
        {
            continue;
        }
        let sources: Vec<_> = args[1..]
            .iter()
            .map(|(_, arg)| arg.trim_matches('"'))
            .collect();
        if sources
            .iter()
            .any(|s| matches!(*s, "IMPORTED" | "ALIAS" | "FILE_SET"))
            || (!list && (sources.contains(&"INTERFACE") || found.contains_key(name)))
        {
            continue;
        }
        let private = list
            && sources
                .iter()
                .rev()
                .find(|s| matches!(**s, "PRIVATE" | "PUBLIC" | "INTERFACE"))
                .is_none_or(|s| *s != "PRIVATE");
        let (offset, last) = args[args.len() - 1];
        let mut candidate = Target {
            name,
            start,
            line: text[..start].bytes().filter(|&c| c == b'\n').count() + 1,
            end: offset + last.len(),
            sources,
            private,
        };
        if let Some(earlier) = found.remove(name) {
            let earlier: Target<'_> = earlier;
            candidate.sources.extend(earlier.sources);
        }
        found.insert(name, candidate);
    }
    found.into_values().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literal_targets_preserve_scope_quotes_and_comments() {
        let text = "#[=[add_library(fake b.c)]=]\r\nmessage([=[add_library(other a.c)]=])\r\nadd_library(entry SHARED \"a).cpp\")\r\ntarget_sources(entry PUBLIC\r\n    main.cpp # not )\r\n)\r\nadd_library(alias ALIAS entry)";
        let parsed = targets(text);
        assert_eq!(parsed.len(), 1);
        let t = &parsed[0];
        assert_eq!(t.line, 4);
        assert!(t.append(text, "a).cpp").is_none());
        let edited = TextEdit::apply_all(text, &[t.append(text, "extra.cpp").unwrap()]).unwrap();
        assert_eq!(
            edited,
            text.replace("main.cpp", "main.cpp\r\n    PRIVATE extra.cpp")
        );
    }
}
