//! Reorder top-level import declarations after formatting. This is only a
//! declaration sort: it never removes, merges or rewrites import specifiers,
//! unlike the separate Optimize Imports command.
use open_deveco_core::LanguageId;
use oxc_allocator::Allocator;
use oxc_ast::ast::Statement;
use oxc_parser::Parser;
use oxc_span::Span;
use std::path::Path;

struct Unit<'a> {
    start: usize,
    end: usize,
    source: &'a str,
    sortable: bool,
}

pub(super) fn sort_imports(path: &Path, language: LanguageId, text: &str) -> String {
    if !matches!(language, LanguageId::ArkTs | LanguageId::TypeScript) {
        return text.to_owned();
    }
    let arena = Allocator::default();
    let parsed = Parser::new(&arena, text, super::source_type(path, language)).parse();
    if !parsed.diagnostics.is_empty() {
        return text.to_owned();
    }
    let mut comments: Vec<Span> = parsed.program.comments.iter().map(|c| c.span).collect();
    comments.sort_unstable_by_key(|c| c.start);
    let mut units = Vec::new();
    let mut last_end = 0usize;
    for statement in &parsed.program.body {
        let Statement::ImportDeclaration(decl) = statement else {
            continue;
        };
        let decl_start = decl.span.start as usize;
        let decl_end = decl.span.end as usize;
        let side_effect = decl.specifiers.as_ref().is_none_or(|s| s.is_empty());
        let sortable = !side_effect && decl.phase.is_none() && decl.with_clause.is_none();
        let mut start = decl_start;
        let mut end = decl_end;
        // Keep leading comments attached to the declaration they document. A
        // comment chain reaching the start of the file is a file header or
        // directive (e.g. @ts-nocheck) and must not move with an import.
        let mut leading_start = None;
        while let Some(comment) = comments
            .iter()
            .rev()
            .find(|c| c.end as usize <= start && c.end as usize > last_end)
            .copied()
        {
            let gap = &text[comment.end as usize..start];
            if !gap.trim().is_empty() || gap.matches('\n').count() > 1 {
                break;
            }
            start = comment.start as usize;
            leading_start = Some(start);
        }
        if leading_start.is_some_and(|first| text[..first].trim().is_empty()) {
            start = decl_start;
        }
        while let Some(comment) = comments.iter().find(|c| c.start as usize >= end).copied() {
            let gap = &text[end..comment.start as usize];
            if !gap.trim().is_empty() || gap.contains('\n') {
                break;
            }
            end = comment.end as usize;
        }
        if start < last_end || end > text.len() || start >= end {
            continue;
        }
        let literal = decl.source.span.source_text(text);
        let source = literal
            .get(1..literal.len().saturating_sub(1))
            .unwrap_or(literal);
        units.push(Unit {
            start,
            end,
            source,
            sortable,
        });
        last_end = end;
    }
    if units.len() < 2 {
        return text.to_owned();
    }
    let adjacent = |previous: &Unit<'_>, next: &Unit<'_>| {
        let gap = &text[previous.end..next.start];
        gap.trim().is_empty() && gap.matches('\n').count() <= 1
    };
    let mut replacements: Vec<(usize, usize, String)> = Vec::new();
    let mut index = 0;
    while index < units.len() {
        let mut end = index + 1;
        while end < units.len() && adjacent(&units[end - 1], &units[end]) {
            end += 1;
        }
        let sortable: Vec<usize> = (index..end).filter(|&i| units[i].sortable).collect();
        if sortable.len() > 1 {
            let mut ordered = sortable.clone();
            ordered.sort_by(|&a, &b| units[a].source.cmp(units[b].source));
            let mut assignment: Vec<usize> = (index..end).collect();
            for (slot, source) in sortable.into_iter().zip(ordered) {
                assignment[slot - index] = source;
            }
            if assignment
                .iter()
                .enumerate()
                .any(|(slot, &source)| slot + index != source)
            {
                let start = units[index].start;
                let finish = units[end - 1].end;
                let mut replacement = String::new();
                let mut cursor = start;
                for (slot, source) in assignment.into_iter().enumerate() {
                    let target = &units[index + slot];
                    let origin = &units[source];
                    replacement.push_str(&text[cursor..target.start]);
                    replacement.push_str(&text[origin.start..origin.end]);
                    cursor = target.end;
                }
                replacements.push((start, finish, replacement));
            }
        }
        index = end;
    }
    if replacements.is_empty() {
        return text.to_owned();
    }
    let mut output = text.to_owned();
    for (start, end, replacement) in replacements.into_iter().rev() {
        output.replace_range(start..end, &replacement);
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn sorted(text: &str) -> String {
        sort_imports(Path::new("x.ts"), LanguageId::TypeScript, text)
    }

    #[test]
    fn sorts_by_source_without_removing_duplicates_or_specifiers() {
        let source = concat!(
            "import { zeta } from './zeta';\n",
            "import { alpha } from './alpha';\n",
            "import { beta } from './zeta';\n",
        );
        let output = sorted(source);
        assert_eq!(
            output,
            concat!(
                "import { alpha } from './alpha';\n",
                "import { zeta } from './zeta';\n",
                "import { beta } from './zeta';\n",
            )
        );
    }

    #[test]
    fn preserves_side_effect_import_positions_and_order() {
        let source = concat!(
            "import './first';\n",
            "import { zeta } from './zeta';\n",
            "import './second';\n",
            "import { alpha } from './alpha';\n",
        );
        assert_eq!(
            sorted(source),
            concat!(
                "import './first';\n",
                "import { alpha } from './alpha';\n",
                "import './second';\n",
                "import { zeta } from './zeta';\n",
            )
        );
        let side_effects = "import './b';\nimport './a';\n";
        assert_eq!(sorted(side_effects), side_effects);
    }

    #[test]
    fn keeps_comments_attached_and_directives_at_file_start() {
        let source = concat!(
            "// @ts-nocheck\n",
            "import { zeta } from './zeta';\n",
            "// keep with alpha\n",
            "import { alpha } from './alpha'; // trailing\n",
        );
        assert_eq!(
            sorted(source),
            concat!(
                "// @ts-nocheck\n",
                "// keep with alpha\n",
                "import { alpha } from './alpha'; // trailing\n",
                "import { zeta } from './zeta';\n",
            )
        );
    }

    #[test]
    fn ignores_unsupported_languages() {
        let source = "import { b } from './b';\nimport { a } from './a';\n";
        let expected = "import { a } from './a';\nimport { b } from './b';\n";
        assert_eq!(sorted(source), expected);
        assert_eq!(
            sort_imports(Path::new("x.ets"), LanguageId::ArkTs, source),
            expected
        );
        assert_eq!(
            sort_imports(Path::new("x.json5"), LanguageId::Json5, source),
            source
        );
    }
}
