//! Postfix completion for ArkTS / TypeScript expressions.
//!
//! The receiver before `.abbreviation` is rewritten in place. Built-in
//! templates mirror DevEco Studio; user templates may override or extend them.
use open_deveco_core::{
    CompletionItem, CompletionKind, PostfixExpansion, PostfixTemplate, TextPosition, TextRange,
};
use std::path::Path;

use crate::templates::expand_template;
use crate::text::{offset_at, range_of};

/// Built-in postfix templates: (abbreviation, description, body).
pub const BUILTIN_POSTFIX: &[(&str, &str, &str)] = &[
    ("if", "if ($EXPR$) { ... }", "if ($EXPR$) {\n  ${1}\n}"),
    (
        "else",
        "if ($EXPR$) { ... } else { ... }",
        "if ($EXPR$) {\n  ${1}\n} else {\n  ${2}\n}",
    ),
    (
        "for",
        "for ($EXPR$.length) { ... }",
        "for (let ${1:i} = 0; ${1:i} < $EXPR$.length; ${1:i}++) {\n  ${2}\n}",
    ),
    (
        "fori",
        "indexed for loop",
        "for (let ${1:i} = 0; ${1:i} < $EXPR$.length; ${1:i}++) {\n  ${2}\n}",
    ),
    (
        "forof",
        "for (const item of $EXPR$) { ... }",
        "for (const ${1:item} of $EXPR$) {\n  ${2}\n}",
    ),
    ("log", "console.log($EXPR$)", "console.log($EXPR$)$END$"),
    ("var", "let declaration", "let ${1:name} = $EXPR$;"),
    ("let", "let declaration", "let ${1:name} = $EXPR$;"),
    ("const", "const declaration", "const ${1:name} = $EXPR$;"),
    ("return", "return $EXPR$", "return $EXPR$;"),
    ("await", "await $EXPR$", "await $EXPR$"),
    ("not", "negate expression", "!$EXPR$"),
    ("null", "compare with null", "$EXPR$ === null"),
    ("nn", "compare not null", "$EXPR$ !== null"),
];

/// All available postfix templates including enabled custom entries.
pub fn postfix_templates(custom: &[PostfixTemplate]) -> Vec<PostfixTemplate> {
    let mut items: Vec<PostfixTemplate> = BUILTIN_POSTFIX
        .iter()
        .map(|(abbr, desc, body)| PostfixTemplate {
            abbreviation: (*abbr).into(),
            description: (*desc).into(),
            template: (*body).into(),
            enabled: true,
        })
        .collect();
    for item in custom {
        if !item.enabled
            || item.abbreviation.is_empty()
            || item
                .abbreviation
                .chars()
                .any(|c| !(c.is_alphanumeric() || c == '_' || c == '$'))
        {
            continue;
        }
        let template = if item.template.contains("$EXPR$") {
            item.template.clone()
        } else {
            format!("{}$END$", item.template)
        };
        let entry = PostfixTemplate {
            abbreviation: item.abbreviation.clone(),
            description: item.description.clone(),
            template,
            enabled: true,
        };
        if let Some(existing) = items
            .iter_mut()
            .find(|t| t.abbreviation == entry.abbreviation)
        {
            *existing = entry;
        } else {
            items.push(entry);
        }
    }
    items
}

fn is_ident_start(ch: char) -> bool {
    ch.is_alphabetic() || ch == '_' || ch == '$'
}

fn is_ident_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_' || ch == '$'
}

fn escape_expr(expr: &str) -> String {
    expr.replace('$', "$$")
}

/// Expand a postfix template body with a receiver expression.
pub fn render_postfix_body(body: &str, receiver: &str) -> String {
    let escaped = escape_expr(receiver);
    body.replace("$EXPR$", &escaped)
}

fn receiver_start(content: &str, dot: usize) -> Option<usize> {
    let chars: Vec<(usize, char)> = content[..dot.min(content.len())].char_indices().collect();
    let mut idx = chars.len();
    let mut start = dot;
    let mut consumed = false;
    loop {
        // Skip whitespace before the operator.
        while idx > 0 && chars[idx - 1].1.is_whitespace() {
            idx -= 1;
        }
        if idx == 0 {
            break;
        }
        match chars[idx - 1].1 {
            ')' | ']' => {
                let close = chars[idx - 1].1;
                let open = if close == ')' { '(' } else { '[' };
                let mut depth = 0i32;
                let mut found = None;
                let mut k = idx;
                while k > 0 {
                    k -= 1;
                    match chars[k].1 {
                        c if c == close => depth += 1,
                        c if c == open => {
                            depth -= 1;
                            if depth == 0 {
                                found = Some(k);
                                break;
                            }
                        }
                        _ => {}
                    }
                }
                let k = found?;
                idx = k;
                start = chars[k].0;
                consumed = true;
                // A call/index result may have a callee identifier or member
                // access before it; continue without requiring a dot.
                continue;
            }
            ch if is_ident_char(ch) => {
                let mut k = idx;
                while k > 0 && is_ident_char(chars[k - 1].1) {
                    k -= 1;
                }
                if k == idx {
                    break;
                }
                idx = k;
                start = chars[k].0;
                consumed = true;
            }
            '\'' | '"' | '`' => {
                let quote = chars[idx - 1].1;
                let mut k = idx - 1;
                let mut found = None;
                while k > 0 {
                    k -= 1;
                    if chars[k].1 == quote {
                        let mut backslashes = 0;
                        let mut j = k;
                        while j > 0 && chars[j - 1].1 == '\\' {
                            backslashes += 1;
                            j -= 1;
                        }
                        if backslashes % 2 == 0 {
                            found = Some(k);
                            break;
                        }
                    }
                }
                let k = found?;
                start = chars[k].0;
                break;
            }
            _ => break,
        }
        // Continue only across a member-access dot (and optional chaining).
        if idx > 0 && chars[idx - 1].1 == '.' {
            if idx >= 2 && chars[idx - 2].1 == '?' {
                idx -= 2;
            } else {
                idx -= 1;
            }
            continue;
        }
        break;
    }
    (consumed && start < dot).then_some(start)
}

fn abbreviation_at(content: &str, offset: usize) -> Option<(usize, String)> {
    let bytes = content.as_bytes();
    let mut start = offset;
    while start > 0 {
        let ch = content[..start].chars().next_back()?;
        if is_ident_char(ch) {
            start -= ch.len_utf8();
        } else {
            break;
        }
    }
    if start == 0 || start >= offset || bytes[start - 1] != b'.' {
        return None;
    }
    let abbreviation = &content[start..offset];
    if abbreviation.is_empty() || !abbreviation.chars().next().is_some_and(is_ident_start) {
        return None;
    }
    Some((start - 1, abbreviation.to_owned()))
}

pub(crate) fn extract_target(
    content: &str,
    pos: TextPosition,
) -> Option<(usize, String, usize, String)> {
    let offset = offset_at(content, pos);
    let (dot, abbreviation) = abbreviation_at(content, offset)?;
    let start = receiver_start(content, dot)?;
    let receiver = content[start..dot].trim_end();
    (!receiver.is_empty()).then(|| (dot, abbreviation, start, receiver.to_owned()))
}

/// Expand the postfix abbreviation ending at `pos`.
pub fn expand(
    content: &str,
    pos: TextPosition,
    custom: &[PostfixTemplate],
) -> Option<PostfixExpansion> {
    let offset = offset_at(content, pos);
    let (dot, abbreviation) = abbreviation_at(content, offset)?;
    let start = receiver_start(content, dot)?;
    let receiver = content[start..dot].trim_end();
    if receiver.is_empty() {
        return None;
    }
    let templates = postfix_templates(custom);
    let template = templates
        .into_iter()
        .find(|t| t.enabled && t.abbreviation == abbreviation)?;
    let raw = render_postfix_body(&template.template, receiver);
    let expanded = expand_template(&raw, &Default::default());
    Some(PostfixExpansion {
        range: range_of(content, &(start..offset)),
        expanded,
    })
}

/// Completion candidates for a postfix receiver while typing `expr.`.
pub fn completion_items(
    content: &str,
    pos: TextPosition,
    custom: &[PostfixTemplate],
) -> Vec<CompletionItem> {
    let offset = offset_at(content, pos);
    let prefix = {
        let mut start = offset;
        while start > 0 {
            let ch = content[..start].chars().next_back().unwrap_or(' ');
            if is_ident_char(ch) {
                start -= ch.len_utf8();
            } else {
                break;
            }
        }
        if start == 0 || content.as_bytes().get(start - 1) != Some(&b'.') {
            return Vec::new();
        }
        content[start..offset].to_owned()
    };
    let Some(dot) = offset.checked_sub(prefix.len() + 1) else {
        return Vec::new();
    };
    let Some(start) = receiver_start(content, dot) else {
        return Vec::new();
    };
    let receiver = content[start..dot].trim_end();
    if receiver.is_empty() {
        return Vec::new();
    }
    let range = range_of(content, &(start..offset));
    postfix_templates(custom)
        .into_iter()
        .filter(|t| t.enabled && t.abbreviation.starts_with(&prefix))
        .map(|template| CompletionItem {
            label: template.abbreviation.clone(),
            kind: CompletionKind::Snippet,
            detail: Some("Postfix Template".into()),
            documentation: Some(template.description.clone()),
            insert_text: Some(render_postfix_body(&template.template, receiver)),
            range: Some(range),
            filter_text: Some(template.abbreviation.clone()),
            sort_text: Some(format!("0{}", template.abbreviation)),
            additional_text_edits: Vec::new(),
            resolve_id: None,
        })
        .collect()
}

/// Alias for `expand` kept for callers that name the operation explicitly.
pub fn expand_postfix(
    content: &str,
    pos: TextPosition,
    custom: &[PostfixTemplate],
) -> Option<PostfixExpansion> {
    expand(content, pos, custom)
}

/// Alias for `completion_items` for explicit postfix completion callers.
pub fn postfix_completions(
    content: &str,
    pos: TextPosition,
    custom: &[PostfixTemplate],
) -> Vec<CompletionItem> {
    completion_items(content, pos, custom)
}

/// Whether the current position is inside an ArkTS/TypeScript script.
pub fn applies(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|e| e.to_str()),
        Some("ets" | "ts" | "mts" | "cts" | "tsx" | "js" | "jsx" | "mjs" | "cjs")
    )
}

/// Default receiver placeholder used by tests and custom templates.
pub fn receiver_text(content: &str, range: TextRange) -> Option<String> {
    let bytes = TextRange::byte_ranges(content, [range]).ok()?;
    Some(content[bytes[0].clone()].to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn expand_at(content: &str, line: u32, column: u32) -> Option<PostfixExpansion> {
        expand(content, TextPosition { line, column }, &[])
    }

    fn expanded_text(content: &str) -> String {
        let line = content.lines().last().unwrap_or_default();
        expand_at(content, 0, line.encode_utf16().count() as u32)
            .map(|e| e.expanded.text)
            .unwrap_or_default()
    }

    #[test]
    fn forof_expands_items_into_a_for_of_loop() {
        let out = expanded_text("items.forof");
        assert_eq!(out, "for (const item of items) {\n  \n}");
    }

    #[test]
    fn all_builtin_abbreviations_expand_and_preserve_receivers() {
        for (abbr, _, _) in BUILTIN_POSTFIX {
            let source = format!("data.{abbr}");
            let expansion = expand_at(&source, 0, source.encode_utf16().count() as u32)
                .unwrap_or_else(|| panic!("missing postfix .{abbr}"));
            assert!(
                expansion.expanded.text.contains("data") || *abbr == "await",
                "{abbr}: {}",
                expansion.expanded.text
            );
            assert_eq!(expansion.range.start.column, 0);
            assert_eq!(
                expansion.range.end.column,
                source.encode_utf16().count() as u32
            );
        }
        assert!(expanded_text("flag.if").starts_with("if (flag) {"));
        assert!(expanded_text("value.log").starts_with("console.log(value)"));
        assert_eq!(expanded_text("maybe.null"), "maybe === null");
        assert_eq!(expanded_text("maybe.nn"), "maybe !== null");
        assert_eq!(expanded_text("task.await"), "await task");
        assert!(expanded_text("ok.not").starts_with("!ok"));
        assert!(expanded_text("x.return").starts_with("return x"));
        assert!(expanded_text("x.const").starts_with("const name = x"));
    }

    #[test]
    fn receiver_supports_member_and_call_chains() {
        let source = "getUser().profile.name.if";
        let expansion = expand_at(source, 0, source.encode_utf16().count() as u32).unwrap();
        assert!(
            expansion
                .expanded
                .text
                .starts_with("if (getUser().profile.name) {")
        );
        let source = "arr[0].log";
        let expansion = expand_at(source, 0, source.encode_utf16().count() as u32).unwrap();
        assert!(expansion.expanded.text.starts_with("console.log(arr[0])"));
    }

    #[test]
    fn custom_templates_override_builtin_and_require_receiver() {
        let custom = vec![PostfixTemplate {
            abbreviation: "log".into(),
            description: "warn".into(),
            template: "console.warn($EXPR$)".into(),
            enabled: true,
        }];
        let source = "value.log";
        let expansion = expand(
            source,
            TextPosition {
                line: 0,
                column: source.len() as u32,
            },
            &custom,
        )
        .unwrap();
        assert_eq!(expansion.expanded.text, "console.warn(value)");
        assert!(expand_at(".log", 0, 4).is_none());
        assert!(expand_at("value.unknown", 0, 13).is_none());
        assert!(expand_at("value.log ", 0, 10).is_none());
    }

    #[test]
    fn completion_items_cover_partial_postfix_prefix() {
        let source = "items.foro";
        let items = completion_items(
            source,
            TextPosition {
                line: 0,
                column: source.len() as u32,
            },
            &[],
        );
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].label, "forof");
        assert_eq!(items[0].range.unwrap().start.column, 0);
        assert!(items[0].insert_text.as_deref().unwrap().contains("items"));
    }
}
