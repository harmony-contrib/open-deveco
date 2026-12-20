//! Expand the selection against the current editor snapshot, even when an
//! external language server is unavailable or still holds an older revision.
use std::path::Path;

use open_deveco_core::{CoreError, CoreResult, LanguageId, TextPosition, TextRange};
use tree_sitter::{Parser, Point};

use crate::{json5_validator::locate::scan_objects, text::range_of};

pub(super) fn ranges(
    path: &Path,
    text: &str,
    position: TextPosition,
) -> CoreResult<Vec<TextRange>> {
    let Some(language) = LanguageId::builtin(path) else {
        return Ok(Vec::new());
    };
    let caret = TextRange {
        start: position,
        end: position,
    };
    let offset = TextRange::byte_ranges(text, [caret])?[0].start;
    // At the end of a word, prefer that word over the following punctuation.
    let word = |ch: char| ch.is_alphanumeric() || matches!(ch, '_' | '$');
    let byte = if offset == text.len()
        || (text[..offset].chars().next_back().is_some_and(word)
            && !text[offset..].chars().next().is_some_and(word))
    {
        offset.saturating_sub(1)
    } else {
        offset
    };
    let grammar = match language {
        LanguageId::ArkTs | LanguageId::TypeScript => tree_sitter_arkts::LANGUAGE,
        LanguageId::Cpp => tree_sitter_cpp::LANGUAGE,
        LanguageId::Css => tree_sitter_css::LANGUAGE,
        LanguageId::Hml => tree_sitter_html::LANGUAGE,
        LanguageId::Json5 => return Ok(json_ranges(text, byte)),
        _ => return Ok(Vec::new()),
    };
    let mut parser = Parser::new();
    parser
        .set_language(&grammar.into())
        .map_err(|e| CoreError::Internal(e.to_string()))?;
    let tree = parser
        .parse(text, None)
        .ok_or_else(|| CoreError::Internal("Could not parse selection".into()))?;

    // Tree-sitter columns are UTF-8 byte counts. Only scan the current line
    // prefix at either end of a node, not the whole document per ancestor.
    let pos = |at: usize, point: Point| TextPosition {
        line: point.row as u32,
        column: text[at - point.column..at].encode_utf16().count() as u32,
    };
    let mut ranges = Vec::new();
    let mut cursor = tree.walk();
    loop {
        let node = cursor.node();
        // goto_first_child_for_byte can also land on a following sibling.
        if !node.byte_range().contains(&byte) {
            break;
        }
        if node.is_named() && !node.is_error() {
            ranges.push(TextRange {
                start: pos(node.start_byte(), node.start_position()),
                end: pos(node.end_byte(), node.end_position()),
            });
        }
        if cursor.goto_first_child_for_byte(byte).is_none() {
            break;
        }
    }
    ranges.dedup();
    ranges.reverse();
    Ok(ranges)
}

fn json_ranges(text: &str, byte: usize) -> Vec<TextRange> {
    // The scanner emits children before their enclosing objects and arrays.
    let mut ranges = Vec::new();
    for item in scan_objects(text) {
        if item.value.contains(&byte) {
            ranges.push(range_of(text, &item.value));
        }
        if let Some(key) = item.key {
            if key.contains(&byte) {
                ranges.push(range_of(text, &key));
            }
            let property = key.start..item.value.end;
            if property.contains(&byte) {
                ranges.push(range_of(text, &property));
            }
        }
    }
    ranges
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{LspManager, text::position_at};
    use open_deveco_core::LspService;

    fn selections<'a>(file: &str, text: &'a str, byte: usize) -> Vec<&'a str> {
        let ranges = LspManager::new()
            .selection_ranges(Path::new(file), text, position_at(text, byte))
            .unwrap();
        let mut inner = None;
        ranges
            .into_iter()
            .map(|range| {
                let span = TextRange::byte_ranges(text, [range]).unwrap().remove(0);
                assert!(!span.is_empty() && span.start <= byte && byte <= span.end);
                if let Some((start, end)) = inner {
                    assert!(span.start <= start && end <= span.end && span.len() > end - start);
                }
                inner = Some((span.start, span.end));
                &text[span]
            })
            .collect()
    }

    #[test]
    fn expands_from_arkui_member_through_trailing_closure_to_struct() {
        let text =
            "@Component\nstruct Page {\n  build() {\n    Column() { Text(this.title) }\n  }\n}";
        let chain = selections("Page.ets", text, text.find("title").unwrap() + 2);
        assert!(chain.starts_with(&["title", "this.title"]));
        assert!(chain.contains(&"Text(this.title)"));
        assert!(chain.contains(&"Column() { Text(this.title) }"));
        assert_eq!(chain.last(), Some(&text));
    }

    #[test]
    fn typescript_ranges_preserve_crlf_and_utf16_at_identifier_end() {
        let text = "function value() {\r\n  return '🚀' + user.name;\r\n}\r\n";
        let chain = selections("file.ts", text, text.find(';').unwrap());
        assert!(chain.starts_with(&["name", "user.name", "'🚀' + user.name"]));
        assert_eq!(chain.last(), Some(&text));
        assert!(
            ranges(
                Path::new("file.ts"),
                text,
                TextPosition {
                    line: 1,
                    column: 11
                }
            )
            .is_err()
        );
    }

    #[test]
    fn selects_json5_key_value_and_enclosing_property() {
        let text = "{ module: { routes: ['home'], }, }";
        let chain = selections("app.json5", text, text.find("home").unwrap());
        assert!(chain.starts_with(&["'home'", "['home']", "routes: ['home']"]));
        assert_eq!(chain.last(), Some(&text));
        let key = selections("app.json5", text, text.find("routes").unwrap());
        assert!(key.starts_with(&["routes", "routes: ['home']"]));
    }

    #[test]
    fn other_local_grammars_and_editor_fallback() {
        for (file, text, word) in [
            ("test.cpp", "void f() { run(item); }", "item"),
            ("page.hml", "<div>hello</div>", "hello"),
            ("page.css", ".title { color: red; }", "color"),
        ] {
            let chain = selections(file, text, text.find(word).unwrap() + 1);
            assert_eq!(chain.first(), Some(&word));
            assert_eq!(chain.last(), Some(&text));
        }
        assert!(selections("notes.txt", "plain", 0).is_empty());
        assert!(selections("empty.ets", "", 0).is_empty());
    }
}
