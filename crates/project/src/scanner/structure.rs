//! Project Structure works on a bounded set of JSON5 manifests. The editor
//! sees names and bindings only, never signing credentials or file bodies.
use super::changes::{Change, commit, invalid, io};
use open_deveco_core::{
    ArkOptions, CoreResult, ExternalNativeOptions, ModuleBuildOptions, NativeLibOptions,
    ProductInfo, ProjectService, ProjectStructureSnapshot as Snapshot, StructureModule,
    StructureTarget,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Component, Path, PathBuf};

const PROFILE: &str = "build-profile.json5";
const SCOPE: &str = "AppScope/app.json5";
const PACKAGE: &str = "oh-package.json5";
const SCOPES: [&str; 3] = ["dependencies", "devDependencies", "dynamicDependencies"];
const GROUPS: [&str; 2] = ["dependencies", "dynamicDependencies"];

struct Document {
    text: String,
    data: Value,
}
struct Workspace {
    root: PathBuf,
    docs: BTreeMap<PathBuf, Document>,
}
impl Workspace {
    fn path(&self, relative: &Path) -> CoreResult<PathBuf> {
        if relative.as_os_str().is_empty()
            || relative
                .components()
                .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
        {
            return Err(invalid("Expected a relative path inside the project"));
        }
        let mut p = self.root.clone();
        for component in relative.components() {
            if let Component::Normal(name) = component {
                p.push(name);
                match p.symlink_metadata() {
                    Ok(m) if m.is_symlink() => {
                        return Err(invalid("Linked project structure path"));
                    }
                    Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(io(e)),
                    _ => {}
                }
            }
        }
        Ok(p)
    }

    fn load(&mut self, relative: impl AsRef<Path>, optional: bool) -> CoreResult<Value> {
        let p = self.path(relative.as_ref())?;
        if let Some(doc) = self.docs.get(&p) {
            return Ok(doc.data.clone());
        }
        if optional && !p.try_exists().map_err(io)? {
            return Ok(Value::Null);
        }
        let meta = p.metadata().map_err(io)?;
        if !meta.is_file() || meta.len() > 8 * 1024 * 1024 {
            return Err(invalid("Expected a project manifest under 8 MiB"));
        }
        let text = fs::read_to_string(&p).map_err(io)?;
        let data: Value = json5::from_str(&text)
            .map_err(|_| invalid(format!("Invalid JSON5 in {}", relative.as_ref().display())))?;
        if !data.is_object() {
            return Err(invalid("Expected a JSON5 object"));
        }
        self.docs.insert(
            p,
            Document {
                text,
                data: data.clone(),
            },
        );
        Ok(data)
    }

    fn descriptor(&mut self, source: &str) -> CoreResult<(PathBuf, Value)> {
        let dir = Path::new(source).join("src/main");
        let mut path = dir.join("module.json5");
        let mut data = self.load(&path, true)?;
        if data.is_null() {
            path = dir.join("config.json");
            data = self.load(&path, true)?;
        }
        Ok((path, data))
    }

    fn revision(&self) -> String {
        let mut digest = Sha256::new();
        for (path, doc) in &self.docs {
            digest.update(path.as_os_str().as_encoded_bytes());
            digest.update([0]);
            digest.update(Sha256::digest(doc.text.as_bytes()));
        }
        format!("{:x}", digest.finalize())
    }

    fn plan(
        &self,
        relative: impl AsRef<Path>,
        next: &Value,
        changes: &mut Vec<Change>,
    ) -> CoreResult<()> {
        let path = self.path(relative.as_ref())?;
        let doc = self
            .docs
            .get(&path)
            .ok_or_else(|| invalid("Missing project manifest"))?;
        if doc.data != *next {
            let patched =
                open_deveco_json5_edit::patch(&doc.text, &doc.data, next).map_err(invalid)?;
            changes.push(Change {
                path,
                original: Some(doc.text.clone()),
                next: patched,
            });
        }
        Ok(())
    }
}

fn array(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn string(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}
fn name(v: &Value) -> String {
    string(&v["name"]).unwrap_or_default()
}
fn string_list(v: &Value) -> Vec<String> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(string)
        .collect()
}
fn string_or_list(v: &Value) -> Vec<String> {
    match v {
        Value::String(s) if !s.is_empty() => vec![s.clone()],
        Value::Array(_) => string_list(v),
        _ => Vec::new(),
    }
}
fn parse_build_option(v: &Value) -> ModuleBuildOptions {
    let native = &v["externalNativeOptions"];
    let compression = &v["resOptions"]["compression"]["media"]["enable"];
    let ark = &v["arkOptions"];
    let runtime = &ark["runtimeOnly"];
    let native_lib = &v["nativeLib"];
    ModuleBuildOptions {
        debuggable: v["debuggable"].as_bool(),
        external_native: ExternalNativeOptions {
            path: string(&native["path"]).unwrap_or_default(),
            abi_filters: string_list(&native["abiFilters"]),
            cpp_flags: string(&native["cppFlags"]).unwrap_or_default(),
            arguments: match &native["arguments"] {
                Value::String(s) => s.clone(),
                Value::Array(_) => string_list(&native["arguments"]).join(" "),
                _ => String::new(),
            },
        },
        res_compression: compression.as_bool(),
        ark: ArkOptions {
            types: string_list(&ark["types"]),
            runtime_only_sources: string_list(&runtime["sources"]),
            runtime_only_packages: string_list(&runtime["packages"]),
            runtime_only_exclude_packages: string_list(&runtime["excludePackages"]),
            branch_elimination: ark["branchElimination"].as_bool(),
            rule_files: string_or_list(&ark["obfuscation"]["ruleOptions"]["files"]),
            consumer_files: string_or_list(&ark["obfuscation"]["consumerFiles"]),
        },
        workers: string_list(&v["sourceOption"]["workers"]),
        native_lib: NativeLibOptions {
            abi_filters: string_list(&native_lib["filter"]["abiFilters"]),
            excludes: string_list(&native_lib["filter"]["excludes"]),
            debug_symbol_strip: native_lib["debugSymbol"]["strip"].as_bool(),
            header_paths: string_or_list(&native_lib["headerPath"]),
        },
    }
}
fn parse_target(
    name: String,
    apply_to_products: Vec<String>,
    detail: Option<&Value>,
) -> StructureTarget {
    let detail = detail.unwrap_or(&Value::Null);
    StructureTarget {
        name,
        apply_to_products,
        source_pages: string_list(&detail["source"]["pages"]),
        source_abilities: detail["source"]["abilities"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|a| string(a).or_else(|| string(&a["name"])))
            .collect(),
        resource_directories: string_list(&detail["resource"]["directories"]),
        runtime_os: string(&detail["runtimeOS"]),
        device_types: string_list(&detail["config"]["deviceType"]),
    }
}
fn dependency(spec: &Value, source: &str, modules: &[StructureModule]) -> Option<String> {
    let spec = spec.as_str()?;
    if let Some(module) = spec.strip_prefix("@module:") {
        return modules
            .iter()
            .find(|v| v.name == module)
            .map(|v| v.name.clone());
    }
    let path = spec.strip_prefix("file:")?;
    let mut target = PathBuf::from(source);
    for part in Path::new(path).components() {
        match part {
            Component::Normal(x) => target.push(x),
            Component::CurDir => {}
            Component::ParentDir => {
                if !target.pop() {
                    return None;
                }
            }
            _ => return None,
        }
    }
    modules
        .iter()
        .find(|m| {
            Path::new(m.source.trim_start_matches("./"))
                == target.strip_prefix(".").unwrap_or(&target)
        })
        .map(|m| m.name.clone())
}

fn load(root: &Path) -> CoreResult<(Workspace, Snapshot)> {
    let mut w = Workspace {
        root: root.canonicalize().map_err(io)?,
        docs: BTreeMap::new(),
    };
    let profile = w.load(PROFILE, false)?;
    super::validate_build_profile(&profile)?;
    let app = &profile["app"];
    let scope = w.load(SCOPE, true)?;
    let package = w.load(PACKAGE, true)?;
    let packages = SCOPES
        .into_iter()
        .map(|key| {
            let rows = package[key]
                .as_object()
                .into_iter()
                .flatten()
                .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
                .collect();
            (key.to_owned(), rows)
        })
        .collect();
    let mode_set = app.get("buildModeSet").unwrap_or(&profile["buildModeSet"]);
    let mut build_mode_options = BTreeMap::new();
    for mode in array(mode_set) {
        let options = parse_build_option(&mode["buildOption"]);
        if options != ModuleBuildOptions::default() {
            build_mode_options.insert(name(mode), options);
        }
    }
    let mut draft = Snapshot {
        packages,
        bundle_name: string(&scope["app"]["bundleName"]).unwrap_or_default(),
        version_code: string(&scope["app"]["versionCode"]),
        version_name: string(&scope["app"]["versionName"]),
        vendor: string(&scope["app"]["vendor"]),
        products: array(&app["products"])
            .iter()
            .map(|p| ProductInfo {
                name: name(p),
                signing_config: string(&p["signingConfig"]),
                bundle_name: string(&p["bundleName"]),
                runtime_os: string(&p["runtimeOS"]),
                target_sdk_version: string(&p["targetSdkVersion"]),
                compile_sdk_version: string(&p["compileSdkVersion"]),
                compatible_sdk_version: string(&p["compatibleSdkVersion"]),
            })
            .collect(),
        build_modes: array(mode_set).iter().map(name).collect(),
        build_mode_options,
        signing_configs: array(&app["signingConfigs"]).iter().map(name).collect(),
        modules: array(&profile["modules"])
            .iter()
            .map(|m| StructureModule {
                name: name(m),
                source: string(&m["srcPath"]).unwrap_or_else(|| format!("./{}", name(m))),
                targets: array(&m["targets"])
                    .iter()
                    .map(|t| {
                        let target = name(t);
                        let apply_to_products = array(&t["applyToProducts"])
                            .iter()
                            .filter_map(string)
                            .collect();
                        parse_target(target, apply_to_products, None)
                    })
                    .collect(),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    let modules = draft.modules.clone();
    for m in &mut draft.modules {
        let (_, descriptor) = w.descriptor(&m.source)?;
        m.kind = string(&descriptor["module"]["type"])
            .or_else(|| string(&descriptor["module"]["distro"]["moduleType"]))
            .unwrap_or_default();
        let profile = w.load(Path::new(&m.source).join(PROFILE), true)?;
        m.api_type = string(&profile["apiType"]).unwrap_or_default();
        m.build_option = parse_build_option(&profile["buildOption"]);
        let module_targets = array(&profile["targets"]);
        for target in &mut m.targets {
            if let Some(detail) = module_targets.iter().find(|t| name(t) == target.name) {
                *target = parse_target(
                    target.name.clone(),
                    target.apply_to_products.clone(),
                    Some(detail),
                );
            }
        }
        for detail in module_targets {
            let target = name(detail);
            if !m.targets.iter().any(|t| t.name == target) {
                m.targets
                    .push(parse_target(target, Vec::new(), Some(detail)));
            }
        }
        let dir = w.path(&Path::new(&m.source).join("src/main"))?;
        m.language = [
            ("ets", "ArkTS"),
            ("js", "JS"),
            ("cpp", "C++"),
            ("cangjie", "Cangjie"),
            ("rust", "Rust"),
        ]
        .iter()
        .filter(|(path, _)| dir.join(path).is_dir())
        .map(|(_, label)| *label)
        .collect::<Vec<_>>()
        .join(", ");
        let pkg = w.load(Path::new(&m.source).join("oh-package.json5"), true)?;
        for group in SCOPES {
            let rows = pkg[group]
                .as_object()
                .into_iter()
                .flatten()
                .filter(|(_, v)| dependency(v, &m.source, &modules).is_none())
                .filter_map(|(name, v)| Some((name.clone(), v.as_str()?.to_owned())))
                .collect();
            m.packages.insert(group.into(), rows);
        }
        for group in GROUPS {
            if let Some(deps) = pkg[group].as_object() {
                for spec in deps.values() {
                    if let Some(n) = dependency(spec, &m.source, &modules)
                        && !m.dependencies.contains(&n)
                    {
                        m.dependencies.push(n);
                    }
                }
            }
        }
    }
    draft.revision = w.revision();
    Ok((w, draft))
}

pub(crate) fn read(root: &Path) -> CoreResult<Snapshot> {
    load(root).map(|(_, d)| d)
}

fn unique<'a>(names: impl Iterator<Item = &'a str>) -> CoreResult<()> {
    let mut used = BTreeSet::new();
    for n in names {
        if n.trim() != n || n.is_empty() || n.contains(['\n', '\r', '\0']) || !used.insert(n) {
            return Err(invalid("Missing or duplicate project structure name"));
        }
    }
    Ok(())
}

const ABIS: [&str; 3] = ["arm64-v8a", "armeabi-v7a", "x86_64"];

fn safe_path(value: &str) -> bool {
    if value.is_empty() || value.trim() != value || value.contains(['\\', '\0', '\r', '\n']) {
        return false;
    }
    let path = Path::new(value);
    !path.is_absolute()
        && !path.components().any(|c| {
            matches!(
                c,
                Component::Prefix(_) | Component::RootDir | Component::ParentDir
            )
        })
}
fn safe_text(value: &str) -> bool {
    !value.trim().is_empty() && !value.contains(['\0', '\r', '\n'])
}
fn validate_paths<'a>(values: impl Iterator<Item = &'a String>) -> CoreResult<()> {
    if values.into_iter().any(|v| !safe_path(v)) {
        return Err(invalid("Expected a project-relative path"));
    }
    Ok(())
}
fn validate_build_option(options: &ModuleBuildOptions, label: &str) -> CoreResult<()> {
    let native = &options.external_native;
    if !native.path.is_empty() && !safe_path(&native.path) {
        return Err(invalid(format!("{label}: invalid CMake path")));
    }
    for abi in native
        .abi_filters
        .iter()
        .chain(options.native_lib.abi_filters.iter())
    {
        if !ABIS.contains(&abi.as_str()) {
            return Err(invalid(format!("{label}: invalid ABI filter: {abi}")));
        }
    }
    for flags in [&native.cpp_flags, &native.arguments] {
        if flags.contains(['\0', '\r', '\n']) {
            return Err(invalid(format!("{label}: invalid native flags")));
        }
    }
    if options.ark.types.iter().any(|v| !safe_text(v)) {
        return Err(invalid(format!("{label}: invalid custom type")));
    }
    validate_paths(options.ark.rule_files.iter())?;
    validate_paths(options.ark.consumer_files.iter())?;
    validate_paths(options.workers.iter())?;
    validate_paths(options.native_lib.excludes.iter())?;
    validate_paths(options.native_lib.header_paths.iter())?;
    for values in [
        &options.ark.runtime_only_sources,
        &options.ark.runtime_only_packages,
        &options.ark.runtime_only_exclude_packages,
    ] {
        if values.iter().any(|v| !safe_text(v)) {
            return Err(invalid(format!("{label}: invalid runtime-only option")));
        }
    }
    Ok(())
}
fn validate_target(target: &StructureTarget, label: &str) -> CoreResult<()> {
    validate_paths(target.source_pages.iter())?;
    validate_paths(target.resource_directories.iter())?;
    if target.source_abilities.iter().any(|v| !safe_text(v)) {
        return Err(invalid(format!("{label}: invalid ability name")));
    }
    if target.device_types.iter().any(|v| !safe_text(v)) {
        return Err(invalid(format!("{label}: invalid device type")));
    }
    if let Some(runtime) = &target.runtime_os
        && !matches!(runtime.as_str(), "HarmonyOS" | "OpenHarmony")
    {
        return Err(invalid(format!("{label}: invalid runtime OS")));
    }
    Ok(())
}

fn validate(d: &Snapshot) -> CoreResult<()> {
    unique(d.products.iter().map(|p| p.name.as_str()))?;
    unique(d.modules.iter().map(|m| m.name.as_str()))?;
    unique(d.build_modes.iter().map(String::as_str))?;
    for (mode, options) in &d.build_mode_options {
        if !d.build_modes.contains(mode) {
            return Err(invalid(format!("Unknown build mode options: {mode}")));
        }
        validate_build_option(options, mode)?;
    }
    for p in &d.products {
        if let Some(config) = &p.signing_config
            && !config.is_empty()
            && !d.signing_configs.contains(config)
        {
            return Err(invalid(format!("Unknown signing configuration: {config}")));
        }
        if let Some(value) = &p.target_sdk_version {
            let target = super::templates::api(value)
                .filter(|n| *n > 0)
                .ok_or_else(|| invalid("Invalid target SDK"))?;
            let minimum = p
                .compatible_sdk_version
                .as_deref()
                .and_then(super::templates::api);
            let maximum = p
                .compile_sdk_version
                .as_deref()
                .and_then(super::templates::api);
            if minimum.is_some_and(|min| target < min) || maximum.is_some_and(|max| target > max) {
                return Err(invalid(
                    "Target SDK must be between compatible and compile SDK",
                ));
            }
        }
        if let (Some(target), Some(minimum)) = (
            p.compile_sdk_version
                .as_deref()
                .and_then(super::templates::api),
            p.compatible_sdk_version
                .as_deref()
                .and_then(super::templates::api),
        ) && minimum > target
        {
            return Err(invalid("Compatible SDK exceeds compile SDK"));
        }
    }
    let mut edges = BTreeMap::new();
    for m in &d.modules {
        unique(m.targets.iter().map(|t| t.name.as_str()))?;
        unique(m.dependencies.iter().map(String::as_str))?;
        for t in &m.targets {
            for product in &t.apply_to_products {
                if !d.products.iter().any(|p| p.name == *product) {
                    return Err(invalid(format!("Unknown target product: {product}")));
                }
            }
        }
        validate_build_option(&m.build_option, &m.name)?;
        for target in &m.targets {
            validate_target(target, &format!("{} / {}", m.name, target.name))?;
        }
        edges.insert(&m.name, m.dependencies.iter().collect::<BTreeSet<_>>());
    }
    while !edges.is_empty() {
        let Some(leaf) = edges.iter().find_map(|(n, v)| v.is_empty().then_some(*n)) else {
            return Err(invalid("Missing or circular module dependency"));
        };
        edges.remove(leaf);
        for targets in edges.values_mut() {
            targets.remove(leaf);
        }
    }
    Ok(())
}

fn previous(items: &Value, n: &str) -> Value {
    array(items)
        .iter()
        .find(|v| v["name"] == n)
        .cloned()
        .unwrap_or_else(|| json!({"name":n}))
}
fn optional(item: &mut Value, key: &str, value: &Option<String>) {
    if string(&item[key]) == *value {
        return;
    }
    if let Some(v) = value {
        item[key] = json!(v);
    } else if let Some(obj) = item.as_object_mut() {
        obj.remove(key);
    }
}

fn sdk_value(row: &mut Value, field: &str, sdk: &Option<String>, open: bool) {
    if let Some(value) = sdk.as_deref()
        && let Some(level) = super::templates::api(value)
        && (open || row[field].is_number())
    {
        row[field] = if open {
            super::templates::open_sdk(value, level)
        } else {
            json!(level)
        };
    } else {
        optional(row, field, sdk);
    }
}

fn set_nested(root: &mut Value, path: &[&str], value: Value) {
    let mut node = root;
    for (index, &key) in path.iter().enumerate() {
        if index + 1 == path.len() {
            if !node.is_object() {
                *node = json!({});
            }
            node[key] = value;
            return;
        }
        if !node[key].is_object() {
            node[key] = json!({});
        }
        node = node.get_mut(key).expect("inserted object");
    }
}
fn remove_nested(node: &mut Value, path: &[&str]) {
    let Some(obj) = node.as_object_mut() else {
        return;
    };
    if path.len() == 1 {
        obj.remove(path[0]);
        return;
    }
    let empty = match obj.get_mut(path[0]) {
        Some(child) => {
            remove_nested(child, &path[1..]);
            child.as_object().is_some_and(|o| o.is_empty())
        }
        None => false,
    };
    if empty {
        obj.remove(path[0]);
    }
}
fn apply_string(root: &mut Value, path: &[&str], old: &str, next: &str) {
    if old == next {
        return;
    }
    if next.is_empty() {
        remove_nested(root, path);
    } else {
        set_nested(root, path, json!(next));
    }
}
fn apply_list(root: &mut Value, path: &[&str], old: &[String], next: &[String]) {
    if old == next {
        return;
    }
    if next.is_empty() {
        remove_nested(root, path);
    } else {
        set_nested(root, path, json!(next));
    }
}
fn apply_bool(root: &mut Value, path: &[&str], old: Option<bool>, next: Option<bool>) {
    if old == next {
        return;
    }
    match next {
        Some(value) => set_nested(root, path, json!(value)),
        None => remove_nested(root, path),
    }
}
fn apply_build_option(row: &mut Value, old: &ModuleBuildOptions, next: &ModuleBuildOptions) {
    if old == next {
        return;
    }
    if !row["buildOption"].is_object() {
        row["buildOption"] = json!({});
    }
    let root = row
        .as_object_mut()
        .and_then(|o| o.get_mut("buildOption"))
        .expect("buildOption object");
    let a = &old.external_native;
    let b = &next.external_native;
    apply_string(root, &["externalNativeOptions", "path"], &a.path, &b.path);
    apply_list(
        root,
        &["externalNativeOptions", "abiFilters"],
        &a.abi_filters,
        &b.abi_filters,
    );
    apply_string(
        root,
        &["externalNativeOptions", "cppFlags"],
        &a.cpp_flags,
        &b.cpp_flags,
    );
    apply_string(
        root,
        &["externalNativeOptions", "arguments"],
        &a.arguments,
        &b.arguments,
    );
    apply_bool(
        root,
        &["resOptions", "compression", "media", "enable"],
        old.res_compression,
        next.res_compression,
    );
    let a = &old.ark;
    let b = &next.ark;
    apply_list(root, &["arkOptions", "types"], &a.types, &b.types);
    apply_list(
        root,
        &["arkOptions", "runtimeOnly", "sources"],
        &a.runtime_only_sources,
        &b.runtime_only_sources,
    );
    apply_list(
        root,
        &["arkOptions", "runtimeOnly", "packages"],
        &a.runtime_only_packages,
        &b.runtime_only_packages,
    );
    apply_list(
        root,
        &["arkOptions", "runtimeOnly", "excludePackages"],
        &a.runtime_only_exclude_packages,
        &b.runtime_only_exclude_packages,
    );
    apply_bool(
        root,
        &["arkOptions", "branchElimination"],
        a.branch_elimination,
        b.branch_elimination,
    );
    apply_list(
        root,
        &["arkOptions", "obfuscation", "ruleOptions", "files"],
        &a.rule_files,
        &b.rule_files,
    );
    apply_list(
        root,
        &["arkOptions", "obfuscation", "consumerFiles"],
        &a.consumer_files,
        &b.consumer_files,
    );
    apply_list(
        root,
        &["sourceOption", "workers"],
        &old.workers,
        &next.workers,
    );
    apply_bool(root, &["debuggable"], old.debuggable, next.debuggable);
    let a = &old.native_lib;
    let b = &next.native_lib;
    apply_list(
        root,
        &["nativeLib", "filter", "abiFilters"],
        &a.abi_filters,
        &b.abi_filters,
    );
    apply_list(
        root,
        &["nativeLib", "filter", "excludes"],
        &a.excludes,
        &b.excludes,
    );
    apply_bool(
        root,
        &["nativeLib", "debugSymbol", "strip"],
        a.debug_symbol_strip,
        b.debug_symbol_strip,
    );
    apply_list(
        root,
        &["nativeLib", "headerPath"],
        &a.header_paths,
        &b.header_paths,
    );
    if root.as_object().is_some_and(|o| o.is_empty()) {
        row.as_object_mut()
            .expect("profile object")
            .remove("buildOption");
    }
}

fn apply_target(row: &mut Value, old: &StructureTarget, next: &StructureTarget) {
    if old.source_pages != next.source_pages {
        if next.source_pages.is_empty() {
            remove_nested(row, &["source", "pages"]);
        } else {
            set_nested(row, &["source", "pages"], json!(next.source_pages));
        }
    }
    if old.source_abilities != next.source_abilities {
        if next.source_abilities.is_empty() {
            remove_nested(row, &["source", "abilities"]);
        } else {
            let existing = row["source"]["abilities"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            let abilities: Vec<_> = next
                .source_abilities
                .iter()
                .map(|name| {
                    let mut item = existing
                        .iter()
                        .find(|v| v["name"].as_str() == Some(name.as_str()))
                        .cloned()
                        .unwrap_or_else(|| json!({"name": name}));
                    item["name"] = json!(name);
                    item
                })
                .collect();
            set_nested(row, &["source", "abilities"], json!(abilities));
        }
    }
    if old.resource_directories != next.resource_directories {
        if next.resource_directories.is_empty() {
            remove_nested(row, &["resource", "directories"]);
        } else {
            set_nested(
                row,
                &["resource", "directories"],
                json!(next.resource_directories),
            );
        }
    }
    if old.runtime_os != next.runtime_os {
        match &next.runtime_os {
            Some(value) => set_nested(row, &["runtimeOS"], json!(value)),
            None => remove_nested(row, &["runtimeOS"]),
        }
    }
    if old.device_types != next.device_types {
        if next.device_types.is_empty() {
            remove_nested(row, &["config", "deviceType"]);
        } else {
            set_nested(row, &["config", "deviceType"], json!(next.device_types));
        }
    }
}
fn has_target_details(target: &StructureTarget) -> bool {
    !target.source_pages.is_empty()
        || !target.source_abilities.is_empty()
        || !target.resource_directories.is_empty()
        || target.runtime_os.is_some()
        || !target.device_types.is_empty()
}
fn target_details_changed(old: &StructureModule, next: &StructureModule) -> bool {
    if old.targets.len() != next.targets.len() {
        return true;
    }
    old.targets.iter().zip(&next.targets).any(|(a, b)| {
        a.name != b.name
            || a.source_pages != b.source_pages
            || a.source_abilities != b.source_abilities
            || a.resource_directories != b.resource_directories
            || a.runtime_os != b.runtime_os
            || a.device_types != b.device_types
    })
}
fn apply_module_targets(
    profile: &mut Value,
    old: Option<&StructureModule>,
    next: &StructureModule,
) {
    let existing = profile["targets"].as_array().cloned().unwrap_or_default();
    let mut result = Vec::new();
    for (index, target) in next.targets.iter().enumerate() {
        let old_target = old.and_then(|module| {
            if let Some(found) = module.targets.iter().find(|t| t.name == target.name) {
                return Some(found);
            }
            let candidate = module.targets.get(index)?;
            let replaced = !next.targets.iter().any(|t| t.name == candidate.name);
            replaced.then_some(candidate)
        });
        let old_name = old_target.map(|t| t.name.as_str());
        let mut row = existing
            .iter()
            .find(|row| row["name"].as_str() == Some(target.name.as_str()))
            .or_else(|| {
                old_name.and_then(|name| {
                    existing
                        .iter()
                        .find(|row| row["name"].as_str() == Some(name))
                })
            })
            .cloned();
        if row.is_none() {
            let had_details = old_target.is_some_and(has_target_details);
            if !had_details && !has_target_details(target) {
                continue;
            }
            row = Some(json!({"name": target.name}));
        }
        let mut row = row.expect("target row");
        row["name"] = json!(target.name);
        apply_target(
            &mut row,
            old_target.unwrap_or(&StructureTarget::default()),
            target,
        );
        result.push(row);
    }
    let before = profile["targets"].clone();
    if result.is_empty() {
        if let Some(obj) = profile.as_object_mut() {
            obj.remove("targets");
        }
    } else if before != Value::Array(result.clone()) {
        profile["targets"] = Value::Array(result);
    }
}

fn update_profile(profile: &mut Value, base: &Snapshot, d: &Snapshot) {
    if base.products != d.products {
        let items = &profile["app"]["products"];
        let products: Vec<_> = d
            .products
            .iter()
            .enumerate()
            .map(|(index, p)| {
                let mut row = previous(items, &p.name);
                if !base.products.iter().any(|q| q.name == p.name)
                    && let Some(old) = base.products.get(index)
                    && !d.products.iter().any(|q| q.name == old.name)
                {
                    row = previous(items, &old.name);
                    row["name"] = json!(p.name);
                }
                optional(&mut row, "signingConfig", &p.signing_config);
                optional(&mut row, "bundleName", &p.bundle_name);
                optional(&mut row, "runtimeOS", &p.runtime_os);
                let open = p.runtime_os.as_deref() == Some("OpenHarmony");
                sdk_value(&mut row, "compileSdkVersion", &p.compile_sdk_version, open);
                sdk_value(
                    &mut row,
                    "compatibleSdkVersion",
                    &p.compatible_sdk_version,
                    open,
                );
                sdk_value(&mut row, "targetSdkVersion", &p.target_sdk_version, open);
                row
            })
            .collect();
        profile["app"]["products"] = Value::Array(products);
    }
    if base.build_modes != d.build_modes || base.build_mode_options != d.build_mode_options {
        let container = if profile.get("buildModeSet").is_some()
            && profile["app"].get("buildModeSet").is_none()
        {
            &mut *profile
        } else {
            &mut profile["app"]
        };
        container["buildModeSet"] = Value::Array(
            d.build_modes
                .iter()
                .enumerate()
                .map(|(index, mode)| {
                    let renamed = !base.build_modes.contains(mode)
                        && base
                            .build_modes
                            .get(index)
                            .is_some_and(|old| !d.build_modes.contains(old));
                    let old_name = if renamed {
                        base.build_modes
                            .get(index)
                            .map(String::as_str)
                            .unwrap_or("")
                    } else {
                        mode.as_str()
                    };
                    let mut row = previous(&container["buildModeSet"], old_name);
                    row["name"] = json!(mode);
                    let old_options = base
                        .build_mode_options
                        .get(old_name)
                        .cloned()
                        .unwrap_or_default();
                    let new_options = d.build_mode_options.get(mode).cloned().unwrap_or_default();
                    apply_build_option(&mut row, &old_options, &new_options);
                    row
                })
                .collect(),
        );
    }
    if base.modules != d.modules {
        let modules: Vec<_> = d
            .modules
            .iter()
            .map(|m| {
                let old = base
                    .modules
                    .iter()
                    .find(|v| v.source == m.source)
                    .or_else(|| base.modules.iter().find(|v| v.name == m.name));
                let mut row = previous(&profile["modules"], old.map_or(&m.name, |m| &m.name));
                row["name"] = json!(m.name);
                if old.is_none_or(|v| v.source != m.source) {
                    row["srcPath"] = json!(m.source);
                }
                if old.is_none_or(|v| v.targets != m.targets) {
                    let targets: Vec<_> = m
                        .targets
                        .iter()
                        .enumerate()
                        .map(|(i, t)| {
                            let mut target = previous(&row["targets"], &t.name);
                            if let Some(old) = old
                                && !old.targets.iter().any(|v| v.name == t.name)
                                && let Some(was) = old.targets.get(i)
                                && !m.targets.iter().any(|v| v.name == was.name)
                            {
                                target = previous(&row["targets"], &was.name);
                                target["name"] = json!(t.name);
                            }
                            if !t.apply_to_products.is_empty()
                                || target.get("applyToProducts").is_some()
                            {
                                target["applyToProducts"] = json!(t.apply_to_products);
                            }
                            target
                        })
                        .collect();
                    row["targets"] = Value::Array(targets);
                }
                row
            })
            .collect();
        profile["modules"] = Value::Array(modules);
    }
}

fn patch_packages(
    pkg: &mut Value,
    previous_by_scope: &BTreeMap<String, Vec<(String, String)>>,
    values_by_scope: &BTreeMap<String, Vec<(String, String)>>,
) -> CoreResult<()> {
    if values_by_scope
        .keys()
        .any(|k| !SCOPES.contains(&k.as_str()))
    {
        return Err(invalid("Unknown package dependency scope"));
    }
    for key in SCOPES {
        let values = values_by_scope
            .get(key)
            .map(Vec::as_slice)
            .unwrap_or_default();
        let previous = previous_by_scope
            .get(key)
            .map(Vec::as_slice)
            .unwrap_or_default();
        if values == previous {
            continue;
        }
        unique(values.iter().map(|(k, _)| k.as_str()))?;
        if pkg.get(key).is_none() {
            pkg[key] = json!({});
        }
        let deps = pkg[key]
            .as_object_mut()
            .ok_or_else(|| invalid("Invalid package dependency object"))?;
        for (name, _) in previous {
            deps.remove(name);
        }
        for (name, version) in values {
            if deps.contains_key(name)
                || (!previous.iter().any(|v| v.0 == *name && v.1 == *version)
                    && version.starts_with("@module:"))
                || version.trim().is_empty()
                || version.contains(['\r', '\n', '\0'])
            {
                return Err(invalid("Invalid package dependency"));
            }
            deps.insert(name.clone(), json!(version));
        }
    }
    Ok(())
}

fn project_packages(
    w: &mut Workspace,
    base: &Snapshot,
    d: &Snapshot,
    changes: &mut Vec<Change>,
) -> CoreResult<()> {
    if d.packages == base.packages {
        return Ok(());
    }
    if d.packages.keys().ne(base.packages.keys()) {
        return Err(invalid("Invalid project dependency scope"));
    }
    let mut pkg = w.load(PACKAGE, false)?;
    patch_packages(&mut pkg, &base.packages, &d.packages)?;
    w.plan(Path::new(PACKAGE), &pkg, changes)
}

// Keep generated identifiers in sync without rewriting custom descriptor values.
fn plan_descriptors(
    w: &mut Workspace,
    base: &Snapshot,
    d: &Snapshot,
    changes: &mut Vec<Change>,
) -> CoreResult<()> {
    for module in &d.modules {
        let Some(old) = base.modules.iter().find(|v| v.source == module.source) else {
            continue;
        };
        if module.name == old.name && d.bundle_name == base.bundle_name {
            continue;
        }
        let (path, mut data) = w.descriptor(&module.source)?;
        if data.is_null() {
            continue;
        }
        if path.ends_with("config.json") {
            if data["app"]["bundleName"] == base.bundle_name {
                data["app"]["bundleName"] = json!(d.bundle_name);
            }
            if data["module"]["distro"]["moduleName"] == old.name {
                data["module"]["distro"]["moduleName"] = json!(module.name);
            }
            if data["module"]["package"] == format!("{}.{}", base.bundle_name, old.name) {
                data["module"]["package"] = json!(format!("{}.{}", d.bundle_name, module.name));
            }
        } else if data["module"]["name"] == old.name {
            data["module"]["name"] = json!(module.name);
        }
        w.plan(path, &data, changes)?;
    }
    Ok(())
}

fn plan_packages(
    w: &mut Workspace,
    base: &Snapshot,
    d: &Snapshot,
    changes: &mut Vec<Change>,
) -> CoreResult<()> {
    let mut folders = BTreeSet::new();
    for m in &d.modules {
        let dir = Path::new(&m.source);
        let path = w.path(dir)?;
        if path == w.root || !folders.insert(path.clone()) {
            return Err(invalid("Duplicate or invalid module source directory"));
        }
        let old = base.modules.iter().find(|v| v.source == m.source);
        if old.is_none() && !path.is_dir() {
            return Err(invalid("Select an existing module directory"));
        }
        let manifest = dir.join("oh-package.json5");
        let mut package = w.load(&manifest, true)?;
        if old.is_some_and(|v| {
            v.dependencies == m.dependencies && v.packages == m.packages && v.name == m.name
        }) {
            continue;
        }
        if package.is_null() {
            return Err(invalid("Missing module oh-package.json5"));
        }
        if let Some(original) = old
            && original.name != m.name
            && package["name"] == original.name
        {
            package["name"] = json!(m.name);
        }
        let empty = BTreeMap::new();
        if old.is_some() || !m.packages.is_empty() {
            for (_, spec) in m.packages.values().flatten() {
                if dependency(&json!(spec), &m.source, &d.modules).is_some() {
                    return Err(invalid(
                        "Use the module dependencies list to configure workspace links",
                    ));
                }
            }
            patch_packages(
                &mut package,
                old.map_or(&empty, |m| &m.packages),
                &m.packages,
            )?;
        }
        let mut kept = BTreeSet::new();
        for group in GROUPS {
            if let Some(deps) = package.get_mut(group).and_then(Value::as_object_mut) {
                deps.retain(|_, spec| {
                    let Some(n) = dependency(spec, &m.source, &base.modules) else {
                        return true;
                    };
                    if m.dependencies.contains(&n) {
                        kept.insert(n);
                        true
                    } else {
                        false
                    }
                });
            }
        }
        for n in m.dependencies.iter().filter(|n| !kept.contains(*n)) {
            if GROUPS.iter().any(|g| package[*g].get(n).is_some()) {
                return Err(invalid(format!("Existing package dependency: {n}")));
            }
            let module = d
                .modules
                .iter()
                .find(|other| other.name == *n)
                .ok_or_else(|| invalid("Unknown dependency"))?;
            let (_, descriptor) = w.descriptor(&module.source)?;
            let key = if matches!(
                descriptor["module"]["type"].as_str(),
                Some("shared" | "hsp")
            ) {
                "dynamicDependencies"
            } else {
                "dependencies"
            };
            if !package[key].is_null() && !package[key].is_object() {
                return Err(invalid("Invalid package dependency object"));
            }
            package[key][n] = json!(format!("@module:{n}"));
        }
        w.plan(&manifest, &package, changes)?;
    }
    Ok(())
}

fn plan_module_profiles(
    w: &mut Workspace,
    base: &Snapshot,
    d: &Snapshot,
    changes: &mut Vec<Change>,
) -> CoreResult<()> {
    let empty = ModuleBuildOptions::default();
    for module in &d.modules {
        let old = base
            .modules
            .iter()
            .find(|v| v.source == module.source)
            .or_else(|| base.modules.iter().find(|v| v.name == module.name));
        let options_changed = match old {
            Some(previous) => previous.build_option != module.build_option,
            None => module.build_option != empty,
        };
        let targets_changed = match old {
            Some(previous) => target_details_changed(previous, module),
            None => module.targets.iter().any(has_target_details),
        };
        if !options_changed && !targets_changed {
            continue;
        }
        let relative = Path::new(&module.source).join(PROFILE);
        let mut profile = w.load(&relative, true)?;
        if profile.is_null() {
            return Err(invalid("Missing module build-profile.json5"));
        }
        let before = profile.clone();
        if options_changed {
            let previous = old.map_or(&empty, |v| &v.build_option);
            apply_build_option(&mut profile, previous, &module.build_option);
        }
        if targets_changed {
            apply_module_targets(&mut profile, old, module);
        }
        if profile != before {
            w.plan(&relative, &profile, changes)?;
        }
    }
    Ok(())
}

pub(crate) fn save(
    project: &dyn ProjectService,
    root: &Path,
    d: &Snapshot,
) -> CoreResult<Snapshot> {
    let (mut w, base) = load(root)?;
    if d.revision != base.revision {
        return Err(invalid("Project files changed. Reopen Project Structure."));
    }
    if d.signing_configs != base.signing_configs {
        return Err(invalid("Edit signing material in Signing Configs"));
    }
    validate(d)?;
    let mut changes = Vec::new();
    let mut profile = w.load(PROFILE, false)?;
    update_profile(&mut profile, &base, d);
    super::validate_build_profile(&profile)?;
    w.plan(PROFILE, &profile, &mut changes)?;
    plan_module_profiles(&mut w, &base, d, &mut changes)?;
    if d.bundle_name != base.bundle_name
        || d.vendor != base.vendor
        || d.version_code != base.version_code
        || d.version_name != base.version_name
    {
        if d.bundle_name.len() > 128
            || !d.bundle_name.contains('.')
            || !d.bundle_name.split('.').all(|v| {
                v.starts_with(|c: char| c.is_ascii_alphabetic())
                    && v.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            })
        {
            return Err(invalid("Invalid bundle name"));
        }
        let mut scope = w.load(SCOPE, false)?;
        if !scope["app"].is_object() {
            return Err(invalid("Missing app descriptor"));
        }
        scope["app"]["bundleName"] = json!(d.bundle_name);
        if d.version_code != base.version_code {
            let code = d
                .version_code
                .as_deref()
                .and_then(|v| v.parse::<i32>().ok())
                .filter(|code| *code > 0)
                .ok_or_else(|| invalid("Expected a positive versionCode"))?;
            scope["app"]["versionCode"] = json!(code);
        }
        for (field, value, old) in [
            ("vendor", &d.vendor, &base.vendor),
            ("versionName", &d.version_name, &base.version_name),
        ] {
            if value != old {
                if value
                    .as_ref()
                    .is_none_or(|v| v.trim().is_empty() || v.chars().any(char::is_control))
                {
                    return Err(invalid(format!("Invalid app {field}")));
                }
                optional(&mut scope["app"], field, value);
            }
        }
        w.plan(SCOPE, &scope, &mut changes)?;
    }
    plan_descriptors(&mut w, &base, d, &mut changes)?;
    project_packages(&mut w, &base, d, &mut changes)?;
    if d.modules != base.modules {
        plan_packages(&mut w, &base, d, &mut changes)?;
    }
    if !changes.is_empty() {
        commit(project, &w.root, &changes, "Project Structure")?;
    }
    read(root)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ProjectManager;
    use open_deveco_core::IdePreferences;

    #[test]
    fn preferences_persist_only_valid_values() {
        let tmp = tempfile::tempdir().unwrap();
        let db = tmp.path().join("prefs.db");
        let pm = ProjectManager::with_db_path(db.clone());
        let mut prefs = pm.load_preferences().unwrap();
        assert_eq!(prefs, IdePreferences::default());
        prefs.editor_font = "monospace".into();
        prefs.terminal_env.insert("COLOR".into(), "1".into());
        prefs.tab_width = 4;
        prefs.agc_cli = tmp.path().join("external adapter").display().to_string();
        pm.save_preferences(&prefs).unwrap();
        let expected = prefs.clone();
        prefs.agc_cli = "./project-adapter".into();
        assert!(pm.save_preferences(&prefs).is_err());
        prefs.agc_cli.clone_from(&expected.agc_cli);
        prefs.terminal_env.insert("X=Y".into(), "ignored".into());
        assert!(pm.save_preferences(&prefs).is_err());
        assert_eq!(
            ProjectManager::with_db_path(db).load_preferences().unwrap(),
            expected
        );
    }

    #[test]
    fn structure_updates_generated_stage_and_fa_identifiers_only() {
        use open_deveco_core::{
            NewProjectConfig, ProjectModel, ProjectOptions, ProjectTemplateKind,
        };
        for model in [ProjectModel::Stage, ProjectModel::Fa] {
            let tmp = tempfile::tempdir().unwrap();
            let pm = ProjectManager::with_db_path(tmp.path().join("prefs.db"));
            let root = crate::scanner::create_project(&NewProjectConfig {
                parent_dir: tmp.path().into(),
                project_name: "Atlas".into(),
                bundle_name: "org.example.atlas".into(),
                template: ProjectTemplateKind::EmptyAbility,
                options: ProjectOptions {
                    model,
                    module_name: "studio".into(),
                    compile_sdk: "9".into(),
                    compatible_sdk: "9".into(),
                    ..Default::default()
                },
            })
            .unwrap()
            .root;
            let fa = model == ProjectModel::Fa;
            let path =
                root.join("studio/src/main")
                    .join(if fa { "config.json" } else { "module.json5" });
            let read = || serde_json::from_slice::<Value>(&fs::read(&path).unwrap()).unwrap();
            let mut draft = pm.project_structure(&root).unwrap();
            assert_eq!(draft.modules[0].kind, "entry");
            draft.modules[0].name = "renamed".into();
            draft.bundle_name = "org.example.renamed".into();
            let saved = pm.save_project_structure(&root, &draft).unwrap();
            let mut custom = read();
            if fa {
                assert_eq!(custom["app"]["bundleName"], draft.bundle_name);
                assert_eq!(custom["module"]["distro"]["moduleName"], "renamed");
                assert_eq!(custom["module"]["package"], "org.example.renamed.renamed");
                custom["app"]["bundleName"] = json!("org.custom.app");
                custom["module"]["package"] = json!("org.custom.component");
                custom["module"]["distro"]["moduleName"] = json!("custom");
            } else {
                assert_eq!(custom["module"]["name"], "renamed");
                custom["module"]["name"] = json!("custom");
            }
            fs::write(&path, custom.to_string()).unwrap();
            assert!(pm.save_project_structure(&root, &saved).is_err());
            let mut next = pm.project_structure(&root).unwrap();
            next.modules[0].name = "finalname".into();
            next.bundle_name = "org.example.finalname".into();
            pm.save_project_structure(&root, &next).unwrap();
            assert_eq!(read(), custom);
        }
    }

    #[test]
    fn module_edits_keep_comments_local_links_and_numeric_apis_in_one_transaction() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let pm = ProjectManager::with_db_path(root.join("prefs.db"));
        fs::create_dir(root.join("AppScope")).unwrap();
        fs::create_dir(root.join("entry")).unwrap();
        fs::create_dir(root.join("shared")).unwrap();
        let profile = root.join(PROFILE);
        let scope = root.join(SCOPE);
        let manifest = root.join("entry/oh-package.json5");
        fs::write(&profile, r#"{
            app:{products:[{name:'default',runtimeOS:'OpenHarmony',compileSdkVersion:14,compatibleSdkVersion:12}]},
            modules:[{name:'entry',srcPath:'./entry'},{name:'shared',srcPath:'./shared'}]
        }"#).unwrap();
        fs::write(&scope,"{app:{bundleName:'org.example.demo',/* identity */vendor:'example',versionCode:1,versionName:'1.0'}}").unwrap();
        fs::write(&manifest, r#"{
            // application packages
            dependencies:{shared:'@module:shared', /* keep */ library:'1.0.0', local:{path:'file:./other'}},
            devDependencies:{helper:'2.0.0'}
        }"#).unwrap();
        let mut d = pm.project_structure(root).unwrap();
        assert_eq!(d.modules[0].dependencies, ["shared"]);
        assert_eq!(
            d.modules[0].packages["dependencies"],
            [("library".into(), "1.0.0".into())]
        );
        d.version_code = Some("2".into());
        d.version_name = Some("2.0".into());
        d.vendor = Some("Demo".into());
        d.products[0].target_sdk_version = Some("14".into());
        d.products[0].compile_sdk_version = Some("15".into());
        let pkg = &mut d.modules[0].packages;
        pkg.get_mut("dependencies").unwrap()[0].1 = "1.2.0".into();
        pkg.get_mut("devDependencies").unwrap().clear();
        pkg.get_mut("dynamicDependencies")
            .unwrap()
            .push(("@example/ui".into(), "^1.3.2".into()));
        let snapshot = pm.save_project_structure(root, &d).unwrap();
        assert_eq!(snapshot.modules[0], d.modules[0]);
        assert_eq!(snapshot.products, d.products);
        assert_eq!(snapshot.vendor, d.vendor);
        assert_eq!(snapshot.version_name, d.version_name);
        let packages = fs::read_to_string(&manifest).unwrap();
        for name in [
            "// application packages",
            "/* keep */",
            "file:./other",
            "@module:shared",
            "@example/ui",
        ] {
            assert!(packages.contains(name), "{packages}");
        }
        assert!(!packages.contains("helper"));
        let data: Value = json5::from_str(&fs::read_to_string(&profile).unwrap()).unwrap();
        let product = &data["app"]["products"][0];
        assert_eq!(product["compileSdkVersion"], 15);
        assert_eq!(product["targetSdkVersion"], 14);
        assert_eq!(product["compatibleSdkVersion"], 12);
        let app = fs::read_to_string(&scope).unwrap();
        assert!(app.contains("/* identity */"));
        let data: Value = json5::from_str(&app).unwrap();
        assert_eq!(data["app"]["versionCode"], 2);
        assert!(pm.save_project_structure(root, &d).is_err());
        let mut bad = snapshot;
        bad.modules[0]
            .packages
            .get_mut("dependencies")
            .unwrap()
            .push(("shared".into(), "1.0".into()));
        bad.version_code = Some("3".into());
        assert!(pm.save_project_structure(root, &bad).is_err());
        assert_eq!(app, fs::read_to_string(scope).unwrap());
        assert_eq!(packages, fs::read_to_string(manifest).unwrap());
    }

    #[test]
    fn structure_preserves_unknown_fields_and_rejects_stale_or_unsafe_edits() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let pm = ProjectManager::with_db_path(root.join("prefs.db"));
        let profile = root.join(PROFILE);
        fs::write(&profile,r#"{
            // keep release defaults
            app:{products:[{name:'prod',custom:5,compatibleSdkVersion:12}],signingConfigs:[{name:'local',material:{storeFile:'untouched'}}]},
            modules:[{name:'entry',srcPath:'./entry',targets:[{name:'default',custom:true}]},{name:'shared',srcPath:'./shared'}]
        }"#).unwrap();
        fs::create_dir(root.join("AppScope")).unwrap();
        fs::write(
            root.join(SCOPE),
            "{app:{bundleName:'org.example.one',vendor:'custom'}}",
        )
        .unwrap();
        for module in ["entry", "shared"] {
            fs::create_dir_all(root.join(module).join("src/main")).unwrap();
            fs::write(
                root.join(module).join("oh-package.json5"),
                "{dependencies:{local:'1.0.0'}}",
            )
            .unwrap();
        }
        fs::write(
            root.join("shared/src/main/module.json5"),
            "{module:{type:'shared'}}",
        )
        .unwrap();
        fs::write(
            root.join(PACKAGE),
            "{devDependencies:{/* user */ helper:'1.0.0', scoped:{file:'local'}}}",
        )
        .unwrap();
        let mut d = pm.project_structure(root).unwrap();
        let before = d.clone();
        d.packages.get_mut("devDependencies").unwrap()[0].1 = "2.0.0".into();
        d.products[0].compile_sdk_version = Some("6.1.1(24)".into());
        d.products[0].signing_config = Some("local".into());
        d.build_modes.push("release".into());
        d.modules[0].targets[0]
            .apply_to_products
            .push("prod".into());
        d.modules[0].dependencies.push("shared".into());
        d.bundle_name = "org.example.two".into();
        let mut after = pm.save_project_structure(root, &d).unwrap();
        assert_eq!(after.packages, d.packages);
        let pkg = fs::read_to_string(root.join(PACKAGE)).unwrap();
        assert!(pkg.contains("/* user */") && pkg.contains("scoped") && pkg.contains("2.0.0"));
        assert_eq!(after.modules, d.modules);
        assert_eq!(after.products, d.products);
        assert_eq!(after.build_modes, d.build_modes);
        assert_eq!(after.bundle_name, d.bundle_name);
        let text = fs::read_to_string(&profile).unwrap();
        for extra in [
            "// keep release defaults",
            "custom:5",
            "custom:true",
            "storeFile:'untouched'",
            "compatibleSdkVersion:12",
        ] {
            assert!(text.contains(extra), "{text}");
        }
        let pkg = root.join("entry/oh-package.json5");
        let package = fs::read_to_string(&pkg).unwrap();
        assert!(
            package.contains("dynamicDependencies")
                && package.contains("@module:shared")
                && package.contains("local:'1.0.0'")
        );
        assert!(pm.save_project_structure(root, &before).is_err());
        after.modules[1].dependencies.push("entry".into());
        assert!(pm.save_project_structure(root, &after).is_err());
        after.modules[1].dependencies.clear();
        after.modules[1].source = "../outside".into();
        assert!(pm.save_project_structure(root, &after).is_err());
        assert_eq!(fs::read_to_string(&profile).unwrap(), text);
        let mut after = pm.project_structure(root).unwrap();
        after.modules[0].dependencies.clear();
        after.modules.pop();
        pm.save_project_structure(root, &after).unwrap();
        assert!(root.join("shared/oh-package.json5").is_file());
        assert!(!fs::read_to_string(pkg).unwrap().contains("@module"));
    }
    #[test]
    fn module_build_options_targets_and_build_mode_options_round_trip() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let pm = ProjectManager::with_db_path(root.join("prefs.db"));
        fs::create_dir_all(root.join("entry/src/main")).unwrap();
        fs::create_dir_all(root.join("AppScope")).unwrap();
        fs::write(
            root.join("AppScope/app.json5"),
            "{app:{bundleName:'org.example.app'}}",
        )
        .unwrap();
        fs::write(root.join("entry/oh-package.json5"), "{}").unwrap();
        fs::write(
            root.join("entry/src/main/module.json5"),
            "{module:{name:'entry',type:'entry'}}",
        )
        .unwrap();
        fs::write(
            root.join("build-profile.json5"),
            r#"{
                // keep root comment
                customRoot: 1,
                app: {
                    products: [{name:'prod', compatibleSdkVersion:12}],
                    buildModeSet: [
                        {name:'debug'},
                        {name:'production', customMode:1, buildOption:{
                            debuggable:false,
                            customOpt:1,
                            arkOptions:{branchElimination:true},
                            externalNativeOptions:{abiFilters:['arm64-v8a']},
                            resOptions:{compression:{media:{enable:false}}}
                        }}
                    ]
                },
                modules: [{name:'entry', srcPath:'./entry', targets:[{name:'default', applyToProducts:['prod'], customTarget:true}]}]
            }"#,
        )
        .unwrap();
        let module_profile = root.join("entry/build-profile.json5");
        fs::write(
            &module_profile,
            r#"{
                // keep module comment
                customModule: 1,
                apiType: 'stageMode',
                buildOption: {
                    removePermissions: ['ohos.permission.EXAMPLE'],
                    customNative: 1,
                    externalNativeOptions: {
                        path: './src/main/cpp/CMakeLists.txt',
                        abiFilters: ['arm64-v8a'],
                        cppFlags: '-O2',
                        arguments: ['-DA=1', '-DB=2']
                    },
                    resOptions: {compression:{media:{enable:true}, customComp:1}},
                    sourceOption: {workers:['./src/main/ets/workers/Job.ets']},
                    arkOptions: {
                        types: ['./types'],
                        runtimeOnly: {sources:['./src/main/ets/dyn'], packages:['@demo/pkg']},
                        branchElimination: true,
                        obfuscation: {ruleOptions:{enable:true, files:['./rules.txt']}, consumerFiles:['./consumer.txt']}
                    },
                    nativeLib: {
                        filter: {abiFilters:['arm64-v8a'], excludes:['libx.so']},
                        debugSymbol: {strip:true},
                        headerPath: './include'
                    }
                },
                targets: [{
                    name: 'default',
                    runtimeOS: 'HarmonyOS',
                    config: {deviceType:['phone','tablet']},
                    source: {pages:['pages/Index'], abilities:[{name:'EntryAbility', launchType:'singleton'}]},
                    resource: {directories:['./src/main/resources']},
                    customTarget: 1
                }]
            }"#,
        )
        .unwrap();
        let mut d = pm.project_structure(root).unwrap();
        let mode = &d.build_mode_options["production"];
        assert_eq!(mode.debuggable, Some(false));
        assert_eq!(mode.ark.branch_elimination, Some(true));
        assert_eq!(mode.external_native.abi_filters, ["arm64-v8a"]);
        assert_eq!(mode.res_compression, Some(false));
        let options = &d.modules[0].build_option;
        assert_eq!(
            options.external_native.path,
            "./src/main/cpp/CMakeLists.txt"
        );
        assert_eq!(options.external_native.arguments, "-DA=1 -DB=2");
        assert_eq!(options.res_compression, Some(true));
        assert_eq!(options.ark.rule_files, ["./rules.txt"]);
        assert_eq!(options.ark.consumer_files, ["./consumer.txt"]);
        assert_eq!(options.ark.runtime_only_packages, ["@demo/pkg"]);
        assert_eq!(options.workers, ["./src/main/ets/workers/Job.ets"]);
        assert_eq!(options.native_lib.excludes, ["libx.so"]);
        assert_eq!(options.native_lib.debug_symbol_strip, Some(true));
        assert_eq!(options.native_lib.header_paths, ["./include"]);
        let target = &d.modules[0].targets[0];
        assert_eq!(target.source_pages, ["pages/Index"]);
        assert_eq!(target.source_abilities, ["EntryAbility"]);
        assert_eq!(target.resource_directories, ["./src/main/resources"]);
        assert_eq!(target.runtime_os.as_deref(), Some("HarmonyOS"));
        assert_eq!(target.device_types, ["phone", "tablet"]);

        let module = &mut d.modules[0];
        module
            .build_option
            .external_native
            .abi_filters
            .push("x86_64".into());
        module
            .build_option
            .ark
            .rule_files
            .push("./rules2.txt".into());
        module.build_option.native_lib.debug_symbol_strip = Some(false);
        module.targets[0].source_pages.push("pages/Detail".into());
        module.targets[0]
            .source_abilities
            .push("SecondAbility".into());
        module.targets[0]
            .resource_directories
            .push("./src/main/res2".into());
        module.targets[0].runtime_os = Some("OpenHarmony".into());
        module.targets[0].device_types.push("2in1".into());
        d.build_mode_options
            .get_mut("production")
            .unwrap()
            .ark
            .branch_elimination = Some(false);
        let after = pm.save_project_structure(root, &d).unwrap();
        assert_ne!(after.revision, d.revision);
        let mut expected = d.clone();
        expected.revision = after.revision.clone();
        assert_eq!(after, expected);
        assert_eq!(
            after.modules[0].build_option.external_native.abi_filters,
            ["arm64-v8a", "x86_64"]
        );
        let root_text = fs::read_to_string(root.join("build-profile.json5")).unwrap();
        assert!(root_text.contains("keep root comment"));
        let root_doc: Value = json5::from_str(&root_text).unwrap();
        assert_eq!(root_doc["customRoot"], 1);
        assert_eq!(root_doc["modules"][0]["targets"][0]["customTarget"], true);
        let mode = &root_doc["app"]["buildModeSet"][1];
        assert_eq!(mode["customMode"], 1);
        assert_eq!(mode["buildOption"]["customOpt"], 1);
        assert_eq!(mode["buildOption"]["debuggable"], false);
        assert_eq!(
            mode["buildOption"]["arkOptions"]["branchElimination"],
            false
        );
        let text = fs::read_to_string(&module_profile).unwrap();
        assert!(text.contains("keep module comment"));
        let doc: Value = json5::from_str(&text).unwrap();
        assert_eq!(doc["customModule"], 1);
        assert_eq!(
            doc["buildOption"]["removePermissions"][0],
            "ohos.permission.EXAMPLE"
        );
        assert_eq!(doc["buildOption"]["customNative"], 1);
        assert_eq!(
            doc["buildOption"]["resOptions"]["compression"]["customComp"],
            1
        );
        assert_eq!(doc["targets"][0]["customTarget"], 1);
        assert_eq!(
            doc["targets"][0]["source"]["abilities"][0]["launchType"],
            "singleton"
        );
        assert_eq!(
            doc["buildOption"]["externalNativeOptions"]["abiFilters"],
            json!(["arm64-v8a", "x86_64"])
        );
        assert_eq!(
            doc["buildOption"]["arkOptions"]["obfuscation"]["ruleOptions"]["files"],
            json!(["./rules.txt", "./rules2.txt"])
        );
        assert_eq!(
            doc["buildOption"]["nativeLib"]["debugSymbol"]["strip"],
            false
        );
        assert_eq!(
            doc["targets"][0]["source"]["pages"],
            json!(["pages/Index", "pages/Detail"])
        );
        assert_eq!(
            doc["targets"][0]["source"]["abilities"][1]["name"],
            "SecondAbility"
        );
        assert_eq!(
            doc["targets"][0]["resource"]["directories"],
            json!(["./src/main/resources", "./src/main/res2"])
        );
        assert_eq!(doc["targets"][0]["runtimeOS"], "OpenHarmony");
        assert_eq!(
            doc["targets"][0]["config"]["deviceType"],
            json!(["phone", "tablet", "2in1"])
        );
        let mut bad = after.clone();
        bad.modules[0]
            .build_option
            .external_native
            .abi_filters
            .push("riscv64".into());
        assert!(pm.save_project_structure(root, &bad).is_err());
        let mut renamed = after;
        renamed.build_modes[1] = "staging".into();
        let options = renamed.build_mode_options.remove("production").unwrap();
        renamed.build_mode_options.insert("staging".into(), options);
        let saved = pm.save_project_structure(root, &renamed).unwrap();
        assert_eq!(saved.build_modes, ["debug", "staging"]);
        assert_eq!(
            saved.build_mode_options["staging"]
                .external_native
                .abi_filters,
            ["arm64-v8a"]
        );
        let root_text = fs::read_to_string(root.join("build-profile.json5")).unwrap();
        let root_doc: Value = json5::from_str(&root_text).unwrap();
        assert_eq!(root_doc["app"]["buildModeSet"][1]["name"], "staging");
        assert_eq!(
            root_doc["app"]["buildModeSet"][1]["buildOption"]["externalNativeOptions"]["abiFilters"],
            json!(["arm64-v8a"])
        );
        assert_eq!(
            root_doc["app"]["buildModeSet"][1]["buildOption"]["customOpt"],
            1
        );
    }
}
