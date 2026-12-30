//! Suppressions are attached to the next physical line of a real line comment.
//! They never hide parser errors, type errors or unrelated analyzer reports.
use super::*;
use crate::oxc_engine::policy::canonical_code;
use std::collections::BTreeMap;

const DIRECTIVE: &str = "codelinter-disable-next-line";

#[derive(Default)]
pub(crate) struct Directives(BTreeMap<u32, Entry>);

struct Entry {
    codes: Vec<String>,
    append: TextPosition,
}

fn safe_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b".@_-/:".contains(&c))
}

impl Directives {
    pub(super) fn record(&mut self, text: &str, lines: &[usize], span: Span) {
        let Some(body) = span
            .source_text(text)
            .strip_prefix("//")
            .and_then(|comment| comment.trim_start().strip_prefix(DIRECTIVE))
        else {
            return;
        };
        if !body.is_empty() && !body.starts_with(char::is_whitespace) {
            return;
        }
        let list = body
            .split_once("--")
            .map_or(body, |(list, _)| list)
            .trim_end();
        let codes = list
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect::<Vec<_>>();
        if (!list.is_empty() && codes.is_empty()) || codes.iter().any(|id| !safe_id(id)) {
            return;
        }
        let target = lines.partition_point(|&i| i <= span.start as usize);
        let end = span.end as usize - body.len() + list.len();
        let column = text[lines[target - 1]..end].encode_utf16().count() as u32;
        self.0.insert(
            target as u32,
            Entry {
                codes,
                append: TextPosition {
                    line: target as u32 - 1,
                    column,
                },
            },
        );
    }

    pub(crate) fn allows(&self, line: u32, code: &str) -> bool {
        let canonical = canonical_code(code);
        self.0.get(&line).is_none_or(|entry| {
            !entry.codes.is_empty()
                && !entry.codes.iter().any(|id| {
                    id == canonical
                        || (Rule::parse(id).is_some() && Rule::parse(id) == Rule::parse(canonical))
                })
        })
    }

    pub(crate) fn edit(&self, content: &str, line: u32, id: &str) -> Option<TextEdit> {
        let code = canonical_code(id);
        if !safe_id(code) || !self.allows(line, code) {
            return None;
        }
        let (point, new_text) = if let Some(entry) = self.0.get(&line) {
            (entry.append, format!(", {code}"))
        } else {
            let row = content.split('\n').nth(line as usize)?;
            let bom = usize::from(line == 0 && row.starts_with('\u{feff}'));
            let row = if bom > 0 {
                row.trim_start_matches('\u{feff}')
            } else {
                row
            };
            let indent = &row[..row.len() - row.trim_start_matches([' ', '\t']).len()];
            let eol = if content.contains("\r\n") {
                "\r\n"
            } else {
                "\n"
            };
            (
                TextPosition {
                    line,
                    column: bom as u32,
                },
                format!("{indent}// {DIRECTIVE} {code}{eol}"),
            )
        };
        Some(TextEdit {
            range: TextRange {
                start: point,
                end: point,
            },
            new_text,
        })
    }

    pub(crate) fn action(
        &self,
        path: &Path,
        content: &str,
        row: &Diagnostic,
        range: TextRange,
    ) -> Option<open_deveco_core::CodeAction> {
        use open_deveco_core::{CodeAction, FileEdit, WorkspaceEdit};
        let line = row.line.saturating_sub(1);
        if !(range.start.line..=range.end.line).contains(&line) {
            return None;
        }
        let code = canonical_code(row.code.as_deref()?);
        let edit = self.edit(content, line, code)?;
        Some(CodeAction {
            title: format!("Suppress {code} ({}:1)", line + 1),
            kind: Some("quickfix.suppress".into()),
            edit: Some(WorkspaceEdit {
                snapshot: None,
                file_edits: vec![FileEdit {
                    file: path.into(),
                    edits: vec![edit],
                }],
            }),
            is_preferred: false,
        })
    }

    pub(crate) fn for_oxk(path: &Path, language: LanguageId, content: &str) -> Self {
        let mut map = Self::default();
        if !content.contains(DIRECTIVE) {
            return map;
        }
        let allocator = Allocator::default();
        let parsed = Parser::new(
            &allocator,
            content,
            crate::oxc_engine::source_type(path, language),
        )
        .parse();
        let lines = std::iter::once(0)
            .chain(content.match_indices('\n').map(|(i, _)| i + 1))
            .collect::<Vec<_>>();
        for comment in &parsed.program.comments {
            map.record(content, &lines, comment.span);
        }
        map
    }
}

pub(crate) fn filter_external(rows: &mut Vec<Diagnostic>, policy: &Policy, comments: &Directives) {
    rows.retain_mut(|row| {
        if !policy.accepts(&row.file) {
            return false;
        }
        let Some(id) = row.code.as_deref() else {
            return true;
        };
        if !comments.allows(row.line.saturating_sub(1), id) {
            return false;
        }
        let Some(severity) = policy.external_level_for(&row.file, id, row.severity) else {
            return false;
        };
        row.severity = severity;
        true
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::oxc_engine::policy::PolicyCache;
    #[test]
    fn configured_external_rules_keep_their_severity_and_follow_alias_suppressions() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        std::fs::write(
            root.join("code-linter.json5"),
            "{rules:{'no-debugger':'info', 'no-var':0}}",
        )
        .unwrap();
        let path = root.join("a.ets");
        let policy = PolicyCache::default().load(root).unwrap();
        let source = "// codelinter-disable-next-line no-debugger\ndebugger;\ndebugger;";
        let make = |line, code: &str| Diagnostic {
            file: path.clone(),
            line,
            column: 1,
            severity: DiagnosticSeverity::Error,
            code: Some(code.into()),
            range: None,
            message: code.into(),
        };
        let mut rows = vec![
            make(2, "eslint(no-debugger)"),
            make(3, "eslint(no-debugger)"),
            make(3, "eslint(no-var)"),
            make(3, "plugin/custom"),
        ];
        filter_external(
            &mut rows,
            &policy,
            &Directives::for_oxk(&path, LanguageId::ArkTs, source),
        );
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].line, 3);
        assert_eq!(rows[0].severity, DiagnosticSeverity::Information);
        assert_eq!(rows[1].code.as_deref(), Some("plugin/custom"));
    }
}
