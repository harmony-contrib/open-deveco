//! ArkTS/TypeScript per-syntax wrapping. The OXC formatter produces the base
//! layout (punctuation, quotes, comments, hard wrap); this pass applies the
//! persisted code-style rules shared with the settings live preview while
//! keeping unrelated constructs and other languages untouched.
use open_deveco_core::{
    CoreError, CoreResult, LanguageId,
    model::{
        ArrayWrapping, ImportWrapping, LanguageStyle, ObjectWrapping, TrailingComma,
        UnionIntersectionWrapping, VariableWrapping, WrapStrategy, render_delimited_list,
        render_union_members, render_variable_declarators,
    },
};
use oxc_allocator::Allocator;
use oxc_ast::ast::*;
use oxc_ast_visit::{
    Visit,
    walk::{
        walk_array_expression, walk_export_from_declaration, walk_export_named_declaration,
        walk_import_declaration, walk_lazy_import_declaration, walk_object_expression,
        walk_ts_interface_body, walk_ts_intersection_type, walk_ts_type_literal,
        walk_ts_union_type, walk_variable_declaration,
    },
};
use oxc_parser::Parser;
use oxc_span::{GetSpan, Span};
use std::ops::Range;
use std::path::Path;

fn range(span: Span) -> Range<usize> {
    span.start as usize..span.end as usize
}

fn leading_ws(line: &str) -> String {
    line.chars()
        .take_while(|c| matches!(c, ' ' | '\t'))
        .collect()
}

fn columns(text: &str, tab_width: usize) -> usize {
    let tab_width = tab_width.max(1);
    let mut column = 0;
    for ch in text.chars() {
        if ch == '\t' {
            column += tab_width - (column % tab_width);
        } else {
            column += 1;
        }
    }
    column
}

#[derive(Clone, Debug)]
enum NodeKind {
    Array(ArrayWrapping),
    Object(ObjectWrapping, DelimiterKind),
    Variable(VariableWrapping),
    Import(ImportWrapping),
    Union(UnionIntersectionWrapping, UnionKind),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DelimiterKind {
    Object,
    TypeLiteral,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum UnionKind {
    Union,
    Intersection,
}

#[derive(Clone)]
struct Node {
    kind: NodeKind,
    span: Range<usize>,
    items: Vec<Range<usize>>,
    /// Union/intersection nodes replace the whitespace after `=` or `:`,
    /// so flat output restores a single leading space.
    leading_space: bool,
    children: Vec<Node>,
}

impl Node {
    fn is_default(&self) -> bool {
        match &self.kind {
            NodeKind::Array(rule) => rule.is_default(),
            NodeKind::Object(rule, _) => rule.is_default(),
            NodeKind::Variable(rule) => rule.is_default(),
            NodeKind::Import(rule) => rule.is_default(),
            NodeKind::Union(rule, _) => rule.is_default(),
        }
    }
}

struct Collector<'s> {
    source: &'s str,
    nodes: Vec<Node>,
}

impl Collector<'_> {
    fn brace_group(&self, span: &Range<usize>) -> Option<Range<usize>> {
        let bytes = self.source.as_bytes();
        let mut index = span.start;
        while index < span.end && index < bytes.len() {
            match bytes[index] {
                b'\'' | b'"' | b'`' => {
                    let quote = bytes[index];
                    index += 1;
                    while index < span.end {
                        if bytes[index] == b'\\' {
                            index += 2;
                            continue;
                        }
                        if bytes[index] == quote {
                            index += 1;
                            break;
                        }
                        index += 1;
                    }
                }
                b'/' if index + 1 < bytes.len() && bytes[index + 1] == b'/' => {
                    index += 2;
                    while index < span.end && bytes[index] != b'\n' {
                        index += 1;
                    }
                }
                b'/' if index + 1 < bytes.len() && bytes[index + 1] == b'*' => {
                    index += 2;
                    while index + 1 < span.end
                        && !(bytes[index] == b'*' && bytes[index + 1] == b'/')
                    {
                        index += 1;
                    }
                    index = (index + 2).min(span.end);
                }
                b'{' => {
                    let start = index;
                    let mut depth = 0usize;
                    while index < span.end {
                        match bytes[index] {
                            b'{' => depth += 1,
                            b'}' => {
                                depth = depth.saturating_sub(1);
                                if depth == 0 {
                                    return Some(start..index + 1);
                                }
                            }
                            _ => {}
                        }
                        index += 1;
                    }
                    return None;
                }
                _ => index += 1,
            }
        }
        None
    }

    fn signature_range(&self, span: Span) -> Range<usize> {
        let mut range = range(span);
        let bytes = self.source.as_bytes();
        while range.end > range.start && matches!(bytes[range.end - 1], b';' | b',') {
            range.end -= 1;
        }
        range
    }

    fn push_brace_list(
        &mut self,
        span: Range<usize>,
        specifiers: impl Iterator<Item = Range<usize>>,
        kind: NodeKind,
    ) {
        let Some(braces) = self.brace_group(&span) else {
            return;
        };
        let items: Vec<Range<usize>> = specifiers
            .filter(|spec| spec.start >= braces.start && spec.end <= braces.end)
            .collect();
        if items.is_empty() {
            return;
        }
        self.nodes.push(Node {
            kind,
            span: braces,
            items,
            leading_space: false,
            children: Vec::new(),
        });
    }
}

impl<'a> Visit<'a> for Collector<'_> {
    fn visit_array_expression(&mut self, it: &ArrayExpression<'a>) {
        let items: Vec<Range<usize>> = it
            .elements
            .iter()
            .map(|element| range(element.span()))
            .collect();
        if !items.is_empty() {
            self.nodes.push(Node {
                kind: NodeKind::Array(ArrayWrapping::default()),
                span: range(it.span),
                items,
                leading_space: false,
                children: Vec::new(),
            });
        }
        walk_array_expression(self, it);
    }

    fn visit_object_expression(&mut self, it: &ObjectExpression<'a>) {
        let items: Vec<Range<usize>> = it
            .properties
            .iter()
            .map(|property| range(property.span()))
            .collect();
        if !items.is_empty() {
            self.nodes.push(Node {
                kind: NodeKind::Object(ObjectWrapping::default(), DelimiterKind::Object),
                span: range(it.span),
                items,
                leading_space: false,
                children: Vec::new(),
            });
        }
        walk_object_expression(self, it);
    }

    fn visit_ts_type_literal(&mut self, it: &TSTypeLiteral<'a>) {
        let items: Vec<Range<usize>> = it
            .members
            .iter()
            .map(|member| self.signature_range(member.span()))
            .collect();
        let span = range(it.span);
        if !items.is_empty()
            && self.source.as_bytes().get(span.start) == Some(&b'{')
            && self.source.as_bytes().get(span.end.saturating_sub(1)) == Some(&b'}')
        {
            self.nodes.push(Node {
                kind: NodeKind::Object(ObjectWrapping::default(), DelimiterKind::TypeLiteral),
                span,
                items,
                leading_space: false,
                children: Vec::new(),
            });
        }
        walk_ts_type_literal(self, it);
    }

    fn visit_ts_interface_body(&mut self, it: &TSInterfaceBody<'a>) {
        let items: Vec<Range<usize>> = it.body.iter().map(|member| range(member.span())).collect();
        let span = range(it.span);
        if !items.is_empty()
            && self.source.as_bytes().get(span.start) == Some(&b'{')
            && self.source.as_bytes().get(span.end.saturating_sub(1)) == Some(&b'}')
        {
            self.nodes.push(Node {
                kind: NodeKind::Object(ObjectWrapping::default(), DelimiterKind::TypeLiteral),
                span,
                items,
                leading_space: false,
                children: Vec::new(),
            });
        }
        walk_ts_interface_body(self, it);
    }

    fn visit_variable_declaration(&mut self, it: &VariableDeclaration<'a>) {
        if it.declarations.len() > 1 {
            let items: Vec<Range<usize>> = it
                .declarations
                .iter()
                .map(|declaration| range(declaration.span))
                .collect();
            self.nodes.push(Node {
                kind: NodeKind::Variable(VariableWrapping::default()),
                span: range(it.span),
                items,
                leading_space: false,
                children: Vec::new(),
            });
        }
        walk_variable_declaration(self, it);
    }

    fn visit_import_declaration(&mut self, it: &ImportDeclaration<'a>) {
        if let Some(specifiers) = &it.specifiers {
            self.push_brace_list(
                range(it.span),
                specifiers.iter().map(GetSpan::span).map(range),
                NodeKind::Import(ImportWrapping::default()),
            );
        }
        walk_import_declaration(self, it);
    }

    fn visit_lazy_import_declaration(&mut self, it: &LazyImportDeclaration<'a>) {
        if let Some(specifiers) = &it.specifiers {
            self.push_brace_list(
                range(it.span),
                specifiers.iter().map(GetSpan::span).map(range),
                NodeKind::Import(ImportWrapping::default()),
            );
        }
        walk_lazy_import_declaration(self, it);
    }

    fn visit_export_named_declaration(&mut self, it: &ExportNamedDeclaration<'a>) {
        self.push_brace_list(
            range(it.span),
            it.specifiers.iter().map(|specifier| range(specifier.span)),
            NodeKind::Import(ImportWrapping::default()),
        );
        walk_export_named_declaration(self, it);
    }

    fn visit_export_from_declaration(&mut self, it: &ExportFromDeclaration<'a>) {
        self.push_brace_list(
            range(it.span),
            it.specifiers.iter().map(|specifier| range(specifier.span)),
            NodeKind::Import(ImportWrapping::default()),
        );
        walk_export_from_declaration(self, it);
    }

    fn visit_ts_union_type(&mut self, it: &TSUnionType<'a>) {
        self.push_type_union(it.span, &it.types, UnionKind::Union);
        walk_ts_union_type(self, it);
    }

    fn visit_ts_intersection_type(&mut self, it: &TSIntersectionType<'a>) {
        self.push_type_union(it.span, &it.types, UnionKind::Intersection);
        walk_ts_intersection_type(self, it);
    }
}

impl Collector<'_> {
    fn push_type_union(&mut self, span: Span, types: &[TSType<'_>], kind: UnionKind) {
        if types.len() < 2 {
            return;
        }
        let items: Vec<Range<usize>> = types.iter().map(|ty| range(ty.span())).collect();
        let original = range(span);
        let bytes = self.source.as_bytes();
        let mut start = original.start;
        while start > 0 && bytes[start - 1].is_ascii_whitespace() {
            start -= 1;
        }
        let leading_space = start > 0 && matches!(bytes[start - 1], b'=' | b':');
        let start = if leading_space { start } else { original.start };
        self.nodes.push(Node {
            kind: NodeKind::Union(UnionIntersectionWrapping::default(), kind),
            span: start..original.end,
            items,
            leading_space,
            children: Vec::new(),
        });
    }
}

fn apply_rules(mut nodes: Vec<Node>, style: LanguageStyle) -> Vec<Node> {
    for node in &mut nodes {
        match &mut node.kind {
            NodeKind::Array(rule) => *rule = style.array_wrapping,
            NodeKind::Object(rule, _) => *rule = style.object_wrapping,
            NodeKind::Variable(rule) => *rule = style.variable_wrapping,
            NodeKind::Import(rule) => *rule = style.import_wrapping,
            NodeKind::Union(rule, _) => *rule = style.union_wrapping,
        }
    }
    nodes
}

fn build_tree(mut nodes: Vec<Node>) -> Vec<Node> {
    nodes.sort_by(|a, b| {
        a.span
            .start
            .cmp(&b.span.start)
            .then_with(|| b.span.end.cmp(&a.span.end))
    });
    let mut roots = Vec::new();
    let mut stack: Vec<Node> = Vec::new();
    for raw in nodes {
        let mut pending = Some(raw);
        while let Some(node) = pending.take() {
            match stack.last() {
                Some(parent)
                    if node.span.start >= parent.span.start
                        && node.span.end <= parent.span.end
                        && (node.span.start > parent.span.start
                            || node.span.end < parent.span.end) =>
                {
                    stack.push(node);
                }
                Some(_) => {
                    let finished = stack.pop().expect("stack is not empty");
                    match stack.last_mut() {
                        Some(parent) => parent.children.push(finished),
                        None => roots.push(finished),
                    }
                    pending = Some(node);
                }
                None => stack.push(node),
            }
        }
    }
    while let Some(node) = stack.pop() {
        match stack.last_mut() {
            Some(parent) => parent.children.push(node),
            None => roots.push(node),
        }
    }
    // Stack unwinding appends later siblings before earlier ones only across
    // levels; keep direct children in source order for deterministic edits.
    fn sort_children(nodes: &mut [Node]) {
        nodes.sort_by_key(|node| node.span.start);
        for node in nodes {
            sort_children(&mut node.children);
        }
    }
    sort_children(&mut roots);
    roots
}

struct Writer {
    out: String,
    line: String,
    tab_width: usize,
}

impl Writer {
    fn new_at(line: &str, tab_width: usize) -> Self {
        Self {
            out: String::new(),
            line: line.to_owned(),
            tab_width,
        }
    }

    fn push(&mut self, text: &str) {
        self.out.push_str(text);
        if let Some(index) = text.rfind('\n') {
            self.line.clear();
            self.line.push_str(&text[index + 1..]);
        } else {
            self.line.push_str(text);
        }
    }

    fn push_char(&mut self, ch: char) {
        let mut buffer = [0u8; 4];
        self.push(ch.encode_utf8(&mut buffer));
    }

    fn column(&self) -> usize {
        columns(&self.line, self.tab_width)
    }
}

struct Renderer<'s> {
    source: &'s str,
    style: LanguageStyle,
    comments: Vec<Range<usize>>,
    indent_unit: String,
}

impl Renderer<'_> {
    fn has_comment(&self, span: &Range<usize>) -> bool {
        self.comments
            .iter()
            .any(|comment| comment.start < span.end && comment.end > span.start)
    }

    fn strategy_mode(&self, strategy: WrapStrategy, node: &Node) -> bool {
        match strategy {
            WrapStrategy::DoNotWrap => false,
            WrapStrategy::WrapAlways => true,
            WrapStrategy::ChopDownIfLong => !self.flat_fits(node),
            WrapStrategy::WrapIfNecessary => self.source[node.span.clone()].contains('\n'),
        }
    }

    fn layout_wraps(&self, node: &Node) -> bool {
        match &node.kind {
            NodeKind::Array(rule) => match rule.strategy {
                WrapStrategy::WrapIfNecessary => self.source[node.span.clone()].contains('\n'),
                strategy => self.strategy_mode(strategy, node),
            },
            NodeKind::Object(rule, _) => self.strategy_mode(rule.strategy, node),
            NodeKind::Variable(rule) => self.strategy_mode(rule.strategy, node),
            NodeKind::Import(rule) => self.strategy_mode(rule.strategy, node),
            NodeKind::Union(rule, _) => self.strategy_mode(rule.strategy, node),
        }
    }

    fn flat_item(&self, range: &Range<usize>, children: &[Node]) -> String {
        let mut out = String::new();
        let mut cursor = range.start;
        for child in children {
            if child.span.start >= range.start && child.span.end <= range.end {
                if child.span.start > cursor {
                    out.push_str(&self.source[cursor..child.span.start]);
                }
                out.push_str(&self.flat_text(child));
                cursor = child.span.end;
            }
        }
        if cursor < range.end {
            out.push_str(&self.source[cursor..range.end]);
        }
        out
    }

    fn flat_text(&self, node: &Node) -> String {
        let items: Vec<String> = node
            .items
            .iter()
            .map(|item| self.flat_item(item, &node.children))
            .collect();
        match &node.kind {
            NodeKind::Array(_) => render_delimited_list(
                "[", "]", &items, ",", false, false, "", "", true, true, false,
            ),
            NodeKind::Object(_, delimiter) => {
                let separator = match delimiter {
                    DelimiterKind::Object => ",",
                    DelimiterKind::TypeLiteral => ";",
                };
                render_delimited_list(
                    "{",
                    "}",
                    &items,
                    separator,
                    self.style.bracket_spacing,
                    false,
                    "",
                    "",
                    true,
                    true,
                    false,
                )
            }
            NodeKind::Import(_) => render_delimited_list(
                "{",
                "}",
                &items,
                ",",
                self.style.bracket_spacing,
                false,
                "",
                "",
                true,
                true,
                false,
            ),
            NodeKind::Variable(_) => {
                let prefix = self.source[node.span.start..node.items[0].start].to_owned();
                let suffix = self.source
                    [node.items.last().expect("variable items").end..node.span.end]
                    .to_owned();
                render_variable_declarators(&prefix, &items, &suffix, false, "")
            }
            NodeKind::Union(_, kind) => {
                let operator = if *kind == UnionKind::Intersection {
                    "&"
                } else {
                    "|"
                };
                render_union_members(
                    operator,
                    &items,
                    false,
                    node.leading_space,
                    *kind == UnionKind::Intersection,
                    "",
                    None,
                )
            }
        }
    }

    fn flat_fits(&self, node: &Node) -> bool {
        let flat = self.flat_text(node);
        if flat.contains('\n') {
            return false;
        }
        let line_start = self.source[..node.span.start]
            .rfind('\n')
            .map_or(0, |index| index + 1);
        let line_end = self.source[node.span.end..]
            .find('\n')
            .map_or(self.source.len(), |index| node.span.end + index);
        let prefix = &self.source[line_start..node.span.start];
        let suffix = &self.source[node.span.end..line_end];
        let tab_width = usize::from(self.style.tab_width);
        let width =
            columns(prefix, tab_width) + columns(&flat, tab_width) + columns(suffix, tab_width);
        width <= usize::from(self.style.line_width)
    }

    fn render_original(&self, node: &Node, out: &mut Writer) {
        let mut cursor = node.span.start;
        for child in &node.children {
            if child.span.start < cursor || child.span.end > node.span.end {
                continue;
            }
            if child.span.start > cursor {
                out.push(&self.source[cursor..child.span.start]);
            }
            self.render_node(child, out);
            cursor = child.span.end;
        }
        if cursor < node.span.end {
            out.push(&self.source[cursor..node.span.end]);
        }
    }

    fn render_item(&self, range: &Range<usize>, children: &[Node], out: &mut Writer) {
        let mut cursor = range.start;
        for child in children {
            if child.span.start >= range.start && child.span.end <= range.end {
                if child.span.start > cursor {
                    out.push(&self.source[cursor..child.span.start]);
                }
                self.render_node(child, out);
                cursor = child.span.end;
            }
        }
        if cursor < range.end {
            out.push(&self.source[cursor..range.end]);
        }
    }

    fn render_node(&self, node: &Node, out: &mut Writer) {
        if node.is_default() || self.has_comment(&node.span) {
            let mut local = Writer::new_at(&out.line, self.style.tab_width.into());
            self.render_original(node, &mut local);
            out.push(&local.out);
            return;
        }
        let wraps = self.layout_wraps(node);
        let mut local = Writer::new_at(&out.line, self.style.tab_width.into());
        if wraps {
            self.render_multiline(node, &mut local);
        } else if !self.render_flat(node, &mut local) {
            local = Writer::new_at(&out.line, self.style.tab_width.into());
            self.render_multiline(node, &mut local);
        }
        out.push(&local.out);
    }

    fn render_flat(&self, node: &Node, out: &mut Writer) -> bool {
        let items = &node.items;
        match &node.kind {
            NodeKind::Array(_) => {
                if items.is_empty() {
                    out.push(&self.source[node.span.clone()]);
                    return true;
                }
                out.push("[");
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        out.push(", ");
                    }
                    self.render_item(item, &node.children, out);
                }
                out.push("]");
            }
            NodeKind::Object(_, delimiter) => {
                if items.is_empty() {
                    out.push(&self.source[node.span.clone()]);
                    return true;
                }
                let separator = match delimiter {
                    DelimiterKind::Object => ", ",
                    DelimiterKind::TypeLiteral => "; ",
                };
                let spacing = self.style.bracket_spacing;
                out.push("{");
                if spacing {
                    out.push(" ");
                }
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        out.push(separator);
                    }
                    self.render_item(item, &node.children, out);
                }
                if spacing {
                    out.push(" ");
                }
                out.push("}");
            }
            NodeKind::Import(_) => {
                if items.is_empty() {
                    out.push(&self.source[node.span.clone()]);
                    return true;
                }
                let spacing = self.style.bracket_spacing;
                out.push("{");
                if spacing {
                    out.push(" ");
                }
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        out.push(", ");
                    }
                    self.render_item(item, &node.children, out);
                }
                if spacing {
                    out.push(" ");
                }
                out.push("}");
            }
            NodeKind::Variable(_) => {
                if items.is_empty() {
                    out.push(&self.source[node.span.clone()]);
                    return true;
                }
                let prefix = &self.source[node.span.start..items[0].start];
                out.push(prefix);
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        out.push(", ");
                    }
                    self.render_item(item, &node.children, out);
                }
                let suffix = &self.source[items.last().expect("items").end..node.span.end];
                out.push(suffix);
            }
            NodeKind::Union(_, kind) => {
                if items.is_empty() {
                    out.push(&self.source[node.span.clone()]);
                    return true;
                }
                let operator = if *kind == UnionKind::Intersection {
                    "&"
                } else {
                    "|"
                };
                if node.leading_space {
                    out.push(" ");
                }
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        out.push(" ");
                        out.push(operator);
                        out.push(" ");
                    }
                    self.render_item(item, &node.children, out);
                }
            }
        }
        !out.out.contains('\n')
    }

    fn render_multiline(&self, node: &Node, out: &mut Writer) {
        let base_indent = leading_ws(&out.line);
        let start_col = out.column();
        let items = &node.items;
        if items.is_empty() {
            out.push(&self.source[node.span.clone()]);
            return;
        }
        match &node.kind {
            NodeKind::Array(rule) => {
                let (base, item_indent) = if rule.align_when_multiline {
                    (" ".repeat(start_col), " ".repeat(start_col + 1))
                } else {
                    (
                        base_indent.clone(),
                        format!("{base_indent}{}", self.indent_unit),
                    )
                };
                out.push("[");
                if rule.new_line_after_open_bracket {
                    out.push("\n");
                    out.push(&item_indent);
                }
                self.render_item(&items[0], &node.children, out);
                for item in &items[1..] {
                    out.push(",");
                    out.push("\n");
                    out.push(&item_indent);
                    self.render_item(item, &node.children, out);
                }
                let trailing = self.style.trailing_comma != TrailingComma::Remove;
                if trailing && rule.closing_bracket_on_new_line {
                    out.push(",");
                }
                if rule.closing_bracket_on_new_line {
                    out.push("\n");
                    out.push(&base);
                }
                out.push("]");
            }
            NodeKind::Object(_, delimiter) => {
                let separator = if *delimiter == DelimiterKind::TypeLiteral {
                    ";"
                } else {
                    ","
                };
                let item_indent = format!("{base_indent}{}", self.indent_unit);
                out.push("{");
                out.push("\n");
                out.push(&item_indent);
                self.render_item(&items[0], &node.children, out);
                for item in &items[1..] {
                    out.push(separator);
                    out.push("\n");
                    out.push(&item_indent);
                    self.render_item(item, &node.children, out);
                }
                let trailing = *delimiter == DelimiterKind::TypeLiteral
                    || self.style.trailing_comma != TrailingComma::Remove;
                if trailing {
                    out.push(separator);
                }
                out.push("\n");
                out.push(&base_indent);
                out.push("}");
            }
            NodeKind::Import(_) => {
                let item_indent = format!("{base_indent}{}", self.indent_unit);
                out.push("{");
                out.push("\n");
                out.push(&item_indent);
                self.render_item(&items[0], &node.children, out);
                for item in &items[1..] {
                    out.push(",");
                    out.push("\n");
                    out.push(&item_indent);
                    self.render_item(item, &node.children, out);
                }
                let trailing = self.style.trailing_comma != TrailingComma::Remove;
                if trailing {
                    out.push(",");
                }
                out.push("\n");
                out.push(&base_indent);
                out.push("}");
            }
            NodeKind::Variable(_) => {
                let prefix = &self.source[node.span.start..items[0].start];
                let suffix = &self.source[items.last().expect("items").end..node.span.end];
                let continuation = format!("{base_indent}{}", self.indent_unit);
                out.push(prefix);
                self.render_item(&items[0], &node.children, out);
                for item in &items[1..] {
                    out.push(",");
                    out.push("\n");
                    out.push(&continuation);
                    self.render_item(item, &node.children, out);
                }
                out.push(suffix);
            }
            NodeKind::Union(rule, kind) => {
                let intersection = *kind == UnionKind::Intersection;
                let operator = if intersection { "&" } else { "|" };
                let item_indent = format!("{base_indent}{}", self.indent_unit);
                let first_col = start_col + usize::from(node.leading_space);
                let aligned = rule.align_when_multiline.then(|| " ".repeat(first_col));
                if let Some(aligned) = aligned.as_deref() {
                    if node.leading_space {
                        out.push(" ");
                    }
                    self.render_item(&items[0], &node.children, out);
                    if intersection {
                        for item in &items[1..] {
                            out.push_char(' ');
                            out.push(operator);
                            out.push_char('\n');
                            out.push(aligned);
                            self.render_item(item, &node.children, out);
                        }
                    } else {
                        for item in &items[1..] {
                            out.push_char('\n');
                            out.push(aligned);
                            out.push(operator);
                            out.push_char(' ');
                            self.render_item(item, &node.children, out);
                        }
                    }
                } else if intersection {
                    if node.leading_space {
                        out.push(" ");
                    }
                    self.render_item(&items[0], &node.children, out);
                    for item in &items[1..] {
                        out.push_char(' ');
                        out.push(operator);
                        out.push_char('\n');
                        out.push(&item_indent);
                        self.render_item(item, &node.children, out);
                    }
                } else {
                    for item in items {
                        out.push_char('\n');
                        out.push(&item_indent);
                        out.push(operator);
                        out.push_char(' ');
                        self.render_item(item, &node.children, out);
                    }
                }
            }
        }
    }
}

pub(crate) fn apply_wrapping(
    path: &Path,
    language: LanguageId,
    text: &str,
    style: LanguageStyle,
) -> CoreResult<String> {
    if !matches!(language, LanguageId::ArkTs | LanguageId::TypeScript) {
        return Ok(text.to_owned());
    }
    if style.array_wrapping.is_default()
        && style.object_wrapping.is_default()
        && style.variable_wrapping.is_default()
        && style.import_wrapping.is_default()
        && style.union_wrapping.is_default()
    {
        return Ok(text.to_owned());
    }
    let arena = Allocator::default();
    let parsed = Parser::new(&arena, text, super::source_type(path, language)).parse();
    if !parsed.diagnostics.is_empty() {
        return Ok(text.to_owned());
    }
    let comments = parsed
        .program
        .comments
        .iter()
        .map(|comment| range(comment.span))
        .collect::<Vec<_>>();
    let mut collector = Collector {
        source: text,
        nodes: Vec::new(),
    };
    collector.visit_program(&parsed.program);
    let nodes = build_tree(apply_rules(collector.nodes, style));
    if nodes.is_empty() {
        return Ok(text.to_owned());
    }
    let renderer = Renderer {
        source: text,
        style,
        comments,
        // OXC emits spaces; format_with_style converts leading indentation
        // to tabs afterwards when the resolved style asks for tabs.
        indent_unit: " ".repeat(style.indent_width.into()),
    };
    let mut writer = Writer::new_at("", style.tab_width.into());
    let mut cursor = 0;
    for node in &nodes {
        if node.span.start < cursor
            || node.span.end > text.len()
            || node.span.start >= node.span.end
        {
            continue;
        }
        if node.span.start > cursor {
            writer.push(&text[cursor..node.span.start]);
        }
        renderer.render_node(node, &mut writer);
        cursor = node.span.end;
    }
    if cursor < text.len() {
        writer.push(&text[cursor..]);
    }
    // Re-parse to guarantee the layout pass never corrupts tokens or comments.
    let check = Parser::new(&arena, &writer.out, super::source_type(path, language)).parse();
    if !check.diagnostics.is_empty() {
        return Err(CoreError::Internal(
            "wrapping pass produced invalid source".into(),
        ));
    }
    Ok(writer.out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_deveco_core::model::{
        ArrayWrapping, ImportWrapping, ObjectWrapping, UnionIntersectionWrapping, VariableWrapping,
        WrapStrategy,
    };

    fn format(language: LanguageId, source: &str, style: LanguageStyle) -> String {
        let path = match language {
            LanguageId::ArkTs => Path::new("Sample.ets"),
            _ => Path::new("sample.ts"),
        };
        super::super::format_styled(path, language, source, style).unwrap()
    }

    #[test]
    fn wrapping_strategies_differ_at_the_same_column_width() {
        let base = LanguageStyle {
            line_width: 100,
            ..Default::default()
        };
        let source = "const values = [1, 2, 3, 4];\n";
        let do_not_wrap = LanguageStyle {
            array_wrapping: ArrayWrapping {
                strategy: WrapStrategy::DoNotWrap,
                ..Default::default()
            },
            ..base
        };
        let wrap_always = LanguageStyle {
            array_wrapping: ArrayWrapping {
                strategy: WrapStrategy::WrapAlways,
                ..Default::default()
            },
            ..base
        };
        let flat = format(LanguageId::ArkTs, source, do_not_wrap);
        assert!(flat.contains("const values = [1, 2, 3, 4];"), "{flat}");
        let wrapped = format(LanguageId::ArkTs, source, wrap_always);
        assert!(
            wrapped.contains("const values = [\n  1,\n  2,\n  3,\n  4,\n];"),
            "{wrapped}"
        );
        assert_ne!(flat, wrapped);
    }

    #[test]
    fn array_bracket_and_alignment_options_are_independent() {
        let style = LanguageStyle {
            array_wrapping: ArrayWrapping {
                strategy: WrapStrategy::WrapAlways,
                new_line_after_open_bracket: false,
                closing_bracket_on_new_line: false,
                align_when_multiline: false,
            },
            ..Default::default()
        };
        let output = format(LanguageId::TypeScript, "const a = [1, 2];\n", style);
        assert_eq!(output, "const a = [1,\n  2];\n");
        let aligned = LanguageStyle {
            array_wrapping: ArrayWrapping {
                strategy: WrapStrategy::WrapAlways,
                new_line_after_open_bracket: true,
                closing_bracket_on_new_line: true,
                align_when_multiline: true,
            },
            ..Default::default()
        };
        let output = format(LanguageId::TypeScript, "const a = [1, 2];\n", aligned);
        assert_eq!(
            output,
            "const a = [\n           1,\n           2,\n          ];\n"
        );
    }

    #[test]
    fn object_variable_import_and_type_rules_do_not_change_each_other() {
        let source = concat!(
            "import { alpha, beta } from './mod';\n",
            "let first = 1, second = 2;\n",
            "const config = { a: 1, b: 2 };\n",
            "type Value = Alpha | Beta | Gamma;\n",
            "type Both = Alpha & Beta & Gamma;\n",
        );
        let object_style = LanguageStyle {
            object_wrapping: ObjectWrapping {
                strategy: WrapStrategy::WrapAlways,
            },
            ..Default::default()
        };
        let output = format(LanguageId::ArkTs, source, object_style);
        assert!(
            output.contains("import { alpha, beta } from './mod';"),
            "{output}"
        );
        assert!(output.contains("let first = 1,\n  second = 2;"), "{output}");
        assert!(
            output.contains("const config = {\n  a: 1,\n  b: 2,\n};"),
            "{output}"
        );
        assert!(
            output.contains("type Value = Alpha | Beta | Gamma;"),
            "{output}"
        );
        assert!(
            output.contains("type Both = Alpha & Beta & Gamma;"),
            "{output}"
        );

        let import_style = LanguageStyle {
            import_wrapping: ImportWrapping {
                strategy: WrapStrategy::WrapAlways,
            },
            ..Default::default()
        };
        let output = format(LanguageId::ArkTs, source, import_style);
        assert!(
            output.contains("import {\n  alpha,\n  beta,\n} from './mod';"),
            "{output}"
        );
        assert!(
            output.contains("const config = { a: 1, b: 2 };"),
            "{output}"
        );

        let variable_style = LanguageStyle {
            variable_wrapping: VariableWrapping {
                strategy: WrapStrategy::DoNotWrap,
            },
            ..Default::default()
        };
        let output = format(LanguageId::ArkTs, source, variable_style);
        assert!(output.contains("let first = 1, second = 2;"), "{output}");

        let union_style = LanguageStyle {
            union_wrapping: UnionIntersectionWrapping {
                strategy: WrapStrategy::WrapAlways,
                align_when_multiline: false,
            },
            ..Default::default()
        };
        let output = format(LanguageId::ArkTs, source, union_style);
        assert!(
            output.contains("type Value =\n  | Alpha\n  | Beta\n  | Gamma;"),
            "{output}"
        );
        assert!(
            output.contains("type Both = Alpha &\n  Beta &\n  Gamma;"),
            "{output}"
        );
        assert!(
            output.contains("const config = { a: 1, b: 2 };"),
            "{output}"
        );
    }

    #[test]
    fn union_alignment_and_chop_down_respect_the_hard_wrap_column() {
        let narrow = LanguageStyle {
            line_width: 40,
            ..Default::default()
        };
        let output = format(
            LanguageId::ArkTs,
            "const values = ['alpha', 'beta', 'gamma', 'delta', 'epsilon'];\n",
            LanguageStyle {
                line_width: 40,
                array_wrapping: ArrayWrapping {
                    strategy: WrapStrategy::ChopDownIfLong,
                    ..Default::default()
                },
                ..Default::default()
            },
        );
        assert!(output.contains("const values = [\n  'alpha',"), "{output}");

        let wide = LanguageStyle {
            line_width: 100,
            ..narrow
        };
        let output = format(
            LanguageId::ArkTs,
            "const values = [1, 2, 3];\n",
            LanguageStyle {
                array_wrapping: ArrayWrapping {
                    strategy: WrapStrategy::ChopDownIfLong,
                    ..Default::default()
                },
                ..wide
            },
        );
        assert!(output.contains("const values = [1, 2, 3];"), "{output}");

        let aligned = LanguageStyle {
            union_wrapping: UnionIntersectionWrapping {
                strategy: WrapStrategy::WrapAlways,
                align_when_multiline: true,
            },
            ..Default::default()
        };
        let output = format(LanguageId::ArkTs, "type Value = Alpha | Beta;\n", aligned);
        assert!(
            output.contains("type Value = Alpha\n             | Beta;"),
            "{output}"
        );
    }

    #[test]
    fn wrapping_keeps_other_languages_and_json5_unchanged() {
        let style = LanguageStyle {
            array_wrapping: ArrayWrapping {
                strategy: WrapStrategy::WrapAlways,
                ..Default::default()
            },
            object_wrapping: ObjectWrapping {
                strategy: WrapStrategy::WrapAlways,
            },
            import_wrapping: ImportWrapping {
                strategy: WrapStrategy::WrapAlways,
            },
            ..Default::default()
        };
        let json5 = super::super::format_styled(
            Path::new("settings.json5"),
            LanguageId::Json5,
            "{ values: [1, 2] }",
            style,
        )
        .unwrap();
        assert!(!json5.contains("values: [\n"), "{json5}");
        let tsx = super::super::format_styled(
            Path::new("view.tsx"),
            LanguageId::TypeScript,
            "const view = <View values={[1, 2]} />;\n",
            style,
        )
        .unwrap();
        assert!(tsx.contains("<View"), "{tsx}");
    }

    #[test]
    fn preview_and_formatter_parity_for_wrapping_constructs() {
        let style = LanguageStyle {
            array_wrapping: ArrayWrapping {
                strategy: WrapStrategy::WrapAlways,
                ..Default::default()
            },
            object_wrapping: ObjectWrapping {
                strategy: WrapStrategy::WrapAlways,
            },
            variable_wrapping: VariableWrapping {
                strategy: WrapStrategy::ChopDownIfLong,
            },
            import_wrapping: ImportWrapping {
                strategy: WrapStrategy::WrapAlways,
            },
            union_wrapping: UnionIntersectionWrapping {
                strategy: WrapStrategy::WrapAlways,
                align_when_multiline: false,
            },
            ..Default::default()
        };
        let source = concat!(
            "import { alpha, beta } from './mod';\n",
            "type Value = Alpha | Beta | Gamma;\n",
            "type Both = Alpha & Beta & Gamma;\n",
            "let first = 1, second = 2;\n",
            "const config = { a: 1, b: 2 };\n",
            "const values = [1, 2];\n",
        );
        let formatted = format(LanguageId::ArkTs, source, style);
        assert!(
            formatted.contains("import {\n  alpha,\n  beta,\n} from './mod';"),
            "{formatted}"
        );
        assert!(
            formatted.contains("type Value =\n  | Alpha\n  | Beta\n  | Gamma;"),
            "{formatted}"
        );
        assert!(
            formatted.contains("type Both = Alpha &\n  Beta &\n  Gamma;"),
            "{formatted}"
        );
        assert!(
            formatted.contains("let first = 1, second = 2;"),
            "{formatted}"
        );
        assert!(
            formatted.contains("const config = {\n  a: 1,\n  b: 2,\n};"),
            "{formatted}"
        );
        assert!(
            formatted.contains("const values = [\n  1,\n  2,\n];"),
            "{formatted}"
        );
        // The same rule bundle drives the shared preview sample.
        let preview = open_deveco_core::model::code_style_preview(LanguageId::ArkTs, style);
        assert!(
            preview.contains("import {\n  zeta,\n} from './zeta';"),
            "{preview}"
        );
        assert!(
            preview.contains("import {\n  alpha,\n} from './alpha';"),
            "{preview}"
        );
        assert!(preview.contains("type Result =\n  |"), "{preview}");
        assert!(
            preview.contains("type Combined = Configuration &"),
            "{preview}"
        );
        assert!(preview.contains("const config = {\n    name:"), "{preview}");
        assert!(preview.contains("return [\n    { name:"), "{preview}");
    }
}
