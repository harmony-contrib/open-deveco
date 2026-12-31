//! Format structural whitespace only. Never rewrite selectors, strings,
//! comments, mixed HML text, bindings or property values.
use super::*;
use open_deveco_core::{CoreError, CoreResult, model::LanguageStyle};
use tree_sitter::Node;

struct Layout<'a> {
    source: &'a str,
    output: String,
    cursor: usize,
    spaces: bool,
    indent_width: usize,
    tab_width: usize,
    newline: &'static str,
}

enum Gap {
    Space,
    Empty,
    Line(usize),
}

impl Layout<'_> {
    fn indent(&self, depth: usize) -> String {
        let columns = depth.saturating_mul(self.indent_width);
        if self.spaces {
            return " ".repeat(columns);
        }
        let tab = self.tab_width.max(1);
        format!(
            "{}{}",
            "\t".repeat(columns / tab),
            " ".repeat(columns % tab)
        )
    }

    fn replace(&mut self, range: Range<usize>, gap: Gap) {
        if range.start < self.cursor
            || !self.source[range.clone()]
                .bytes()
                .all(|b| b.is_ascii_whitespace())
        {
            return;
        }
        self.output.push_str(&self.source[self.cursor..range.start]);
        match gap {
            Gap::Space => self.output.push(' '),
            Gap::Empty => {}
            Gap::Line(depth) => {
                self.output.push_str(self.newline);
                self.output.push_str(&self.indent(depth));
            }
        }
        self.cursor = range.end;
    }

    fn css(&mut self, node: Node<'_>, depth: usize) {
        if depth > 96 {
            return;
        }
        let block = matches!(node.kind(), "block" | "keyframe_block_list");
        let decl = node.kind() == "declaration";
        if decl && self.source[node.byte_range()].starts_with("--") {
            return;
        }
        let mut cursor = node.walk();
        let mut previous: Option<Node<'_>> = None;
        for child in node.children(&mut cursor) {
            if let Some(prev) = previous {
                let gap = prev.end_byte()..child.start_byte();
                if block {
                    let space = match (prev.kind(), child.kind()) {
                        ("{", "}") => Gap::Empty,
                        (_, "}") => Gap::Line(depth),
                        _ => Gap::Line(depth + 1),
                    };
                    self.replace(gap, space);
                } else if node.kind() == "stylesheet" {
                    self.replace(gap, Gap::Line(0));
                } else if decl && child.kind() == ":" {
                    self.replace(gap, Gap::Empty);
                } else if decl && prev.kind() == ":"
                    || matches!(child.kind(), "block" | "keyframe_block_list")
                {
                    self.replace(gap, Gap::Space);
                }
            }
            if matches!(
                child.kind(),
                "block"
                    | "rule_set"
                    | "declaration"
                    | "media_statement"
                    | "keyframes_statement"
                    | "keyframe_block"
                    | "keyframe_block_list"
                    | "at_rule"
                    | "supports_statement"
                    | "scope_statement"
            ) {
                self.css(child, depth + usize::from(block));
            }
            previous = Some(child);
        }
    }

    fn html(&mut self, node: Node<'_>, depth: usize) {
        if depth > 96 {
            return;
        }
        if matches!(node.kind(), "start_tag" | "self_closing_tag") {
            let mut cursor = node.walk();
            let mut previous = None;
            for child in node.children(&mut cursor) {
                if let Some(end) = previous {
                    let gap = end..child.start_byte();
                    match child.kind() {
                        "attribute" | "/>" => self.replace(gap, Gap::Space),
                        ">" => self.replace(gap, Gap::Empty),
                        _ => {}
                    }
                }
                previous = Some(child.end_byte());
            }
            return;
        }
        let element = node.kind() == "element";
        if element
            && node
                .named_child(0)
                .and_then(|tag| tag.named_child(0))
                .is_some_and(|name| {
                    matches!(
                        &self.source[name.byte_range()],
                        "pre" | "text" | "span" | "textarea" | "label" | "button" | "code"
                    )
                })
        {
            // Attributes on the opening tag are still structural.
            if let Some(start) = node.named_child(0) {
                self.html(start, depth);
            }
            return;
        }
        let mut cursor = node.walk();
        let mixed = node
            .named_children(&mut cursor)
            .any(|child| matches!(child.kind(), "text" | "entity" | "raw_text"));
        let mut previous: Option<Node<'_>> = None;
        for child in node.named_children(&mut cursor) {
            let nested = element && child.kind() != "end_tag" && child.kind() != "start_tag";
            let indent = depth + usize::from(nested);
            if let Some(prev) = previous
                && !mixed
                && !(prev.kind() == "start_tag" && child.kind() == "end_tag")
            {
                self.replace(prev.end_byte()..child.start_byte(), Gap::Line(indent));
            }
            if matches!(child.kind(), "element" | "start_tag" | "self_closing_tag") {
                self.html(child, indent);
            }
            previous = Some(child);
        }
    }
}

pub(crate) fn format(
    kind: LanguageId,
    source: &str,
    style: Option<LanguageStyle>,
) -> CoreResult<String> {
    let tree = syntax::parse(kind, source)?;
    if let Some(issue) = tree.issues.first() {
        return Err(CoreError::InvalidInput(issue.message.clone()));
    }
    let style = style.unwrap_or_default();
    let mut layout = Layout {
        source,
        output: String::with_capacity(source.len()),
        cursor: 0,
        spaces: style.spaces,
        indent_width: usize::from(style.indent_width),
        tab_width: usize::from(style.tab_width),
        newline: if source.contains("\r\n") {
            "\r\n"
        } else {
            "\n"
        },
    };
    if kind == LanguageId::Hml {
        layout.html(tree.tree.root_node(), 0);
    } else {
        layout.css(tree.tree.root_node(), 0);
    }
    layout.output.push_str(&source[layout.cursor..]);
    if layout.output != source {
        let formatted = syntax::parse(kind, &layout.output)?;
        if !formatted.issues.is_empty()
            || !same_structure(tree.tree.root_node(), formatted.tree.root_node())
        {
            return Err(CoreError::InvalidInput(
                "Formatting would change the document structure.".into(),
            ));
        }
    }
    Ok(layout.output)
}

// Compare iteratively instead of allocating two full S-expressions.
fn same_structure(before: Node<'_>, after: Node<'_>) -> bool {
    let mut a = before.walk();
    let mut b = after.walk();
    loop {
        if a.node().kind_id() != b.node().kind_id()
            || a.node().child_count() != b.node().child_count()
        {
            return false;
        }
        if a.goto_first_child() {
            b.goto_first_child();
            continue;
        }
        while !a.goto_next_sibling() {
            if !a.goto_parent() {
                return true;
            }
            b.goto_parent();
        }
        b.goto_next_sibling();
    }
}
