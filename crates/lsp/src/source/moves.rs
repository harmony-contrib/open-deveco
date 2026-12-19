use super::*;
use serde_json::Value;
use std::path::Component;

pub(super) fn relative(base: &Path, dst: &Path) -> String {
    let shared = base
        .components()
        .zip(dst.components())
        .take_while(|(a, b)| a == b)
        .count();
    let mut parts = vec!["..".to_owned(); base.components().count() - shared];
    if parts.is_empty() {
        parts.push(".".into());
    }
    parts.extend(
        dst.components()
            .skip(shared)
            .map(|p| p.as_os_str().to_string_lossy().into_owned()),
    );
    parts.join("/")
}
fn remap(path: &Path, from: &Path, to: &Path) -> PathBuf {
    match path.strip_prefix(from) {
        Ok(rel) if rel.as_os_str().is_empty() => to.to_owned(),
        Ok(rel) => to.join(rel),
        Err(_) => path.to_owned(),
    }
}
fn resolve(parent: &Path, spec: &str) -> Option<PathBuf> {
    let mut current = parent.to_owned();
    for c in Path::new(spec).components() {
        match c {
            Component::ParentDir => {
                if !current.pop() {
                    return None;
                }
            }
            Component::Normal(p) => current.push(p),
            Component::CurDir => {}
            _ => return None,
        }
    }
    Some(current)
}
fn extensionless(path: &Path) -> PathBuf {
    if matches!(
        path.extension().and_then(|s| s.to_str()),
        Some("ets" | "ts")
    ) {
        path.with_extension("")
    } else {
        path.into()
    }
}
fn update(path: &Path, from: &Path, to: &Path) -> Option<PathBuf> {
    let mapped = remap(path, from, to);
    if mapped != path {
        return Some(mapped);
    }
    if path == extensionless(from) {
        return Some(extensionless(to));
    }
    if from
        .file_stem()
        .is_some_and(|s| s == "index" || s == "Index")
        && from.parent() == Some(path)
    {
        return Some(if from.file_stem() == to.file_stem() {
            to.parent()?.into()
        } else {
            extensionless(to)
        });
    }
    None
}
fn rewrite_imports(text: &str, path: &Path, from: &Path, to: &Path) -> String {
    let mut result = text.to_owned();
    let new = remap(path, from, to);
    let mut imports = Model::parse(path, text).imports;
    imports.sort_by_key(|(s, _)| s.start);
    for (span, spec) in imports.into_iter().rev() {
        if !spec.starts_with("./") && !spec.starts_with("../") {
            continue;
        }
        let Some(target) = resolve(path.parent().unwrap(), &spec) else {
            continue;
        };
        let mapped = update(&target, from, to);
        if mapped.is_none() && new == path {
            continue;
        }
        let next = relative(new.parent().unwrap(), &mapped.unwrap_or(target));
        if next != spec && span.len() >= 2 {
            result.replace_range(span.start + 1..span.end - 1, &next);
        }
    }
    result
}
fn patch_routes(v: &mut Value, field: &str, main: &Path, from: &Path, to: &Path) -> CoreResult<()> {
    match v {
        Value::Object(map) => {
            for (k, v) in map {
                patch_routes(v, k, main, from, to)?;
            }
        }
        Value::Array(arr) => {
            for item in arr {
                patch_routes(item, field, main, from, to)?;
            }
        }
        Value::String(s)
            if matches!(
                field,
                "src"
                    | "srcEntry"
                    | "pageSourceFile"
                    | "pagePath"
                    | "srcPath"
                    | "path"
                    | "uiSyntaxSource"
            ) =>
        {
            let ets = main.join("ets");
            let base = if s.starts_with("src/main/") || s.starts_with("./src/main/") {
                main.ancestors().nth(2).unwrap_or(main)
            } else if s.starts_with("./ets/") || s.starts_with("ets/") {
                main
            } else {
                &ets
            };
            let Some(current) = resolve(base, s) else {
                return Ok(());
            };
            if let Some(mapped) = update(&current, from, to) {
                let rel = mapped
                    .strip_prefix(base)
                    .map_err(|_| invalid("Page routes must stay in the owning module"))?;
                *s = format!(
                    "{}{}",
                    if s.starts_with("./") { "./" } else { "" },
                    rel.to_string_lossy().replace('\\', "/")
                );
            }
        }
        _ => {}
    }
    Ok(())
}

impl LspManager {
    pub(crate) fn move_plan(&self, from: &Path, to: &Path) -> CoreResult<SourcePlan> {
        let root = self.root_for(from)?;
        if !to.starts_with(&root)
            || from == root
            || !from.exists()
            || to.exists()
            || to.starts_with(from)
            || to
                .components()
                .chain(from.components())
                .any(|p| matches!(p, Component::ParentDir))
            || from.is_file() && !to.extension().is_some_and(|e| e == "ets" || e == "ts")
            || to.to_string_lossy().contains(['\'', '"', '\n', '\r'])
        {
            return Err(invalid(
                "Choose a new project-relative path in this workspace",
            ));
        }
        let mut plan = SourcePlan {
            rename: Some((from.to_owned(), to.to_owned())),
            ..Default::default()
        };
        for entry in walkdir::WalkDir::new(&root).into_iter().filter_entry(|e| {
            !matches!(
                e.file_name().to_str(),
                Some(
                    ".git"
                        | ".idea"
                        | ".hvigor"
                        | ".cxx"
                        | "oh_modules"
                        | "node_modules"
                        | "build"
                        | "target"
                        | "dist"
                )
            )
        }) {
            let entry = entry.map_err(invalid)?;
            let path = entry.path();
            if !entry.file_type().is_file() {
                continue;
            }
            let script = matches!(
                path.extension().and_then(|s| s.to_str()),
                Some("ets" | "ts" | "js" | "tsx")
            );
            let profile = path.parent().is_some_and(|p| p.ends_with("profile"))
                && matches!(
                    path.extension().and_then(|s| s.to_str()),
                    Some("json" | "json5")
                );
            if !script && !profile && !path.ends_with("module.json5") {
                continue;
            }
            let before = fs::read_to_string(path).map_err(invalid)?;
            let after = if script {
                rewrite_imports(&before, path, from, to)
            } else {
                let Some(main) = path
                    .ancestors()
                    .find(|p| p.ends_with("main") || p.join("module.json5").is_file())
                else {
                    continue;
                };
                if !from.starts_with(main) {
                    continue;
                }
                let old: Value = json5::from_str(&before)
                    .map_err(|e| invalid(format!("{}: {e}", path.display())))?;
                let mut doc = old.clone();
                patch_routes(&mut doc, "", main, from, to)?;
                if doc == old {
                    continue;
                }
                open_deveco_json5_edit::patch(&before, &old, &doc).map_err(invalid)?
            };
            if after != before || path.starts_with(from) {
                plan.changes.push(SourceChange {
                    path: path.to_owned(),
                    before: Some(before),
                    after,
                });
            }
        }
        Ok(plan)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_deveco_core::LspService;
    #[test]
    fn relocating_page_updates_both_import_directions_and_profile_paths() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let main = root.join("entry/src/main");
        let ets = main.join("ets");
        let profiles = main.join("resources/base/profile");
        fs::create_dir_all(&profiles).unwrap();
        fs::create_dir_all(ets.join("pages")).unwrap();
        for (file, text) in [
            ("main_pages.json", r#"{"src":["pages/Detail"]}"#),
            (
                "router_map.json",
                r#"{"routerMap":[{"name":"Detail","pageSourceFile":"src/main/ets/pages/Detail.ets"}]}"#,
            ),
            (
                "form_config.json",
                r#"{"forms":[{"src":"./ets/pages/Detail.ets"}]}"#,
            ),
        ] {
            fs::write(profiles.join(file), text).unwrap();
        }
        fs::write(
            main.join("module.json5"),
            "{// comment\nmodule:{srcEntry:'./ets/pages/Detail.ets'}}",
        )
        .unwrap();
        let from = ets.join("pages/Detail.ets");
        let to = ets.join("pages/detail/View.ets");
        fs::write(&from, "import { a } from '../util'").unwrap();
        fs::write(ets.join("Index.ets"),"// from './pages/Detail'\nexport {x} from './pages/Detail'\nimport './pages/Detail.ets'").unwrap();
        let lsp = LspManager::new();
        lsp.configure_workspace(root, &Default::default());
        let result = lsp.preview_move(&from, &to).unwrap();
        assert_eq!(result.changes.len(), 6);
        for change in result.changes {
            if change.path == from {
                assert!(change.after.contains("../../util"));
            } else {
                assert!(
                    change.after.contains("pages/detail/View"),
                    "{}",
                    change.after
                );
            }
            if change.path.ends_with("Index.ets") {
                assert!(change.after.contains("// from './pages/Detail'"));
            }
        }
    }
}
