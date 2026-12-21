use super::*;

fn inline_call(
    ctx: &Context<'_>,
    routine: &Routine,
    call: Call,
    model: &Model,
) -> CoreResult<(Range<usize>, String)> {
    if routine.asynchronous || !call.simple || call.args.len() != routine.params.len() {
        return Err(invalid(
            "Use a synchronous call with simple arguments and no omissions",
        ));
    }
    let body = if routine.builder {
        routine.body.start + 1..routine.body.end - 1
    } else {
        routine
            .simple_return
            .clone()
            .ok_or_else(|| invalid("Select a single-return function or an @Builder"))?
    };
    if ctx.target.span.contains(&call.span.start) {
        return Err(invalid("Cannot inline recursive calls"));
    }
    if routine.builder {
        let at = call.span.start;
        if !model
            .expressions
            .iter()
            .any(|s| s.start == at && s.end >= call.span.end)
            && !model.ui.contains(&call.span)
        {
            return Err(invalid("Select a stand-alone builder call"));
        }
    }
    let mut value = ctx.text[body.clone()].to_owned();
    let mut edits = Vec::new();
    for (usage, decl) in &model.references {
        if !body.contains(&usage.start) {
            continue;
        }
        if let Some(index) = routine.params.iter().position(|p| &p.id == decl) {
            edits.push((
                usage.start - body.start..usage.end - body.start,
                call.args[index].clone(),
            ));
        } else if !body.contains(&decl.start) {
            let name = &ctx.text[usage.clone()];
            if model.locals.iter().any(|l| {
                &ctx.text[l.name.clone()] == name
                    && l.name != *decl
                    && model
                        .method(call.span.start)
                        .is_some_and(|m| m.full.contains(&l.name.start))
            }) {
                return Err(invalid(
                    "An outer variable would be shadowed at the call site",
                ));
            }
        }
    }
    edits.sort_by_key(|(span, _)| span.start);
    for (span, arg) in edits.into_iter().rev() {
        value.replace_range(span, &arg)
    }
    let value = if routine.builder {
        let pad = indent(ctx.text, call.span.start);
        let rest = value.trim_matches(['\r', '\n']);
        let leading = &rest[..rest.len() - rest.trim_start().len()];
        rest.trim_end()
            .lines()
            .map(|line| line.strip_prefix(leading).unwrap_or(line))
            .collect::<Vec<_>>()
            .join(&format!("\n{pad}"))
    } else {
        format!("({value})")
    };
    Ok((call.span, value))
}

pub(super) fn apply(ctx: &Context<'_>) -> CoreResult<SourcePlan> {
    let mut references = ctx.uses()?;
    let sites = references.remove(ctx.file).unwrap_or_default();
    if !references.is_empty() || ctx.target.exported {
        return Err(invalid(
            "Inline only a private symbol with no external uses",
        ));
    }
    if sites.is_empty() {
        return Err(invalid("No uses to inline"));
    }
    let mut edits = vec![(ctx.target.span.clone(), String::new())];
    match &ctx.target.kind {
        Kind::Variable {
            init: Some(init),
            pure: true,
        } if ctx.target.member.is_none() => {
            let value = &ctx.text[init.clone()];
            let read_only = Model::analyze(ctx.file, ctx.text, |_, sem| {
                sem.nodes().iter().all(|node| {
                    let AstKind::IdentifierReference(id) = node.kind() else {
                        return true;
                    };
                    !sites.contains(&range(id.span))
                        || id
                            .reference_id
                            .get()
                            .is_some_and(|r| !sem.scoping().get_reference(r).is_write())
                })
            });
            if !read_only || sites.iter().any(|s| s.start < ctx.target.span.end) {
                return Err(invalid("Cannot inline a modified or hoisted binding"));
            }
            for span in sites {
                edits.push((span, format!("({value})")))
            }
        }
        Kind::Function(f) => {
            let model = Model::analyze(ctx.file, ctx.text, |model, sem| -> CoreResult<Model> {
                for node in sem.nodes().iter() {
                    let kind = node.kind();
                    if !f.body.contains(&(kind.span().start as usize)) {
                        continue;
                    }
                    match kind {
                        AstKind::IdentifierReference(id) if id.name == "arguments" => {
                            return Err(invalid("Cannot inline a function that reads arguments"));
                        }
                        AstKind::ThisExpression(_) if ctx.target.member.is_none() => {
                            return Err(invalid("Cannot inline a dynamic receiver"));
                        }
                        AstKind::IdentifierReference(id)
                            if id
                                .reference_id
                                .get()
                                .is_some_and(|r| sem.scoping().get_reference(r).is_write()) =>
                        {
                            let span = range(id.span);
                            if model.references.iter().any(|(usage, decl)| {
                                *usage == span && f.params.iter().any(|p| p.id == *decl)
                            }) {
                                return Err(invalid("Inlining would write to a caller's argument"));
                            }
                        }
                        _ => {}
                    }
                }
                Ok(model)
            })?;
            for call in calls(ctx.file, ctx.text, &sites, false)? {
                edits.push(inline_call(ctx, f, call, &model)?);
            }
        }
        _ => {
            return Err(invalid(
                "Select a variable with a constant initializer, a function, or a builder",
            ));
        }
    }
    ctx.one(edits)
}
