//! Clang-Tidy diagnostics from clangd and the language toolchain, plus
//! quick-fix extraction for the Problems and Code Linter panels.
use crate::{LspManager, registry::Adapter};
use open_deveco_core::{Diagnostic, LanguageId, TextEdit, TextPosition, TextRange};
use std::path::Path;

pub(crate) fn cached(manager: &LspManager, path: &Path, content: &str) -> Vec<Diagnostic> {
    let Some(version) = manager.document_revision(path, content) else {
        return Vec::new();
    };
    let Some(client) = manager.active_client(Adapter::Clangd, path) else {
        return Vec::new();
    };
    let rows = client
        .diagnostics_for(path)
        .into_iter()
        .filter(|row| {
            row.code
                .as_deref()
                .is_some_and(|code| code.starts_with("clang-tidy"))
        })
        .collect::<Vec<_>>();
    if manager.document_revision(path, content) == Some(version) {
        rows
    } else {
        Vec::new()
    }
}

pub(crate) fn workspace(manager: &LspManager, root: &Path, path: &Path) -> Vec<Diagnostic> {
    let Some(tool) = manager.toolchains.get(&LanguageId::Cpp) else {
        return Vec::new();
    };
    match tool.clang_tidy_config(root, path) {
        Ok(Some(_)) => {}
        Ok(None) => return Vec::new(),
        Err(error) => {
            log::debug!("Clang-Tidy config: {error}");
            return Vec::new();
        }
    }
    let settings = manager.toolchain_settings();
    match tool.clang_tidy(root, path, &settings) {
        Ok(rows) => rows,
        Err(error) => {
            log::debug!("Clang-Tidy run failed: {error}");
            Vec::new()
        }
    }
}

fn row_range(row: &Diagnostic) -> TextRange {
    row.range.unwrap_or_else(|| {
        let start = TextPosition {
            line: row.line.saturating_sub(1),
            column: row.column.saturating_sub(1),
        };
        TextRange { start, end: start }
    })
}

fn overlaps(a: &TextRange, b: &TextRange) -> bool {
    let start_a = (a.start.line, a.start.column);
    let end_a = (a.end.line, a.end.column);
    let start_b = (b.start.line, b.start.column);
    let end_b = (b.end.line, b.end.column);
    start_a < end_b && start_b < end_a
}

/// Collect clangd quick fixes for the supplied Clang-Tidy diagnostics.
/// Actions that touch other files are ignored because batch repair applies
/// one document at a time.
pub(crate) fn fixes(manager: &LspManager, path: &Path, rows: &[Diagnostic]) -> Vec<TextEdit> {
    let Some(client) = manager.client(Adapter::Clangd, Some((path, LanguageId::Cpp))) else {
        return Vec::new();
    };
    let mut edits: Vec<TextEdit> = Vec::new();
    for row in rows {
        let range = row_range(row);
        let expected = row.code.clone();
        let accept = |diagnostic: &Diagnostic| {
            expected.as_deref().is_none_or(|code| {
                diagnostic.code.as_deref() == Some(code)
                    || diagnostic
                        .code
                        .as_deref()
                        .is_some_and(|actual| actual == "clang-tidy" || code == "clang-tidy")
            })
        };
        let actions = match client.filtered_actions(path, range, Some(&accept)) {
            Ok(actions) => actions,
            Err(error) => {
                log::debug!("Clang-Tidy actions: {error}");
                continue;
            }
        };
        let quick = actions
            .iter()
            .find(|action| {
                action.is_preferred
                    && action
                        .kind
                        .as_deref()
                        .is_none_or(|kind| kind.starts_with("quickfix"))
            })
            .or_else(|| {
                actions.iter().find(|action| {
                    action
                        .kind
                        .as_deref()
                        .is_some_and(|kind| kind.starts_with("quickfix"))
                })
            });
        let Some(action) = quick else { continue };
        let Some(edit) = &action.edit else { continue };
        for file in &edit.file_edits {
            if file.file.as_path() != path {
                continue;
            }
            for candidate in &file.edits {
                let duplicate = edits.iter().any(|existing| {
                    existing.range == candidate.range && existing.new_text == candidate.new_text
                });
                let conflict = edits
                    .iter()
                    .any(|existing| overlaps(&existing.range, &candidate.range));
                if !duplicate && !conflict {
                    edits.push(candidate.clone());
                }
            }
        }
    }
    edits.sort_by_key(|edit| (edit.range.start.line, edit.range.start.column));
    edits
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frontend_range_matching_keeps_non_overlapping_fixes_only() {
        let a = TextRange {
            start: TextPosition { line: 1, column: 0 },
            end: TextPosition { line: 1, column: 4 },
        };
        let b = TextRange {
            start: TextPosition { line: 1, column: 2 },
            end: TextPosition { line: 1, column: 6 },
        };
        let c = TextRange {
            start: TextPosition { line: 2, column: 0 },
            end: TextPosition { line: 2, column: 3 },
        };
        assert!(overlaps(&a, &b));
        assert!(!overlaps(&a, &c));
    }
}
