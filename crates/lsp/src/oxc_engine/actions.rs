use std::path::{Component, Path, PathBuf};

use open_deveco_core::{
    CodeAction, FileEdit, InlayHint, LanguageId, ParameterInfo, SignatureHelp, SignatureInfo,
    TextEdit, TextPosition, TextRange, WorkspaceEdit,
};

use super::lint::lint_arkts_or_ts;
use super::symbols::collect_workspace_symbols;
use super::text::take_ident;

const BUILTIN_SIGNATURES: &[(&str, &str, &[&str])] = &[
    (
        "$r",
        "$r(resource: ResourceStr): Resource",
        &["resource: ResourceStr"],
    ),
    (
        "$rawfile",
        "$rawfile(path: string): Resource",
        &["path: string"],
    ),
    (
        "Text",
        "Text(content?: string | Resource, options?: TextOptions)",
        &["content?: string | Resource", "options?: TextOptions"],
    ),
    (
        "Column",
        "Column(options?: ColumnOptions): ColumnAttribute",
        &["options?: ColumnOptions"],
    ),
    (
        "Row",
        "Row(options?: RowOptions): RowAttribute",
        &["options?: RowOptions"],
    ),
    (
        "Button",
        "Button(label: ResourceStr, options?: ButtonOptions): ButtonAttribute",
        &["label: ResourceStr", "options?: ButtonOptions"],
    ),
    (
        "Image",
        "Image(src: PixelMap | ResourceStr | DrawableDescriptor): ImageAttribute",
        &["src: PixelMap | ResourceStr | DrawableDescriptor"],
    ),
    (
        "ForEach",
        "ForEach(arr: Array<T>, itemGenerator: (item: T, index: number) => void, keyGenerator?: (item: T, index: number) => string)",
        &[
            "arr: Array<T>",
            "itemGenerator: (item: T, index: number) => void",
            "keyGenerator?: (item: T, index: number) => string",
        ],
    ),
    (
        "LazyForEach",
        "LazyForEach(dataSource: IDataSource, itemGenerator: (item: T, index: number) => void, keyGenerator?: (item: T, index: number) => string)",
        &[
            "dataSource: IDataSource",
            "itemGenerator: (item: T, index: number) => void",
            "keyGenerator?: (item: T, index: number) => string",
        ],
    ),
];

fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

fn find_token_span(line: &str, token: &str) -> Option<(u32, u32)> {
    let chars: Vec<char> = line.chars().collect();
    let target: Vec<char> = token.chars().collect();
    if target.is_empty() || chars.len() < target.len() {
        return None;
    }
    for i in 0..=chars.len() - target.len() {
        if chars[i..i + target.len()] != target[..] {
            continue;
        }
        let before_ok = i == 0 || !is_ident(chars[i - 1]);
        let after_idx = i + target.len();
        let after_ok = after_idx == chars.len() || !is_ident(chars[after_idx]);
        if before_ok && after_ok {
            return Some((i as u32, after_idx as u32));
        }
    }
    None
}

fn find_loose_eq_span(line: &str) -> Option<(u32, u32, &'static str)> {
    let chars: Vec<char> = line.chars().collect();
    for i in 0..chars.len().saturating_sub(1) {
        let eq = chars[i] == '=' && chars[i + 1] == '=';
        let ne = chars[i] == '!' && chars[i + 1] == '=';
        if !(eq || ne) {
            continue;
        }
        if chars.get(i + 2) == Some(&'=') {
            continue;
        }
        if i > 0 && (chars[i - 1] == '=' || chars[i - 1] == '!') {
            continue;
        }
        return Some((
            i as u32,
            (i + 2) as u32,
            if eq { "===" } else { "!==" },
        ));
    }
    None
}

fn single_file_action(
    title: String,
    kind: &'static str,
    file: &Path,
    range: TextRange,
    new_text: &str,
    is_preferred: bool,
) -> CodeAction {
    CodeAction {
        title,
        kind: Some(kind.to_owned()),
        edit: Some(WorkspaceEdit {
            snapshot: None,
            file_edits: vec![FileEdit {
                file: file.to_path_buf(),
                edits: vec![TextEdit {
                    range,
                    new_text: new_text.to_owned(),
                }],
            }],
        }),
        is_preferred,
    }
}

fn line_range(line: u32, start_col: u32, end_col: u32) -> TextRange {
    TextRange {
        start: TextPosition {
            line,
            column: start_col,
        },
        end: TextPosition {
            line,
            column: end_col,
        },
    }
}

fn word_at_position(content: &str, pos: TextPosition) -> Option<String> {
    let line = content.lines().nth(pos.line as usize)?;
    let chars: Vec<char> = line.chars().collect();
    if chars.is_empty() {
        return None;
    }
    let mut col = (pos.column as usize).min(chars.len().saturating_sub(1));
    if !is_ident(chars[col]) && col > 0 && is_ident(chars[col - 1]) {
        col -= 1;
    }
    if !is_ident(chars[col]) {
        return None;
    }
    let mut start = col;
    while start > 0 && is_ident(chars[start - 1]) {
        start -= 1;
    }
    let mut end = col + 1;
    while end < chars.len() && is_ident(chars[end]) {
        end += 1;
    }
    Some(chars[start..end].iter().collect())
}

fn word_in_range(content: &str, range: TextRange) -> Option<String> {
    let line = content.lines().nth(range.start.line as usize)?;
    let chars: Vec<char> = line.chars().collect();
    let start = (range.start.column as usize).min(chars.len());
    let end = (range.end.column as usize).min(chars.len());
    if end > start && range.end.line == range.start.line {
        let slice: String = chars[start..end].iter().collect();
        let trimmed = slice.trim();
        if !trimmed.is_empty() && trimmed.chars().all(is_ident) {
            return Some(trimmed.to_owned());
        }
    }
    word_at_position(content, range.start)
}

fn relative_import_specifier(current_path: &Path, target: &Path) -> String {
    let from_dir = current_path.parent().unwrap_or_else(|| Path::new(""));
    let target_no_ext = target.with_extension("");
    let from_comps: Vec<Component<'_>> = from_dir.components().collect();
    let to_comps: Vec<Component<'_>> = target_no_ext.components().collect();
    let mut common = 0;
    while common < from_comps.len()
        && common < to_comps.len()
        && from_comps[common] == to_comps[common]
    {
        common += 1;
    }
    let mut rel = PathBuf::new();
    for _ in common..from_comps.len() {
        rel.push("..");
    }
    for comp in &to_comps[common..] {
        rel.push(comp.as_os_str());
    }
    let spec = rel.to_string_lossy().replace('\\', "/");
    if spec.starts_with('.') {
        spec
    } else {
        format!("./{spec}")
    }
}

/// 本地 Code Actions：针对 ArkTS Lint 诊断提供快速修复，并为未导入符号提供 Auto-Import。
pub fn code_actions_local(
    current_path: &Path,
    language: LanguageId,
    content: &str,
    range: TextRange,
    open_docs: &[(PathBuf, String)],
) -> Vec<CodeAction> {
    let lines: Vec<&str> = content.lines().collect();
    let mut actions = Vec::new();
    if lines.is_empty() {
        return actions;
    }
    let last_line = lines.len().saturating_sub(1) as u32;
    let start_line = range.start.line.min(last_line);
    let end_line = range.end.line.max(range.start.line).min(last_line);

    let diagnostics = lint_arkts_or_ts(current_path, language, content);
    for diag in diagnostics.iter().filter(|d| {
        let line0 = d.line.saturating_sub(1);
        line0 >= start_line && line0 <= end_line
    }) {
        let line_idx = diag.line.saturating_sub(1);
        let Some(line) = lines.get(line_idx as usize) else {
            continue;
        };
        match diag.code.as_deref() {
            Some("arkts-no-var") => {
                if let Some((sc, ec)) = find_token_span(line, "var") {
                    actions.push(single_file_action(
                        "Replace 'var' with 'let'".to_owned(),
                        "quickfix",
                        current_path,
                        line_range(line_idx, sc, ec),
                        "let",
                        true,
                    ));
                }
            }
            Some("arkts-no-loose-eq") => {
                if let Some((sc, ec, replacement)) = find_loose_eq_span(line) {
                    actions.push(single_file_action(
                        format!("Use strict equality ('{replacement}')"),
                        "quickfix",
                        current_path,
                        line_range(line_idx, sc, ec),
                        replacement,
                        true,
                    ));
                }
            }
            Some("arkts-no-any-unknown") => {
                if let Some((sc, ec)) = find_token_span(line, "any") {
                    actions.push(single_file_action(
                        "Replace 'any' with 'Object'".to_owned(),
                        "quickfix",
                        current_path,
                        line_range(line_idx, sc, ec),
                        "Object",
                        false,
                    ));
                }
            }
            Some("arkts-no-ts-ignore") => {
                let line_char_len = line.chars().count() as u32;
                actions.push(single_file_action(
                    "Remove '@ts-ignore'".to_owned(),
                    "quickfix",
                    current_path,
                    line_range(line_idx, 0, line_char_len),
                    "",
                    true,
                ));
            }
            _ => {}
        }
    }

    if let Some(word) = word_in_range(content, range) {
        let local_symbols = collect_workspace_symbols(&[(current_path.to_path_buf(), content.to_owned())]);
        let declared_here = local_symbols.iter().any(|sym| sym.name == word);
        let already_imported = content
            .lines()
            .any(|line| line.trim_start().starts_with("import") && line.contains(&word));
        if !declared_here && !already_imported {
            if let Some(sym) = open_docs
                .iter()
                .filter(|(path, _)| path.as_path() != current_path)
                .flat_map(|(path, text)| {
                    collect_workspace_symbols(&[(path.clone(), text.clone())])
                })
                .find(|sym| sym.name == word)
            {
                let spec = relative_import_specifier(current_path, &sym.file);
                if !spec.is_empty() && spec != "." {
                    actions.push(CodeAction {
                        title: format!("Import '{{ {word} }}' from '{spec}'"),
                        kind: Some("quickfix".to_owned()),
                        edit: Some(WorkspaceEdit {
                            snapshot: None,
                            file_edits: vec![FileEdit {
                                file: current_path.to_path_buf(),
                                edits: vec![TextEdit {
                                    range: TextRange::default(),
                                    new_text: format!("import {{ {word} }} from '{spec}';\n"),
                                }],
                            }],
                        }),
                        is_preferred: false,
                    });
                }
            }
        }
    }

    let mut seen = std::collections::HashSet::new();
    actions.retain(|action| seen.insert(action.title.clone()));
    actions
}

fn builtin_signature(name: &str) -> Option<SignatureInfo> {
    BUILTIN_SIGNATURES
        .iter()
        .find(|(builtin, _, _)| *builtin == name)
        .map(|(_, label, params)| SignatureInfo {
            label: (*label).to_owned(),
            documentation: Some(format!("ArkUI / ArkTS built-in '{name}'")),
            parameters: params
                .iter()
                .map(|param| ParameterInfo {
                    label: (*param).to_owned(),
                    documentation: None,
                })
                .collect(),
        })
}

fn split_params(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut current = String::new();
    let mut in_str: Option<char> = None;
    let mut escaped = false;
    for ch in raw.chars() {
        if let Some(q) = in_str {
            current.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == q {
                in_str = None;
            }
            continue;
        }
        match ch {
            '\'' | '"' | '`' => {
                in_str = Some(ch);
                current.push(ch);
            }
            '(' | '<' | '[' | '{' => {
                depth += 1;
                current.push(ch);
            }
            ')' | '>' | ']' | '}' => {
                depth -= 1;
                current.push(ch);
            }
            ',' if depth == 0 => {
                let trimmed = current.trim();
                if !trimmed.is_empty() {
                    out.push(trimmed.to_owned());
                }
                current.clear();
            }
            _ => current.push(ch),
        }
    }
    let trimmed = current.trim();
    if !trimmed.is_empty() {
        out.push(trimmed.to_owned());
    }
    out
}

fn signature_from_line(callee: &str, line: &str, file: &Path, line_idx: usize) -> Option<SignatureInfo> {
    let trimmed = line.trim();
    let needle = format!("{callee}(");
    let byte_pos = trimmed.find(&needle)?;
    if byte_pos > 0 {
        let prev = trimmed[..byte_pos].chars().next_back();
        if prev.is_some_and(is_ident) {
            return None;
        }
    }
    let open = byte_pos + callee.len();
    let chars: Vec<char> = trimmed.chars().collect();
    let open_char = trimmed[..open].chars().count();
    let mut depth = 0i32;
    let mut close_char = None;
    for (i, ch) in chars.iter().enumerate().skip(open_char) {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    close_char = Some(i);
                    break;
                }
            }
            _ => {}
        }
    }
    let close_char = close_char?;
    let params_raw: String = chars[open_char + 1..close_char].iter().collect();
    let after: String = chars[close_char + 1..].iter().collect();
    let after_trim = after.trim_start();
    let is_function_decl = trimmed.contains("function ");
    let after_ok = after_trim.starts_with('{')
        || after_trim.starts_with(':')
        || after_trim.is_empty()
        || (is_function_decl && after_trim.starts_with(';'));
    if !after_ok {
        return None;
    }
    let params = split_params(&params_raw);
    let file_name = file
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file");
    Some(SignatureInfo {
        label: format!("{callee}({params_raw})"),
        documentation: Some(format!("Declared in {file_name}:{}", line_idx + 1)),
        parameters: params
            .iter()
            .map(|param| ParameterInfo {
                label: param.clone(),
                documentation: None,
            })
            .collect(),
    })
}

fn find_signature(
    callee: &str,
    current_path: &Path,
    content: &str,
    open_docs: &[(PathBuf, String)],
) -> Option<SignatureInfo> {
    if let Some(sig) = builtin_signature(callee) {
        return Some(sig);
    }
    let mut docs = vec![(current_path.to_path_buf(), content.to_owned())];
    for (path, text) in open_docs {
        if path != current_path {
            docs.push((path.clone(), text.clone()));
        }
    }
    for (path, text) in &docs {
        for (line_idx, line) in text.lines().enumerate() {
            if let Some(sig) = signature_from_line(callee, line, path, line_idx) {
                return Some(sig);
            }
        }
    }
    None
}

fn callee_before(chars: &[char], open_idx: usize) -> Option<String> {
    let mut end = open_idx;
    while end > 0 && chars[end - 1].is_whitespace() {
        end -= 1;
    }
    let mut start = end;
    while start > 0 && is_ident(chars[start - 1]) {
        start -= 1;
    }
    if start == end {
        return None;
    }
    let name: String = chars[start..end].iter().collect();
    Some(name)
}

fn active_call(content: &str, pos: TextPosition) -> Option<(String, u32)> {
    let mut stack: Vec<(String, u32)> = Vec::new();
    for (line_idx, line) in content.lines().enumerate() {
        if line_idx > pos.line as usize {
            break;
        }
        let chars: Vec<char> = line.chars().collect();
        let limit = if line_idx == pos.line as usize {
            (pos.column as usize).min(chars.len())
        } else {
            chars.len()
        };
        let mut in_str: Option<char> = None;
        let mut escaped = false;
        let mut i = 0;
        while i < limit {
            let ch = chars[i];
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
            if ch == '\'' || ch == '"' || ch == '`' {
                in_str = Some(ch);
                i += 1;
                continue;
            }
            match ch {
                '(' => {
                    let name = callee_before(&chars, i).unwrap_or_default();
                    stack.push((name, 0));
                }
                ')' => {
                    stack.pop();
                }
                ',' => {
                    if let Some(top) = stack.last_mut() {
                        top.1 += 1;
                    }
                }
                _ => {}
            }
            i += 1;
        }
    }
    stack.pop()
}

/// 本地参数签名提示：识别光标所在最内层函数调用的签名与当前活动参数。
pub fn signature_help_local(
    current_path: &Path,
    content: &str,
    pos: TextPosition,
    open_docs: &[(PathBuf, String)],
) -> Option<SignatureHelp> {
    let (callee, active_parameter) = active_call(content, pos)?;
    if callee.is_empty() {
        return None;
    }
    let signature = find_signature(&callee, current_path, content, open_docs)?;
    Some(SignatureHelp {
        signatures: vec![signature],
        active_signature: 0,
        active_parameter,
    })
}

fn infer_literal_type(init: &str) -> Option<&'static str> {
    let s = init.trim_start();
    if s.starts_with('\'') || s.starts_with('"') || s.starts_with('`') {
        return Some("string");
    }
    if s.starts_with("true") || s.starts_with("false") {
        return Some("boolean");
    }
    let rest = s.strip_prefix('-').unwrap_or(s);
    if rest.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        let digit_len = rest
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == '.' || *c == '_')
            .count();
        let next = rest.chars().nth(digit_len);
        if next.is_none_or(|c| matches!(c, ';' | ',' | ')' | ' ' | '\t' | '\r'))
            && rest.chars().take(digit_len).any(|c| c.is_ascii_digit())
        {
            return Some("number");
        }
    }
    None
}

/// 本地内联提示：为未显式标注类型的 `const` / `let` 字面量推断类型提示。
pub fn inlay_hints_local(
    _path: &Path,
    content: &str,
    range: TextRange,
) -> Vec<InlayHint> {
    let lines: Vec<&str> = content.lines().collect();
    if lines.is_empty() {
        return Vec::new();
    }
    let last_line = lines.len().saturating_sub(1) as u32;
    let start_line = range.start.line.min(last_line);
    let end_line = range.end.line.max(range.start.line).min(last_line);
    let mut hints = Vec::new();
    for line_idx in start_line..=end_line {
        let raw = lines[line_idx as usize];
        let trimmed = raw.trim_start();
        let Some((kw, rest)) = trimmed
            .strip_prefix("const ")
            .map(|rest| ("const ", rest))
            .or_else(|| trimmed.strip_prefix("let ").map(|rest| ("let ", rest)))
        else {
            continue;
        };
        let Some(ident) = take_ident(rest) else {
            continue;
        };
        let after_ident = rest[ident.len()..].trim_start();
        if after_ident.starts_with(':') || !after_ident.starts_with('=') {
            continue;
        }
        let init = &after_ident[1..];
        let Some(ty) = infer_literal_type(init) else {
            continue;
        };
        let leading_chars = raw[..raw.len() - trimmed.len()].chars().count();
        let ident_end =
            leading_chars + kw.chars().count() + ident.chars().count();
        hints.push(InlayHint {
            position: TextPosition {
                line: line_idx,
                column: ident_end as u32,
            },
            label: format!(": {ty}"),
            kind: Some("type".to_owned()),
        });
    }
    hints
}
