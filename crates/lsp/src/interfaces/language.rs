use crate::manager::LspManager;
use crate::text::{offset_at, range_of};
use open_deveco_core::{
    BreadcrumbSymbol, Diagnostic, DiagnosticSeverity, FoldingRange, HoverInfo, LanguageId,
    LocationLink, OutlineSymbol, StructureSymbol, TextPosition, TextRange,
};
use open_deveco_interop::idl::{Dialect, Schema};
use std::path::Path;

pub(crate) fn dialect(language: LanguageId) -> Option<Dialect> {
    match language {
        LanguageId::Taihe => Some(Dialect::Taihe),
        LanguageId::Idl => Some(Dialect::Idl),
        _ => None,
    }
}

// Memoize line starts for whole-document requests. Repeated prefix scans
// would otherwise become quadratic on a generated schema with many members.
fn coordinates(text: &str) -> impl Fn(usize) -> TextPosition + '_ {
    let starts: Vec<_> = std::iter::once(0)
        .chain(text.match_indices('\n').map(|(i, _)| i + 1))
        .collect();
    move |byte| {
        let row = starts.partition_point(|&offset| offset <= byte) - 1;
        TextPosition {
            line: row as u32,
            column: text[starts[row]..byte].encode_utf16().count() as u32,
        }
    }
}

pub(crate) fn symbols(dialect: Dialect, text: &str) -> Vec<StructureSymbol> {
    let schema = Schema::parse(dialect, text);
    let position = coordinates(text);
    schema
        .items()
        .map(|(item, parent)| {
            let selection = position(item.name.range.start);
            let start = position(item.range.start);
            let end = position(item.range.end);
            let end_line = if end.column == 0 && end.line > start.line {
                end.line
            } else {
                end.line + 1
            };
            let suffix = &text[item.name.range.end..item.range.end];
            StructureSymbol {
                symbol: OutlineSymbol {
                    name: item.name.text.into(),
                    kind: item.kind.into(),
                    line: selection.line + 1,
                    depth: usize::from(parent.is_some()),
                    start_line: Some(start.line + 1),
                    end_line: Some(end_line),
                    range_exact: true,
                },
                detail: suffix
                    .split(['{', ';'])
                    .next()
                    .unwrap_or_default()
                    .trim()
                    .into(),
                range: TextRange { start, end },
                selection,
            }
        })
        .collect()
}

pub(crate) fn breadcrumbs(dialect: Dialect, text: &str) -> Vec<BreadcrumbSymbol> {
    symbols(dialect, text)
        .into_iter()
        .map(|s| BreadcrumbSymbol {
            name: s.symbol.name,
            range: s.range,
        })
        .collect()
}

pub(crate) fn ranges(dialect: Dialect, text: &str, pos: TextPosition) -> Vec<TextRange> {
    let offset = offset_at(text, pos);
    let schema = Schema::parse(dialect, text);
    let mut spans: Vec<_> = schema
        .tokens
        .iter()
        .chain(&schema.comments)
        .map(|t| &t.range)
        .chain(schema.items().map(|(d, _)| &d.range))
        .filter(|r| r.start <= offset && r.end >= offset)
        .collect();
    spans.sort_by_key(|s| (s.len(), s.start));
    let mut selected = Vec::new();
    for span in spans {
        let r = range_of(text, span);
        if selected.last().is_none_or(|last: &TextRange| {
            let key = |p: TextPosition| (p.line, p.column);
            key(last.start) >= key(r.start) && key(last.end) <= key(r.end) && *last != r
        }) {
            selected.push(r);
        }
    }
    selected
}

pub(crate) fn folds(dialect: Dialect, text: &str) -> Vec<FoldingRange> {
    let schema = Schema::parse(dialect, text);
    let position = coordinates(text);
    let mut folds: Vec<_> = schema
        .brackets
        .iter()
        .filter(|(open, _)| &text[open.clone()] == "{")
        .map(|(open, close)| open.start..close.end)
        .chain(schema.comments.iter().map(|c| c.range.clone()))
        .filter_map(|span| {
            let start_line = position(span.start).line;
            let end_line = position(span.end).line;
            (start_line < end_line).then_some(FoldingRange {
                start_line,
                end_line,
                kind: None,
            })
        })
        .collect();
    folds.sort_by_key(|r| r.start_line);
    folds
}

pub(crate) fn diagnostics(path: &Path, dialect: Dialect, text: &str) -> Vec<Diagnostic> {
    let mut schema = Schema::parse(dialect, text);
    if dialect == Dialect::Taihe {
        let errors = super::projection::type_errors(&schema);
        schema.errors.extend(errors);
    }
    schema
        .errors
        .into_iter()
        .take(128)
        .map(|(at, message)| {
            let range = range_of(text, &at);
            Diagnostic {
                file: path.into(),
                line: range.start.line + 1,
                column: range.start.column + 1,
                severity: DiagnosticSeverity::Error,
                code: Some(
                    match dialect {
                        Dialect::Taihe => "taihe",
                        Dialect::Idl => "idl",
                    }
                    .to_owned(),
                ),
                message,
                range: Some(range),
            }
        })
        .collect()
}

impl LspManager {
    /// Resolve from the current snapshot first. A module alias is a namespace,
    /// while a named import can be renamed and must recover the original spelling.
    pub(crate) fn interface_target(
        &self,
        path: &Path,
        dialect: Dialect,
        text: &str,
        pos: TextPosition,
    ) -> Option<(LocationLink, HoverInfo)> {
        let schema = Schema::parse(dialect, text);
        let offset = offset_at(text, pos);
        let index = schema.tokens.iter().position(|t| {
            t.range.start <= offset
                && offset <= t.range.end
                && t.text.starts_with(|c: char| c.is_alphabetic() || c == '_')
        })?;
        let token = &schema.tokens[index];
        let qualifier = (index >= 2 && schema.tokens[index - 1].text == ".")
            .then(|| schema.tokens[index - 2].text);
        let module_file = |module: &str| {
            let workspace = self.workspace_root_snapshot();
            let root = workspace
                .as_deref()
                .filter(|r| path.starts_with(r))
                .or_else(|| path.parent())?;
            super::module_file(root, path, module)
        };
        // The path names the file itself, even when a segment happens to
        // match a declaration. A named import still targets its declaration.
        let namespace =
            qualifier.is_none() && schema.tokens.get(index + 1).is_some_and(|t| t.text == ".");
        if dialect == Dialect::Taihe
            && let Some(import) = schema.imports.iter().find(|import| {
                import.module_range.contains(&token.range.start)
                    || (import.symbol.is_none()
                        && import.alias.text == token.text
                        && (import.alias.range == token.range || namespace))
            })
        {
            return Some((
                LocationLink {
                    file: module_file(&import.module)?,
                    range: TextRange::default(),
                },
                HoverInfo {
                    contents: import.module.clone(),
                    range: Some(range_of(text, &token.range)),
                },
            ));
        }
        let target = |file: &Path,
                      src: &str,
                      range: &std::ops::Range<usize>,
                      decl: &std::ops::Range<usize>| {
            let signature = src[decl.clone()]
                .split('{')
                .next()
                .unwrap_or_default()
                .trim();
            (
                LocationLink {
                    file: file.into(),
                    range: range_of(src, range),
                },
                HoverInfo {
                    contents: signature.into(),
                    range: Some(range_of(text, &token.range)),
                },
            )
        };
        if let Some((decl, _)) = schema.items().find(|(item, parent)| {
            item.name.text == token.text
                && item.kind != "forward"
                && (item.name.range == token.range
                    || match parent {
                        None => qualifier.is_none(),
                        Some(owner) => {
                            qualifier == Some(owner.name.text) || owner.range.contains(&offset)
                        }
                    })
        }) {
            return Some(target(path, text, &decl.name.range, &decl.range));
        }
        let (module, symbol) = if let Some(import) = schema.imports.iter().find(|import| {
            import.alias.text == qualifier.unwrap_or(token.text)
                || import
                    .symbol
                    .as_ref()
                    .is_some_and(|s| s.range == token.range)
        }) {
            (
                import.module.as_str(),
                import.symbol.as_ref().map_or(token.text, |s| s.text),
            )
        } else if dialect == Dialect::Idl {
            (token.text, token.text)
        } else {
            return None;
        };
        let file = module_file(module)?;
        let content = self
            .docs
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(&file)
            .map(|doc| doc.content.clone())
            .or_else(|| std::fs::read_to_string(&file).ok())?;
        let parsed = Schema::parse(dialect, &content);
        let item = parsed
            .declarations
            .iter()
            .find(|item| item.name.text == symbol)?;
        Some(target(&file, &content, &item.name.range, &item.range))
    }
}

#[test]
fn taihe_paths_target_the_module_while_named_imports_target_declarations() {
    use crate::text::position_at;
    use open_deveco_core::{LspService, ToolchainSettings};
    use std::fs;

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let source = root.join("feed.taihe");
    let model = root.join("model/types.taihe");
    fs::create_dir(root.join("model")).unwrap();
    fs::write(&model, "// types\nstruct Record { id: i32; }\n").unwrap();
    let text = "from model.types use Record as Row;\n\
                use missing, model /* note */ . types as ns;\n\
                function read(arg: Row): ns.Record;\n\
                struct model {}\n";
    let lsp = LspManager::in_process();
    lsp.configure_workspace(root, &ToolchainSettings::default());
    let lookup = |needle: &str, offset: usize| {
        let at = position_at(text, text.find(needle).unwrap() + offset);
        lsp.goto_definition(&source, text, at).unwrap()
    };
    for (needle, offset) in [
        ("model.types", 4),
        ("model.types", 5),
        ("model.types", 8),
        ("model /*", 1),
        ("types as", 2),
        ("ns;", 1),
        ("ns.Record", 1),
    ] {
        let link = lookup(needle, offset).unwrap();
        assert_eq!(link.file, model);
        assert_eq!(link.range, TextRange::default());
    }
    for (needle, offset) in [("Record as", 1), ("Row;", 1), ("Row)", 1), ("ns.Record", 4)] {
        let link = lookup(needle, offset).unwrap();
        assert_eq!(link.file, model);
        assert_eq!(link.range.start, TextPosition { line: 1, column: 7 });
    }
    assert!(lookup("missing", 1).is_none());
    assert!(lookup("note", 1).is_none());
}
