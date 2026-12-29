//! Gutter providers parsed from the exact in-memory buffer. Nothing here
//! reads the filesystem or requires the document to be saved.
use crate::LspManager;
use open_deveco_core::{
    CoreResult, GutterPreviewKind, GutterPreviewMarker, GutterTestKind, GutterTestMarker,
    LanguageId,
};
use std::path::Path;
use tree_sitter::{Node, Tree};

const MAX_MARKERS: usize = 512;
const MAX_DEPTH: usize = 256;

fn position(text: &str, byte: usize) -> (u32, u32) {
    let byte = byte.min(text.len());
    let prefix = &text[..byte];
    let line = prefix.bytes().filter(|&b| b == b'\n').count() as u32;
    let start = prefix.rfind('\n').map_or(0, |i| i + 1);
    (line, text[start..byte].encode_utf16().count() as u32)
}

fn line_utf16(text: &str, line: u32, column_bytes: usize) -> u32 {
    let start = if line == 0 {
        0
    } else {
        text.match_indices('\n')
            .nth(line as usize - 1)
            .map_or(text.len(), |(i, _)| i + 1)
    };
    let end = text[start..].find('\n').map_or(text.len(), |i| start + i);
    let end = (start + column_bytes).min(end).max(start);
    text[start..end].encode_utf16().count() as u32
}

fn unquote(raw: &str) -> Option<String> {
    let quote = *raw.as_bytes().first()?;
    if !matches!(quote, b'\'' | b'"' | b'`') || *raw.as_bytes().last()? != quote {
        return None;
    }
    let inner = raw.get(1..raw.len().checked_sub(1)?)?;
    if quote == b'`' && inner.contains("${") {
        return None;
    }
    let mut out = String::new();
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        let Some(next) = chars.next() else { break };
        match next {
            'n' => out.push('\n'),
            'r' => out.push('\r'),
            't' => out.push('\t'),
            other => out.push(other),
        }
    }
    Some(out)
}

fn node_text<'a>(node: Node<'_>, text: &'a str) -> &'a str {
    text.get(node.byte_range()).unwrap_or_default()
}

fn first_named(node: Node<'_>, skip_comments: bool) -> Option<Node<'_>> {
    let mut cursor = node.walk();
    let mut found = None;
    for child in node.named_children(&mut cursor) {
        if skip_comments && child.kind().contains("comment") {
            continue;
        }
        found = Some(child);
        break;
    }
    found
}

fn literal_title(node: Node<'_>, text: &str) -> Option<String> {
    let raw = node_text(node, text).trim();
    if matches!(
        node.kind(),
        "string" | "string_literal" | "template_string" | "raw_string_literal"
    ) {
        return unquote(raw).filter(|s| !s.trim().is_empty());
    }
    None
}

// ---------------------------------------------------------------------------
// ArkTS / TypeScript: describe / it

struct Call<'a> {
    name: &'a str,
    title: String,
}

fn arkts_call<'a>(node: Node<'_>, text: &'a str) -> Option<Call<'a>> {
    if node.kind() != "call_expression" {
        return None;
    }
    let function = node.child_by_field_name("function")?;
    let raw_name = match function.kind() {
        "identifier" => node_text(function, text),
        "member_expression" => node_text(function.child_by_field_name("property")?, text),
        _ => return None,
    };
    let name = match raw_name.trim() {
        "describe" => "describe",
        "xdescribe" => "xdescribe",
        "it" => "it",
        "xit" => "xit",
        _ => return None,
    };
    let arguments = node
        .child_by_field_name("arguments")
        .or_else(|| node.named_child(node.named_child_count().saturating_sub(1) as u32))?;
    let first = first_named(arguments, true)?;
    let title = literal_title(first, text)?;
    Some(Call { name, title })
}

fn walk_arkts(
    node: Node<'_>,
    text: &str,
    parents: &mut Vec<String>,
    inherited_skip: bool,
    depth: usize,
    out: &mut Vec<GutterTestMarker>,
) {
    if depth > MAX_DEPTH || out.len() >= MAX_MARKERS {
        return;
    }
    if let Some(call) = arkts_call(node, text) {
        let line = node.start_position().row as u32;
        let column = line_utf16(text, line, node.start_position().column);
        match call.name {
            "describe" | "xdescribe" => {
                let skipped = inherited_skip || call.name.starts_with('x');
                let mut qualified = parents.clone();
                qualified.push(call.title.clone());
                out.push(GutterTestMarker {
                    line,
                    column,
                    name: call.title.clone(),
                    suite: qualified.join("."),
                    kind: GutterTestKind::Suite,
                    skipped,
                });
                parents.push(call.title);
                let mut cursor = node.walk();
                for child in node.named_children(&mut cursor) {
                    walk_arkts(child, text, parents, skipped, depth + 1, out);
                }
                parents.pop();
                return;
            }
            "it" | "xit" if !parents.is_empty() => {
                out.push(GutterTestMarker {
                    line,
                    column,
                    name: call.title,
                    suite: parents.join("."),
                    kind: GutterTestKind::Case,
                    skipped: inherited_skip || call.name.starts_with('x'),
                });
                return;
            }
            _ => {}
        }
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        walk_arkts(child, text, parents, inherited_skip, depth + 1, out);
    }
}

fn parse_arkts(tree: &Tree, text: &str) -> Vec<GutterTestMarker> {
    let mut out = Vec::new();
    let mut parents = Vec::new();
    walk_arkts(tree.root_node(), text, &mut parents, false, 0, &mut out);
    out.sort_by_key(|m| (m.line, m.column));
    out.dedup_by(|a, b| a.line == b.line && a.kind == b.kind && a.name == b.name);
    out
}

// ---------------------------------------------------------------------------
// Rust: #[test] attributes

fn attribute_path(text: &str) -> &str {
    let raw = text.trim();
    let inner = raw
        .strip_prefix("#[")
        .and_then(|s| s.strip_suffix(']'))
        .map(str::trim)
        .unwrap_or(raw);
    inner
        .split(['(', '=', ' ', '\t', '\r', '\n'])
        .next()
        .unwrap_or_default()
        .trim()
}

fn is_rust_test_attribute(text: &str) -> bool {
    let path = attribute_path(text);
    let last = path.rsplit("::").next().unwrap_or(path);
    matches!(
        last,
        "test" | "rstest" | "test_case" | "wasm_bindgen_test" | "test_log"
    ) || path.ends_with("::test")
}

fn is_skip_attribute(text: &str) -> bool {
    let path = attribute_path(text);
    matches!(path, "ignore" | "should_panic")
}

fn rust_module_path(node: Node<'_>, text: &str) -> Vec<String> {
    let mut modules = Vec::new();
    let mut parent = node.parent();
    while let Some(current) = parent {
        if current.kind() == "mod_item"
            && let Some(name) = current.child_by_field_name("name")
        {
            modules.push(node_text(name, text).trim().to_owned());
        }
        parent = current.parent();
    }
    modules.reverse();
    modules
}

fn walk_rust(node: Node<'_>, text: &str, depth: usize, out: &mut Vec<GutterTestMarker>) {
    if depth > MAX_DEPTH || out.len() >= MAX_MARKERS {
        return;
    }
    if node.kind() == "function_item" {
        let mut attributes = Vec::new();
        let mut previous = node.prev_named_sibling();
        while let Some(item) = previous {
            if item.kind() == "attribute_item" {
                attributes.push(item);
                previous = item.prev_named_sibling();
            } else if item.kind().contains("comment") {
                previous = item.prev_named_sibling();
            } else {
                break;
            }
        }
        let test_attr = attributes
            .iter()
            .copied()
            .find(|attr| is_rust_test_attribute(node_text(*attr, text)));
        if let Some(attr) = test_attr
            && let Some(name) = node.child_by_field_name("name")
        {
            let (attr_line, attr_col) = position(text, attr.start_byte());
            let skipped = attributes
                .iter()
                .any(|a| is_skip_attribute(node_text(*a, text)));
            let suite = rust_module_path(node, text);
            out.push(GutterTestMarker {
                line: attr_line,
                column: attr_col,
                name: node_text(name, text).trim().to_owned(),
                suite: suite.join("::"),
                kind: GutterTestKind::Function,
                skipped,
            });
        }
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        walk_rust(child, text, depth + 1, out);
    }
}

fn parse_rust(tree: &Tree, text: &str) -> Vec<GutterTestMarker> {
    let mut out = Vec::new();
    walk_rust(tree.root_node(), text, 0, &mut out);
    out.sort_by_key(|m| (m.line, m.column));
    out.dedup_by(|a, b| a.line == b.line && a.name == b.name);
    out
}

// ---------------------------------------------------------------------------
// C / C++ test macros

const CPP_TEST_MACROS: &[&str] = &[
    "TEST",
    "TEST_F",
    "TEST_P",
    "TYPED_TEST",
    "TYPED_TEST_P",
    "TEST_CASE",
    "SCENARIO",
    "TEMPLATE_TEST_CASE",
    "TEST_CASE_METHOD",
    "BOOST_AUTO_TEST_CASE",
    "BOOST_FIXTURE_TEST_CASE",
    "BOOST_AUTO_TEST_CASE_TEMPLATE",
    "CTEST",
];

fn split_args(raw: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut quote = None;
    let mut depth = 0usize;
    let mut escaped = false;
    for ch in raw.chars() {
        if let Some(q) = quote {
            current.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == q {
                quote = None;
            }
            continue;
        }
        match ch {
            '\'' | '"' | '`' => {
                quote = Some(ch);
                current.push(ch);
            }
            '(' | '[' | '{' | '<' => {
                depth += 1;
                current.push(ch);
            }
            ')' | ']' | '}' | '>' => {
                depth = depth.saturating_sub(1);
                current.push(ch);
            }
            ',' if depth == 0 => {
                args.push(current.trim().to_owned());
                current.clear();
            }
            _ => current.push(ch),
        }
    }
    if !current.trim().is_empty() {
        args.push(current.trim().to_owned());
    }
    args
}

fn cpp_macro_at(text: &str, offset: usize) -> Option<(String, String)> {
    let rest = text.get(offset..)?;
    let mut chars = rest.char_indices();
    let (_, first) = chars.next()?;
    if !(first.is_ascii_alphabetic() || first == '_') {
        return None;
    }
    let mut end = first.len_utf8();
    for (i, ch) in chars {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            end = i + ch.len_utf8();
        } else {
            break;
        }
    }
    let name = &rest[..end];
    if !CPP_TEST_MACROS.contains(&name) {
        return None;
    }
    let after = rest[end..].trim_start();
    let after_ws = rest[end..].len() - after.len();
    if !after.starts_with('(') {
        return None;
    }
    let start = end + after_ws + 1;
    let mut depth = 1usize;
    let mut quote = None;
    let mut escaped = false;
    let mut close = None;
    for (i, ch) in rest[start..].char_indices() {
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == q {
                quote = None;
            }
            continue;
        }
        match ch {
            '\'' | '"' | '`' => quote = Some(ch),
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    close = Some(start + i);
                    break;
                }
            }
            _ => {}
        }
    }
    let close = close?;
    let args = split_args(&rest[start..close]);
    let title = if args.len() >= 2 {
        let suite = args[0].trim();
        let case = args[1].trim();
        let suite = unquote(suite).unwrap_or_else(|| suite.to_owned());
        let case = unquote(case).unwrap_or_else(|| case.to_owned());
        format!("{suite}.{case}")
    } else {
        let first = args.first()?.trim();
        unquote(first).unwrap_or_else(|| first.to_owned())
    };
    Some((name.to_owned(), title))
}

fn walk_cpp_nodes(node: Node<'_>, text: &str, depth: usize, out: &mut Vec<GutterTestMarker>) {
    if depth > MAX_DEPTH || out.len() >= MAX_MARKERS {
        return;
    }
    if node.kind() == "call_expression"
        && let Some(function) = node.child_by_field_name("function")
        && let Some((name, title)) = cpp_macro_at(text, function.start_byte())
    {
        let (line, column) = position(text, node.start_byte());
        out.push(GutterTestMarker {
            line,
            column,
            name: title.clone(),
            suite: name.clone(),
            skipped: title.starts_with("DISABLED_") || title.contains(".DISABLED_"),
            kind: GutterTestKind::Function,
        });
        return;
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        walk_cpp_nodes(child, text, depth + 1, out);
    }
}

fn parse_cpp(tree: &Tree, text: &str) -> Vec<GutterTestMarker> {
    let mut out = Vec::new();
    walk_cpp_nodes(tree.root_node(), text, 0, &mut out);
    // Macro invocations followed by a function body are sometimes parsed as
    // declarations instead of calls. Scan code lines as a bounded fallback.
    let mut in_block_comment = false;
    for (line_idx, line) in text.lines().enumerate() {
        let mut trimmed = line.trim_start();
        if in_block_comment {
            if let Some(end) = trimmed.find("*/") {
                in_block_comment = false;
                trimmed = trimmed[end + 2..].trim_start();
            } else {
                continue;
            }
        }
        while trimmed.starts_with("/*") {
            if let Some(end) = trimmed.find("*/") {
                trimmed = &trimmed[end + 2..];
                trimmed = trimmed.trim_start();
            } else {
                in_block_comment = true;
                break;
            }
        }
        if in_block_comment || trimmed.starts_with("//") || trimmed.starts_with('#') {
            continue;
        }
        let line_start = if line_idx == 0 {
            0
        } else {
            text.match_indices('\n')
                .nth(line_idx - 1)
                .map_or(0, |(i, _)| i + 1)
        };
        if let Some(pos) = line.find(|c: char| c.is_ascii_alphabetic() || c == '_')
            && let Some((name, title)) = cpp_macro_at(text, line_start + pos)
        {
            let (line_no, column) = position(text, line_start + pos);
            out.push(GutterTestMarker {
                line: line_no,
                column,
                name: title.clone(),
                suite: name,
                skipped: title.starts_with("DISABLED_") || title.contains(".DISABLED_"),
                kind: GutterTestKind::Function,
            });
        }
    }
    out.sort_by_key(|m| (m.line, m.column));
    out.dedup_by(|a, b| a.line == b.line && a.name == b.name);
    out.truncate(MAX_MARKERS);
    out
}

// ---------------------------------------------------------------------------
// ArkUI preview decorators

fn decorator_name(raw: &str) -> (&str, &str) {
    let body = raw.trim().trim_start_matches('@');
    let end = body
        .find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.'))
        .unwrap_or(body.len());
    (&body[..end], &body[end..])
}

fn preview_title(args: &str, component: &str) -> String {
    if let Some(index) = args.find("title") {
        let rest = &args[index + "title".len()..];
        let rest = rest.trim_start();
        if let Some(rest) = rest.strip_prefix(':') {
            let rest = rest.trim_start();
            if let Some(quote) = rest
                .chars()
                .next()
                .filter(|c| matches!(c, '\'' | '"' | '`'))
            {
                let rest = &rest[quote.len_utf8()..];
                let mut out = String::new();
                let mut escaped = false;
                for ch in rest.chars() {
                    if escaped {
                        out.push(ch);
                        escaped = false;
                    } else if ch == '\\' {
                        escaped = true;
                    } else if ch == quote {
                        break;
                    } else {
                        out.push(ch);
                    }
                }
                if !out.trim().is_empty() {
                    return out;
                }
            }
        }
    }
    component.to_owned()
}

fn walk_previews(node: Node<'_>, text: &str, depth: usize, out: &mut Vec<GutterPreviewMarker>) {
    if depth > MAX_DEPTH || out.len() >= MAX_MARKERS {
        return;
    }
    if matches!(node.kind(), "struct_declaration" | "class_declaration") {
        let component = node
            .child_by_field_name("name")
            .map(|n| node_text(n, text).trim().to_owned())
            .unwrap_or_default();
        if !component.is_empty() {
            let mut decorators = Vec::new();
            let mut cursor = node.walk();
            for child in node.children_by_field_name("decorator", &mut cursor) {
                decorators.push(child);
            }
            if decorators.is_empty() {
                let mut cursor = node.walk();
                for child in node.children(&mut cursor) {
                    if child.kind() == "decorator" {
                        decorators.push(child);
                    }
                }
            }
            for decorator in decorators {
                let raw = node_text(decorator, text);
                let (name, args) = decorator_name(raw);
                let kind = match name {
                    "Entry" => GutterPreviewKind::Entry,
                    "Preview" => GutterPreviewKind::Preview,
                    _ => continue,
                };
                let (line, column) = position(text, decorator.start_byte());
                let title = preview_title(args, &component);
                out.push(GutterPreviewMarker {
                    line,
                    column,
                    kind,
                    component: component.clone(),
                    title,
                    card: component == "WidgetCard",
                });
            }
        }
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        walk_previews(child, text, depth + 1, out);
    }
}

fn parse_previews(tree: &Tree, text: &str) -> Vec<GutterPreviewMarker> {
    let mut out = Vec::new();
    walk_previews(tree.root_node(), text, 0, &mut out);
    out.sort_by_key(|m| (m.line, m.column));
    out.dedup_by(|a, b| a.line == b.line && a.kind == b.kind && a.component == b.component);
    out
}

fn parse_tree(language_id: tree_sitter::Language, text: &str) -> CoreResult<Option<Tree>> {
    use std::cell::RefCell;
    use std::collections::HashMap;
    thread_local! {
        static PARSERS: RefCell<HashMap<tree_sitter::Language, tree_sitter::Parser>> =
            RefCell::new(HashMap::new());
    }
    PARSERS.with(|cell| {
        let mut parsers = cell.borrow_mut();
        let parser = match parsers.entry(language_id.clone()) {
            std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::hash_map::Entry::Vacant(entry) => {
                let mut parser = tree_sitter::Parser::new();
                parser
                    .set_language(&language_id)
                    .map_err(|e| open_deveco_core::CoreError::Internal(e.to_string()))?;
                entry.insert(parser)
            }
        };
        Ok(parser.parse(text, None))
    })
}

pub(crate) fn tests(
    _manager: &LspManager,
    path: &Path,
    content: &str,
) -> CoreResult<Vec<GutterTestMarker>> {
    let Some(language) = LanguageId::builtin(path) else {
        return Ok(Vec::new());
    };
    let parsed =
        match language {
            LanguageId::ArkTs | LanguageId::TypeScript => {
                parse_tree(tree_sitter_arkts::LANGUAGE.into(), content)?
                    .map(|t| parse_arkts(&t, content))
            }
            LanguageId::Rust => parse_tree(tree_sitter_rust::LANGUAGE.into(), content)?
                .map(|t| parse_rust(&t, content)),
            LanguageId::Cpp => parse_tree(tree_sitter_cpp::LANGUAGE.into(), content)?
                .map(|t| parse_cpp(&t, content)),
            _ => None,
        };
    Ok(parsed.unwrap_or_default())
}

pub(crate) fn previews(
    _manager: &LspManager,
    path: &Path,
    content: &str,
) -> CoreResult<Vec<GutterPreviewMarker>> {
    if !path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| matches!(e, "ets" | "ts" | "tsx"))
    {
        return Ok(Vec::new());
    }
    let parsed = parse_tree(tree_sitter_arkts::LANGUAGE.into(), content)?
        .map(|t| parse_previews(&t, content));
    Ok(parsed.unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_deveco_core::LspService;

    #[test]
    fn lsp_gutter_parses_unsaved_arkts_rust_and_cpp_tests() {
        let lsp = LspManager::in_process();
        let arkts = "describe('Math', () => { it('adds', 0, () => {}); });";
        let rows = lsp.gutter_tests(Path::new("Math.test.ets"), arkts).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1].name, "adds");
        let rust = "#[test]\nfn adds() {}\n";
        assert_eq!(
            lsp.gutter_tests(Path::new("lib.rs"), rust).unwrap()[0].name,
            "adds"
        );
        let cpp = "TEST(Math, Adds) {}\n";
        assert_eq!(
            lsp.gutter_tests(Path::new("math_test.cpp"), cpp).unwrap()[0].name,
            "Math.Adds"
        );
    }

    #[test]
    fn lsp_gutter_previews_keep_entry_and_preview_decorators() {
        let lsp = LspManager::in_process();
        let text = "@Entry\n@Preview({title: 'Dark'})\n@Component\nstruct Page { build() {} }\n";
        let rows = lsp.gutter_previews(Path::new("Page.ets"), text).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1].title, "Dark");
    }
}
