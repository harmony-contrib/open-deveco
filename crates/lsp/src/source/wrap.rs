//! ArkUI Wrap With / Remove Wrap.
//!
//! Wrappers are complete ArkUI expressions inside a component `build()` or
//! `@Builder`. Edits are checked against the parsed model before previewing.
use super::*;
use oxc_ast::AstKind;

pub(crate) const WRAPPERS: &[&str] = &[
    "Column", "Row", "Stack", "Flex", "Scroll", "If", "ForEach", "@Builder",
];

fn line_indent_at(text: &str, at: usize) -> String {
    let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    text[start..at]
        .chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .collect()
}

fn skip_ws(text: &str, mut at: usize) -> usize {
    let bytes = text.as_bytes();
    while at < bytes.len() && bytes[at].is_ascii_whitespace() {
        at += 1;
    }
    at
}

fn matching(text: &str, open: usize, open_ch: char, close_ch: char) -> Option<usize> {
    let bytes = text.as_bytes();
    if bytes.get(open).copied() != Some(open_ch as u8) {
        return None;
    }
    let mut depth = 0i32;
    let mut in_string: Option<char> = None;
    let mut escaped = false;
    let mut chars = text[open..].char_indices().peekable();
    while let Some((off, ch)) = chars.next() {
        if let Some(quote) = in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == quote {
                in_string = None;
            }
            continue;
        }
        if matches!(ch, '\'' | '"' | '`') {
            in_string = Some(ch);
            continue;
        }
        if ch == '/' && chars.peek().is_some_and(|(_, c)| *c == '/') {
            // Skip line comment.
            for (_, next) in chars.by_ref() {
                if next == '\n' {
                    break;
                }
            }
            continue;
        }
        if ch == '/' && chars.peek().is_some_and(|(_, c)| *c == '*') {
            chars.next();
            let mut prev = '\0';
            for (_, next) in chars.by_ref() {
                if prev == '*' && next == '/' {
                    break;
                }
                prev = next;
            }
            continue;
        }
        if ch == open_ch {
            depth += 1;
        } else if ch == close_ch {
            depth -= 1;
            if depth == 0 {
                return Some(open + off);
            }
        }
    }
    None
}

/// Extract the inner body of a wrapper expression and its kind label.
pub(crate) fn wrapper_body(text: &str, range: &Range<usize>) -> Option<(String, Range<usize>)> {
    let slice = text.get(range.start..range.end)?;
    let trimmed_start = slice.len() - slice.trim_start().len();
    let mut rest = &slice[trimmed_start..];
    let mut rest_offset = range.start + trimmed_start;
    // Optional leading `return` is part of an expression statement.
    if let Some(stripped) = rest.strip_prefix("return ") {
        rest_offset += rest.len() - stripped.len();
        rest = stripped;
    }
    let name_end = rest
        .find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '@'))
        .unwrap_or(rest.len());
    let name = &rest[..name_end];
    if name == "if" {
        let open_paren = rest.find('(')?;
        let close_paren = matching(rest, open_paren, '(', ')')?;
        let after = skip_ws(rest, close_paren + 1);
        if rest.as_bytes().get(after) != Some(&b'{') {
            return None;
        }
        let close = matching(rest, after, '{', '}')?;
        return Some(("If".into(), rest_offset + after + 1..rest_offset + close));
    }
    let open_paren = rest[name_end..].find('(').map(|i| i + name_end)?;
    let close_paren = matching(rest, open_paren, '(', ')')?;
    let after = skip_ws(rest, close_paren + 1);
    if rest.as_bytes().get(after) == Some(&b'{') {
        let close = matching(rest, after, '{', '}')?;
        return Some((
            name.to_owned(),
            rest_offset + after + 1..rest_offset + close,
        ));
    }
    if matches!(name, "ForEach" | "LazyForEach" | "Repeat") {
        let arrow = rest[close_paren + 1..].find("=>")? + close_paren + 1;
        let open = rest[arrow + 2..].find('{')? + arrow + 2;
        let close = matching(rest, open, '{', '}')?;
        return Some((name.to_owned(), rest_offset + open + 1..rest_offset + close));
    }
    None
}

fn target_range(model: &Model, sel: &Range<usize>) -> CoreResult<Range<usize>> {
    if sel.start < sel.end {
        if let Some(exact) = model.ui.iter().find(|r| **r == *sel) {
            return Ok(exact.start..exact.end);
        }
        return model
            .ui
            .iter()
            .filter(|r| r.start <= sel.start && sel.end <= r.end)
            .min_by_key(|r| r.end - r.start)
            .cloned()
            .ok_or_else(|| invalid("Select one complete ArkUI component"));
    }
    let at = sel.start;
    model
        .ui
        .iter()
        .filter(|r| r.start <= at && at <= r.end)
        .min_by_key(|r| r.end - r.start)
        .cloned()
        .ok_or_else(|| invalid("Place the caret inside an ArkUI component in build() or @Builder"))
}

fn dedent_inner(text: &str, inner: &Range<usize>, range_start: usize) -> String {
    let raw = &text[inner.start..inner.end];
    let base = line_indent_at(text, range_start);
    let mut body = raw;
    if let Some(rest) = body.strip_prefix("\r\n") {
        body = rest;
    } else if let Some(rest) = body.strip_prefix('\n') {
        body = rest;
    }
    // Drop the indentation that belongs to the closing brace line.
    if let Some(last_newline) = body.rfind('\n') {
        if body[last_newline + 1..].trim().is_empty() {
            body = &body[..last_newline];
        }
    } else if body.trim().is_empty() {
        body = "";
    }
    if body.ends_with('\r') {
        body = &body[..body.len() - 1];
    }
    let strip = [format!("{base}  "), format!("{base}\t"), base.to_owned()];
    body.lines()
        .map(|line| {
            if line.trim().is_empty() {
                String::new()
            } else {
                strip
                    .iter()
                    .find_map(|prefix| line.strip_prefix(prefix.as_str()))
                    .unwrap_or(line)
                    .to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub(crate) fn wrap_options(
    file: &Path,
    text: &str,
    sel: Range<usize>,
) -> CoreResult<Vec<RefactorOption>> {
    let model = Model::parse(file, text);
    let target = target_range(&model, &sel)?;
    if !model.ui.contains(&target) {
        return Err(invalid("Select one complete ArkUI component"));
    }
    Ok(WRAPPERS
        .iter()
        .map(|name| RefactorOption {
            key: (*name).into(),
            label: (*name).into(),
            group: String::new(),
            field: false,
        })
        .collect())
}

fn indent_body(text: &str, target: &Range<usize>, base: &str) -> String {
    text[target.start..target.end]
        .lines()
        .enumerate()
        .map(|(index, line)| {
            if line.trim().is_empty() {
                String::new()
            } else if index == 0 {
                format!("{base}  {line}")
            } else if let Some(rest) = line.strip_prefix(base) {
                format!("{base}  {rest}")
            } else {
                format!("{base}  {}", line.trim_start())
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub(crate) fn apply_wrap(
    file: &Path,
    text: &str,
    sel: Range<usize>,
    wrapper: &str,
) -> CoreResult<String> {
    let wrapper = match wrapper.trim() {
        "Column" | "Row" | "Stack" | "Flex" | "Scroll" => wrapper.trim(),
        "If" | "if" => "If",
        "ForEach" | "foreach" => "ForEach",
        "@Builder" | "Builder" => "@Builder",
        _ => return Err(invalid("Unknown ArkUI wrapper")),
    };
    let model = Model::parse(file, text);
    let target = target_range(&model, &sel)?;
    if !model.ui.contains(&target) {
        return Err(invalid("Select one complete ArkUI component"));
    }
    let base = line_indent_at(text, target.start);
    let body = indent_body(text, &target, &base);
    let wrapped = match wrapper {
        "If" => format!("if (true) {{\n{body}\n{base}}}"),
        "ForEach" => format!(
            "ForEach(items, (item: string) => {{\n{body}\n{base}}}, (item: string) => item)"
        ),
        "@Builder" => {
            let owner = model
                .owner(target.start)
                .filter(|owner| owner.component)
                .ok_or_else(|| invalid("Wrap with @Builder requires a component"))?;
            let name = "WrappedContent";
            if model
                .methods
                .iter()
                .any(|m| contains(&owner.body, m.name.start) && &text[m.name.clone()] == name)
            {
                return Err(invalid("Builder already exists"));
            }
            let inner = text[target.start..target.end]
                .lines()
                .map(|line| format!("{base}    {line}"))
                .collect::<Vec<_>>()
                .join("\n");
            let mut after = text.to_owned();
            after.replace_range(target.clone(), &format!("this.{name}()"));
            after.insert_str(
                owner.body.end - 1,
                &format!("\n  @Builder\n  {name}() {{\n{inner}\n  }}\n"),
            );
            return Ok(after);
        }
        _ => format!("{wrapper}() {{\n{body}\n{base}}}"),
    };
    let mut after = text.to_owned();
    after.replace_range(target, &wrapped);
    Ok(after)
}

fn enclosing_ranges(file: &Path, text: &str, sel: &Range<usize>) -> Vec<Range<usize>> {
    let mut ranges = Model::analyze(file, text, |model, sem| {
        let mut ranges = model.ui.clone();
        for node in sem.nodes().iter() {
            if matches!(node.kind(), AstKind::IfStatement(_)) {
                ranges.push(range(node.kind().span()));
            }
        }
        let at = sel.start;
        ranges
            .into_iter()
            .filter(|r| r.start <= at && at <= r.end)
            .collect::<Vec<_>>()
    });
    ranges.sort_by_key(|r| r.end - r.start);
    ranges
}

pub(crate) fn remove_wrap(_file: &Path, text: &str, sel: Range<usize>) -> CoreResult<String> {
    let ranges = enclosing_ranges(_file, text, &sel);
    for range in ranges {
        let Some((name, inner)) = wrapper_body(text, &range) else {
            continue;
        };
        if !matches!(
            name.as_str(),
            "Column"
                | "Row"
                | "Stack"
                | "Flex"
                | "Scroll"
                | "If"
                | "ForEach"
                | "LazyForEach"
                | "List"
                | "ListItem"
                | "RelativeContainer"
                | "Grid"
                | "GridItem"
        ) {
            continue;
        }
        let base = line_indent_at(text, range.start);
        let inner_text = dedent_inner(text, &inner, range.start);
        let replacement = if inner_text.is_empty() {
            String::new()
        } else {
            inner_text
                .lines()
                .map(|line| {
                    if line.is_empty() {
                        String::new()
                    } else {
                        line.to_owned()
                    }
                })
                .collect::<Vec<_>>()
                .join("\n")
        };
        // The original indentation stays before range.start; re-indent every
        // line after the first to the wrapper's base indentation.
        let body = replacement
            .lines()
            .enumerate()
            .map(|(index, line)| {
                if index == 0 || line.is_empty() {
                    line.to_owned()
                } else {
                    format!("{base}{line}")
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        let mut after = text.to_owned();
        after.replace_range(range, &body);
        return Ok(after);
    }
    Err(invalid("No removable ArkUI wrapper around the selection"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = "@Entry\n@Component\nstruct Index {\n  build() {\n    Column() {\n      Text('hi')\n    }\n  }\n}\n";

    fn at(text: &str, part: &str) -> Range<usize> {
        let start = text.find(part).unwrap();
        start..start + part.len()
    }

    #[test]
    fn wraps_a_text_component_with_column_and_removes_it_again() {
        let text = PAGE;
        let sel = at(text, "Text('hi')");
        let wrapped = apply_wrap(Path::new("Index.ets"), text, sel, "Column").unwrap();
        assert!(
            wrapped.contains("      Column() {\n        Text('hi')\n      }"),
            "{wrapped}"
        );
        let inner = wrapped.find("Text('hi')").unwrap();
        let removed = remove_wrap(
            Path::new("Index.ets"),
            &wrapped,
            inner..inner + "Text('hi')".len(),
        )
        .unwrap();
        assert_eq!(removed, PAGE);
    }

    #[test]
    fn wraps_with_if_foreach_and_scroll_and_rejects_non_components() {
        let sel = at(PAGE, "Text('hi')");
        let file = Path::new("Index.ets");
        for (wrapper, needle) in [
            ("If", "if (true) {"),
            ("ForEach", "ForEach(items, (item: string) => {"),
            ("Scroll", "Scroll() {"),
        ] {
            let out = apply_wrap(file, PAGE, sel.clone(), wrapper).unwrap();
            assert!(out.contains(needle), "{wrapper}: {out}");
        }
        assert!(apply_wrap(file, PAGE, 0..1, "Column").is_err());
    }

    #[test]
    fn wrap_with_builder_extracts_a_builder_method() {
        let out = apply_wrap(
            Path::new("Index.ets"),
            PAGE,
            at(PAGE, "Text('hi')"),
            "@Builder",
        )
        .unwrap();
        assert!(out.contains("@Builder\n  WrappedContent() {"), "{out}");
        assert!(out.contains("this.WrappedContent()"), "{out}");
        assert!(out.contains("Text('hi')"));
    }

    #[test]
    fn caret_inside_component_selects_smallest_component_for_wrapping() {
        let caret = PAGE.find("'hi'").unwrap() + 2;
        let out = apply_wrap(Path::new("Index.ets"), PAGE, caret..caret, "Row").unwrap();
        assert!(
            out.contains("Row() {\n        Text('hi')\n      }"),
            "{out}"
        );
    }
}
