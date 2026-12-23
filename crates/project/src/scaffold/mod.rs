//! Incremental Stage-model scaffolding for existing workspaces.
pub(crate) mod hvigor;
pub(crate) mod plan;
mod stage;
mod templates;
mod widget;
use stage::extension;
pub(super) use stage::{add_insight_intent, add_startup_task, add_worker};
pub(crate) use templates::ui_ability;
pub(crate) use widget::{add_widget, add_widget_with_task};

use crate::scanner;
use open_deveco_core::{
    AbilityKind, CoreError, CoreResult, ExtensionAbilityTemplateKind as Extension, KitTemplateKind,
    ModuleKind, ModuleTemplate, NewAbilityConfig, NewKitConfig, NewModuleConfig, NewNapiConfig,
    NewPageConfig, PageKind, ScaffoldResult, TaskContext,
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
                | "AbilityStage"
                | "NavDestination"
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
            let name = route.rsplit('/').next();
            if pages
                .iter()
                .any(|p| !p.is_string() || p.as_str().and_then(|s| s.rsplit('/').next()) == name)
            {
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

pub(super) fn create_resource_file(root: &Path, path: &Path, content: &str) -> CoreResult<()> {
    let info = scanner::detect_project(root)?;
    let target = info.root.join(relative(path)?);
    let mut bases = std::iter::once(info.root.join("AppScope/resources")).chain(
        info.modules
            .iter()
            .map(|m| m.root.join("src/main/resources")),
    );
    let valid = bases.any(|base| {
        target.strip_prefix(base).is_ok_and(|relative| {
            relative.components().count() == 3
                && relative
                    .iter()
                    .next()
                    .and_then(|q| q.to_str())
                    .is_some_and(scanner::resource_edit::valid_qualifier)
                && relative
                    .parent()
                    .and_then(Path::file_name)
                    .is_some_and(|dir| dir == "element" || dir == "profile")
                && relative.extension().is_some_and(|ext| ext == "json")
        })
    });
    if !valid
        || content.len() > 1024 * 1024
        || !serde_json::from_str::<Value>(content).is_ok_and(|v| v.is_object())
    {
        return Err(invalid("Invalid resource descriptor"));
    }
    let mut plan = Plan::new(&info.root);
    plan.create(target.clone(), content)?;
    plan.commit(target).map(|_| ())
}

pub(super) fn add_page(root: &Path, c: &NewPageConfig) -> CoreResult<ScaffoldResult> {
    add_page_with_task(root, c, None)
}

pub(super) fn add_page_with_task(
    root: &Path,
    c: &NewPageConfig,
    task: Option<&TaskContext>,
) -> CoreResult<ScaffoldResult> {
    let project = scanner::detect_project(root)?;
    let m = project
        .modules
        .iter()
        .find(|m| m.name == c.module)
        .ok_or_else(|| invalid("Unknown module"))?;
    match c.kind {
        PageKind::Shared if m.kind != ModuleKind::Hsp => {
            return Err(invalid(
                "Shared pages require a shared library (HSP) module",
            ));
        }
        PageKind::Package if m.kind != ModuleKind::Har => {
            return Err(invalid(
                "Page packages require a static library (HAR) module",
            ));
        }
        PageKind::Page
        | PageKind::Navigation
        | PageKind::Map
        | PageKind::Payment
        | PageKind::Iap
            if m.kind == ModuleKind::Har =>
        {
            return Err(invalid("Use a Page Package in a static library module"));
        }
        _ => {}
    }
    let mut plan = Plan::new(&project.root);
    let (file, route) = source(&m.root, &c.directory, &c.name)?;
    if matches!(
        c.kind,
        PageKind::Navigation | PageKind::Map | PageKind::Payment | PageKind::Iap
    ) && matches!(c.name.as_str(), "Builder" | "Object" | "Text")
    {
        return Err(invalid(
            "Navigation component conflicts with an ArkUI template symbol",
        ));
    }
    plan.create(file.clone(), templates::page(&c.name, c.kind))?;
    match c.kind {
        PageKind::Navigation => {
            if !m.supports_navigation(&project.products) {
                return Err(invalid("Navigation routes require API 12 or later"));
            }
            let mut profile = Value::Null;
            plan.edit(m.root.join("src/main/module.json5"), None, |doc| {
                profile = manifest(doc)?
                    .entry("routerMap")
                    .or_insert_with(|| json!("$profile:router_map"))
                    .clone();
                Ok(())
            })?;
            let path = stage::profile_path(&m.root, &profile)?;
            let src = format!("src/main/ets/{route}.ets");
            plan.edit(path, Some(json!({})), |doc| {
                let routes = list(doc, "routerMap")?;
                if routes.iter().any(|row| {
                    row["pageSourceFile"]
                        .as_str()
                        .is_some_and(|s| s.trim_start_matches("./") == src)
                }) {
                    return Err(invalid("Duplicate Navigation source"));
                }
                routes.push(json!({
                    "name": c.name,
                    "pageSourceFile": src,
                    "buildFunction": format!("{}Builder", c.name)
                }));
                crate::manifest::validate(open_deveco_core::ManifestKind::Router, doc)
            })?;
        }
        PageKind::Page | PageKind::Shared | PageKind::Map | PageKind::Payment | PageKind::Iap => {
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
        PageKind::Package | PageKind::Component => {}
    }
    commit_plan(plan, file, task)
}

fn commit_plan(
    plan: Plan,
    file: PathBuf,
    task: Option<&TaskContext>,
) -> CoreResult<ScaffoldResult> {
    match task {
        Some(task) => plan.commit_with_task(file, task),
        None => plan.commit(file),
    }
}

fn ability(
    plan: &mut Plan,
    module: &Path,
    c: &NewAbilityConfig,
    route: &str,
    module_kind: ModuleKind,
) -> CoreResult<(PathBuf, Value)> {
    let name = &c.name;
    let (file, path) = source(module, &c.directory, name)?;
    let mut entry =
        json!({"name":name,"srcEntry":format!("./ets/{path}.ets"),"exported":c.exported});
    match c.kind {
        AbilityKind::Stage => plan.create(file.clone(),format!("import {{ AbilityStage }} from '@kit.AbilityKit';\n\nexport default class {name} extends AbilityStage {{\n  onCreate(): void {{\n  }}\n}}\n"))?,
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
            let source = if module_kind == ModuleKind::Har {
                templates::ui_ability_har(name)
            } else {
                ui_ability(name, route)
            };
            plan.create(file.clone(), source)?;
        }
        AbilityKind::Extension(kind) => {
            let body = extension(
                plan,
                module,
                kind,
                name,
                &mut entry,
                route,
                module_kind == ModuleKind::Har,
            )?;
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
    add_ability_with_task(root, c, None)
}

pub(super) fn add_ability_with_task(
    root: &Path,
    c: &NewAbilityConfig,
    task: Option<&TaskContext>,
) -> CoreResult<ScaffoldResult> {
    let project = scanner::detect_project(root)?;
    let m = project
        .modules
        .iter()
        .find(|m| m.name == c.module)
        .ok_or_else(|| invalid("Unknown module"))?;
    let allowed = match (m.kind, c.kind) {
        (ModuleKind::Entry | ModuleKind::Feature, _) => true,
        (ModuleKind::Har | ModuleKind::Hsp, AbilityKind::Ui) => true,
        (ModuleKind::Har | ModuleKind::Hsp, AbilityKind::Extension(kind)) => {
            Extension::HAR_HSP.contains(&kind)
        }
        _ => false,
    };
    if !allowed {
        return Err(invalid(
            "Abilities in a library must be UIAbility, EmbeddedUIExtensionAbility or WorkSchedulerExtensionAbility",
        ));
    }
    let dir = relative(&c.directory)?;
    let lower_dir = if dir.is_empty() {
        c.name.to_ascii_lowercase()
    } else {
        dir.clone()
    };
    let page_extension = matches!(
        c.kind,
        AbilityKind::Extension(Extension::AgentUi | Extension::EmbeddedUi)
    );
    let route = match c.kind {
        AbilityKind::Ui if m.kind != ModuleKind::Har => format!("pages/{}Page", c.name),
        AbilityKind::Extension(Extension::AgentUi | Extension::EmbeddedUi) => {
            format!("{lower_dir}/pages/{}Page", c.name)
        }
        _ => String::new(),
    };
    let mut plan = Plan::new(&project.root);
    let (file, entry) = ability(&mut plan, &m.root, c, &route, m.kind)?;
    let mut profile = None;
    let register_profile = !route.is_empty()
        && !(m.kind == ModuleKind::Har
            && matches!(c.kind, AbilityKind::Extension(Extension::EmbeddedUi)));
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
            AbilityKind::Stage => {
                if fields.contains_key("srcEntry") {
                    return Err(invalid(
                        "An AbilityStage is already registered for this module",
                    ));
                }
                fields.insert("srcEntry".into(), entry["srcEntry"].clone());
                return Ok(());
            }
            AbilityKind::Ui => {
                if register_profile {
                    profile = Some(
                        fields
                            .entry("pages")
                            .or_insert_with(|| json!("$profile:main_pages"))
                            .as_str()
                            .ok_or_else(|| invalid("Expected module.pages resource"))?
                            .to_owned(),
                    );
                }
                "abilities"
            }
            AbilityKind::Form | AbilityKind::Extension(_) => {
                if register_profile {
                    profile = Some(
                        fields
                            .entry("pages")
                            .or_insert_with(|| json!("$profile:main_pages"))
                            .as_str()
                            .ok_or_else(|| invalid("Expected module.pages resource"))?
                            .to_owned(),
                    );
                }
                "extensionAbilities"
            }
        };
        list(&mut doc["module"], key)?.push(entry);
        Ok(())
    })?;
    if page_extension || !route.is_empty() {
        plan.create(
            m.root.join(format!("src/main/ets/{route}.ets")),
            templates::page(&format!("{}Page", c.name), PageKind::Page),
        )?;
    }
    if let Some(profile) = profile {
        register_page(&mut plan, &m.root, &route, &profile)?;
    }
    commit_plan(plan, file, task)
}

pub(super) fn add_module(root: &Path, c: &NewModuleConfig) -> CoreResult<ScaffoldResult> {
    add_module_with_task(root, c, None)
}

pub(super) fn add_module_with_task(
    root: &Path,
    c: &NewModuleConfig,
    task: Option<&TaskContext>,
) -> CoreResult<ScaffoldResult> {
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
        EmptyAbility | NativeEntry(_) => ("entry", "hapTasks"),
        FeatureAbility | NativeFeature(_) | AtomicService | ArkUiWidget => ("feature", "hapTasks"),
        StaticLibrary | NativeCpp | NativeHar(_) | RustNative | CangjieInterop => {
            ("har", "harTasks")
        }
        SharedLibrary | NativeHsp(_) => ("shared", "hspTasks"),
    };
    let standard = match c.template {
        NativeEntry(level) | NativeFeature(level) | NativeHsp(level) | NativeHar(level) => {
            Some(level)
        }
        NativeCpp => Some(0),
        _ => None,
    };
    if standard.is_some_and(|level| !matches!(level, 0 | 11 | 14 | 17 | 20 | 23)) {
        return Err(invalid("Unsupported C++ standard"));
    }
    if c.template == AtomicService {
        plan.edit(project.root.join("AppScope/app.json5"), None, |scope| {
            if scope["app"]["bundleType"] != "atomicService" {
                return Err(invalid("Choose an Atomic Service project for this module"));
            }
            Ok(())
        })?;
    }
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
    if let Some(level) = standard {
        profile["buildOption"]["externalNativeOptions"] =
            json!({"path":"./src/main/cpp/CMakeLists.txt","arguments":"","cppFlags":""});
        pkg["dependencies"][format!("lib{name}.so")] =
            json!(format!("file:./src/main/cpp/types/lib{name}"));
        for (path, text) in scanner::native_sources(name, level) {
            plan.create(module.join(path), text)?;
        }
    }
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
        if standard.is_some() {
            plan.create(
                index.clone(),
                format!("export {{ add }} from 'lib{name}.so';\n"),
            )?;
        } else if matches!(c.template, RustNative | CangjieInterop) {
            let sources = if c.template == RustNative {
                scanner::rust_sources(name)
            } else {
                scanner::cangjie_sources(
                    name,
                    &open_deveco_core::ProjectOptions::default().cangjie_version,
                )
            };
            for (path, text) in sources {
                plan.create(module.join(path), text)?;
            }
            let exports = if c.template == RustNative {
                let lib = format!("lib{}_native", scanner::sanitize_crate_name(name));
                let types = module.join("types").join(&lib);
                plan.json(
                    types.join("oh-package.json5"),
                    json!({"name":format!("{lib}.so"),"version":"1.0.0","types":"./index.d.ts"}),
                )?;
                plan.create(
                    types.join("index.d.ts"),
                    "export function add(left: number, right: number): number;\n",
                )?;
                pkg["dependencies"][format!("{lib}.so")] = json!(format!("file:./types/{lib}"));
                format!(
                    "// Build native/ with ohpm-rs build and copy the ABI libraries from dist/ to libs/.\nexport {{ add }} from '{lib}.so';\n"
                )
            } else {
                format!(
                    "// Generate @Interop bindings for src/main/cangjie before building the HAR.\nexport {{ addFromCangjie }} from 'libohos_app_cangjie_{name}.so';\n"
                )
            };
            plan.create(index.clone(), exports)?;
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
        manifest["installationFree"] = json!(c.template == AtomicService);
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
        let module_kind = match (library, kind) {
            (true, "shared") => ModuleKind::Hsp,
            (true, _) => ModuleKind::Har,
            (false, "feature") => ModuleKind::Feature,
            _ => ModuleKind::Entry,
        };
        let (file, mut entry) = ability(&mut plan, &module, &config, "pages/Index", module_kind)?;
        if form {
            manifest["extensionAbilities"] = json!([entry]);
        } else {
            if c.template == AtomicService {
                let form = NewAbilityConfig {
                    module: name.clone(),
                    name: format!("{}Form", c.ability_name),
                    directory: "formability".into(),
                    kind: AbilityKind::Form,
                    exported: false,
                };
                let (_, entry) = ability(&mut plan, &module, &form, "", module_kind)?;
                manifest["extensionAbilities"] = json!([entry]);
            }
            if kind == "entry" && c.exported {
                entry["skills"] = json!([{"entities":["entity.system.home"],"actions":["ohos.want.action.home"]}]);
            }
            manifest["mainElement"] = json!(c.ability_name);
            manifest["abilities"] = json!([entry]);
            manifest["pages"] = json!("$profile:main_pages");
            plan.create(
                module.join("src/main/ets/pages/Index.ets"),
                if standard.is_some() {
                    scanner::native_page(name)
                } else {
                    templates::page("Index", PageKind::Page)
                },
            )?;
            register_page(&mut plan, &module, "pages/Index", "$profile:main_pages")?;
        }
        file
    };
    if kind == "shared" {
        manifest["pages"] = json!("$profile:main_pages");
        plan.json(
            module.join("src/main/resources/base/profile/main_pages.json"),
            json!({"src": []}),
        )?;
    }
    plan.json(
        module.join("src/main/module.json5"),
        json!({"module":manifest}),
    )?;
    plan.json(module.join("oh-package.json5"), pkg)?;
    plan.json(module.join("build-profile.json5"), profile)?;
    commit_plan(plan, file, task)
}

pub(super) fn add_kit(root: &Path, config: &NewKitConfig) -> CoreResult<ScaffoldResult> {
    add_kit_with_task(root, config, None)
}

pub(super) fn add_kit_with_task(
    root: &Path,
    config: &NewKitConfig,
    task: Option<&TaskContext>,
) -> CoreResult<ScaffoldResult> {
    identifier(&config.name)?;
    let project = scanner::detect_project(root)?;
    let module = project
        .modules
        .iter()
        .find(|m| m.name == config.module)
        .ok_or_else(|| invalid("Unknown module"))?;
    let mut plan = Plan::new(&project.root);
    let dir = relative(&config.directory)?;
    let route = if dir.is_empty() {
        config.name.clone()
    } else {
        format!("{dir}/{}", config.name)
    };
    let file = module.root.join(format!("src/main/ets/{route}.ets"));
    plan.ensure_new(&file)?;
    let source = match config.template {
        KitTemplateKind::AvSession => templates::av_session(&config.name),
    };
    plan.create(file.clone(), source)?;
    commit_plan(plan, file, task)
}

pub(super) fn add_napi(root: &Path, config: &NewNapiConfig) -> CoreResult<ScaffoldResult> {
    add_napi_with_task(root, config, None)
}

pub(super) fn add_napi_with_task(
    root: &Path,
    config: &NewNapiConfig,
    task: Option<&TaskContext>,
) -> CoreResult<ScaffoldResult> {
    identifier(&config.name)?;
    let project = scanner::detect_project(root)?;
    let module = project
        .modules
        .iter()
        .find(|m| m.name == config.module)
        .ok_or_else(|| invalid("Unknown module"))?;
    let main = module.root.join("src/main");
    let cpp = main.join("cpp");
    let cmake = cpp.join("CMakeLists.txt");
    let mut plan = Plan::new(&project.root);
    let source_name = if cmake.try_exists().map_err(|e| invalid(e.to_string()))? {
        format!("{}_napi.cpp", config.name)
    } else {
        "napi_init.cpp".into()
    };
    let source = cpp.join(&source_name);
    plan.ensure_new(&source)?;
    let lib = format!("lib{}.so", config.name);
    if cmake.try_exists().map_err(|e| invalid(e.to_string()))? {
        let before = scanner::read_project_file(&cmake)?;
        if before.contains(&format!("add_library({} ", config.name))
            || before.contains(&format!("add_library({}\n", config.name))
        {
            return Err(invalid("NAPI library already exists"));
        }
        let before_bytes = before.into_bytes();
        let mut after =
            String::from_utf8(before_bytes.clone()).map_err(|_| invalid("Invalid CMake file"))?;
        if !after.ends_with('\n') {
            after.push('\n');
        }
        after.push_str(&format!(
            "\nadd_library({0} SHARED {1})\ntarget_link_libraries({0} PUBLIC libace_napi.z.so)\n",
            config.name, source_name
        ));
        plan.stage(cmake.clone(), Some(before_bytes), after.into_bytes(), false)?;
    } else {
        plan.create(
            cmake.clone(),
            format!(
                "cmake_minimum_required(VERSION 3.16)\nproject({project_name})\n\nset(NATIVERENDER_ROOT_PATH ${{CMAKE_CURRENT_SOURCE_DIR}})\ninclude_directories(${{NATIVERENDER_ROOT_PATH}})\n\nadd_library({name} SHARED {source_name})\ntarget_link_libraries({name} PUBLIC libace_napi.z.so)\n",
                project_name = module.name.as_str(),
                name = config.name,
                source_name = source_name
            ),
        )?;
    }
    plan.create(
        source.clone(),
        format!(
            "#include \"napi/native_api.h\"\n\nstatic napi_value Add(napi_env env, napi_callback_info info) {{\n    size_t argc = 2;\n    napi_value args[2] = {{nullptr}};\n    napi_get_cb_info(env, info, &argc, args, nullptr, nullptr);\n\n    double value0 = 0.0;\n    double value1 = 0.0;\n    napi_get_value_double(env, args[0], &value0);\n    napi_get_value_double(env, args[1], &value1);\n\n    napi_value sum = nullptr;\n    napi_create_double(env, value0 + value1, &sum);\n    return sum;\n}}\n\nEXTERN_C_START\nstatic napi_value Init(napi_env env, napi_value exports) {{\n    napi_property_descriptor desc[] = {{\n        {{\"add\", nullptr, Add, nullptr, nullptr, nullptr, napi_default, nullptr}}\n    }};\n    napi_define_properties(env, exports, sizeof(desc) / sizeof(desc[0]), desc);\n    return exports;\n}}\nEXTERN_C_END\n\nstatic napi_module {name}Module = {{}};\n\nextern \"C\" __attribute__((constructor)) void Register{title}Module(void) {{\n    {name}Module.nm_version = 1;\n    {name}Module.nm_register_func = Init;\n    {name}Module.nm_modname = \"{name}\";\n    napi_module_register(&{name}Module);\n}}\n",
            name = config.name,
            title = config
                .name
                .chars()
                .take(1)
                .collect::<String>()
                .to_ascii_uppercase()
                + &config.name[config.name.len().min(1)..]
        ),
    )?;
    let types = cpp.join("types").join(format!("lib{}", config.name));
    plan.json(
        types.join("oh-package.json5"),
        json!({
            "name": lib,
            "types": "./index.d.ts",
            "version": "1.0.0",
            "description": "Native C++ NAPI declarations"
        }),
    )?;
    plan.create(
        types.join("index.d.ts"),
        "export const add: (a: number, b: number) => number;\n",
    )?;
    plan.edit(
        module.root.join("build-profile.json5"),
        Some(json!({"apiType": "stageMode"})),
        |doc| {
            let build = doc
                .as_object_mut()
                .ok_or_else(|| invalid("Expected build profile object"))?
                .entry("buildOption")
                .or_insert_with(|| json!({}));
            let build = build
                .as_object_mut()
                .ok_or_else(|| invalid("Expected buildOption object"))?;
            build.entry("externalNativeOptions").or_insert_with(|| {
                json!({
                    "path": "./src/main/cpp/CMakeLists.txt",
                    "arguments": "",
                    "cppFlags": "",
                    "abiFilters": ["arm64-v8a", "x86_64"]
                })
            });
            Ok(())
        },
    )?;
    plan.edit(
        module.root.join("oh-package.json5"),
        Some(json!({"name": module.name.clone(), "version": "1.0.0"})),
        |pkg| {
            let deps = pkg
                .as_object_mut()
                .ok_or_else(|| invalid("Expected package object"))?
                .entry("dependencies")
                .or_insert_with(|| json!({}))
                .as_object_mut()
                .ok_or_else(|| invalid("Expected dependencies object"))?;
            deps.insert(
                lib.clone(),
                json!(format!("file:./src/main/cpp/types/lib{}", config.name)),
            );
            Ok(())
        },
    )?;
    commit_plan(plan, source, task)
}

#[cfg(test)]
mod tests;
