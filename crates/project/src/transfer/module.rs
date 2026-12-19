use super::*;
use serde_json::json;
use std::path::Component;

pub(super) const METADATA: &str = ".open-deveco-module.json";
const STAGE: &str = "src/main/module.json5";
const FA: &str = "src/main/config.json";
const PROFILE: &str = "build-profile.json5";

fn validate_name(name: &str) -> CoreResult<()> {
    archive::safe(name)?;
    if name.len() > 128
        || !name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        || !name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
        || matches!(
            name.to_ascii_lowercase().as_str(),
            "appscope" | "oh_modules" | "node_modules" | "build" | "hvigor"
        )
    {
        return Err(invalid(format!("Invalid module name: {name}")));
    }
    Ok(())
}

pub(super) fn export(plan: &mut Plan, name: &str, destination: &Path) -> CoreResult<()> {
    let m = plan
        .project
        .modules
        .iter()
        .find(|m| m.name == name)
        .ok_or_else(|| invalid("Unknown module"))?;
    let path = m.root.clone();
    let min = plan
        .project
        .products
        .iter()
        .filter(|p| m.targets.iter().any(|t| t.applies_to(&p.name)))
        .filter_map(|p| {
            p.compatible_sdk_version
                .as_deref()
                .and_then(scanner::parse_sdk_api)
        })
        .min();
    let model = if path.join(STAGE).is_file() {
        "Stage"
    } else if path.join(FA).is_file() {
        "FA"
    } else {
        return Err(invalid("Missing module descriptor"));
    };
    let marker = json!({"version":1,"name":name,"model":model,"compatibleSdkVersion":min});
    plan.export(&path, destination, Some(marker))
}

fn api(v: &Value) -> CoreResult<Option<u32>> {
    if v.is_null() {
        return Ok(None);
    }
    let text = v
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| v.to_string());
    scanner::parse_sdk_api(&text)
        .map(Some)
        .ok_or_else(|| invalid(format!("Invalid compatible SDK: {text}")))
}

fn dependencies(plan: &mut Plan, files: &mut Files, name: &str, old: &str) -> CoreResult<()> {
    let Some(data) = files.get("oh-package.json5") else {
        return Ok(());
    };
    let mut pkg = parse(data)?;
    for key in [
        "dependencies",
        "devDependencies",
        "dynamicDependencies",
        "peerDependencies",
    ] {
        let Some(values) = pkg.get(key) else { continue };
        for (id, spec) in values.as_object().ok_or_else(|| invalid(key))? {
            let value = spec
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| invalid(format!("Invalid dependency {id}")))?;
            plan.review.install_dependencies = true;
            if let Some(local) = value
                .strip_prefix("file:")
                .or_else(|| value.strip_prefix("link:"))
                .or_else(|| value.starts_with('.').then_some(value))
            {
                let path = Path::new(local);
                let mut parts = path.components();
                let found = match parts.next() {
                    Some(Component::ParentDir) => {
                        let relative = parts.as_path();
                        archive::safe(
                            &relative
                                .to_string_lossy()
                                .replace(std::path::MAIN_SEPARATOR, "/"),
                        )?;
                        let target = plan.root.join(relative);
                        plan.project.modules.iter().any(|m| m.root == target)
                    }
                    Some(Component::Normal(_) | Component::CurDir) => {
                        let local = local.trim_start_matches("./");
                        archive::safe(local)?;
                        files.contains_key(local)
                            || files.contains_key(&format!("{local}/oh-package.json5"))
                    }
                    _ => false,
                };
                if !found {
                    return Err(invalid(format!(
                        "Unresolved local dependency {id}: {local}"
                    )));
                }
            }
        }
    }
    if name != old && pkg["name"] == old {
        pkg["name"] = json!(name);
        let next = patch(data, &pkg)?;
        files.insert("oh-package.json5".into(), next);
    }
    Ok(())
}

pub(super) fn import(
    plan: &mut Plan,
    source: &Path,
    rename: &str,
    original: Vec<u8>,
) -> CoreResult<()> {
    let mut files = plan.package(source, &[STAGE, FA])?;
    let stage = files.contains_key(STAGE);
    if stage == files.contains_key(FA) {
        return Err(invalid("Expected exactly one Stage or FA descriptor"));
    }
    let descriptor = if stage { STAGE } else { FA };
    let bytes = files.get(descriptor).unwrap();
    let mut doc = parse(bytes)?;
    let pointer = if stage {
        "/module/name"
    } else {
        "/module/distro/moduleName"
    };
    let old = doc
        .pointer(pointer)
        .and_then(Value::as_str)
        .filter(|n| !n.is_empty())
        .ok_or_else(|| invalid("Missing module name"))?
        .to_owned();
    let name = if rename.is_empty() { &old } else { rename };
    validate_name(name)?;
    if doc
        .pointer(if stage {
            "/module/type"
        } else {
            "/module/distro/moduleType"
        })
        .and_then(Value::as_str)
        .is_none_or(|v| !matches!(v, "entry" | "feature" | "har" | "shared" | "hsp"))
    {
        return Err(invalid("Unsupported module type"));
    }
    let dest = plan.root.join(name);
    if dest.try_exists().map_err(io)?
        || plan
            .project
            .modules
            .iter()
            .any(|m| m.name.eq_ignore_ascii_case(name))
    {
        return Err(invalid(format!(
            "Module {name} already exists. Specify another name."
        )));
    }
    let mut profile = parse(&original)?;
    if profile["modules"]
        .as_array()
        .is_none_or(|a| a.len() != plan.project.modules.len())
    {
        return Err(invalid("Invalid module registration list"));
    }
    for local in &plan.project.modules {
        if local.root.join(if stage { FA } else { STAGE }).is_file() {
            return Err(invalid(
                "The module to import is incompatible with the current project.",
            ));
        }
    }
    if doc["module"]["extensionAbilities"]
        .as_array()
        .is_some_and(|list| list.iter().any(|x| x["type"] == "form"))
        && !files
            .keys()
            .any(|n| n.contains("/profile/") && n.ends_with(".json"))
    {
        return Err(invalid(
            "Missing widget profile. Check the associated EntryCard.",
        ));
    }
    if name != old {
        *doc.pointer_mut(pointer).unwrap() = json!(name);
        let next = patch(bytes, &doc)?;
        files.insert(descriptor.into(), next);
    }
    let local = parse(
        files
            .get(PROFILE)
            .ok_or_else(|| invalid("Missing module build-profile.json5"))?,
    )?;
    if let Some(model) = local["apiType"].as_str()
        && model != if stage { "stageMode" } else { "faMode" }
    {
        return Err(invalid("Module model does not match its build profile"));
    }
    let mut min = api(&local["compatibleSdkVersion"])?;
    if let Some(data) = files.remove(METADATA) {
        let meta = parse(&data)?;
        if meta["version"] != 1
            || meta["name"] != old
            || meta["model"] != if stage { "Stage" } else { "FA" }
        {
            return Err(invalid("Invalid module transfer manifest"));
        }
        min = min.max(api(&meta["compatibleSdkVersion"])?);
    }
    let products: Vec<_> = plan
        .project
        .products
        .iter()
        .filter(|p| {
            let level = p
                .compatible_sdk_version
                .as_deref()
                .and_then(scanner::parse_sdk_api);
            min.is_none() || level >= min
        })
        .map(|p| p.name.clone())
        .collect();
    if products.is_empty() {
        return Err(invalid(
            "Module compatibleSdkVersion exceeds every product in this project",
        ));
    }
    let mut targets = Vec::new();
    if let Some(list) = local.get("targets") {
        let mut seen = BTreeSet::new();
        for row in list
            .as_array()
            .ok_or_else(|| invalid("Invalid module targets"))?
        {
            let target = row["name"]
                .as_str()
                .filter(|s| !s.is_empty() && seen.insert(*s))
                .ok_or_else(|| invalid("Invalid or duplicate module target"))?;
            if target != "ohosTest" && target != "test" {
                targets.push(json!({"name":target,"applyToProducts":products}));
            }
        }
    }
    if targets.is_empty() {
        targets.push(json!({"name":"default","applyToProducts":products}));
    }
    dependencies(plan, &mut files, name, &old)?;
    profile["modules"]
        .as_array_mut()
        .unwrap()
        .push(json!({"name":name,"srcPath":format!("./{name}"),"targets":targets}));
    let next = patch(&original, &profile)?;
    // A directory-only resource root disappears when an archive contains
    // regular files only. The SDK resource compiler needs an input path
    // even for a static library with no resource entries.
    if stage
        && doc["module"]["type"] == "har"
        && !files.keys().any(|p| p.starts_with("src/main/resources/"))
    {
        if files.contains_key("src/main/resources") {
            return Err(invalid("Expected a resource directory"));
        }
        let resources = dest.join("src/main/resources");
        plan.empty_dirs.push(resources.clone());
        plan.review.files.push(resources);
    }
    plan.review.module_name = Some(name.to_string());
    for (file, data) in files {
        plan.create(dest.join(file), data)?;
    }
    plan.change(plan.root.join(PROFILE), Some(original), Some(next))
}
