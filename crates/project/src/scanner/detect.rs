use std::path::Path;

use open_deveco_core::path::normalize_workspace_path;
use open_deveco_core::{
    CoreError, CoreResult, ModuleInfo, ModuleKind, ModuleTargetInfo, ProductInfo, ProjectInfo,
    ProjectTemplateKind,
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
    build_mode_set: Option<Vec<BuildProfileTarget>>,
    modules: Option<Vec<BuildProfileModule>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BuildProfileApp {
    compile_sdk_version: Option<Value>,
    compatible_sdk_version: Option<Value>,
    products: Option<Vec<BuildProfileProduct>>,
    build_mode_set: Option<Vec<BuildProfileTarget>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BuildProfileProduct {
    name: Option<String>,
    signing_config: Option<String>,
    bundle_name: Option<String>,
    #[serde(rename = "runtimeOS", alias = "runtimeOs")]
    runtime_os: Option<String>,
    target_sdk_version: Option<Value>,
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
    #[serde(alias = "deviceType")]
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
    if root.join("CloudProgram/cloudconfig.json").is_file()
        || root.join("CloudProgram/cloudfunctions").is_dir()
    {
        return Some(CloudProgram);
    }
    if root.join("native/Cargo.toml").is_file() {
        return Some(RustNative);
    }
    let mut modules = parse_modules(root);
    if modules.is_empty() {
        return root
            .join("entry/src/main/ets")
            .is_dir()
            .then_some(EmptyAbility);
    }
    modules.sort_by_key(|m| m.kind != ModuleKind::Entry);
    for module in modules {
        let main = module.root.join("src/main");
        for (path, kind) in [
            ("cangjie/cjpm.toml", CangjieInterop),
            ("cpp/CMakeLists.txt", NativeCpp),
            ("resources/base/profile/form_config.json", ServiceWidget),
            ("resources/rawfile/index.html", WebAbility),
        ] {
            if main.join(path).is_file() {
                return Some(kind);
            }
        }
        if main.join("ets").is_dir() || main.join("config.json").is_file() {
            return Some(EmptyAbility);
        }
    }
    None
}

fn arkui_x(root: &Path) -> Option<open_deveco_core::ArkUiXInfo> {
    let local_dir = |path: &Path| {
        path.symlink_metadata()
            .is_ok_and(|m| m.is_dir())
            .then(|| path.to_owned())
    };
    let bridge = local_dir(&root.join(".arkui-x"));
    let config = bridge
        .iter()
        .map(|p| p.as_path())
        .chain(std::iter::once(root))
        .map(|dir| dir.join("arkui-x-config.json5"))
        .find(|p| p.symlink_metadata().is_ok_and(|m| m.is_file()));
    if bridge.is_none() && config.is_none() {
        return None;
    }
    Some(open_deveco_core::ArkUiXInfo {
        android: bridge.as_ref().and_then(|p| local_dir(&p.join("android"))),
        ios: bridge.as_ref().and_then(|p| local_dir(&p.join("ios"))),
        bridge,
        config,
    })
}

/// 识别并解析本地鸿蒙 / OpenHarmony 工程配置。
pub fn detect_project(workspace_root: &Path) -> CoreResult<ProjectInfo> {
    if !workspace_root.exists() || !workspace_root.is_dir() {
        return Err(CoreError::InvalidInput(format!(
            "project directory does not exist: {}",
            workspace_root.display()
        )));
    }

    let root = normalize_workspace_path(workspace_root);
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
    let mut products: Vec<ProductInfo> = Vec::new();
    for product in app.and_then(|a| a.products.as_deref()).unwrap_or_default() {
        if let Some(name) = product.name.as_ref().filter(|n| !n.trim().is_empty())
            && !products.iter().any(|p| p.name == *name)
        {
            products.push(ProductInfo {
                name: name.clone(),
                signing_config: product.signing_config.clone(),
                bundle_name: product.bundle_name.clone(),
                runtime_os: product.runtime_os.clone(),
                target_sdk_version: product
                    .target_sdk_version
                    .as_ref()
                    .and_then(json_value_as_string),
                compile_sdk_version: product
                    .compile_sdk_version
                    .as_ref()
                    .or_else(|| app?.compile_sdk_version.as_ref())
                    .and_then(json_value_as_string),
                compatible_sdk_version: product
                    .compatible_sdk_version
                    .as_ref()
                    .or_else(|| app?.compatible_sdk_version.as_ref())
                    .and_then(json_value_as_string),
            });
        }
    }
    if products.is_empty() {
        products.push(ProductInfo {
            name: "default".into(),
            compile_sdk_version: app
                .and_then(|a| a.compile_sdk_version.as_ref())
                .and_then(json_value_as_string),
            compatible_sdk_version: app
                .and_then(|a| a.compatible_sdk_version.as_ref())
                .and_then(json_value_as_string),
            ..Default::default()
        });
    }
    let mut build_modes = vec!["debug".to_owned(), "release".to_owned()];
    for mode in app
        .and_then(|a| a.build_mode_set.as_deref())
        .unwrap_or_default()
        .iter()
        .chain(
            profile
                .as_ref()
                .and_then(|p| p.build_mode_set.as_deref())
                .unwrap_or_default(),
        )
    {
        if !build_modes.contains(&mode.name) {
            build_modes.push(mode.name.clone());
        }
    }
    let modules = profile
        .map(|p| modules_from_profile(&root, p))
        .unwrap_or_default();
    Ok(ProjectInfo {
        arkui_x: arkui_x(&root),
        products,
        build_modes,
        name: package_name.unwrap_or(folder_name),
        root,
        bundle_name,
        modules,
    })
}

pub(crate) fn validate_build_profile(doc: &Value) -> CoreResult<()> {
    serde_json::from_value::<BuildProfileJson5>(doc.clone())
        .map(|_| ())
        .map_err(|e| CoreError::InvalidInput(format!("Invalid build-profile.json5: {e}")))
}

pub(super) fn parse_modules(root: &Path) -> Vec<ModuleInfo> {
    let Some(profile) = parse_json5::<BuildProfileJson5>(&root.join("build-profile.json5")) else {
        return Vec::new();
    };
    modules_from_profile(root, profile)
}

fn modules_from_profile(root: &Path, profile: BuildProfileJson5) -> Vec<ModuleInfo> {
    let Some(mods) = profile.modules else {
        return Vec::new();
    };

    mods.into_iter()
        .map(|m| {
            let rel = m.src_path.unwrap_or_else(|| format!("./{}", m.name));
            let module_root = root.join(rel.strip_prefix("./").unwrap_or(&rel));
            let local = parse_json5::<ModuleProfile>(&module_root.join("build-profile.json5"));
            let mut targets: Vec<ModuleTargetInfo> = Vec::new();
            for target in m
                .targets
                .into_iter()
                .flatten()
                .chain(local.and_then(|p| p.targets).into_iter().flatten())
            {
                if let Some(existing) = targets.iter_mut().find(|t| t.name == target.name) {
                    for product in target.apply_to_products {
                        if !existing.apply_to_products.contains(&product) {
                            existing.apply_to_products.push(product);
                        }
                    }
                } else {
                    targets.push(ModuleTargetInfo {
                        name: target.name,
                        apply_to_products: target.apply_to_products,
                    });
                }
            }
            if targets.is_empty() {
                targets.push(ModuleTargetInfo {
                    name: "default".into(),
                    apply_to_products: vec![],
                });
            }
            let (kind, device_types, abilities) = parse_module_metadata(&module_root);
            ModuleInfo {
                name: m.name,
                kind,
                root: module_root,
                targets,
                abilities,
                device_types,
            }
        })
        .collect()
}

fn parse_module_metadata(module_root: &Path) -> (ModuleKind, Vec<String>, Vec<String>) {
    let inner =
        parse_json5::<ModuleJson5>(&module_root.join("src").join("main").join("module.json5"))
            .or_else(|| parse_json5::<ModuleJson5>(&module_root.join("src/main/config.json")))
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
