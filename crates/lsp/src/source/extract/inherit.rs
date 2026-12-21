//! Use the same alias, barrel and SDK resolution as Go to Definition.
//! Each preview re-reads the bases; the picker never supplies source text.
use super::*;
use crate::oxc_engine::index::{Snapshot, layout::Layout};
use open_deveco_core::TextEdit;
use oxc_ast::ast::{FormalParameters, MethodDefinitionKind, TSAccessibility};
use std::collections::{BTreeSet, VecDeque};

struct Member {
    choice: RefactorOption,
    code: String,
    source: PathBuf,
}

fn args(params: &FormalParameters<'_>) -> Option<Vec<String>> {
    let mut args = params
        .items
        .iter()
        .map(|arg| Some(arg.pattern.get_binding_identifier()?.name.to_string()))
        .collect::<Option<Vec<_>>>()?;
    if let Some(rest) = &params.rest {
        args.push(format!(
            "...{}",
            rest.rest.argument.get_binding_identifier()?.name
        ));
    }
    Some(args)
}

fn bases(owner: &Type, text: &str) -> Vec<String> {
    if text[owner.name.end..owner.body.start]
        .split_whitespace()
        .any(|s| s == "extends")
    {
        owner.parents.first().cloned().into_iter().collect()
    } else {
        vec![]
    }
}

fn resolve(index: &Snapshot, file: &Path, name: &str) -> Option<(PathBuf, String)> {
    let here = index.file(file)?;
    if here.types.iter().any(|t| t.name == name) {
        return Some((file.into(), name.into()));
    }
    let (name, member) = name
        .split_once('.')
        .map_or((name, None), |(a, b)| (a, Some(b)));
    let binding = here.imports.iter().find(|i| i.local == name)?;
    let base = index.imported(file, binding, member)?;
    Some((base.file, base.name))
}

fn read_base(manager: &LspManager, file: &Path, text: &str, base: &Path) -> CoreResult<String> {
    if base == file {
        Ok(text.to_owned())
    } else {
        manager.source_text(base)
    }
}

fn members(
    manager: &LspManager,
    index: &Snapshot,
    file: &Path,
    text: &str,
    owner: &Type,
    model: &Model,
) -> CoreResult<Vec<Member>> {
    let mut used: BTreeSet<String> = model
        .fields
        .iter()
        .map(|f| &f.name)
        .chain(model.methods.iter().map(|m| &m.name))
        .filter(|s| owner.body.contains(&s.start))
        .map(|s| text[s.clone()].to_owned())
        .collect();
    let mut queue = bases(owner, text)
        .into_iter()
        .map(|name| (file.to_owned(), name))
        .collect::<VecDeque<_>>();
    let mut seen = BTreeSet::new();
    let mut entries = vec![];
    while let Some((from, target)) = queue.pop_front() {
        let Some((path, name)) = resolve(index, &from, &target) else {
            if entries.is_empty() {
                return Err(invalid(format!("Cannot resolve base class {target}")));
            }
            break;
        };
        if !seen.insert((path.clone(), name.clone())) || seen.len() > 64 {
            return Err(invalid("Cyclic or too deep inheritance"));
        }
        let src = read_base(manager, file, text, &path)?;
        Model::analyze(&path, &src, |base, sem| {
            let Some(class) = base.types.iter().find(|t| src[t.name.clone()] == name) else {
                return;
            };
            queue.extend(bases(class, &src).into_iter().map(|n| (path.clone(), n)));
            let mut add = |id: &str, label: String, code: String, field: bool| {
                if identifier(id) && used.insert(id.to_owned()) {
                    entries.push(Member {
                        choice: RefactorOption {
                            key: format!("{name}.{id}"),
                            group: name.clone(),
                            label,
                            field,
                        },
                        code,
                        source: path.clone(),
                    });
                }
            };
            for node in sem.nodes().iter() {
                let kind = node.kind();
                if base
                    .owner(kind.span().start as usize)
                    .is_none_or(|o| o.name != class.name)
                {
                    continue;
                }
                match kind {
                    AstKind::MethodDefinition(m)
                        if !m.computed
                            && !m.r#static
                            && !m.r#final
                            && m.accessibility != Some(TSAccessibility::Private)
                            && m.kind == MethodDefinitionKind::Method =>
                    {
                        let Some(args) = args(&m.value.params) else {
                            continue;
                        };
                        let id = m.key.span().source_text(&src);
                        let end = m.value.body.as_ref().map_or(m.span.end, |b| b.span.start);
                        let tail = src[m.key.span().end as usize..end as usize]
                            .trim()
                            .trim_start_matches('?')
                            .trim_end_matches(';');
                        let label = format!("{id}{tail}");
                        let protected = if m.accessibility == Some(TSAccessibility::Protected) {
                            "protected "
                        } else {
                            ""
                        };
                        let void = m.value.return_type.as_ref().is_some_and(|a| {
                            a.type_annotation.span().source_text(&src).trim() == "void"
                        });
                        let forward = if void { "" } else { "return " };
                        let code = if src[m.span.start as usize..m.key.span().start as usize]
                            .split_whitespace()
                            .any(|s| s == "abstract")
                        {
                            format!(
                                "  {protected}{label} {{\n    throw new Error('Not implemented')\n  }}"
                            )
                        } else {
                            format!(
                                "  {protected}{label} {{\n    {forward}super.{id}({})\n  }}",
                                args.join(", ")
                            )
                        };
                        add(id, label, code, false);
                    }
                    AstKind::PropertyDefinition(f)
                        if !f.computed
                            && !f.r#static
                            && f.accessibility != Some(TSAccessibility::Private) =>
                    {
                        let Some(ty) = &f.type_annotation else {
                            continue;
                        };
                        let id = f.key.span().source_text(&src);
                        let opt = if f.optional { "?" } else { "" };
                        let label =
                            format!("{id}{opt}: {}", ty.type_annotation.span().source_text(&src));
                        let readonly = if f.readonly { "readonly " } else { "" };
                        let code = format!("  declare {readonly}{label}");
                        add(id, label, code, true);
                    }
                    _ => {}
                }
            }
        });
    }
    // Object belongs to the language runtime, outside the SDK module
    // graph. Already declared overrides still win at every level.
    if !entries.is_empty() {
        for (name, parameters, ty) in [
            ("toString", "", "string"),
            ("toLocaleString", "", "string"),
            ("valueOf", "", "Object"),
            ("hasOwnProperty", "v: PropertyKey", "boolean"),
            ("isPrototypeOf", "v: Object", "boolean"),
            ("propertyIsEnumerable", "v: PropertyKey", "boolean"),
        ] {
            if !used.insert(name.into()) {
                continue;
            }
            let label = format!("{name}({parameters}): {ty}");
            let arg = if parameters.is_empty() { "" } else { "v" };
            entries.push(Member {
                choice: RefactorOption {
                    key: format!("Object.{name}"),
                    group: "Object".into(),
                    label: label.clone(),
                    field: false,
                },
                code: format!("  {label} {{\n    return super.{name}({arg})\n  }}"),
                source: file.to_owned(),
            });
        }
    }
    Ok(entries)
}

pub(super) fn options(
    manager: &LspManager,
    file: &Path,
    text: &str,
    at: usize,
) -> CoreResult<Vec<RefactorOption>> {
    let model = Model::parse(file, text);
    let Some(owner) = model
        .owner(at)
        .filter(|t| !t.component && !bases(t, text).is_empty())
    else {
        return Ok(vec![]);
    };
    let index = manager.offline(&manager.open_docs_snapshot(), Some((file, text)));
    Ok(members(manager, &index, file, text, owner, &model)?
        .into_iter()
        .map(|m| m.choice)
        .collect())
}

fn with_imports(
    index: &Snapshot,
    file: &Path,
    mut after: String,
    requirements: &[(PathBuf, String)],
) -> CoreResult<String> {
    let Some(current) = index.file(file) else {
        return Ok(after);
    };
    let mut done = BTreeSet::new();
    for (base, signature) in requirements {
        if base == file {
            continue;
        }
        let Some(summary) = index.file(base) else {
            continue;
        };
        for id in signature.split(|c: char| !c.is_alphanumeric() && !matches!(c, '_' | '$')) {
            if id.is_empty() || done.contains(id) {
                continue;
            }
            let Some(binding) = summary.imports.iter().find(|i| i.local == id) else {
                continue;
            };
            if current.imports.iter().any(|i| i.local == id) {
                continue;
            }
            let mut edit = index.automatic(file, &after, id);
            if edit.is_none() {
                let spec = if binding.specifier.starts_with('.') {
                    let target = index
                        .resolve(base, &binding.specifier)
                        .ok_or_else(|| invalid("Cannot resolve inherited signature type"))?;
                    index
                        .specifier(file, &target)
                        .ok_or_else(|| invalid("Cannot import inherited signature type"))?
                } else {
                    binding.specifier.clone()
                };
                if binding.is_namespace || (!binding.is_default && binding.imported != id) {
                    return Err(invalid(format!(
                        "Import {id} before overriding this method"
                    )));
                }
                edit = Layout::new(file, &after).plan(id, &spec, binding.is_default);
            }
            let edit = edit.ok_or_else(|| invalid(format!("Cannot import {id}")))?;
            after = TextEdit::apply_all(&after, &[edit])?;
            done.insert(id.to_owned());
        }
    }
    Ok(after)
}

pub(super) fn generate(
    manager: &LspManager,
    file: &Path,
    text: &str,
    owner: &Type,
    model: &Model,
    selected: &str,
) -> CoreResult<String> {
    let index = manager.offline(&manager.open_docs_snapshot(), Some((file, text)));
    let mut requested = selected.lines().collect::<BTreeSet<_>>();
    let mut code = Vec::new();
    let mut types = Vec::new();
    for m in members(manager, &index, file, text, owner, model)? {
        if requested.remove(m.choice.key.as_str()) {
            code.push(m.code);
            types.push((m.source, m.choice.label));
        }
    }
    if code.is_empty() || !requested.is_empty() {
        return Err(invalid("Select current inherited members"));
    }
    let mut after = text.to_owned();
    after.insert_str(owner.body.end - 1, &format!("\n{}\n", code.join("\n\n")));
    with_imports(&index, file, after, &types)
}

pub(super) fn constructor(
    manager: &LspManager,
    file: &Path,
    text: &str,
    owner: &Type,
    model: &Model,
) -> CoreResult<String> {
    if owner.component
        || model
            .methods
            .iter()
            .any(|m| owner.body.contains(&m.name.start) && &text[m.name.clone()] == "constructor")
    {
        return Err(invalid("Select a class without a constructor"));
    }
    let index = manager.offline(&manager.open_docs_snapshot(), Some((file, text)));
    let mut assignments = Vec::new();
    let mut required = Vec::new();
    let mut optional = Vec::new();
    let mut params = BTreeSet::new();
    let mut types = Vec::new();
    if let Some(base) = bases(owner, text).first() {
        let mut name = base.clone();
        let mut from = file.to_owned();
        let mut seen = BTreeSet::new();
        let mut values = Vec::new();
        loop {
            let (path, parent) = resolve(&index, &from, &name)
                .ok_or_else(|| invalid(format!("Cannot resolve constructor of {name}")))?;
            if !seen.insert((path.clone(), parent.clone())) || seen.len() > 64 {
                return Err(invalid("Cyclic or too deep inheritance"));
            }
            let source = read_base(manager, file, text, &path)?;
            let next = Model::analyze(&path, &source, |base, sem| -> CoreResult<Option<String>> {
                let target = base
                    .types
                    .iter()
                    .find(|s| source[s.name.clone()] == parent)
                    .ok_or_else(|| invalid("Missing base class"))?;
                for node in sem.nodes().iter() {
                    let AstKind::MethodDefinition(m) = node.kind() else {
                        continue;
                    };
                    if !target.body.contains(&(m.span.start as usize))
                        || m.kind != MethodDefinitionKind::Constructor
                    {
                        continue;
                    }
                    if m.accessibility == Some(TSAccessibility::Private)
                        || m.value.params.rest.is_some()
                    {
                        return Err(invalid(
                            "The base constructor is private or has rest parameters",
                        ));
                    }
                    for arg in &m.value.params.items {
                        let id = arg
                            .pattern
                            .get_binding_identifier()
                            .ok_or_else(|| invalid("Unsupported constructor parameter"))?;
                        let name = id.name.to_string();
                        let ty = arg
                            .type_annotation
                            .as_ref()
                            .ok_or_else(|| invalid("Add a base parameter type"))?;
                        let ty = ty.type_annotation.span().source_text(&source);
                        if arg.optional || arg.initializer.is_some() {
                            optional.push(format!("{name}?: {ty}"))
                        } else {
                            required.push(format!("{name}: {ty}"))
                        }
                        values.push(name.clone());
                        params.insert(name);
                        types.push((path.clone(), ty.into()));
                    }
                    return Ok(None);
                }
                Ok(bases(target, &source).into_iter().next())
            })?;
            let Some(next) = next else { break };
            name = next;
            from = path;
        }
        assignments.push(format!("    super({})", values.join(", ")));
    }
    for field in &model.fields {
        let id = &text[field.name.clone()];
        if !owner.body.contains(&field.name.start)
            || field.ty.is_empty()
            || !identifier(id)
            || text[field.full.clone()]
                .split_whitespace()
                .any(|p| p == "static")
        {
            continue;
        }
        let arg = if params.contains(id) {
            format!("{id}Value")
        } else {
            id.to_owned()
        };
        if !params.insert(arg.clone()) {
            return Err(invalid("Constructor parameter collision"));
        }
        required.push(format!("{arg}: {}", field.ty));
        assignments.push(format!("    this.{id} = {arg}"));
    }
    required.extend(optional);
    let mut after = text.to_owned();
    after.insert_str(
        owner.body.end - 1,
        &format!(
            "\n  constructor({}) {{\n{}\n  }}\n",
            required.join(", "),
            assignments.join("\n")
        ),
    );
    with_imports(&index, file, after, &types)
}
