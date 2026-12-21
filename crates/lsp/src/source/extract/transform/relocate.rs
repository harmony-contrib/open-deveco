//! Move a declaration while preserving the old module's public surface. This
//! keeps downstream aliases and re-exports working even in unindexed packages.
use super::*;
use crate::oxc_engine::index::FileSummary;
use std::path::Component as Part;

fn destination(ctx: &Context<'_>, value: &str) -> CoreResult<PathBuf> {
    let root = ctx.manager.root_for(ctx.file)?;
    let mut dst = ctx
        .file
        .parent()
        .ok_or_else(|| invalid("Missing module"))?
        .join(value);
    if value.is_empty()
        || value.contains(['\'', '"', '\r', '\n'])
        || !matches!(dst.extension().and_then(|s| s.to_str()), Some("ets" | "ts"))
    {
        return Err(invalid("Choose an .ets or .ts destination"));
    }
    let tail = dst
        .strip_prefix(&root)
        .map_err(|_| invalid("Choose a project file"))?;
    let mut path = root;
    for component in tail.components() {
        let Part::Normal(seg) = component else {
            return Err(invalid("Use a project file without traversal"));
        };
        if [".git", "oh_modules", "node_modules"]
            .iter()
            .any(|v| seg.eq_ignore_ascii_case(std::ffi::OsStr::new(v)))
        {
            return Err(invalid("The destination is read-only"));
        }
        path.push(seg);
        if path.is_symlink() {
            return Err(invalid("Symbolic links are not valid destinations"));
        }
    }
    dst = path;
    let Some(folder) = dst.parent().filter(|p| p.is_dir()) else {
        return Err(invalid("Destination directory not found"));
    };
    if !ctx.index.editable(&dst)
        || dst == ctx.file
        || dst.is_dir()
        || dst.with_extension("") == ctx.file.with_extension("")
    {
        return Err(invalid("Choose a different, writable source module"));
    }
    if dst.try_exists().map_err(invalid)?
        && dst.canonicalize().map_err(invalid)? == ctx.file.canonicalize().map_err(invalid)?
    {
        return Err(invalid("Destination is the same file"));
    }
    let spec = moves::relative(ctx.file.parent().unwrap(), &dst.with_extension(""));
    if ctx
        .index
        .resolve(ctx.file, &spec)
        .is_some_and(|other| other != dst)
    {
        return Err(invalid(format!("Ambiguous import in {}", folder.display())));
    }
    Ok(dst)
}

fn imports(ctx: &Context<'_>, dest: &Path, other: &FileSummary) -> CoreResult<String> {
    let source = ctx
        .index
        .file(ctx.file)
        .ok_or_else(|| invalid("Index unavailable"))?;
    let model = Model::parse(ctx.file, ctx.text);
    let span = &ctx.target.span;
    let mut lines = BTreeSet::new();
    for (usage, decl) in &model.references {
        if !span.contains(&usage.start) || span.contains(&decl.start) {
            continue;
        }
        let name = &ctx.text[usage.clone()];
        let Some(item) = source.imports.iter().find(|i| i.local == name) else {
            return Err(invalid(format!(
                "Move or export the local dependency {name} first"
            )));
        };
        let resolved = ctx.index.resolve(ctx.file, &item.specifier);
        let spec = if item.specifier.starts_with('.') {
            let target = resolved
                .as_ref()
                .ok_or_else(|| invalid("Cannot resolve a relative dependency"))?;
            ctx.index
                .specifier(dest, target)
                .ok_or_else(|| invalid("Cannot rebase this import"))?
        } else {
            if resolved != ctx.index.resolve(dest, &item.specifier) {
                return Err(invalid("Dependency resolves differently at destination"));
            }
            item.specifier.clone()
        };
        if let Some(existing) = other.imports.iter().find(|i| i.local == name)
            && existing.imported == item.imported
            && existing.specifier == spec
            && existing.is_default == item.is_default
            && existing.is_namespace == item.is_namespace
        {
            continue;
        }
        if other.declarations.iter().any(|i| i.name == name)
            || other.imports.iter().any(|i| i.local == name)
        {
            return Err(invalid(format!(
                "Conflicting binding at destination: {name}"
            )));
        }
        let binding = if item.is_default {
            name.to_owned()
        } else if item.is_namespace {
            format!("* as {name}")
        } else if item.imported == name {
            format!("{{ {name} }}")
        } else {
            format!("{{ {} as {name} }}", item.imported)
        };
        lines.insert(format!("import {binding} from '{spec}';\n"));
    }
    Ok(lines.into_iter().collect())
}

pub(super) fn apply(ctx: &Context<'_>, value: &str) -> CoreResult<SourcePlan> {
    let target = &ctx.target;
    if !target.top || target.member.is_some() {
        return Err(invalid("Select a top-level symbol"));
    }
    if let Kind::Variable { pure: false, .. } = target.kind {
        return Err(invalid(
            "Move the initializer separately to preserve its side effects",
        ));
    }
    let dest = destination(ctx, value)?;
    let name = ctx.name();
    let before = dest
        .try_exists()
        .map_err(invalid)?
        .then(|| ctx.read(&dest))
        .transpose()?;
    let previous = before.as_deref().unwrap_or_default();
    let info = FileSummary::parse(&dest, previous);
    let decl = &ctx.text[target.span.clone()];
    let default = decl.starts_with("export default ");
    if info.declarations.iter().any(|d| d.name == name)
        || info.imports.iter().any(|i| i.local == name)
        || info.exports.contains_key(name)
        || (default && info.exports.contains_key("default"))
    {
        return Err(invalid(
            "The destination already defines or imports this symbol",
        ));
    }
    // Keep the declaration's JSDoc, but not a license header or the
    // documentation for a preceding symbol.
    let prefix = ctx.text[..target.span.start].trim_end();
    let start = prefix
        .rfind("/**")
        .filter(|at| {
            let comment = &prefix[*at..];
            comment.ends_with("*/")
                && !comment[..comment.len() - 2].contains("*/")
                && !comment.contains("@license")
                && !comment.to_lowercase().contains("copyright")
        })
        .unwrap_or(target.span.start);
    let documentation = &ctx.text[start..target.span.start];
    let deps = imports(ctx, &dest, &info)?;
    let export = if target.exported { "" } else { "export " };
    let gap = if previous.is_empty() { "" } else { "\n\n" };
    let mut addition = format!("{gap}{deps}{documentation}{export}{decl}\n");
    if previous.contains("\r\n") || (previous.is_empty() && ctx.text.contains("\r\n")) {
        addition = addition.replace("\r\n", "\n").replace('\n', "\r\n");
    }
    let spec = moves::relative(ctx.file.parent().unwrap(), &dest.with_extension(""));
    let mut replacement = String::new();
    if Model::parse(ctx.file, ctx.text)
        .references
        .iter()
        .any(|(usage, id)| *id == target.id && !target.span.contains(&usage.start))
    {
        let binding = if default {
            name.to_owned()
        } else {
            format!("{{ {name} }}")
        };
        let eol = if ctx.text.contains("\r\n") {
            "\r\n"
        } else {
            "\n"
        };
        replacement.push_str(&format!("import {binding} from '{spec}';{eol}"));
    }
    if target.exported {
        let binding = if default { "default" } else { name };
        replacement.push_str(&format!("export {{ {binding} }} from '{spec}';"));
    }
    let mut plan = ctx.one(vec![(start..target.span.end, replacement)])?;
    plan.changes.push(change(
        &dest,
        before.as_deref(),
        vec![(previous.len()..previous.len(), addition)],
    )?);
    Ok(plan)
}
