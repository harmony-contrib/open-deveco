//! Document structure uses declaration ranges for following the caret and
//! identifier positions for navigation. Never treat an ArkUI call as a method.
use super::{positions, scope_parts};
use crate::json5_validator::locate::{Segment, scan_objects};
use open_deveco_core::{CoreResult, LanguageId, OutlineSymbol, StructureSymbol, TextRange};
use std::{ops::Range, path::Path};
use tree_sitter::Node;

fn declaration(node: Node<'_>) -> Option<(Node<'_>, &'static str)> {
    let named = |kind| node.child_by_field_name("name").map(|name| (name, kind));
    match node.kind() {
        "function_def" | "macro_def" => {
            let command = node.named_child(0)?;
            let args = (0..command.named_child_count())
                .filter_map(|i| command.named_child(i as u32))
                .find(|n| n.kind() == "argument_list")?;
            Some((
                args.named_child(0)?,
                if node.kind() == "macro_def" {
                    "macro"
                } else {
                    "function"
                },
            ))
        }
        "impl_item" => Some((node.child_by_field_name("type")?, "impl")),
        "struct_item" | "union_item" => named("struct"),
        "trait_item" => named("interface"),
        "enum_item" => named("enum"),
        "mod_item" => named("module"),
        "const_item" | "static_item" => named("constant"),
        "field_declaration" if node.child_by_field_name("name").is_some() => named("field"),
        "public_field_definition" | "property_signature" | "enum_assignment" => named("field"),
        "abstract_method_signature" => named("method"),
        "internal_module" => named("namespace"),
        "variable_declarator" if node.parent()?.parent()?.kind() != "statement_block" => {
            named(if scope_parts(node).is_some() {
                "function"
            } else {
                "variable"
            })
        }
        "arkui_component_expression" => {
            let function = node.child_by_field_name("function")?;
            Some((function, "component"))
        }
        "variable_declarator" => None,
        "field_declaration" => {
            let mut decl = node.child_by_field_name("declarator")?;
            let method = decl.kind() == "function_declarator";
            while let Some(inner) = decl.child_by_field_name("declarator") {
                decl = inner;
            }
            Some((decl, if method { "method" } else { "field" }))
        }
        _ => {
            let (name, method) = scope_parts(node)?;
            let kind = match node.kind() {
                "struct_declaration" | "struct_specifier" => "struct",
                "class_declaration" | "abstract_class_declaration" | "class_specifier" => "class",
                "enum_declaration" | "enum_specifier" => "enum",
                "interface_declaration" => "interface",
                "namespace_definition" => "namespace",
                "method_definition" | "method_signature" => "method",
                _ if method => "function",
                _ => "type",
            };
            Some((name, kind))
        }
    }
}

// Decorators on exported components belong to the export node. Method
// decorators are preceding siblings, while field decorators are children.
fn signature(node: Node<'_>, text: &str, kind: &str) -> (usize, String) {
    let outer = node
        .parent()
        .filter(|p| p.kind() == "export_statement")
        .unwrap_or(node);
    let mut start = outer.start_byte();
    let mut attributes = Vec::new();
    let mut sibling = outer.prev_named_sibling();
    while let Some(prev) = sibling.filter(|n| n.kind() == "decorator") {
        start = prev.start_byte();
        attributes.push(&text[prev.byte_range()]);
        sibling = prev.prev_named_sibling();
    }
    attributes.reverse();
    for parent in [Some(outer).filter(|p| *p != node), Some(node)]
        .into_iter()
        .flatten()
    {
        let mut cursor = parent.walk();
        for child in parent.named_children(&mut cursor) {
            match child.kind() {
                "decorator" | "accessibility_modifier" => {
                    attributes.push(&text[child.byte_range()])
                }
                _ => {}
            }
        }
    }
    let mut label = String::new();
    for attr in attributes {
        if let Some(name) = attr.split(['(', ' ', '\n']).next() {
            label.push_str(name);
            label.push(' ');
        }
    }
    label.push_str(kind);
    (start, label)
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Edge {
    Start,
    Identifier,
    End,
}

pub(crate) fn symbols(path: &Path, text: &str) -> CoreResult<Vec<StructureSymbol>> {
    let Some(language) = super::native::language(path) else {
        return Ok(Vec::new());
    };
    let mut result = Vec::new();
    let mut edges = Vec::new();
    let mut ends = Vec::new();
    let mut push = |name: &str, kind: String, detail: String, span: Range<usize>, at: usize| {
        if name.is_empty() {
            return;
        }
        while ends.last().is_some_and(|end| *end <= span.start) {
            ends.pop();
        }
        let index = result.len();
        edges.extend([
            (span.start, index, Edge::Start),
            (at, index, Edge::Identifier),
            (span.end, index, Edge::End),
        ]);
        result.push(StructureSymbol {
            symbol: OutlineSymbol {
                name: name.into(),
                kind,
                line: 0,
                depth: ends.len(),
                ..Default::default()
            },
            detail,
            range: TextRange::default(),
            selection: Default::default(),
        });
        ends.push(span.end);
    };
    if language == LanguageId::Json5 {
        let mut items = scan_objects(text);
        items.sort_unstable_by_key(|item| item.key.as_ref().map(|k| k.start));
        for item in items {
            if let (Some(Segment::Key(name)), Some(key)) = (item.path.last(), item.key) {
                let at = key.start + usize::from(text[key.clone()].starts_with(['\'', '"']));
                push(
                    name,
                    "key".into(),
                    String::new(),
                    key.start..item.value.end,
                    at,
                );
            }
        }
    } else if language == LanguageId::Cangjie {
        for member in super::native::cangjie(text).0 {
            push(
                &text[member.ident.clone()],
                member.kind.into(),
                String::new(),
                member.span,
                member.ident.start,
            );
        }
    } else if let Some(tree) = super::native::parse_file(path, language, text)? {
        let mut cursor = tree.walk();
        'walk: loop {
            let node = cursor.node();
            if let Some((name, kind)) = declaration(node) {
                let (start, label) = signature(node, text, kind);
                let detail = node
                    .child_by_field_name("parameters")
                    .or_else(|| {
                        node.child_by_field_name("type")
                            .filter(|t| t.kind() == "type_annotation")
                    })
                    .map(|n| {
                        text[n.byte_range()]
                            .split_whitespace()
                            .collect::<Vec<_>>()
                            .join(" ")
                    })
                    .unwrap_or_default();
                push(
                    &text[name.byte_range()],
                    label,
                    detail,
                    start..node.end_byte(),
                    name.start_byte(),
                );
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
    positions(text, edges, |index, edge, position| {
        let item = &mut result[index];
        match edge {
            Edge::Start => item.range.start = position,
            Edge::End => item.range.end = position,
            Edge::Identifier => {
                item.selection = position;
                item.symbol.line = position.line + 1;
            }
        }
    });
    for item in &mut result {
        item.symbol.start_line = Some(item.range.start.line + 1);
        let end_line = if item.range.end.column == 0 && item.range.end.line > item.range.start.line
        {
            item.range.end.line
        } else {
            item.range.end.line + 1
        };
        item.symbol.end_line = Some(end_line);
        item.symbol.range_exact = true;
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{LspManager, text::position_at};
    use open_deveco_core::LspService;

    #[test]
    fn arkts_structure_separates_decorators_extent_and_identifier() {
        let text = "@Entry\n@Component\nstruct Page {\n  @State private title: string = '🚀';\n  public build() {\n    Column() { Text(this.title) }\n  }\n}";
        let items = LspManager::new()
            .structure_symbols(Path::new("Page.ets"), text)
            .unwrap();
        let labels = items
            .iter()
            .map(|s| {
                (
                    s.symbol.name.as_str(),
                    s.symbol.kind.as_str(),
                    s.symbol.depth,
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(
            labels,
            [
                ("Page", "@Entry @Component struct", 0),
                ("title", "@State private field", 1),
                ("build", "public method", 1),
                ("Column", "component", 2)
            ]
        );
        assert_eq!(items[0].range.start.line, 0);
        assert_eq!(items[0].symbol.line, 3);
        assert_eq!(items[0].symbol.start_line, Some(1));
        assert_eq!(items[0].symbol.end_line, Some(8));
        assert!(items[0].symbol.range_exact);
        assert_eq!(items[2].range.end.line, 6);
        assert_eq!(items[2].symbol.start_line, Some(5));
        assert_eq!(items[2].symbol.end_line, Some(7));
        assert!(items[2].symbol.range_exact);
        assert_eq!(items[1].detail, ": string");
        assert_eq!(items[2].detail, "()");
        for item in items {
            assert_eq!(
                item.selection,
                position_at(text, text.find(&item.symbol.name).unwrap())
            );
        }
    }

    #[test]
    fn arkts_structure_exposes_nested_container_components_under_build() {
        let text = "@Entry\n@Component\nstruct Index {\n  @State message: string = 'Hello';\n\n  build() {\n    RelativeContainer() {\n      Column() {\n        Row() {\n          Text(this.message)\n        }\n      }\n    }\n  }\n}";
        let items = LspManager::new()
            .structure_symbols(Path::new("Index.ets"), text)
            .unwrap();
        let labels = items
            .iter()
            .map(|s| {
                (
                    s.symbol.name.as_str(),
                    s.symbol.kind.as_str(),
                    s.symbol.depth,
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(
            labels,
            [
                ("Index", "@Entry @Component struct", 0),
                ("message", "@State field", 1),
                ("build", "method", 1),
                ("RelativeContainer", "component", 2),
                ("Column", "component", 3),
                ("Row", "component", 4),
            ]
        );
        for item in &items {
            let needle = match item.symbol.name.as_str() {
                "build" => "build",
                name => name,
            };
            assert_eq!(
                item.selection,
                position_at(text, text.find(needle).unwrap()),
                "{}",
                item.symbol.name
            );
        }
        let build = &items[2];
        let container = &items[3];
        assert!(container.range.start.line > build.range.start.line);
        assert!(build.range.end.line > container.range.end.line);
    }

    #[test]
    fn structure_uses_utf16_for_same_line_methods_and_nested_json_keys() {
        let text = "class A { data = '🚀'; render() {} }";
        let items = symbols(Path::new("A.ts"), text).unwrap();
        let render = items.iter().find(|s| s.symbol.name == "render").unwrap();
        assert_eq!(
            render.selection,
            position_at(text, text.find("render").unwrap())
        );
        let json = r#"{"root":{'child':true}, tail:42}"#;
        let items = symbols(Path::new("module.json5"), json).unwrap();
        for item in &items {
            assert_eq!(
                item.selection,
                position_at(json, json.find(&item.symbol.name).unwrap())
            );
        }
        assert_eq!(
            items.iter().map(|s| s.symbol.depth).collect::<Vec<_>>(),
            [0, 1, 0]
        );
    }
}
