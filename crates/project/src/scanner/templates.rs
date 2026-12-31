use std::fs;
use std::io::Write;
use std::path::{Component, Path, PathBuf};

use open_deveco_core::{
    CoreError, CoreResult, NewProjectConfig, ProjectInfo, ProjectInputError, ProjectModel,
    ProjectOptions, ProjectTemplateKind, TaskContext,
};
use serde_json::json;

use super::detect::detect_project;
use crate::scaffold::hvigor;

struct Cleanup {
    path: std::path::PathBuf,
    armed: bool,
}

impl Drop for Cleanup {
    fn drop(&mut self) {
        if self.armed
            && let Err(error) = fs::remove_dir_all(&self.path)
        {
            log::error!(
                "Failed to remove incomplete project directory {}: {error}",
                self.path.display()
            );
        }
    }
}

pub fn create_project(config: &NewProjectConfig) -> CoreResult<ProjectInfo> {
    with_entry_progress(config, None, &TaskContext::default())
}

pub fn create_project_with_progress(
    config: &NewProjectConfig,
    task: &TaskContext,
) -> CoreResult<ProjectInfo> {
    with_entry_progress(config, None, task)
}

pub(crate) fn with_entry(
    config: &NewProjectConfig,
    source: Option<&str>,
) -> CoreResult<ProjectInfo> {
    with_entry_progress(config, source, &TaskContext::default())
}

pub(crate) fn with_entry_progress(
    config: &NewProjectConfig,
    source: Option<&str>,
    task: &TaskContext,
) -> CoreResult<ProjectInfo> {
    with_entry_inner(config, source, &[], task, |_| Ok(()))
}

/// Build a project from the base Empty Ability scaffold and then apply extra
/// files from a declarative v2 template. Extra files may replace files that
/// the base scaffold just generated inside the newly created project root.
pub(crate) fn with_entry_files_progress(
    config: &NewProjectConfig,
    source: Option<&str>,
    files: &[(String, String)],
    task: &TaskContext,
) -> CoreResult<ProjectInfo> {
    let normalized = validate_template_files(files)?;
    with_entry_inner(config, source, &normalized, task, |_| Ok(()))
}

fn validate_template_files(files: &[(String, String)]) -> CoreResult<Vec<(PathBuf, String)>> {
    if files.is_empty() || files.len() > 128 {
        return Err(CoreError::InvalidInput(
            "Expected between one and 128 template files".into(),
        ));
    }
    let mut total = 0usize;
    let mut out = Vec::with_capacity(files.len());
    let mut seen = std::collections::HashSet::new();
    for (relative, text) in files {
        if relative.is_empty()
            || relative.len() > 512
            || relative.contains(['\\', ':'])
            || relative.chars().any(char::is_control)
            || relative
                .split('/')
                .any(|part| part.is_empty() || part == "." || part == "..")
        {
            return Err(CoreError::InvalidInput(format!(
                "Invalid template file path: {relative}"
            )));
        }
        if text.contains('\0') || text.len() > 1024 * 1024 {
            return Err(CoreError::InvalidInput("Invalid template content".into()));
        }
        total = total.saturating_add(text.len());
        if !seen.insert(relative.clone()) {
            return Err(CoreError::InvalidInput(format!(
                "Duplicate template file: {relative}"
            )));
        }
        out.push((PathBuf::from(relative), text.clone()));
    }
    if total > 2 * 1024 * 1024 {
        return Err(CoreError::InvalidInput(
            "Template files exceed 2 MiB".into(),
        ));
    }
    Ok(out)
}

fn apply_template_files(
    root: &Path,
    files: &[(PathBuf, String)],
    task: &TaskContext,
) -> CoreResult<()> {
    let canonical = root.canonicalize().map_err(|err| {
        CoreError::ProcessFailed(format!("Could not resolve {}: {err}", root.display()))
    })?;
    for (relative, text) in files {
        task.check()?;
        let target = super::entries::resolve(&canonical, relative)?;
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|err| {
                CoreError::ProcessFailed(format!("Could not create {}: {err}", parent.display()))
            })?;
        }
        fs::write(&target, text).map_err(|err| {
            CoreError::ProcessFailed(format!("Could not write {}: {err}", target.display()))
        })?;
    }
    Ok(())
}

fn with_entry_inner(
    config: &NewProjectConfig,
    source: Option<&str>,
    files: &[(PathBuf, String)],
    task: &TaskContext,
    after_create: impl FnOnce(&Path) -> CoreResult<()>,
) -> CoreResult<ProjectInfo> {
    task.check()?;
    if source.is_some_and(|s| {
        s.trim().is_empty()
            || s.len() > 128 * 1024
            || config.template != ProjectTemplateKind::EmptyAbility
            || config.options.model != ProjectModel::Stage
    }) {
        return Err(CoreError::InvalidInput("Invalid custom entry".into()));
    }
    if !files.is_empty()
        && (config.template != ProjectTemplateKind::EmptyAbility
            || config.options.model != ProjectModel::Stage)
    {
        return Err(CoreError::InvalidInput(
            "Multi-file templates require the Stage model".into(),
        ));
    }
    validate(config)
        .map_err(|field| CoreError::InvalidInput(format!("Invalid project setting: {field:?}")))?;
    task.check()?;
    let root = config.parent_dir.join(
        config
            .options
            .directory_name
            .as_ref()
            .unwrap_or(&config.project_name),
    );
    fs::create_dir_all(&config.parent_dir)
        .and_then(|()| fs::create_dir(&root))
        .map_err(|err| {
            CoreError::ProcessFailed(format!("Could not create {}: {err}", root.display()))
        })?;
    let mut cleanup = Cleanup {
        path: root.clone(),
        armed: true,
    };
    scaffold_template_files(&root, config, source, task)?;
    apply_template_files(&root, files, task)?;
    task.check()?;
    after_create(&root)?;
    let project = detect_project(&root)?;
    cleanup.armed = false;
    Ok(project)
}

/// Write new module/feature scaffold files into an existing workspace. Every
/// target is validated before the first file is created; an error rolls back
/// files and directories created by this call.
pub(crate) fn create_scaffold_files(root: &Path, files: &[(String, String)]) -> CoreResult<()> {
    let prepared = validate_template_files(files)?;
    let root = super::entries::directory(root)?;
    let mut targets = Vec::with_capacity(prepared.len());
    for (relative, text) in prepared {
        let target = super::entries::resolve(&root, &relative)?;
        match target.symlink_metadata() {
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Ok(_) => {
                return Err(CoreError::InvalidInput(format!(
                    "Target already exists: {}",
                    relative.display()
                )));
            }
            Err(err) => {
                return Err(CoreError::ProcessFailed(format!(
                    "Could not inspect {}: {err}",
                    relative.display()
                )));
            }
        }
        targets.push((target, text));
    }
    let mut created_files = Vec::new();
    let mut created_dirs = Vec::new();
    let result = (|| -> CoreResult<()> {
        for (index, (target, text)) in targets.iter().enumerate() {
            let mut missing = Vec::new();
            let mut cursor = target.parent();
            while let Some(dir) = cursor {
                if dir == root.as_path() || dir.exists() {
                    break;
                }
                missing.push(dir.to_path_buf());
                cursor = dir.parent();
            }
            for dir in missing.into_iter().rev() {
                fs::create_dir(&dir).map_err(|err| {
                    CoreError::ProcessFailed(format!("Could not create {}: {err}", dir.display()))
                })?;
                created_dirs.push(dir);
            }
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(target)
                .map_err(|err| {
                    CoreError::ProcessFailed(format!(
                        "Could not create {}: {err}",
                        target.display()
                    ))
                })?;
            created_files.push(index);
            file.write_all(text.as_bytes()).map_err(|err| {
                CoreError::ProcessFailed(format!("Could not write {}: {err}", target.display()))
            })?;
        }
        Ok(())
    })();
    if result.is_err() {
        for index in created_files.into_iter().rev() {
            let _ = fs::remove_file(&targets[index].0);
        }
        for dir in created_dirs.into_iter().rev() {
            let _ = fs::remove_dir(&dir);
        }
    }
    result
}

fn version(text: &str) -> bool {
    open_deveco_core::ProjectSdkVersion::valid_version(text)
}

pub(crate) fn api(text: &str) -> Option<u32> {
    open_deveco_core::ProjectSdkVersion::parse_api(text)
}

// Hvigor switched OpenHarmony API fields to unified versions with API 26.
pub(super) fn open_sdk(value: &str, level: u32) -> serde_json::Value {
    if level < 26 {
        json!(level)
    } else if value.split('.').count() == 3 && version(value) {
        json!(value)
    } else {
        json!(format!("{level}.0.0"))
    }
}

/// Parse exactly three canonical numeric components without leading zeros.
fn numeric_components(text: &str) -> Option<[u32; 3]> {
    if !version(text) {
        return None;
    }
    let parts: Vec<&str> = text.split('.').collect();
    if parts.len() != 3 {
        return None;
    }
    let mut out = [0; 3];
    for (slot, part) in out.iter_mut().zip(parts) {
        if part.len() > 1 && part.starts_with('0') {
            return None;
        }
        *slot = part.parse().ok()?;
    }
    Some(out)
}

/// Validate and normalize a HarmonyOS SDK version for Hvigor.
///
/// Legacy releases such as `6.1.1(24)` and bare API levels below API 26 are
/// accepted, while API 26+ uses unified `major.minor.patch` versions.
/// A unified version carrying a matching legacy API suffix can be reduced
/// losslessly; mixed forms that disagree on the API level are rejected.
fn harmony_sdk(value: &str, level: u32) -> Option<serde_json::Value> {
    if value.bytes().all(|b| b.is_ascii_digit()) {
        return (level < 26).then(|| json!(level));
    }
    if let Some((release, suffix)) = value.split_once('(') {
        let api = suffix.strip_suffix(')')?.parse::<u32>().ok()?;
        let [major, minor, patch] = numeric_components(release)?;
        if api != level || minor > 99 || patch > 99 {
            return None;
        }
        if major < 26 {
            return ((1..=9).contains(&major) && minor <= 9 && patch <= 9 && level < 26)
                .then(|| json!(value));
        }
        return (major <= 99 && level == major).then(|| json!(release));
    }
    let [major, minor, patch] = numeric_components(value)?;
    if (26..=99).contains(&major) && minor <= 99 && patch <= 99 && level == major {
        Some(json!(value))
    } else {
        None
    }
}

fn valid_identifier(name: &str) -> bool {
    name.len() <= 64
        && name.starts_with(|c: char| c.is_ascii_alphabetic())
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

pub(crate) fn validate(config: &NewProjectConfig) -> Result<(), ProjectInputError> {
    use ProjectInputError::*;
    let name = &config.project_name;
    if name.is_empty()
        || name.len() > 128
        || name.trim() != name
        || name.starts_with('.')
        || name.ends_with('.')
        || name.contains("..")
        || name
            .chars()
            .any(|c| !(c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | ' ')))
    {
        return Err(Name);
    }
    if !(3..=128).contains(&config.bundle_name.len())
        || !config.bundle_name.contains('.')
        || !config.bundle_name.split('.').all(valid_identifier)
    {
        return Err(Bundle);
    }
    let dir = &config.parent_dir;
    if dir.as_os_str().is_empty()
        || dir.components().any(|c| c == Component::ParentDir)
        || dir
            .ancestors()
            .find(|p| p.exists())
            .is_some_and(|p| !p.is_dir())
    {
        return Err(Location);
    }
    let folder = config.options.directory_name.as_ref().unwrap_or(name);
    if folder.is_empty()
        || folder.contains(['/', '\\', ':'])
        || folder.contains(char::is_control)
        || !matches!(
            Path::new(folder).components().next(),
            Some(Component::Normal(_))
        )
    {
        return Err(Location);
    }
    match dir.join(folder).symlink_metadata() {
        Ok(_) => return Err(Occupied),
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(Location),
        Err(_) => {}
    }
    let opts = &config.options;
    if !valid_identifier(&opts.module_name)
        || matches!(
            opts.module_name.to_ascii_lowercase().as_str(),
            "appscope"
                | "native"
                | "hvigor"
                | "oh_modules"
                | "node_modules"
                | "build"
                | "con"
                | "prn"
                | "aux"
                | "nul"
        )
    {
        return Err(Module);
    }
    let compile = api(&opts.compile_sdk).ok_or(Sdk)?;
    let compatible = api(&opts.compatible_sdk).ok_or(Sdk)?;
    if compatible < 4
        || compatible > compile
        || !matches!(opts.runtime_os.as_str(), "HarmonyOS" | "OpenHarmony")
        || (opts.runtime_os == "HarmonyOS"
            && (harmony_sdk(&opts.compile_sdk, compile).is_none()
                || harmony_sdk(&opts.compatible_sdk, compatible).is_none()))
    {
        return Err(Sdk);
    }
    if (opts.model == ProjectModel::Fa
        && (config.template != ProjectTemplateKind::EmptyAbility || compatible > 9))
        || (opts.model == ProjectModel::Stage && compatible < 9)
    {
        return Err(Model);
    }
    if opts.device_types.is_empty()
        || opts
            .device_types
            .iter()
            .enumerate()
            .any(|(i, d)| opts.device_types[..i].contains(d))
    {
        return Err(Devices);
    }
    if (opts.runtime_os == "OpenHarmony"
        && compile >= 26
        && opts
            .model_version
            .split('.')
            .next()
            .and_then(|v| v.parse::<u32>().ok())
            .is_none_or(|n| n < 6))
        || [&opts.model_version, &opts.hypium_version]
            .iter()
            .any(|v| !version(v) || v.split('.').count() != 3)
        || opts.node_version.as_deref().is_some_and(|v| !version(v))
        || (config.template == ProjectTemplateKind::CangjieInterop
            && !version(&opts.cangjie_version))
        || (config.template == ProjectTemplateKind::NativeCpp
            && !ProjectOptions::is_supported_cpp_standard(opts.cpp_std))
    {
        return Err(Version);
    }
    Ok(())
}
pub(crate) fn sanitize_crate_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push('_');
        }
    }
    let trimmed = out.trim_matches('_').to_owned();
    if trimmed.is_empty() {
        "ohos_native".to_owned()
    } else if trimmed.bytes().next().is_some_and(|b| b.is_ascii_digit()) {
        format!("app_{trimmed}")
    } else {
        trimmed
    }
}

fn write_template_file(
    task: &TaskContext,
    root: &Path,
    rel: &str,
    content: &str,
) -> CoreResult<()> {
    task.check()?;
    let full = root.join(rel);
    if let Some(parent) = full.parent() {
        fs::create_dir_all(parent).map_err(|err| {
            CoreError::ProcessFailed(format!(
                "failed to create directory {}: {err}",
                parent.display()
            ))
        })?;
    }
    fs::File::create_new(&full)
        .and_then(|mut f| f.write_all(content.as_bytes()))
        .map_err(|err| {
            CoreError::ProcessFailed(format!("failed to write {}: {err}", full.display()))
        })
}

fn write_json(
    task: &TaskContext,
    root: &Path,
    path: &str,
    value: serde_json::Value,
) -> CoreResult<()> {
    write_template_file(task, root, path, &format!("{value:#}\n"))
}

fn scaffold_template_files(
    root: &Path,
    config: &NewProjectConfig,
    source: Option<&str>,
    task: &TaskContext,
) -> CoreResult<()> {
    let opts = &config.options;
    let project_name = &config.project_name;
    let template = config.template;
    let name = &opts.module_name;
    let module = &root.join(name);
    let devices: Vec<_> = opts
        .device_types
        .iter()
        .map(|d| {
            if opts.runtime_os == "OpenHarmony" && d.id() == "phone" {
                "default"
            } else {
                d.id()
            }
        })
        .collect();
    let atomic = template == ProjectTemplateKind::AtomicService;
    let widget = template == ProjectTemplateKind::ServiceWidget;
    let fa = opts.model == ProjectModel::Fa;
    let cpp = template == ProjectTemplateKind::NativeCpp;
    for (path, content) in hvigor::root_files(&opts.model_version) {
        write_template_file(task, root, path, &content)?;
    }
    write_template_file(task, module, ".gitignore", hvigor::MODULE_IGNORE)?;
    write_template_file(task, module, "hvigorfile.ts", &hvigor::script("hapTasks"))?;
    if let Some(node) = &opts.node_version {
        write_template_file(task, root, ".nvmrc", &format!("{node}\n"))?;
    }
    write_json(
        task,
        root,
        "oh-package.json5",
        json!({
            "modelVersion":opts.model_version,"name":project_name,"version":"1.0.0","description":"Open-DevEco HarmonyOS project",
            "dependencies":{},"devDependencies":{"@ohos/hypium":opts.hypium_version}
        }),
    )?;
    let sdk = |value: &str| {
        let level = api(value).expect("validated SDK");
        if opts.runtime_os == "OpenHarmony" {
            open_sdk(value, level)
        } else {
            harmony_sdk(value, level).expect("validated SDK")
        }
    };
    let mut product = json!({
        "name": "default", "compatibleSdkVersion": sdk(&opts.compatible_sdk), "runtimeOS": opts.runtime_os
    });
    if opts.runtime_os == "OpenHarmony" && api(&opts.compile_sdk).is_some_and(|api| api >= 26) {
        product["targetSdkVersion"] = sdk(&opts.compile_sdk);
    }
    // The default compatibility floor is portable. Pinning the compiler to
    // that same fallback SDK prevents sync on newer bundled SDKs.
    let defaults = open_deveco_core::ProjectOptions::default();
    if fa
        || opts.runtime_os == "OpenHarmony"
        || opts.compile_sdk != defaults.compile_sdk
        || opts.compatible_sdk != defaults.compatible_sdk
    {
        product["compileSdkVersion"] = sdk(&opts.compile_sdk);
    }
    write_json(
        task,
        root,
        "build-profile.json5",
        json!({
            "app":{"signingConfigs":[],"buildModeSet":[{"name":"debug"},{"name":"release"}],
                "products":[product]},
            "modules":[{"name":name,"srcPath":format!("./{name}"),"targets":[{"name":"default","applyToProducts":["default"]}]}]
        }),
    )?;
    let mut app = json!({"bundleName":config.bundle_name,"vendor":"example","versionCode":1000000,
        "versionName":"1.0.0","icon":"$media:app_icon","label":"$string:app_name"});
    if atomic {
        app["bundleType"] = json!("atomicService");
    }
    write_json(task, root, "AppScope/app.json5", json!({"app":app}))?;
    write_template_file(
        task,
        root,
        "AppScope/resources/base/media/app_icon.svg",
        include_str!("../../../../assets/app-icon.svg"),
    )?;
    write_json(
        task,
        root,
        "AppScope/resources/base/element/string.json",
        json!({"string":[{"name":"app_name","value":project_name}]}),
    )?;
    let mut build = json!({});
    let mut deps = json!({});
    if cpp {
        build["externalNativeOptions"] = json!({"path":"./src/main/cpp/CMakeLists.txt","arguments":"",
            "cppFlags":cpp_standard_flag(opts.cpp_std),"abiFilters":["arm64-v8a"]});
        deps[format!("lib{name}.so")] = json!(format!("file:./src/main/cpp/types/lib{name}"));
    }
    write_json(
        task,
        module,
        "build-profile.json5",
        hvigor::profile(if fa { "faMode" } else { "stageMode" }, "default", build),
    )?;
    write_json(
        task,
        module,
        "oh-package.json5",
        json!({"name":name,"version":"1.0.0","description":"Entry module","main":"","dependencies":deps}),
    )?;
    let greeting = opts.greeting.as_deref().unwrap_or("Hello World");
    if fa {
        let legacy_app = json!({
            "bundleName": config.bundle_name,
            "vendor": "example",
            "version": {"code": 1000000, "name": "1.0.0"},
            "apiVersion": {"compatible": api(&opts.compatible_sdk), "target": api(&opts.compile_sdk)}
        });
        write_json(
            task,
            module,
            "src/main/config.json",
            json!({
                "app":legacy_app,
                "deviceConfig":{},
                "module":{"package":format!("{}.{name}",config.bundle_name),"deviceType":devices,
                    "distro":{"moduleName":name,"moduleType":"entry","deliveryWithInstall":true},
                    "abilities":[{"name":"MainAbility","srcLanguage":"js","type":"page","visible":true,
                        "skills":[{"entities":["entity.system.home"],"actions":["action.system.home"]}]}],
                    "js":[{"name":"default","pages":["pages/index/index"]}]}
            }),
        )?;
        write_json(
            task,
            module,
            "src/ohosTest/config.json",
            json!({
                "app":legacy_app,
                "deviceConfig":{},
                "module":{"package":format!("{}.{name}_test",config.bundle_name),"deviceType":devices,
                    "distro":{"moduleName":format!("{name}_test"),"moduleType":"feature","deliveryWithInstall":true}}
            }),
        )?;
        write_template_file(
            task,
            module,
            "src/ohosTest/js/test/List.test.js",
            "export default function testsuite() {\n}\n",
        )?;
        write_template_file(
            task,
            module,
            "src/main/js/default/app.js",
            "export default {};\n",
        )?;
        write_template_file(
            task,
            module,
            "src/main/js/default/pages/index/index.hml",
            "<div><text>{{message}}</text></div>\n",
        )?;
        return write_template_file(
            task,
            module,
            "src/main/js/default/pages/index/index.js",
            &format!(
                "export default {{ data: {{ message: {} }} }};\n",
                json!(greeting)
            ),
        );
    }

    for (path, content) in hvigor::stage_tests(name, &devices) {
        write_template_file(task, module, path, &content)?;
    }
    write_template_file(
        task,
        module,
        "src/main/resources/base/element/string.json",
        "{\n  \"string\": [\n    {\n      \"name\": \"module_desc\",\n      \"value\": \"entry module\"\n    },\n    {\n      \"name\": \"EntryAbility_desc\",\n      \"value\": \"Main ability\"\n    },\n    {\n      \"name\": \"EntryAbility_label\",\n      \"value\": \"Main\"\n    }\n  ]\n}\n",
    )?;

    write_template_file(
        task,
        module,
        "src/main/resources/base/element/color.json",
        "{\n  \"color\": [\n    {\n      \"name\": \"start_window_background\",\n      \"value\": \"#FFFFFF\"\n    }\n  ]\n}\n",
    )?;

    write_template_file(
        task,
        module,
        "src/main/resources/base/profile/main_pages.json",
        "{\n  \"src\": [\n    \"pages/Index\"\n  ]\n}\n",
    )?;

    write_template_file(
        task,
        module,
        "src/main/ets/entryability/EntryAbility.ets",
        &crate::scaffold::ui_ability("EntryAbility", "pages/Index"),
    )?;

    let mut descriptor = json!({
        "name":name,"type":"entry","description":"$string:module_desc","mainElement":"EntryAbility",
        "deviceTypes":devices,"deliveryWithInstall":true,"installationFree":atomic,"pages":"$profile:main_pages",
        "abilities":[{"name":"EntryAbility","srcEntry":"./ets/entryability/EntryAbility.ets","description":"$string:EntryAbility_desc",
            "label":"$string:EntryAbility_label","icon":"$media:app_icon","startWindowIcon":"$media:app_icon",
            "startWindowBackground":"$color:start_window_background","exported":true,
            "skills":[{"entities":["entity.system.home"],"actions":["ohos.want.action.home"]}]}]
    });
    if atomic || widget {
        descriptor["extensionAbilities"] = json!([{"name":"EntryFormAbility","srcEntry":"./ets/entryformability/EntryFormAbility.ets",
            "label":"$string:EntryAbility_label","description":"$string:EntryAbility_desc","type":"form",
            "metadata":[{"name":"ohos.extension.form","resource":"$profile:form_config"}]}]);
    }
    write_json(
        task,
        module,
        "src/main/module.json5",
        json!({"module":descriptor}),
    )?;

    match template {
        ProjectTemplateKind::WebAbility => {
            write_template_file(
                task,
                module,
                "src/main/resources/rawfile/index.html",
                "<!doctype html><meta charset=\"UTF-8\"><title>ArkWeb</title><h1>Hello World</h1>\n",
            )?;
            write_template_file(
                task,
                module,
                "src/main/ets/pages/Index.ets",
                "import { webview } from '@kit.ArkWeb';\n\n@Entry\n@Component\nstruct Index {\n  private controller: webview.WebviewController = new webview.WebviewController();\n\n  build() {\n    Web({ src: $rawfile('index.html'), controller: this.controller })\n  }\n}\n",
            )?;
        }
        ProjectTemplateKind::CloudProgram | ProjectTemplateKind::EmptyAbility => {
            if template == ProjectTemplateKind::CloudProgram {
                task.check()?;
                crate::cloud::starter(root, name)?;
                task.check()?;
            }
            if let Some(entry) = source {
                return write_template_file(task, module, "src/main/ets/pages/Index.ets", entry);
            }
            write_template_file(task,
                module,
                "src/main/ets/pages/Index.ets",
                &"@Entry\n@Component\nstruct Index {\n  @State message: string = 'Hello HarmonyOS';\n\n  build() {\n    Column({ space: 12 }) {\n      Text(this.message)\n        .fontSize(24)\n        .fontWeight(FontWeight.Bold)\n    }\n    .width('100%')\n    .height('100%')\n    .justifyContent(FlexAlign.Center)\n  }\n}\n".replace("'Hello HarmonyOS'",&json!(greeting).to_string()),
            )?;
        }
        ProjectTemplateKind::AtomicService | ProjectTemplateKind::ServiceWidget => {
            write_template_file(task,
                module,
                "src/main/resources/base/profile/form_config.json",
                &"{\n  \"forms\": [\n    {\n      \"name\": \"widget\",\n      \"description\": \"Atomic service card\",\n      \"src\": \"./ets/widget/pages/WidgetCard.ets\",\n      \"uiSyntax\": \"arkts\",\n      \"window\": {\n        \"designWidth\": 720,\n        \"autoDesignWidth\": true\n      },\n      \"colorMode\": \"auto\",\n      \"isDefault\": true,\n      \"updateEnabled\": false,\n      \"scheduledUpdateTime\": \"10:30\",\n      \"updateDuration\": 1,\n      \"defaultDimension\": \"2*2\",\n      \"supportDimensions\": [\"2*2\"]\n    }\n  ]\n}\n".replace("Atomic Service",if widget {"Service Widget"}else{"Atomic Service"}).replace("Atomic service card",if widget {"Service widget"}else{"Atomic service card"}),
            )?;
            write_template_file(
                task,
                module,
                "src/main/ets/entryformability/EntryFormAbility.ets",
                "import { formBindingData, FormExtensionAbility, formInfo } from '@kit.FormKit';\nimport { Want } from '@kit.AbilityKit';\n\nexport default class EntryFormAbility extends FormExtensionAbility {\n  onAddForm(_want: Want): formBindingData.FormBindingData {\n    return formBindingData.createFormBindingData({});\n  }\n\n  onUpdateForm(_formId: string): void {}\n\n  onRemoveForm(_formId: string): void {}\n\n  onAcquireFormState(_want: Want): formInfo.FormState {\n    return formInfo.FormState.READY;\n  }\n}\n",
            )?;
            write_template_file(task,
                module,
                "src/main/ets/widget/pages/WidgetCard.ets",
                &"@Entry\n@Component\nstruct WidgetCard {\n  @State title: string = 'Atomic Service Card';\n\n  build() {\n    Column({ space: 8 }) {\n      Text(this.title)\n        .fontSize(16)\n        .fontWeight(FontWeight.Medium)\n    }\n    .width('100%')\n    .height('100%')\n    .justifyContent(FlexAlign.Center)\n  }\n}\n".replace("Atomic Service",if widget {"Service Widget"}else{"Atomic Service"}).replace("Atomic service card",if widget {"Service widget"}else{"Atomic service card"}),
            )?;
            write_template_file(task,
                module,
                "src/main/ets/pages/Index.ets",
                &"@Entry\n@Component\nstruct Index {\n  @State message: string = 'Atomic Service Ready';\n\n  build() {\n    Column({ space: 12 }) {\n      Text(this.message)\n        .fontSize(22)\n        .fontWeight(FontWeight.Bold)\n    }\n    .width('100%')\n    .height('100%')\n    .justifyContent(FlexAlign.Center)\n  }\n}\n".replace("Atomic Service",if widget {"Service Widget"}else{"Atomic Service"}).replace("Atomic service card",if widget {"Service widget"}else{"Atomic service card"}),
            )?;
        }
        ProjectTemplateKind::NativeCpp => {
            for (path, text) in native_sources(name, opts.cpp_std) {
                write_template_file(task, module, &path, &text)?;
            }
            write_template_file(
                task,
                module,
                "src/main/ets/pages/Index.ets",
                &native_page(name),
            )?;
        }
        ProjectTemplateKind::RustNative => {
            for (path, text) in rust_sources(project_name) {
                write_template_file(task, root, path, &text)?;
            }
            write_template_file(
                task,
                module,
                "src/main/ets/pages/Index.ets",
                "// Build native/ with `ohpm-rs build` to generate the OpenHarmony .so library\n@Entry\n@Component\nstruct Index {\n  @State message: string = 'Rust OHOS Native';\n\n  build() {\n    Column({ space: 12 }) {\n      Text(this.message)\n        .fontSize(24)\n        .fontWeight(FontWeight.Bold)\n    }\n    .width('100%')\n    .height('100%')\n    .justifyContent(FlexAlign.Center)\n  }\n}\n",
            )?;
        }
        ProjectTemplateKind::CangjieInterop => {
            for (path, text) in cangjie_sources(name, &opts.cangjie_version) {
                write_template_file(task, module, path, &text)?;
            }
            write_template_file(
                task,
                module,
                "src/main/ets/pages/Index.ets",
                "@Entry\n@Component\nstruct Index {\n  @State message: string = 'Cangjie @Interop Ready';\n\n  build() {\n    Column({ space: 12 }) {\n      Text(this.message)\n        .fontSize(24)\n        .fontWeight(FontWeight.Bold)\n    }\n    .width('100%')\n    .height('100%')\n    .justifyContent(FlexAlign.Center)\n  }\n}\n",
            )?;
        }
    }

    Ok(())
}

pub(crate) fn rust_sources(project_name: &str) -> [(&'static str, String); 2] {
    let crate_name = sanitize_crate_name(project_name);
    [
            (
                "native/Cargo.toml",
                format!(
                    "[package]\nname = \"{crate_name}_native\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[lib]\ncrate-type = [\"cdylib\"]\n\n[dependencies]\nnapi-ohos = \"1\"\nnapi-derive-ohos = \"1\"\n"
                ),
            ),
            (
                "native/src/lib.rs",
                "use napi_derive_ohos::napi;\n\n#[napi]\npub fn add(left: i32, right: i32) -> i32 {\n    left + right\n}\n".into(),
            ),
    ]
}

pub(crate) fn cangjie_sources(name: &str, version: &str) -> [(&'static str, String); 2] {
    [
            (
                "src/main/cangjie/cjpm.toml",
                "[package]\n  cjc-version = \"0.53.13\"\n  name = \"ohos_app_cangjie_entry\"\n  version = \"1.0.0\"\n  output-type = \"dynamic\"\n\n[dependencies]\n".replace("ohos_app_cangjie_entry",&format!("ohos_app_cangjie_{name}")).replace("0.53.13",version),
            ),
            (
                "src/main/cangjie/main.cj",
                "package ohos_app_cangjie_entry\n\nimport ohos.ark_interop.*\n\n@Interop[ArkTS]\npublic func addFromCangjie(a: Int32, b: Int32): Int32 {\n    return a + b\n}\n".replace("ohos_app_cangjie_entry",&format!("ohos_app_cangjie_{name}")),
            ),
    ]
}

pub(crate) fn native_page(name: &str) -> String {
    "import testNapi from 'libentry.so';\n\n@Entry\n@Component\nstruct Index {\n  @State message: string = 'Native C++ NAPI';\n\n  build() {\n    Column({ space: 12 }) {\n      Text(this.message)\n        .fontSize(24)\n        .fontWeight(FontWeight.Bold)\n        .onClick(() => {\n          this.message = `2 + 3 = ${testNapi.add(2, 3)}`;\n        })\n    }\n    .width('100%')\n    .height('100%')\n    .justifyContent(FlexAlign.Center)\n  }\n}\n".replace("libentry.so",&format!("lib{name}.so"))
}

fn cpp_standard_flag(standard: u8) -> String {
    if standard == ProjectOptions::CPP_STANDARD_DEFAULT {
        String::new()
    } else {
        format!("-std=c++{standard}")
    }
}

pub(crate) fn native_sources(name: &str, standard: u8) -> Vec<(String, String)> {
    [
        ("src/main/cpp/CMakeLists.txt", "cmake_minimum_required(VERSION 3.16)\nproject(entry)\n\nset(NATIVERENDER_ROOT_PATH ${CMAKE_CURRENT_SOURCE_DIR})\ninclude_directories(${NATIVERENDER_ROOT_PATH})\n\nadd_library(entry SHARED napi_init.cpp)\ntarget_link_libraries(entry PUBLIC libace_napi.z.so)\n"),
        ("src/main/cpp/napi_init.cpp", "#include \"napi/native_api.h\"\n\nstatic napi_value Add(napi_env env, napi_callback_info info) {\n    size_t argc = 2;\n    napi_value args[2] = {nullptr};\n    napi_get_cb_info(env, info, &argc, args, nullptr, nullptr);\n\n    double value0 = 0.0;\n    double value1 = 0.0;\n    napi_get_value_double(env, args[0], &value0);\n    napi_get_value_double(env, args[1], &value1);\n\n    napi_value sum = nullptr;\n    napi_create_double(env, value0 + value1, &sum);\n    return sum;\n}\n\nEXTERN_C_START\nstatic napi_value Init(napi_env env, napi_value exports) {\n    napi_property_descriptor desc[] = {\n        {\"add\", nullptr, Add, nullptr, nullptr, nullptr, napi_default, nullptr}\n    };\n    napi_define_properties(env, exports, sizeof(desc) / sizeof(desc[0]), desc);\n    return exports;\n}\nEXTERN_C_END\n\nstatic napi_module demoModule = {};\n\nextern \"C\" __attribute__((constructor)) void RegisterEntryModule(void) {\n    demoModule.nm_version = 1;\n    demoModule.nm_register_func = Init;\n    demoModule.nm_modname = \"entry\";\n    napi_module_register(&demoModule);\n}\n"),
        ("src/main/cpp/types/libentry/index.d.ts", "export const add: (a: number, b: number) => number;\n"),
        ("src/main/cpp/types/libentry/oh-package.json5", "{\n  \"name\": \"libentry.so\",\n  \"types\": \"./index.d.ts\",\n  \"version\": \"1.0.0\",\n  \"description\": \"Native C++ NAPI declarations\"\n}\n"),
    ].into_iter().map(|(path,text)| {
        let mut text=text.replace("entry", name);
        if standard != ProjectOptions::CPP_STANDARD_DEFAULT && path.ends_with("CMakeLists.txt") {
            text=text.replace("cmake_minimum_required(VERSION 3.16)",&format!("cmake_minimum_required(VERSION 3.16)\nset(CMAKE_CXX_STANDARD {standard})\nset(CMAKE_CXX_STANDARD_REQUIRED ON)"));
        }
        (path.replace("entry", name), text)
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scanner::detect::project_template_hint;
    use open_deveco_core::{ProjectDevice, ProjectOptions};

    #[test]
    fn unified_openharmony_uses_a_versioned_compiler_and_a_numeric_legacy_floor() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = NewProjectConfig {
            parent_dir: dir.path().into(),
            project_name: "Reader".into(),
            bundle_name: "org.example.reader".into(),
            template: ProjectTemplateKind::EmptyAbility,
            options: ProjectOptions {
                runtime_os: "OpenHarmony".into(),
                compile_sdk: "26".into(),
                compatible_sdk: "6.1.1(24)".into(),
                ..Default::default()
            },
        };
        assert_eq!(validate(&config), Err(ProjectInputError::Version));
        config.options.model_version = "6.0.0".into();
        let project = create_project(&config).unwrap();
        let read = |path: &str| {
            serde_json::from_slice::<serde_json::Value>(&fs::read(project.root.join(path)).unwrap())
                .unwrap()
        };
        let profile = read("build-profile.json5");
        let product = &profile["app"]["products"][0];
        assert_eq!(product["compileSdkVersion"], "26.0.0");
        assert_eq!(product["targetSdkVersion"], "26.0.0");
        assert_eq!(product["compatibleSdkVersion"], 24);
        assert_eq!(open_sdk("26.0.1", 26), "26.0.1");
        assert_eq!(
            read("entry/src/main/module.json5")["module"]["deviceTypes"][0],
            "default"
        );
    }

    #[test]
    fn harmony_sdk_versions_are_validated_and_normalized_before_generation() {
        let parent = tempfile::tempdir().unwrap();
        let config = |name: &str, compile_sdk: &str, compatible_sdk: &str| NewProjectConfig {
            parent_dir: parent.path().into(),
            project_name: name.into(),
            bundle_name: format!("org.example.{}", name.to_ascii_lowercase()),
            template: ProjectTemplateKind::EmptyAbility,
            options: ProjectOptions {
                compile_sdk: compile_sdk.into(),
                compatible_sdk: compatible_sdk.into(),
                ..Default::default()
            },
        };
        let read = |root: &Path, path: &str| -> serde_json::Value {
            serde_json::from_slice(&fs::read(root.join(path)).unwrap()).unwrap()
        };

        let legacy = create_project(&config("Legacy", "6.1.1(24)", "6.1.1(24)")).unwrap();
        let profile = read(&legacy.root, "build-profile.json5");
        assert_eq!(
            profile["app"]["products"][0]["compileSdkVersion"],
            "6.1.1(24)"
        );
        assert_eq!(
            profile["app"]["products"][0]["compatibleSdkVersion"],
            "6.1.1(24)"
        );

        let unified = create_project(&config("Unified", "26.0.0", "6.1.1(24)")).unwrap();
        let profile = read(&unified.root, "build-profile.json5");
        assert_eq!(profile["app"]["products"][0]["compileSdkVersion"], "26.0.0");
        assert_eq!(
            profile["app"]["products"][0]["compatibleSdkVersion"],
            "6.1.1(24)"
        );

        let hybrid = create_project(&config("Hybrid", "26.0.0(26)", "6.1.1(24)")).unwrap();
        let profile = read(&hybrid.root, "build-profile.json5");
        assert_eq!(profile["app"]["products"][0]["compileSdkVersion"], "26.0.0");

        for (compile_sdk, compatible_sdk) in [
            ("26.0.0(24)", "6.1.1(24)"),
            ("6.1.1(26)", "6.1.1(24)"),
            ("26.0.0(27)", "6.1.1(24)"),
            ("26", "12"),
            ("26.0.0", "26.0.0(24)"),
        ] {
            let rejected = config("Rejected", compile_sdk, compatible_sdk);
            assert_eq!(validate(&rejected), Err(ProjectInputError::Sdk));
            assert!(matches!(
                create_project(&rejected),
                Err(CoreError::InvalidInput(_))
            ));
            assert!(!parent.path().join("Rejected").exists());
        }

        let mut open_harmony = config("Open", "26.0.0(26)", "6.1.1(24)");
        open_harmony.options.runtime_os = "OpenHarmony".into();
        open_harmony.options.model_version = "6.0.0".into();
        assert_eq!(validate(&open_harmony), Ok(()));
    }

    #[test]
    fn selected_compatible_and_compile_sdk_versions_are_written_and_round_trip() {
        for (compatible, expected) in [("26.0.0", "26.0.0"), ("6.1.1(24)", "6.1.1(24)")] {
            let dir = tempfile::tempdir().unwrap();
            let config = NewProjectConfig {
                parent_dir: dir.path().into(),
                project_name: "Matched".into(),
                bundle_name: "org.example.matched".into(),
                template: ProjectTemplateKind::EmptyAbility,
                options: ProjectOptions {
                    compile_sdk: "26.0.0".into(),
                    compatible_sdk: compatible.into(),
                    ..Default::default()
                },
            };
            let project = create_project(&config).unwrap();
            let profile: serde_json::Value = serde_json::from_slice(
                &fs::read(project.root.join("build-profile.json5")).unwrap(),
            )
            .unwrap();
            let product = &profile["app"]["products"][0];
            assert_eq!(product["compileSdkVersion"], "26.0.0");
            assert_eq!(product["compatibleSdkVersion"], expected);
            assert_eq!(
                project.products[0].compile_sdk_version.as_deref(),
                Some("26.0.0")
            );
            assert_eq!(
                project.products[0].compatible_sdk_version.as_deref(),
                Some(expected)
            );
        }
    }

    #[test]
    fn pure_openharmony_installs_and_project_versions_remain_numeric() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("ets")).unwrap();
        fs::write(
            dir.path().join("ets/oh-uni-package.json"),
            r#"{"apiVersion":12}"#,
        )
        .unwrap();
        let versions = crate::toolchain::project_sdk_versions(dir.path());
        assert!(
            versions
                .iter()
                .any(|sdk| sdk.installed && sdk.version == "12")
        );
        let mut config = NewProjectConfig {
            parent_dir: dir.path().into(),
            project_name: "Studio".into(),
            bundle_name: "org.example.studio".into(),
            template: ProjectTemplateKind::EmptyAbility,
            options: ProjectOptions {
                runtime_os: "OpenHarmony".into(),
                model_version: "5.1.0".into(),
                hypium_version: "1.0.21".into(),
                ..Default::default()
            },
        };
        config.options.hypium_version = "file:./local".into();
        assert_eq!(validate(&config), Err(ProjectInputError::Version));
        config.options.hypium_version = "1.0.21".into();
        let project = create_project(&config).unwrap();
        let read = |path: &str| {
            serde_json::from_slice::<serde_json::Value>(&fs::read(project.root.join(path)).unwrap())
                .unwrap()
        };
        let build = read("build-profile.json5");
        let product = &build["app"]["products"][0];
        assert_eq!(product["runtimeOS"], "OpenHarmony");
        assert_eq!(product["compileSdkVersion"], 12);
        assert_eq!(product["compatibleSdkVersion"], 12);
        assert_eq!(read("hvigor/hvigor-config.json5")["modelVersion"], "5.1.0");
        assert_eq!(read("oh-package.json5")["modelVersion"], "5.1.0");
        assert_eq!(
            read("oh-package.json5")["devDependencies"]["@ohos/hypium"],
            "1.0.21"
        );
    }

    #[test]
    fn custom_modules_round_trip_sdk_targets_and_generator_options() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("default/openharmony/ets")).unwrap();
        fs::write(
            dir.path()
                .join("default/openharmony/ets/oh-uni-package.json"),
            r#"{"apiVersion":"26"}"#,
        )
        .unwrap();
        fs::create_dir_all(dir.path().join("API12/ets")).unwrap();
        let hms = dir
            .path()
            .join("default/hms/ets/build-tools/ts-checker-hooks");
        fs::create_dir_all(&hms).unwrap();
        fs::write(
            hms.join("sdkApiVersionMap.json"),
            r#"{"24":["6.1.1(24)"],"26.0.0":["26.0.0"]}"#,
        )
        .unwrap();
        let versions = crate::toolchain::project_sdk_versions(dir.path());
        assert_eq!(
            versions
                .iter()
                .map(|v| (v.version.as_str(), v.installed))
                .collect::<Vec<_>>(),
            [("26.0.0", true), ("6.1.1(24)", false), ("5.0.0(12)", true)]
        );
        for template in ProjectTemplateKind::ALL {
            let config = NewProjectConfig {
                parent_dir: dir.path().into(),
                project_name: template.id().into(),
                bundle_name: "org.example.studio".into(),
                template,
                options: ProjectOptions {
                    module_name: "studio".into(),
                    compile_sdk: "26.0.0".into(),
                    compatible_sdk: "12".into(),
                    device_types: vec![ProjectDevice::Tablet, ProjectDevice::TwoInOne],
                    cpp_std: 20,
                    node_version: Some("22.1.0".into()),
                    cangjie_version: "1.0.0".into(),
                    greeting: Some("Hello \"world\"".into()),
                    ..Default::default()
                },
            };
            let p = create_project(&config).unwrap();
            assert_eq!(p.modules[0].name, "studio");
            let profile: serde_json::Value =
                serde_json::from_slice(&fs::read(p.root.join("build-profile.json5")).unwrap())
                    .unwrap();
            assert_eq!(
                profile["app"]["products"][0]["compatibleSdkVersion"].as_u64(),
                Some(12)
            );
            assert_eq!(p.modules[0].device_types, ["tablet", "2in1"]);
            assert_eq!(p.products[0].compile_sdk_version.as_deref(), Some("26.0.0"));
            assert_eq!(p.products[0].compatible_sdk_version.as_deref(), Some("12"));
            assert_eq!(project_template_hint(&p.root), Some(template));
            assert_eq!(validate(&config), Err(ProjectInputError::Occupied));
            let read = |path: &str| fs::read_to_string(p.root.join(path)).unwrap();
            let parse =
                |path: &str| serde_json::from_str::<serde_json::Value>(&read(path)).unwrap();
            assert!(read("hvigorfile.ts").contains("system: appTasks"));
            assert!(read("studio/hvigorfile.ts").contains("system: hapTasks"));
            assert!(read(".gitignore").contains("local.properties"));
            assert!(read("studio/.gitignore").contains("build/"));
            let hvigor = parse("hvigor/hvigor-config.json5");
            assert_eq!(
                hvigor["modelVersion"],
                parse("oh-package.json5")["modelVersion"]
            );
            assert_eq!(hvigor["dependencies"], json!({}));
            assert_eq!(p.build_modes, ["debug", "release"]);
            assert_eq!(p.modules[0].targets[1].name, "ohosTest");
            let test = parse("studio/src/ohosTest/module.json5");
            assert_eq!(test["module"]["name"], "studio_test");
            assert_eq!(test["module"]["deviceTypes"], json!(["tablet", "2in1"]));
            assert!(
                read("studio/src/ohosTest/ets/test/List.test.ets")
                    .contains("export default function")
            );
            assert_eq!(read(".nvmrc"), "22.1.0\n");
            match template {
                ProjectTemplateKind::NativeCpp => {
                    assert!(
                        read("studio/src/main/cpp/CMakeLists.txt")
                            .contains("CMAKE_CXX_STANDARD 20")
                    );
                    assert!(read("studio/oh-package.json5").contains("libstudio.so"));
                }
                ProjectTemplateKind::CangjieInterop => assert!(
                    read("studio/src/main/cangjie/cjpm.toml").contains("cjc-version = \"1.0.0\"")
                ),
                ProjectTemplateKind::CloudProgram => {
                    assert!(read("studio/src/main/ets/cloud/hello.ets").contains("invoke('hello'"));
                    assert!(
                        read("CloudProgram/cloudfunctions/hello/index.js")
                            .contains("exports.handler")
                    );
                }
                ProjectTemplateKind::EmptyAbility => assert!(
                    read("studio/src/main/ets/pages/Index.ets").contains(r#"Hello \"world\""#)
                ),
                _ => {}
            }
        }
    }

    #[test]
    fn native_cpp_toolchain_default_and_explicit_standards_match_generated_files() {
        let parent = tempfile::tempdir().unwrap();
        let config = |name: &str, cpp_std: u8| NewProjectConfig {
            parent_dir: parent.path().into(),
            project_name: name.into(),
            bundle_name: format!("org.example.{}", name.to_ascii_lowercase()),
            template: ProjectTemplateKind::NativeCpp,
            options: ProjectOptions {
                cpp_std,
                ..Default::default()
            },
        };
        let read_json = |root: &Path, path: &str| -> serde_json::Value {
            serde_json::from_slice(&fs::read(root.join(path)).unwrap()).unwrap()
        };

        let default = config("ToolchainDefault", ProjectOptions::CPP_STANDARD_DEFAULT);
        assert_eq!(validate(&default), Ok(()));
        let project = create_project(&default).unwrap();
        let profile = read_json(&project.root, "entry/build-profile.json5");
        assert_eq!(
            profile["buildOption"]["externalNativeOptions"]["cppFlags"],
            ""
        );
        let cmake =
            fs::read_to_string(project.root.join("entry/src/main/cpp/CMakeLists.txt")).unwrap();
        assert!(!cmake.contains("CMAKE_CXX_STANDARD"));
        assert!(!cmake.contains("-std=c++"));
        let reopened = detect_project(&project.root).unwrap();
        assert_eq!(reopened.modules[0].name, "entry");

        for standard in [11u8, 14, 17, 20, 23] {
            let explicit = config(&format!("Explicit{standard}"), standard);
            assert_eq!(validate(&explicit), Ok(()));
            let project = create_project(&explicit).unwrap();
            let profile = read_json(&project.root, "entry/build-profile.json5");
            assert_eq!(
                profile["buildOption"]["externalNativeOptions"]["cppFlags"],
                format!("-std=c++{standard}")
            );
            let cmake =
                fs::read_to_string(project.root.join("entry/src/main/cpp/CMakeLists.txt")).unwrap();
            assert!(cmake.contains(&format!("set(CMAKE_CXX_STANDARD {standard})")));
            assert!(cmake.contains("set(CMAKE_CXX_STANDARD_REQUIRED ON)"));
            let reopened = detect_project(&project.root).unwrap();
            assert_eq!(reopened.modules[0].name, "entry");
        }

        let invalid = config("InvalidStandard", 99);
        assert_eq!(validate(&invalid), Err(ProjectInputError::Version));
        assert!(create_project(&invalid).is_err());
        assert!(!parent.path().join("InvalidStandard").exists());
    }

    #[test]
    fn release_plan_excludes_the_generated_device_test_target() {
        use open_deveco_core::ProjectService;

        let dir = tempfile::tempdir().unwrap();
        let service = crate::ProjectManager::with_db_path(dir.path().join("state.db"));
        let project = create_project(&NewProjectConfig {
            parent_dir: dir.path().to_owned(),
            project_name: "Atlas".into(),
            bundle_name: "org.example.atlas".into(),
            template: ProjectTemplateKind::EmptyAbility,
            options: ProjectOptions::default(),
        })
        .unwrap();
        assert!(project.products[0].compile_sdk_version.is_none());
        assert_eq!(
            project.products[0].compatible_sdk_version.as_deref(),
            Some("5.0.0(12)")
        );
        assert_eq!(project.modules[0].targets[1].name, "ohosTest");
        let mut rules = service.obfuscation(&project.root, "entry", 0).unwrap();
        rules.enabled = true;
        rules.rules = "-compact\n".into();
        service.save_obfuscation(&project.root, &rules).unwrap();

        let plan = service.release_plan(&project.root, "default").unwrap();
        assert_eq!(plan.modules.len(), 1);
        assert_eq!(plan.modules[0].target, "default");
    }

    #[test]
    fn legacy_model_and_invalid_settings() {
        let dir = tempfile::tempdir().unwrap();
        let mut c = NewProjectConfig {
            parent_dir: dir.path().into(),
            project_name: "Classic".into(),
            bundle_name: "com.example.classic".into(),
            template: ProjectTemplateKind::EmptyAbility,
            options: ProjectOptions {
                model: ProjectModel::Fa,
                ..Default::default()
            },
        };
        assert_eq!(validate(&c), Err(ProjectInputError::Model));
        c.options.compatible_sdk = "8".into();
        c.options.module_name = "../escape".into();
        assert_eq!(validate(&c), Err(ProjectInputError::Module));
        c.options.module_name = "legacy".into();
        c.options.compile_sdk = "7".into();
        assert_eq!(validate(&c), Err(ProjectInputError::Sdk));
        c.options.compile_sdk = "9".into();
        c.options.device_types.clear();
        assert_eq!(validate(&c), Err(ProjectInputError::Devices));
        assert!(!dir.path().join("Classic").exists());
        c.options.device_types.push(ProjectDevice::Phone);
        for unsafe_path in ["..", "a/b", "a\\b", "/absolute", ""] {
            c.options.directory_name = Some(unsafe_path.into());
            assert_eq!(validate(&c), Err(ProjectInputError::Location));
        }
        c.options.directory_name = Some("ClassicFolder".into());
        let info = create_project(&c).unwrap();
        assert!(info.root.ends_with("ClassicFolder"));
        assert_eq!(info.name, "Classic");
        assert_eq!(info.modules[0].device_types, ["phone"]);
        assert_eq!(info.modules[0].abilities, ["MainAbility"]);
        assert!(info.root.join("legacy/src/main/config.json").is_file());
        assert!(!info.root.join("legacy/src/main/module.json5").exists());
        let module = &info.modules[0];
        assert_eq!(module.targets[1].name, "ohosTest");
        assert!(
            fs::read_to_string(module.root.join("hvigorfile.ts"))
                .unwrap()
                .contains("system: hapTasks")
        );
        let tests = module.root.join("src/ohosTest");
        assert!(tests.join("js/test/List.test.js").is_file());
        assert!(!tests.join("module.json5").exists());
        let config: serde_json::Value =
            serde_json::from_slice(&fs::read(tests.join("config.json")).unwrap()).unwrap();
        assert_eq!(config["module"]["distro"]["moduleName"], "legacy_test");
    }

    #[test]
    fn failed_project_creation_rolls_back_the_directory_and_retry_succeeds() {
        let parent = tempfile::tempdir().unwrap();
        let config = NewProjectConfig {
            project_name: "Rollback".into(),
            parent_dir: parent.path().to_owned(),
            bundle_name: "org.example.rollback".into(),
            template: ProjectTemplateKind::EmptyAbility,
            options: ProjectOptions::default(),
        };
        let root = parent.path().join("Rollback");
        let task = TaskContext::default();
        let error = with_entry_inner(&config, None, &[], &task, |root| {
            assert!(root.join("hvigorfile.ts").is_file());
            Err(CoreError::ProcessFailed("simulated write failure".into()))
        });
        assert!(error.is_err());
        assert!(
            !root.exists(),
            "incomplete project directory must be removed"
        );
        let created = create_project_with_progress(&config, &task).unwrap();
        assert!(created.root.join("hvigorfile.ts").is_file());
        task.cancel();
        let cancelled = NewProjectConfig {
            project_name: "Cancelled".into(),
            ..config.clone()
        };
        assert!(create_project_with_progress(&cancelled, &task).is_err());
        assert!(!parent.path().join("Cancelled").exists());
    }

    #[test]
    fn custom_template_keeps_the_entry_inside_the_generated_module() {
        let parent = tempfile::tempdir().unwrap();
        let mut cfg = NewProjectConfig {
            project_name: "Atlas".into(),
            parent_dir: parent.path().to_owned(),
            template: ProjectTemplateKind::EmptyAbility,
            bundle_name: "org.example.atlas".into(),
            options: ProjectOptions {
                module_name: "studio".into(),
                ..ProjectOptions::default()
            },
        };
        let entry = "@Entry\n@Component\nstruct Index { build(){ Text('Atlas') } }";
        cfg.options.model = ProjectModel::Fa;
        cfg.options.compatible_sdk = "9".into();
        assert!(with_entry(&cfg, Some(entry)).is_err());
        assert!(!cfg.parent_dir.join(&cfg.project_name).exists());
        cfg.options.model = ProjectModel::Stage;
        cfg.options.compatible_sdk = cfg.options.compile_sdk.clone();
        let info = with_entry(&cfg, Some(entry)).unwrap();
        assert_eq!(
            fs::read_to_string(info.root.join("studio/src/main/ets/pages/Index.ets")).unwrap(),
            entry
        );
        assert!(with_entry(&cfg, Some("replacement")).is_err());
    }

    #[test]
    fn multi_file_template_applies_files_after_the_base_scaffold() {
        let parent = tempfile::tempdir().unwrap();
        let config = NewProjectConfig {
            project_name: "Multi".into(),
            parent_dir: parent.path().to_owned(),
            template: ProjectTemplateKind::EmptyAbility,
            bundle_name: "org.example.multi".into(),
            options: ProjectOptions::default(),
        };
        let files = vec![
            (
                "entry/src/main/ets/pages/Index.ets".to_owned(),
                "// plugin generated".to_owned(),
            ),
            (
                "feature/src/main/ets/Feature.ets".to_owned(),
                "export const feature = true;".to_owned(),
            ),
        ];
        let task = TaskContext::default();
        let info = with_entry_files_progress(&config, None, &files, &task).unwrap();
        assert_eq!(
            fs::read_to_string(info.root.join("entry/src/main/ets/pages/Index.ets")).unwrap(),
            "// plugin generated"
        );
        assert_eq!(
            fs::read_to_string(info.root.join("feature/src/main/ets/Feature.ets")).unwrap(),
            "export const feature = true;"
        );
        let bad = vec![("../escape.ets".to_owned(), "x".to_owned())];
        let rejected = NewProjectConfig {
            project_name: "Rejected".into(),
            ..config
        };
        assert!(with_entry_files_progress(&rejected, None, &bad, &task).is_err());
        assert!(!parent.path().join("Rejected").exists());
    }

    #[test]
    fn scaffold_files_create_nested_directories_and_refuse_existing_paths() {
        let root = tempfile::tempdir().unwrap();
        let root_path = root.path().canonicalize().unwrap();
        let files = vec![
            (
                "feature/src/main/ets/Feature.ets".to_owned(),
                "export class Feature {}".to_owned(),
            ),
            (
                "feature/module.json5".to_owned(),
                "{ \"module\": { \"name\": \"feature\" } }".to_owned(),
            ),
        ];
        create_scaffold_files(&root_path, &files).unwrap();
        assert_eq!(
            fs::read_to_string(root_path.join("feature/src/main/ets/Feature.ets")).unwrap(),
            "export class Feature {}"
        );
        assert!(create_scaffold_files(&root_path, &files).is_err());
        let conflict = vec![
            ("fresh/One.ets".to_owned(), "one".to_owned()),
            ("feature/module.json5".to_owned(), "changed".to_owned()),
        ];
        assert!(create_scaffold_files(&root_path, &conflict).is_err());
        assert!(
            !root_path.join("fresh/One.ets").exists(),
            "invalid batch must be rejected before writing"
        );
        let bad = vec![("/absolute.ets".to_owned(), "x".to_owned())];
        assert!(create_scaffold_files(&root_path, &bad).is_err());
    }
}
