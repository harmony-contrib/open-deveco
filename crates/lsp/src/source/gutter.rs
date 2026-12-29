//! Workspace-aware gutter navigation markers for ArkTS/TypeScript. The current
//! buffer is authoritative, including unsaved edits and shifted lines.
use super::*;
use open_deveco_core::{GutterNavigationKind, GutterNavigationMarker, GutterTarget};
use std::collections::BTreeMap;

#[derive(Clone, Copy)]
struct Parsed<'a> {
    file: &'a Path,
    text: &'a str,
    model: &'a Model,
}

struct Occurrence<'a> {
    parsed: Parsed<'a>,
    ty: &'a Type,
}

fn range_contains(range: &Range<usize>, at: usize) -> bool {
    range.start <= at && at <= range.end
}

fn type_name<'a>(parsed: &Parsed<'a>, ty: &Type) -> &'a str {
    let text: &'a str = parsed.text;
    text.get(ty.name.clone()).unwrap_or_default().trim()
}

fn method_name<'a>(parsed: &Parsed<'a>, method: &Method) -> &'a str {
    let text: &'a str = parsed.text;
    text.get(method.name.clone()).unwrap_or_default().trim()
}

fn owned_methods<'a>(parsed: &Parsed<'a>, ty: &Type) -> Vec<&'a Method> {
    let model: &'a Model = parsed.model;
    model
        .methods
        .iter()
        .filter(|m| range_contains(&ty.body, m.name.start))
        .collect()
}

fn target(parsed: &Parsed<'_>, label: String, range: Range<usize>) -> GutterTarget {
    GutterTarget {
        label,
        file: parsed.file.to_path_buf(),
        range: crate::text::range_of(parsed.text, &range),
    }
}

fn type_target(parsed: &Parsed<'_>, ty: &Type) -> GutterTarget {
    let name = type_name(parsed, ty).to_owned();
    target(parsed, name.clone(), ty.name.clone())
}

fn method_target(parsed: &Parsed<'_>, ty: &Type, method: &Method) -> GutterTarget {
    let ty_name = type_name(parsed, ty);
    let name = method_name(parsed, method);
    target(parsed, format!("{ty_name}.{name}()"), method.name.clone())
}

fn marker(
    parsed: &Parsed<'_>,
    range: Range<usize>,
    kind: GutterNavigationKind,
    label: String,
    targets: Vec<GutterTarget>,
) -> GutterNavigationMarker {
    let pos = crate::text::position_at(parsed.text, range.start);
    GutterNavigationMarker {
        line: pos.line,
        column: pos.column,
        kind,
        label,
        targets,
    }
}

fn dedup_targets(targets: &mut Vec<GutterTarget>) {
    targets.sort_by(|a, b| {
        (&a.file, a.range.start.line, a.range.start.column).cmp(&(
            &b.file,
            b.range.start.line,
            b.range.start.column,
        ))
    });
    targets.dedup_by(|a, b| a.file == b.file && a.range.start == b.range.start);
}

pub(crate) fn navigation(
    manager: &LspManager,
    file: &Path,
    text: &str,
) -> CoreResult<Vec<GutterNavigationMarker>> {
    let current_model = Model::parse(file, text);
    if current_model.types.is_empty() {
        return Ok(Vec::new());
    }
    let needles: Vec<String> = current_model
        .types
        .iter()
        .flat_map(|ty| {
            let name = text.get(ty.name.clone()).unwrap_or_default().trim();
            let self_name = (!name.is_empty()).then(|| name.to_owned());
            let parents = ty.parents.iter().filter(|p| !p.is_empty()).cloned();
            self_name.into_iter().chain(parents)
        })
        .collect();
    if needles.is_empty() {
        return Ok(Vec::new());
    }
    let mut sources: Vec<(PathBuf, String)> = vec![(file.to_path_buf(), text.to_owned())];
    let mut paths = manager
        .root_for(file)
        .ok()
        .map(|root| {
            manager
                .workspace_index
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .refresh(&root)
        })
        .unwrap_or_default();
    paths.retain(|p| {
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        (name.ends_with(".ets") || name.ends_with(".ts"))
            && !name.ends_with(".d.ets")
            && !name.ends_with(".d.ts")
            && p != file
    });
    paths.sort();
    let mut models: Vec<Model> = vec![current_model];
    for path in paths.into_iter().take(512) {
        if let Ok(source) = manager.source_text(&path)
            && needles
                .iter()
                .any(|needle| source.contains(needle.as_str()))
        {
            models.push(Model::parse(&path, &source));
            sources.push((path, source));
        }
    }
    let parsed: Vec<Parsed<'_>> = sources
        .iter()
        .zip(&models)
        .map(|((path, source), model)| Parsed {
            file: path,
            text: source,
            model,
        })
        .collect();
    let current = &parsed[0];

    let mut types = Vec::new();
    for item in &parsed {
        let model: &Model = item.model;
        for ty in &model.types {
            types.push(Occurrence {
                parsed: Parsed {
                    file: item.file,
                    text: item.text,
                    model,
                },
                ty,
            });
        }
    }

    let mut out = Vec::new();
    for ty in &current.model.types {
        let name = type_name(current, ty);
        let parent_types: Vec<&Occurrence<'_>> = types
            .iter()
            .filter(|t| t.parsed.file != current.file || !std::ptr::eq(t.ty, ty))
            .filter(|t| {
                ty.parents
                    .iter()
                    .any(|parent| parent == type_name(&t.parsed, t.ty))
            })
            .collect();
        if !parent_types.is_empty() {
            let mut targets: Vec<_> = parent_types
                .iter()
                .map(|t| type_target(&t.parsed, t.ty))
                .collect();
            dedup_targets(&mut targets);
            let implements = ty.interface
                || ty.parents.iter().any(|parent| {
                    parent_types
                        .iter()
                        .any(|t| t.ty.interface && type_name(&t.parsed, t.ty) == parent)
                });
            let kind = if implements {
                GutterNavigationKind::Implemented
            } else {
                GutterNavigationKind::Supermethod
            };
            out.push(marker(
                current,
                ty.name.clone(),
                kind,
                name.to_string(),
                targets,
            ));
        }
        let children: Vec<&Occurrence<'_>> = types
            .iter()
            .filter(|t| !(t.parsed.file == current.file && std::ptr::eq(t.ty, ty)))
            .filter(|t| t.ty.parents.iter().any(|parent| parent == name))
            .collect();
        if !children.is_empty() {
            let mut targets: Vec<_> = children
                .iter()
                .map(|t| type_target(&t.parsed, t.ty))
                .collect();
            dedup_targets(&mut targets);
            let kind = if ty.interface {
                GutterNavigationKind::Implemented
            } else {
                GutterNavigationKind::Subclass
            };
            out.push(marker(
                current,
                ty.name.clone(),
                kind,
                name.to_owned(),
                targets,
            ));
        }
        for method in owned_methods(current, ty) {
            let current_name = method_name(current, method);
            // Methods implemented by subclasses in the workspace.
            let mut implementations = Vec::new();
            let mut overrides = Vec::new();
            for parent in &parent_types {
                for parent_method in owned_methods(&parent.parsed, parent.ty) {
                    if method_name(&parent.parsed, parent_method) == current_name {
                        overrides.push(method_target(&parent.parsed, parent.ty, parent_method));
                    }
                }
            }
            for child in &children {
                for child_method in owned_methods(&child.parsed, child.ty) {
                    if method_name(&child.parsed, child_method) == current_name {
                        implementations.push(method_target(&child.parsed, child.ty, child_method));
                    }
                }
            }
            // A method declared on a type in another file may also implement this
            // type when scanning from that file; only emit local markers here.
            dedup_targets(&mut overrides);
            if !overrides.is_empty() {
                let implementing = parent_types.iter().any(|parent| {
                    owned_methods(&parent.parsed, parent.ty)
                        .into_iter()
                        .any(|m| method_name(&parent.parsed, m) == current_name && m.body.is_none())
                });
                out.push(marker(
                    current,
                    method.name.clone(),
                    if implementing {
                        GutterNavigationKind::Implemented
                    } else {
                        GutterNavigationKind::Override
                    },
                    format!("{name}.{current_name}()"),
                    overrides,
                ));
            }
            dedup_targets(&mut implementations);
            if !implementations.is_empty() && method.body.is_none() {
                out.push(marker(
                    current,
                    method.name.clone(),
                    GutterNavigationKind::Implemented,
                    format!("{name}.{current_name}()"),
                    implementations,
                ));
            }
        }
    }

    // Interface methods with implementations elsewhere, even when the current
    // type has no local subclasses, and class methods overridden elsewhere.
    for parsed in &parsed[1..] {
        for ty in &parsed.model.types {
            let Some(local) = current
                .model
                .types
                .iter()
                .find(|t| type_name(current, t) == type_name(parsed, ty))
            else {
                continue;
            };
            for method in owned_methods(parsed, ty) {
                let found_name = method_name(parsed, method);
                let Some(local_method) = owned_methods(current, local)
                    .into_iter()
                    .find(|m| method_name(current, m) == found_name)
                else {
                    continue;
                };
                let range = local_method.name.clone();
                if ty.parents.iter().any(|p| p == type_name(current, local)) {
                    let target = method_target(parsed, ty, method);
                    let pos = crate::text::position_at(current.text, range.start);
                    out.push(GutterNavigationMarker {
                        line: pos.line,
                        column: pos.column,
                        kind: GutterNavigationKind::Implemented,
                        label: format!("{}.{}()", type_name(current, local), found_name),
                        targets: vec![target],
                    });
                }
            }
        }
    }

    // Also find overrides whose parent lives in an unopened file.
    let mut merged: BTreeMap<(u32, u32, GutterNavigationKind), GutterNavigationMarker> =
        BTreeMap::new();
    for item in out {
        merged
            .entry((item.line, item.column, item.kind))
            .and_modify(|existing| {
                existing.targets.extend(item.targets.clone());
                dedup_targets(&mut existing.targets);
            })
            .or_insert(item);
    }
    let mut rows: Vec<_> = merged.into_values().collect();
    rows.sort_by_key(|m| (m.line, m.column, m.kind as u8));
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_deveco_core::LspService;
    use std::fs;

    #[test]
    fn overrides_subclasses_and_implementations_navigate_both_ways() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Shapes.ets");
        let text = "interface Drawable {\n  draw(): void\n}\nclass Base {\n  run(): void {}\n}\nclass Circle extends Base implements Drawable {\n  run(): void {}\n  draw(): void {}\n}\n";
        fs::write(&file, text).unwrap();
        let lsp = LspManager::new();
        lsp.configure_workspace(dir.path(), &Default::default());
        let rows = crate::source::gutter::navigation(&lsp, &file, text).unwrap();
        let find = |line: u32, kind: GutterNavigationKind| {
            rows.iter()
                .find(|m| m.line == line && m.kind == kind)
                .unwrap_or_else(|| panic!("missing {kind:?} on line {line}: {rows:?}"))
        };
        let override_marker = find(7, GutterNavigationKind::Override);
        assert_eq!(override_marker.targets[0].range.start.line, 4);
        let implemented = find(8, GutterNavigationKind::Implemented);
        assert_eq!(implemented.targets[0].range.start.line, 1);
        let declared = find(1, GutterNavigationKind::Implemented);
        assert_eq!(declared.targets[0].range.start.line, 8);
        let subclasses = find(3, GutterNavigationKind::Subclass);
        assert_eq!(subclasses.targets[0].range.start.line, 6);
        assert_eq!(
            lsp.goto_implementation(&file, text, TextPosition { line: 1, column: 3 })
                .unwrap()
                .len(),
            1
        );
    }
}
