use open_deveco_core::TextPosition;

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

pub(super) fn strip_simple_strings(line: &str) -> String {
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

pub(super) fn take_ident(s: &str) -> Option<&str> {
    let trimmed = s.trim_start();
    let len = trimmed
        .bytes()
        .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_' || *b == b'$')
        .count();
    (len > 0).then(|| &trimmed[..len])
}

pub(super) fn extract_word_at(content: &str, pos: TextPosition) -> Option<String> {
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

fn extract_word_range(
    chars: &[char],
    idx: usize,
    is_word: impl Fn(char) -> bool,
) -> Option<String> {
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

pub(super) fn extract_completion_prefix(
    content: &str,
    pos: TextPosition,
) -> (String, Option<char>) {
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
