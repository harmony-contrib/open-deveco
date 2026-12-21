//! OHPM 包管理逻辑（参考 `dove-ohos/ohpm_dashboard`）：
//! - 扫描工程根目录与多模块 `oh-package.json5` 依赖；
//! - 读写/更新/移除 `dependencies` 条目；
//! - 查询官方 `ohpm.openharmony.cn` 或自建私有 Registry 接口。

pub(super) mod analysis;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use open_deveco_core::path::canonicalize_clean;
use open_deveco_core::{
    CoreError, CoreResult, OhpmDepScope, OhpmModuleDeps, OhpmRegistryPackage, OhpmSearchResult,
};
use serde_json::{Map, Value};

fn percent_encode_component(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for byte in raw.as_bytes() {
        let ch = *byte as char;
        if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.' | '~') {
            out.push(ch);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn extract_deps_map(val: &Value, key: &str) -> Vec<(String, String)> {
    let mut deps: Vec<(String, String)> = val
        .get(key)
        .and_then(Value::as_object)
        .map(|obj| {
            obj.iter()
                .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
                .collect()
        })
        .unwrap_or_default();
    deps.sort_by(|a, b| a.0.cmp(&b.0));
    deps
}

fn read_oh_package_module(
    path: &Path,
    fallback_name: &str,
    modules: &BTreeMap<String, PathBuf>,
) -> Option<OhpmModuleDeps> {
    let raw = fs::read_to_string(path).ok()?;
    let val: Value = json5::from_str(&raw).ok()?;
    let pkg_name = val
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback_name)
        .to_owned();

    let dependencies = extract_deps_map(&val, OhpmDepScope::Dependencies.json_key());
    let dev_dependencies = extract_deps_map(&val, OhpmDepScope::DevDependencies.json_key());
    let dynamic_dependencies = extract_deps_map(&val, OhpmDepScope::DynamicDependencies.json_key());

    let package_dir = path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf();
    let local_dependency_roots = dependencies
        .iter()
        .chain(&dynamic_dependencies)
        .filter_map(|(_, spec)| {
            if let Some(name) = spec.strip_prefix("@module:") {
                canonicalize_clean(modules.get(name)?).ok()
            } else {
                canonicalize_clean(&package_dir.join(spec.strip_prefix("file:")?)).ok()
            }
        })
        .collect();
    Some(OhpmModuleDeps {
        local_dependency_roots,
        module_name: pkg_name,
        oh_package_path: path.to_path_buf(),
        package_dir,
        dependencies,
        dev_dependencies,
        dynamic_dependencies,
    })
}

/// 列出工作区下根目录及各模块的 `oh-package.json5` 依赖。
pub fn list_ohpm_modules(workspace_root: &Path) -> CoreResult<Vec<OhpmModuleDeps>> {
    // Keep the caller's package paths for edits. Only dependency identities
    // are compared against the project scanner's normalized module roots.
    let mut candidates = Vec::new();
    let root_pkg = workspace_root.join("oh-package.json5");
    if root_pkg.is_file() {
        candidates.push(("root".to_owned(), root_pkg));
    }

    let mut module_paths = BTreeMap::new();
    let profile_path = workspace_root.join("build-profile.json5");
    if let Ok(raw) = fs::read_to_string(&profile_path)
        && let Ok(profile) = json5::from_str::<Value>(&raw)
        && let Some(modules) = profile.get("modules").and_then(Value::as_array)
    {
        for m in modules {
            let name = m
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("module")
                .to_owned();
            let src = m.get("srcPath").and_then(Value::as_str).unwrap_or(&name);
            let dir = workspace_root.join(src.strip_prefix("./").unwrap_or(src));
            let pkg = dir.join("oh-package.json5");
            if pkg.is_file() {
                module_paths.insert(name.clone(), dir);
                candidates.push((name, pkg));
            }
        }
    }

    if let Ok(entries) = fs::read_dir(workspace_root) {
        for entry in entries.flatten() {
            let p = entry.path();
            let dir_name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if !p.is_dir() || matches!(dir_name, "oh_modules" | "build" | ".hvigor" | ".git") {
                continue;
            }
            let pkg = p.join("oh-package.json5");
            if pkg.is_file() {
                candidates.push((dir_name.to_owned(), pkg));
            }
        }
    }

    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for (fallback, path) in candidates {
        let canon = fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
        if seen.insert(canon)
            && let Some(item) = read_oh_package_module(&path, &fallback, &module_paths)
        {
            out.push(item);
        }
    }
    Ok(out)
}

/// 添加、更新或移除指定 `oh-package.json5` 中的 `dependencies` 条目，并返回所在模块目录。
pub fn update_ohpm_dependency(
    oh_package_path: &Path,
    package_name: &str,
    version: Option<&str>,
) -> CoreResult<PathBuf> {
    update_ohpm_dependency_scoped(
        oh_package_path,
        OhpmDepScope::Dependencies,
        package_name,
        version,
    )
}

/// 按指定依赖作用域（`dependencies` / `devDependencies` / `dynamicDependencies`）
/// 添加、更新或移除 `oh-package.json5` 中的依赖条目，并返回所在模块目录。
pub fn update_ohpm_dependency_scoped(
    oh_package_path: &Path,
    scope: OhpmDepScope,
    package_name: &str,
    version: Option<&str>,
) -> CoreResult<PathBuf> {
    let clean_name = package_name.trim();
    if clean_name.is_empty() {
        return Err(CoreError::InvalidInput(
            "package name cannot be empty".to_owned(),
        ));
    }
    let raw = fs::read_to_string(oh_package_path).map_err(|err| {
        CoreError::InvalidInput(format!("cannot read {}: {err}", oh_package_path.display()))
    })?;
    let mut root: Value = json5::from_str(&raw).map_err(|err| {
        CoreError::InvalidInput(format!(
            "invalid JSON5 in {}: {err}",
            oh_package_path.display()
        ))
    })?;

    let root_obj = root.as_object_mut().ok_or_else(|| {
        CoreError::InvalidInput(format!(
            "{} root must be an object",
            oh_package_path.display()
        ))
    })?;

    let field_key = scope.json_key();
    match version {
        Some(ver) => {
            let clean_ver = ver.trim();
            if clean_ver.is_empty() {
                return Err(CoreError::InvalidInput(
                    "dependency version cannot be empty".to_owned(),
                ));
            }
            let deps_val = root_obj
                .entry(field_key.to_owned())
                .or_insert_with(|| Value::Object(Map::new()));
            let deps_obj = deps_val.as_object_mut().ok_or_else(|| {
                CoreError::InvalidInput(format!("{field_key} field is not an object"))
            })?;
            deps_obj.insert(clean_name.to_owned(), Value::String(clean_ver.to_owned()));
        }
        None => {
            if let Some(deps_obj) = root_obj.get_mut(field_key).and_then(Value::as_object_mut) {
                deps_obj.remove(clean_name);
            }
        }
    }

    let mut formatted = serde_json::to_string_pretty(&root).map_err(|err| {
        CoreError::Internal(format!("failed to serialize oh-package.json5: {err}"))
    })?;
    formatted.push('\n');
    fs::write(oh_package_path, formatted).map_err(|err| {
        CoreError::Internal(format!(
            "failed to write {}: {err}",
            oh_package_path.display()
        ))
    })?;

    Ok(oh_package_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf())
}

fn parse_pkg_item(item: &Value) -> Option<OhpmRegistryPackage> {
    let name = item.get("name")?.as_str()?.to_owned();
    let id = item.get("id").and_then(|v| {
        v.as_str()
            .map(ToOwned::to_owned)
            .or_else(|| v.as_i64().map(|n| n.to_string()))
    });
    let description = item
        .get("description")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let org = item
        .get("org")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned);
    let author_name = item
        .get("authorName")
        .and_then(Value::as_str)
        .unwrap_or("OpenHarmony")
        .to_owned();
    let latest_version = item
        .get("latestVersion")
        .and_then(Value::as_str)
        .unwrap_or("1.0.0")
        .to_owned();
    let license = item
        .get("license")
        .and_then(Value::as_str)
        .unwrap_or("Apache-2.0")
        .to_owned();
    let keywords = item
        .get("keywords")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(ToOwned::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let likes = item.get("likes").and_then(Value::as_i64).unwrap_or(0);
    let popularity = item.get("popularity").and_then(Value::as_i64).unwrap_or(0);

    Some(OhpmRegistryPackage {
        id,
        name,
        description,
        org,
        author_name,
        latest_version,
        license,
        keywords,
        likes,
        popularity,
    })
}

pub fn parse_registry_response(
    is_custom_host: bool,
    page: u32,
    raw_json: &str,
) -> CoreResult<OhpmSearchResult> {
    let root: Value = serde_json::from_str(raw_json)
        .map_err(|err| CoreError::Internal(format!("invalid OHPM registry JSON: {err}")))?;

    let container = if is_custom_host {
        root.get("data").unwrap_or(&root)
    } else {
        root.get("body").unwrap_or(&root)
    };

    let arr_key = if is_custom_host { "data" } else { "rows" };
    let rows = container
        .get(arr_key)
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(parse_pkg_item).collect::<Vec<_>>())
        .unwrap_or_default();

    let total = container
        .get("total")
        .and_then(Value::as_u64)
        .map(|n| n as usize)
        .unwrap_or(rows.len());
    let pages = container
        .get("pages")
        .and_then(Value::as_u64)
        .map(|n| n as usize)
        .unwrap_or_else(|| total.div_ceil(10).max(1));

    Ok(OhpmSearchResult {
        total,
        page,
        pages,
        rows,
    })
}

/// 搜索官方 OHPM Center 或自建私服包列表。
pub fn search_ohpm_registry(
    custom_host: Option<&str>,
    keywords: &str,
    page: u32,
    proxy: &str,
) -> CoreResult<OhpmSearchResult> {
    let page = page.max(1);
    let cond = percent_encode_component(keywords.trim());
    let custom = custom_host
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.trim_end_matches('/'));

    let url = if let Some(host) = custom {
        format!("{host}/api/packages/search?name={cond}&currentPage={page}&pageSize=10")
    } else {
        format!(
            "https://ohpm.openharmony.cn/ohpmweb/registry/oh-package/openapi/v1/search?condition={cond}&pageNum={page}&pageSize=10&sortedType=relevancy&isHomePage=false"
        )
    };

    let mut cfg = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(8)));
    if !proxy.trim().is_empty() {
        let value = ureq::Proxy::new(proxy.trim())
            .map_err(|_| CoreError::InvalidInput("Invalid OHPM proxy".into()))?;
        cfg = cfg.proxy(Some(value));
    }
    let cfg = cfg.build();
    let agent: ureq::Agent = cfg.into();
    let mut req = agent.get(&url);
    if custom.is_none() {
        req = req
            .header("Origin", "https://ohpm.openharmony.cn")
            .header("Referer", "https://ohpm.openharmony.cn");
    }

    let body = req
        .call()
        .map_err(|err| CoreError::ProcessFailed(format!("OHPM registry request failed: {err}")))?
        .body_mut()
        .read_to_string()
        .map_err(|err| CoreError::ProcessFailed(format!("OHPM registry read failed: {err}")))?;

    parse_registry_response(custom.is_some(), page, &body)
}

#[cfg(test)]
mod tests {
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    #[test]
    fn file_and_module_references_share_the_detected_workspace_namespace() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let shared = root.join("shared");
        fs::create_dir(&shared).unwrap();
        fs::write(
            root.join("build-profile.json5"),
            r#"{modules:[{name:'shared',srcPath:'./shared'}]}"#,
        )
        .unwrap();
        fs::write(shared.join("oh-package.json5"), "{name:'shared'}").unwrap();
        fs::write(
            root.join("oh-package.json5"),
            "{dependencies:{named:'@module:shared'}, dynamicDependencies:{local:'file:./shared'}}",
        )
        .unwrap();

        let project = crate::scanner::detect_project(&root).unwrap();
        let modules = list_ohpm_modules(&root).unwrap();
        let expected = &project.modules[0].root;
        assert_eq!(modules[0].package_dir, root);
        assert_eq!(modules[1].package_dir, shared);
        let opened = list_ohpm_modules(&project.root).unwrap();
        assert_eq!(&opened[1].package_dir, expected);
        assert_eq!(
            opened[0].local_dependency_roots,
            modules[0].local_dependency_roots
        );
        assert_eq!(modules[0].local_dependency_roots.len(), 2);
        assert!(
            modules[0]
                .local_dependency_roots
                .iter()
                .all(|p| p == expected)
        );
    }

    #[test]
    fn lists_and_updates_oh_package_json5_dependencies() {
        let uniq = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("open_deveco_ohpm_{uniq}"));
        let entry_dir = root.join("entry");
        fs::create_dir_all(&entry_dir).unwrap();
        fs::write(
            root.join("build-profile.json5"),
            r#"{ "modules": [{ "name": "entry", "srcPath": "./entry" }] }"#,
        )
        .unwrap();
        fs::write(
            root.join("oh-package.json5"),
            r#"{ "name": "app-root", "version": "1.0.0", "dependencies": {} }"#,
        )
        .unwrap();
        fs::write(
            entry_dir.join("oh-package.json5"),
            r#"{ "name": "entry", "version": "1.0.0", "dependencies": { "@ohos/lottie": "^2.0.0" } }"#,
        )
        .unwrap();

        let modules = list_ohpm_modules(&root).unwrap();
        assert_eq!(modules.len(), 2);
        let entry_mod = modules.iter().find(|m| m.module_name == "entry").unwrap();
        assert_eq!(
            entry_mod.dependencies,
            vec![("@ohos/lottie".to_owned(), "^2.0.0".to_owned())]
        );

        let dir = update_ohpm_dependency(&entry_mod.oh_package_path, "@ohos/axios", Some("^2.2.0"))
            .unwrap();
        assert_eq!(dir, entry_dir);
        let after_add = list_ohpm_modules(&root).unwrap();
        let entry_after = after_add.iter().find(|m| m.module_name == "entry").unwrap();
        assert_eq!(entry_after.dependencies.len(), 2);

        update_ohpm_dependency(&entry_mod.oh_package_path, "@ohos/lottie", None).unwrap();
        let after_del = list_ohpm_modules(&root).unwrap();
        let entry_final = after_del.iter().find(|m| m.module_name == "entry").unwrap();
        assert_eq!(
            entry_final.dependencies,
            vec![("@ohos/axios".to_owned(), "^2.2.0".to_owned())]
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn parses_official_and_custom_ohpm_registry_responses() {
        let official_json = r#"{
            "code": 0,
            "body": {
                "total": 25,
                "pageNum": 1,
                "pageSize": 10,
                "pages": 3,
                "rows": [
                    {
                        "id": "101",
                        "name": "@ohos/axios",
                        "description": "Promise based HTTP client for OpenHarmony",
                        "authorName": "openharmony-sig",
                        "latestVersion": "2.2.4",
                        "license": "MIT",
                        "keywords": ["http", "axios"],
                        "likes": 120,
                        "popularity": 9999
                    }
                ]
            }
        }"#;
        let off = parse_registry_response(false, 1, official_json).unwrap();
        assert_eq!(off.total, 25);
        assert_eq!(off.pages, 3);
        assert_eq!(off.rows.len(), 1);
        assert_eq!(off.rows[0].name, "@ohos/axios");
        assert_eq!(off.rows[0].latest_version, "2.2.4");

        let custom_json = r#"{
            "code": 200,
            "message": "ok",
            "data": {
                "total": 1,
                "pageNum": 1,
                "pageSize": 10,
                "data": [
                    {
                        "name": "@corp/ui-kit",
                        "description": "Internal ArkUI kit",
                        "authorName": "Corp",
                        "latestVersion": "1.3.0",
                        "license": "Apache-2.0"
                    }
                ]
            }
        }"#;
        let cust = parse_registry_response(true, 1, custom_json).unwrap();
        assert_eq!(cust.total, 1);
        assert_eq!(cust.rows[0].name, "@corp/ui-kit");
        assert_eq!(cust.rows[0].latest_version, "1.3.0");
    }

    #[test]
    fn reads_and_updates_dev_and_dynamic_dependencies_scoped() {
        let uniq = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("open_deveco_ohpm_scoped_{uniq}"));
        let entry_dir = root.join("entry");
        fs::create_dir_all(&entry_dir).unwrap();
        let pkg_path = entry_dir.join("oh-package.json5");
        fs::write(
            &pkg_path,
            r#"{
                "name": "entry",
                "version": "1.0.0",
                "dependencies": { "@ohos/lottie": "^2.0.0" },
                "devDependencies": { "@ohos/hypium": "1.0.19" },
                "dynamicDependencies": { "shared_har": "file:../shared" }
            }"#,
        )
        .unwrap();

        let modules = list_ohpm_modules(&root).unwrap();
        assert_eq!(modules.len(), 1);
        assert_eq!(
            modules[0].dependencies,
            vec![("@ohos/lottie".to_owned(), "^2.0.0".to_owned())]
        );
        assert_eq!(
            modules[0].dev_dependencies,
            vec![("@ohos/hypium".to_owned(), "1.0.19".to_owned())]
        );
        assert_eq!(
            modules[0].dynamic_dependencies,
            vec![("shared_har".to_owned(), "file:../shared".to_owned())]
        );

        update_ohpm_dependency_scoped(
            &pkg_path,
            OhpmDepScope::DevDependencies,
            "@ohos/hamock",
            Some("1.0.0"),
        )
        .unwrap();
        update_ohpm_dependency_scoped(
            &pkg_path,
            OhpmDepScope::DynamicDependencies,
            "shared_har",
            None,
        )
        .unwrap();

        let updated = list_ohpm_modules(&root).unwrap();
        assert_eq!(
            updated[0].dev_dependencies,
            vec![
                ("@ohos/hamock".to_owned(), "1.0.0".to_owned()),
                ("@ohos/hypium".to_owned(), "1.0.19".to_owned()),
            ]
        );
        assert!(updated[0].dynamic_dependencies.is_empty());

        let _ = fs::remove_dir_all(&root);
    }
}
