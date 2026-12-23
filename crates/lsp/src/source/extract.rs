mod inherit;
mod method;
#[cfg(test)]
mod refactor_tests;
mod selection;
mod surround;
mod transform;
use super::*;
use super::{doc, parameter, style, wrap};
use ArkAction::*;
use open_deveco_core::ResourceEdit;
use open_deveco_core::source::ResourceSpec;
use selection::Target;
use std::collections::BTreeMap;

fn indent(text: &str, at: usize) -> &str {
    let current = text[..at].rsplit('\n').next().unwrap_or_default();
    &current[..current.len() - current.trim_start().len()]
}

fn block(raw: &str, prefix: &str) -> String {
    raw.lines()
        .map(|line| format!("    {}", line.strip_prefix(prefix).unwrap_or(line)))
        .collect::<Vec<_>>()
        .join("\n")
}
fn identifier(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_alphabetic() || c == '_')
        && chars.all(|c| c.is_alphanumeric() || c == '_')
        && !matches!(
            name,
            "this"
                | "super"
                | "function"
                | "let"
                | "const"
                | "class"
                | "struct"
                | "interface"
                | "return"
                | "export"
                | "new"
                | "default"
                | "import"
        )
}
fn signature<'a>(text: &'a str, m: &super::Method) -> &'a str {
    text[m.name.start..m.body.as_ref().map_or(m.full.end, |body| body.start)]
        .trim()
        .trim_end_matches(';')
}
fn implement(file: &Path, text: &str, owner: &Type, model: &Model) -> CoreResult<String> {
    let mut out = BTreeMap::new();
    let mut signatures = |src: &str, index: &Model| {
        for m in &index.methods {
            let Some(parent) = index.owner(m.full.start) else {
                continue;
            };
            let key = &src[m.name.clone()];
            if owner.parents.iter().any(|p| p == &src[parent.name.clone()])
                && !model.methods.iter().any(|current| {
                    contains(&owner.body, current.name.start) && key == &text[current.name.clone()]
                })
            {
                out.insert(
                    key.to_owned(),
                    format!(
                        "  {} {{\n    throw new Error('Not implemented')\n  }}",
                        signature(src, m)
                    ),
                );
            }
        }
    };
    signatures(text, model);
    if let Some(base) = file.parent() {
        for (_, spec) in &model.imports {
            if !spec.starts_with('.') {
                continue;
            }
            let path = base.join(spec);
            for candidate in [
                path.clone(),
                path.with_extension("ets"),
                path.with_extension("ts"),
            ] {
                if candidate.is_file() && !candidate.is_symlink() {
                    let other = fs::read_to_string(&candidate).map_err(invalid)?;
                    signatures(&other, &Model::parse(&candidate, &other));
                    break;
                }
            }
        }
    }
    if out.is_empty() {
        return Err(invalid("No inherited methods to implement"));
    }
    Ok(out.into_values().collect::<Vec<_>>().join("\n\n"))
}
fn generate(
    manager: &LspManager,
    action: ArkAction,
    file: &Path,
    text: &str,
    at: usize,
    model: &Model,
    name: &str,
) -> CoreResult<String> {
    let owner = model
        .owner(at)
        .ok_or_else(|| invalid("Place the caret inside a class or component"))?;
    let fields = model
        .fields
        .iter()
        .filter(|v| contains(&owner.body, v.name.start))
        .collect::<Vec<_>>();
    let methods = model
        .methods
        .iter()
        .filter(|v| contains(&owner.body, v.name.start))
        .collect::<Vec<_>>();
    if action == Interface {
        let mut members = vec![];
        for field in &fields {
            if !field.ty.is_empty() && !text[field.full.clone()].contains("private ") {
                members.push(format!("  {}: {}", &text[field.name.clone()], field.ty));
            }
        }
        for method in &methods {
            if &text[method.name.clone()] != "constructor"
                && !text[method.full.clone()].starts_with("private ")
            {
                members.push(format!("  {}", signature(text, method)));
            }
        }
        if members.is_empty() {
            return Err(invalid("No public members"));
        }
        let mut result = text.to_owned();
        if !owner.component {
            let old = &text[owner.name.end..owner.body.start];
            let clause = if old.contains("implements ") {
                ", "
            } else {
                " implements "
            };
            result.replace_range(
                owner.name.end..owner.body.start,
                &format!("{}{clause}{name} ", old.trim_end()),
            );
        }
        return Ok(format!(
            "interface {name} {{\n{}\n}}\n\n{result}",
            members.join("\n")
        ));
    }
    let body = match action {
        Constructor => return inherit::constructor(manager, file, text, owner, model),
        Override => return inherit::generate(manager, file, text, owner, model, name),
        Implement => implement(file, text, owner, model)?,
        _ => {
            let field = fields
                .iter()
                .find(|f| contains(&f.full, at))
                .or_else(|| fields.first())
                .filter(|f| !f.ty.is_empty())
                .ok_or_else(|| invalid("Select a typed field"))?;
            let id = &text[field.name.clone()];
            let ty = &field.ty;
            let mut chars = id.trim_start_matches('_').chars();
            let suffix = format!(
                "{}{}",
                chars
                    .next()
                    .ok_or_else(|| invalid("Empty field"))?
                    .to_uppercase(),
                chars.as_str()
            );
            let mut out = vec![];
            if action != Setter
                && !methods
                    .iter()
                    .any(|m| text[m.name.clone()] == format!("get{suffix}"))
            {
                out.push(format!(
                    "  get{suffix}(): {ty} {{\n    return this.{id}\n  }}"
                ));
            }
            if action != Getter
                && !text[field.full.clone()].contains("readonly ")
                && !methods
                    .iter()
                    .any(|m| text[m.name.clone()] == format!("set{suffix}"))
            {
                out.push(format!(
                    "  set{suffix}(value: {ty}): void {{\n    this.{id} = value\n  }}"
                ));
            }
            if out.is_empty() {
                return Err(invalid("No missing accessors"));
            }
            out.join("\n\n")
        }
    };
    let mut result = text.to_owned();
    result.insert_str(owner.body.end - 1, &format!("\n{body}\n"));
    Ok(result)
}

fn export(file: &Path, text: &str, at: usize, model: &Model) -> CoreResult<SourcePlan> {
    let root = file
        .ancestors()
        .skip(1)
        .find(|d| d.join("oh-package.json5").is_file())
        .ok_or_else(|| invalid("Missing module package"))?;
    let index = root.join("Index.ets");
    if index == file || index.is_symlink() {
        return Err(invalid("Select a module declaration outside Index.ets"));
    }
    let before = index
        .try_exists()
        .map_err(invalid)?
        .then(|| fs::read_to_string(&index))
        .transpose()
        .map_err(invalid)?;
    let mut after = before.clone().unwrap_or_default();
    let decl = model
        .owner(at)
        .map(|t| t.name.clone())
        .or_else(|| model.method(at).map(|m| m.name.clone()))
        .ok_or_else(|| invalid("Select an exported declaration"))?;
    let name = &text[decl.clone()];
    let prefix = text[..decl.start]
        .rsplit(['\n', '}'])
        .next()
        .unwrap_or_default()
        .trim_start();
    if !prefix.starts_with("export ") {
        return Err(invalid("The declaration must be exported"));
    }
    let spec = moves::relative(root, &file.with_extension(""));
    let item = if prefix.starts_with("export default ") {
        format!("default as {name}")
    } else {
        name.to_owned()
    };
    let line = format!("export {{ {item} }} from '{spec}'");
    if after
        .lines()
        .any(|v| v.trim().trim_end_matches(';') == line)
    {
        return Err(invalid("Already exported"));
    }
    if !after.is_empty() && !after.ends_with('\n') {
        after.push('\n');
    }
    after.push_str(&line);
    after.push('\n');
    Ok(SourcePlan {
        changes: vec![SourceChange {
            path: index,
            before,
            after,
        }],
        ..Default::default()
    })
}

fn infer_binding_type<'a>(
    text: &'a str,
    model: &'a Model,
    owner: Option<&Type>,
    method: &super::Method,
    binding: &'a Binding,
) -> Option<&'a str> {
    if !binding.ty.is_empty() {
        return Some(binding.ty.as_str());
    }
    let init = text[binding.init.clone()?].trim();
    if let Some(field_name) = init.strip_prefix("this.") {
        let field_name = field_name.trim();
        let owner = owner?;
        return model
            .fields
            .iter()
            .find(|f| {
                contains(&owner.body, f.name.start)
                    && &text[f.name.clone()] == field_name
                    && !f.ty.is_empty()
            })
            .map(|f| f.ty.as_str());
    }
    // Check direct alias of another typed local variable in the same method.
    if identifier(init) {
        return model
            .locals
            .iter()
            .find(|other| {
                contains(&method.full, other.name.start)
                    && other.name.start < binding.name.start
                    && &text[other.name.clone()] == init
                    && !other.ty.is_empty()
            })
            .map(|other| other.ty.as_str());
    }
    // Basic comparison/logical expressions yield boolean.
    if init.contains("===")
        || init.contains("!==")
        || init.contains("==")
        || init.contains("!=")
        || init.contains("&&")
        || init.contains("||")
        || init.starts_with('!')
    {
        return Some("boolean");
    }
    None
}

fn subtree(
    text: &str,
    model: &Model,
    sel: Range<usize>,
    action: ArkAction,
    name: &str,
) -> CoreResult<String> {
    let owner = model
        .owner(sel.start)
        .ok_or_else(|| invalid("Select a method body"))?;
    let method = model
        .method(sel.start)
        .filter(|m| m.body.as_ref().is_some_and(|b| sel.end < b.end))
        .ok_or_else(|| invalid("Select code in one method"))?;
    if !owner.component
        || !model
            .ui
            .iter()
            .chain(model.expressions.iter())
            .any(|r| r.start == sel.start && r.end == sel.end)
    {
        return Err(invalid("Select one complete ArkUI subtree"));
    }
    let mut captured = BTreeMap::new();
    let mut refs = vec![];
    for (usage, decl) in &model.references {
        if usage.start < sel.start
            || usage.end > sel.end
            || contains(&sel, decl.start)
            || !contains(&method.full, decl.start)
        {
            continue;
        }
        if let Some(binding) = model.locals.iter().find(|v| v.name.start == decl.start) {
            let inferred = infer_binding_type(text, model, Some(owner), method, binding)
                .ok_or_else(|| invalid("Add an explicit type to the captured variable"))?;
            captured.insert(&text[usage.clone()], inferred);
            refs.push(usage.clone());
        }
    }
    let prefix = indent(text, sel.start);
    let mut raw = text[sel.clone()].to_owned();
    let mut next = text.to_owned();
    if action == Component {
        if model.types.iter().any(|t| &text[t.name.clone()] == name) {
            return Err(invalid("Type already exists"));
        }
        let mut args = vec![];
        let mut fields = vec![];
        let mut replacements = Vec::<(Range<usize>, String)>::new();
        let mut used = BTreeMap::<String, bool>::new();
        for (span, id) in &model.members {
            if span.start < sel.start || span.end > sel.end {
                continue;
            }
            let write = model.writes.iter().any(|w| w.field == *span);
            *used.entry(id.clone()).or_default() |= write;
        }
        for (id, modify) in used {
            let field = model
                .fields
                .iter()
                .find(|v| contains(&owner.body, v.name.start) && text[v.name.clone()] == id)
                .filter(|f| !f.ty.is_empty())
                .ok_or_else(|| invalid(format!("Cannot safely capture this.{id}")))?;
            let annotation = &text[field.full.clone()];
            if owner.v2 {
                fields.push(format!("  @Require @Param {id}: {}", field.ty));
                if modify {
                    let prefix = &text[field.full.start..field.name.start];
                    if !["@Local", "@Provider", "@Consumer", "@Once"]
                        .iter()
                        .any(|tag| prefix.contains(tag))
                    {
                        return Err(invalid(format!("Cannot write synchronized input {id}")));
                    }
                    fields.push(format!(
                        "  @Event ${id}: (value: {}) => void = () => {{}}",
                        field.ty
                    ));
                    args.push(format!("{id}: this.{id}!!"));
                    for write in model.writes.iter().filter(|w| {
                        w.full.start >= sel.start
                            && w.full.end <= sel.end
                            && text[w.field.clone()] == format!("this.{id}")
                    }) {
                        if !write.standalone {
                            return Err(invalid(
                                "A two-way binding cannot preserve an assignment result used by another expression",
                            ));
                        }
                        let callback = format!("this.${id}");
                        match &write.right {
                            Some(rhs) => {
                                let (start, end) = match write.op.as_str() {
                                    "=" => (format!("{callback}("), ")"),
                                    "+=" | "-=" | "*=" | "/=" | "%=" => {
                                        (format!("{callback}(this.{id} {} (", &write.op[..1]), "))")
                                    }
                                    _ => return Err(invalid("Unsupported two-way assignment")),
                                };
                                replacements.push((write.full.start..rhs.start, start));
                                replacements.push((rhs.end..rhs.end, end.into()));
                            }
                            None => {
                                let op = if write.op == "++" { "+" } else { "-" };
                                replacements.push((
                                    write.full.clone(),
                                    format!("{callback}(this.{id} {op} 1)"),
                                ));
                            }
                        }
                    }
                } else {
                    args.push(format!("{id}: this.{id}"));
                }
                continue;
            }
            let reactive = ["@State", "@Prop", "@Link", "@Provide"]
                .iter()
                .any(|tag| annotation.contains(tag));
            if modify && !reactive {
                return Err(invalid(format!("Writable {id} requires a state property")));
            }
            let (decorator, value) = if modify {
                ("@Link ", format!("${id}"))
            } else if reactive {
                ("@Prop ", format!("this.{id}"))
            } else {
                ("", format!("this.{id}"))
            };
            fields.push(format!("  {decorator}{id}: {}", field.ty));
            args.push(format!("{id}: {value}"));
        }
        for (id, ty) in &captured {
            let input = if owner.v2 { "@Require @Param" } else { "@Prop" };
            fields.push(format!("  {input} {id}: {ty}"));
            args.push(format!("{id}: {id}"));
        }
        replacements.extend(
            refs.into_iter()
                .map(|span| (span.start..span.start, "this.".into())),
        );
        replacements.sort_by_key(|(range, _)| (range.start, range.end));
        for (range, replacement) in replacements.into_iter().rev() {
            raw.replace_range(range.start - sel.start..range.end - sel.start, &replacement);
        }
        let call = if args.is_empty() {
            format!("{name}()")
        } else {
            format!("{name}({{ {} }})", args.join(", "))
        };
        next.replace_range(sel, &call);
        next.push_str(&format!(
            "\n@{}\nstruct {name} {{\n{}\n  build() {{\n{}\n  }}\n}}\n",
            if owner.v2 { "ComponentV2" } else { "Component" },
            fields.join("\n"),
            block(&raw, prefix)
        ));
    } else {
        if model
            .methods
            .iter()
            .any(|m| contains(&owner.body, m.name.start) && &text[m.name.clone()] == name)
            || model
                .fields
                .iter()
                .any(|f| contains(&owner.body, f.name.start) && &text[f.name.clone()] == name)
        {
            return Err(invalid("Method already exists"));
        }
        let args = captured.keys().copied().collect::<Vec<_>>().join(", ");
        let params = captured
            .iter()
            .map(|(k, v)| format!("{k}: {v}"))
            .collect::<Vec<_>>()
            .join(", ");
        next.insert_str(
            owner.body.end - 1,
            &format!(
                "\n  @Builder\n  {name}({params}) {{\n{}\n  }}\n",
                block(&raw, prefix)
            ),
        );
        let end = if raw.ends_with(';') { ";" } else { "" };
        next.replace_range(sel, &format!("this.{name}({args}){end}"));
    }
    Ok(next)
}

fn resource_plan(
    file: &Path,
    text: &str,
    sel: Range<usize>,
    spec: &ResourceSpec,
    model: &Model,
) -> CoreResult<(String, ResourceEdit)> {
    let string_hit = model
        .literals
        .iter()
        .find(|(span, _)| contains(span, sel.start) && sel.end <= span.end);
    let number_hit = model
        .numbers
        .iter()
        .find(|(span, _)| contains(span, sel.start) && sel.end <= span.end);
    let (span, value, inferred) = match (string_hit, number_hit) {
        (Some((span, value)), _) => {
            let detected = if value.strip_prefix('#').is_some_and(|hex| {
                matches!(hex.len(), 3 | 4 | 6 | 8) && hex.bytes().all(|b| b.is_ascii_hexdigit())
            }) {
                "color"
            } else {
                "string"
            };
            (span.start..span.end, value.as_str().to_owned(), detected)
        }
        (None, Some((span, value))) => (span.start..span.end, value.as_str().to_owned(), "float"),
        _ => return Err(invalid("Select a string, color or numeric literal")),
    };
    if model.imports.iter().any(|(s, _)| *s == span) {
        return Err(invalid("Import paths are not resources"));
    }
    let kind = if spec.kind.trim().is_empty() {
        inferred
    } else {
        spec.kind.trim()
    };
    if !matches!(kind, "string" | "color" | "float") {
        return Err(invalid("Resource type must be string, color or float"));
    }
    if inferred == "float" && kind != "float" {
        return Err(invalid("Numeric literals must use the float resource type"));
    }
    if inferred != "float" && kind == "float" && value.parse::<f64>().is_err() {
        return Err(invalid("The selected literal is not a number"));
    }
    if inferred == "color" && kind != "color" {
        return Err(invalid("Color literals must use the color resource type"));
    }
    let qualifier = if spec.qualifier.trim().is_empty() {
        "base"
    } else {
        spec.qualifier.trim()
    };
    if open_deveco_core::ResourceQualifier::from_folder(qualifier).is_none() {
        return Err(invalid("Invalid resource qualifier directory"));
    }
    let main = file
        .ancestors()
        .find(|d| d.join("module.json5").is_file())
        .ok_or_else(|| invalid("No owning module"))?;
    let directory = main.join("resources");
    let mut after = text.to_owned();
    after.replace_range(span, &format!("$r('app.{kind}.{}')", spec.name.trim()));
    let edit = ResourceEdit {
        directory,
        qualifier: qualifier.into(),
        kind: kind.into(),
        name: spec.name.trim().into(),
        expected: None,
        value,
    };
    Ok((after, edit))
}

impl LspManager {
    pub(crate) fn extract_resource(
        &self,
        file: &Path,
        text: &str,
        range: TextRange,
        spec: &ResourceSpec,
    ) -> CoreResult<SourcePlan> {
        let name = spec.name.trim();
        if !identifier(name) {
            return Err(invalid("Enter a valid, non-reserved identifier"));
        }
        let sel = selected(text, range)?;
        let model = Model::parse(file, text);
        let (mut after, edit) = resource_plan(file, text, sel, spec, &model)?;
        if text.contains("\r\n") {
            after = after.replace("\r\n", "\n").replace('\n', "\r\n");
        }
        Ok(SourcePlan {
            changes: vec![SourceChange {
                path: file.into(),
                before: Some(text.into()),
                after,
            }],
            resource: Some(edit),
            ..Default::default()
        })
    }

    pub(crate) fn source_options(
        &self,
        file: &Path,
        text: &str,
        span: TextRange,
        action: ArkAction,
    ) -> CoreResult<Vec<RefactorOption>> {
        let sel = selected(text, span)?;
        match action {
            Override => inherit::options(self, file, text, sel.start),
            ChangeSignature | MoveSymbol => transform::defaults(file, text, sel, action),
            Surround => surround::options(file, text, sel),
            WrapWith => wrap::wrap_options(file, text, sel),
            _ => Ok(vec![]),
        }
    }

    pub(crate) fn extract_source(
        &self,
        file: &Path,
        text: &str,
        range: TextRange,
        action: ArkAction,
        name: &str,
    ) -> CoreResult<SourcePlan> {
        let sel = selected(text, range)?;
        let name = name.trim();
        if matches!(
            action,
            Builder
                | Component
                | Variable
                | Constant
                | Method
                | Interface
                | TypeAlias
                | Resource
                | CreateResource
                | IntroduceParameterObject
        ) && !identifier(name)
        {
            return Err(invalid("Enter a valid, non-reserved identifier"));
        }
        let (model, target) = Model::analyze(file, text, |model, semantic| {
            let target = selection::target(&model, semantic, &sel, action, name, text);
            (model, target)
        });
        let target = target?;
        let mut plan = SourcePlan::default();
        let mut after = text.to_owned();
        match action {
            Export => return export(file, text, sel.start, &model),
            Resource | CreateResource => {
                let spec = ResourceSpec {
                    name: name.to_owned(),
                    kind: String::new(),
                    qualifier: "base".into(),
                };
                let (next, edit) = resource_plan(file, text, sel.clone(), &spec, &model)?;
                plan.resource = Some(edit);
                after = next;
            }
            WrapWith => after = wrap::apply_wrap(file, text, sel, name)?,
            RemoveWrap => after = wrap::remove_wrap(file, text, sel)?,
            ArkTsDoc => after = doc::generate(file, text, sel.start)?,
            IntroduceParameterObject => after = parameter::introduce(file, text, sel.start, name)?,
            ApplyCodeStyle => after = style::apply(file, text)?,
            Constructor | Override | Getter | Setter | Accessors | Implement | Interface => {
                after = generate(self, action, file, text, sel.start, &model, name)?
            }
            Inline | SafeDelete | ChangeSignature | MoveSymbol => {
                return transform::plan(self, file, text, sel, action, name);
            }
            Surround => after = surround::apply(file, text, sel, name)?,
            _ if sel.is_empty() => return Err(invalid("Select an expression or component")),
            Method => after = method::extract(text, &model, sel, target, name)?,
            Builder | Component => after = subtree(text, &model, sel, action, name)?,
            Variable | Constant => {
                let Target::Local(start) = target else {
                    return Err(invalid("Select a value in a statement"));
                };
                let prefix = indent(text, start);
                let keyword = if action == Variable { "let" } else { "const" };
                let decl = format!("{keyword} {name} = {};\n{prefix}", &text[sel.clone()]);
                after.replace_range(sel, name);
                after.insert_str(start, &decl);
            }
            TypeAlias => {
                let decl = format!("type {name} = {}\n\n", &text[sel.clone()]);
                after.replace_range(sel, name);
                after.insert_str(0, &decl);
            }
        }
        if text.contains("\r\n") {
            after = after.replace("\r\n", "\n").replace('\n', "\r\n");
        }
        plan.changes.push(SourceChange {
            path: file.into(),
            before: Some(text.into()),
            after,
        });
        Ok(plan)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_deveco_core::LspService;
    fn sel(text: &str, part: &str) -> TextRange {
        let at = text.find(part).unwrap();
        TextRange {
            start: position(text, at),
            end: position(text, at + part.len()),
        }
    }
    fn extract(text: &str, part: &str, action: ArkAction) -> CoreResult<String> {
        let plan = LspManager::new().ark_refactor(
            Path::new("A.ets"),
            text,
            sel(text, part),
            action,
            "result",
        )?;
        Ok(plan.changes.into_iter().next().unwrap().after)
    }

    #[test]
    fn method_forwards_return_values_and_local_extraction_stays_in_scope() {
        let text = "class A { f(x: number): number { return x + 1; } }";
        let code = extract(text, "return x + 1;", Method).unwrap();
        assert!(code.contains("{ return this.result(x); }"), "{code}");
        assert!(
            code.contains("result(x: number) {\n    return x + 1;"),
            "{code}"
        );
        let code = extract(text, "x + 1", Method).unwrap();
        assert!(code.contains("{ return this.result(x); }"), "{code}");
        for (action, keyword) in [(Variable, "let"), (Constant, "const")] {
            let code = extract(text, "x + 1", action).unwrap();
            assert!(
                code.contains(&format!("{{ {keyword} result = x + 1;\nreturn result; }}")),
                "{code}"
            );
        }
    }

    #[test]
    fn extraction_rejects_partial_nodes_escaping_locals_and_control_flow() {
        let text = "class A { f(x: number): number { let y = 1; if (x) return x; x += y; return x + y; } }";
        for part in ["x +", "if (x) return x;", "x += y;", "let y = 1;"] {
            assert!(extract(text, part, Method).is_err(), "{part}");
        }
        assert!(extract(text, "x +", Constant).is_err());
        assert!(
            extract(
                "class A { f() { return result + 1; } }",
                "result + 1",
                Variable
            )
            .is_err()
        );
        assert!(extract(text, "x += y;", Variable).is_err());
        let text = "class A { f(x: number) { while (x) { if (x) break; continue; } } }";
        for part in ["if (x) break;", "continue;"] {
            assert!(extract(text, part, Method).is_err());
        }
    }

    #[test]
    fn arkui_uses_links_for_writes_and_props_for_reads() {
        let file = Path::new("Index.ets");
        let text = "@Entry\n@Component\nstruct Index {\n  @State title: string = 'Hello'\n  build() {\n    Column() {\n      Text(this.title)\n      Button('Tap').onClick(() => { this.title = 'Hi' })\n    }\n  }\n}\n";
        let node = "Text(this.title)";
        let manager = LspManager::new();
        let extract = |action, part: &str| {
            manager
                .ark_refactor(file, text, sel(text, part), action, "Greeting")
                .unwrap()
                .changes
                .remove(0)
                .after
        };
        let builder = extract(Builder, node);
        assert!(builder.contains("@Builder\n  Greeting()"), "{builder}");
        assert!(builder.contains("this.Greeting()"));
        let component = extract(Component, node);
        assert!(component.contains("@Prop title: string"), "{component}");
        let link = extract(
            Component,
            "Button('Tap').onClick(() => { this.title = 'Hi' })",
        );
        assert!(link.contains("@Link title: string"), "{link}");
        assert!(link.contains("Greeting({ title: $title })"));
        assert!(
            manager
                .ark_refactor(file, text, sel(text, "Text(this"), Builder, "Greeting")
                .is_err()
        );
    }
    #[test]
    fn v2_extraction_keeps_inputs_and_two_way_updates_in_the_same_model() {
        let file = Path::new("App.ets");
        let text = "@ComponentV2\nstruct App {\n  @Local count: number = 1\n  @Param label: string = 'Go'\n  build() {\n    Column() {\n      Button(this.label).onClick(() => { this.count++ })\n    }\n  }\n}\n";
        let selected = sel(text, "Button(this.label).onClick(() => { this.count++ })");
        let manager = LspManager::new();
        let generate = |action| {
            manager
                .ark_refactor(file, text, selected, action, "ActionButton")
                .unwrap()
                .changes
                .remove(0)
                .after
        };
        let result = generate(Component);
        for part in [
            "@ComponentV2\nstruct ActionButton",
            "@Require @Param label: string",
            "@Event $count:",
            "count: this.count!!",
            "this.$count(this.count + 1)",
        ] {
            assert!(result.contains(part), "{part}: {result}");
        }
        assert!(!result.contains("@Prop") && !result.contains("@Link"));
        let builder = generate(Builder);
        assert!(
            builder.contains("@Builder")
                && builder.contains("this.count++")
                && builder.contains("this.ActionButton()"),
            "{builder}"
        );
    }

    #[test]
    fn extracts_literal_without_touching_its_neighbours() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join("module.json5"), "{}").unwrap();
        let file = root.join("Index.ets");
        let text = "const x = '🌅'; const c = '#abcdef';";
        for (value, kind) in [("🌅", "string"), ("#abcdef", "color")] {
            let out = LspManager::new()
                .ark_refactor(&file, text, sel(text, value), Resource, "label")
                .unwrap();
            let edit = out.resource.unwrap();
            assert_eq!(edit.value, value);
            assert_eq!(edit.kind, kind);
            assert!(
                out.changes[0]
                    .after
                    .contains(&format!("$r('app.{kind}.label')"))
            );
        }
    }
    #[test]
    fn class_generation_uses_typed_fields_and_interface_methods() {
        let file = Path::new("Bell.ets");
        let text =
            "interface Bell { ring(): string }\nclass Chime implements Bell { title: string = '' }";
        let gen_action = |action| {
            LspManager::new()
                .ark_refactor(file, text, sel(text, "title"), action, "")
                .unwrap()
                .changes
                .remove(0)
                .after
        };
        assert!(gen_action(Implement).contains("ring(): string {"));
        let code = gen_action(Accessors);
        assert!(code.contains("getTitle(): string"));
        assert!(code.contains("setTitle(value: string)"));
    }

    #[test]
    fn extract_component_infers_unannotated_locals() {
        let file = Path::new("Infer.ets");
        let text = "@Entry\n@Component\nstruct Infer {\n  @State title: string = 'Hi'\n  build() {\n    const label = this.title\n    const tags = ['a', 'b']\n    Column() {\n      Text(label)\n    }\n  }\n}\n";
        let out = LspManager::new()
            .ark_refactor(file, text, sel(text, "Text(label)"), Component, "Badge")
            .unwrap()
            .changes
            .remove(0)
            .after;
        assert!(out.contains("@Prop label: string"), "{out}");
    }
}
