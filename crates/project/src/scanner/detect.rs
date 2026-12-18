use std::fs;
use std::path::Path;

use open_deveco_core::{
    CoreError, CoreResult, ModuleInfo, ModuleKind, ProjectInfo, ProjectTemplateKind,
};
use serde::Deserialize;
use serde_json::Value;

use super::parse_json5;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AppScopeJson5 {
    app: Option<AppScopeInner>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AppScopeInner {
    bundle_name: Option<String>,
    bundle_type: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct OhPackageJson5 {
    name: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BuildProfileJson5 {
    app: Option<BuildProfileApp>,
    modules: Option<Vec<BuildProfileModule>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BuildProfileApp {
    products: Option<Vec<BuildProfileProduct>>,
    build_mode_set: Option<Vec<BuildProfileTarget>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BuildProfileProduct {
    name: Option<String>,
    compile_sdk_version: Option<Value>,
    compatible_sdk_version: Option<Value>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BuildProfileModule {
    name: String,
    src_path: Option<String>,
    targets: Option<Vec<BuildProfileTarget>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BuildProfileTarget {
    name: String,
    #[serde(default)]
    apply_to_products: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct ModuleProfile {
    targets: Option<Vec<BuildProfileTarget>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ModuleJson5 {
    module: Option<ModuleJson5Inner>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ModuleJson5Inner {
    #[serde(rename = "type")]
    kind: Option<String>,
    device_types: Option<Vec<String>>,
    abilities: Option<Vec<ModuleAbility>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ModuleAbility {
    name: String,
}

/// Only inspect the markers used by the bundled templates. A missing or
/// unrecognized directory keeps the generic folder badge.
pub(crate) fn project_template_hint(root: &Path) -> Option<ProjectTemplateKind> {
    use ProjectTemplateKind::*;
    if parse_json5::<AppScopeJson5>(&root.join("AppScope/app.json5"))
        .and_then(|scope| scope.app?.bundle_type)
        .as_deref()
        == Some("atomicService")
    {
        return Some(AtomicService);
    }
    for (path, kind) in [
        ("native/Cargo.toml", RustNative),
        ("entry/src/main/cangjie/cjpm.toml", CangjieInterop),
        ("entry/src/main/cpp/CMakeLists.txt", NativeCpp),
    ] {
        if root.join(path).is_file() {
            return Some(kind);
        }
    }
    root.join("entry/src/main/ets")
        .is_dir()
        .then_some(EmptyAbility)
}

/// 识别并解析本地鸿蒙 / OpenHarmony 工程配置。
pub fn detect_project(workspace_root: &Path) -> CoreResult<ProjectInfo> {
    if !workspace_root.exists() || !workspace_root.is_dir() {
        return Err(CoreError::InvalidInput(format!(
            "project directory does not exist: {}",
            workspace_root.display()
        )));
    }

    let root = fs::canonicalize(workspace_root).unwrap_or_else(|_| workspace_root.to_path_buf());
    let folder_name = root
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty())
        .unwrap_or("unnamed-ohos-project")
        .to_owned();

    let package_name = parse_json5::<OhPackageJson5>(&root.join("oh-package.json5"))
        .and_then(|pkg| pkg.name)
        .filter(|n| !n.trim().is_empty());

    let bundle_name = parse_json5::<AppScopeJson5>(&root.join("AppScope").join("app.json5"))
        .and_then(|scope| scope.app)
        .and_then(|app| app.bundle_name);

    let profile = parse_json5::<BuildProfileJson5>(&root.join("build-profile.json5"));
    let app = profile.as_ref().and_then(|p| p.app.as_ref());
    let mut products = Vec::new();
    for name in app
        .and_then(|a| a.products.as_deref())
        .unwrap_or_default()
        .iter()
        .filter_map(|p| p.name.as_ref())
    {
        if !products.contains(name) {
            products.push(name.clone());
        }
    }
    if products.is_empty() {
        products.push("default".into());
    }
    let mut build_modes = vec!["debug".to_owned(), "release".to_owned()];
    for mode in app
        .and_then(|a| a.build_mode_set.as_deref())
        .unwrap_or_default()
    {
        if !build_modes.contains(&mode.name) {
            build_modes.push(mode.name.clone());
        }
    }
    let modules = profile
        .map(|p| modules_from_profile(&root, p))
        .unwrap_or_default();
    Ok(ProjectInfo {
        products,
        build_modes,
        name: package_name.unwrap_or(folder_name),
        root,
        bundle_name,
        modules,
    })
}

pub(super) fn parse_modules(root: &Path) -> Vec<ModuleInfo> {
    let Some(profile) = parse_json5::<BuildProfileJson5>(&root.join("build-profile.json5")) else {
        return Vec::new();
    };
    modules_from_profile(root, profile)
}

fn modules_from_profile(root: &Path, profile: BuildProfileJson5) -> Vec<ModuleInfo> {
    let (compile_sdk_version, compatible_sdk_version) = profile
        .app
        .and_then(|app| app.products)
        .and_then(|products| products.into_iter().next())
        .map(|p| {
            (
                p.compile_sdk_version
                    .as_ref()
                    .and_then(json_value_as_string),
                p.compatible_sdk_version
                    .as_ref()
                    .and_then(json_value_as_string),
            )
        })
        .unwrap_or((None, None));

    let Some(mods) = profile.modules else {
        return Vec::new();
    };

    mods.into_iter()
        .map(|m| {
            let rel = m.src_path.unwrap_or_else(|| format!("./{}", m.name));
            let module_root = root.join(rel.strip_prefix("./").unwrap_or(&rel));
            let local = parse_json5::<ModuleProfile>(&module_root.join("build-profile.json5"));
            let mut targets = Vec::new();
            let mut target_products = std::collections::BTreeMap::new();
            for target in m
                .targets
                .into_iter()
                .flatten()
                .chain(local.and_then(|p| p.targets).into_iter().flatten())
            {
                if !targets.contains(&target.name) {
                    targets.push(target.name.clone());
                }
                if !target.apply_to_products.is_empty() {
                    target_products
                        .entry(target.name)
                        .or_insert(target.apply_to_products);
                }
            }
            if targets.is_empty() {
                targets.push("default".to_owned());
            }
            let (kind, device_types, abilities) = parse_module_metadata(&module_root);
            ModuleInfo {
                name: m.name,
                kind,
                root: module_root,
                targets,
                target_products,
                abilities,
                device_types,
                compile_sdk_version: compile_sdk_version.clone(),
                compatible_sdk_version: compatible_sdk_version.clone(),
            }
        })
        .collect()
}

fn parse_module_metadata(module_root: &Path) -> (ModuleKind, Vec<String>, Vec<String>) {
    let inner =
        parse_json5::<ModuleJson5>(&module_root.join("src").join("main").join("module.json5"))
            .and_then(|m| m.module);
    let Some(inner) = inner else {
        return (ModuleKind::Entry, Vec::new(), Vec::new());
    };
    let kind = match inner.kind.as_deref() {
        Some("feature") => ModuleKind::Feature,
        Some("har") => ModuleKind::Har,
        Some("hsp" | "shared") => ModuleKind::Hsp,
        _ => ModuleKind::Entry,
    };
    let device_types = inner.device_types.unwrap_or_default();
    let abilities = inner
        .abilities
        .unwrap_or_default()
        .into_iter()
        .map(|a| a.name)
        .collect();
    (kind, device_types, abilities)
}

fn json_value_as_string(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}
