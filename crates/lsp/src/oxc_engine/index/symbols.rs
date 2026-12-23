//! Keep source locations and short signatures, not the project or SDK text.
use super::Snapshot;
use open_deveco_core::{CompletionKind, TextPosition, TextRange, WorkspaceSymbol};
use oxc_ast::ast::{
    Declaration, ExportDefaultDeclarationKind as DefaultDecl, Statement, TSNamespaceDeclarationBody,
};
use oxc_span::{GetSpan, Span};

#[derive(Clone, Debug)]
pub(crate) struct Definition {
    pub name: String,
    pub parent: Option<String>,
    pub kind: CompletionKind,
    pub range: TextRange,
    /// Full declaration extent (including body/decorators) for Quick Definition.
    pub full: TextRange,
    pub signature: String,
}

pub(super) struct Lines<'a> {
    text: &'a str,
    starts: Vec<usize>,
}

impl<'a> Lines<'a> {
    pub(super) fn new(text: &'a str) -> Self {
        Self {
            text,
            starts: std::iter::once(0)
                .chain(text.match_indices('\n').map(|(i, _)| i + 1))
                .collect(),
        }
    }
    pub(super) fn range(&self, span: Span) -> TextRange {
        let position = |n: u32| {
            let n = n as usize;
            let line = self.starts.partition_point(|&at| at <= n) - 1;
            TextPosition {
                line: line as u32,
                column: self.text[self.starts[line]..n].encode_utf16().count() as u32,
            }
        };
        TextRange {
            start: position(span.start),
            end: position(span.end),
        }
    }

    pub(super) fn declarations(&self, body: &[Statement<'_>]) -> Vec<Definition> {
        let mut out = Vec::new();
        self.collect(body, None, &mut out);
        out
    }

    fn collect(&self, body: &[Statement<'_>], parent: Option<&str>, out: &mut Vec<Definition>) {
        use CompletionKind::{Class, Function, Interface, Struct, Variable};
        for statement in body {
            let mut push = |id: Span, kind| {
                let name = id.source_text(self.text);
                let span = statement.span();
                let full = self.range(span);
                let head = self.text[span.start as usize..id.end as usize]
                    .rsplit('\n')
                    .next()
                    .unwrap_or_default()
                    .trim_start();
                let tail = self.text[id.end as usize..span.end as usize]
                    .split(['{', '\n', '\r'])
                    .next()
                    .unwrap_or_default()
                    .trim_end();
                out.push(Definition {
                    name: name.into(),
                    kind,
                    range: self.range(id),
                    full,
                    parent: parent.map(str::to_string),
                    signature: head.chars().chain(tail.chars()).take(420).collect(),
                });
            };
            let decl = match statement {
                Statement::ExportDeclaration(s) => Some(&s.declaration),
                Statement::ExportDefaultDeclaration(s) => {
                    match &s.declaration {
                        DefaultDecl::FunctionDeclaration(f) => {
                            if let Some(id) = &f.id {
                                push(id.span, Function);
                            }
                        }
                        DefaultDecl::ClassDeclaration(c) => {
                            if let Some(id) = &c.id {
                                push(id.span, Class);
                            }
                        }
                        DefaultDecl::TSInterfaceDeclaration(i) => push(i.id.span, Interface),
                        _ => {}
                    }
                    None
                }
                other => other.as_declaration(),
            };
            let Some(decl) = decl else { continue };
            match decl {
                Declaration::FunctionDeclaration(f) => {
                    if let Some(id) = &f.id {
                        push(id.span, Function);
                    }
                }
                Declaration::VariableDeclaration(v) => {
                    for d in &v.declarations {
                        if let Some(id) = d.id.get_binding_identifier() {
                            push(id.span, Variable);
                        }
                    }
                }
                Declaration::ClassDeclaration(c) => {
                    if let Some(id) = &c.id {
                        push(id.span, Class);
                    }
                }
                Declaration::TSTypeAliasDeclaration(t) => push(t.id.span, Interface),
                Declaration::TSInterfaceDeclaration(i) => push(i.id.span, Interface),
                Declaration::TSEnumDeclaration(e) => push(e.id.span, Class),
                Declaration::StructStatement(s) => push(s.id.span, Struct),
                Declaration::TSNamespaceDeclaration(ns) => {
                    push(ns.id.span, Interface);
                    if parent.is_none()
                        && let TSNamespaceDeclarationBody::TSModuleBlock(block) = &ns.body
                    {
                        self.collect(&block.body, Some(ns.id.name.as_str()), out)
                    }
                }
                _ => {}
            }
        }
    }
}

impl Snapshot {
    pub(crate) fn symbols(&self, query: &str) -> Vec<WorkspaceSymbol> {
        let query = query.trim().to_lowercase();
        let mut results = Vec::new();
        for (file, summary) in self.files() {
            for decl in &summary.declarations {
                if query.is_empty() || decl.name.to_lowercase().contains(&query) {
                    results.push(WorkspaceSymbol {
                        name: decl.name.clone(),
                        container: decl
                            .parent
                            .clone()
                            .or_else(|| file.file_name()?.to_str().map(str::to_owned)),
                        kind: decl.kind,
                        file: file.into(),
                        range: decl.range,
                    });
                }
            }
        }
        results
    }
}
