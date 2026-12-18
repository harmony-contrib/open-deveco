//! JSON5 source scanner producing JSON Pointer locations and key/value spans.
//! The parser accepts comments, single quotes, unquoted keys, trailing commas
//! and multi-line strings, so kept positions cover everything json5 accepts.

use std::ops::Range;

use open_deveco_core::{TextPosition, TextRange};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Segment {
    Key(String),
    Index(usize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ValueLocation {
    pub path: Vec<Segment>,
    /// Key token span (including quotes) for object properties.
    pub key: Option<Range<usize>>,
    /// Whole value span from first token to last token.
    pub value: Range<usize>,
}

/// Locate keys and values in a JSON5-like document. Tolerant of syntax errors
/// past the point of failure so editors still get positions for valid prefixes.
pub(crate) fn scan_objects(source: &str) -> Vec<ValueLocation> {
    let mut scanner = Scanner::new(source);
    scanner.value(Vec::new(), None);
    scanner.out
}

/// Convert a UTF-8 byte offset into the editor's 0-based line/UTF-16 column pair.
pub(crate) fn position_at(source: &str, offset: usize) -> TextPosition {
    let offset = offset.min(source.len());
    let prefix = &source[..offset];
    let line = prefix.bytes().filter(|&b| b == b'\n').count() as u32;
    let line_start = prefix.rfind('\n').map_or(0, |i| i + 1);
    let column = source[line_start..offset].encode_utf16().count() as u32;
    TextPosition { line, column }
}

pub(crate) fn range_of(source: &str, range: &Range<usize>) -> TextRange {
    TextRange {
        start: position_at(source, range.start),
        end: position_at(source, range.end),
    }
}

pub(crate) fn line_col_1based(source: &str, offset: usize) -> (u32, u32) {
    let pos = position_at(source, offset);
    (pos.line + 1, pos.column + 1)
}

/// Parse a JSON Pointer (e.g. `/module/abilities/0/srcEntry`) into segments.
pub(crate) fn parse_pointer(pointer: &str) -> Vec<Segment> {
    pointer
        .trim_matches('/')
        .split('/')
        .filter(|part| !part.is_empty())
        .map(|part| {
            let unescaped = part.replace("~1", "/").replace("~0", "~");
            unescaped
                .parse::<usize>()
                .map(Segment::Index)
                .unwrap_or(Segment::Key(unescaped))
        })
        .collect()
}

struct Scanner<'a> {
    source: &'a str,
    bytes: &'a [u8],
    pos: usize,
    out: Vec<ValueLocation>,
}

impl<'a> Scanner<'a> {
    fn new(source: &'a str) -> Self {
        Self {
            source,
            bytes: source.as_bytes(),
            pos: 0,
            out: Vec::new(),
        }
    }

    fn skip_trivia(&mut self) {
        loop {
            while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_whitespace() {
                self.pos += 1;
            }
            if self.pos + 1 < self.bytes.len() && &self.bytes[self.pos..self.pos + 2] == b"//" {
                self.pos += 2;
                while self.pos < self.bytes.len() && self.bytes[self.pos] != b'\n' {
                    self.pos += 1;
                }
                continue;
            }
            if self.pos + 1 < self.bytes.len() && &self.bytes[self.pos..self.pos + 2] == b"/*" {
                self.pos += 2;
                while self.pos + 1 < self.bytes.len()
                    && &self.bytes[self.pos..self.pos + 2] != b"*/"
                {
                    self.pos += 1;
                }
                self.pos = (self.pos + 2).min(self.bytes.len());
                continue;
            }
            break;
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.skip_trivia();
        self.bytes.get(self.pos).copied()
    }

    fn value(&mut self, path: Vec<Segment>, key: Option<Range<usize>>) -> Option<Range<usize>> {
        let start = {
            self.skip_trivia();
            self.pos
        };
        let end = match self.peek()? {
            b'{' => {
                let inner = self.object(path.clone())?;
                return self.value_from(start, inner, path, key);
            }
            b'[' => {
                let inner = self.array(path.clone())?;
                return self.value_from(start, inner, path, key);
            }
            b'"' | b'\'' => self.string()?.0,
            _ => self.primitive(),
        };
        let range = start..end;
        self.out.push(ValueLocation {
            path,
            key,
            value: range.clone(),
        });
        Some(range)
    }

    fn value_from(
        &mut self,
        start: usize,
        end: Range<usize>,
        path: Vec<Segment>,
        key: Option<Range<usize>>,
    ) -> Option<Range<usize>> {
        let range = start..end.end;
        self.out.push(ValueLocation {
            path,
            key,
            value: range.clone(),
        });
        Some(range)
    }

    fn object(&mut self, path: Vec<Segment>) -> Option<Range<usize>> {
        let start = self.pos;
        self.pos += 1;
        loop {
            match self.peek() {
                Some(b'}') => {
                    self.pos += 1;
                    return Some(start..self.pos);
                }
                None => return Some(start..self.pos),
                _ => {}
            }
            let key_start = self.pos;
            let (key_end, key_name) = self.member_key()?;
            if self.peek() == Some(b':') {
                self.pos += 1;
            }
            let mut member_path = path.clone();
            member_path.push(Segment::Key(key_name));
            self.value(member_path, Some(key_start..key_end))?;
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                }
                Some(b'}') => {
                    self.pos += 1;
                    return Some(start..self.pos);
                }
                _ => return Some(start..self.pos),
            }
        }
    }

    fn array(&mut self, path: Vec<Segment>) -> Option<Range<usize>> {
        let start = self.pos;
        self.pos += 1;
        let mut index = 0usize;
        loop {
            match self.peek() {
                Some(b']') => {
                    self.pos += 1;
                    return Some(start..self.pos);
                }
                None => return Some(start..self.pos),
                _ => {}
            }
            let mut item_path = path.clone();
            item_path.push(Segment::Index(index));
            self.value(item_path, None)?;
            index += 1;
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                }
                Some(b']') => {
                    self.pos += 1;
                    return Some(start..self.pos);
                }
                _ => return Some(start..self.pos),
            }
        }
    }

    fn member_key(&mut self) -> Option<(usize, String)> {
        self.skip_trivia();
        let start = self.pos;
        let byte = *self.bytes.get(self.pos)?;
        if byte == b'"' || byte == b'\'' {
            let (end, value) = self.string()?;
            Some((end, value))
        } else if byte.is_ascii_alphabetic() || matches!(byte, b'_' | b'$') {
            self.pos += 1;
            while self.pos < self.bytes.len()
                && (self.bytes[self.pos].is_ascii_alphanumeric()
                    || matches!(self.bytes[self.pos], b'_' | b'$' | b'-'))
            {
                self.pos += 1;
            }
            Some((self.pos, self.source[start..self.pos].to_owned()))
        } else {
            None
        }
    }

    fn string(&mut self) -> Option<(usize, String)> {
        let quote = *self.bytes.get(self.pos)?;
        self.pos += 1;
        let mut value = String::new();
        while self.pos < self.bytes.len() {
            let byte = self.bytes[self.pos];
            if byte == quote {
                self.pos += 1;
                return Some((self.pos, value));
            }
            if byte == b'\\' {
                self.pos += 1;
                if self.pos >= self.bytes.len() {
                    break;
                }
                let escaped = self.bytes[self.pos];
                if escaped == b'u' && self.pos + 4 < self.bytes.len() {
                    if let Ok(hex) =
                        u32::from_str_radix(&self.source[self.pos + 1..self.pos + 5], 16)
                        && let Some(ch) = char::from_u32(hex)
                    {
                        value.push(ch);
                    }
                    self.pos += 5;
                    continue;
                }
                match escaped {
                    b'n' => value.push('\n'),
                    b'r' => value.push('\r'),
                    b't' => value.push('\t'),
                    b'b' => value.push('\u{8}'),
                    b'f' => value.push('\u{c}'),
                    b'\n' => {}
                    other => value.push(other as char),
                }
                self.pos += 1;
                continue;
            }
            let rest = &self.source[self.pos..];
            let ch = rest.chars().next()?;
            value.push(ch);
            self.pos += ch.len_utf8();
        }
        Some((self.pos, value))
    }

    fn primitive(&mut self) -> usize {
        let start = self.pos;
        while self.pos < self.bytes.len()
            && !self.bytes[self.pos].is_ascii_whitespace()
            && !matches!(
                self.bytes[self.pos],
                b',' | b'}' | b']' | b':' | b'/' | b'(' | b')'
            )
        {
            self.pos += 1;
        }
        if self.pos == start {
            self.pos = (self.pos + 1).min(self.bytes.len());
        }
        self.pos
    }
}

/// Find the deepest location whose key/value span contains `offset`.
pub(crate) fn path_at(
    locations: &[ValueLocation],
    offset: usize,
    require_key: bool,
) -> Option<&ValueLocation> {
    locations
        .iter()
        .filter(|loc| {
            if require_key {
                loc.key
                    .as_ref()
                    .is_some_and(|key| key.start <= offset && offset <= key.end)
            } else {
                loc.value.start <= offset && offset <= loc.value.end
            }
        })
        .max_by_key(|loc| loc.path.len())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ContextKind {
    Key,
    Value,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CursorContext {
    pub kind: ContextKind,
    /// For `Key`: the enclosing object path. For `Value`: the property/item path.
    pub path: Vec<Segment>,
    pub prefix: String,
    pub in_string: bool,
    pub token_start: Option<usize>,
}

#[derive(Clone)]
struct Frame {
    is_object: bool,
    path: Vec<Segment>,
    expecting_key: bool,
    pending_key: Option<String>,
    next_index: usize,
}

/// Determine the JSON5 path and partial token at the cursor, tolerating
/// incomplete/unbalanced input that `json5::from_str` rejects while typing.
pub(crate) fn cursor_context(source: &str, offset: usize) -> Option<CursorContext> {
    let bytes = source.as_bytes();
    let offset = offset.min(bytes.len());
    let mut stack: Vec<Frame> = Vec::new();
    let mut pos = 0usize;

    let parent_path = |frames: &[Frame]| -> Vec<Segment> {
        let Some(frame) = frames.last() else {
            return Vec::new();
        };
        if frame.is_object {
            let mut path = frame.path.clone();
            if let Some(key) = &frame.pending_key {
                path.push(Segment::Key(key.clone()));
            }
            path
        } else {
            let mut path = frame.path.clone();
            path.push(Segment::Index(frame.next_index));
            path
        }
    };

    while pos < offset {
        let byte = bytes[pos];
        if byte.is_ascii_whitespace() {
            pos += 1;
            continue;
        }
        if byte == b'/' && pos + 1 < offset && bytes[pos + 1] == b'/' {
            while pos < offset && bytes[pos] != b'\n' {
                pos += 1;
            }
            continue;
        }
        if byte == b'/' && pos + 1 < offset && bytes[pos + 1] == b'*' {
            pos += 2;
            while pos + 1 < offset && &bytes[pos..pos + 2] != b"*/" {
                pos += 1;
            }
            pos = (pos + 2).min(offset);
            continue;
        }

        let at_object_key = stack.last().is_some_and(|f| f.is_object && f.expecting_key);
        if byte == b'"' || byte == b'\'' {
            let quote = byte;
            let start = pos;
            pos += 1;
            let mut decoded = String::new();
            let mut closed = false;
            while pos < offset {
                let current = bytes[pos];
                if current == quote {
                    closed = true;
                    pos += 1;
                    break;
                }
                if current == b'\\' && pos + 1 < offset {
                    pos += 1;
                    let escaped = bytes[pos];
                    if escaped == b'u' && pos + 4 < offset {
                        if let Ok(hex) = u32::from_str_radix(&source[pos + 1..pos + 5], 16)
                            && let Some(ch) = char::from_u32(hex)
                        {
                            decoded.push(ch);
                        }
                        pos += 5;
                        continue;
                    }
                    decoded.push(match escaped {
                        b'n' => '\n',
                        b't' => '\t',
                        b'r' => '\r',
                        other => other as char,
                    });
                    pos += 1;
                    continue;
                }
                let ch = &source[pos..].chars().next()?;
                decoded.push(*ch);
                pos += ch.len_utf8();
            }
            if pos == offset {
                if at_object_key {
                    return Some(CursorContext {
                        kind: ContextKind::Key,
                        path: stack.last()?.path.clone(),
                        prefix: decoded,
                        in_string: !closed,
                        token_start: Some(start),
                    });
                }
                let path = parent_path(&stack);
                return Some(CursorContext {
                    kind: ContextKind::Value,
                    path,
                    prefix: decoded,
                    in_string: !closed,
                    token_start: Some(start),
                });
            }
            if at_object_key && let Some(frame) = stack.last_mut() {
                frame.expecting_key = false;
                frame.pending_key = Some(decoded);
            } else if let Some(frame) = stack.last_mut() {
                frame.expecting_key = false;
                frame.pending_key = None;
            }
            continue;
        }

        if at_object_key && (byte.is_ascii_alphabetic() || matches!(byte, b'_' | b'$')) {
            let start = pos;
            while pos < offset
                && (bytes[pos].is_ascii_alphanumeric() || matches!(bytes[pos], b'_' | b'$' | b'-'))
            {
                pos += 1;
            }
            let text = source[start..pos].to_owned();
            if pos == offset {
                return Some(CursorContext {
                    kind: ContextKind::Key,
                    path: stack.last()?.path.clone(),
                    prefix: text,
                    in_string: false,
                    token_start: Some(start),
                });
            }
            if let Some(frame) = stack.last_mut() {
                frame.expecting_key = false;
                frame.pending_key = Some(text);
            }
            continue;
        }

        match byte {
            b'{' | b'[' => {
                let path = parent_path(&stack);
                if let Some(frame) = stack.last_mut()
                    && frame.is_object
                {
                    frame.expecting_key = false;
                    frame.pending_key = None;
                }
                stack.push(Frame {
                    is_object: byte == b'{',
                    path,
                    expecting_key: byte == b'{',
                    pending_key: None,
                    next_index: 0,
                });
                pos += 1;
            }
            b'}' | b']' => {
                stack.pop();
                if let Some(frame) = stack.last_mut()
                    && frame.is_object
                {
                    frame.expecting_key = false;
                    frame.pending_key = None;
                }
                pos += 1;
            }
            b':' => {
                if let Some(frame) = stack.last_mut()
                    && frame.is_object
                {
                    frame.expecting_key = false;
                }
                pos += 1;
            }
            b',' => {
                if let Some(frame) = stack.last_mut()
                    && frame.is_object
                {
                    frame.expecting_key = true;
                    frame.pending_key = None;
                }
                pos += 1;
            }
            _ => {
                // Primitive value; find its start path before advancing.
                let mut end = pos;
                while end < offset
                    && !bytes[end].is_ascii_whitespace()
                    && !matches!(bytes[end], b',' | b'}' | b']' | b':' | b'/')
                {
                    end += 1;
                }
                let end = end.max(pos + 1).min(bytes.len());
                if end >= offset {
                    let path = parent_path(&stack);
                    return Some(CursorContext {
                        kind: ContextKind::Value,
                        path,
                        prefix: source[pos..offset].to_owned(),
                        in_string: false,
                        token_start: Some(pos),
                    });
                }
                if let Some(frame) = stack.last_mut() {
                    frame.expecting_key = false;
                    frame.pending_key = None;
                }
                pos = end;
            }
        }
    }

    let frame = stack.last()?;
    if frame.is_object {
        if frame.expecting_key || frame.pending_key.is_none() {
            Some(CursorContext {
                kind: ContextKind::Key,
                path: frame.path.clone(),
                prefix: String::new(),
                in_string: false,
                token_start: None,
            })
        } else {
            let mut path = frame.path.clone();
            if let Some(key) = &frame.pending_key {
                path.push(Segment::Key(key.clone()));
            }
            Some(CursorContext {
                kind: ContextKind::Value,
                path,
                prefix: String::new(),
                in_string: false,
                token_start: None,
            })
        }
    } else {
        let mut path = frame.path.clone();
        path.push(Segment::Index(frame.next_index));
        Some(CursorContext {
            kind: ContextKind::Value,
            path,
            prefix: String::new(),
            in_string: false,
            token_start: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scans_nested_objects_arrays_and_json5_extensions() {
        let src = "{\n  // comment\n  module: {\n    name: 'entry',\n    deviceTypes: [\n      'phone',\n      \"tablet\",\n    ],\n    abilities: [{ srcEntry: './ets/a.ets' }],\n  },\n}\n";
        let locs = scan_objects(src);
        let find = |path: &[Segment]| locs.iter().find(|l| l.path == path).cloned();
        let ability_path = vec![
            Segment::Key("module".into()),
            Segment::Key("abilities".into()),
            Segment::Index(0),
            Segment::Key("srcEntry".into()),
        ];
        let loc = find(&ability_path).expect("ability srcEntry located");
        assert_eq!(&src[loc.key.unwrap()], "srcEntry");
        assert_eq!(&src[loc.value.clone()], "'./ets/a.ets'");
        let (line, col) = line_col_1based(src, loc.value.start);
        assert_eq!((line, col), (9, 29));
        let devices = find(&[
            Segment::Key("module".into()),
            Segment::Key("deviceTypes".into()),
            Segment::Index(1),
        ])
        .unwrap();
        assert_eq!(&src[devices.value], "\"tablet\"");
    }

    #[test]
    fn offsets_use_utf16_columns_and_pointer_parsing_decodes_escapes() {
        let src = "{\n  name: '中文',\n}";
        let locs = scan_objects(src);
        let name = locs
            .iter()
            .find(|l| l.path == vec![Segment::Key("name".into())])
            .unwrap();
        let pos = position_at(src, name.value.start);
        assert_eq!((pos.line, pos.column), (1, 8));
        let path = parse_pointer("/module/abilities/0/srcEntry");
        assert_eq!(
            path,
            vec![
                Segment::Key("module".into()),
                Segment::Key("abilities".into()),
                Segment::Index(0),
                Segment::Key("srcEntry".into()),
            ]
        );
    }
}
