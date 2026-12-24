//! Usage classification and optional textual rename scopes. All parsing and
//! source scanning stays inside the language module; the UI consumes only DTOs.
use open_deveco_core::{
    ReferenceUsage, RenameOptions, TextPosition, TextRange, UsageKind, WorkspaceEdit,
};
use std::path::Path;

fn line_at(source: &str, line: u32) -> &str {
    source
        .split('\n')
        .nth(line as usize)
        .map(|value| value.strip_suffix('\r').unwrap_or(value))
        .unwrap_or("")
}

fn statement_prefix(before: &str) -> &str {
    let cut = before.rfind([';', '{', '}']).map_or(0, |index| index + 1);
    before[cut..].trim()
}

fn starts_import(text: &str) -> bool {
    let text = text.trim_start();
    text == "import" || text.starts_with("import ") || text.starts_with("import{")
}

fn import_context(source: &str, line: u32, before: &str) -> bool {
    let current = line_at(source, line);
    let trimmed = current.trim_start();
    if starts_import(trimmed) || statement_prefix(before).starts_with("import ") {
        return true;
    }
    // Only multiline import clauses can continue an import from above. Reject
    // executable or declaration lines so later references never inherit the
    // context of an import statement above them.
    if trimmed.starts_with("export ")
        || trimmed.starts_with("function ")
        || trimmed.starts_with("const ")
        || trimmed.starts_with("let ")
        || trimmed.starts_with("var ")
        || trimmed.starts_with("class ")
        || trimmed.starts_with("interface ")
        || trimmed.starts_with("enum ")
        || trimmed.starts_with("struct ")
        || trimmed.starts_with("return ")
        || trimmed.starts_with("public ")
        || trimmed.starts_with("private ")
        || trimmed.starts_with("protected ")
        || trimmed.contains('=')
        || trimmed.contains('(')
        || (trimmed.contains(';') && !trimmed.starts_with('}'))
    {
        return false;
    }
    let lines: Vec<&str> = source
        .split('\n')
        .map(|value| value.strip_suffix('\r').unwrap_or(value))
        .collect();
    let mut index = line as usize;
    let mut depth = 0usize;
    while index > 0 && depth < 8 {
        index -= 1;
        depth += 1;
        let text = lines.get(index).copied().unwrap_or("").trim();
        if text.is_empty() {
            continue;
        }
        if starts_import(text) {
            return true;
        }
        if text.ends_with(',')
            || text == "{"
            || text.starts_with('{') && !text.contains('}')
            || text.starts_with("type ") && text.ends_with(',')
        {
            continue;
        }
        return false;
    }
    false
}

fn declaration_context(before: &str) -> bool {
    let prefix = statement_prefix(before);
    let last = prefix.split_whitespace().last().unwrap_or("");
    matches!(
        last,
        "function"
            | "class"
            | "interface"
            | "struct"
            | "enum"
            | "type"
            | "const"
            | "let"
            | "var"
            | "namespace"
            | "module"
            | "public"
            | "private"
            | "protected"
            | "static"
            | "readonly"
            | "abstract"
            | "declare"
    )
}

fn type_reference_context(before: &str, after: &str) -> bool {
    let before = before.trim_end();
    let last = before.split_whitespace().last().unwrap_or("");
    if matches!(
        last,
        ":" | "as" | "extends" | "implements" | "satisfies" | "is" | "<" | "|" | "&"
    ) || before.ends_with(':')
        || before.ends_with(" as")
        || before.ends_with(" extends")
        || before.ends_with(" implements")
    {
        return true;
    }
    let after = after.trim_start();
    after.starts_with("[]") || after.starts_with(" |")
}

fn write_context(before: &str, after: &str) -> bool {
    let before = before.trim_end();
    let after = after.trim_start();
    let assignment = after.starts_with('=') && !after.starts_with("==") && !after.starts_with("=>")
        || [
            ">=", "<=", "+=", "-=", "*=", "/=", "%=", "&&=", "||=", "??=",
        ]
        .iter()
        .any(|op| after.starts_with(op));
    let increment = after.starts_with("++")
        || after.starts_with("--")
        || before.ends_with("++")
        || before.ends_with("--");
    assignment || increment
}

/// Classify one reference occurrence using its source line and statement
/// context. The result is intentionally conservative; unknown shapes remain
/// readable "Reference" usages rather than hiding results.
pub(crate) fn classify(source: &str, range: TextRange) -> UsageKind {
    let line = line_at(source, range.start.line);
    let start = range.start.column.min(line.encode_utf16().count() as u32);
    let end = if range.end.line == range.start.line {
        range.end.column.max(start)
    } else {
        start
    };
    let (before, matched, after) = open_deveco_core::highlight_parts(line, start, end);
    if matched.is_empty() {
        return UsageKind::Reference;
    }
    if import_context(source, range.start.line, before) {
        return UsageKind::Import;
    }
    if declaration_context(before) {
        return UsageKind::Declaration;
    }
    if type_reference_context(before, after) {
        return UsageKind::TypeReference;
    }
    if write_context(before, after) {
        return UsageKind::Write;
    }
    UsageKind::Read
}

fn word_at(source: &str, pos: TextPosition) -> Option<String> {
    let at = crate::text::offset_at(source, pos);
    let ident = |ch: char| ch.is_alphanumeric() || matches!(ch, '_' | '$');
    let left = source[..at]
        .rfind(|ch: char| !ident(ch))
        .map_or(0, |index| {
            index + source[index..].chars().next().map_or(1, char::len_utf8)
        });
    let right = source[at..]
        .find(|ch: char| !ident(ch))
        .map_or(source.len(), |index| at + index);
    (left < right).then(|| source[left..right].to_owned())
}

pub(crate) fn usage_for(file: &Path, range: TextRange, source: Option<&str>) -> ReferenceUsage {
    let kind = source
        .map(|text| classify(text, range))
        .unwrap_or(UsageKind::Reference);
    ReferenceUsage::new(file.to_owned(), range, kind, source)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scan {
    Code,
    LineComment,
    BlockComment,
    Single,
    Double,
    Template,
}

fn ident_char(ch: char) -> bool {
    ch.is_alphanumeric() || matches!(ch, '_' | '$')
}

/// Whole-word textual occurrences, optionally restricted to comments and
/// strings. Returned ranges use UTF-16 positions.
pub(crate) fn textual_occurrences(
    source: &str,
    name: &str,
    options: RenameOptions,
) -> Vec<TextRange> {
    let chars: Vec<(usize, char)> = source.char_indices().collect();
    let needle: Vec<char> = name.chars().collect();
    if needle.is_empty() {
        return Vec::new();
    }
    let mut ranges = Vec::new();
    let mut state = Scan::Code;
    let mut escaped = false;
    let mut i = 0usize;
    while i < chars.len() {
        let (offset, ch) = chars[i];
        if state != Scan::Code {
            match state {
                Scan::LineComment => {
                    if ch == '\n' {
                        state = Scan::Code;
                        i += 1;
                        continue;
                    }
                }
                Scan::BlockComment => {
                    if ch == '*' && chars.get(i + 1).is_some_and(|(_, next)| *next == '/') {
                        state = Scan::Code;
                        i += 2;
                        continue;
                    }
                }
                _ => {
                    if escaped {
                        escaped = false;
                        i += 1;
                        continue;
                    }
                    if ch == '\\' {
                        escaped = true;
                        i += 1;
                        continue;
                    }
                    let closes = match state {
                        Scan::Single => ch == '\'',
                        Scan::Double => ch == '"',
                        Scan::Template => ch == '`',
                        _ => false,
                    };
                    if closes {
                        state = Scan::Code;
                        i += 1;
                        continue;
                    }
                }
            }
            let include = options.search_comments_and_strings || options.search_text_occurrences;
            if include
                && ch == needle[0]
                && chars
                    .get(i..i + needle.len())
                    .is_some_and(|slice| slice.iter().map(|(_, c)| *c).eq(needle.iter().copied()))
            {
                let before_ok = i == 0 || !ident_char(chars[i - 1].1);
                let after = chars.get(i + needle.len()).map(|(_, c)| *c);
                let after_ok = after.is_none_or(|c| !ident_char(c));
                if before_ok && after_ok {
                    let end = chars
                        .get(i + needle.len())
                        .map_or(source.len(), |(offset, _)| *offset);
                    ranges.push(crate::text::range_of(source, &(offset..end)));
                    i += needle.len();
                    continue;
                }
            }
            i += 1;
            continue;
        }
        // Code state.
        if ch == '/' && chars.get(i + 1).is_some_and(|(_, next)| *next == '/') {
            state = Scan::LineComment;
            i += 2;
            continue;
        }
        if ch == '/' && chars.get(i + 1).is_some_and(|(_, next)| *next == '*') {
            state = Scan::BlockComment;
            i += 2;
            continue;
        }
        match ch {
            '\'' => {
                state = Scan::Single;
                i += 1;
                continue;
            }
            '"' => {
                state = Scan::Double;
                i += 1;
                continue;
            }
            '`' => {
                state = Scan::Template;
                i += 1;
                continue;
            }
            _ => {}
        }
        if options.search_text_occurrences
            && ch == needle[0]
            && chars
                .get(i..i + needle.len())
                .is_some_and(|slice| slice.iter().map(|(_, c)| *c).eq(needle.iter().copied()))
        {
            let before_ok = i == 0 || !ident_char(chars[i - 1].1);
            let after = chars.get(i + needle.len()).map(|(_, c)| *c);
            let after_ok = after.is_none_or(|c| !ident_char(c));
            if before_ok && after_ok {
                let end = chars
                    .get(i + needle.len())
                    .map_or(source.len(), |(offset, _)| *offset);
                ranges.push(crate::text::range_of(source, &(offset..end)));
                i += needle.len();
                continue;
            }
        }
        i += 1;
    }
    ranges
}

/// Extend a rename edit with textual occurrences according to the selected
/// scopes. Semantic edits take precedence over overlapping textual matches.
pub(crate) fn extend_rename_edit(
    edit: &mut WorkspaceEdit,
    content: &str,
    pos: TextPosition,
    new_name: &str,
    options: RenameOptions,
    documents: &[(std::path::PathBuf, String)],
) {
    if edit.snapshot.is_some()
        || !(options.search_comments_and_strings || options.search_text_occurrences)
    {
        return;
    }
    let Some(old_name) = word_at(content, pos) else {
        return;
    };
    if old_name.as_str() == new_name || old_name.is_empty() {
        return;
    }
    for (path, source) in documents {
        let occurrences = textual_occurrences(source, &old_name, options);
        if occurrences.is_empty() {
            continue;
        }
        let file = edit
            .file_edits
            .iter()
            .position(|item| item.file.as_path() == path.as_path());
        let existing = file
            .map(|index| &edit.file_edits[index])
            .map(|item| item.edits.clone())
            .unwrap_or_default();
        let mut added = Vec::new();
        for range in occurrences {
            let duplicates = existing.iter().any(|item| item.range == range)
                || added
                    .iter()
                    .any(|item: &open_deveco_core::TextEdit| item.range == range);
            if duplicates {
                continue;
            }
            let overlaps = existing
                .iter()
                .chain(added.iter())
                .any(|item| ranges_overlap(item.range, range));
            if !overlaps {
                added.push(open_deveco_core::TextEdit {
                    range,
                    new_text: new_name.to_owned(),
                });
            }
        }
        if added.is_empty() {
            continue;
        }
        let mut edits = existing;
        edits.extend(added);
        edits.sort_by_key(|item| (item.range.start.line, item.range.start.column));
        if let Some(index) = file {
            edit.file_edits[index].edits = edits;
        } else {
            edit.file_edits.push(open_deveco_core::FileEdit {
                file: path.clone(),
                edits,
            });
        }
    }
    edit.file_edits.sort_by(|a, b| a.file.cmp(&b.file));
}

fn ranges_overlap(a: TextRange, b: TextRange) -> bool {
    let key = |pos: TextPosition| (pos.line, pos.column);
    key(a.start) < key(b.end) && key(b.start) < key(a.end)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn range(line: u32, start: u32, end: u32) -> TextRange {
        TextRange {
            start: TextPosition {
                line,
                column: start,
            },
            end: TextPosition { line, column: end },
        }
    }

    #[test]
    fn classifies_declaration_import_read_write_and_type_reference() {
        let source = "\
import { greet } from './Helper';
export function greet(person: Person) {
  const message: string = person.name;
  greet(message);
  message = person.name;
  message++;
}
";
        assert_eq!(classify(source, range(0, 9, 14)), UsageKind::Import);
        assert_eq!(classify(source, range(1, 16, 21)), UsageKind::Declaration);
        assert_eq!(classify(source, range(1, 30, 36)), UsageKind::TypeReference);
        assert_eq!(classify(source, range(2, 8, 15)), UsageKind::Declaration);
        assert_eq!(classify(source, range(2, 17, 23)), UsageKind::TypeReference);
        assert_eq!(classify(source, range(3, 2, 7)), UsageKind::Read);
        assert_eq!(classify(source, range(4, 2, 9)), UsageKind::Write);
        assert_eq!(classify(source, range(5, 2, 9)), UsageKind::Write);
    }

    #[test]
    fn textual_scopes_cover_comments_strings_and_plain_text() {
        let source = "greet('greet'); // greet\n/* greet */\nconst other = 'greet';\n";
        let comments = textual_occurrences(
            source,
            "greet",
            RenameOptions {
                search_comments_and_strings: true,
                search_text_occurrences: false,
            },
        );
        assert_eq!(comments.len(), 4);
        assert!(
            comments
                .iter()
                .all(|item| item.start.line >= 1 || item.start.column > 0)
        );
        let all = textual_occurrences(
            source,
            "greet",
            RenameOptions {
                search_comments_and_strings: false,
                search_text_occurrences: true,
            },
        );
        assert_eq!(all.len(), 5);
        assert!(
            all.iter()
                .any(|item| item.start.line == 0 && item.start.column == 0)
        );
    }

    #[test]
    fn extension_skips_duplicate_semantic_edits_and_outside_snapshots() {
        let path = std::path::PathBuf::from("Index.ets");
        let mut edit = WorkspaceEdit {
            file_edits: vec![open_deveco_core::FileEdit {
                file: path.clone(),
                edits: vec![open_deveco_core::TextEdit {
                    range: range(0, 0, 5),
                    new_text: "hello".into(),
                }],
            }],
            snapshot: None,
        };
        let content = "greet(); // greet\n";
        extend_rename_edit(
            &mut edit,
            content,
            TextPosition { line: 0, column: 0 },
            "hello",
            RenameOptions {
                search_comments_and_strings: true,
                search_text_occurrences: false,
            },
            &[(path, content.to_owned())],
        );
        assert_eq!(edit.file_edits[0].edits.len(), 2);
        assert!(
            edit.file_edits[0]
                .edits
                .iter()
                .all(|item| item.new_text == "hello")
        );
    }
}
