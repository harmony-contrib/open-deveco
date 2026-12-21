//! Tree-sitter uses UTF-8 offsets. Mask HML interpolations byte-for-byte before
//! parsing: a comparison, quote or ternary in {{...}} is not HTML markup.
use super::*;
use open_deveco_core::{CoreError, CoreResult, Diagnostic, DiagnosticSeverity};
use std::{borrow::Cow, collections::BTreeSet};
use tree_sitter::{Node, Tree};

#[derive(Debug)]
pub(super) struct Issue {
    span: Range<usize>,
    code: &'static str,
    pub message: String,
}

pub(super) struct Syntax {
    pub tree: Tree,
    pub bindings: Vec<Range<usize>>,
    pub issues: Vec<Issue>,
}

pub(super) fn walk(node: Node<'_>, mut visit: impl FnMut(Node<'_>)) {
    let mut cursor = node.walk();
    loop {
        visit(cursor.node());
        if cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return;
            }
        }
    }
}

fn expression_end(source: &[u8], mut at: usize) -> Option<usize> {
    let mut depth = 0;
    let mut quote = None;
    while let Some(&b) = source.get(at) {
        if let Some(q) = quote {
            if b == b'\\' {
                at += 1;
            } else if b == q {
                quote = None;
            }
        } else {
            match b {
                b'\'' | b'"' | 96 => quote = Some(b),
                b'{' => depth += 1,
                b'}' if depth > 0 => depth -= 1,
                b'}' if source.get(at + 1) == Some(&b'}') => return Some(at + 2),
                _ => {}
            }
        }
        at += 1;
    }
    None
}

fn masked<'a>(
    text: &'a str,
    ranges: &mut Vec<Range<usize>>,
    issues: &mut Vec<Issue>,
) -> Cow<'a, str> {
    if !text.contains("{{") {
        return Cow::Borrowed(text);
    }
    let bytes = text.as_bytes();
    let mut output = bytes.to_vec();
    let mut at = 0;
    while at + 1 < bytes.len() {
        if bytes[at..].starts_with(b"<!--") {
            let Some(end) = text[at + 4..].find("-->") else {
                break;
            };
            at += end + 7;
        } else if bytes[at..].starts_with(b"{{") {
            let end = expression_end(bytes, at + 2);
            if issues.len() < 64
                && (end.is_none() || end.is_some_and(|end| text[at + 2..end - 2].trim().is_empty()))
            {
                issues.push(Issue {
                    span: at..at + 2,
                    code: "hml.binding",
                    message: if end.is_none() {
                        "Unclosed HML binding; expected }}."
                    } else {
                        "Expected an expression inside {{ }}."
                    }
                    .into(),
                });
            }
            let end = end.unwrap_or(text.len());
            for byte in &mut output[at..end] {
                if !matches!(*byte, b'\n' | b'\r') {
                    *byte = b'x';
                }
            }
            ranges.push(at..end);
            at = end;
        } else {
            at += 1;
        }
    }
    // Each replacement spans two ASCII delimiters or extends to end of input.
    Cow::Owned(String::from_utf8(output).expect("masked binding remains UTF-8"))
}

fn inspect_html(node: Node<'_>, text: &str, issues: &mut Vec<Issue>) {
    match node.kind() {
        "element" => {
            let Some(start) = node.named_child(0).filter(|n| n.kind() == "start_tag") else {
                return;
            };
            if node
                .child(node.child_count().saturating_sub(1))
                .is_some_and(|n| n.kind() == "end_tag")
            {
                return;
            }
            let Some(tag) = start.named_child(0) else {
                return;
            };
            let name = &text[tag.byte_range()];
            if !matches!(
                name,
                "input"
                    | "img"
                    | "link"
                    | "meta"
                    | "br"
                    | "hr"
                    | "source"
                    | "wbr"
                    | "area"
                    | "embed"
                    | "param"
                    | "track"
            ) {
                issues.push(Issue {
                    span: tag.byte_range(),
                    code: "hml.unclosed-tag",
                    message: format!("Missing closing tag </{name}>."),
                });
            }
        }
        "erroneous_end_tag" => issues.push(Issue {
            span: node.byte_range(),
            code: "hml.unexpected-end-tag",
            message: "Closing tag does not match the open element.".into(),
        }),
        "start_tag" | "self_closing_tag" => {
            let mut seen = BTreeSet::new();
            let mut cursor = node.walk();
            for child in node
                .named_children(&mut cursor)
                .filter(|n| n.kind() == "attribute")
            {
                if issues.len() >= 64 {
                    break;
                }
                let Some(name) = child.named_child(0) else {
                    continue;
                };
                let value = &text[name.byte_range()];
                if !seen.insert(value) {
                    issues.push(Issue {
                        span: name.byte_range(),
                        code: "hml.duplicate-attribute",
                        message: format!("Duplicate HML attribute '{value}'."),
                    });
                }
            }
        }
        _ => {}
    }
}

// A recovered CSS declaration can have an empty value without a visible
// ERROR or MISSING node. Check only its own tokens, never text in a selector,
// a comment, or the following declaration. Custom properties permit blanks.
fn inspect_declaration(node: Node<'_>, text: &str, issues: &mut Vec<Issue>) {
    let mut cursor = node.walk();
    let mut property = None;
    for child in node.named_children(&mut cursor) {
        match child.kind() {
            "property_name" => property = Some(child.byte_range()),
            "important" | "comment" | "js_comment" => {}
            _ if child.is_missing() || text[child.byte_range()].trim().is_empty() => {}
            _ => return,
        }
    }
    if let Some(span) = property
        && !text[span.clone()].starts_with("--")
    {
        issues.push(Issue {
            message: format!("Missing value for CSS property '{}'.", &text[span.clone()]),
            code: "css.syntax",
            span,
        });
    }
}

pub(super) fn parse(kind: LanguageId, text: &str) -> CoreResult<Syntax> {
    let mut bindings = vec![];
    let mut issues = vec![];
    let source = if kind == LanguageId::Hml {
        masked(text, &mut bindings, &mut issues)
    } else {
        Cow::Borrowed(text)
    };
    let tree =
        crate::selection::parse(kind, &source)?.ok_or(CoreError::UnsupportedFormatting(kind))?;
    let html = kind == LanguageId::Hml;
    walk(tree.root_node(), |node| {
        if issues.len() >= 64 {
            return;
        }
        if node.is_error() || node.is_missing() {
            let message = if node.is_missing() {
                format!("Missing '{}'.", node.kind())
            } else if html {
                "Malformed HML markup.".into()
            } else {
                "Invalid CSS rule or declaration.".into()
            };
            issues.push(Issue {
                span: node.byte_range(),
                code: if html { "hml.syntax" } else { "css.syntax" },
                message,
            });
        } else if html {
            inspect_html(node, text, &mut issues);
        } else if node.kind() == "declaration" {
            inspect_declaration(node, text, &mut issues);
        }
    });
    issues.sort_by_key(|issue| issue.span.start);
    issues.truncate(64);
    Ok(Syntax {
        tree,
        bindings,
        issues,
    })
}

pub(crate) fn diagnostics(file: &Path, kind: LanguageId, text: &str) -> Vec<Diagnostic> {
    let issues = match parse(kind, text) {
        Ok(snapshot) => snapshot.issues,
        Err(e) => vec![Issue {
            span: 0..0,
            code: "lite.parser",
            message: e.to_string(),
        }],
    };
    issues
        .into_iter()
        .map(|issue| {
            let range = range_of(text, &issue.span);
            Diagnostic {
                file: file.into(),
                line: range.start.line + 1,
                column: range.start.column + 1,
                severity: DiagnosticSeverity::Error,
                range: Some(range),
                code: Some(issue.code.into()),
                message: issue.message,
            }
        })
        .collect()
}

pub(super) fn at(root: Node<'_>, offset: usize) -> Option<Node<'_>> {
    let node = root.descendant_for_byte_range(offset, offset + 1);
    if let Some(class) = node
        .and_then(|n| n.parent())
        .filter(|p| p.kind() == "class_name")
    {
        return Some(class);
    }
    if node.is_some_and(|n| n.is_named() && n.child_count() == 0) {
        return node;
    }
    if offset > 0
        && let Some(prev) = root.descendant_for_byte_range(offset - 1, offset)
        && prev.is_named()
        && prev.child_count() == 0
        && prev.end_byte() == offset
    {
        return Some(prev);
    }
    node
}
