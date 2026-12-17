//! Resolve guest proposals against exactly the immutable buffers sent to the
//! provider. All verification finishes before any editor buffer is modified.
use super::{Scope, invalid};
use crate::{manager::LspManager, plugin::DOCUMENT_URI};
use open_deveco_core::{
    CoreError, CoreResult, FileEdit, LanguageId, SyntaxService, TextEdit, TextPosition, TextRange,
    WorkspaceEdit,
    plugin::{
        Catalog, Request, psi,
        refactor::{self, DOCUMENT_LIMIT, Document, Input, Plan, Provider},
    },
};
use std::{ops::Range, path::Path};

fn grammar(path: &Path, catalog: &Catalog, syntax: &dyn SyntaxService) -> CoreResult<String> {
    if LanguageId::from_path(path, catalog) == LanguageId::Plugin
        && let Some(lang) = catalog
            .language_for_path(path)
            .filter(|l| !l.grammar.is_empty())
    {
        return Ok(format!("plugin:{}", lang.id));
    }
    syntax
        .language_for_path(path)
        .map(str::to_owned)
        .ok_or_else(|| {
            CoreError::InvalidInput("A Tree-sitter grammar is required for refactoring".into())
        })
}

impl LspManager {
    pub(crate) fn plan_refactoring(
        &self,
        path: &Path,
        content: &str,
        provider: &str,
        range: TextRange,
        parameter: &str,
    ) -> CoreResult<WorkspaceEdit> {
        let service = self.plugins.service.as_deref().ok_or_else(invalid)?;
        let catalog = service.catalog();
        let syntax = self.plugins.syntax.as_deref().ok_or_else(invalid)?;
        let extension = catalog
            .contributions(refactor::POINT, 1)
            .find(|e| e.executable && e.id == provider)
            .ok_or_else(invalid)?;
        let spec: Provider =
            serde_json::from_value(extension.config.clone()).map_err(|_| invalid())?;
        let index = catalog
            .languages
            .iter()
            .position(|l| {
                l.plugin_id == extension.plugin_id
                    && l.id == spec.language
                    && l.providers.iter().any(|p| p == "refactor")
            })
            .ok_or_else(invalid)?;
        let document = self.provider_document(path, content, catalog.clone(), index)?;
        let scope = document.scope("refactor")?;
        let root = scope.snapshot.root.as_deref().ok_or_else(invalid)?;
        if !service.workspace_matches(root, catalog.generation) || content.len() > DOCUMENT_LIMIT {
            return Err(invalid());
        }
        self.validate_plugin_snapshot(&scope.snapshot)?;
        let selection = TextRange::byte_ranges(content, [range])?.remove(0);
        let mut documents = Vec::new();
        // Scope orders the original paths, not the stringified ordinals.
        for i in 0..scope.uris.len() - 1 {
            let uri = format!("open-deveco:document-{i}");
            let path = scope.uris.get(&uri).ok_or_else(invalid)?;
            let text = &scope.snapshot.documents.get(path).ok_or_else(invalid)?.1;
            if text.len() > DOCUMENT_LIMIT {
                return Err(invalid());
            }
            documents.push(Document {
                uri,
                text: text.clone(),
                syntax: grammar(path, &catalog, syntax)?,
            });
        }
        let input = Input {
            syntax: grammar(path, &catalog, syntax)?,
            selection,
            parameter: parameter.to_owned(),
            documents,
        };
        let response = service
            .invoke(Request {
                kind: "refactor".into(),
                command: extension.id.clone(),
                language: spec.language,
                generation: catalog.generation,
                text: content.to_owned(),
                data: serde_json::to_value(input).map_err(|_| invalid())?,
                ..Default::default()
            })
            .map_err(CoreError::ProcessFailed)?;
        let plan: Plan = serde_json::from_value(response.data)
            .map_err(|e| CoreError::InvalidInput(e.to_string()))?;
        let edit = scope.resolve(plan, &catalog, syntax)?;
        self.validate_plugin_snapshot(&scope.snapshot)?;
        Ok(edit)
    }
}

impl Scope {
    fn resolve(
        &self,
        plan: Plan,
        catalog: &Catalog,
        syntax: &dyn SyntaxService,
    ) -> CoreResult<WorkspaceEdit> {
        if !plan.conflicts.is_empty() {
            let message = plan
                .conflicts
                .into_iter()
                .take(8)
                .map(|s| s.chars().take(256).collect::<String>())
                .collect::<Vec<_>>()
                .join("\n");
            return Err(CoreError::InvalidInput(message));
        }
        if plan.changes.is_empty() || plan.changes.len() > self.uris.len() {
            return Err(invalid());
        }
        let mut edit = WorkspaceEdit::default();
        let mut seen = std::collections::BTreeSet::new();
        let mut total = 0;
        for change in plan.changes {
            let path = self.uris.get(&change.uri).ok_or_else(invalid)?;
            if !seen.insert(path)
                || (!self.workspace && change.uri != DOCUMENT_URI)
                || change.psi.is_empty() == change.replacements.is_empty()
            {
                return Err(invalid());
            }
            let text = &self.snapshot.documents.get(path).ok_or_else(invalid)?.1;
            let language = grammar(path, catalog, syntax)?;
            let spans = if change.psi.is_empty() {
                change
                    .replacements
                    .into_iter()
                    .map(|r| (r.range, r.text))
                    .collect()
            } else {
                let tree = syntax.syntax_tree(&language, text)?;
                psi::resolve(text, &tree, &change.psi).map_err(CoreError::InvalidInput)?
            };
            total += spans.len();
            if total > 1024 {
                return Err(invalid());
            }
            let edits = to_utf16(text, spans)?;
            let result = TextEdit::apply_all(text, &edits)?;
            if result == *text || result.len() > DOCUMENT_LIMIT {
                return Err(invalid());
            }
            if syntax
                .structure(&language, path, &result)?
                .has_syntax_errors
            {
                return Err(CoreError::InvalidInput(
                    "Refactoring would leave a syntax error".into(),
                ));
            }
            edit.file_edits.push(FileEdit {
                file: path.clone(),
                edits,
            });
        }
        self.bind_edit(&mut edit)?;
        Ok(edit)
    }
}

/// Convert a sorted batch in one pass. An offset inside a CRLF or UTF-8
/// codepoint cannot be represented by the editor and invalidates the plan.
fn to_utf16(text: &str, mut spans: Vec<(Range<usize>, String)>) -> CoreResult<Vec<TextEdit>> {
    if spans.is_empty() || spans.len() > 256 {
        return Err(invalid());
    }
    spans.sort_by_key(|(r, _)| (r.start, r.end));
    let mut last = 0;
    let mut pos = TextPosition::default();
    let mut advance = |byte: usize| -> CoreResult<TextPosition> {
        let part = text.get(last..byte).ok_or_else(invalid)?;
        if byte > 0
            && text.as_bytes()[byte - 1] == b'\r'
            && text.as_bytes().get(byte) == Some(&b'\n')
        {
            return Err(invalid());
        }
        for c in part.chars() {
            if c == '\n' {
                pos.line += 1;
                pos.column = 0;
            } else {
                pos.column += c.len_utf16() as u32;
            }
        }
        last = byte;
        Ok(pos)
    };
    let mut previous = None;
    spans
        .into_iter()
        .map(|(r, new_text)| {
            if previous.replace(r.start) == Some(r.start) {
                return Err(invalid());
            }
            let range = TextRange {
                start: advance(r.start)?,
                end: advance(r.end)?,
            };
            Ok(TextEdit { range, new_text })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn refactoring_rejects_conflicts_foreign_targets_and_syntax_errors() {
        use open_deveco_core::{
            SyntaxStructure, WorkspaceEditSnapshot,
            plugin::refactor::{Change, Replacement},
        };
        struct Check;
        impl SyntaxService for Check {
            fn language_for_path(&self, _: &Path) -> Option<&'static str> {
                Some("typescript")
            }
            fn structure(&self, _: &str, _: &Path, text: &str) -> CoreResult<SyntaxStructure> {
                Ok(SyntaxStructure {
                    has_syntax_errors: text.contains('('),
                    ..Default::default()
                })
            }
        }
        let path = Path::new("main.ts").to_owned();
        let scope = Scope {
            workspace: false,
            uris: [(DOCUMENT_URI.to_owned(), path.clone())].into(),
            snapshot: std::sync::Arc::new(WorkspaceEditSnapshot {
                documents: [(path, (1, "const value = 1;".into()))].into(),
                root: None,
                generation: 1,
                inventory_revision: None,
            }),
        };
        let proposal = |uri: &str, text: &str| Plan {
            changes: vec![Change::text(
                uri,
                vec![Replacement {
                    range: 14..15,
                    text: text.into(),
                }],
            )],
            ..Default::default()
        };
        let resolve = |plan| scope.resolve(plan, &Catalog::default(), &Check);
        assert!(resolve(proposal(DOCUMENT_URI, "2")).is_ok());
        assert!(resolve(proposal("file:///outside.ts", "2")).is_err());
        assert!(resolve(proposal(DOCUMENT_URI, "(")).is_err());
        assert!(resolve(proposal(DOCUMENT_URI, "1")).is_err());
        let mut conflict = proposal(DOCUMENT_URI, "2");
        conflict.conflicts.push("ambiguous binding".into());
        assert!(
            resolve(conflict)
                .unwrap_err()
                .to_string()
                .contains("ambiguous binding")
        );
    }

    #[test]
    fn refactoring_edits_are_lossless_or_rejected_as_a_batch() {
        let text = "🦀a\r\n名字";
        let edits = to_utf16(text, vec![(7..13, "b".into()), (4..5, "A".into())]).unwrap();
        assert_eq!(edits[0].range.start.column, 2);
        assert_eq!(TextEdit::apply_all(text, &edits).unwrap(), "🦀A\r\nb");
        for bad in [1..2, 6..7, 7..10, 7..14, 0..5] {
            assert!(to_utf16(text, vec![(bad, "".into()), (4..13, "new".into())]).is_err());
        }
    }
}
