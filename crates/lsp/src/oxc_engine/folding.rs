use open_deveco_core::FoldingRange;

/// 计算 ArkTS / ArkUI 源码折叠范围：使用 `tree-sitter-arkts` AST 节点，并补充
/// 括号/注释配对扫描以覆盖 grammar 未直接建模的 ArkUI 尾随闭包块。
pub fn folding_ranges_arkts(content: &str) -> Vec<FoldingRange> {
    let mut ranges = tree_sitter_folding(content).unwrap_or_default();
    ranges.extend(fallback_folding(content));
    normalize_ranges(ranges)
}

fn tree_sitter_folding(content: &str) -> Option<Vec<FoldingRange>> {
    let line_count = content.lines().count();
    if line_count == 0 {
        return Some(Vec::new());
    }
    let max_line = line_count.saturating_sub(1) as u32;
    let mut parser = tree_sitter::Parser::new();
    let language: tree_sitter::Language = tree_sitter_arkts::LANGUAGE.into();
    parser.set_language(&language).ok()?;
    let tree = parser.parse(content, None)?;

    let mut out = Vec::new();
    let mut stack = vec![tree.root_node()];
    while let Some(node) = stack.pop() {
        let kind = node.kind();
        let start = node.start_position().row as u32;
        let end = node.end_position().row as u32;
        if end > start && is_foldable_kind(kind) {
            out.push(FoldingRange {
                start_line: start,
                end_line: end.min(max_line),
                kind: (kind == "comment").then(|| "comment".to_owned()),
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
