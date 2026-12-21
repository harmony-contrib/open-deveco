//! Work with installed SDK data. Do not embed SDK schemas or load remote references.
use super::schema::SchemaKind;
use serde_json::Value;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
    time::SystemTime,
};

pub(crate) fn json(path: &Path) -> Option<Value> {
    let text = std::fs::read_to_string(path).ok()?;
    let data = text.trim_start_matches('\u{feff}');
    serde_json::from_str(data)
        .ok()
        .or_else(|| json5::from_str(data).ok())
}

pub(super) fn project(path: &Path) -> Option<&Path> {
    path.ancestors().skip(1).find(|p| {
        p.join("AppScope/app.json5").is_file()
            || (p.join("build-profile.json5").is_file()
                && !p.join("src/main/module.json5").is_file())
    })
}

pub(crate) fn api(v: &Value) -> Option<u32> {
    if let Some(v) = v.as_u64() {
        return v.try_into().ok();
    }
    let s = v.as_str()?.trim();
    s.rsplit_once('(')
        .map_or(s, |(_, tail)| tail.trim_end_matches(')'))
        .parse()
        .ok()
}

pub(crate) fn product(build: &Value) -> Option<&Value> {
    let products = build.pointer("/app/products")?.as_array()?;
    products
        .iter()
        .find(|p| p["name"] == "default")
        .or_else(|| products.first())
}

pub(crate) fn roots(root: &Path, file: &Path, hms: bool) -> Vec<PathBuf> {
    let version = project(file)
        .and_then(|p| json(&p.join("build-profile.json5")))
        .and_then(|build| {
            product(&build)
                .and_then(|p| api(&p["compileSdkVersion"]))
                .or_else(|| api(&build["app"]["compileSdkVersion"]))
                .or_else(|| api(&build["compileSdkVersion"]))
        });
    roots_for(root, version, hms)
}

pub(crate) fn roots_for(root: &Path, version: Option<u32>, hms: bool) -> Vec<PathBuf> {
    let platform = if hms { "hms" } else { "openharmony" };
    let mut bases = vec![root.join("default").join(platform), root.join(platform)];
    if root.ends_with("openharmony") || root.ends_with("hms") {
        if let Some(p) = root.parent() {
            bases.push(p.join(platform));
        }
    } else if let Some(p) = root
        .parent()
        .filter(|p| p.ends_with("openharmony") || p.ends_with("hms"))
        && let Some(base) = p.parent()
    {
        bases.push(base.join(platform));
    }
    bases.push(root.to_path_buf());
    let mut dirs = Vec::new();
    if let Some(v) = version {
        for base in &bases {
            dirs.push(base.join(v.to_string()));
            dirs.push(base.join(format!("API{v}")));
        }
        dirs.push(root.join(v.to_string()).join(platform));
        dirs.push(root.join(format!("API{v}")).join(platform));
    }
    dirs.extend(bases);
    dirs
}

// Validate and compile once per SDK file revision, including custom overrides.
struct Cached<T> {
    modified: SystemTime,
    len: u64,
    data: Arc<T>,
}
type Cache<T> = OnceLock<Mutex<HashMap<PathBuf, Cached<T>>>>;
fn read<T>(
    cache: &Cache<T>,
    path: PathBuf,
    parse: impl FnOnce(Value) -> Option<T>,
) -> Option<Arc<T>> {
    let meta = path.metadata().ok()?;
    let modified = meta.modified().ok()?;
    let cache = cache.get_or_init(Default::default);
    if let Some(hit) = cache.lock().ok()?.get(&path)
        && hit.modified == modified
        && hit.len == meta.len()
    {
        return Some(hit.data.clone());
    }
    let parsed = serde_json::from_slice(&std::fs::read(&path).ok()?).ok()?;
    let data = Arc::new(parse(parsed)?);
    let mut guard = cache.lock().ok()?;
    if guard.len() >= 128 {
        guard.clear();
    }
    guard.insert(
        path,
        Cached {
            modified,
            len: meta.len(),
            data: data.clone(),
        },
    );
    Some(data)
}

pub(super) struct Schema {
    pub value: Value,
    pub validator: jsonschema::Validator,
}
impl Schema {
    pub fn compile(value: Value) -> Option<Self> {
        if !value.is_object() {
            return None;
        }
        let validator = jsonschema::validator_for(&value)
            .map_err(|err| log::warn!("Invalid configuration schema: {err}"))
            .ok()?;
        Some(Self { value, validator })
    }
}

pub(super) fn load_sdk_schema(root: &Path, file: &Path, kind: SchemaKind) -> Option<Arc<Schema>> {
    static CACHE: Cache<Schema> = OnceLock::new();
    let official = match kind {
        SchemaKind::App => Some("modulecheck/app"),
        SchemaKind::Module => Some("modulecheck/module"),
        SchemaKind::MainPages => Some("modulecheck/pages"),
        SchemaKind::FormConfig => Some("modulecheck/forms"),
        SchemaKind::RouterMap => Some("modulecheck/routerMap"),
        SchemaKind::Syscap => Some("syscapcheck/sysCapSchema"),
        SchemaKind::Profile(id) => Some(id),
        _ => None,
    };
    // Explicit user overrides have priority over a bundled SDK.
    for dir in [
        root.join("schemas"),
        root.join("schema"),
        root.to_owned(),
        root.join("default/openharmony/schemas"),
        root.join("toolchains/schemas"),
        root.join("toolchains/schema"),
    ] {
        for name in kind.override_names() {
            if let Some(schema) = read(&CACHE, dir.join(name), Schema::compile) {
                return Some(schema);
            }
        }
    }
    let id = official?;
    let hms = matches!(
        id,
        "modulecheck/backup_config" | "modulecheck/easy_go" | "paccheck/pacSchema"
    );
    let harmony = matches!(
        id,
        "modulecheck/module"
            | "modulecheck/app"
            | "modulecheck/themeConfig"
            | "modulecheck/arkDataSchema"
    ) && project(file)
        .and_then(|p| json(&p.join("build-profile.json5")))
        .is_some_and(|v| product(&v).is_some_and(|p| p["runtimeOS"] == "HarmonyOS"));
    let mut search = roots(root, file, hms || harmony);
    if harmony {
        search.extend(roots(root, file, false))
    }
    search.into_iter().find_map(|base| {
        read(
            &CACHE,
            base.join(format!("toolchains/{id}.json")),
            Schema::compile,
        )
    })
}

pub(super) fn permissions(root: Option<&Path>, file: &Path) -> Option<Arc<HashMap<String, Value>>> {
    static CACHE: Cache<HashMap<String, Value>> = OnceLock::new();
    roots(root?, file, false).into_iter().find_map(|base| {
        read(
            &CACHE,
            base.join("toolchains/lib/PermissionDefinitions.json"),
            |v| {
                Some(
                    v["definePermissions"]
                        .as_array()?
                        .iter()
                        .filter_map(|row| Some((row["name"].as_str()?.to_owned(), row.clone())))
                        .collect(),
                )
            },
        )
    })
}
