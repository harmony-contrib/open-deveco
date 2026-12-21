use open_deveco_core::{
    CompletionItem, CompletionKind, HoverInfo, LocationLink, ResourceEntry, TextPosition, TextRange,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ResourceKind {
    R,
    Rawfile,
}

impl ResourceKind {
    fn is_match(self, entry: &ResourceEntry) -> bool {
        entry_inner(entry).is_some_and(|(kind, _)| kind == self)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ResourceCompletionContext {
    kind: ResourceKind,
    quote: char,
    typed_inner: String,
}

pub(super) fn entry_inner(entry: &ResourceEntry) -> Option<(ResourceKind, String)> {
    let expr = entry.resource_expr.trim();
    let (kind, rest) = if let Some(rest) = expr.strip_prefix("$r(") {
        (ResourceKind::R, rest)
    } else {
        let rest = expr.strip_prefix("$rawfile(")?;
        (ResourceKind::Rawfile, rest)
    };
    let rest = rest.strip_suffix(')').unwrap_or(rest).trim();
    let inner = rest.trim_matches(|c| c == '\'' || c == '"' || c == '`');
    Some((kind, inner.to_owned()))
}

fn expression(entry: &ResourceEntry, typed: &str) -> Option<(ResourceKind, String)> {
    let (kind, inner) = entry_inner(entry)?;
    if kind == ResourceKind::R && typed.starts_with('[') {
        Some((
            kind,
            format!("[{}].{}", entry.module_name, inner.strip_prefix("app.")?),
        ))
    } else {
        Some((kind, inner))
    }
}

fn resource_completion_context(
    content: &str,
    pos: TextPosition,
) -> Option<ResourceCompletionContext> {
    let line = content.lines().nth(pos.line as usize)?;
    let chars: Vec<char> = line.chars().collect();
    let caret = (pos.column as usize).min(chars.len());
    let before: String = chars[..caret].iter().collect();
    let candidates = [
        (
            ResourceKind::R,
            before.rfind("$r(").map(|byte_idx| {
                (
                    byte_idx,
                    before[..byte_idx].chars().count() + "$r(".chars().count(),
                )
            }),
        ),
        (
            ResourceKind::Rawfile,
            before.rfind("$rawfile(").map(|byte_idx| {
                (
                    byte_idx,
                    before[..byte_idx].chars().count() + "$rawfile(".chars().count(),
                )
            }),
        ),
    ];
    let (kind, after_open) = candidates
        .into_iter()
        .filter_map(|(kind, found)| found.map(|(_, after)| (kind, after)))
        .max_by_key(|(_, after)| *after)?;

    if chars[after_open..caret].contains(&')') {
        return None;
    }
    let mut i = after_open;
    while i < caret && chars[i].is_whitespace() {
        i += 1;
    }
    if i >= caret {
        return Some(ResourceCompletionContext {
            kind,
            quote: '\'',
            typed_inner: String::new(),
        });
    }
    let quote = chars[i];
    if quote != '\'' && quote != '"' && quote != '`' {
        return None;
    }
    let inner_chars = &chars[i + 1..caret];
    if inner_chars.contains(&quote) {
        return None;
    }
    Some(ResourceCompletionContext {
        kind,
        quote,
        typed_inner: inner_chars.iter().collect(),
    })
}

fn find_resource_call_at(
    content: &str,
    pos: TextPosition,
) -> Option<(ResourceKind, String, TextRange)> {
    let line = content.lines().nth(pos.line as usize)?;
    let chars: Vec<char> = line.chars().collect();
    let col = (pos.column as usize).min(chars.len());
    let mut i = 0;
    while i < chars.len() {
        let (kind, open_len) = if chars[i..].starts_with(&"$r(".chars().collect::<Vec<_>>()[..]) {
            (ResourceKind::R, "$r(".chars().count())
        } else if chars[i..].starts_with(&"$rawfile(".chars().collect::<Vec<_>>()[..]) {
            (ResourceKind::Rawfile, "$rawfile(".chars().count())
        } else {
            i += 1;
            continue;
        };
        let mut j = i + open_len;
        while j < chars.len() && chars[j].is_whitespace() {
            j += 1;
        }
        let Some(&quote) = chars.get(j) else {
            break;
        };
        if quote != '\'' && quote != '"' && quote != '`' {
            i += 1;
            continue;
        }
        let quote_start = j;
        let mut k = quote_start + 1;
        while k < chars.len() && chars[k] != quote {
            k += 1;
        }
        if k >= chars.len() {
            break;
        }
        let inner: String = chars[quote_start + 1..k].iter().collect();
        let mut end = k + 1;
        while end < chars.len() && chars[end].is_whitespace() {
            end += 1;
        }
        if chars.get(end) == Some(&')') {
            end += 1;
        }
        if col >= i && col <= end {
            return Some((
                kind,
                inner,
                TextRange {
                    start: TextPosition {
                        line: pos.line,
                        column: i as u32,
                    },
                    end: TextPosition {
                        line: pos.line,
                        column: end as u32,
                    },
                },
            ));
        }
        i = end;
    }
    None
}

fn trigger_base(typed: &str) -> usize {
    let mut base = 0;
    for (idx, ch) in typed.chars().enumerate() {
        if matches!(ch, '.' | '/' | '-') {
            base = idx + 1;
        }
    }
    base
}

pub(super) fn complete_resources(
    content: &str,
    pos: TextPosition,
    resources: &[ResourceEntry],
) -> Option<Vec<CompletionItem>> {
    let ctx = resource_completion_context(content, pos)?;
    let typed = ctx.typed_inner.as_str();
    let base = trigger_base(typed);

    let mut matched: Vec<(&str, String, Vec<&ResourceEntry>)> = Vec::new();
    for entry in resources {
        if !ctx.kind.is_match(entry) {
            continue;
        }
        let Some((_, inner)) = expression(entry, typed) else {
            continue;
        };
        if !typed.is_empty() && !inner.starts_with(typed) && !inner.contains(typed) {
            continue;
        }
        if let Some(existing) = matched
            .iter_mut()
            .find(|(_, candidate, _)| *candidate == inner)
        {
            existing.2.push(entry);
        } else {
            matched.push((entry.resource_expr.as_str(), inner, vec![entry]));
        }
    }
    matched.sort_by(|a, b| a.1.cmp(&b.1));

    let items = matched
        .into_iter()
        .map(|(_, inner, entries)| {
            let inner_chars: Vec<char> = inner.chars().collect();
            let insert_text = if inner.starts_with(typed) {
                let remainder: String = inner_chars
                    .get(base..)
                    .map(|s| s.iter().collect())
                    .unwrap_or_else(|| inner.clone());
                format!("{remainder}{quote})", quote = ctx.quote)
            } else {
                format!("{inner}{quote})", quote = ctx.quote)
            };
            let preferred = entries
                .iter()
                .find(|e| e.qualifier == "base")
                .copied()
                .unwrap_or(entries[0]);
            let mut doc_lines = Vec::new();
            for e in &entries {
                doc_lines.push(format!(
                    "[{}] {} = {} ({}:{})",
                    e.qualifier,
                    e.name,
                    e.value,
                    e.file_path.display(),
                    e.line
                ));
            }
            CompletionItem {
                additional_text_edits: Vec::new(),
                resolve_id: None,
                label: inner,
                kind: CompletionKind::Property,
                detail: Some(format!(
                    "{} · {} ({})",
                    preferred.kind, preferred.value, preferred.module_name
                )),
                documentation: Some(doc_lines.join("\n")),
                insert_text: Some(insert_text),
                range: None,
                filter_text: None,
                sort_text: None,
            }
        })
        .collect();
    Some(items)
}

pub(super) fn hover_resource(
    content: &str,
    pos: TextPosition,
    resources: &[ResourceEntry],
) -> Option<HoverInfo> {
    let (kind, inner, range) = find_resource_call_at(content, pos)?;
    let entries: Vec<&ResourceEntry> = resources
        .iter()
        .filter(|entry| expression(entry, &inner).is_some_and(|(k, s)| k == kind && s == inner))
        .collect();
    if entries.is_empty() {
        // The SDK resolver supplies system definitions when the native server is unavailable.
        if kind == ResourceKind::R && inner.starts_with("sys.") {
            return None;
        }
        return Some(HoverInfo {
            contents: format!("Resource `{inner}` is not present in the workspace index."),
            range: Some(range),
        });
    }
    let head = if kind == ResourceKind::Rawfile {
        format!(
            "`$rawfile('{inner}')` ({} qualifier entries)",
            entries.len()
        )
    } else {
        format!("`$r('{inner}')` ({} qualifier entries)", entries.len())
    };
    let mut lines = vec![head];
    for entry in &entries {
        lines.push(format!(
            "- [{}] `{}` — {}:{}",
            entry.qualifier,
            entry.value,
            entry.file_path.display(),
            entry.line
        ));
    }
    Some(HoverInfo {
        contents: lines.join("\n"),
        range: Some(range),
    })
}

pub(super) fn goto_resource(
    content: &str,
    pos: TextPosition,
    resources: &[ResourceEntry],
) -> Option<LocationLink> {
    let (kind, inner, _) = find_resource_call_at(content, pos)?;
    let entries: Vec<&ResourceEntry> = resources
        .iter()
        .filter(|entry| expression(entry, &inner).is_some_and(|(k, s)| k == kind && s == inner))
        .collect();
    let chosen = entries
        .iter()
        .find(|e| e.qualifier == "base")
        .copied()
        .or_else(|| entries.first().copied())?;
    let line = chosen.line.saturating_sub(1);
    Some(LocationLink {
        file: chosen.file_path.clone(),
        range: TextRange {
            start: TextPosition { line, column: 0 },
            end: TextPosition { line, column: 0 },
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn qualified_resources_never_match_another_module() {
        let entries = ["entry", "features"].map(|m| ResourceEntry {
            module_name: m.into(),
            kind: "string".into(),
            name: "hello".into(),
            resource_expr: "$r('app.string.hello')".into(),
            value: format!("{m} value"),
            qualifier: "base".into(),
            file_path: format!("{m}/strings.json").into(),
            line: 3,
        });
        let src = "$r('[features].string.hello')";
        let pos = TextPosition {
            line: 0,
            column: 16,
        };
        let row = hover_resource(src, pos, &entries).unwrap();
        assert!(row.contents.contains("features value") && !row.contents.contains("entry value"));
        assert_eq!(
            goto_resource(src, pos, &entries).unwrap().file,
            entries[1].file_path
        );
        assert!(goto_resource("$r('[missing].string.hello')", pos, &entries).is_none());
        let options = complete_resources(src, pos, &entries).unwrap();
        assert_eq!(options.len(), 1);
        assert_eq!(options[0].label, "[features].string.hello");
    }
}
