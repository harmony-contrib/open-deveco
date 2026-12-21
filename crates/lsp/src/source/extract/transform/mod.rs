//! Binding-aware transformations. Commands only return checked SourceChanges.
//! Existing preview and project transaction machinery owns application and undo.
use super::*;
use crate::{
    oxc_engine::index::Snapshot,
    text::{position_at, range_of},
};
use oxc_ast::ast::{Function, MethodDefinitionKind, Statement};
use std::collections::BTreeSet;

mod inline;
mod relocate;
mod signature;

#[derive(Clone)]
struct Param {
    id: Range<usize>,
    optional: bool,
}
struct Routine {
    body: Range<usize>,
    params: Vec<Param>,
    builder: bool,
    asynchronous: bool,
    simple_return: Option<Range<usize>>,
}
enum Kind {
    Variable {
        init: Option<Range<usize>>,
        pure: bool,
    },
    Function(Routine),
    Type,
}
struct Subject {
    id: Range<usize>,
    span: Range<usize>,
    exported: bool,
    top: bool,
    member: Option<Range<usize>>,
    kind: Kind,
}
fn routine(f: &Function<'_>, builder: bool) -> Option<Routine> {
    let body = f.body.as_ref()?;
    if f.type_parameters.is_some()
        || f.this_param.is_some()
        || f.params.rest.is_some()
        || f.generator
    {
        return None;
    }
    let params = f
        .params
        .items
        .iter()
        .map(|p| {
            Some(Param {
                id: range(p.pattern.get_binding_identifier()?.span),
                optional: p.optional || p.initializer.is_some(),
            })
        })
        .collect::<Option<Vec<_>>>()?;
    let simple_return = match body.statements.as_slice() {
        [Statement::ReturnStatement(ret)] => ret.argument.as_ref().map(|v| range(v.span())),
        _ => None,
    };
    Some(Routine {
        body: range(body.span),
        params,
        builder,
        asynchronous: f.r#async,
        simple_return,
    })
}

fn pure(expr: &Expression<'_>) -> bool {
    match expr {
        Expression::NumericLiteral(_)
        | Expression::StringLiteral(_)
        | Expression::BooleanLiteral(_)
        | Expression::NullLiteral(_)
        | Expression::BigIntLiteral(_) => true,
        Expression::ParenthesizedExpression(p) => pure(&p.expression),
        Expression::BinaryExpression(b) => pure(&b.left) && pure(&b.right),
        Expression::UnaryExpression(u) => pure(&u.argument),
        _ => false,
    }
}

fn subject(file: &Path, text: &str, sel: &Range<usize>) -> CoreResult<Subject> {
    Model::analyze(file, text, |model, sem| {
        let mut at = sel.start;
        if let Some((_, id)) = model.references.iter().find(|(use_, _)| contains(use_, at)) {
            at = id.start
        }
        if let Some((_, name)) = model
            .members
            .iter()
            .find(|(member, _)| contains(member, at))
            && let Some(owner) = model.owner(at)
        {
            let member = model
                .methods
                .iter()
                .map(|m| &m.name)
                .chain(model.fields.iter().map(|f| &f.name))
                .find(|id| owner.body.contains(&id.start) && &text[(*id).clone()] == name);
            if let Some(id) = member {
                at = id.start;
            }
        }
        let mut found = Vec::new();
        for node in sem.nodes().iter() {
            let k = node.kind();
            let mut span = range(k.span());
            if !contains(&span, at) {
                continue;
            }
            let mut member = None;
            let (id, kind) = match k {
                AstKind::VariableDeclaration(v) if v.declarations.len() == 1 => {
                    let decl = &v.declarations[0];
                    let Some(id) = decl.id.get_binding_identifier() else {
                        continue;
                    };
                    (
                        id.span,
                        Kind::Variable {
                            init: decl.init.as_ref().map(|i| range(i.span())),
                            pure: decl.init.as_ref().is_none_or(pure),
                        },
                    )
                }
                AstKind::PropertyDefinition(f) if !f.computed => {
                    member = model.owner(at).map(|t| t.body.clone());
                    (
                        f.key.span(),
                        Kind::Variable {
                            init: f.value.as_ref().map(|i| range(i.span())),
                            pure: f.value.as_ref().is_none_or(pure),
                        },
                    )
                }
                AstKind::Function(f) if f.is_function_declaration() => {
                    let Some(id) = &f.id else { continue };
                    let Some(method) =
                        routine(f, text[span.clone()].trim_start().starts_with("@Builder"))
                    else {
                        continue;
                    };
                    (id.span, Kind::Function(method))
                }
                AstKind::MethodDefinition(m)
                    if m.kind == MethodDefinitionKind::Method && !m.computed =>
                {
                    let Some(method) = routine(
                        &m.value,
                        text[span.clone()].trim_start().starts_with("@Builder"),
                    ) else {
                        continue;
                    };
                    member = model.owner(at).map(|t| t.body.clone());
                    (m.key.span(), Kind::Function(method))
                }
                AstKind::Class(c) if c.id.is_some() => (c.id.as_ref().unwrap().span, Kind::Type),
                AstKind::StructStatement(s) => (s.id.span, Kind::Type),
                AstKind::TSInterfaceDeclaration(i) => (i.id.span, Kind::Type),
                AstKind::TSTypeAliasDeclaration(t) => (t.id.span, Kind::Type),
                AstKind::TSEnumDeclaration(e) => (e.id.span, Kind::Type),
                _ => continue,
            };
            let id = range(id);
            // A caret on an unsupported inner construct must not target its
            // enclosing type or method for deletion.
            if !contains(&id, at)
                && !(sel.start <= id.start && sel.end >= id.end && sel.start == span.start)
            {
                continue;
            }
            let parent = sem.nodes().parent_kind(node.id());
            let exported = matches!(
                parent,
                AstKind::ExportDeclaration(_) | AstKind::ExportDefaultDeclaration(_)
            );
            if exported {
                span = range(parent.span())
            }
            let top = exported || matches!(parent, AstKind::Program(_));
            if !identifier(&text[id.clone()]) {
                continue;
            }
            found.push(Subject {
                id,
                span,
                kind,
                top,
                exported,
                member,
            });
        }
        found
            .into_iter()
            .min_by_key(|s| s.span.len())
            .ok_or_else(|| invalid("Place the caret on a named declaration or its local use"))
    })
}

impl Subject {
    fn routine(&self) -> CoreResult<&Routine> {
        if let Kind::Function(f) = &self.kind {
            Ok(f)
        } else {
            Err(invalid("Select a function or method"))
        }
    }
    fn signature<'a>(&self, text: &'a str) -> CoreResult<&'a str> {
        Ok(text[self.id.start..self.routine()?.body.start].trim())
    }
}

pub(super) fn defaults(
    file: &Path,
    text: &str,
    sel: Range<usize>,
    action: ArkAction,
) -> CoreResult<Vec<RefactorOption>> {
    let subject = subject(file, text, &sel)?;
    let label = if action == ChangeSignature {
        subject.signature(text)?.to_owned()
    } else {
        if !subject.top {
            return Err(invalid("Select a top-level symbol"));
        }
        format!(
            "{}.{}",
            &text[subject.id],
            file.extension().and_then(|s| s.to_str()).unwrap_or("ets")
        )
    };
    Ok(vec![RefactorOption {
        key: label.clone(),
        label,
        group: String::new(),
        field: false,
    }])
}

struct Context<'a> {
    manager: &'a LspManager,
    file: &'a Path,
    text: &'a str,
    target: Subject,
    index: Snapshot,
    docs: Vec<(PathBuf, String)>,
}
type Edits = Vec<(Range<usize>, String)>;
type Sites = BTreeMap<PathBuf, Vec<Range<usize>>>;

impl Context<'_> {
    fn name(&self) -> &str {
        &self.text[self.target.id.clone()]
    }
    fn read(&self, path: &Path) -> CoreResult<String> {
        if self.file == path {
            Ok(self.text.to_owned())
        } else if let Some((_, text)) = self.docs.iter().find(|(p, _)| p == path) {
            Ok(text.clone())
        } else {
            self.manager.source_text(path)
        }
    }
    fn uses(&self) -> CoreResult<Sites> {
        let mut sites = Sites::new();
        if let Some(scope) = &self.target.member {
            let name = self.name();
            for (path, _) in self
                .index
                .files()
                .filter(|(path, _)| self.index.editable(path))
            {
                let text = self.read(path)?;
                if !text.contains(name) {
                    continue;
                }
                Model::analyze(path, &text, |_, sem| -> CoreResult<()> {
                    for node in sem.nodes().iter() {
                        match node.kind() {
                            AstKind::StaticMemberExpression(m)
                                if m.property.name.as_str() == name =>
                            {
                                let id = range(m.property.span);
                                if path != self.file
                                    || !scope.contains(&id.start)
                                    || !matches!(m.object, Expression::ThisExpression(_))
                                {
                                    return Err(invalid(format!(
                                        "Unresolved receiver of {name} in {}",
                                        path.display()
                                    )));
                                }
                                sites.entry(path.to_owned()).or_default().push(id);
                            }
                            AstKind::ComputedMemberExpression(m) if matches!(&m.expression,Expression::StringLiteral(s) if s.value.as_str()==Some(name)) =>
                            {
                                return Err(invalid(
                                    "Indexed member access requires a manual change",
                                ));
                            }
                            _ => {}
                        }
                    }
                    Ok(())
                })?;
            }
        } else {
            let refs = oxc_engine::references_in_workspace(
                self.file,
                self.text,
                position_at(self.text, self.target.id.start),
                true,
                &self.docs,
                &self.index,
            );
            let mut grouped: BTreeMap<PathBuf, Vec<TextRange>> = BTreeMap::new();
            for site in refs {
                grouped.entry(site.file).or_default().push(site.range);
            }
            for (file, mut spans) in grouped {
                spans.sort_by_key(|s| (s.start.line, s.start.column));
                spans.dedup();
                let text = self.read(&file)?;
                let mut ranges = TextRange::byte_ranges(&text, spans)?;
                ranges.retain(|r| file != self.file || *r != self.target.id);
                if !ranges.is_empty() {
                    sites.insert(file, ranges);
                }
            }
        }
        Ok(sites)
    }

    fn one(&self, edits: Edits) -> CoreResult<SourcePlan> {
        Ok(SourcePlan {
            changes: vec![change(self.file, Some(self.text), edits)?],
            ..Default::default()
        })
    }
}

fn change(file: &Path, before: Option<&str>, mut edits: Edits) -> CoreResult<SourceChange> {
    let source = before.unwrap_or_default();
    let mut after = source.to_owned();
    edits.sort_by_key(|(s, _)| (s.start, s.end));
    let mut limit = source.len();
    for (span, value) in edits.into_iter().rev() {
        if span.end > limit || source.get(span.clone()).is_none() {
            return Err(invalid("Overlapping or stale source changes"));
        }
        limit = span.start;
        after.replace_range(span, &value);
    }
    if after == source {
        return Err(invalid("No changes to preview"));
    }
    let lang = LanguageId::builtin(file).unwrap_or(LanguageId::TypeScript);
    let alloc = Allocator::default();
    let parsed = Parser::new(&alloc, &after, oxc_engine::source_type(file, lang)).parse();
    if parsed.fatal_error || !parsed.diagnostics.is_empty() {
        return Err(invalid(format!(
            "The refactoring would introduce invalid syntax in {}",
            file.display()
        )));
    }
    Ok(SourceChange {
        path: file.into(),
        before: before.map(str::to_owned),
        after,
    })
}

pub(super) fn plan(
    manager: &LspManager,
    file: &Path,
    text: &str,
    sel: Range<usize>,
    action: ArkAction,
    param: &str,
) -> CoreResult<SourcePlan> {
    let target = subject(file, text, &sel)?;
    let docs = manager.open_docs_snapshot();
    let index = manager.offline(&docs, Some((file, text)));
    if !index.editable(file) {
        return Err(invalid("Choose an editable source file"));
    }
    let ctx = Context {
        manager,
        file,
        text,
        target,
        index,
        docs,
    };
    match action {
        SafeDelete => {
            if let Kind::Variable { pure: false, .. } = ctx.target.kind {
                return Err(invalid("Deleting this initializer may remove side effects"));
            }
            let mut refs = ctx.uses()?;
            if let Some(local) = refs.get_mut(file) {
                local.retain(|r| !ctx.target.span.contains(&r.start));
            }
            if let Some((path, locations)) = refs.iter().find(|(_, v)| !v.is_empty()) {
                let location = range_of(&ctx.read(path)?, &locations[0]);
                return Err(invalid(format!(
                    "{} is still used at {}:{}:{}",
                    ctx.name(),
                    path.display(),
                    location.start.line + 1,
                    location.start.column + 1
                )));
            }
            ctx.one(vec![(ctx.target.span.clone(), String::new())])
        }
        Inline => inline::apply(&ctx),
        ChangeSignature => signature::apply(&ctx, param),
        MoveSymbol => relocate::apply(&ctx, param),
        _ => Err(invalid("Unsupported transformation")),
    }
}

struct Call {
    span: Range<usize>,
    params: Range<usize>,
    args: Vec<String>,
    simple: bool,
}
fn calls(
    file: &Path,
    text: &str,
    sites: &[Range<usize>],
    allow_imports: bool,
) -> CoreResult<Vec<Call>> {
    use oxc_ast::ast::Argument;
    let mut remaining: BTreeSet<_> = sites.iter().map(|id| id.start).collect();
    let mut calls = Vec::new();
    Model::analyze(file, text, |_, sem| {
        if allow_imports {
            for node in sem.nodes().iter() {
                let k = node.kind();
                if matches!(
                    k,
                    AstKind::ImportDeclaration(_)
                        | AstKind::ExportFromDeclaration(_)
                        | AstKind::ExportNamedDeclaration(_)
                ) {
                    let span = range(k.span());
                    remaining.retain(|offset| !span.contains(offset));
                }
            }
        }
        for node in sem.nodes().iter() {
            let (callee, arguments, call_span) = match node.kind() {
                AstKind::CallExpression(call)
                    if !call.optional && call.type_arguments.is_none() =>
                {
                    (&call.callee, &call.arguments, call.span)
                }
                AstKind::ArkUIComponentExpression(call)
                    if !call.has_children
                        && call.chain_expressions.is_empty()
                        && call.type_arguments.is_none() =>
                {
                    (&call.callee, &call.arguments, call.span)
                }
                _ => continue,
            };
            let id = match callee {
                Expression::Identifier(id) => id.span,
                Expression::StaticMemberExpression(m) => m.property.span,
                _ => continue,
            };
            if !remaining.remove(&(id.start as usize)) {
                continue;
            }
            let span = range(call_span);
            let end = callee.span().end as usize;
            let Some(open) = text[end..span.end].find('(').map(|at| at + end) else {
                remaining.insert(id.start as usize);
                continue;
            };
            let simple = arguments.iter().all(|arg| {
                matches!(
                    arg,
                    Argument::Identifier(_)
                        | Argument::StringLiteral(_)
                        | Argument::NumericLiteral(_)
                        | Argument::BooleanLiteral(_)
                        | Argument::NullLiteral(_)
                )
            });
            calls.push(Call {
                params: open + 1..span.end - 1,
                span,
                args: arguments
                    .iter()
                    .map(|a| a.span().source_text(text).to_owned())
                    .collect(),
                simple,
            });
        }
    });
    if !remaining.is_empty() {
        return Err(invalid(format!(
            "Unsupported non-call or indirect use in {}",
            file.display()
        )));
    }
    Ok(calls)
}
