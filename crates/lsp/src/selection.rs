//! Resolve structural selections and breadcrumbs against the editor snapshot when an
//! external language server is unavailable or still holds an older revision.
pub(super) mod native;
pub(super) mod structure;

use std::path::Path;

use open_deveco_core::{
    BreadcrumbSymbol, CoreError, CoreResult, LanguageId, TextPosition, TextRange,
};
use tree_sitter::{Node, Parser, Point, Tree};

use crate::{json5_validator::locate::scan_objects, text::range_of};

pub(crate) fn parse(language: LanguageId, text: &str) -> CoreResult<Option<Tree>> {
    let grammar = match language {
        LanguageId::ArkTs | LanguageId::TypeScript => tree_sitter_arkts::LANGUAGE,
        LanguageId::Cpp => tree_sitter_cpp::LANGUAGE,
        LanguageId::Rust => tree_sitter_rust::LANGUAGE,
        LanguageId::Css => tree_sitter_css::LANGUAGE,
        LanguageId::Hml => tree_sitter_html::LANGUAGE,
        _ => return Ok(None),
    };
    tree(&grammar.into(), text).map(Some)
}

fn tree(grammar: &tree_sitter::Language, text: &str) -> CoreResult<Tree> {
    let mut parser = Parser::new();
    parser
        .set_language(grammar)
        .map_err(|e| CoreError::Internal(e.to_string()))?;
    let tree = parser
        .parse(text, None)
        .ok_or_else(|| CoreError::Internal("Could not parse editor snapshot".into()))?;

    Ok(tree)
}

pub(super) fn ranges(
    path: &Path,
    text: &str,
    position: TextPosition,
) -> CoreResult<Vec<TextRange>> {
    let Some(language) = native::language(path) else {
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
    if language == LanguageId::Json5 {
        return Ok(json_ranges(text, byte));
    }
    if language == LanguageId::Cangjie {
        return Ok(structure::symbols(path, text)?
            .into_iter()
            .rev()
            .filter(|s| {
                let pos = (position.line, position.column);
                (s.range.start.line, s.range.start.column) <= pos
                    && pos < (s.range.end.line, s.range.end.column)
            })
            .map(|s| s.range)
            .collect());
    }
    let Some(tree) = native::parse_file(path, language, text)? else {
        return Ok(Vec::new());
    };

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

// Walk declaration nodes only. Calls such as Text(this.title) and chained
// modifiers do not introduce a scope, but a Column with a child block does.
fn scope_parts(node: Node<'_>) -> Option<(Node<'_>, bool)> {
    Some(match node.kind() {
        "impl_item" => (node.child_by_field_name("type")?, false),
        "struct_item"
        | "union_item"
        | "enum_item"
        | "mod_item"
        | "trait_item"
        | "type_item"
        | "struct_declaration"
        | "class_declaration"
        | "abstract_class_declaration"
        | "interface_declaration"
        | "enum_declaration"
        | "type_alias_declaration"
        | "namespace_definition"
        | "class_specifier"
        | "struct_specifier"
        | "enum_specifier" => (node.child_by_field_name("name")?, false),
        "function_item"
        | "function_signature_item"
        | "function_declaration"
        | "generator_function_declaration"
        | "method_definition"
        | "method_signature" => (node.child_by_field_name("name")?, true),
        "variable_declarator"
            if matches!(
                node.child_by_field_name("value")?.kind(),
                "arrow_function" | "function_expression"
            ) =>
        {
            (node.child_by_field_name("name")?, true)
        }
        "function_definition" => {
            let mut name = node.child_by_field_name("declarator")?;
            while let Some(inner) = name.child_by_field_name("declarator") {
                name = inner;
            }
            (name, true)
        }
        "arkui_component_expression" => (node.child_by_field_name("function")?, false),
        "element" | "script_element" | "style_element" => {
            let tag = node.named_child(0)?.named_child(0)?;
            if tag.kind() != "tag_name" {
                return None;
            }
            (tag, false)
        }
        "rule_set" => (node.named_child(0)?, false),
        _ => return None,
    })
}

fn scope_name(node: Node<'_>, text: &str) -> Option<String> {
    let (name, method) = scope_parts(node)?;
    let label = text[name.byte_range()].trim();
    (!label.is_empty()).then(|| {
        if method {
            format!("{label}()")
        } else {
            label.to_owned()
        }
    })
}

pub(super) fn breadcrumbs(path: &Path, text: &str) -> CoreResult<Vec<BreadcrumbSymbol>> {
    if native::supports(path) {
        return Ok(structure::symbols(path, text)?
            .into_iter()
            .map(|item| {
                let mut name = item.symbol.name;
                if matches!(item.symbol.kind.as_str(), "method" | "function") {
                    name.push_str("()");
                }
                BreadcrumbSymbol {
                    name,
                    range: item.range,
                }
            })
            .collect());
    }
    let Some(language) = LanguageId::builtin(path) else {
        return Ok(Vec::new());
    };
    let mut scopes = Vec::new();
    if language == LanguageId::Json5 {
        use crate::json5_validator::locate::Segment;
        for item in scan_objects(text) {
            if let Some(Segment::Key(name)) = item.path.last()
                && let Some(key) = item.key
            {
                scopes.push((key.start..item.value.end, name.clone()));
            }
        }
        scopes.sort_unstable_by_key(|(range, _)| range.start);
    } else if let Some(tree) = parse(language, text)? {
        let mut cursor = tree.walk();
        'walk: loop {
            let node = cursor.node();
            if let Some(label) = scope_name(node, text) {
                scopes.push((node.byte_range(), label));
            }
            if cursor.goto_first_child() {
                continue;
            }
            while !cursor.goto_next_sibling() {
                if !cursor.goto_parent() {
                    break 'walk;
                }
            }
        }
    }

    // Scope ranges overlap. Visit all endpoints in document order to
    // compute UTF-16 positions once, even in a single-line JSON document.
    let mut symbols = Vec::with_capacity(scopes.len());
    let mut edges = Vec::with_capacity(scopes.len() * 2);
    for (span, name) in scopes {
        edges.push((span.start, symbols.len(), false));
        edges.push((span.end, symbols.len(), true));
        symbols.push(BreadcrumbSymbol {
            name,
            range: TextRange::default(),
        });
    }
    positions(text, edges, |index, end, pos| {
        if end {
            symbols[index].range.end = pos;
        } else {
            symbols[index].range.start = pos;
        }
    });
    Ok(symbols)
}

fn positions<T: Ord>(
    text: &str,
    mut edges: Vec<(usize, usize, T)>,
    mut assign: impl FnMut(usize, T, TextPosition),
) {
    edges.sort_unstable();
    let mut previous = 0;
    let mut pos = TextPosition::default();
    for (offset, index, end) in edges {
        for ch in text[previous..offset].chars() {
            if ch == '\n' {
                pos.line += 1;
                pos.column = 0;
            } else {
                pos.column += ch.len_utf16() as u32;
            }
        }
        previous = offset;
        assign(index, end, pos);
    }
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
    fn breadcrumbs_include_arkui_containers_and_exclude_leaf_calls() {
        let text = "@Component\r\nstruct Index {\r\n  build() {\r\n    Column() { Text('🚀') }\r\n  }\r\n}";
        let scopes = LspManager::new()
            .breadcrumbs(Path::new("Index.ets"), text)
            .unwrap();
        assert_eq!(
            scopes.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
            ["Index", "build()", "Column"]
        );
        for scope in &scopes {
            let span = TextRange::byte_ranges(text, [scope.range])
                .unwrap()
                .remove(0);
            assert!(span.contains(&text.find("🚀").unwrap()));
            assert!(text[span].ends_with('}'));
        }
    }

    #[test]
    fn breadcrumbs_follow_local_grammars_and_use_utf16_ranges() {
        for (file, text, names) in [
            (
                "a.cpp",
                "struct Page { void draw() {} };",
                ["Page", "draw()"],
            ),
            ("app.ts", "class App { init() {} }", ["App", "init()"]),
            (
                "index.hml",
                "<div><text>hello</text></div>",
                ["div", "text"],
            ),
            (
                "app.json5",
                "{ module: { '🚀': 'star' } }",
                ["module", "🚀"],
            ),
        ] {
            let scopes = breadcrumbs(Path::new(file), text).unwrap();
            assert_eq!(
                scopes.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
                names
            );
            for scope in &scopes {
                let span = TextRange::byte_ranges(text, [scope.range])
                    .unwrap()
                    .remove(0);
                assert!(text[span].contains(scope.name.trim_end_matches("()")));
            }
        }
        assert!(
            breadcrumbs(Path::new("plain.txt"), "text")
                .unwrap()
                .is_empty()
        );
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
