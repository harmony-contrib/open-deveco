//! Reorder parameters by identity, not by matching substrings in the body.
//! A change that could drop, repeat, or reorder effects has no safe preview.
use super::*;

fn prototype(text: &str) -> CoreResult<Subject> {
    let alloc = Allocator::default();
    let result = Parser::new(&alloc, text, oxc_span::SourceType::ts()).parse();
    if result.fatal_error || !result.diagnostics.is_empty() || result.program.body.len() != 1 {
        return Err(invalid(
            "Enter one function name, parameter list and optional return type",
        ));
    }
    let id = "function ".len();
    let s = subject(Path::new("signature.ts"), text, &(id..id))?;
    if s.span.end != text.len() || s.routine()?.body.start != text.len() - 2 {
        return Err(invalid("Enter only a function signature"));
    }
    Ok(s)
}

fn rename(
    ctx: &Context<'_>,
    name: &str,
    uses: &Sites,
    edits: &mut BTreeMap<PathBuf, Edits>,
) -> CoreResult<()> {
    if name == ctx.name() {
        return Ok(());
    }
    if let Some(owner) = &ctx.target.member {
        let model = Model::parse(ctx.file, ctx.text);
        if model
            .methods
            .iter()
            .map(|m| &m.name)
            .chain(model.fields.iter().map(|m| &m.name))
            .any(|id| owner.contains(&id.start) && &ctx.text[id.clone()] == name)
        {
            return Err(invalid("Member name already exists"));
        }
        for span in uses.get(ctx.file).into_iter().flatten() {
            edits
                .entry(ctx.file.into())
                .or_default()
                .push((span.clone(), name.into()));
        }
    } else {
        let rewritten = oxc_engine::rename_in_workspace(
            ctx.file,
            ctx.text,
            position_at(ctx.text, ctx.target.id.start),
            name,
            &ctx.docs,
            &ctx.index,
        )?
        .ok_or_else(|| invalid("Cannot rename this function"))?;
        for file in rewritten.file_edits {
            if ctx.index.file(&file.file).is_some_and(|f| {
                f.declarations.iter().any(|d| d.name == name)
                    || f.imports.iter().any(|i| i.local == name)
            }) {
                return Err(invalid(format!(
                    "Name {name} already exists in {}",
                    file.file.display()
                )));
            }
            let text = ctx.read(&file.file)?;
            for span in TextRange::byte_ranges(&text, file.edits.iter().map(|e| e.range))? {
                if file.file != ctx.file || span != ctx.target.id {
                    edits
                        .entry(file.file.clone())
                        .or_default()
                        .push((span, name.into()));
                }
            }
        }
    }
    Ok(())
}

pub(super) fn apply(ctx: &Context<'_>, signature: &str) -> CoreResult<SourcePlan> {
    let old = ctx.target.routine()?;
    if signature == ctx.target.signature(ctx.text)? {
        return Err(invalid("The signature has not changed"));
    }
    let text = format!("function {signature} {{}}");
    let new = prototype(&text)?;
    let next = new.routine()?;
    let name = &text[new.id.clone()];
    let old_names = old
        .params
        .iter()
        .map(|p| &ctx.text[p.id.clone()])
        .collect::<Vec<_>>();
    let names = next
        .params
        .iter()
        .map(|p| &text[p.id.clone()])
        .collect::<Vec<_>>();
    if names.iter().collect::<BTreeSet<_>>().len() != names.len() {
        return Err(invalid("Duplicate parameter name"));
    }
    let mut edits: BTreeMap<PathBuf, Edits> = BTreeMap::new();
    let local = edits.entry(ctx.file.to_owned()).or_default();
    local.push((ctx.target.id.start..old.body.start, format!("{signature} ")));
    let model = Model::parse(ctx.file, ctx.text);
    let mut order = Vec::new();
    for (i, id) in names.iter().enumerate() {
        if let Some(before) = old_names.iter().position(|p| p == id) {
            order.push(Some(before));
        } else if names.len() == old_names.len() && !names.contains(&old_names[i]) {
            if model
                .locals
                .iter()
                .any(|b| old.body.contains(&b.name.start) && &ctx.text[b.name.clone()] == *id)
                || model
                    .references
                    .iter()
                    .any(|(s, _)| old.body.contains(&s.start) && &ctx.text[s.clone()] == *id)
            {
                return Err(invalid("Renaming would shadow another binding"));
            }
            order.push(Some(i));
            for (r, decl) in &model.references {
                if old.params[i].id == *decl && old.body.contains(&r.start) {
                    local.push((r.clone(), (*id).to_owned()))
                }
            }
        } else if next.params[i].optional {
            order.push(None)
        } else {
            return Err(invalid("New parameters need a default value or ?"));
        }
    }
    for (i, param) in old.params.iter().enumerate() {
        if !order.contains(&Some(i))
            && model
                .references
                .iter()
                .any(|(s, id)| *id == param.id && old.body.contains(&s.start))
        {
            return Err(invalid(
                "Cannot remove a parameter still used by the function",
            ));
        }
    }
    let uses = ctx.uses()?;
    rename(ctx, name, &uses, &mut edits)?;
    for (path, sites) in uses {
        if !ctx.index.editable(&path) {
            return Err(invalid("Read-only call site"));
        }
        let source = ctx.read(&path)?;
        for call in calls(&path, &source, &sites, true)? {
            if call.args.len() > old.params.len() {
                return Err(invalid("Unsupported argument count"));
            }
            let mut args = Vec::new();
            for (i, from) in order.iter().enumerate() {
                let value = from.and_then(|i| call.args.get(i));
                if value.is_none() && !next.params[i].optional {
                    return Err(invalid("A call is missing a required argument"));
                }
                args.push(value.cloned());
            }
            while args.last().is_some_and(Option::is_none) {
                args.pop();
            }
            let args: Vec<_> = args
                .into_iter()
                .map(|arg| arg.unwrap_or_else(|| "undefined".into()))
                .collect();
            if args != call.args {
                if !call.simple
                    || source[call.params.clone()].contains("/*")
                    || source[call.params.clone()].contains("//")
                {
                    return Err(invalid(
                        "Cannot safely reorder or discard complex arguments",
                    ));
                }
                edits
                    .entry(path.clone())
                    .or_default()
                    .push((call.params, args.join(", ")));
            }
        }
    }
    let mut plan = SourcePlan::default();
    for (path, changes) in edits {
        let text = ctx.read(&path)?;
        plan.changes.push(change(&path, Some(&text), changes)?);
    }
    Ok(plan)
}
