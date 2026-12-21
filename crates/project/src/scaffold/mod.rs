//! Incremental Stage-model scaffolding for existing workspaces.
pub(crate) mod hvigor;
pub(crate) mod plan;
mod stage;
mod templates;
mod widget;
use stage::extension;
pub(super) use stage::{add_insight_intent, add_startup_task, add_worker};
pub(crate) use templates::ui_ability;
pub(crate) use widget::add_widget;

use crate::scanner;
use open_deveco_core::{
    AbilityKind, CoreError, CoreResult, ModuleKind, ModuleTemplate, NewAbilityConfig,
    NewModuleConfig, NewPageConfig, PageKind, ScaffoldResult,
};
use plan::Plan;
use serde_json::{Value, json};
use std::path::{Component, Path, PathBuf};

fn invalid(msg: impl Into<String>) -> CoreError {
    CoreError::InvalidInput(msg.into())
}

fn identifier(name: &str) -> CoreResult<()> {
    if !name.starts_with(|c: char| c.is_ascii_alphabetic())
        || !name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
        || matches!(
            name,
            "default"
                | "class"
                | "struct"
                | "import"
                | "export"
                | "function"
                | "new"
                | "return"
                | "var"
                | "let"
                | "const"
                | "this"
                | "extends"
                | "enum"
                | "interface"
                | "static"
                | "super"
                | "null"
                | "true"
                | "false"
                | "UIAbility"
                | "FormExtensionAbility"
                | "Component"
                | "Entry"
        )
    {
        return Err(invalid(format!("Invalid identifier: {name}")));
    }
    Ok(())
}

fn relative(dir: &Path) -> CoreResult<String> {
    let mut parts = vec![];
    for component in dir.components() {
        let Component::Normal(name) = component else {
            return Err(invalid("Expected a relative directory"));
        };
        let name = name
            .to_str()
            .filter(|s| {
                !s.starts_with('.')
                    && !s.contains(['\\', ':', '\n', '\r', '\'', '"'])
                    && s.trim() == *s
            })
            .ok_or_else(|| invalid("Invalid directory"))?;
        parts.push(name);
    }
    Ok(parts.join("/"))
}

fn list<'a>(doc: &'a mut Value, key: &str) -> CoreResult<&'a mut Vec<Value>> {
    doc.as_object_mut()
        .ok_or_else(|| invalid("Expected an object"))?
        .entry(key)
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .ok_or_else(|| invalid(format!("Expected array: {key}")))
}

fn source(module: &Path, dir: &Path, name: &str) -> CoreResult<(PathBuf, String)> {
    identifier(name)?;
    let route = relative(&dir.join(name))?;
    Ok((module.join(format!("src/main/ets/{route}.ets")), route))
}

fn register_page(plan: &mut Plan, module: &Path, route: &str, profile: &str) -> CoreResult<()> {
    let name = profile
        .strip_prefix("$profile:")
        .filter(|s| !s.is_empty() && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_'))
        .ok_or_else(|| invalid("Invalid module.pages resource"))?;
    plan.edit(
        module.join(format!("src/main/resources/base/profile/{name}.json")),
        Some(json!({})),
        |doc| {
            let pages = list(doc, "src")?;
            if pages.iter().any(|p| !p.is_string() || p == route) {
                return Err(invalid(format!("Duplicate or invalid route: {route}")));
            }
            pages.push(json!(route));
            Ok(())
        },
    )
}

fn manifest(doc: &mut Value) -> CoreResult<&mut serde_json::Map<String, Value>> {
    doc.get_mut("module")
        .and_then(Value::as_object_mut)
        .ok_or_else(|| invalid("Expected module in module.json5"))
}

pub(super) fn add_page(root: &Path, c: &NewPageConfig) -> CoreResult<ScaffoldResult> {
    let project = scanner::detect_project(root)?;
    let m = project
        .modules
        .iter()
        .find(|m| m.name == c.module)
        .ok_or_else(|| invalid("Unknown module"))?;
    let mut plan = Plan::new(&project.root);
    let (file, route) = source(&m.root, &c.directory, &c.name)?;
    plan.create(file.clone(), templates::page(&c.name, c.kind))?;
    if c.kind == PageKind::Page {
        let mut profile = String::new();
        plan.edit(m.root.join("src/main/module.json5"), None, |doc| {
            profile = manifest(doc)?
                .entry("pages")
                .or_insert_with(|| json!("$profile:main_pages"))
                .as_str()
                .ok_or_else(|| invalid("Expected module.pages resource"))?
                .to_owned();
            Ok(())
        })?;
        register_page(&mut plan, &m.root, &route, &profile)?;
    }
    plan.commit(file)
}

fn ability(
    plan: &mut Plan,
    module: &Path,
    c: &NewAbilityConfig,
    route: &str,
) -> CoreResult<(PathBuf, Value)> {
    let name = &c.name;
    let (file, path) = source(module, &c.directory, name)?;
    let mut entry =
        json!({"name":name,"srcEntry":format!("./ets/{path}.ets"),"exported":c.exported});
    match c.kind {
        AbilityKind::Ui => {
            let asset = format!("{}_start", name.to_ascii_lowercase());
            entry["startWindowIcon"] = json!(format!("$media:{asset}"));
            entry["startWindowBackground"] = json!(format!("$color:{asset}"));
            plan.create(
                module.join(format!("src/main/resources/base/media/{asset}.svg")),
                include_str!("../../../../assets/app-icon.svg"),
            )?;
            plan.json(
                module.join(format!("src/main/resources/base/element/{asset}.json")),
                json!({"color":[{"name":asset,"value":"#FFFFFF"}]}),
            )?;
            plan.create(file.clone(), ui_ability(name, route))?;
        }
        AbilityKind::Extension(kind) => {
            let body = extension(plan, module, kind, name, &mut entry)?;
            plan.create(file.clone(), body)?;
        }
        AbilityKind::Form => {
            plan.create(file.clone(), templates::form(name))?;
            let card = format!("{name}Card");
            let src = format!("./ets/widget/pages/{card}.ets");
            plan.create(
                module.join("src/main").join(&src),
                templates::page(&card, PageKind::Page),
            )?;
            let config = if name == "EntryFormAbility" {
                "form_config".to_owned()
            } else {
                format!("form_config_{}", name.to_ascii_lowercase())
            };
            plan.json(module.join(format!("src/main/resources/base/profile/{config}.json")),json!({
                "forms":[{"name":card,"src":src,"uiSyntax":"arkts","isDefault":true,
                "colorMode":"auto","updateEnabled":false,"defaultDimension":"2*2","supportDimensions":["2*2","2*4"]}]
            }))?;
            entry["type"] = json!("form");
            entry["metadata"] =
                json!([{"name":"ohos.extension.form","resource":format!("$profile:{config}")}]);
        }
    }
    Ok((file, entry))
}

pub(super) fn add_ability(root: &Path, c: &NewAbilityConfig) -> CoreResult<ScaffoldResult> {
    let project = scanner::detect_project(root)?;
    let m = project
        .modules
        .iter()
        .find(|m| m.name == c.module)
        .ok_or_else(|| invalid("Unknown module"))?;
    if !matches!(m.kind, ModuleKind::Entry | ModuleKind::Feature) {
        return Err(invalid("Abilities require an entry or feature module"));
    }
    let mut plan = Plan::new(&project.root);
    let route = format!("pages/{}Page", c.name);
    let (file, entry) = ability(&mut plan, &m.root, c, &route)?;
    let mut profile = None;
    plan.edit(m.root.join("src/main/module.json5"), None, |doc| {
        let fields = manifest(doc)?;
        for key in ["abilities", "extensionAbilities"] {
            if let Some(items) = fields.get(key) {
                for item in items
                    .as_array()
                    .ok_or_else(|| invalid(format!("Expected array: {key}")))?
                {
                    if item["name"] == c.name
                        || item["srcEntry"] == entry["srcEntry"]
                        || (entry["type"] == "backup" && item["type"] == "backup")
                        || (entry["uri"].is_string() && item["uri"] == entry["uri"])
                    {
                        return Err(invalid(format!("Ability already exists: {}", c.name)));
                    }
                }
            }
        }
        let key = match c.kind {
            AbilityKind::Ui => {
                profile = Some(
                    fields
                        .entry("pages")
                        .or_insert_with(|| json!("$profile:main_pages"))
                        .as_str()
                        .ok_or_else(|| invalid("Expected module.pages resource"))?
                        .to_owned(),
                );
                "abilities"
            }
            AbilityKind::Form | AbilityKind::Extension(_) => "extensionAbilities",
        };
        list(&mut doc["module"], key)?.push(entry);
        Ok(())
    })?;
    if let Some(profile) = profile {
        plan.create(
            m.root.join(format!("src/main/ets/{route}.ets")),
            templates::page(&format!("{}Page", c.name), PageKind::Page),
        )?;
        register_page(&mut plan, &m.root, &route, &profile)?;
    }
    plan.commit(file)
}

pub(super) fn add_module(root: &Path, c: &NewModuleConfig) -> CoreResult<ScaffoldResult> {
    use ModuleTemplate::*;
    let project = scanner::detect_project(root)?;
    let name = &c.name;
    identifier(name)?;
    let rel = relative(&c.directory.join(name))?;
    let module = project.root.join(&rel);
    if project
        .modules
        .iter()
        .any(|m| m.name.eq_ignore_ascii_case(name) || m.root == module)
    {
        return Err(invalid(format!("Module already registered: {name}")));
    }
    if matches!(c.target.as_str(), "" | "ohosTest")
        || !c
            .target
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        || c.products
            .iter()
            .any(|n| !project.products.iter().any(|p| p.name == *n))
        || c.device_types.is_empty()
        || c.device_types.iter().any(|d| d.trim().is_empty())
    {
        return Err(invalid("Invalid module target, products or devices"));
    }
    let mut plan = Plan::new(&project.root);
    plan.ensure_new(&module)?;
    let (kind, tasks) = match c.template {
        EmptyAbility => ("entry", "hapTasks"),
        FeatureAbility | ArkUiWidget => ("feature", "hapTasks"),
        StaticLibrary | NativeCpp => ("har", "harTasks"),
        SharedLibrary => ("shared", "hspTasks"),
    };
    let library = matches!(kind, "har" | "shared");
    plan.edit(project.root.join("build-profile.json5"), None, |doc| {
        scanner::validate_build_profile(doc)?;
        let mut target = json!({"name":c.target});
        // Detection synthesizes "default" for projects without a product list.
        // Only link a target to products explicitly declared in this profile.
        if doc["app"]["products"]
            .as_array()
            .is_some_and(|items| !items.is_empty())
        {
            if c.products.is_empty() {
                return Err(invalid("Select at least one product for this module"));
            }
            target["applyToProducts"] = json!(c.products);
        }
        list(doc, "modules")?
            .push(json!({"name":name,"srcPath":format!("./{rel}"),"targets":[target]}));
        Ok(())
    })?;
    let mut version = hvigor::MODEL_VERSION.to_owned();
    plan.edit(
        project.root.join("oh-package.json5"),
        Some(json!({"modelVersion": hvigor::MODEL_VERSION})),
        |pkg| {
            if let Some(model) = pkg["modelVersion"].as_str() {
                version = model.to_owned();
            }
            for section in [
                "dependencies",
                "devDependencies",
                "dynamicDependencies",
                "overrides",
            ] {
                if pkg[section].get(name).is_some() {
                    return Err(invalid(format!("Package name already used: {name}")));
                }
            }
            // OHPM resolves @module via the profile. HAPs are resolution overrides
            // only, so registering an application never installs it as a library.
            let key = if library { "dependencies" } else { "overrides" };
            pkg.as_object_mut()
                .unwrap()
                .entry(key)
                .or_insert_with(|| json!({}))
                .as_object_mut()
                .ok_or_else(|| invalid(format!("Expected object: {key}")))?
                .insert(name.clone(), json!(format!("@module:{name}")));
            Ok(())
        },
    )?;
    // Older projects may use the JavaScript entry or a top-level config.
    // Leave custom scripts and existing ignore rules untouched.
    for (path, text) in hvigor::root_files(&version) {
        if (path == "hvigorfile.ts" && project.root.join("hvigorfile.js").is_file())
            || (path == "hvigor/hvigor-config.json5"
                && project.root.join("hvigor-config.json5").is_file())
        {
            continue;
        }
        let file = project.root.join(path);
        if !file.is_file() {
            plan.create(file, text)?;
        }
    }
    plan.create(module.join(".gitignore"), hvigor::MODULE_IGNORE)?;
    plan.create(module.join("hvigorfile.ts"), hvigor::script(tasks))?;
    for (path, text) in hvigor::stage_tests(name, &c.device_types) {
        plan.create(module.join(path), text)?;
    }
    let mut profile = hvigor::profile("stageMode", &c.target, json!({}));
    let mut pkg = json!({"name":name,"version":"1.0.0","main":"","dependencies":{}});
    let mut manifest = json!({"name":name,"type":kind,"deviceTypes":c.device_types});
    let file = if library {
        if kind == "shared" {
            manifest["deliveryWithInstall"] = json!(true);
        }
        let description = format!("{name}_description");
        manifest["description"] = json!(format!("$string:{description}"));
        plan.json(
            module.join("src/main/resources/base/element/string.json"),
            json!({"string":[{"name":description,"value":name}]}),
        )?;
        pkg["main"] = json!("Index.ets");
        let index = module.join("Index.ets");
        if c.template == NativeCpp {
            profile["buildOption"]["externalNativeOptions"] =
                json!({"path":"./src/main/cpp/CMakeLists.txt","arguments":"","cppFlags":""});
            pkg["dependencies"][format!("lib{name}.so")] =
                json!(format!("file:./src/main/cpp/types/lib{name}"));
            for (path, text) in scanner::native_sources(name) {
                plan.create(module.join(path), text)?;
            }
            plan.create(
                index.clone(),
                format!("export {{ add }} from 'lib{name}.so';\n"),
            )?;
        } else {
            plan.create(
                index.clone(),
                "export { Hello } from './src/main/ets/components/Hello';\n",
            )?;
            plan.create(
                module.join("src/main/ets/components/Hello.ets"),
                templates::page("Hello", PageKind::Component),
            )?;
        }
        index
    } else {
        manifest["deliveryWithInstall"] = json!(true);
        manifest["installationFree"] = json!(false);
        let form = c.template == ArkUiWidget;
        let config = NewAbilityConfig {
            module: name.clone(),
            name: c.ability_name.clone(),
            directory: c.ability_name.to_ascii_lowercase().into(),
            kind: if form {
                AbilityKind::Form
            } else {
                AbilityKind::Ui
            },
            exported: c.exported,
        };
        let (file, mut entry) = ability(&mut plan, &module, &config, "pages/Index")?;
        if form {
            manifest["extensionAbilities"] = json!([entry]);
        } else {
            if c.template == EmptyAbility && c.exported {
                entry["skills"] = json!([{"entities":["entity.system.home"],"actions":["ohos.want.action.home"]}]);
            }
            manifest["mainElement"] = json!(c.ability_name);
            manifest["abilities"] = json!([entry]);
            manifest["pages"] = json!("$profile:main_pages");
            plan.create(
                module.join("src/main/ets/pages/Index.ets"),
                templates::page("Index", PageKind::Page),
            )?;
            register_page(&mut plan, &module, "pages/Index", "$profile:main_pages")?;
        }
        file
    };
    plan.json(
        module.join("src/main/module.json5"),
        json!({"module":manifest}),
    )?;
    plan.json(module.join("oh-package.json5"), pkg)?;
    plan.json(module.join("build-profile.json5"), profile)?;
    plan.commit(file)
}

#[cfg(test)]
mod tests;
