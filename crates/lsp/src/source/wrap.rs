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
            if target.start < owner.body.start || target.end > owner.body.end {
                return Err(invalid(
                    "Wrap with @Builder requires a component inside its owner",
                ));
            }
            let inner = text[target.start..target.end]
                .lines()
                .map(|line| format!("{base}    {line}"))
                .collect::<Vec<_>>()
                .join("\n");
            let call = format!("this.{name}()");
            let mut after = text.to_owned();
            after.replace_range(target.clone(), &call);
            // The replacement shifts the component's closing brace; derive the
            // insertion point from the post-replacement source instead of the
            // stale pre-edit range.
            let body_end = owner
                .body
                .end
                .checked_sub(target.len())
                .and_then(|end| end.checked_add(call.len()))
                .ok_or_else(|| invalid("Unable to locate the component body after replacement"))?;
            let insert_at = body_end
                .checked_sub(1)
                .filter(|&at| at <= after.len() && after.is_char_boundary(at))
                .ok_or_else(|| invalid("Unable to insert @Builder inside the component body"))?;
            after.insert_str(
                insert_at,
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
    use open_deveco_core::{LanguageId, TextPosition, TextRange};

    const PAGE: &str = "@Entry\n@Component\nstruct Index {\n  build() {\n    Column() {\n      Text('hi')\n    }\n  }\n}\n";

    const DEVECO_INDEX: &str = r#"@Entry
@Component
struct Index {
  @State message: string = 'Hello World';
  @State count: number = 0;

  build() {
    Column() {
      Text(this.message)
        .onClick(() => {
          this.message = 'Welcome';
          this.count += 1;
          this.count += 1;
          this.count += 1;
          this.count += 1;
          this.count += 6;
          this.count += 7;
        })
        .fontSize(24)
        .fontWeight(FontWeight.Bold)
        .width('100%')
        .height('100%')
    }
  }
}
"#;

    const CHINESE_INDEX: &str = r#"@Entry
@Component
struct Index {
  @State message: string = '你好，世界';
  @State count: number = 0;

  build() {
    Column() {
      Text(this.message)
        .onClick(() => {
          this.message = '欢迎使用';
          this.count += 1;
          this.count += 1;
          this.count += 1;
          this.count += 1;
          this.count += 1;
          this.count += 1;
        })
        .fontSize(24)
        .fontWeight(FontWeight.Bold)
        .width('100%')
        .height('100%')
    }
  }
}
// 中文尾部注释：提取构建器方法时，预览范围和实际插入位置都应保持在当前组件内部，不能跨越组件结尾；同时保留非ASCII文本的字节边界与原始注释内容不变。
// 复验中文模板：光标位于 onClick 回调内部时，后台请求应正常完成，不记录字符边界断言失败。
"#;

    const SHORT_INDEX: &str = r#"@Entry
@Component
struct Index {
  build() {
    Column() {
      Text()
    }
  }
}
"#;

    fn at(text: &str, part: &str) -> Range<usize> {
        let start = text.find(part).unwrap();
        start..start + part.len()
    }

    fn caret(text: &str, line: u32, column: u32) -> Range<usize> {
        let pos = TextPosition {
            line: line - 1,
            column: column - 1,
        };
        let range = TextRange {
            start: pos,
            end: pos,
        };
        let byte = TextRange::byte_ranges(text, [range]).unwrap()[0].start;
        byte..byte
    }

    fn assert_parses(text: &str) {
        let allocator = oxc_allocator::Allocator::default();
        let parsed = oxc_parser::Parser::new(&allocator, text, oxc_span::SourceType::ets()).parse();
        assert!(
            parsed.diagnostics.is_empty(),
            "{:?}\n{text}",
            parsed.diagnostics
        );
    }

    fn assert_builder_inside_index(after: &str, body_needles: &[&str]) {
        assert_parses(after);
        let model = Model::parse(Path::new("Index.ets"), after);
        let index = model
            .types
            .iter()
            .find(|t| &after[t.name.clone()] == "Index")
            .expect("Index component");
        let builder = model
            .methods
            .iter()
            .find(|m| &after[m.name.clone()] == "WrappedContent")
            .expect("WrappedContent builder");
        assert!(
            contains(&index.body, builder.name.start),
            "builder outside Index: {after}"
        );
        assert!(after[builder.full.clone()].contains("@Builder"));
        let body = builder.body.clone().expect("builder body");
        for needle in body_needles {
            assert!(after[body.clone()].contains(needle), "{needle}: {after}");
        }
        let build = model
            .methods
            .iter()
            .find(|m| &after[m.name.clone()] == "build")
            .expect("build method");
        let build_body = build.body.clone().expect("build body");
        assert!(
            after[build_body].contains("this.WrappedContent()"),
            "{after}"
        );
        assert!(!after.contains(".onClickthis."), "{after}");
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

    #[test]
    fn caret_inside_onclick_extracts_builder_inside_the_owning_component() {
        let file = Path::new("Index.ets");
        for (source, message) in [
            (DEVECO_INDEX, "this.message = 'Welcome'"),
            (CHINESE_INDEX, "this.message = '欢迎使用'"),
        ] {
            for (line, column) in [(17, 16), (11, 5)] {
                let selected = caret(source, line, column);
                let out = apply_wrap(file, source, selected, "@Builder").unwrap();
                assert_builder_inside_index(&out, &["Text(this.message)", ".onClick", message]);
            }
        }
        let selected = caret(CHINESE_INDEX, 17, 16);
        let out = apply_wrap(file, CHINESE_INDEX, selected, "@Builder").unwrap();
        for comment in CHINESE_INDEX.lines().filter(|line| line.starts_with("// ")) {
            assert!(out.contains(comment), "{out}");
        }
    }

    #[test]
    fn code_action_preview_range_and_builder_extraction_follow_the_caret() {
        let file = Path::new("Index.ets");
        for (line, column) in [(17, 16), (11, 5)] {
            let range = TextRange {
                start: TextPosition {
                    line: line - 1,
                    column: column - 1,
                },
                end: TextPosition {
                    line: line - 1,
                    column: column - 1,
                },
            };
            let actions = crate::oxc_engine::code_actions_local(
                file,
                LanguageId::ArkTs,
                CHINESE_INDEX,
                range,
                &[],
            );
            let action = actions
                .iter()
                .find(|action| action.title == "Wrap With @Builder")
                .unwrap_or_else(|| {
                    panic!(
                        "missing @Builder action at {line}:{column}: {:?}",
                        actions.iter().map(|a| &a.title).collect::<Vec<_>>()
                    )
                });
            let edit = action.edit.as_ref().unwrap();
            assert_eq!(edit.file_edits.len(), 1);
            let file_edit = &edit.file_edits[0];
            assert_eq!(file_edit.file, file);
            let text_edit = &file_edit.edits[0];
            assert_eq!(text_edit.range.start, TextPosition::default());
            assert_eq!(
                text_edit.range.end,
                crate::text::position_at(CHINESE_INDEX, CHINESE_INDEX.len())
            );
            assert_builder_inside_index(
                &text_edit.new_text,
                &[
                    "Text(this.message)",
                    ".onClick",
                    "this.message = '欢迎使用'",
                ],
            );
            for action in actions
                .iter()
                .filter(|action| action.title.starts_with("Wrap With "))
            {
                let after = &action.edit.as_ref().unwrap().file_edits[0].edits[0].new_text;
                assert_parses(after);
            }
        }
    }

    #[test]
    fn wrap_with_builder_recomputes_offsets_for_short_and_long_components() {
        let file = Path::new("Index.ets");
        let short = apply_wrap(file, SHORT_INDEX, caret(SHORT_INDEX, 6, 8), "@Builder").unwrap();
        assert_builder_inside_index(&short, &["Text()"]);

        let long = apply_wrap(
            file,
            CHINESE_INDEX,
            caret(CHINESE_INDEX, 17, 16),
            "@Builder",
        )
        .unwrap();
        assert_builder_inside_index(
            &long,
            &[
                "Text(this.message)",
                ".onClick",
                "this.message = '欢迎使用'",
            ],
        );
    }
}
