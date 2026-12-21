use std::path::{Path, PathBuf};

use open_deveco_core::{
    CoreError, CoreResult, FileEdit, LocationLink, TextEdit, TextPosition, TextRange, WorkspaceEdit,
};

use super::imports::load_doc_text;
use super::index::{
    Snapshot,
    owners::{Owner, contains, word_at},
};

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
    imported: bool,
    root: bool,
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
        let imported = parsed
            .module_record
            .import_entries
            .iter()
            .any(|i| i.local_name.span == definition);
        return Some(Binding {
            ranges,
            imported,
            root,
        });
    }
    None
}

pub(super) fn import_binding(file: &Path, text: &str, name: &str, at: usize) -> bool {
    binding(file, text, name, Some(at), false).is_some_and(|b| b.imported)
}

fn member_after(text: &str, at: TextPosition) -> Option<(&str, TextRange)> {
    let after = text[crate::text::offset_at(text, at)..].trim_start();
    let tail = after
        .strip_prefix("?.")
        .or_else(|| after.strip_prefix('.'))?
        .trim_start();
    let name = tail.split(|c| !is_ident_char(c)).next()?;
    let start = text.len() - tail.len();
    (!name.is_empty()).then(|| {
        (
            name,
            crate::text::range_of(text, &(start..start + name.len())),
        )
    })
}

#[derive(Clone, Copy)]
enum Purpose {
    References(bool),
    Rename,
}

fn linked(
    current: &Path,
    content: &str,
    pos: TextPosition,
    purpose: Purpose,
    docs: &[(PathBuf, String)],
    index: &Snapshot,
) -> Vec<LocationLink> {
    let Some((word, start)) = word_at(content, pos) else {
        return vec![];
    };
    let rename = matches!(purpose, Purpose::Rename);
    let declarations = !matches!(purpose, Purpose::References(false));
    let mut locations = Vec::new();
    let mut append = |file: &Path, ranges: Vec<TextRange>| {
        locations.extend(ranges.into_iter().map(|range| LocationLink {
            file: file.into(),
            range,
        }))
    };
    let Some(summary) = index.file(current) else {
        return vec![];
    };
    let local = binding(current, content, word, Some(start), declarations);
    // Renaming a local alias changes just that binding, not the public API.
    if rename
        && let Some(local) = &local
        && local.imported
        && summary
            .imports
            .iter()
            .any(|i| i.local == word && (i.is_namespace || i.is_default || i.original != i.alias))
    {
        append(current, local.ranges.clone());
        return locations;
    }
    let owner = if let Some(id) = index.external_at(current, content, pos) {
        id
    } else if let Some(local) = local {
        append(current, local.ranges);
        if !local.root || local.imported || !summary.exports.values().any(|v| v == word) {
            return locations;
        }
        Owner::local(current, word)
    } else if let Some(decl) = summary.declarations.iter().find(|d| contains(d.range, pos)) {
        Owner {
            file: current.into(),
            name: decl.name.clone(),
            parent: decl.parent.clone(),
        }
    } else {
        let matches = find_occurrences(content, word);
        if matches.iter().any(|r| contains(*r, pos)) {
            append(current, matches);
        }
        return locations;
    };
    if rename && !index.editable(&owner.file) {
        return vec![];
    }

    // Only load consumers of the selected binding. A differently named
    // alias and a default import may not contain the original name at all.
    for (file, summary) in index.files() {
        if rename && !index.editable(file) {
            continue;
        }
        let source = || {
            if current == file {
                Some(content.to_owned())
            } else {
                load_doc_text(file, docs)
            }
        };
        if file == owner.file {
            if declarations && let Some(def) = index.declaration(&owner) {
                append(file, vec![def.range]);
            }
            if owner.parent.is_none()
                && let Some(text) = source()
                && let Some(local) = binding(file, &text, &owner.name, None, declarations)
            {
                append(file, local.ranges);
            }
        }
        for item in &summary.reexports {
            if let Some(target) = index.resolve(file, &item.specifier)
                && index.owner(&target, &item.local).as_ref() == Some(&owner)
                && (!rename || item.local == owner.name)
            {
                append(file, vec![item.original]);
                if !rename && declarations {
                    append(file, vec![item.alias]);
                }
            }
        }
        for import in &summary.imports {
            if import.is_namespace || owner.parent.is_some() {
                let Some(target) = index.resolve(file, &import.specifier) else {
                    continue;
                };
                if import.is_namespace {
                    if index.file(&target).is_none_or(|t| {
                        t.star_reexports.is_empty()
                            && t.reexports.is_empty()
                            && !t.exports.values().any(|name| name == &owner.name)
                            && !t.exports.contains_key(&owner.name)
                    }) {
                        continue;
                    }
                } else {
                    let Some(ns) = index.owner(&target, &import.imported) else {
                        continue;
                    };
                    if ns.file != owner.file || Some(&ns.name) != owner.parent.as_ref() {
                        continue;
                    }
                }
                let Some(text) = source() else { continue };
                let Some(local) = binding(file, &text, &import.local, None, false) else {
                    continue;
                };
                for range in local.ranges {
                    if let Some((name, member)) = member_after(&text, range.end)
                        && (!rename || name == owner.name)
                        && index.imported(file, import, Some(name)).as_ref() == Some(&owner)
                    {
                        append(file, vec![member])
                    }
                }
            } else if index.imported(file, import, None).as_ref() == Some(&owner) {
                if rename && (import.is_default || import.imported != owner.name) {
                    continue;
                }
                if !import.is_default && import.original != import.alias {
                    append(file, vec![import.original]);
                    if rename {
                        continue;
                    }
                }
                if let Some(text) = source()
                    && let Some(local) = binding(file, &text, &import.local, None, declarations)
                    && local.imported
                {
                    append(file, local.ranges);
                }
            }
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

pub(crate) fn references_in_workspace(
    current: &Path,
    text: &str,
    pos: TextPosition,
    include: bool,
    docs: &[(PathBuf, String)],
    index: &Snapshot,
) -> Vec<LocationLink> {
    linked(
        current,
        text,
        pos,
        Purpose::References(include),
        docs,
        index,
    )
}

pub(crate) fn rename_in_workspace(
    current: &Path,
    text: &str,
    pos: TextPosition,
    name: &str,
    docs: &[(PathBuf, String)],
    index: &Snapshot,
) -> CoreResult<Option<WorkspaceEdit>> {
    if !is_valid_identifier(name) {
        return Err(CoreError::InvalidInput(format!(
            "invalid ArkTS symbol name '{name}'"
        )));
    }
    if !index.editable(current) {
        return Ok(None);
    }
    let locations = linked(current, text, pos, Purpose::Rename, docs, index);
    if locations.is_empty() {
        return Ok(None);
    }
    let mut file_edits: Vec<FileEdit> = Vec::new();
    for loc in locations {
        let edit = TextEdit {
            range: loc.range,
            new_text: name.into(),
        };
        if let Some(last) = file_edits.last_mut().filter(|e| e.file == loc.file) {
            last.edits.push(edit);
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
    let snapshot = Snapshot::buffers(open_docs, Some((current_path, content)));
    references_in_workspace(
        current_path,
        content,
        pos,
        include_declaration,
        open_docs,
        &snapshot,
    )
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
    let snapshot = Snapshot::buffers(open_docs, Some((current_path, content)));
    rename_in_workspace(current_path, content, pos, new_name, open_docs, &snapshot)
}
