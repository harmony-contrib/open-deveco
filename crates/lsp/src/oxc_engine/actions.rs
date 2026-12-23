use std::path::{Component, Path, PathBuf};

use open_deveco_core::{
    CodeAction, FileEdit, InlayHint, LanguageId, ParameterInfo, SignatureHelp, SignatureInfo,
    TextEdit, TextPosition, TextRange, WorkspaceEdit,
};

use super::index::Snapshot;
use super::text::take_ident;
use super::{lint::inspect_with_rtl, policy::Policy};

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

pub(super) fn relative_import_specifier(current_path: &Path, target: &Path) -> String {
    let from_dir = current_path.parent().unwrap_or_else(|| Path::new(""));
    let mut target_no_ext = target.with_extension("");
    if target_no_ext.extension().is_some_and(|e| e == "d") {
        target_no_ext.set_extension("");
    }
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
    configured_actions(
        current_path,
        language,
        content,
        range,
        &Snapshot::buffers(open_docs, Some((current_path, content))),
        &Policy::default(),
        false,
    )
}

pub(crate) fn configured_actions(
    current_path: &Path,
    language: LanguageId,
    content: &str,
    range: TextRange,
    snapshot: &Snapshot,
    policy: &Policy,
    rtl: bool,
) -> Vec<CodeAction> {
    let mut actions = Vec::new();
    let report = inspect_with_rtl(current_path, language, content, policy, false, rtl);
    for fix in &report.fixes {
        let line = fix.edit.range.start.line;
        if (range.start.line..=range.end.line).contains(&line) {
            let title = format!(
                "{} ({}:{})",
                fix.title,
                line + 1,
                fix.edit.range.start.column + 1
            );
            actions.push(single_file_action(
                title,
                "quickfix",
                current_path,
                fix.edit.range,
                &fix.edit.new_text,
                fix.automatic,
            ));
        }
    }

    actions.extend(
        report
            .diagnostics
            .iter()
            .filter_map(|row| report.directives.action(current_path, content, row, range)),
    );
    actions.extend(snapshot.actions(current_path, content, range));
    actions.extend(editor_intentions(current_path, content, language, range));
    if !report.fixes.is_empty()
        && let Ok(after) = crate::source::apply_code_style(current_path, content)
    {
        actions.push(document_action(
            "Apply Code Linter Code Style".into(),
            "source.style",
            current_path,
            content,
            &after,
        ));
    }
    let mut seen = std::collections::HashSet::new();
    actions.retain(|action| seen.insert(action.title.clone()));
    actions
}

fn document_action(
    title: String,
    kind: &'static str,
    file: &Path,
    content: &str,
    after: &str,
) -> CodeAction {
    let end = crate::text::position_at(content, content.len());
    single_file_action(
        title,
        kind,
        file,
        TextRange {
            start: TextPosition::default(),
            end,
        },
        after,
        false,
    )
}

fn editor_intentions(
    current_path: &Path,
    content: &str,
    language: LanguageId,
    range: TextRange,
) -> Vec<CodeAction> {
    if !matches!(language, LanguageId::ArkTs | LanguageId::TypeScript) {
        return Vec::new();
    }
    let Ok(bytes) = TextRange::byte_ranges(content, [range]) else {
        return Vec::new();
    };
    let sel = bytes[0].clone();
    // For a caret only an empty target is meaningful; wrapping selections
    // still requires a complete ArkUI expression.
    let target = if sel.is_empty() {
        sel.start..sel.start
    } else {
        sel.clone()
    };
    let mut actions = Vec::new();
    if let Ok(options) = crate::source::wrap_options(current_path, content, target.clone()) {
        for option in options {
            if let Ok(after) =
                crate::source::apply_wrap(current_path, content, target.clone(), &option.key)
            {
                actions.push(document_action(
                    format!("Wrap With {}", option.label),
                    "refactor.rewrite",
                    current_path,
                    content,
                    &after,
                ));
            }
        }
        if let Ok(after) = crate::source::remove_wrap(current_path, content, target.clone()) {
            actions.push(document_action(
                "Remove Wrap".into(),
                "refactor.rewrite",
                current_path,
                content,
                &after,
            ));
        }
        return actions;
    }
    if let Ok(after) = crate::source::generate_doc(current_path, content, target.start) {
        actions.push(document_action(
            "Generate ArkTSDoc".into(),
            "source.docs",
            current_path,
            content,
            &after,
        ));
    }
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

fn signature_from_line(
    callee: &str,
    line: &str,
    file: &Path,
    line_idx: usize,
) -> Option<SignatureInfo> {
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
        || (is_function_decl && after_trim.is_empty())
        || (is_function_decl && after_trim.starts_with(';'));
    if !after_ok {
        return None;
    }
    let params = split_params(&params_raw);
    let file_name = file.file_name().and_then(|n| n.to_str()).unwrap_or("file");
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

fn find_signatures(
    callee: &str,
    current_path: &Path,
    content: &str,
    open_docs: &[(PathBuf, String)],
) -> Vec<SignatureInfo> {
    if let Some(sig) = builtin_signature(callee) {
        return vec![sig];
    }
    // Keep overloads within a single source. A similarly named function
    // in a different module does not extend this overload set.
    let docs = std::iter::once((current_path, content)).chain(
        open_docs
            .iter()
            .filter(|(path, _)| path != current_path)
            .map(|(p, s)| (p.as_path(), s.as_str())),
    );
    for (path, text) in docs {
        let mut found = Vec::<SignatureInfo>::new();
        for (line_idx, line) in text.lines().enumerate() {
            if let Some(sig) = signature_from_line(callee, line, path, line_idx)
                && !found.iter().any(|other| other.label == sig.label)
            {
                found.push(sig);
            }
        }
        if !found.is_empty() {
            return found;
        }
    }
    vec![]
}

fn callee_before(chars: &[char], open_idx: usize) -> Option<(String, usize)> {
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
    Some((name, start))
}

fn active_call(content: &str, pos: TextPosition) -> Option<(String, u32, TextPosition)> {
    let mut stack: Vec<(String, u32, TextPosition)> = Vec::new();
    for (line_idx, line) in content.lines().enumerate() {
        if line_idx > pos.line as usize {
            break;
        }
        let chars: Vec<char> = line.chars().collect();
        let limit = if line_idx == pos.line as usize {
            let mut units = 0;
            chars
                .iter()
                .take_while(|ch| {
                    units += ch.len_utf16();
                    units <= pos.column as usize
                })
                .count()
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
                    let (name, start) =
                        callee_before(&chars, i).unwrap_or_else(|| (String::new(), 0));
                    let column = chars[..start].iter().map(|c| c.len_utf16() as u32).sum();
                    stack.push((
                        name,
                        0,
                        TextPosition {
                            line: line_idx as u32,
                            column,
                        },
                    ));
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
    let (callee, active_parameter, _) = active_call(content, pos)?;
    if callee.is_empty() {
        return None;
    }
    let signatures = find_signatures(&callee, current_path, content, open_docs);
    (!signatures.is_empty()).then_some(SignatureHelp {
        signatures,
        active_signature: 0,
        active_parameter,
    })
}

fn signature_from_declaration(
    callee: &str,
    signature: &str,
    file: &Path,
    line: u32,
    docs: &crate::source::docs::DocComment,
) -> Option<SignatureInfo> {
    let trimmed = signature.trim().trim_end_matches([';', '{']).trim();
    let open = trimmed.find(&format!("{callee}("))? + callee.len();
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
    let params = split_params(&params_raw);
    let file_name = file.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    Some(SignatureInfo {
        label: trimmed.to_owned(),
        documentation: if docs.summary.is_empty() {
            Some(format!("Declared in {file_name}:{line}"))
        } else {
            Some(docs.summary.clone())
        },
        parameters: params
            .iter()
            .map(|param| {
                let name = param
                    .trim_start()
                    .split([':', '?', ' '])
                    .next()
                    .unwrap_or_default();
                ParameterInfo {
                    label: param.clone(),
                    documentation: docs
                        .parameters
                        .iter()
                        .find(|(key, _)| key.as_str() == name)
                        .map(|(_, detail)| detail.clone()),
                }
            })
            .collect(),
    })
}

/// Parameter Info for declarations resolved through the workspace/SDK index
/// (including SDK methods and overload sets).
pub(crate) fn signature_help_indexed(
    current_path: &Path,
    content: &str,
    pos: TextPosition,
    open_docs: &[(PathBuf, String)],
    index: &Snapshot,
) -> Option<SignatureHelp> {
    let (callee, active_parameter, call_pos) = active_call(content, pos)?;
    if callee.is_empty() {
        return None;
    }
    let owner = index
        .at(current_path, content, call_pos)
        .filter(|owner| index.declaration(owner).is_some())
        .or_else(|| index.declaration_at(current_path, call_pos))
        .or_else(|| {
            let symbol = index
                .symbols(&callee)
                .into_iter()
                .find(|symbol| symbol.name.eq_ignore_ascii_case(&callee))?;
            index.declaration_at(&symbol.file, symbol.range.start)
        })?;
    let first = index.declaration(&owner)?;
    let text = if owner.file == current_path {
        content.to_owned()
    } else if let Some((_, text)) = open_docs.iter().find(|(file, _)| file == &owner.file) {
        text.clone()
    } else {
        super::index::read(&owner.file).unwrap_or_default()
    };
    let mut overloads = index.overloads(&owner.file, &first.name, first.parent.as_deref());
    if overloads.is_empty() {
        overloads.push(first);
    }
    let mut signatures = Vec::new();
    for declaration in overloads {
        let docs = TextRange::byte_ranges(&text, [declaration.full])
            .ok()
            .and_then(|bytes| crate::source::docs::doc_comment_before(&text, bytes[0].start))
            .map(crate::source::docs::parse_doc_comment)
            .unwrap_or_default();
        if let Some(signature) = signature_from_declaration(
            &declaration.name,
            &declaration.signature,
            &owner.file,
            declaration.range.start.line + 1,
            &docs,
        ) && !signatures
            .iter()
            .any(|existing: &SignatureInfo| existing.label == signature.label)
        {
            signatures.push(signature);
        }
    }
    (!signatures.is_empty()).then_some(SignatureHelp {
        signatures,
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
pub fn inlay_hints_local(_path: &Path, content: &str, range: TextRange) -> Vec<InlayHint> {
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
        let ident_end = leading_chars + kw.chars().count() + ident.chars().count();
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
