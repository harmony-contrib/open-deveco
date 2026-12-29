use open_deveco_core::FoldingRange;

/// 计算 ArkTS / ArkUI 源码折叠范围：使用 `tree-sitter-arkts` AST 节点，并补充
/// 括号/注释配对扫描以覆盖 grammar 未直接建模的 ArkUI 尾随闭包块。
pub fn folding_ranges_arkts(content: &str) -> Vec<FoldingRange> {
    let mut ranges = tree_sitter_folding(content).unwrap_or_default();
    ranges.extend(fallback_folding(content));
    normalize_ranges(ranges)
}

fn tree_sitter_folding(content: &str) -> Option<Vec<FoldingRange>> {
    use std::cell::RefCell;
    thread_local! {
        static ARKTS_PARSER: RefCell<Option<tree_sitter::Parser>> = const { RefCell::new(None) };
    }
    let line_count = content.lines().count();
    if line_count == 0 {
        return Some(Vec::new());
    }
    let max_line = line_count.saturating_sub(1) as u32;
    let tree = ARKTS_PARSER.with(|cell| {
        let mut slot = cell.borrow_mut();
        if slot.is_none() {
            let mut parser = tree_sitter::Parser::new();
            let language: tree_sitter::Language = tree_sitter_arkts::LANGUAGE.into();
            if parser.set_language(&language).is_err() {
                return None;
            }
            *slot = Some(parser);
        }
        slot.as_mut()?.parse(content, None)
    })?;

    let mut out = Vec::new();

    // Group neighboring imports as one fold, including multi-line imports.
    let mut imports: Option<(u32, u32)> = None;
    let mut cursor = tree.root_node().walk();
    for node in tree.root_node().named_children(&mut cursor) {
        if node.kind() == "import_statement" {
            let start = node.start_position().row as u32;
            let end = node.end_position().row as u32;
            imports = Some((imports.map_or(start, |pair| pair.0), end));
        } else if let Some((start, end)) = imports.take() {
            out.push(FoldingRange {
                start_line: start,
                end_line: end,
                kind: Some("imports".into()),
            });
        }
    }
    if let Some((start, end)) = imports {
        out.push(FoldingRange {
            start_line: start,
            end_line: end,
            kind: Some("imports".into()),
        });
    }
    let mut regions = Vec::new();
    let mut stack = vec![tree.root_node()];
    while let Some(node) = stack.pop() {
        let kind = node.kind();
        let start = node.start_position().row as u32;
        let end = node.end_position().row as u32;

        if kind == "comment"
            && let Some(line) = content[node.byte_range()].strip_prefix("//")
        {
            let marker = line
                .trim_start()
                .trim_start_matches('#')
                .split_whitespace()
                .next();
            match marker {
                Some("region") => regions.push(start),
                Some("endregion") => {
                    if let Some(first) = regions.pop() {
                        out.push(FoldingRange {
                            start_line: first,
                            end_line: end,
                            kind: Some("region".into()),
                        });
                    }
                }
                _ => {}
            }
        }
        if end > start && is_foldable_kind(kind) {
            out.push(FoldingRange {
                start_line: start,
                end_line: end.min(max_line),

                kind: match kind {
                    "comment" if content[..node.start_byte()].trim().is_empty() => {
                        Some("header".into())
                    }
                    "comment" if content[node.byte_range()].starts_with("/**") => {
                        Some("documentation".into())
                    }
                    "comment" => Some("comment".into()),
                    "function_declaration"
                    | "generator_function_declaration"
                    | "method_definition"
                    | "function_expression"
                    | "arrow_function" => Some("method".into()),
                    _ => None,
                },
            });
        }
        for i in (0..node.child_count()).rev() {
            if let Some(child) = node.child(i) {
                stack.push(child);
            }
        }
    }
    Some(out)
}

fn is_foldable_kind(kind: &str) -> bool {
    matches!(
        kind,
        "struct_declaration"
            | "class_declaration"
            | "abstract_class_declaration"
            | "interface_declaration"
            | "enum_declaration"
            | "function_declaration"
            | "generator_function_declaration"
            | "method_definition"
            | "function_expression"
            | "arrow_function"
            | "statement_block"
            | "switch_body"
            | "class_body"
            | "struct_body"
            | "interface_body"
            | "enum_body"
            | "object"
            | "object_type"
            | "arguments"
            | "comment"
            | "if_statement"
            | "for_statement"
            | "for_in_statement"
            | "while_statement"
            | "switch_statement"
            | "try_statement"
            | "do_statement"
            | "export_statement"
    ) || kind.ends_with("_block")
        || kind.ends_with("_body")
}

fn fallback_folding(content: &str) -> Vec<FoldingRange> {
    let mut out = Vec::new();
    let mut brace_stack: Vec<u32> = Vec::new();
    let mut block_comment_start: Option<u32> = None;

    for (line_idx, line) in content.lines().enumerate() {
        let line_no = line_idx as u32;
        let chars: Vec<char> = line.chars().collect();
        let mut i = 0;
        let mut in_str: Option<char> = None;
        let mut escaped = false;
        while i < chars.len() {
            let ch = chars[i];
            if let Some(start) = block_comment_start {
                if ch == '*' && chars.get(i + 1) == Some(&'/') {
                    if line_no > start {
                        out.push(FoldingRange {
                            start_line: start,
                            end_line: line_no,
                            kind: Some("comment".to_owned()),
                        });
                    }
                    block_comment_start = None;
                    i += 2;
                    continue;
                }
                i += 1;
                continue;
            }
            if let Some(q) = in_str {
                if escaped {
                    escaped = false;
                } else if ch == '\\' {
                    escaped = true;
                } else if ch == q {
                    in_str = None;
                }
                i += 1;
                continue;
            }
            if ch == '/' && chars.get(i + 1) == Some(&'/') {
                break;
            }
            if ch == '/' && chars.get(i + 1) == Some(&'*') {
                block_comment_start = Some(line_no);
                i += 2;
                continue;
            }
            if ch == '\'' || ch == '"' || ch == '`' {
                in_str = Some(ch);
                i += 1;
                continue;
            }
            match ch {
                '{' => brace_stack.push(line_no),
                '}' => {
                    if let Some(start) = brace_stack.pop()
                        && line_no > start
                    {
                        out.push(FoldingRange {
                            start_line: start,
                            end_line: line_no,
                            kind: None,
                        });
                    }
                }
                _ => {}
            }
            i += 1;
        }
    }
    out
}

fn normalize_ranges(mut ranges: Vec<FoldingRange>) -> Vec<FoldingRange> {
    ranges.retain(|r| r.end_line > r.start_line);
    ranges.sort_by(|a, b| {
        a.start_line
            .cmp(&b.start_line)
            .then(b.end_line.cmp(&a.end_line))
    });
    let mut out: Vec<FoldingRange> = Vec::with_capacity(ranges.len());
    for range in ranges {
        if out
            .last()
            .is_some_and(|last| last.start_line == range.start_line)
        {
            continue;
        }
        out.push(range);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn default_folds_use_structural_categories_and_ignore_markers_in_strings() {
        let ranges = folding_ranges_arkts(
            "/* notice\n * test */\nimport { A } from 'a';\nimport { B } from 'b';\n// #region example\n/** Doc\n * body */\nfunction f(){\n  return '// #endregion';\n}\n// #endregion\n",
        );
        for (line, end, kind) in [
            (0, 1, "header"),
            (2, 3, "imports"),
            (4, 10, "region"),
            (5, 6, "documentation"),
            (7, 9, "method"),
        ] {
            assert!(
                ranges.iter().any(|r| r.start_line == line
                    && r.end_line == end
                    && r.kind.as_deref() == Some(kind)),
                "{ranges:?}"
            );
        }
    }
}
