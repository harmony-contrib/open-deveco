//! Use the original syntax and bindings to decide which edits preserve scope
//! and control flow. A byte range alone cannot distinguish an expression
//! from a fragment of a statement.
use super::*;
use oxc_ast::ast::Statement;
use oxc_semantic::Semantic;

#[derive(Clone, Copy, Debug)]
pub(super) enum Target {
    Other,
    Local(usize),
    Value,
    Method {
        returns: bool,
        value: bool,
        awaited: bool,
        static_: bool,
        top: bool,
    },
}

fn value(kind: AstKind<'_>) -> bool {
    kind.is_literal()
        || kind.is_member_expression_kind()
        || matches!(
            kind,
            AstKind::IdentifierReference(_)
                | AstKind::ThisExpression(_)
                | AstKind::CallExpression(_)
                | AstKind::NewExpression(_)
                | AstKind::BinaryExpression(_)
                | AstKind::UnaryExpression(_)
                | AstKind::AwaitExpression(_)
                | AstKind::LogicalExpression(_)
                | AstKind::ConditionalExpression(_)
                | AstKind::ParenthesizedExpression(_)
                | AstKind::ArrayExpression(_)
                | AstKind::ObjectExpression(_)
                | AstKind::ChainExpression(_)
        )
}

pub(super) fn expression(
    semantic: &Semantic<'_>,
    sel: &Range<usize>,
    local: bool,
) -> CoreResult<Target> {
    let nodes = semantic.nodes();
    let node = nodes
        .iter()
        .find(|n| range(n.kind().span()) == *sel && value(n.kind()))
        .ok_or_else(|| invalid("Select a complete expression"))?;
    let kind = node.kind();
    let parent = nodes.parent_kind(node.id());
    if matches!(kind, AstKind::IdentifierReference(_))
        && kind.ident_reference_is_assigned_to_in_parent(&parent)
        || kind
            .as_member_expression_kind()
            .is_some_and(|m| m.is_assigned_to_in_parent(&parent))
        || parent.is_callee_with_span(kind.span())
    {
        return Err(invalid(
            "Select a value, not an assignment target or callee",
        ));
    }
    if !local {
        return Ok(Target::Value);
    }
    // Keep the declaration in the same statement list. Hoisting across
    // a short-circuit, a loop condition or an expression closure changes
    // when (and sometimes whether) the selected code is evaluated.
    for ancestor in nodes.ancestors(node.id()) {
        let k = ancestor.kind();
        if k.is_function_like()
            || matches!(
                k,
                AstKind::LogicalExpression(_)
                    | AstKind::ConditionalExpression(_)
                    | AstKind::ChainExpression(_)
            )
        {
            break;
        }
        if k.is_statement() {
            if (matches!(k, AstKind::VariableDeclaration(d) if d.declarations.len() == 1)
                || matches!(
                    k,
                    AstKind::ReturnStatement(_)
                        | AstKind::ExpressionStatement(_)
                        | AstKind::ThrowStatement(_)
                ))
                && matches!(
                    nodes.parent_kind(ancestor.id()),
                    AstKind::BlockStatement(_) | AstKind::FunctionBody(_) | AstKind::Program(_)
                )
            {
                return Ok(Target::Local(k.span().start as usize));
            }
            break;
        }
    }
    Err(invalid("Select a value in a statement inside a block"))
}

pub(super) fn statements(body: &[Statement<'_>], sel: &Range<usize>) -> Option<Span> {
    let first = body
        .iter()
        .position(|s| s.span().start as usize == sel.start)?;
    let last = body[first..]
        .iter()
        .find(|s| s.span().end as usize == sel.end)?;
    Some(last.span())
}

pub(super) fn target(
    model: &Model,
    semantic: &Semantic<'_>,
    sel: &Range<usize>,
    action: ArkAction,
    name: &str,
    text: &str,
) -> CoreResult<Target> {
    if matches!(action, Variable | Constant) {
        let scope = model
            .method(sel.start)
            .map_or(0..text.len(), |m| m.full.clone());
        if model
            .locals
            .iter()
            .any(|v| scope.contains(&v.name.start) && &text[v.name.clone()] == name)
            || semantic.nodes().iter().any(|node| {
                matches!(node.kind(), AstKind::IdentifierReference(id) if scope.contains(&(id.span.start as usize)) && id.name == name)
            })
        {
            return Err(invalid("Variable already exists"));
        }
        return expression(semantic, sel, true);
    }
    if action != Method {
        return Ok(Target::Other);
    }
    let method = model
        .method(sel.start)
        .filter(|m| {
            m.body
                .as_ref()
                .is_some_and(|b| b.start < sel.start && sel.end < b.end)
        })
        .ok_or_else(|| invalid("Select code in one method"))?;
    let nodes = semantic.nodes();
    let (top, static_, asynchronous) = nodes
        .iter()
        .find_map(|n| match n.kind() {
            AstKind::MethodDefinition(m) if range(m.span) == method.full => {
                Some((false, m.r#static, m.value.r#async))
            }
            AstKind::Function(f)
                if range(f.span) == method.full
                    && f.is_function_declaration()
                    && !nodes.ancestors(n.id()).any(|a| a.kind().is_function_like()) =>
            {
                Some((true, false, f.r#async))
            }
            _ => None,
        })
        .ok_or_else(|| invalid("Select code inside a method or top-level function"))?;
    let mut awaited = false;
    let last = nodes.iter().find_map(|n| match n.kind() {
        AstKind::FunctionBody(b) => statements(&b.statements, sel),
        AstKind::BlockStatement(b) => statements(&b.body, sel),
        _ => None,
    });
    let mut returns = false;
    for n in nodes.iter() {
        let k = n.kind();
        let span = k.span();
        if !sel.contains(&(span.start as usize)) || span.end as usize > sel.end {
            continue;
        }
        match k {
            AstKind::AwaitExpression(_) if asynchronous => awaited = true,
            AstKind::ReturnStatement(_) if Some(span) == last => returns = true,
            AstKind::ThisExpression(_) if top => {
                return Err(invalid("Cannot move a dynamic receiver"));
            }
            AstKind::AwaitExpression(_) => return Err(invalid("Await requires an async function")),
            AstKind::ReturnStatement(_)
            | AstKind::BreakStatement(_)
            | AstKind::ContinueStatement(_)
            | AstKind::YieldExpression(_)
            | AstKind::Super(_) => {
                return Err(invalid("Cannot move control flow across a method boundary"));
            }
            AstKind::IdentifierReference(id) => {
                if id.name == "arguments" {
                    return Err(invalid("Cannot move arguments to another method"));
                }
                if let Some(reference) = id.reference_id.get() {
                    let r = semantic.scoping().get_reference(reference);
                    if let Some(symbol) = r.symbol_id() {
                        let decl = semantic.scoping().symbol_span(symbol).start as usize;
                        if method.full.contains(&decl)
                            && !sel.contains(&decl)
                            && (r.is_write() || !model.locals.iter().any(|v| v.name.start == decl))
                        {
                            return Err(invalid(
                                "Cannot move a write or an unsupported capture to another method",
                            ));
                        }
                    }
                }
            }
            _ => {}
        }
    }
    if model
        .references
        .iter()
        .any(|(usage, decl)| sel.contains(&decl.start) && !sel.contains(&usage.start))
    {
        return Err(invalid(
            "A selected declaration is still used outside the selection",
        ));
    }
    let value = last.is_none();
    if value {
        expression(semantic, sel, false)?;
    }
    Ok(Target::Method {
        returns,
        value,
        awaited,
        static_,
        top,
    })
}
