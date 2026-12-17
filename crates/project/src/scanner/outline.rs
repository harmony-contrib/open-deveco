use std::path::Path;

use open_deveco_core::{CoreResult, OutlineSymbol};

/// 提取源代码文件的结构化大纲符号（Structure 面板消费）。
pub fn extract_outline(file_path: &Path, content: &str) -> CoreResult<Vec<OutlineSymbol>> {
    let ext = file_path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    let mut symbols = Vec::new();
    match ext.as_str() {
        "json" | "json5" => {
            for (idx, raw_line) in content.lines().enumerate() {
                let indent = raw_line.chars().take_while(|c| *c == ' ').count();
                let trimmed = raw_line.trim();
                if indent <= 4 && trimmed.starts_with('"') {
                    if let Some((key, _)) = trimmed[1..].split_once('"') {
                        symbols.push(OutlineSymbol {
                            name: key.to_owned(),
                            kind: "key".to_owned(),
                            line: (idx + 1) as u32,
                            depth: usize::from(indent >= 2),
                        });
                    }
                }
            }
        }
        _ => {
            let mut pending_decorators: Vec<String> = Vec::new();
            let mut in_type_scope = false;
            for (idx, raw_line) in content.lines().enumerate() {
                let line_no = (idx + 1) as u32;
                let trimmed = raw_line.trim();
                if trimmed.is_empty() || trimmed.starts_with("//") || trimmed.starts_with("/*") {
                    continue;
                }
                if trimmed.starts_with('@') {
                    let dec = trimmed
                        .split(['(', ' '])
                        .next()
                        .unwrap_or(trimmed)
                        .to_owned();
                    pending_decorators.push(dec);
                    // 同行装饰器 + 声明（如 `@State count: number = 0;`）
                    if let Some((sym_kind, sym_name)) = parse_member_after_decorator(trimmed) {
                        symbols.push(OutlineSymbol {
                            name: sym_name,
                            kind: sym_kind,
                            line: line_no,
                            depth: usize::from(in_type_scope),
                        });
                        pending_decorators.clear();
                    }
                    continue;
                }

                let decl = trimmed
                    .strip_prefix("export default ")
                    .or_else(|| trimmed.strip_prefix("export "))
                    .unwrap_or(trimmed);
                if let Some((kw, name)) = parse_type_decl(decl) {
                    let kind = if pending_decorators.is_empty() {
                        kw.to_owned()
                    } else {
                        format!("{} {kw}", pending_decorators.join(" "))
                    };
                    symbols.push(OutlineSymbol {
                        name,
                        kind,
                        line: line_no,
                        depth: 0,
                    });
                    in_type_scope = true;
                    pending_decorators.clear();
                } else if let Some(fn_name) = parse_fn_decl(decl) {
                    let kind = if pending_decorators.is_empty() {
                        if in_type_scope {
                            "method".to_owned()
                        } else {
                            "function".to_owned()
                        }
                    } else {
                        format!("{} method", pending_decorators.join(" "))
                    };
                    symbols.push(OutlineSymbol {
                        name: fn_name,
                        kind,
                        line: line_no,
                        depth: usize::from(in_type_scope),
                    });
                    pending_decorators.clear();
                } else if trimmed == "}" && raw_line.starts_with('}') {
                    in_type_scope = false;
                    pending_decorators.clear();
                }
            }
        }
    }
    Ok(symbols)
}

fn parse_type_decl(line: &str) -> Option<(&'static str, String)> {
    for kw in ["struct", "class", "interface", "enum"] {
        if let Some(rest) = line.strip_prefix(kw) {
            if rest.starts_with(char::is_whitespace) {
                let ident = rest
                    .trim_start()
                    .split(|c: char| !c.is_alphanumeric() && c != '_')
                    .next()
                    .unwrap_or("")
                    .to_owned();
                if !ident.is_empty() {
                    return Some((kw, ident));
                }
            }
        }
    }
    None
}

fn parse_fn_decl(line: &str) -> Option<String> {
    for kw in ["async function ", "function ", "func ", "fn "] {
        if let Some(rest) = line.strip_prefix(kw) {
            let ident = rest
                .trim_start()
                .split(|c: char| !c.is_alphanumeric() && c != '_')
                .next()
                .unwrap_or("")
                .to_owned();
            if !ident.is_empty() {
                return Some(ident);
            }
        }
    }
    if (line.starts_with("build(")
        || line.starts_with("aboutToAppear(")
        || line.starts_with("aboutToDisappear(")
        || line.starts_with("onPageShow(")
        || line.starts_with("onPageHide(")
        || line.starts_with("private ")
        || line.starts_with("public ")
        || (line.contains('(') && line.ends_with('{')))
        && !line.starts_with("if")
        && !line.starts_with("for")
        && !line.starts_with("while")
        && !line.starts_with("switch")
    {
        let stripped = line
            .strip_prefix("private ")
            .or_else(|| line.strip_prefix("public "))
            .unwrap_or(line);
        let ident = stripped.split('(').next().unwrap_or("").trim().to_owned();
        if !ident.is_empty() && ident.chars().all(|c| c.is_alphanumeric() || c == '_') {
            return Some(ident);
        }
    }
    None
}

fn parse_member_after_decorator(trimmed: &str) -> Option<(String, String)> {
    let (dec, rest) = trimmed.split_once(char::is_whitespace)?;
    let rest = rest.trim_start();
    if let Some((kw, name)) = parse_type_decl(rest) {
        return Some((format!("{dec} {kw}"), name));
    }
    if let Some(name) = parse_fn_decl(rest) {
        return Some((dec.to_owned(), name));
    }
    let field_name = rest
        .split([':', '=', ' '])
        .next()
        .unwrap_or("")
        .trim()
        .to_owned();
    if !field_name.is_empty() && field_name.chars().all(|c| c.is_alphanumeric() || c == '_') {
        return Some((dec.to_owned(), field_name));
    }
    None
}
