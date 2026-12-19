use std::path::{Path, PathBuf};

use open_deveco_core::{
    CoreError, CoreResult, FileEdit, LocationLink, TextEdit, TextPosition, TextRange, WorkspaceEdit,
};

use super::imports::resolve_import_file;

use oxc_allocator::Allocator;
use oxc_parser::Parser;
use oxc_semantic::SemanticBuilder;

fn is_ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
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
                            column: chars[..i].iter().map(|c| c.len_utf16() as u32).sum(),
                        },
                        end: TextPosition {
                            line: line_idx as u32,
                            column: chars[..i + wchars.len()]
                                .iter()
                                .map(|c| c.len_utf16() as u32)
                                .sum(),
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

struct Binding {
    ranges: Vec<TextRange>,
    imported: Option<String>,
    exported: bool,
}

/// With a caret select its exact declaration, including block-local
/// shadowing. Other documents may contribute only a matching root binding.
fn binding(
    path: &Path,
    text: &str,
    word: &str,
    caret: Option<usize>,
    declarations: bool,
) -> Option<Binding> {
    let alloc = Allocator::default();
    let lang = open_deveco_core::LanguageId::builtin(path)?;
    let parsed = Parser::new(&alloc, text, super::source_type(path, lang)).parse();
    if parsed.fatal_error {
        return None;
    }
    let sem = SemanticBuilder::new()
        .with_build_nodes(true)
        .build(&parsed.program)
        .semantic;
    let scope = sem.scoping();
    for id in scope
        .symbol_ids()
        .filter(|&id| scope.symbol_name(id) == word)
    {
        let root = scope.symbol_scope_id(id) == scope.root_scope_id();
        if caret.is_none() && !root {
            continue;
        }
        let definition = scope.symbol_span(id);
        let declared = std::iter::once(definition)
            .chain(scope.symbol_redeclarations(id).iter().map(|d| d.span));
        let references = sem
            .symbol_references(id)
            .map(|r| sem.reference_span(r))
            .collect::<Vec<_>>();
        if let Some(offset) = caret
            && !declared
                .clone()
                .chain(references.iter().copied())
                .any(|s| (s.start as usize..=s.end as usize).contains(&offset))
        {
            continue;
        }
        let lines = std::iter::once(0)
            .chain(text.match_indices('\n').map(|(i, _)| i + 1))
            .collect::<Vec<_>>();
        let position = |offset: u32| {
            let at = offset as usize;
            let line = lines.partition_point(|&start| start <= at) - 1;
            TextPosition {
                line: line as u32,
                column: text[lines[line]..at].encode_utf16().count() as u32,
            }
        };
        let mut ranges = declared
            .filter(|_| declarations)
            .chain(references)
            .filter(|span| span.source_text(text) == word)
            .map(|s| TextRange {
                start: position(s.start),
                end: position(s.end),
            })
            .collect::<Vec<_>>();
        ranges.sort_by_key(|r| (r.start.line, r.start.column));
        ranges.dedup();
        let module = &parsed.module_record;
        let imported = module
            .import_entries
            .iter()
            .find(|e| {
                e.local_name.span == definition
                    && !e.import_name.is_default()
                    && !e.import_name.is_namespace_object()
            })
            .map(|e| e.module_request.name.to_string());
        return Some(Binding {
            ranges,
            imported,
            exported: root && module.exported_bindings.contains_key(word),
        });
    }
    None
}

pub fn references_local(
    current_path: &Path,
    content: &str,
    pos: TextPosition,
    include_declaration: bool,
    open_docs: &[(PathBuf, String)],
) -> Vec<LocationLink> {
    let Ok(offsets) = TextRange::byte_ranges(
        content,
        [TextRange {
            start: pos,
            end: pos,
        }],
    ) else {
        return vec![];
    };
    let offset = offsets[0].start;
    let left = content[..offset]
        .rsplit(|c| !is_ident_char(c))
        .next()
        .unwrap_or_default();
    let right = content[offset..]
        .split(|c| !is_ident_char(c))
        .next()
        .unwrap_or_default();
    let word = &content[offset - left.len()..offset + right.len()];
    if word.is_empty() {
        return vec![];
    }
    let mut locations = Vec::new();
    let mut append = |file: &Path, ranges: Vec<TextRange>| {
        locations.extend(ranges.into_iter().map(|range| LocationLink {
            file: file.to_owned(),
            range,
        }))
    };
    let Some(local) = binding(
        current_path,
        content,
        word,
        Some(offset),
        include_declaration,
    ) else {
        // ArkUI member expressions do not always have a lexical binding.
        // Never expand this fallback to unrelated open tabs.
        let matches = find_occurrences(content, word);
        if matches.iter().any(|r| {
            r.start.line == pos.line && (r.start.column..=r.end.column).contains(&pos.column)
        }) {
            append(current_path, matches);
        }
        return locations;
    };
    append(current_path, local.ranges);
    let owner = if let Some(spec) = local.imported {
        resolve_import_file(current_path, &spec, open_docs)
    } else {
        local.exported.then(|| current_path.to_owned())
    };
    if let Some(owner) = owner {
        for (path, text) in open_docs {
            if path == current_path || !text.contains(word) {
                continue;
            }
            let Some(other) = binding(path, text, word, None, include_declaration) else {
                continue;
            };
            if (path == &owner && other.exported)
                || other
                    .imported
                    .as_deref()
                    .and_then(|spec| resolve_import_file(path, spec, open_docs))
                    .as_ref()
                    == Some(&owner)
            {
                append(path, other.ranges)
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
