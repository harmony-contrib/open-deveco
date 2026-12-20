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
fn is_cpp_ext(ext: Option<&str>) -> bool {
    matches!(
        ext,
        Some("h" | "hh" | "hpp" | "hxx" | "inl" | "c" | "cc" | "cpp" | "cxx")
    )
}

fn is_script_ext(ext: Option<&str>) -> bool {
    matches!(ext, Some("ets" | "ts" | "js" | "tsx"))
}

fn resource_identity(path: &Path) -> Option<(PathBuf, String, String)> {
    // Match `.../<owner>/resources/<qualifier>/(media|profile)/<file>`
    let file_stem = path.file_stem()?.to_str()?;
    let kind_dir = path.parent()?;
    let kind = kind_dir.file_name()?.to_str()?;
    if !matches!(kind, "media" | "profile") {
        return None;
    }
    let qualifier_dir = kind_dir.parent()?;
    let resources_dir = qualifier_dir.parent()?;
    if resources_dir.file_name()?.to_str()? != "resources" {
        return None;
    }
    let owner = resources_dir.parent()?.to_path_buf();
    Some((owner, kind.to_owned(), file_stem.to_owned()))
}

fn move_target_allowed(from: &Path, to: &Path) -> bool {
    if !from.is_file() {
        return true;
    }
    let from_ext = from.extension().and_then(|e| e.to_str());
    let to_ext = to.extension().and_then(|e| e.to_str());
    if matches!(from_ext, Some("ets" | "ts")) && matches!(to_ext, Some("ets" | "ts")) {
        return true;
    }
    if is_cpp_ext(from_ext) && is_cpp_ext(to_ext) {
        return true;
    }
    if let (Some((_, fk, _)), Some((_, tk, _))) = (resource_identity(from), resource_identity(to))
        && fk == tk
    {
        return true;
    }
    false
}

fn rewrite_cpp_includes(text: &str, path: &Path, from: &Path, to: &Path) -> String {
    let new_path = remap(path, from, to);
    let (Some(old_dir), Some(new_dir)) = (path.parent(), new_path.parent()) else {
        return text.to_owned();
    };
    let mut out = String::with_capacity(text.len());
    let mut in_block_comment = false;
    for chunk in text.split_inclusive('\n') {
        let (line, nl) = chunk.strip_suffix('\n').map_or((chunk, ""), |l| (l, "\n"));
        let (body, cr) = line.strip_suffix('\r').map_or((line, ""), |l| (l, "\r"));
        let trimmed = body.trim_start();
        if in_block_comment {
            if let Some(end) = trimmed.find("*/") {
                in_block_comment = false;
                let rest = &trimmed[end + 2..];
                if rest.trim_start().starts_with('#') {
                    out.push_str(body);
                    out.push_str(cr);
                    out.push_str(nl);
                    continue;
                }
            }
            out.push_str(body);
            out.push_str(cr);
            out.push_str(nl);
            continue;
        }
        if trimmed.starts_with("/*") && !trimmed.contains("*/") {
            in_block_comment = true;
            out.push_str(body);
            out.push_str(cr);
            out.push_str(nl);
            continue;
        }
        if let Some(after_hash) = trimmed.strip_prefix('#')
            && let Some(after_inc) = after_hash.trim_start().strip_prefix("include")
            && let Some(after_q) = after_inc.trim_start().strip_prefix('"')
            && let Some(end_q) = after_q.find('"')
        {
            let spec = &after_q[..end_q];
            let quote_start = body.len() - after_q.len();
            let quote_end = quote_start + end_q;
            if let Some(target) = resolve(old_dir, spec) {
                let mapped = update(&target, from, to);
                if mapped.is_some() || new_path != path {
                    let mut next = relative(new_dir, &mapped.unwrap_or(target));
                    if !spec.starts_with("./")
                        && let Some(stripped) = next.strip_prefix("./")
                    {
                        next = stripped.to_owned();
                    }
                    if next != spec {
                        out.push_str(&body[..quote_start]);
                        out.push_str(&next);
                        out.push_str(&body[quote_end..]);
                        out.push_str(cr);
                        out.push_str(nl);
                        continue;
                    }
                }
            }
        }
        out.push_str(body);
        out.push_str(cr);
        out.push_str(nl);
    }
    out
}

fn rewrite_cmake_entries(text: &str, path: &Path, from: &Path, to: &Path) -> String {
    let new_path = remap(path, from, to);
    let (Some(old_dir), Some(new_dir)) = (path.parent(), new_path.parent()) else {
        return text.to_owned();
    };
    let mut out = String::with_capacity(text.len());
    for chunk in text.split_inclusive('\n') {
        let (line, nl) = chunk.strip_suffix('\n').map_or((chunk, ""), |l| (l, "\n"));
        let (body, cr) = line.strip_suffix('\r').map_or((line, ""), |l| (l, "\r"));
        let code_end = body.find('#').unwrap_or(body.len());
        let (code, comment) = body.split_at(code_end);
        let mut rebuilt = String::with_capacity(code.len());
        let bytes = code.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i].is_ascii_whitespace() || matches!(bytes[i], b'(' | b')' | b'"' | b'\'') {
                rebuilt.push(bytes[i] as char);
                i += 1;
                continue;
            }
            let start = i;
            while i < bytes.len()
                && !bytes[i].is_ascii_whitespace()
                && !matches!(bytes[i], b'(' | b')' | b'"' | b'\'')
            {
                i += 1;
            }
            let token = &code[start..i];
            let (prefix, raw_rel) =
                if let Some(rest) = token.strip_prefix("${CMAKE_CURRENT_SOURCE_DIR}/") {
                    ("${CMAKE_CURRENT_SOURCE_DIR}/", rest)
                } else {
                    ("", token)
                };
            let looks_like_path = raw_rel.contains('/')
                || is_cpp_ext(Path::new(raw_rel).extension().and_then(|e| e.to_str()));
            if looks_like_path
                && !raw_rel.contains('$')
                && !raw_rel.starts_with('/')
                && let Some(target) = resolve(old_dir, raw_rel)
            {
                let mapped = update(&target, from, to);
                if mapped.is_some() || new_path != path {
                    let mut next = relative(new_dir, &mapped.unwrap_or(target));
                    if !raw_rel.starts_with("./")
                        && let Some(stripped) = next.strip_prefix("./")
                    {
                        next = stripped.to_owned();
                    }
                    if next != raw_rel {
                        rebuilt.push_str(prefix);
                        rebuilt.push_str(&next);
                        continue;
                    }
                }
            }
            rebuilt.push_str(token);
        }
        out.push_str(&rebuilt);
        out.push_str(comment);
        out.push_str(cr);
        out.push_str(nl);
    }
    out
}

fn rewrite_resource_refs(text: &str, kind: &str, old_name: &str, new_name: &str) -> String {
    let masked = open_deveco_interop::mask(text, false);
    let mut out = text.to_owned();
    let mut replacements: Vec<(usize, usize, String)> = Vec::new();
    for quote in ['\'', '"'] {
        let from_pat = format!("$r({quote}app.{kind}.{old_name}{quote})");
        let to_pat = format!("$r({quote}app.{kind}.{new_name}{quote})");
        for (start, _) in masked.match_indices(&from_pat) {
            replacements.push((start, start + from_pat.len(), to_pat.clone()));
        }
    }
    replacements.sort_by_key(|(s, _, _)| *s);
    for (start, end, rep) in replacements.into_iter().rev() {
        out.replace_range(start..end, &rep);
    }
    out
}

fn patch_resource_strings(v: &mut Value, kind: &str, old_name: &str, new_name: &str) {
    match v {
        Value::Object(map) => {
            for val in map.values_mut() {
                patch_resource_strings(val, kind, old_name, new_name);
            }
        }
        Value::Array(arr) => {
            for item in arr {
                patch_resource_strings(item, kind, old_name, new_name);
            }
        }
        Value::String(s) => {
            let old_ref = format!("${kind}:{old_name}");
            if *s == old_ref {
                *s = format!("${kind}:{new_name}");
            }
        }
        _ => {}
    }
}

fn patch_oh_package_file_deps(
    v: &mut Value,
    old_dir: &Path,
    new_dir: &Path,
    from: &Path,
    to: &Path,
    manifest_moved: bool,
) {
    let Some(obj) = v.as_object_mut() else {
        return;
    };
    for section in [
        "dependencies",
        "devDependencies",
        "dynamicDependencies",
        "overrides",
    ] {
        let Some(map) = obj.get_mut(section).and_then(Value::as_object_mut) else {
            continue;
        };
        for val in map.values_mut() {
            let Some(s) = val.as_str() else {
                continue;
            };
            let Some(rel_spec) = s.strip_prefix("file:") else {
                continue;
            };
            let Some(target) = resolve(old_dir, rel_spec) else {
                continue;
            };
            let mapped = update(&target, from, to);
            if mapped.is_some() || manifest_moved {
                let next = relative(new_dir, &mapped.unwrap_or(target));
                let next_val = format!("file:{next}");
                if next_val != s {
                    *val = Value::String(next_val);
                }
            }
        }
    }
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
        let resource_rename = if from.is_file() {
            match (resource_identity(from), resource_identity(to)) {
                (Some((old_owner, kind, old_name)), Some((_, new_kind, new_name)))
                    if kind == new_kind && old_name != new_name =>
                {
                    Some((old_owner, kind, old_name, new_name))
                }
                _ => None,
            }
        } else {
            None
        };
        if !to.starts_with(&root)
            || from == root
            || !from.exists()
            || to.exists()
            || to.starts_with(from)
            || to
                .components()
                .chain(from.components())
                .any(|p| matches!(p, Component::ParentDir))
            || !move_target_allowed(from, to)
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
            let ext = path.extension().and_then(|s| s.to_str());
            let script = is_script_ext(ext);
            let cpp = is_cpp_ext(ext);
            let cmake = path.file_name().is_some_and(|n| n == "CMakeLists.txt");
            let oh_pkg = path.file_name().is_some_and(|n| n == "oh-package.json5");
            let profile = path.parent().is_some_and(|p| p.ends_with("profile"))
                && matches!(ext, Some("json" | "json5"));
            let module_json5 = path.ends_with("module.json5");
            if !script && !cpp && !cmake && !oh_pkg && !profile && !module_json5 {
                continue;
            }
            let before = fs::read_to_string(path).map_err(invalid)?;
            let after = if script {
                let mut next = rewrite_imports(&before, path, from, to);
                if let Some((ref old_owner, ref kind, ref old_name, ref new_name)) = resource_rename
                    && (path.starts_with(old_owner)
                        || old_owner.file_name().is_some_and(|n| n == "AppScope"))
                {
                    next = rewrite_resource_refs(&next, kind, old_name, new_name);
                }
                next
            } else if cpp {
                rewrite_cpp_includes(&before, path, from, to)
            } else if cmake {
                rewrite_cmake_entries(&before, path, from, to)
            } else if oh_pkg {
                let new_path = remap(path, from, to);
                let manifest_moved = new_path != path;
                let (Some(old_dir), Some(new_dir)) = (path.parent(), new_path.parent()) else {
                    continue;
                };
                let old: Value = json5::from_str(&before)
                    .map_err(|e| invalid(format!("{}: {e}", path.display())))?;
                let mut doc = old.clone();
                patch_oh_package_file_deps(&mut doc, old_dir, new_dir, from, to, manifest_moved);
                if doc == old {
                    if manifest_moved {
                        before.clone()
                    } else {
                        continue;
                    }
                } else {
                    open_deveco_json5_edit::patch(&before, &old, &doc).map_err(invalid)?
                }
            } else {
                let old: Value = json5::from_str(&before)
                    .map_err(|e| invalid(format!("{}: {e}", path.display())))?;
                let mut doc = old.clone();
                if let Some(main) = path
                    .ancestors()
                    .find(|p| p.ends_with("main") || p.join("module.json5").is_file())
                    && from.starts_with(main)
                {
                    patch_routes(&mut doc, "", main, from, to)?;
                }
                if let Some((ref old_owner, ref kind, ref old_name, ref new_name)) = resource_rename
                    && (path.starts_with(old_owner)
                        || old_owner.file_name().is_some_and(|n| n == "AppScope"))
                {
                    patch_resource_strings(&mut doc, kind, old_name, new_name);
                }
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

    #[test]
    fn moving_cpp_resource_and_module_updates_includes_cmake_r_and_oh_package() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let cpp = root.join("entry/src/main/cpp");
        fs::create_dir_all(cpp.join("include")).unwrap();
        let old_hdr = cpp.join("math.h");
        let new_hdr = cpp.join("include/math.h");
        let src_cpp = cpp.join("napi_init.cpp");
        let cmake = cpp.join("CMakeLists.txt");
        fs::write(&old_hdr, "int add(int a, int b);\n").unwrap();
        fs::write(&src_cpp, "#include \"math.h\"\n#include <vector>\n").unwrap();
        fs::write(&cmake, "add_library(entry SHARED napi_init.cpp math.h)\n").unwrap();

        let lsp = LspManager::in_process();
        lsp.configure_workspace(root, &Default::default());
        let cpp_plan = lsp.preview_move(&old_hdr, &new_hdr).unwrap();
        let cpp_change = cpp_plan
            .changes
            .iter()
            .find(|c| c.path == src_cpp)
            .expect("should rewrite #include");
        assert!(cpp_change.after.contains("#include \"include/math.h\""));
        assert!(cpp_change.after.contains("#include <vector>"));
        let cmake_change = cpp_plan
            .changes
            .iter()
            .find(|c| c.path == cmake)
            .expect("should rewrite CMakeLists.txt");
        assert!(cmake_change.after.contains("include/math.h"));

        // Resource rename rewrites $r('app.media.*') and "$media:*" (skipping comments).
        let main = root.join("entry/src/main");
        let media = main.join("resources/base/media");
        fs::create_dir_all(&media).unwrap();
        fs::create_dir_all(main.join("ets")).unwrap();
        let old_img = media.join("logo.png");
        let new_img = media.join("brand_logo.png");
        let ets = main.join("ets/Index.ets");
        let module_json = main.join("module.json5");
        fs::write(&old_img, b"png").unwrap();
        fs::write(
            &ets,
            "// $r('app.media.logo')\nImage($r('app.media.logo'))\n",
        )
        .unwrap();
        fs::write(&module_json, "{ module: { icon: \"$media:logo\" } }\n").unwrap();
        let res_plan = lsp.preview_move(&old_img, &new_img).unwrap();
        let ets_change = res_plan.changes.iter().find(|c| c.path == ets).unwrap();
        assert!(ets_change.after.contains("// $r('app.media.logo')"));
        assert!(
            ets_change
                .after
                .contains("Image($r('app.media.brand_logo'))")
        );
        let mod_change = res_plan
            .changes
            .iter()
            .find(|c| c.path == module_json)
            .unwrap();
        assert!(mod_change.after.contains("$media:brand_logo"));

        // Module directory move updates oh-package.json5 local file: dependency.
        let lib_old = root.join("shared_lib");
        let lib_new = root.join("packages/shared_lib");
        fs::create_dir_all(&lib_old).unwrap();
        fs::create_dir_all(root.join("packages")).unwrap();
        fs::write(lib_old.join("oh-package.json5"), "{ name: 'shared' }\n").unwrap();
        let entry_pkg = root.join("entry/oh-package.json5");
        fs::write(
            &entry_pkg,
            "{ dependencies: { 'shared': 'file:../shared_lib' } }\n",
        )
        .unwrap();
        let dir_plan = lsp.preview_move(&lib_old, &lib_new).unwrap();
        let pkg_change = dir_plan
            .changes
            .iter()
            .find(|c| c.path == entry_pkg)
            .expect("should update oh-package.json5 file: dependency");
        assert!(
            pkg_change.after.contains("file:../packages/shared_lib"),
            "{}",
            pkg_change.after
        );
    }
}
