use super::assets::{self, BRIDGE, CONFIG, Files, INFO, json, safe_read, write};
use super::*;
use crate::scaffold::{
    hvigor,
    plan::{self, Plan},
};
use crate::scanner;
use open_deveco_core::{
    NewProjectConfig, ProjectInfo, ProjectInputError, ProjectModel, ProjectTemplateKind,
};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Component, time::Duration};

const PLUGIN: &str = "@ohos/hvigor-ohos-arkui-x-plugin";
const HVIGOR: &str = "hvigor/hvigor-config.json5";
const PROFILE: &str = "build-profile.json5";
const APP: &str = "AppScope/app.json5";

fn ace(tools: &Tools) -> CoreResult<PathBuf> {
    if !tools
        .sdk_path
        .as_deref()
        .is_some_and(|s| tools::valid_sdk(Path::new(s)))
    {
        return Err(invalid("Configure the ArkUI-X SDK"));
    }
    tools::program(
        tools
            .ace_path
            .as_deref()
            .ok_or_else(|| invalid("Configure the ACE command"))?,
    )
}

/// Validate the same fields for the wizard and for direct creation, before
/// probing command paths or creating the staging directory.
pub(crate) fn validate(config: &NewProjectConfig) -> Result<Platforms, ProjectInputError> {
    use ProjectInputError::*;
    scanner::validate_project(config)?;
    let target = config.options.arkui_x.unwrap_or_default();
    if !(target.android || target.ios) {
        return Err(Devices);
    }
    if config.options.model != ProjectModel::Stage
        || !matches!(
            config.template,
            ProjectTemplateKind::EmptyAbility | ProjectTemplateKind::NativeCpp
        )
        || (target.library && config.template != ProjectTemplateKind::EmptyAbility)
    {
        return Err(Model);
    }
    if scanner::parse_sdk_api(&config.options.compatible_sdk).is_none_or(|api| api < 10) {
        return Err(Sdk);
    }
    if target.library || config.template == ProjectTemplateKind::NativeCpp {
        if !identifier(&config.project_name) {
            return Err(Name);
        }
        if config.bundle_name.bytes().any(|b| b.is_ascii_uppercase()) {
            return Err(Bundle);
        }
        if !identifier(&config.options.module_name) {
            return Err(Module);
        }
    }
    Ok(target)
}

pub(crate) fn create(
    config: &NewProjectConfig,
    input: &Tools,
    cancel: &AtomicBool,
) -> CoreResult<ProjectInfo> {
    check(cancel)?;
    let target =
        validate(config).map_err(|e| invalid(format!("Invalid project setting: {e:?}")))?;
    let tools = tools::detect(input);
    let exe = ace(&tools)?;
    let name = &config.project_name;
    let module = &config.options.module_name;
    fs::create_dir_all(&config.parent_dir).map_err(failed)?;
    let staging = tempfile::tempdir_in(&config.parent_dir).map_err(failed)?;
    let scratch = staging.path();
    let output = if target.library || config.template == ProjectTemplateKind::NativeCpp {
        let kind = if target.library {
            "library"
        } else {
            "plugin_napi"
        };
        runner::run(
            &exe,
            &["create", name, "-t", kind],
            scratch,
            &tools,
            Some(runner::Answers {
                platforms: target,
                module,
                new: Some(config),
            }),
            cancel,
            Duration::from_secs(90),
        )?;
        scratch.join(name)
    } else {
        let mut stage = config.clone();
        stage.parent_dir = scratch.to_owned();
        stage.options.arkui_x = None;
        let created = scanner::create_project(&stage)?;
        modify(&created.root, module, &tools, target, cancel)?;
        created.root
    };
    let mut generated = assets::collect(&output, Path::new(""), cancel)?;
    if module != "entry"
        && !generated.contains_key(&Path::new(module).join("src/main/module.json5"))
        && generated.contains_key(Path::new("entry/src/main/module.json5"))
    {
        generated = rename_generated_entry(generated, module)?;
    }
    assets::bridge(&generated, target, module)?;
    let document = |path: &str| -> CoreResult<Value> {
        json(
            &generated
                .get(Path::new(path))
                .ok_or_else(|| invalid(format!("Missing ACE output: {path}")))?
                .data,
        )
    };
    let app = document(APP)?;
    let profile = document(PROFILE)?;
    let rel = module_dir(&profile, module)?;
    if target.library && document(INFO)?["projectTemplate"] != "library" {
        return Err(invalid("ACE did not generate a library project"));
    }
    if config.template == ProjectTemplateKind::NativeCpp
        && !generated.contains_key(&rel.join("src/main/cpp/CMakeLists.txt"))
    {
        return Err(invalid("ACE did not generate a Native C++ project"));
    }
    if app["app"]["bundleName"] != config.bundle_name
        || !generated.contains_key(&rel.join("src/main/module.json5"))
    {
        return Err(invalid("ACE generated an unexpected application or module"));
    }
    let root = config
        .parent_dir
        .join(config.options.directory_name.as_ref().unwrap_or(name));
    check(cancel)?;
    // Reserve the destination without overwriting a directory created since preflight.
    fs::create_dir(&root).map_err(failed)?;
    let publish = || {
        let mut plan = Plan::new(&root);
        for (path, file) in generated {
            plan.stage(root.join(path), None, file.data, file.executable)?;
        }
        plan.commit_checked(root.join(CONFIG), || check(cancel))
            .map(|s| s.project)
    };
    publish().inspect_err(|_| {
        if let Err(e) = fs::remove_dir(&root) {
            log::warn!("Cannot remove incomplete ArkUI-X directory: {e}");
        }
    })
}

// Older ACE project templates do not prompt for a module name. Rewrite
// only staged template references, never existing user-owned files.
fn rename_generated_entry(files: Files, module: &str) -> CoreResult<Files> {
    if !identifier(module) {
        return Err(invalid("Invalid module name"));
    }
    let reference = regex::Regex::new(r#"(^|["'/:@])entry(["'/.:@]|$)"#).unwrap();
    let mut renamed = Files::new();
    for (path, mut file) in files {
        let path = path
            .strip_prefix("entry")
            .map_or_else(|_| path.clone(), |suffix| Path::new(module).join(suffix));
        if (path == Path::new(INFO)
            || matches!(
                path.extension().and_then(|e| e.to_str()),
                Some(
                    "json"
                        | "json5"
                        | "ts"
                        | "ets"
                        | "gradle"
                        | "kt"
                        | "java"
                        | "m"
                        | "mm"
                        | "swift"
                        | "pbxproj"
                        | "xml"
                        | "plist"
                        | "cpp"
                        | "h"
                )
            ))
            && let Ok(text) = std::str::from_utf8(&file.data)
        {
            file.data = reference
                .replace_all(text, |caps: &regex::Captures<'_>| {
                    format!("{}{}{}", &caps[1], module, &caps[2])
                })
                .into_owned()
                .into_bytes();
        }
        if renamed.insert(path, file).is_some() {
            return Err(invalid("ACE module path collision"));
        }
    }
    Ok(renamed)
}

pub(crate) fn convert(
    root: &Path,
    module: &str,
    input: &Tools,
    cancel: &AtomicBool,
) -> CoreResult<()> {
    convert_for(root, module, input, Platforms::default(), cancel)
}

pub(crate) fn convert_for(
    root: &Path,
    module: &str,
    input: &Tools,
    target: Platforms,
    cancel: &AtomicBool,
) -> CoreResult<()> {
    check(cancel)?;
    if !target.android && !target.ios {
        return Err(invalid("Select an ArkUI-X platform"));
    }
    let tools = tools::detect(input);
    modify(root, module, &tools, target, cancel)
}

fn identifier(name: &str) -> bool {
    name.len() <= 200
        && name.starts_with(|c: char| c.is_ascii_alphabetic())
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn module_dir(profile: &Value, module: &str) -> CoreResult<PathBuf> {
    let mut matched = profile["modules"]
        .as_array()
        .ok_or_else(|| invalid("Missing modules"))?
        .iter()
        .filter(|row| row["name"] == module);
    let row = matched
        .next()
        .ok_or_else(|| invalid("Unknown Stage module"))?;
    if matched.next().is_some() || !identifier(module) {
        return Err(invalid("Ambiguous or invalid Stage module name"));
    }
    let src = match row.get("srcPath") {
        None => module,
        Some(value) => value
            .as_str()
            .ok_or_else(|| invalid("Invalid module source path"))?,
    };
    let path = Path::new(src.strip_prefix("./").unwrap_or(src));
    let allowed = |part: Component<'_>| {
        let Component::Normal(name) = part else {
            return false;
        };
        name.to_str().is_some_and(|s| {
            !s.starts_with('.')
                && !s.contains([':', '\\'])
                && !s.chars().any(char::is_control)
                && !matches!(
                    s.to_ascii_lowercase().as_str(),
                    "build" | "oh_modules" | "node_modules" | "hvigor" | "appscope"
                )
        })
    };
    if path.as_os_str().is_empty() || !path.components().all(allowed) {
        return Err(invalid("Module path outside the project or reserved"));
    }
    Ok(path.to_owned())
}

fn old_bridge(root: &Path, cancel: &AtomicBool) -> CoreResult<Files> {
    let bridge = root.join(BRIDGE);
    plan::check(root, &bridge)?;
    let mut old = if bridge.try_exists().map_err(failed)? {
        let files = assets::collect(root, Path::new(BRIDGE), cancel)?;
        if !files.contains_key(Path::new(CONFIG)) {
            return Err(invalid("Existing .arkui-x directory has no configuration"));
        }
        files
    } else {
        Files::new()
    };
    for path in [INFO, "arkui-x-config.json5"] {
        let full = root.join(path);
        plan::check(root, &full)?;
        if !full.try_exists().map_err(failed)? {
            continue;
        }
        if path != INFO || old.is_empty() {
            return Err(invalid(format!(
                "Existing {path} conflicts with ACE conversion"
            )));
        }
        let data = safe_read(root, Path::new(path))?;
        old.insert(
            path.into(),
            assets::File {
                data,
                executable: false,
            },
        );
    }
    Ok(old)
}

// Preserve local task references, comments, strings and other plugin imports.
// A combined/aliased import needs a TypeScript-aware edit, so decline it.
fn task_import(script: &str, from: &str, to: &str, path: &Path) -> CoreResult<String> {
    let pattern = regex::Regex::new(&format!(
        r#"(?m)^([ \t]*)import\s*\{{\s*{from}\s*\}}\s*from\s*['"]@ohos/hvigor-ohos-plugin['"]"#
    ))
    .unwrap();
    if pattern.find_iter(script).count() != 1 {
        return Err(invalid(format!(
            "Unsupported custom Hvigor script: {}",
            path.display()
        )));
    }
    Ok(pattern
        .replace(script, |caps: &regex::Captures<'_>| {
            format!("{}import {{ {to} as {from} }} from '{PLUGIN}'", &caps[1])
        })
        .into_owned())
}

fn modify(
    root: &Path,
    module: &str,
    tools: &Tools,
    mut target: Platforms,
    cancel: &AtomicBool,
) -> CoreResult<()> {
    let exe = ace(tools)?;
    if !root.symlink_metadata().map_err(failed)?.is_dir() {
        return Err(invalid("Expected a local Stage project"));
    }
    let root = root.canonicalize().map_err(failed)?;
    let mut inputs = BTreeMap::new();
    let mut read = |path: &Path| -> CoreResult<Value> {
        let data = safe_read(&root, path)?;
        let value = json(&data)?;
        inputs.insert(path.to_owned(), data);
        Ok(value)
    };
    let profile = read(Path::new(PROFILE))?;
    let dir = module_dir(&profile, module)?;
    let manifest = read(&dir.join("src/main/module.json5"))?;
    let app = read(Path::new(APP))?;
    let mut hvigor_config = read(Path::new(HVIGOR))?;
    let kind = manifest["module"]["type"].as_str().unwrap_or_default();
    if matches!(kind, "entry" | "feature")
        && !manifest["module"]["mainElement"]
            .as_str()
            .is_some_and(identifier)
    {
        return Err(invalid("A valid Stage UIAbility is required"));
    }
    if !hvigor_config.is_object()
        || hvigor_config["modelVersion"]
            .as_str()
            .is_none_or(str::is_empty)
    {
        return Err(invalid("Invalid hvigor-config.json5 model version"));
    }
    let old = old_bridge(&root, cancel)?;
    let existing = old.get(Path::new(CONFIG));
    if !matches!(
        (existing.is_some(), kind),
        (false, "entry" | "feature") | (true, "feature" | "shared" | "hsp" | "har")
    ) || manifest["module"]["name"] != module
    {
        return Err(invalid(
            "Convert an entry or feature first, then a feature, HAR or HSP module",
        ));
    }
    if let Some(config) = existing {
        let previous = json(&config.data)?;
        if previous["modules"]
            .as_array()
            .is_none_or(|list| list.iter().any(|name| name == module))
        {
            return Err(invalid(
                "Module already converted or invalid ArkUI-X configuration",
            ));
        }
        target.android = old.keys().any(|p| p.starts_with(".arkui-x/android"));
        target.ios = old.keys().any(|p| p.starts_with(".arkui-x/ios"));
    }
    if !target.android && !target.ios {
        return Err(invalid("No existing platform bridge"));
    }
    let bundle = app["app"]["bundleName"]
        .as_str()
        .filter(|s| s.contains('.') && s.split('.').all(identifier))
        .ok_or_else(|| invalid("Invalid bundleName"))?;
    if manifest["module"]["abilities"]
        .as_array()
        .is_some_and(|abilities| {
            abilities
                .iter()
                .any(|v| !v["name"].as_str().is_some_and(identifier))
        })
    {
        return Err(invalid("Invalid Stage ability name"));
    }
    let tmp = tempfile::tempdir().map_err(failed)?;
    let scratch = tmp.path();
    // Do not expose project scripts, signing credentials, dependencies or sibling modules to ACE.
    let cross_profile = json!({
        "app":{"products":[{"name":"default","runtimeOS":"HarmonyOS"}]},
        "modules":[{"name":module,"srcPath":format!("./{module}")}],
    });
    write(scratch, Path::new(PROFILE), cross_profile.to_string())?;
    let projected = json!({"module":{
        "name":module,"type":if kind=="hsp" {"shared"} else {kind},
        "mainElement":manifest["module"]["mainElement"],
        "abilities":manifest["module"]["abilities"],
    }});
    write(
        scratch,
        &Path::new(module).join("src/main/module.json5"),
        projected.to_string(),
    )?;
    let display = root
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| identifier(s))
        .unwrap_or(module);
    // Current ACE reads APPScope, while Stage uses AppScope. Support case-sensitive filesystems.
    for scope in ["AppScope", "APPScope"] {
        write(
            scratch,
            &Path::new(scope).join("app.json5"),
            json!({"app":{"bundleName":bundle}}).to_string(),
        )?;
        write(
            scratch,
            &Path::new(scope).join("resources/base/element/string.json"),
            json!({"string":[{"name":"app_name","value":display}]}).to_string(),
        )?;
    }
    let (from, to) = match kind {
        "shared" | "hsp" => ("hspTasks", "HspTasks"),
        "har" => ("harTasks", "HarTasks"),
        _ => ("hapTasks", "HapTasks"),
    };
    let scripts = [
        (
            PathBuf::from("hvigorfile.ts"),
            PathBuf::from("hvigorfile.ts"),
            "appTasks",
            "AppTasksForArkUIX",
        ),
        (
            dir.join("hvigorfile.ts"),
            Path::new(module).join("hvigorfile.ts"),
            from,
            to,
        ),
    ];
    for (rel, temp, task, _) in &scripts {
        inputs.insert(rel.clone(), safe_read(&root, rel)?);
        write(scratch, temp, hvigor::script(task))?;
    }
    write(
        scratch,
        Path::new(HVIGOR),
        json!({"modelVersion":hvigor_config["modelVersion"],"dependencies":{}}).to_string(),
    )?;
    for (path, file) in &old {
        write(scratch, path, &file.data)?;
    }
    let mode = if kind == "entry" {
        "--project"
    } else {
        "--modules"
    };
    runner::run(
        &exe,
        &["modify", mode],
        scratch,
        tools,
        Some(runner::Answers {
            platforms: target,
            module,
            new: None,
        }),
        cancel,
        Duration::from_secs(75),
    )?;
    if !scratch.symlink_metadata().map_err(failed)?.is_dir() {
        return Err(invalid("ACE replaced its working directory"));
    }
    let mut files = assets::collect(scratch, Path::new(BRIDGE), cancel)?;
    assets::bridge(&files, target, module)?;
    if scratch.join(INFO).try_exists().map_err(failed)? {
        files.insert(
            INFO.into(),
            assets::File {
                data: safe_read(scratch, Path::new(INFO))?,
                executable: false,
            },
        );
    }
    let mut plan = Plan::new(&root);
    let exists = existing.is_some();
    stage_bridge(&root, &mut plan, old, files, module)?;
    for (rel, temp, from, to) in scripts {
        if exists && rel == Path::new("hvigorfile.ts") {
            continue;
        }
        let before = inputs.get(&rel).unwrap();
        let converted = safe_read(scratch, &temp)?;
        if !std::str::from_utf8(&converted)
            .map_err(invalid)?
            .contains(to)
        {
            return Err(invalid("ACE did not convert the Hvigor tasks"));
        }
        let script = std::str::from_utf8(before).map_err(invalid)?;
        let after = task_import(script, from, to, &rel)?;
        plan.stage(
            root.join(rel),
            Some(before.clone()),
            after.into_bytes(),
            false,
        )?;
    }
    if !exists && hvigor_config["dependencies"].get(PLUGIN).is_none() {
        let generated = json(&safe_read(scratch, Path::new(HVIGOR))?)?;
        let version = generated["dependencies"][PLUGIN]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| invalid("Missing ArkUI-X Hvigor plugin"))?;
        let old = hvigor_config.clone();
        if !hvigor_config["dependencies"].is_null() && !hvigor_config["dependencies"].is_object() {
            return Err(invalid("Invalid Hvigor dependencies"));
        }
        hvigor_config["dependencies"][PLUGIN] = json!(version);
        let raw = &inputs[Path::new(HVIGOR)];
        let after = open_deveco_json5_edit::patch(
            std::str::from_utf8(raw).map_err(invalid)?,
            &old,
            &hvigor_config,
        )
        .map_err(invalid)?;
        plan.stage(
            root.join(HVIGOR),
            Some(raw.clone()),
            after.into_bytes(),
            false,
        )?;
    }
    for (path, initial) in inputs {
        if safe_read(&root, &path)? != initial {
            return Err(invalid(format!("Project changed: {}", path.display())));
        }
    }
    plan.commit_checked(root.join(CONFIG), || check(cancel))?;
    Ok(())
}

fn bridge_edit(path: &Path) -> bool {
    // Existing user native sources (including alternate targets and backups)
    // are never replaceable solely because they share a template filename.
    [
        CONFIG,
        INFO,
        ".arkui-x/android/app/src/main/AndroidManifest.xml",
        ".arkui-x/android/app/build.gradle",
        ".arkui-x/ios/app/Info.plist",
        ".arkui-x/ios/app/AppDelegate.m",
        ".arkui-x/ios/myframework/ArkUIAppDelegate.m",
        ".arkui-x/ios/app.xcodeproj/project.pbxproj",
        ".arkui-x/ios/myframework.xcodeproj/project.pbxproj",
    ]
    .iter()
    .any(|allowed| path == Path::new(allowed))
}

fn stage_bridge(
    root: &Path,
    plan: &mut Plan,
    mut old: Files,
    files: Files,
    module: &str,
) -> CoreResult<()> {
    for (path, mut file) in files {
        let before = old.remove(&path).map(|f| f.data);
        if let Some(data) = &before {
            if *data == file.data {
                continue;
            }
            if path == Path::new(CONFIG) {
                let initial = json(data)?;
                let generated = json(&file.data)?;
                let mut changed = initial.clone();
                let modules = changed["modules"]
                    .as_array_mut()
                    .ok_or_else(|| invalid("Invalid cross-platform module list"))?;
                modules.push(json!(module));
                if generated["modules"] != changed["modules"] {
                    return Err(invalid("ACE changed other module registrations"));
                }
                // Preserve comments, user build flags and platform selections.
                file.data = open_deveco_json5_edit::patch(
                    std::str::from_utf8(data).map_err(invalid)?,
                    &initial,
                    &changed,
                )
                .map_err(invalid)?
                .into_bytes();
            }
            if !bridge_edit(&path) {
                return Err(invalid(format!("ACE would overwrite {}", path.display())));
            }
        }
        plan.stage(root.join(path), before, file.data, file.executable)?;
    }
    if !old.is_empty() {
        return Err(invalid("ACE would remove existing bridge files"));
    }
    Ok(())
}
