//! Semantic editor operations. Keep syntax trees local to a request, retaining
//! only owned symbols, byte ranges, and the source they were parsed from.
mod doc;
pub(crate) mod docs;
mod extract;
mod graph;
pub(crate) mod gutter;
mod moves;
mod parameter;
mod resources;
mod style;
mod wrap;

use crate::{LspManager, oxc_engine};
use open_deveco_core::{
    CoreError, CoreResult, LanguageId, LocationLink, TextPosition, TextRange, source::*,
};
use oxc_allocator::Allocator;
use oxc_ast::{AstKind, ast::Expression};
use oxc_parser::Parser;
use oxc_semantic::SemanticBuilder;
use oxc_span::{GetSpan, Span};
use std::{
    fs,
    ops::Range,
    path::{Path, PathBuf},
};

pub(crate) use doc::generate as generate_doc;
pub(super) use docs::{ApiIndex, export};
pub(super) use graph::Target;
pub(super) use resources::resource_edit;
pub(crate) use style::apply as apply_code_style;
pub(crate) use style::rearrange as rearrange_entries;
pub(crate) use wrap::{apply_wrap, remove_wrap, wrap_options};

fn invalid(msg: impl ToString) -> CoreError {
    CoreError::InvalidInput(msg.to_string())
}
fn position(text: &str, byte: usize) -> TextPosition {
    let prefix = &text[..byte];
    TextPosition {
        line: prefix.bytes().filter(|b| *b == b'\n').count() as u32,
        column: prefix
            .rsplit('\n')
            .next()
            .unwrap_or_default()
            .encode_utf16()
            .count() as u32,
    }
}
fn site(file: &Path, text: &str, label: &str, span: Range<usize>) -> SymbolSite {
    SymbolSite {
        label: label.into(),
        location: LocationLink {
            file: file.into(),
            range: TextRange {
                start: position(text, span.start),
                end: position(text, span.end),
            },
        },
    }
}
fn range(s: Span) -> Range<usize> {
    s.start as usize..s.end as usize
}
fn selected(text: &str, span: TextRange) -> CoreResult<Range<usize>> {
    let bytes = TextRange::byte_ranges(text, [span]).map_err(invalid)?;
    let s = &text[bytes[0].clone()];
    if s.trim().is_empty() {
        return Ok(bytes[0].start..bytes[0].start);
    }
    Ok(bytes[0].start + s.len() - s.trim_start().len()..bytes[0].start + s.trim_end().len())
}
fn contains(s: &Range<usize>, pos: usize) -> bool {
    s.start <= pos && pos <= s.end
}

#[derive(Debug, Default)]
struct Model {
    types: Vec<Type>,
    methods: Vec<Method>,
    calls: Vec<(Range<usize>, String)>,
    literals: Vec<(Range<usize>, String)>,
    numbers: Vec<(Range<usize>, String)>,
    imports: Vec<(Range<usize>, String)>,
    members: Vec<(Range<usize>, String)>,
    writes: Vec<MemberWrite>,
    fields: Vec<Binding>,
    locals: Vec<Binding>,
    references: Vec<(Range<usize>, Range<usize>)>,
    ui: Vec<Range<usize>>,
    expressions: Vec<Range<usize>>,
}
#[derive(Debug)]
struct MemberWrite {
    field: Range<usize>,
    full: Range<usize>,
    right: Option<Range<usize>>,
    op: String,
    standalone: bool,
}

#[derive(Debug)]
struct Type {
    name: Range<usize>,
    body: Range<usize>,
    parents: Vec<String>,
    component: bool,
    v2: bool,
    interface: bool,
}
#[derive(Debug)]
struct Method {
    name: Range<usize>,
    full: Range<usize>,
    body: Option<Range<usize>>,
}
#[derive(Debug)]
struct Binding {
    name: Range<usize>,
    full: Range<usize>,
    ty: String,
    init: Option<Range<usize>>,
}
fn primitive(value: &str) -> &str {
    let raw = value.trim();
    if raw.starts_with(['\'', '"', '\x60']) {
        "string"
    } else if matches!(raw, "true" | "false") {
        "boolean"
    } else if raw.ends_with('n')
        && raw[..raw.len() - 1]
            .strip_prefix('-')
            .unwrap_or(&raw[..raw.len() - 1])
            .chars()
            .all(|c| c.is_ascii_digit() || c == '_')
        && raw.len() > 1
    {
        "bigint"
    } else if raw.parse::<f64>().is_ok() {
        "number"
    } else if raw.starts_with("$r(") || raw.starts_with("$rawfile(") {
        "Resource"
    } else if raw.starts_with("String(") {
        "string"
    } else if raw.starts_with("Number(") {
        "number"
    } else if raw.starts_with("Boolean(") {
        "boolean"
    } else if let Some(inner) = raw.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        let items: Vec<&str> = inner
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        if items.is_empty() {
            ""
        } else {
            let first = primitive(items[0]);
            if !first.is_empty() && items.iter().all(|it| primitive(it) == first) {
                match first {
                    "string" => "string[]",
                    "number" => "number[]",
                    "boolean" => "boolean[]",
                    "Resource" => "Resource[]",
                    _ => "",
                }
            } else {
                ""
            }
        }
    } else if let Some(name) = raw.strip_prefix("new ") {
        name.split('(').next().unwrap_or_default().trim()
    } else {
        ""
    }
}
fn binding(
    text: &str,
    name: Span,
    full: Span,
    annotation: Option<Span>,
    init: Option<Span>,
) -> Binding {
    let ty = annotation
        .map(|s| text[range(s)].trim().trim_start_matches(':').trim())
        .or_else(|| init.map(|s| primitive(&text[range(s)])))
        .unwrap_or_default();
    Binding {
        name: range(name),
        full: range(full),
        ty: ty.into(),
        init: init.map(range),
    }
}
impl Model {
    fn parse(file: &Path, text: &str) -> Self {
        Self::analyze(file, text, |model, _| model)
    }

    fn analyze<R>(
        file: &Path,
        text: &str,
        inspect: impl FnOnce(Self, &oxc_semantic::Semantic<'_>) -> R,
    ) -> R {
        let mut out = Self::default();
        let allocator = Allocator::default();
        let lang = LanguageId::builtin(file).unwrap_or(LanguageId::TypeScript);
        let program = Parser::new(&allocator, text, oxc_engine::source_type(file, lang))
            .parse()
            .program;
        let semantic = SemanticBuilder::new()
            .with_build_nodes(true)
            .build(&program)
            .semantic;
        let parents = |name: Span, body: Span| {
            text[name.end as usize..body.start as usize]
                .split([' ', '\n', '\r', '\t', ','])
                .skip_while(|s| !matches!(*s, "implements" | "extends"))
                .filter(|s| !s.is_empty() && !matches!(*s, "extends" | "implements"))
                .map(|s| s.split('<').next().unwrap().to_owned())
                .collect()
        };
        for node in semantic.nodes().iter() {
            let kind = node.kind();
            let span = kind.span();
            match kind {
                AstKind::Class(x) => {
                    if let Some(id) = &x.id {
                        out.types.push(Type {
                            name: range(id.span),
                            body: range(x.body.span),
                            parents: parents(id.span, x.body.span),
                            component: false,
                            v2: false,
                            interface: false,
                        })
                    }
                }
                AstKind::StructStatement(x) => out.types.push(Type {
                    name: range(x.id.span),
                    body: range(x.body.span),
                    parents: parents(x.id.span, x.body.span),
                    component: true,
                    v2: x.decorators.iter().any(|d| d.expression.is_specific_id("ComponentV2") || matches!(&d.expression, Expression::CallExpression(c) if c.callee.is_specific_id("ComponentV2"))),
                    interface: false,
                }),
                AstKind::TSInterfaceDeclaration(x) => out.types.push(Type {
                    name: range(x.id.span),
                    body: range(x.body.span),
                    parents: parents(x.id.span, x.body.span),
                    component: false,
                    v2: false,
                    interface: true,
                }),
                AstKind::MethodDefinition(x) => out.methods.push(Method {
                    name: range(x.key.span()),
                    full: range(span),
                    body: x.value.body.as_ref().map(|v| range(v.span)),
                }),
                AstKind::TSMethodSignature(x) => out.methods.push(Method {
                    name: range(x.key.span()),
                    full: range(span),
                    body: None,
                }),
                AstKind::Function(x) => {
                    if let Some(id) = &x.id {
                        out.methods.push(Method {
                            name: range(id.span),
                            full: range(span),
                            body: x.body.as_ref().map(|v| range(v.span)),
                        })
                    }
                }
                AstKind::PropertyDefinition(x) => out.fields.push(binding(
                    text,
                    x.key.span(),
                    span,
                    x.type_annotation.as_ref().map(|v| v.span),
                    x.value.as_ref().map(|v| v.span()),
                )),
                AstKind::VariableDeclarator(x) => out.locals.push(binding(
                    text,
                    x.id.span(),
                    span,
                    x.type_annotation.as_ref().map(|v| v.span),
                    x.init.as_ref().map(|v| v.span()),
                )),
                AstKind::FormalParameter(x) => out.locals.push(binding(
                    text,
                    x.pattern.span(),
                    span,
                    x.type_annotation.as_ref().map(|v| v.span),
                    None,
                )),
                AstKind::IdentifierReference(x) => {
                    if let Some(reference) = x.reference_id.get()
                        && let Some(symbol) =
                            semantic.scoping().get_reference(reference).symbol_id()
                    {
                        out.references
                            .push((range(span), range(semantic.scoping().symbol_span(symbol))));
                    }
                }
                AstKind::StringLiteral(x) => {
                    if let Some(value) = x.value.as_str() {
                        out.literals.push((range(span), value.into()));
                    }
                }
                AstKind::NumericLiteral(_) => {
                    out.numbers.push((range(span), text[range(span)].to_owned()));
                }
                AstKind::ImportDeclaration(x) => {
                    if let Some(value) = x.source.value.as_str() {
                        out.imports.push((range(x.source.span), value.into()));
                    }
                }
                AstKind::ExportAllDeclaration(x) => {
                    if let Some(value) = x.source.value.as_str() {
                        out.imports.push((range(x.source.span), value.into()));
                    }
                }
                AstKind::ExportFromDeclaration(x) => {
                    if let Some(value) = x.source.value.as_str() {
                        out.imports.push((range(x.source.span), value.into()));
                    }
                }
                AstKind::ImportExpression(x) => {
                    if let Expression::StringLiteral(s) = &x.source
                        && let Some(value) = s.value.as_str()
                    {
                        out.imports.push((range(s.span), value.into()));
                    }
                }
                AstKind::AssignmentExpression(x)=>{
                    out.writes.push(MemberWrite{field: range(x.left.span()),full:range(span),right:Some(range(x.right.span())),op:x.operator.as_str().into(),standalone:matches!(semantic.nodes().parent_kind(x.node_id.get()),AstKind::ExpressionStatement(_))});
                }
                AstKind::UpdateExpression(x)=>{
                    out.writes.push(MemberWrite{field:range(x.argument.span()),full:range(span),right:None,op:x.operator.as_str().into(),standalone:matches!(semantic.nodes().parent_kind(x.node_id.get()),AstKind::ExpressionStatement(_))});
                }
                AstKind::StaticMemberExpression(x) => {
                    // OXC models a chained ArkUI modifier such as .onClick()
                    // with a synthetic this whose span equals the property span.
                    if let Expression::ThisExpression(receiver) = &x.object
                        && receiver.span.end <= x.property.span.start
                    {
                        out.members.push((range(span), x.property.name.to_string()))
                    }
                }
                AstKind::CallExpression(x) => {
                    out.calls.push((
                        range(x.callee.span()),
                        text[range(x.callee.span())].to_owned(),
                    ));
                    // ArkUI chain expressions are visited as CallExpressions whose
                    // spans cover only their argument list (`.onClick(...)` stores
                    // `(() => { ... })`). They are not standalone components, and
                    // calls inside arrow callbacks are imperative, not UI nodes.
                    let nodes = semantic.nodes();
                    let ui_call = match nodes.parent_kind(x.node_id.get()) {
                        AstKind::ArkUIComponentExpression(component) => {
                            component.children.iter().any(|child| {
                                matches!(
                                    child,
                                    oxc_ast::ast::ArkUIChild::Expression(expression)
                                        if expression.span() == x.span
                                )
                            })
                        }
                        AstKind::ExpressionStatement(_) => !nodes
                            .ancestor_kinds(x.node_id.get())
                            .take_while(|kind| !matches!(kind, AstKind::Function(_)))
                            .any(|kind| matches!(kind, AstKind::ArrowFunctionExpression(_))),
                        _ => false,
                    };
                    if ui_call {
                        out.ui.push(range(span));
                    }
                }
                AstKind::ArkUIComponentExpression(_) => out.ui.push(range(span)),
                AstKind::ExpressionStatement(_) => out.expressions.push(range(span)),
                _ => {}
            }
        }
        inspect(out, &semantic)
    }
    fn owner(&self, at: usize) -> Option<&Type> {
        self.types
            .iter()
            .filter(|x| x.name.start <= at && x.body.end >= at)
            .min_by_key(|x| x.body.len())
    }
    fn method(&self, at: usize) -> Option<&Method> {
        self.methods
            .iter()
            .filter(|x| contains(&x.full, at))
            .min_by_key(|x| x.full.len())
    }
}

impl LspManager {
    pub(crate) fn source_text(&self, path: &Path) -> CoreResult<String> {
        if let Some(doc) = self
            .docs
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(path)
        {
            return Ok(doc.content.clone());
        }
        fs::read_to_string(path).map_err(|e| invalid(format!("{}: {e}", path.display())))
    }
    pub(crate) fn root_for(&self, path: &Path) -> CoreResult<PathBuf> {
        self.workspace_root_snapshot()
            .filter(|p| path.starts_with(p))
            .ok_or_else(|| invalid("Choose a file inside the current project"))
    }
}
