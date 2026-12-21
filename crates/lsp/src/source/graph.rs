//! Prefer native providers. Re-prepare each hierarchy item on expansion so
//! opaque server data never survives server restarts or enters UI state.
use super::*;
use crate::jsonrpc::{
    LspClient, parse_locations_response, parse_range_value, path_to_uri, uri_to_path,
};
use Hierarchy::*;
use serde_json::{Value, json};
use std::time::Duration;

#[derive(Clone, Copy)]
pub(crate) enum Target {
    Implementation,
    TypeDefinition,
    Super,
    CallRoot,
    TypeRoot,
    Children(Hierarchy),
}

fn item_site(item: &Value) -> Option<SymbolSite> {
    let file = uri_to_path(item.get("uri")?.as_str()?);
    let range = parse_range_value(item.get("selectionRange").or_else(|| item.get("range"))?)?;
    Some(SymbolSite {
        label: item.get("name")?.as_str()?.into(),
        location: LocationLink { file, range },
    })
}
fn remote(
    client: &LspClient,
    file: &Path,
    pos: TextPosition,
    target: Target,
) -> CoreResult<Vec<SymbolSite>> {
    let params = json!({"textDocument":{"uri":path_to_uri(file)},"position":{"line":pos.line,"character":pos.column}});
    let request = |method: &str, p| client.request(method, p, Duration::from_millis(2000));
    let direction = match target {
        Target::Implementation | Target::TypeDefinition => {
            let method = if matches!(target, Target::Implementation) {
                "textDocument/implementation"
            } else {
                "textDocument/typeDefinition"
            };
            let result = request(method, params)?;
            return Ok(parse_locations_response(&result)
                .into_iter()
                .map(|location| SymbolSite {
                    label: format!(
                        "{}:{}",
                        location
                            .file
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy(),
                        location.range.start.line + 1
                    ),
                    location,
                })
                .collect());
        }
        Target::Super | Target::TypeRoot => Supertypes,
        Target::Children(h) => h,
        Target::CallRoot => Callers,
    };
    let prepare = match direction {
        Callers | Callees => "textDocument/prepareCallHierarchy",
        _ => "textDocument/prepareTypeHierarchy",
    };
    let roots = request(prepare, params)?;
    let mut sites = vec![];
    for root in roots.as_array().into_iter().flatten() {
        if matches!(target, Target::CallRoot | Target::TypeRoot) {
            sites.extend(item_site(root));
            continue;
        }
        let method = match direction {
            Callers => "callHierarchy/incomingCalls",
            Callees => "callHierarchy/outgoingCalls",
            Supertypes => "typeHierarchy/supertypes",
            Subtypes => "typeHierarchy/subtypes",
        };
        let children = request(method, json!({"item":root}))?;
        for item in children.as_array().into_iter().flatten() {
            sites.extend(item_site(
                item.get("from").or_else(|| item.get("to")).unwrap_or(item),
            ));
        }
    }
    Ok(sites)
}

fn word(text: &str, at: usize) -> &str {
    let boundary = |c: char| !c.is_alphanumeric() && !matches!(c, '_' | '$');
    let left = text[..at].trim_end_matches(|c| !boundary(c)).len();
    &text[left..at + text[at..].find(boundary).unwrap_or(text.len() - at)]
}
fn type_name<'a>(text: &'a str, model: &'a Model, token: &'a str, at: usize) -> &'a str {
    let binding = model
        .locals
        .iter()
        .chain(&model.fields)
        .filter(|b| &text[b.name.clone()] == token && b.name.start <= at && !b.ty.is_empty())
        .max_by_key(|b| b.name.start);
    binding.map_or(token, |b| b.ty.split(['<', '[']).next().unwrap_or(token))
}
fn method_site(file: &Path, text: &str, model: &Model, m: &Method) -> SymbolSite {
    let name = &text[m.name.clone()];
    let label = match model.owner(m.name.start) {
        Some(t) => format!("{}.{name}()", &text[t.name.clone()]),
        None => format!("{name}()"),
    };
    site(file, text, &label, m.name.clone())
}
fn callee_name(call: &str) -> &str {
    call.rsplit('.').next().unwrap_or(call)
}

impl LspManager {
    pub(crate) fn hierarchy(
        &self,
        root: &SymbolSite,
        direction: Hierarchy,
    ) -> CoreResult<Vec<SymbolSite>> {
        let file = &root.location.file;
        self.navigate(
            file,
            &self.source_text(file)?,
            root.location.range.start,
            Target::Children(direction),
        )
    }
    pub(crate) fn navigate(
        &self,
        file: &Path,
        text: &str,
        pos: TextPosition,
        target: Target,
    ) -> CoreResult<Vec<SymbolSite>> {
        let route = self.dispatch(file, text);
        let mut error = None;
        for adapter in route.registry.native(file, route.kind) {
            let opened = matches!(
                adapter,
                crate::registry::Adapter::Cangjie | crate::registry::Adapter::Clangd
            )
            .then_some((file, route.kind));
            if let Some(client) = self.client(adapter, opened) {
                match remote(&client, file, pos, target) {
                    Ok(sites) if !sites.is_empty() => return Ok(sites),
                    Err(err) => error = Some(err),
                    _ => {}
                }
            }
        }
        if !route.script() {
            return error.map_or_else(|| Ok(vec![]), Err);
        }
        let offset = selected(
            text,
            TextRange {
                start: pos,
                end: pos,
            },
        )?
        .start;
        let model = Model::parse(file, text);
        let token = word(text, offset);
        let method = model.method(offset);
        let on_method = method.is_some_and(|m| contains(&m.name, offset));
        let owner = model.owner(offset);
        if matches!(target, Target::CallRoot)
            && let Some(m) = method
            && !model.calls.iter().any(|(r, _)| contains(r, offset))
        {
            return Ok(vec![method_site(file, text, &model, m)]);
        }
        let name = if on_method
            || matches!(target, Target::TypeRoot) && token.is_empty()
            || matches!(
                target,
                Target::Super | Target::Children(Supertypes | Subtypes)
            ) {
            owner.map_or(token, |t| &text[t.name.clone()])
        } else {
            type_name(text, &model, token, offset)
        };
        let outgoing = model
            .calls
            .iter()
            .filter(|(r, _)| method.is_some_and(|m| contains(&m.full, r.start)))
            .map(|(_, call)| callee_name(call))
            .collect::<Vec<_>>();
        let mut paths = self
            .root_for(file)
            .map(|root| {
                // Keep the incremental workspace symbol/inheritance index warm for unopened files.
                self.workspace_index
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
        });
        if !paths.iter().any(|p| p == file) {
            paths.push(file.into());
        }
        let mut sites = vec![];
        for path in paths {
            let source = if path == file {
                text.to_owned()
            } else {
                self.source_text(&path)?
            };
            let index = Model::parse(&path, &source);
            match target {
                Target::Children(Callers) => {
                    for (span, callee) in &index.calls {
                        if callee_name(callee) == token
                            && let Some(caller) = index.method(span.start)
                        {
                            sites.push(method_site(&path, &source, &index, caller));
                        }
                    }
                }
                Target::CallRoot | Target::Children(Callees) => {
                    for m in &index.methods {
                        let id = &source[m.name.clone()];
                        if (matches!(target, Target::CallRoot) && id == token
                            || matches!(target, Target::Children(Callees))
                                && outgoing.contains(&id))
                            && m.body.is_some()
                        {
                            sites.push(method_site(&path, &source, &index, m));
                        }
                    }
                }
                _ => {
                    for t in &index.types {
                        let id = &source[t.name.clone()];
                        let found = match target {
                            Target::Super | Target::Children(Supertypes) => {
                                owner.is_some_and(|o| o.parents.iter().any(|p| p == id))
                            }
                            Target::Implementation | Target::Children(Subtypes) => {
                                t.parents.iter().any(|p| p == name)
                            }
                            Target::TypeDefinition | Target::TypeRoot => id == name,
                            _ => false,
                        };
                        if !found {
                            continue;
                        }
                        if matches!(target, Target::Implementation | Target::Super) && on_method {
                            for m in &index.methods {
                                if contains(&t.body, m.name.start)
                                    && &source[m.name.clone()] == token
                                {
                                    sites.push(method_site(&path, &source, &index, m));
                                }
                            }
                        } else {
                            sites.push(site(&path, &source, id, t.name.clone()));
                        }
                    }
                }
            }
        }
        let mut unique = vec![];
        for item in sites {
            if !unique.contains(&item) {
                unique.push(item);
            }
        }
        Ok(unique)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_deveco_core::LspService;
    #[test]
    fn local_calls_and_types_can_be_expanded() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Test.ets");
        let text = "interface Bell { ring(): string }\nclass Chime implements Bell { ring(): string { return 'Hi' } }\nfunction first(){ new Chime().ring() }\nfunction next(){ first() }";
        fs::write(&file, text).unwrap();
        let lsp = LspManager::new();
        let ring = lsp
            .goto_implementation(&file, text, position(text, text.find("ring").unwrap()))
            .unwrap()
            .remove(0);
        assert_eq!(ring.label, "Chime.ring()");
        let caller = lsp.incoming_calls(&ring).unwrap().remove(0);
        assert_eq!(caller.label, "first()");
        let top = lsp.incoming_calls(&caller).unwrap().remove(0);
        assert_eq!(top.label, "next()");
        assert_eq!(lsp.outgoing_calls(&top).unwrap(), [caller]);
        let ty = lsp
            .goto_type_definition(&file, text, ring.location.range.start)
            .unwrap()
            .remove(0);
        assert_eq!(ty.label, "Chime");
        let base = lsp.type_hierarchy(&ty, true).unwrap().remove(0);
        assert_eq!(base.label, "Bell");
        assert_eq!(lsp.type_hierarchy(&base, false).unwrap(), [ty]);
    }
}
