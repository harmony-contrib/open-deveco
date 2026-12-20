use std::collections::HashMap;
use std::path::{Path, PathBuf};

use open_deveco_core::{
    CoreError, CoreResult, FileEdit, LocationLink, TextEdit, TextPosition, TextRange, WorkspaceEdit,
};

use super::imports::{load_doc_text, resolve_import_file};
use super::index::{FileSummary, related_files, resolve_export_owner};

use oxc_allocator::Allocator;
use oxc_parser::Parser;
use oxc_semantic::SemanticBuilder;
use oxc_span::GetSpan;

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

fn offset_to_range(text: &str, start: u32, end: u32) -> TextRange {
    let lines = std::iter::once(0)
        .chain(text.match_indices('\n').map(|(i, _)| i + 1))
        .collect::<Vec<_>>();
    let position = |offset: u32| {
        let at = (offset as usize).min(text.len());
        let line = lines.partition_point(|&s| s <= at) - 1;
        TextPosition {
            line: line as u32,
            column: text[lines[line]..at].encode_utf16().count() as u32,
        }
    };
    TextRange {
        start: position(start),
        end: position(end),
    }
}

/// Find re-export specifier spans (`export { Foo } from './Foo'` or `export { Foo as Bar } from './Foo'`)
/// inside `text` that point to `(owner_file, owner_name)`.
fn reexport_spans(
    file: &Path,
    text: &str,
    owner_file: &Path,
    owner_name: &str,
    summaries: &HashMap<PathBuf, FileSummary>,
    open_docs: &[(PathBuf, String)],
) -> Vec<TextRange> {
    let alloc = Allocator::default();
    let Some(lang) = open_deveco_core::LanguageId::builtin(file) else {
        return Vec::new();
    };
    let parsed = Parser::new(&alloc, text, super::source_type(file, lang)).parse();
    if parsed.fatal_error {
        return Vec::new();
    }
    let target = (owner_file.to_path_buf(), owner_name.to_owned());
    let mut out = Vec::new();
    for stmt in &parsed.program.body {
        let oxc_ast::ast::Statement::ExportFromDeclaration(exp) = stmt else {
            continue;
        };
        let Some(spec) = exp.source.value.as_str() else {
            continue;
        };
        let Some(resolved) = resolve_import_file(file, spec, open_docs) else {
            continue;
        };
        for sp in &exp.specifiers {
            let local_name = sp.local.name();
            if resolve_export_owner(&resolved, local_name.as_str(), summaries, open_docs).as_ref()
                == Some(&target)
            {
                let local_span = sp.local.span();
                out.push(offset_to_range(text, local_span.start, local_span.end));
                // If unaliased (`export { Foo } from './Foo'`), `sp.exported` shares the same span.
                let exp_span = sp.exported.span();
                if exp_span != local_span {
                    // Only push exported span when it matches owner_name (so renaming Foo keeps custom alias).
                    if sp.exported.name().as_str() == owner_name {
                        out.push(offset_to_range(text, exp_span.start, exp_span.end));
                    }
                }
            }
        }
    }
    out
}

/// Find the canonical owner `(owner_file, owner_name)` when caret sits on a re-export specifier.
fn owner_at_reexport(
    file: &Path,
    text: &str,
    offset: usize,
    summaries: &HashMap<PathBuf, FileSummary>,
    open_docs: &[(PathBuf, String)],
) -> Option<(PathBuf, String)> {
    let alloc = Allocator::default();
    let lang = open_deveco_core::LanguageId::builtin(file)?;
    let parsed = Parser::new(&alloc, text, super::source_type(file, lang)).parse();
    if parsed.fatal_error {
        return None;
    }
    for stmt in &parsed.program.body {
        let oxc_ast::ast::Statement::ExportFromDeclaration(exp) = stmt else {
            continue;
        };
        let Some(spec) = exp.source.value.as_str() else {
            continue;
        };
        for sp in &exp.specifiers {
            let local_span = sp.local.span();
            let exp_span = sp.exported.span();
            let hit = (local_span.start as usize..=local_span.end as usize).contains(&offset)
                || (exp_span.start as usize..=exp_span.end as usize).contains(&offset);
            if hit && let Some(resolved) = resolve_import_file(file, spec, open_docs) {
                return resolve_export_owner(
                    &resolved,
                    sp.local.name().as_str(),
                    summaries,
                    open_docs,
                );
            }
        }
    }
    None
}

/// Workspace-aware references across opened and unopened files, following `export * from`
/// and `export { X } from` re-exports (such as `Index.ets`).
pub(crate) fn references_in_workspace(
    current_path: &Path,
    content: &str,
    pos: TextPosition,
    include_declaration: bool,
    open_docs: &[(PathBuf, String)],
    summaries: &HashMap<PathBuf, FileSummary>,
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

    let (owner_file, owner_name) = if let Some(local) = binding(
        current_path,
        content,
        word,
        Some(offset),
        include_declaration,
    ) {
        append(current_path, local.ranges);
        if let Some(spec) = local.imported {
            let Some(resolved) = resolve_import_file(current_path, &spec, open_docs) else {
                return locations;
            };
            // Determine original imported name in case of `import { Orig as Local }`.
            let imported_name = summaries
                .get(current_path)
                .and_then(|s| s.imports.iter().find(|i| i.local == word))
                .map_or(word, |i| i.imported.as_str());
            let Some(owner) = resolve_export_owner(&resolved, imported_name, summaries, open_docs)
            else {
                return locations;
            };
            owner
        } else if local.exported
            || summaries
                .get(current_path)
                .is_some_and(|s| s.exports.values().any(|v| v == word))
        {
            (current_path.to_owned(), word.to_owned())
        } else {
            return locations;
        }
    } else if let Some(owner) =
        owner_at_reexport(current_path, content, offset, summaries, open_docs)
    {
        owner
    } else {
        let matches = find_occurrences(content, word);
        if matches.iter().any(|r| {
            r.start.line == pos.line && (r.start.column..=r.end.column).contains(&pos.column)
        }) {
            append(current_path, matches);
        }
        return locations;
    };

    let candidates = related_files(&owner_file, &owner_name, summaries, open_docs);
    for file in candidates {
        let text = if file == current_path {
            Some(content.to_owned())
        } else {
            load_doc_text(&file, open_docs)
        };
        let Some(text) = text else {
            continue;
        };
        if !text.contains(&owner_name) {
            continue;
        }
        if file != current_path {
            // Direct declaration / local usage of owner symbol or unaliased import.
            if let Some(other) = binding(&file, &text, &owner_name, None, include_declaration) {
                let is_owner = file == owner_file && other.exported;
                let imports_owner = other.imported.as_deref().is_some_and(|spec| {
                    resolve_import_file(&file, spec, open_docs)
                        .and_then(|src| {
                            resolve_export_owner(&src, &owner_name, summaries, open_docs)
                        })
                        .as_ref()
                        == Some(&(owner_file.clone(), owner_name.clone()))
                });
                if is_owner || imports_owner {
                    append(&file, other.ranges);
                }
            }
        }
        // Always include re-export specifiers pointing at the owner symbol (including in Index.ets).
        let reexp = reexport_spans(&file, &text, &owner_file, &owner_name, summaries, open_docs);
        if !reexp.is_empty() {
            append(&file, reexp);
        }
    }

    locations.sort_by(|a, b| {
        a.file
            .cmp(&b.file)
            .then(a.range.start.line.cmp(&b.range.start.line))
            .then(a.range.start.column.cmp(&b.range.start.column))
    });
    locations.dedup_by(|a, b| a.file == b.file && a.range == b.range);
    locations
}

/// Workspace-aware rename across opened and unopened files, following re-exports.
pub(crate) fn rename_in_workspace(
    current_path: &Path,
    content: &str,
    pos: TextPosition,
    new_name: &str,
    open_docs: &[(PathBuf, String)],
    summaries: &HashMap<PathBuf, FileSummary>,
) -> CoreResult<Option<WorkspaceEdit>> {
    if !is_valid_identifier(new_name) {
        return Err(CoreError::InvalidInput(format!(
            "invalid ArkTS symbol name '{new_name}'"
        )));
    }
    let references =
        references_in_workspace(current_path, content, pos, true, open_docs, summaries);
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
