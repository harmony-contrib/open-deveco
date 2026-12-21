//! Keep diagnostics and inlays on the same parse and the same resource
//! identities. A spelling inside a comment or a shadowed $r is not a lookup.
use super::*;
use crate::{LspManager, oxc_engine::vision::Lines};
use open_deveco_core::{Diagnostic, DiagnosticSeverity, InlayHint, LanguageId};
use oxc_allocator::Allocator;
use oxc_ast::{AstKind, ast::*};
use oxc_parser::Parser;
use oxc_semantic::{IsGlobalReference, SemanticBuilder};
use oxc_span::GetSpan;
use std::{collections::HashMap, path::Path};

#[derive(Default)]
pub(crate) struct Annotations {
    pub(crate) hints: Vec<InlayHint>,
    pub(crate) diagnostics: Vec<Diagnostic>,
}

fn inside(range: TextRange, pos: TextPosition) -> bool {
    let key = |p: TextPosition| (p.line, p.column);
    key(range.start) <= key(pos) && key(pos) <= key(range.end)
}

fn lookup<'a>(entries: &'a [ResourceEntry], path: &Path) -> HashMap<String, &'a ResourceEntry> {
    let mut by_name = HashMap::new();
    for entry in entries {
        let Some((_, name)) = entry_inner(entry) else {
            continue;
        };
        let score =
            |row: &ResourceEntry| (system::local_module(path, row), row.qualifier == "base");
        let mut add = |key: String| {
            let selected = by_name.entry(key).or_insert(entry);
            if score(entry) > score(selected) {
                *selected = entry;
            }
        };
        if let Some(suffix) = name.strip_prefix("app.") {
            add(format!("[{}].{suffix}", entry.module_name));
        }
        add(name);
    }
    by_name
}

impl LspManager {
    pub(crate) fn annotate_calls(
        &self,
        path: &Path,
        source: &str,
        visible: Option<TextRange>,
    ) -> Annotations {
        let mut result = Annotations::default();
        if source.is_empty()
            || source.len() > 1024 * 1024
            || (!source.contains("$r(") && !source.contains("$rawfile(") && visible.is_none())
        {
            return result;
        }
        let lang = LanguageId::builtin(path).unwrap_or(LanguageId::ArkTs);
        let allocator = Allocator::default();
        let program = Parser::new(
            &allocator,
            source,
            crate::oxc_engine::source_type(path, lang),
        )
        .parse()
        .program;
        let sem = SemanticBuilder::new()
            .with_build_nodes(true)
            .build(&program)
            .semantic;
        let lines = Lines::new(source);
        let mut parameters = HashMap::new();
        if visible.is_some() {
            for node in sem.nodes().iter() {
                if let AstKind::Function(f) = node.kind()
                    && let Some(id) = &f.id
                    && let Some(symbol) = id.symbol_id.get()
                {
                    parameters.insert(symbol, &f.params.items);
                }
            }
        }
        let resources = self.resources.read().unwrap_or_else(|e| e.into_inner());
        let mut map = None;
        let mut tables = None;
        for node in sem.nodes().iter() {
            let AstKind::CallExpression(call) = node.kind() else {
                continue;
            };
            let Expression::Identifier(id) = &call.callee else {
                continue;
            };
            let name = id.name.as_str();
            if matches!(name, "$r" | "$rawfile") && call.callee.is_global_reference(sem.scoping()) {
                let Some(Argument::StringLiteral(arg)) = call.arguments.first() else {
                    continue;
                };
                let Some(key) = arg.value.as_str() else {
                    continue;
                };
                let raw = name == "$rawfile";
                let sys = !raw && key.starts_with("sys.");
                if !raw && !sys && !key.starts_with("app.") && !key.starts_with('[') {
                    continue;
                }
                let (entry, known) = if sys {
                    let system = tables.get_or_insert_with(|| self.system_tables());
                    let found = system.iter().flat_map(|t| t.iter()).find(|row| {
                        key.split_once('.').and_then(|(_, s)| s.split_once('.'))
                            == Some((row.kind.as_str(), row.name.as_str()))
                    });
                    (found, system.iter().any(|t| !t.is_empty()))
                } else {
                    let map = map.get_or_insert_with(|| lookup(&resources, path));
                    (map.get(key).copied(), !map.is_empty())
                };
                if let Some(entry) = entry {
                    let position = lines.range(call.span).end;
                    if visible.is_some_and(|range| inside(range, position))
                        && !entry.value.is_empty()
                    {
                        let value = entry
                            .value
                            .chars()
                            .take(96)
                            .collect::<String>()
                            .replace(['\n', '\r'], " ");
                        result.hints.push(InlayHint {
                            position,
                            label: format!(" = {value}"),
                            kind: Some("resource".into()),
                        });
                    }
                } else if known && visible.is_none() {
                    let range = lines.range(arg.span);
                    result.diagnostics.push(Diagnostic {
                        file: path.to_owned(),
                        line: range.start.line + 1,
                        column: range.start.column + 1,
                        range: Some(range),
                        severity: DiagnosticSeverity::Error,
                        code: Some("arkts.unresolved-resource".into()),
                        message: format!("Cannot resolve resource '{key}'"),
                    });
                }
            } else if let Some(range) = visible
                && let Some(reference) = id.reference_id.get()
                && let Some(symbol) = sem.scoping().get_reference(reference).symbol_id()
                && let Some(params) = parameters.get(&symbol)
            {
                for (arg, param) in call.arguments.iter().zip(params.iter()) {
                    if matches!(arg, Argument::SpreadElement(_)) {
                        break;
                    }
                    let BindingPattern::BindingIdentifier(binding) = &param.pattern else {
                        continue;
                    };
                    let label = binding.name.as_str();
                    let position = lines.range(arg.span()).start;
                    if !inside(range, position) || arg.span().source_text(source) == label {
                        continue;
                    }
                    result.hints.push(InlayHint {
                        position,
                        label: format!("{label}: "),
                        kind: Some("parameter".into()),
                    });
                }
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_deveco_core::LspService;

    #[test]
    fn local_parameters_translate_function_arguments_and_skip_text_and_comments() {
        let lsp = LspManager::in_process();
        let path = Path::new("entry/src/main/ets/index.ets");
        let row = |name: &str, module: &str, value: &str| ResourceEntry {
            module_name: module.into(),
            kind: "string".into(),
            name: name.into(),
            resource_expr: format!("$r('app.string.{name}')"),
            value: value.into(),
            qualifier: "base".into(),
            file_path: format!("{module}/src/main/resources/base/element/string.json").into(),
            line: 1,
        };
        lsp.update_resource_index(vec![
            row("title", "features", "Other"),
            row("title", "entry", "Title"),
        ]);
        let source = "function greet(count: number, visible: boolean) {}\ngreet(2, true)\nconst a = $r('app.string.title')\nconst b = $r('[features].string.title')\nconst c = $r('app.string.missing')\n// $r('app.string.ignored')\n";
        let range = TextRange {
            start: Default::default(),
            end: TextPosition { line: 6, column: 0 },
        };
        let hints = lsp.inlay_hints(path, source, range).unwrap();
        for label in ["count: ", "visible: ", " = Other", " = Title"] {
            assert!(hints.iter().any(|h| h.label == label), "{hints:?}");
        }
        let findings = lsp.lint_document(path, source).unwrap();
        let rows = findings
            .iter()
            .filter(|r| r.code.as_deref() == Some("arkts.unresolved-resource"))
            .collect::<Vec<_>>();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].line, 5);
    }
}
