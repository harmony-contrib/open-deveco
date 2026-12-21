//! JS/ArkTS uses are linked via OXC symbol IDs, including shadowed imports.
//! A local alias is navigable but does not change when the export is renamed.
use super::*;
use oxc_allocator::Allocator;
use oxc_ast::{
    AstKind,
    ast::{Expression, ImportDeclarationSpecifier as Spec, TSType, TSTypeName},
};
use oxc_parser::Parser;
use oxc_semantic::SemanticBuilder;
use oxc_span::{GetSpan, Span};
fn bytes(span: Span) -> Range<usize> {
    span.start as usize..span.end as usize
}

pub(super) fn sites(file: &Path, text: &str) -> Vec<Site> {
    let mut out = vec![];
    let Some(lang) = LanguageId::builtin(file) else {
        return out;
    };
    let arena = Allocator::default();
    let parsed = Parser::new(&arena, text, crate::oxc_engine::source_type(file, lang)).parse();
    if parsed.fatal_error {
        return out;
    }
    let sem = SemanticBuilder::new()
        .with_build_nodes(true)
        .build(&parsed.program)
        .semantic;
    let scope = sem.scoping();
    let mut bindings = HashMap::new();
    for node in sem.nodes().iter() {
        let AstKind::ImportDeclaration(d) = node.kind() else {
            continue;
        };
        let Some(spec) = d
            .source
            .value
            .as_str()
            .filter(|s| !s.starts_with(['.', '/']))
        else {
            continue;
        };
        let Some(items) = d.specifiers.as_ref() else {
            continue;
        };
        for item in items {
            let (local, key, alias) = match item {
                Spec::ImportSpecifier(s) => {
                    let original = s.imported.span();
                    let name = original.source_text(text);
                    let key = Symbol::new(spec, name);
                    out.push(Site::new(file, key.clone(), bytes(original), Kind::Import));
                    (&s.local, key, name != s.local.name.as_str())
                }
                Spec::ImportDefaultSpecifier(s) => (&s.local, Symbol::new(spec, ""), true),
                Spec::ImportNamespaceSpecifier(s) => (&s.local, Symbol::new(spec, ""), true),
            };
            if let Some(id) = local.symbol_id.get() {
                bindings.insert(id, (key, alias, false));
            }
        }
    }
    let id_for = |id: &oxc_ast::ast::IdentifierReference<'_>| {
        id.reference_id
            .get()
            .and_then(|r| scope.get_reference(r).symbol_id())
    };
    for node in sem.nodes().iter() {
        let AstKind::VariableDeclarator(decl) = node.kind() else {
            continue;
        };
        let Some(id) = decl
            .id
            .get_binding_identifier()
            .and_then(|b| b.symbol_id.get())
        else {
            continue;
        };
        let key = if let Some(Expression::NewExpression(new)) = &decl.init {
            match &new.callee {
                Expression::Identifier(id) => id_for(id)
                    .and_then(|id| bindings.get(&id))
                    .map(|v| v.0.clone()),
                Expression::StaticMemberExpression(m) => {
                    if let Expression::Identifier(obj) = &m.object {
                        id_for(obj)
                            .and_then(|id| bindings.get(&id))
                            .map(|v| v.0.member(m.property.name.as_str()))
                    } else {
                        None
                    }
                }
                _ => None,
            }
        } else if let Some(ty) = &decl.type_annotation
            && let TSType::TSTypeReference(t) = &ty.type_annotation
        {
            match &t.type_name {
                TSTypeName::IdentifierReference(id) => id_for(id)
                    .and_then(|id| bindings.get(&id))
                    .map(|v| v.0.clone()),
                TSTypeName::QualifiedName(q) => {
                    if let TSTypeName::IdentifierReference(id) = &q.left {
                        id_for(id)
                            .and_then(|id| bindings.get(&id))
                            .map(|v| v.0.member(q.right.name.as_str()))
                    } else {
                        None
                    }
                }
                _ => None,
            }
        } else {
            None
        };
        if let Some(key) = key.filter(|k| !k.public.is_empty()) {
            bindings.insert(id, (key, true, true));
        }
    }
    for node in sem.nodes().iter() {
        let AstKind::IdentifierReference(id) = node.kind() else {
            continue;
        };
        let Some((base, alias, object)) = id_for(id).and_then(|id| bindings.get(&id)) else {
            continue;
        };
        let mut key = base.clone();
        if !key.public.is_empty() && !object {
            out.push(Site::new(
                file,
                key.clone(),
                bytes(id.span),
                if *alias { Kind::Alias } else { Kind::Call },
            ));
        }
        let mut end = id.span.end;
        for parent in sem.nodes().ancestors(node.id()) {
            let (name, span) = match parent.kind() {
                AstKind::StaticMemberExpression(m) if m.object.span().end == end => {
                    (m.property.name.as_str(), m.property.span)
                }
                AstKind::TSQualifiedName(q) if q.left.span().end == end => {
                    (q.right.name.as_str(), q.right.span)
                }
                AstKind::NewExpression(n) if n.callee.span().end == end => {
                    end = n.span.end;
                    continue;
                }
                AstKind::ParenthesizedExpression(p) => {
                    end = p.span.end;
                    continue;
                }
                _ => break,
            };
            key = key.member(name);
            end = span.end;
            out.push(Site::new(file, key.clone(), bytes(span), Kind::Call));
        }
    }
    out
}
