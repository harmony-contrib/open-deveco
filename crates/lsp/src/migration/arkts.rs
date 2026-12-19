//! Bind calls to imports and require a positive guard on the actual control-flow path.
use super::{Call, Check};
use std::collections::HashMap;
use tree_sitter::Node;

fn text<'s>(n: Node<'_>, s: &'s str) -> &'s str {
    &s[n.byte_range()]
}
fn children(n: Node<'_>) -> impl Iterator<Item = Node<'_>> {
    (0..n.named_child_count()).filter_map(move |i| n.named_child(i as u32))
}
fn literal<'s>(n: Node<'_>, s: &'s str) -> Option<&'s str> {
    let t = text(n, s);
    if n.kind() != "string" {
        return None;
    }
    let quote = t.chars().next()?;
    t.strip_prefix(quote)?.strip_suffix(quote)
}
fn imports<'s>(root: Node<'_>, s: &'s str) -> HashMap<&'s str, (&'s str, &'s str)> {
    let mut map = HashMap::new();
    for stmt in children(root).filter(|n| n.kind() == "import_statement") {
        let Some(source) = stmt
            .child_by_field_name("source")
            .and_then(|n| literal(n, s))
            .filter(|v| v.starts_with('@'))
        else {
            continue;
        };
        let Some(clause) = children(stmt).find(|n| n.kind() == "import_clause") else {
            continue;
        };
        for child in children(clause) {
            match child.kind() {
                "identifier" => {
                    map.insert(text(child, s), (source, "default"));
                }
                "namespace_import" => {
                    if let Some(n) = child.named_child(0) {
                        map.insert(text(n, s), (source, "*"));
                    }
                }
                "named_imports" => {
                    for spec in children(child) {
                        if let Some(symbol) = spec.child_by_field_name("name") {
                            let local = spec.child_by_field_name("alias").unwrap_or(symbol);
                            map.insert(text(local, s), (source, text(symbol, s)));
                        }
                    }
                }
                _ => {}
            }
        }
    }
    map
}

fn proves(n: Node<'_>, s: &str, cap: &str, positive: bool) -> bool {
    match n.kind() {
        "parenthesized_expression" => n
            .named_child(0)
            .is_some_and(|a| proves(a, s, cap, positive)),
        "unary_expression" if text(n, s).starts_with('!') => n
            .child_by_field_name("argument")
            .or_else(|| n.named_child(0))
            .is_some_and(|a| proves(a, s, cap, !positive)),
        "binary_expression" => {
            let Some(op) = n.child_by_field_name("operator") else {
                return false;
            };
            let Some((left, right)) = n
                .child_by_field_name("left")
                .zip(n.child_by_field_name("right"))
            else {
                return false;
            };
            match text(op, s) {
                "&&" if positive => proves(left, s, cap, true) || proves(right, s, cap, true),
                "||" if !positive => proves(left, s, cap, false) || proves(right, s, cap, false),
                _ => false,
            }
        }
        "call_expression" if positive => {
            n.child_by_field_name("function")
                .is_some_and(|f| text(f, s) == "canIUse")
                && n.child_by_field_name("arguments")
                    .and_then(|args| args.named_child(0))
                    .and_then(|n| literal(n, s))
                    == Some(cap)
        }
        _ => false,
    }
}
fn guarded(mut node: Node<'_>, s: &str, cap: &str) -> bool {
    while let Some(parent) = node.parent() {
        match parent.kind() {
            "if_statement" | "ternary_expression" => {
                if let Some(condition) = parent.child_by_field_name("condition") {
                    for (branch, positive) in [("consequence", true), ("alternative", false)] {
                        if parent.child_by_field_name(branch) == Some(node)
                            && proves(condition, s, cap, positive)
                        {
                            return true;
                        }
                    }
                }
            }
            "binary_expression" if parent.child_by_field_name("right") == Some(node) => {
                if let Some(op) = parent.child_by_field_name("operator")
                    && text(op, s) == "&&"
                    && parent
                        .child_by_field_name("left")
                        .is_some_and(|left| proves(left, s, cap, true))
                {
                    return true;
                }
            }
            _ => {}
        }
        node = parent
    }
    false
}

fn statement(mut n: Node<'_>) -> Option<Node<'_>> {
    while let Some(parent) = n.parent() {
        if parent.kind() == "expression_statement" {
            return parent
                .parent()
                .filter(|p| matches!(p.kind(), "program" | "statement_block"))
                .map(|_| parent);
        }
        if !matches!(
            parent.kind(),
            "await_expression"
                | "parenthesized_expression"
                | "call_expression"
                | "member_expression"
                | "non_null_expression"
        ) {
            return None;
        }
        n = parent;
    }
    None
}

pub(super) fn inspect(check: &mut Check<'_>) {
    let s = check.source;
    if !s.contains('@') {
        return;
    }
    let mut parser = tree_sitter::Parser::new();
    if parser
        .set_language(&tree_sitter_arkts::LANGUAGE.into())
        .is_err()
    {
        return;
    }
    let Some(tree) = parser.parse(s, None) else {
        return;
    };
    let imports = imports(tree.root_node(), s);
    if imports.is_empty() {
        return;
    }
    let mut stack = vec![tree.root_node()];
    while let Some(node) = stack.pop() {
        stack.extend(children(node));
        if node.kind() != "call_expression" {
            continue;
        }
        let Some(func) = node.child_by_field_name("function") else {
            continue;
        };
        let mut base = func;
        while base.kind() == "member_expression" {
            let Some(target) = base.child_by_field_name("object") else {
                break;
            };
            base = target;
        }
        let Some(&(module, import)) = imports.get(text(base, s)) else {
            continue;
        };
        let symbol = func.child_by_field_name("property").unwrap_or(func);
        let member = if symbol == base { "" } else { text(symbol, s) };
        let resolve =
            |dirs: &[std::path::PathBuf]| check.catalog.resolve(dirs, module, import, member);

        let old = if check.env.previous.is_empty() {
            None
        } else {
            resolve(&check.env.previous)
        };
        let Some(api) = resolve(&check.env.dirs) else {
            if old.is_some() && check.env.exact {
                check.missing(text(func, s), symbol.byte_range());
            }
            continue;
        };
        let safe = api.cap.as_deref().is_some_and(|cap| guarded(node, s, cap));
        check.call(Call {
            symbol: text(func, s),
            span: symbol.byte_range(),
            statement: statement(node).map(|n| n.byte_range()),
            safe,
            api,
            old,
        });
    }
}
