//! OHPM 包管理逻辑（参考 `dove-ohos/ohpm_dashboard`）：
//! - 扫描工程根目录与多模块 `oh-package.json5` 依赖；
//! - 读写/更新/移除 `dependencies` 条目；
//! - 查询官方 `ohpm.openharmony.cn` 或自建私有 Registry 接口。

pub(super) mod analysis;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
mod registry;
pub(super) use registry::{
    fetch_ohpm_categories, fetch_ohpm_package_changelog, fetch_ohpm_package_detail,
    fetch_ohpm_package_readme, search_ohpm_registry,
};

use open_deveco_core::path::canonicalize_clean;
use open_deveco_core::{
    CoreError, CoreResult, OhpmCategory, OhpmDepScope, OhpmModuleDeps, OhpmPackageDetail,
    OhpmRegistryPackage, OhpmSearchResult,
};
use serde_json::Value;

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
    let root =
        canonicalize_clean(workspace_root).map_err(|e| CoreError::InvalidInput(e.to_string()))?;
    for (fallback, path) in candidates {
        // Build profiles and top-level links are checkout-controlled. Only offer
        // actions on regular manifests belonging to this workspace.
        let Ok(canon) = canonicalize_clean(&path) else {
            continue;
        };
        if canon.starts_with(&root)
            && fs::symlink_metadata(&path).is_ok_and(|m| m.is_file())
            && seen.insert(canon)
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
    let invalid = |e: std::io::Error| CoreError::InvalidInput(e.to_string());
    let root = oh_package_path.parent().unwrap_or_else(|| Path::new("."));
    let meta = fs::symlink_metadata(oh_package_path).map_err(invalid)?;
    if !meta.is_file() {
        return Err(CoreError::InvalidInput(
            "Expected regular OHPM manifest".into(),
        ));
    }
    let raw = fs::read_to_string(oh_package_path).map_err(invalid)?;
    let next = patch_dependency_scoped(&raw, scope, package_name, version)?;
    if next != raw {
        use std::io::Write;
        let mut temp = tempfile::NamedTempFile::new_in(root).map_err(invalid)?;
        temp.write_all(next.as_bytes()).map_err(invalid)?;
        temp.as_file()
            .set_permissions(meta.permissions())
            .map_err(invalid)?;
        if fs::read_to_string(oh_package_path).map_err(invalid)? != raw {
            return Err(CoreError::InvalidInput(
                "OHPM manifest changed on disk".into(),
            ));
        }
        temp.persist(oh_package_path)
            .map_err(|e| invalid(e.error))?;
    }
    Ok(root.to_path_buf())
}

/// Apply one dependency change to a project structure draft.
pub fn patch_dependency_scoped(
    input: &str,
    scope: OhpmDepScope,
    package_name: &str,
    version: Option<&str>,
) -> CoreResult<String> {
    open_deveco_json5_edit::patch_dependency(input, scope.json_key(), package_name, version)
        .map_err(|e| CoreError::InvalidInput(e.to_owned()))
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

fn parse_repository(value: Option<&Value>) -> Option<String> {
    let value = value?;
    let raw = value.as_str().or_else(|| {
        value
            .get("url")
            .and_then(Value::as_str)
            .or_else(|| value.get("repositoryUrl").and_then(Value::as_str))
    })?;
    let trimmed = raw.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn non_empty_str(value: Option<&Value>) -> Option<String> {
    value
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(ToOwned::to_owned)
}

/// Registry document URL variants; official responses publish Chinese and
/// English URLs separately and older/private servers may expose only one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct OhpmLocalizedUrls {
    pub generic: Option<String>,
    pub en: Option<String>,
    pub cn: Option<String>,
}

impl OhpmLocalizedUrls {
    pub(super) fn select(&self, language: Option<&str>) -> Option<&str> {
        let prefer_cn =
            language.is_some_and(|language| language.trim().to_ascii_lowercase().starts_with("zh"));
        let candidates = if prefer_cn {
            [
                self.cn.as_deref(),
                self.generic.as_deref(),
                self.en.as_deref(),
            ]
        } else {
            [
                self.en.as_deref(),
                self.generic.as_deref(),
                self.cn.as_deref(),
            ]
        };
        candidates.into_iter().flatten().next()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct OhpmDetailUrls {
    pub changelog: OhpmLocalizedUrls,
    pub readme: OhpmLocalizedUrls,
}

fn parse_localized_urls(
    body: &Value,
    generic: &[&str],
    en: &[&str],
    cn: &[&str],
) -> OhpmLocalizedUrls {
    let first = |keys: &[&str]| keys.iter().find_map(|key| non_empty_str(body.get(*key)));
    OhpmLocalizedUrls {
        generic: first(generic),
        en: first(en),
        cn: first(cn),
    }
}

fn parse_detail_urls(body: &Value) -> OhpmDetailUrls {
    OhpmDetailUrls {
        changelog: parse_localized_urls(
            body,
            &["changelogUrl", "changelog_url"],
            &["changelogEnUrl", "changelog_en_url"],
            &["changelogCnUrl", "changelog_cn_url"],
        ),
        readme: parse_localized_urls(
            body,
            &["readmeUrl", "readme_url"],
            &["readmeEnUrl", "readme_en_url"],
            &["readmeCnUrl", "readme_cn_url"],
        ),
    }
}

fn insert_version(
    versions: &mut BTreeMap<String, Option<i64>>,
    raw: &str,
    publish_time: Option<i64>,
) {
    let version = raw.trim();
    if version.is_empty() {
        return;
    }
    let entry = versions.entry(version.to_owned()).or_insert(None);
    if publish_time.is_some() {
        *entry = publish_time;
    }
}

fn parse_publish_time(value: &Value) -> Option<i64> {
    value
        .get("publishTime")
        .or_else(|| value.get("publish_time"))
        .and_then(Value::as_i64)
}

fn parse_versions(body: &Value) -> Vec<String> {
    fn add_items(versions: &mut BTreeMap<String, Option<i64>>, items: &[Value]) {
        for item in items {
            if let Some(version) = item
                .as_str()
                .or_else(|| item.get("version").and_then(Value::as_str))
            {
                insert_version(versions, version, parse_publish_time(item));
            }
        }
    }
    fn parse_semver(raw: &str) -> Option<semver::Version> {
        let raw = raw.trim();
        semver::Version::parse(raw.strip_prefix('v').unwrap_or(raw)).ok()
    }
    let mut versions = BTreeMap::<String, Option<i64>>::new();
    match body
        .get("versionsDetail")
        .or_else(|| body.get("versions_detail"))
    {
        Some(Value::Object(map)) => {
            for (version, entry) in map {
                insert_version(&mut versions, version, parse_publish_time(entry));
            }
        }
        Some(Value::Array(items)) => add_items(&mut versions, items),
        _ => {}
    }
    match body.get("versions") {
        Some(Value::Object(map)) => {
            for (version, entry) in map {
                insert_version(&mut versions, version, entry.as_i64());
            }
        }
        Some(Value::Array(items)) => add_items(&mut versions, items),
        _ => {}
    }
    for key in ["version", "latestVersion", "latest_version"] {
        if let Some(version) = non_empty_str(body.get(key)) {
            insert_version(&mut versions, &version, None);
        }
    }
    let mut ordered = versions.into_iter().collect::<Vec<_>>();
    ordered.sort_by(|(left, left_time), (right, right_time)| {
        if let (Some(left_time), Some(right_time)) = (left_time, right_time)
            && left_time != right_time
        {
            return right_time.cmp(left_time);
        }
        match (parse_semver(left), parse_semver(right)) {
            (Some(left), Some(right)) => right.cmp_precedence(&left),
            _ => right.cmp(left),
        }
    });
    ordered.into_iter().map(|(version, _)| version).collect()
}

fn parse_package_detail_metadata(
    raw_json: &str,
) -> CoreResult<(OhpmPackageDetail, OhpmDetailUrls)> {
    let root: Value = serde_json::from_str(raw_json)
        .map_err(|err| CoreError::Internal(format!("invalid OHPM detail JSON: {err}")))?;
    let body = ["body", "data"]
        .into_iter()
        .find_map(|key| root.get(key).filter(|value| value.is_object()))
        .unwrap_or(&root);
    let name = body
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_owned();
    let version = body
        .get("version")
        .and_then(Value::as_str)
        .or_else(|| body.get("latestVersion").and_then(Value::as_str))
        .unwrap_or("")
        .trim()
        .to_owned();
    let repository = parse_repository(
        body.get("repository")
            .or_else(|| body.get("repositoryUrl"))
            .or_else(|| body.get("repoUrl")),
    );
    Ok((
        OhpmPackageDetail {
            name,
            version,
            repository,
            versions: parse_versions(body),
        },
        parse_detail_urls(body),
    ))
}

/// Parse the registry's package metadata response. Official registries wrap
/// the object in `body`; custom registries may return `data` or the object
/// directly. Only metadata fields needed by the IDE are kept.
pub fn parse_package_detail_response(raw_json: &str) -> CoreResult<OhpmPackageDetail> {
    Ok(parse_package_detail_metadata(raw_json)?.0)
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
        registry: None,
        total,
        page,
        pages,
        rows,
    })
}

/// Parse the registry `tech-map` category tree. Nodes without packages or
/// child categories are omitted so the UI never offers useless empty branches.
pub(super) fn parse_ohpm_tech_map(raw_json: &str) -> CoreResult<Vec<OhpmCategory>> {
    let root: Value = serde_json::from_str(raw_json)
        .map_err(|err| CoreError::Internal(format!("invalid OHPM category JSON: {err}")))?;
    let data = root.get("data").unwrap_or(&root);
    let mut out = Vec::new();
    for item in data
        .get("categories")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if let Some(node) = parse_ohpm_category(item, 0) {
            out.push(node);
        }
    }
    Ok(out)
}

fn parse_ohpm_category(value: &Value, depth: usize) -> Option<OhpmCategory> {
    if depth > 16 || !value.is_object() {
        return None;
    }
    let name = non_empty_str(value.get("categoryName"))
        .or_else(|| non_empty_str(value.get("categoryNameEn")))?;
    let name_en = non_empty_str(value.get("categoryNameEn")).filter(|label| label != &name);
    let mut seen = BTreeSet::new();
    let packages = value
        .get("packageList")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    item.as_str()
                        .map(ToOwned::to_owned)
                        .or_else(|| non_empty_str(item.get("packageName")))
                })
                .filter(|name| seen.insert(name.clone()))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let children = value
        .get("childCategories")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| parse_ohpm_category(item, depth + 1))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    if packages.is_empty() && children.is_empty() {
        return None;
    }
    Some(OhpmCategory {
        name,
        name_en,
        packages,
        children,
    })
}

fn parse_ide_keywords(value: Option<&Value>) -> Vec<String> {
    let raw = match value {
        Some(Value::Array(items)) => {
            return items
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|item| !item.is_empty())
                .map(ToOwned::to_owned)
                .collect();
        }
        Some(Value::String(raw)) => raw.as_str(),
        _ => return Vec::new(),
    };
    let inner = raw
        .trim()
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(raw);
    inner
        .split(',')
        .map(|item| item.trim().trim_matches('"').trim_matches('\'').trim())
        .filter(|item| !item.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

fn parse_ide_package(item: &Value) -> Option<OhpmRegistryPackage> {
    let name =
        non_empty_str(item.get("packageName")).or_else(|| non_empty_str(item.get("name")))?;
    let id = item.get("id").and_then(|v| {
        v.as_str()
            .map(ToOwned::to_owned)
            .or_else(|| v.as_i64().map(|n| n.to_string()))
    });
    Some(OhpmRegistryPackage {
        id,
        name,
        description: item
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_owned(),
        org: non_empty_str(item.get("org")),
        author_name: item
            .get("authorName")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_owned(),
        latest_version: item
            .get("version")
            .or_else(|| item.get("latestVersion"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_owned(),
        license: item
            .get("license")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_owned(),
        keywords: parse_ide_keywords(item.get("keywords")),
        // The preferred-library feed reports 60-day downloads and a score
        // rather than the search endpoint's likes/popularity counters.
        likes: item
            .get("downLoadCount60days")
            .or_else(|| item.get("downloads"))
            .and_then(Value::as_i64)
            .unwrap_or(0)
            .max(0),
        popularity: item
            .get("score")
            .and_then(Value::as_i64)
            .unwrap_or(0)
            .max(0),
    })
}

/// Parse the registry's preferred-library feed into package cards used by
/// category filtering. Duplicate package names keep their first entry.
pub(super) fn parse_ohpm_ide_page(raw_json: &str) -> CoreResult<Vec<OhpmRegistryPackage>> {
    let root: Value = serde_json::from_str(raw_json)
        .map_err(|err| CoreError::Internal(format!("invalid OHPM category JSON: {err}")))?;
    let data = root.get("data").unwrap_or(&root);
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for item in data
        .get("ohpmIdePkgCategories")
        .or_else(|| data.get("rows"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if let Some(package) = parse_ide_package(item)
            && seen.insert(package.name.clone())
        {
            out.push(package);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    #[test]
    fn package_manager_never_offers_external_manifests_from_a_profile_or_link() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("workspace");
        let outside = dir.path().join("other");
        fs::create_dir(&root).unwrap();
        fs::create_dir(&outside).unwrap();
        fs::write(root.join("oh-package.json5"), "{name:'inside'}").unwrap();
        fs::write(outside.join("oh-package.json5"), "{name:'outside'}").unwrap();
        fs::write(
            root.join("build-profile.json5"),
            "{modules:[{name:'outside',srcPath:'../other'}]}",
        )
        .unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, root.join("external")).unwrap();
        let modules = list_ohpm_modules(&root).unwrap();
        assert_eq!(modules.len(), 1);
        assert_eq!(modules[0].module_name, "inside");
    }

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
    fn parses_ohpm_category_tree_and_preferred_package_feed() {
        let tech_map = r#"{
            "code": 200,
            "data": {
                "categories": [
                    {
                        "categoryName": "AI",
                        "categoryNameEn": "AI",
                        "packageList": [{"packageName": "@demo/ai"}],
                        "childCategories": [
                            {
                                "categoryName": "模型",
                                "categoryNameEn": "Model",
                                "packageList": [{"packageName": "@demo/model"}, {"packageName": "@demo/model"}],
                                "childCategories": []
                            }
                        ]
                    },
                    {
                        "categoryName": "UI",
                        "packageList": [],
                        "childCategories": []
                    }
                ]
            }
        }"#;
        let categories = parse_ohpm_tech_map(tech_map).unwrap();
        assert_eq!(categories.len(), 1);
        assert_eq!(categories[0].name, "AI");
        assert_eq!(categories[0].packages, ["@demo/ai"]);
        assert_eq!(categories[0].children.len(), 1);
        assert_eq!(categories[0].children[0].name_en.as_deref(), Some("Model"));
        assert_eq!(categories[0].children[0].packages, ["@demo/model"]);

        let ide_page = r#"{
            "code": 200,
            "data": {
                "ohpmIdePkgCategories": [
                    {
                        "packageName": "@demo/ai",
                        "version": "1.2.0",
                        "authorName": "Demo",
                        "score": 42,
                        "license": "MIT",
                        "downLoadCount60days": 120,
                        "description": "AI helpers",
                        "keywords": "[agent, \"arkts\", ai]"
                    },
                    {
                        "packageName": "@demo/ai",
                        "version": "9.9.9",
                        "description": "duplicate is ignored"
                    }
                ]
            }
        }"#;
        let packages = parse_ohpm_ide_page(ide_page).unwrap();
        assert_eq!(packages.len(), 1);
        assert_eq!(packages[0].name, "@demo/ai");
        assert_eq!(packages[0].latest_version, "1.2.0");
        assert_eq!(packages[0].author_name, "Demo");
        assert_eq!(packages[0].license, "MIT");
        assert_eq!(packages[0].keywords, ["agent", "arkts", "ai"]);
        assert_eq!(packages[0].likes, 120);
        assert_eq!(packages[0].popularity, 42);
    }

    #[test]
    fn parses_declared_repository_from_package_detail_metadata() {
        let official = r#"{
            "code": 200,
            "body": {
                "name": "@ohos/axios",
                "version": "2.2.15",
                "repository": "https://gitcode.com/CPF-ApplicationTPC/ohos_axios.git"
            }
        }"#;
        let detail = parse_package_detail_response(official).unwrap();
        assert_eq!(detail.name, "@ohos/axios");
        assert_eq!(detail.version, "2.2.15");
        assert_eq!(
            detail.repository.as_deref(),
            Some("https://gitcode.com/CPF-ApplicationTPC/ohos_axios.git")
        );

        let custom = r#"{
            "code": 200,
            "data": {
                "name": "@corp/ui-kit",
                "latestVersion": "1.3.0",
                "repository": { "type": "git", "url": " https://git.example.test/corp/ui-kit.git " }
            }
        }"#;
        let detail = parse_package_detail_response(custom).unwrap();
        assert_eq!(detail.name, "@corp/ui-kit");
        assert_eq!(detail.version, "1.3.0");
        assert_eq!(
            detail.repository.as_deref(),
            Some("https://git.example.test/corp/ui-kit.git")
        );

        let missing =
            r#"{"code":200,"body":{"name":"@ohos/plain","version":"1.0.0","repository":"  "}}"#;
        let detail = parse_package_detail_response(missing).unwrap();
        assert_eq!(detail.repository, None);
        assert!(parse_package_detail_response("not json").is_err());
    }

    #[test]
    fn parses_sorted_versions_and_localized_changelog_urls() {
        let raw = r#"{
            "code": 200,
            "body": {
                "name": "@ohos/axios",
                "version": "2.2.15",
                "repository": "https://gitcode.com/CPF-ApplicationTPC/ohos_axios.git",
                "changelogUrl": "https://cdn.example.test/generic/CHANGELOG.md",
                "changelogEnUrl": "https://cdn.example.test/en/CHANGELOG.md",
                "changelogCnUrl": "https://cdn.example.test/cn/CHANGELOG.md",
                "readmeUrl": "https://cdn.example.test/generic/README.md",
                "readmeEnUrl": "https://cdn.example.test/en/README.md",
                "readmeCnUrl": "https://cdn.example.test/cn/README.md",
                "versions": {
                    "2.2.9": 1730000000000,
                    "2.2.15": 1760000000000,
                    "2.2.13": 1750000000000
                },
                "versionsDetail": {
                    "2.2.15": { "publishTime": 1760000000000, "tags": [] },
                    "2.2.13": { "publishTime": 1750000000000, "tags": [] }
                }
            }
        }"#;
        let (detail, urls) = parse_package_detail_metadata(raw).unwrap();
        assert_eq!(detail.versions, ["2.2.15", "2.2.13", "2.2.9"]);
        assert_eq!(
            urls.changelog.select(Some("en")),
            Some("https://cdn.example.test/en/CHANGELOG.md")
        );
        assert_eq!(
            urls.changelog.select(Some("zh-CN")),
            Some("https://cdn.example.test/cn/CHANGELOG.md")
        );
        assert_eq!(
            urls.changelog.select(Some("ru")),
            Some("https://cdn.example.test/en/CHANGELOG.md")
        );
        assert_eq!(
            urls.readme.select(Some("en")),
            Some("https://cdn.example.test/en/README.md")
        );
        assert_eq!(
            urls.readme.select(Some("zh-CN")),
            Some("https://cdn.example.test/cn/README.md")
        );
        assert_eq!(
            urls.readme.select(Some("ru")),
            Some("https://cdn.example.test/en/README.md")
        );

        let custom = r#"{
            "code": 200,
            "data": {
                "name": "@corp/ui-kit",
                "latestVersion": "1.3.0",
                "changelogUrl": "https://cdn.example.test/kit.md",
                "versions": ["1.0.0", "1.2.0", "1.3.0"]
            }
        }"#;
        let (detail, urls) = parse_package_detail_metadata(custom).unwrap();
        assert_eq!(detail.versions, ["1.3.0", "1.2.0", "1.0.0"]);
        assert_eq!(
            urls.changelog.select(None),
            Some("https://cdn.example.test/kit.md")
        );
        assert_eq!(
            urls.changelog.select(Some("zh-TW")),
            Some("https://cdn.example.test/kit.md")
        );
        assert_eq!(urls.readme.select(Some("en")), None);

        let (detail, urls) = parse_package_detail_metadata(
            r#"{"code":200,"body":{"name":"@ohos/plain","version":"1.0.0"}}"#,
        )
        .unwrap();
        assert_eq!(detail.versions, ["1.0.0"]);
        assert_eq!(urls.changelog.select(Some("en")), None);
        assert_eq!(urls.readme.select(Some("en")), None);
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
