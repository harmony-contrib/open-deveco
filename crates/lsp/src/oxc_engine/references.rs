use std::collections::HashSet;
use std::path::{Path, PathBuf};

use open_deveco_core::{
    CoreError, CoreResult, FileEdit, LocationLink, TextEdit, TextPosition, TextRange, WorkspaceEdit,
};

use super::symbols::collect_workspace_symbols;
use super::text::extract_word_at;

fn is_ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

fn merged_docs(
    current_path: &Path,
    content: &str,
    open_docs: &[(PathBuf, String)],
) -> Vec<(PathBuf, String)> {
    let mut docs = vec![(current_path.to_path_buf(), content.to_owned())];
    for (path, text) in open_docs {
        if path != current_path {
            docs.push((path.clone(), text.clone()));
        }
    }
    docs
}

fn find_occurrences(content: &str, word: &str) -> Vec<TextRange> {
    let wchars: Vec<char> = word.chars().collect();
    if wchars.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for (line_idx, line) in content.lines().enumerate() {
        let chars: Vec<char> = line.chars().collect();
        let mut in_str: Option<char> = None;
        let mut escaped = false;
        let mut i = 0;
        while i < chars.len() {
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
            if ch == wchars[0]
                && i + wchars.len() <= chars.len()
                && chars[i..i + wchars.len()] == wchars[..]
            {
                let before_ok = i == 0 || !is_ident_char(chars[i - 1]);
                let after_ok =
                    i + wchars.len() == chars.len() || !is_ident_char(chars[i + wchars.len()]);
                if before_ok && after_ok {
                    out.push(TextRange {
                        start: TextPosition {
                            line: line_idx as u32,
                            column: i as u32,
                        },
                        end: TextPosition {
                            line: line_idx as u32,
                            column: (i + wchars.len()) as u32,
                        },
                    });
                    i += wchars.len();
                    continue;
                }
            }
            i += 1;
        }
    }
    out
}

/// 本地查找引用：在所有已打开文档（含当前缓冲）中搜索光标处符号的全词匹配。
pub fn references_local(
    current_path: &Path,
    content: &str,
    pos: TextPosition,
    include_declaration: bool,
    open_docs: &[(PathBuf, String)],
) -> Vec<LocationLink> {
    let Some(word) = extract_word_at(content, pos) else {
        return Vec::new();
    };
    let docs = merged_docs(current_path, content, open_docs);
    let declarations: HashSet<(PathBuf, u32, u32)> = if include_declaration {
        HashSet::new()
    } else {
        collect_workspace_symbols(&docs)
            .into_iter()
            .filter(|sym| sym.name == word)
            .map(|sym| (sym.file, sym.range.start.line, sym.range.start.column))
            .collect()
    };

    let mut seen = HashSet::new();
    let mut locations = Vec::new();
    for (path, text) in &docs {
        for range in find_occurrences(text, &word) {
            if !include_declaration
                && declarations.contains(&(path.clone(), range.start.line, range.start.column))
            {
                continue;
            }
            let key = (
                path.clone(),
                range.start.line,
                range.start.column,
                range.end.column,
            );
            if seen.insert(key) {
                locations.push(LocationLink {
                    file: path.clone(),
                    range,
                });
            }
        }
    }
    locations.sort_by(|a, b| {
        a.file
            .cmp(&b.file)
            .then(a.range.start.line.cmp(&b.range.start.line))
            .then(a.range.start.column.cmp(&b.range.start.column))
    });
    locations
}

fn is_valid_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_' || first == '$') {
        return false;
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
}

/// 本地符号重命名：基于引用结果生成跨文件 `WorkspaceEdit`。
pub fn rename_local(
    current_path: &Path,
    content: &str,
    pos: TextPosition,
    new_name: &str,
    open_docs: &[(PathBuf, String)],
) -> CoreResult<Option<WorkspaceEdit>> {
    if !is_valid_identifier(new_name) {
        return Err(CoreError::InvalidInput(format!(
            "invalid ArkTS symbol name '{new_name}'"
        )));
    }
    let references = references_local(current_path, content, pos, true, open_docs);
    if references.is_empty() {
        return Ok(None);
    }
    let mut file_edits: Vec<FileEdit> = Vec::new();
    for loc in references {
        let edit = TextEdit {
            range: loc.range,
            new_text: new_name.to_owned(),
        };
        if let Some(existing) = file_edits.iter_mut().find(|f| f.file == loc.file) {
            existing.edits.push(edit);
        } else {
            file_edits.push(FileEdit {
                file: loc.file,
                edits: vec![edit],
            });
        }
    }
    Ok(Some(WorkspaceEdit {
        file_edits,
        snapshot: None,
    }))
}
