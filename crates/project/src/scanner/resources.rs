use std::fs;
use std::path::{Path, PathBuf};

use open_deveco_core::{CoreResult, ResourceEntry};
use serde_json::Value;

use super::detect::parse_modules;

/// 扫描工程全部模块与 `AppScope` 下的 `resources/` 目录，构建 `$r('app.xxx.xxx')` 索引。
pub fn index_resources(workspace_root: &Path) -> CoreResult<Vec<ResourceEntry>> {
    index_with_progress(workspace_root, &Default::default())
}

pub(super) fn index_with_progress(
    workspace_root: &Path,
    task: &open_deveco_core::TaskContext,
) -> CoreResult<Vec<ResourceEntry>> {
    task.check()?;
    if !workspace_root.is_dir() {
        return Ok(Vec::new());
    }
    let root = fs::canonicalize(workspace_root).unwrap_or_else(|_| workspace_root.to_path_buf());
    let resource_roots = directories(&root);
    let mut out = Vec::new();
    for (module_name, res_dir) in resource_roots {
        task.check()?;
        let Ok(qualifiers) = fs::read_dir(&res_dir) else {
            continue;
        };
        for q_entry in qualifiers.flatten() {
            task.check()?;
            let q_path = q_entry.path();
            if !q_entry.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            let qualifier = q_entry.file_name().to_string_lossy().to_string();
            if matches!(qualifier.as_str(), "rawfile" | "resfile") {
                collect_asset_dir(
                    &module_name,
                    &qualifier,
                    &qualifier,
                    &q_path,
                    &q_path,
                    &mut out,
                    task,
                )?;
                continue;
            }

            let element_dir = q_path.join("element");
            if !element_dir.is_symlink()
                && element_dir.is_dir()
                && let Ok(files) = fs::read_dir(&element_dir)
            {
                for f in files.flatten() {
                    task.check()?;
                    let path = f.path();
                    if !path.is_symlink()
                        && path.is_file()
                        && matches!(
                            path.extension().and_then(|e| e.to_str()),
                            Some("json" | "json5")
                        )
                    {
                        collect_element_json(&module_name, &qualifier, &path, &mut out);
                    }
                }
            }

            let profiles = q_path.join("profile");
            if !profiles.is_symlink() && profiles.is_dir() {
                collect_asset_dir(
                    &module_name,
                    "profile",
                    &qualifier,
                    &profiles,
                    &profiles,
                    &mut out,
                    task,
                )?;
            }
            let media_dir = q_path.join("media");
            if !media_dir.is_symlink() && media_dir.is_dir() {
                collect_asset_dir(
                    &module_name,
                    "media",
                    &qualifier,
                    &media_dir,
                    &media_dir,
                    &mut out,
                    task,
                )?;
            }
        }
    }

    out.sort_by(|a, b| {
        a.resource_expr
            .cmp(&b.resource_expr)
            .then(a.qualifier.cmp(&b.qualifier))
    });
    Ok(out)
}

fn collect_element_json(
    module_name: &str,
    qualifier: &str,
    path: &Path,
    out: &mut Vec<ResourceEntry>,
) {
    let Ok(raw) = fs::read_to_string(path) else {
        return;
    };
    let Ok(Value::Object(map)) = json5::from_str::<Value>(&raw) else {
        return;
    };
    for (kind, items_val) in map {
        // Reserved asset kinds must never turn an element descriptor into a
        // binary deletion candidate, even if a malformed file defines them.
        if matches!(kind.as_str(), "media" | "profile" | "rawfile" | "resfile") {
            continue;
        }
        let Some(items) = items_val.as_array() else {
            continue;
        };
        for item in items {
            let Some(name) = item.get("name").and_then(|v| v.as_str()) else {
                continue;
            };
            let value = item
                .get("value")
                .map(|v| match v {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                })
                .unwrap_or_default();
            let line = find_key_line(&raw, name);
            out.push(ResourceEntry {
                module_name: module_name.to_owned(),
                kind: kind.clone(),
                name: name.to_owned(),
                resource_expr: format!("$r('app.{kind}.{name}')"),
                value,
                qualifier: qualifier.to_owned(),
                file_path: path.to_path_buf(),
                line,
            });
        }
    }
}

fn collect_asset_dir(
    module_name: &str,
    kind: &str,
    qualifier: &str,
    base_dir: &Path,
    cur_dir: &Path,
    out: &mut Vec<ResourceEntry>,
    task: &open_deveco_core::TaskContext,
) -> CoreResult<()> {
    let Ok(rd) = fs::read_dir(cur_dir) else {
        return Ok(());
    };
    for entry in rd.flatten() {
        task.check()?;
        let path = entry.path();
        if path.is_symlink() {
            continue;
        }
        if path.is_dir() {
            collect_asset_dir(module_name, kind, qualifier, base_dir, &path, out, task)?;
        } else if path.is_file() {
            let rel = path.strip_prefix(base_dir).unwrap_or(&path);
            let name = if matches!(kind, "media" | "profile") {
                path.file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("unknown")
                    .to_owned()
            } else {
                rel.to_string_lossy().replace('\\', "/")
            };
            let expr = if kind == "profile" {
                format!("$profile:{name}")
            } else if kind == "resfile" {
                format!("resfile/{name}")
            } else if kind == "media" {
                format!("$r('app.media.{name}')")
            } else {
                format!("$rawfile('{name}')")
            };
            out.push(ResourceEntry {
                module_name: module_name.to_owned(),
                kind: kind.to_owned(),
                name,
                resource_expr: expr,
                value: rel.to_string_lossy().replace('\\', "/"),
                qualifier: qualifier.to_owned(),
                file_path: path,
                line: 1,
            });
        }
    }
    Ok(())
}

pub(super) fn find_key_line(raw: &str, name: &str) -> u32 {
    let needles = [format!("\"{name}\""), format!("'{name}'")];
    raw.lines()
        .enumerate()
        .find(|(_, line)| needles.iter().any(|s| line.contains(s)))
        .map(|(i, _)| (i + 1) as u32)
        .unwrap_or(1)
}

/// 根据 `$r('app.string.xxx')` 表达式查找资源定义位置或值。
pub fn resolve_resource(workspace_root: &Path, resource_expr: &str) -> CoreResult<Option<String>> {
    let normalized = resource_expr
        .trim()
        .trim_start_matches("$r(")
        .trim_end_matches(')')
        .trim()
        .trim_matches(|c| c == '\'' || c == '"');
    let (module, rest) = if let Some(rest) = normalized.strip_prefix("app.") {
        (None, rest)
    } else if let Some((module, rest)) = normalized
        .strip_prefix('[')
        .and_then(|s| s.split_once("]."))
    {
        (Some(module), rest)
    } else {
        return Ok(None);
    };
    let Some((kind, name)) = rest.split_once('.') else {
        return Ok(None);
    };
    let entries = index_resources(workspace_root)?;
    let found = entries
        .into_iter()
        .filter(|e| e.kind == kind && e.name == name && module.is_none_or(|m| e.module_name == m))
        .min_by_key(|e| e.qualifier != "base")
        .map(|e| format!("{} ({}:{})", e.value, e.file_path.display(), e.line));
    Ok(found)
}

pub(crate) fn system_key(expr: &str) -> Option<(&str, &str)> {
    let expr = expr.trim();
    let key = expr
        .strip_prefix("$r(")
        .and_then(|s| s.strip_suffix(')'))
        .unwrap_or(expr)
        .trim()
        .trim_matches(['\'', '"']);
    key.strip_prefix("sys.")?.split_once('.')
}

/// Read SDK declarations strictly as data. Never evaluate a JavaScript file.
pub(crate) fn resolve_system(sdk: &Path, (kind, name): (&str, &str)) -> CoreResult<Option<String>> {
    for dir in crate::toolchain::sdk_version_roots(sdk).into_iter().chain([
        sdk.join("default/openharmony"),
        sdk.join("default/hms"),
        sdk.join("openharmony"),
        sdk.join("hms"),
    ]) {
        for rel in [
            "ets/build-tools/ets-loader/sysResource.js",
            "ets/sysResource.js",
        ] {
            let path = dir.join(rel);
            if !path.is_file()
                || path.metadata().map_err(super::changes::io)?.len() > 8 * 1024 * 1024
            {
                continue;
            }
            let raw = fs::read_to_string(&path).map_err(super::changes::io)?;
            let Some(body) = raw
                .trim()
                .strip_prefix("module.exports.sys")
                .and_then(|s| s.trim_start().strip_prefix('='))
            else {
                continue;
            };
            let Ok(data) = json5::from_str::<Value>(body.trim().trim_end_matches(';')) else {
                continue;
            };
            if let Some(id) = data
                .get(kind)
                .and_then(|o| o.get(name))
                .and_then(Value::as_u64)
            {
                let line = raw
                    .lines()
                    .position(|l| {
                        l.split_once(':')
                            .is_some_and(|(key, _)| key.trim().trim_matches(['\'', '"']) == name)
                    })
                    .unwrap_or(0)
                    + 1;
                return Ok(Some(format!("{id} ({}:{line})", path.display())));
            }
        }
    }
    Ok(None)
}

pub(super) fn directories(root: &Path) -> Vec<(String, PathBuf)> {
    let mut dirs = Vec::new();
    let mut add = |name: &str, path: PathBuf| {
        if path.is_dir()
            && path.starts_with(root)
            && path.canonicalize().as_deref().ok() == Some(path.as_path())
        {
            dirs.push((name.to_owned(), path));
        }
    };
    add("AppScope", root.join("AppScope/resources"));
    let modules = parse_modules(root);
    if modules.is_empty() {
        add("entry", root.join("entry/src/main/resources"));
    }
    for module in modules {
        let src = module.root.join("src");
        if !src.starts_with(root) || src.canonicalize().as_deref().ok() != Some(&src) {
            continue;
        }
        if let Ok(sets) = fs::read_dir(src) {
            for entry in sets.flatten() {
                add(&module.name, entry.path().join("resources"));
            }
        }
    }
    dirs.sort();
    dirs
}
