use super::*;

pub(super) fn extract(
    text: &str,
    model: &Model,
    sel: Range<usize>,
    target: Target,
    name: &str,
) -> CoreResult<String> {
    let Target::Method {
        returns,
        value,
        awaited,
        static_,
        top,
    } = target
    else {
        return Err(invalid("Select a method body"));
    };
    let method = model
        .method(sel.start)
        .ok_or_else(|| invalid("Select code in one method"))?;
    let owner = model.owner(method.name.start);
    let (scope, receiver, padding, at) = if top {
        (0..text.len(), String::new(), "", text.len())
    } else {
        let owner = owner.ok_or_else(|| invalid("Select a method"))?;
        let prefix = if static_ {
            format!("{}.", &text[owner.name.clone()])
        } else {
            "this.".into()
        };
        (owner.body.clone(), prefix, "  ", owner.body.end - 1)
    };
    let exists = |span: &Range<usize>| scope.contains(&span.start) && &text[span.clone()] == name;
    if model.methods.iter().any(|m| exists(&m.name))
        || model.fields.iter().any(|m| exists(&m.name))
        || top
            && (model.types.iter().any(|m| exists(&m.name))
                || model.locals.iter().any(|m| exists(&m.name)))
    {
        return Err(invalid("The selected name is already in use"));
    }
    let mut captures = BTreeMap::new();
    for (usage, decl) in &model.references {
        if !sel.contains(&usage.start)
            || sel.contains(&decl.start)
            || !method.full.contains(&decl.start)
        {
            continue;
        }
        let binding = model
            .locals
            .iter()
            .find(|v| v.name.start == decl.start)
            .ok_or_else(|| invalid("Unsupported capture"))?;
        let ty = infer_binding_type(text, model, owner, method, binding)
            .ok_or_else(|| invalid("Add an explicit type to the captured variable"))?;
        captures.insert(&text[usage.clone()], ty);
    }
    let args = captures.keys().copied().collect::<Vec<_>>().join(", ");
    let params = captures
        .iter()
        .map(|(k, v)| format!("{k}: {v}"))
        .collect::<Vec<_>>()
        .join(", ");
    let prefix = indent(text, sel.start);
    let code = &text[sel.clone()];
    let tail = if code.ends_with(';') { ";" } else { "" };
    let body = code
        .lines()
        .enumerate()
        .map(|(i, line)| {
            let line = line.strip_prefix(prefix).unwrap_or(line);
            let ret = if value && i == 0 { "return " } else { "" };
            format!("{padding}  {ret}{line}")
        })
        .collect::<Vec<_>>()
        .join("\n");
    let modifier = if static_ { "static " } else { "" };
    let async_ = if awaited { "async " } else { "" };
    let await_ = if awaited { "await " } else { "" };
    let function = if top { "function " } else { "" };
    let forward = if returns { "return " } else { "" };
    let mut result = text.to_owned();
    result.insert_str(
        at,
        &format!(
            "\n{padding}{modifier}{async_}{function}{name}({params}) {{\n{body}\n{padding}}}\n"
        ),
    );
    let call = format!("{await_}{receiver}{name}({args})");
    let call = if value && awaited && !code.trim_start().starts_with("await ") {
        format!("({call})")
    } else {
        call
    };
    result.replace_range(sel, &format!("{forward}{call}{tail}"));
    Ok(result)
}
