//! Guided project migration plans: dependency, configuration and model checks.
//! Every change carries a full before/after preview and is applied atomically.
use crate::{ProjectManager, transfer::write};
use open_deveco_core::{
    CoreError, CoreResult, DiagnosticSeverity, ProjectService,
    migration::{
        MigrationApplyReport, MigrationCategory, MigrationChange, MigrationPlan,
        MigrationPlanRequest,
    },
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

const MODEL_VERSION: &str = "5.0.0";

fn invalid(message: impl Into<String>) -> CoreError {
    CoreError::InvalidInput(message.into())
}
fn io(error: impl std::fmt::Display) -> CoreError {
    CoreError::ProcessFailed(error.to_string())
}

fn relative(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

fn read_text(root: &Path, path: &Path) -> CoreResult<Option<String>> {
    let bytes = write::read(root, path)?;
    match bytes {
        None => Ok(None),
        Some(bytes) => String::from_utf8(bytes)
            .map(Some)
            .map_err(|_| invalid(format!("Expected UTF-8 text: {}", path.display()))),
    }
}

fn parse(raw: &str, path: &Path) -> CoreResult<Value> {
    json5::from_str(raw).map_err(|e| invalid(format!("{}: {e}", path.display())))
}

fn patch(raw: &str, old: &Value, next: &Value) -> CoreResult<String> {
    open_deveco_json5_edit::patch(raw, old, next).map_err(invalid)
}

fn pretty(value: &Value) -> CoreResult<String> {
    let mut text = serde_json::to_string_pretty(value).map_err(|e| invalid(e.to_string()))?;
    text.push('\n');
    Ok(text)
}

fn version_parts(value: &str) -> Vec<u32> {
    value
        .trim()
        .split('.')
        .map(|part| part.trim().parse::<u32>().unwrap_or(u32::MAX))
        .collect()
}

fn model_version_outdated(value: &str) -> bool {
    version_parts(value) < version_parts(MODEL_VERSION)
}

fn ohpm_package_hint(root: &Path, dir: &Path) -> bool {
    dir.join("hvigorfile.ts").is_file()
        || dir.join("hvigorfile.js").is_file()
        || root.join("hvigorfile.ts").is_file()
        || root.join("build-profile.json5").is_file()
}

struct Builder<'a> {
    root: &'a Path,
    changes: Vec<MigrationChange>,
    notes: Vec<String>,
}

impl Builder<'_> {
    #[allow(clippy::too_many_arguments)]
    fn push(
        &mut self,
        id: String,
        category: MigrationCategory,
        severity: DiagnosticSeverity,
        module: &str,
        title: &str,
        detail: String,
        file: &Path,
        line: u32,
        column: u32,
        before: String,
        after: String,
        symbol: &str,
        code: &str,
        manual: bool,
    ) {
        self.changes.push(MigrationChange {
            id,
            category,
            severity,
            module: module.to_owned(),
            title: title.to_owned(),
            detail,
            file: file.to_owned(),
            line,
            column,
            before,
            after,
            symbol: symbol.to_owned(),
            code: Some(code.to_owned()),
            manual,
        });
    }
    fn notes(&mut self, note: String) {
        if !self.notes.contains(&note) {
            self.notes.push(note);
        }
    }
}

fn rel_id(root: &Path, path: &Path) -> String {
    relative(root, path)
}

fn plan_hvigor(b: &mut Builder<'_>) {
    let canonical = b.root.join("hvigor/hvigor-config.json5");
    let legacy = b.root.join("hvigor-config.json5");
    let existing = match read_text(b.root, &canonical) {
        Ok(Some(text)) => Some((canonical.clone(), text)),
        Ok(None) => match read_text(b.root, &legacy) {
            Ok(Some(text)) => {
                b.notes(
                    "Legacy hvigor-config.json5 remains; move model settings into hvigor/hvigor-config.json5."
                        .into(),
                );
                Some((canonical.clone(), text))
            }
            Ok(None) => None,
            Err(_) => None,
        },
        Err(_) => None,
    };
    let (path, before) = match existing {
        Some((path, text)) => (path, text),
        None => {
            let value = json!({"modelVersion": MODEL_VERSION, "dependencies": {}});
            let after = match pretty(&value) {
                Ok(text) => text,
                Err(_) => return,
            };
            b.push(
                format!("configuration:{}", rel_id(b.root, &canonical)),
                MigrationCategory::Configuration,
                DiagnosticSeverity::Information,
                ".",
                "Create Hvigor configuration",
                format!("Add hvigor/hvigor-config.json5 with modelVersion {MODEL_VERSION}."),
                &canonical,
                1,
                1,
                String::new(),
                after,
                "modelVersion",
                "ohos-hvigor-model",
                false,
            );
            return;
        }
    };
    let Ok(old) = parse(&before, &path) else {
        return;
    };
    let Some(map) = old.as_object() else {
        return;
    };
    let current = map
        .get("modelVersion")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if !current.is_empty() && !model_version_outdated(current) {
        return;
    }
    let mut next = old.clone();
    if let Some(fields) = next.as_object_mut() {
        fields.insert("modelVersion".into(), Value::String(MODEL_VERSION.into()));
    }
    let Ok(after) = patch(&before, &old, &next) else {
        return;
    };
    if after == before {
        return;
    }
    let detail = if current.is_empty() {
        format!("Add modelVersion {MODEL_VERSION}.")
    } else {
        format!("Upgrade modelVersion from {current} to {MODEL_VERSION}.")
    };
    b.push(
        format!("configuration:{}", rel_id(b.root, &path)),
        MigrationCategory::Configuration,
        DiagnosticSeverity::Warning,
        ".",
        "Update Hvigor model version",
        detail,
        &path,
        1,
        1,
        before,
        after,
        "modelVersion",
        "ohos-hvigor-model",
        false,
    );
}

fn migrate_oh_package(
    b: &mut Builder<'_>,
    dir: &Path,
    module: &str,
) -> CoreResult<BTreeMap<String, String>> {
    let mut promoted = BTreeMap::new();
    let package_json = dir.join("package.json");
    let legacy = read_text(b.root, &package_json)?.and_then(|raw| {
        let value = parse(&raw, &package_json).ok()?;
        value.as_object()?;
        Some((raw, value))
    });
    let oh_path = dir.join("oh-package.json5");
    let oh_raw = read_text(b.root, &oh_path)?;
    if let Some(raw) = oh_raw {
        let old = parse(&raw, &oh_path)?;
        let Some(fields) = old.as_object() else {
            return Ok(promoted);
        };
        let mut next = old.clone();
        let mut changed = false;
        let model = fields
            .get("modelVersion")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if model.is_empty() || model_version_outdated(model) {
            if let Some(map) = next.as_object_mut() {
                map.insert("modelVersion".into(), Value::String(MODEL_VERSION.into()));
            }
            changed = true;
        }
        if let Some((_, legacy)) = &legacy {
            for (section, target) in [
                ("dependencies", "dependencies"),
                ("devDependencies", "devDependencies"),
            ] {
                let Some(entries) = legacy[section].as_object() else {
                    continue;
                };
                for (name, version) in entries {
                    if name.starts_with("@ohos/hvigor") || !version.is_string() {
                        continue;
                    }
                    let exists = ["dependencies", "devDependencies"]
                        .iter()
                        .any(|key| fields.get(*key).and_then(|v| v.get(name)).is_some());
                    if exists {
                        continue;
                    }
                    let map = next
                        .as_object_mut()
                        .unwrap()
                        .entry(target)
                        .or_insert_with(|| json!({}));
                    if let Some(map) = map.as_object_mut() {
                        map.insert(name.clone(), version.clone());
                        changed = true;
                    }
                }
            }
        }
        if !changed {
            return Ok(promoted);
        }
        let after = patch(&raw, &old, &next)?;
        if after == raw {
            return Ok(promoted);
        }
        let category = if legacy.is_some() {
            MigrationCategory::Dependency
        } else {
            MigrationCategory::Configuration
        };
        b.push(
            format!("{}:{}", category.id(), rel_id(b.root, &oh_path)),
            category,
            DiagnosticSeverity::Warning,
            module,
            if legacy.is_some() {
                "Sync OHPM manifest"
            } else {
                "Update OHPM model version"
            },
            format!(
                "Update modelVersion and dependency declarations in {}.",
                relative(b.root, &oh_path)
            ),
            &oh_path,
            1,
            1,
            raw,
            after,
            "modelVersion",
            if legacy.is_some() {
                "ohos-ohpm-sync"
            } else {
                "ohos-ohpm-model"
            },
            false,
        );
        return Ok(promoted);
    }
    let Some((_, legacy)) = legacy else {
        return Ok(promoted);
    };
    if !ohpm_package_hint(b.root, dir) {
        return Ok(promoted);
    }
    let name = legacy["name"].as_str().unwrap_or_default();
    let version = legacy["version"].as_str().unwrap_or_default();
    if name.trim().is_empty() || version.trim().is_empty() {
        return Ok(promoted);
    }
    let mut next = legacy.clone();
    let Some(fields) = next.as_object_mut() else {
        return Ok(promoted);
    };
    fields.insert("modelVersion".into(), Value::String(MODEL_VERSION.into()));
    for section in ["dependencies", "devDependencies"] {
        if let Some(deps) = fields.get_mut(section).and_then(Value::as_object_mut) {
            let tools: Vec<String> = deps
                .keys()
                .filter(|name| name.starts_with("@ohos/hvigor"))
                .cloned()
                .collect();
            for tool in tools {
                if let Some(version) = deps.remove(&tool) {
                    promoted.insert(tool, version.as_str().unwrap_or_default().to_owned());
                }
            }
        }
    }
    let after = pretty(&next)?;
    b.push(
        format!("dependency:{}", rel_id(b.root, &oh_path)),
        MigrationCategory::Dependency,
        DiagnosticSeverity::Warning,
        module,
        "Create OHPM manifest",
        format!(
            "Generate {} from package.json and keep legacy package.json for review.",
            relative(b.root, &oh_path)
        ),
        &oh_path,
        1,
        1,
        String::new(),
        after,
        "oh-package.json5",
        "ohos-ohpm-manifest",
        false,
    );
    Ok(promoted)
}

fn plan_build_profile(b: &mut Builder<'_>, to_api: u32) {
    if to_api == 0 {
        return;
    }
    let path = b.root.join("build-profile.json5");
    let Ok(Some(raw)) = read_text(b.root, &path) else {
        return;
    };
    let Ok(old) = parse(&raw, &path) else {
        return;
    };
    let mut next = old.clone();
    let mut updated = Vec::new();
    if let Some(products) = next
        .pointer_mut("/app/products")
        .and_then(Value::as_array_mut)
    {
        for product in products {
            let Some(fields) = product.as_object_mut() else {
                continue;
            };
            let current = fields.get("compileSdkVersion").and_then(|value| {
                value
                    .as_str()
                    .map(str::to_owned)
                    .or_else(|| value.as_u64().map(|number| number.to_string()))
            });
            if let Some(current) = current {
                let digits: String = current.chars().filter(|c| c.is_ascii_digit()).collect();
                if digits
                    .parse::<u32>()
                    .ok()
                    .is_some_and(|value| value < to_api)
                {
                    fields.insert(
                        "compileSdkVersion".into(),
                        Value::String(to_api.to_string()),
                    );
                    updated.push(current);
                }
            }
        }
    }
    if updated.is_empty() {
        return;
    }
    let Ok(after) = patch(&raw, &old, &next) else {
        return;
    };
    if after == raw {
        return;
    }
    b.push(
        format!("configuration:{}", rel_id(b.root, &path)),
        MigrationCategory::Configuration,
        DiagnosticSeverity::Information,
        ".",
        "Raise compile SDK version",
        format!("Set compileSdkVersion to API {to_api} for major-version builds."),
        &path,
        1,
        1,
        raw,
        after,
        "compileSdkVersion",
        "ohos-compile-sdk",
        false,
    );
}

fn plan_permissions(b: &mut Builder<'_>, modules: &[open_deveco_core::ModuleInfo]) {
    for module in modules {
        let path = module.root.join("src/main/module.json5");
        let Ok(Some(raw)) = read_text(b.root, &path) else {
            continue;
        };
        let Ok(value) = parse(&raw, &path) else {
            continue;
        };
        for item in value
            .pointer("/module/requestPermissions")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let Some(name) = item.get("name").and_then(Value::as_str) else {
                continue;
            };
            let missing = item
                .get("reason")
                .and_then(Value::as_str)
                .is_none_or(|reason| reason.trim().is_empty());
            if !missing {
                continue;
            }
            b.push(
                format!("permission:{}:{name}", rel_id(b.root, &path)),
                MigrationCategory::Permission,
                DiagnosticSeverity::Warning,
                &module.name,
                "Add a permission reason",
                format!("Declare a user-facing reason string for {name} in module.json5."),
                &path,
                1,
                1,
                String::new(),
                String::new(),
                name,
                "ohos-permission-reason",
                true,
            );
        }
    }
}

fn plan_model(b: &mut Builder<'_>, modules: &[open_deveco_core::ModuleInfo]) {
    for module in modules {
        let main = module.root.join("src/main");
        let legacy = main.join("config.json");
        if read_text(b.root, &legacy).ok().flatten().is_none() {
            continue;
        }
        if main.join("module.json5").is_file() {
            continue;
        }
        b.push(
            format!("model:{}", rel_id(b.root, &legacy)),
            MigrationCategory::Model,
            DiagnosticSeverity::Error,
            &module.name,
            "Migrate FA module to Stage",
            "Replace config.json with Stage module.json5 and move abilities and pages before targeting the new model.".into(),
            &legacy,
            1,
            1,
            String::new(),
            String::new(),
            "module.json5",
            "ohos-model-fa",
            true,
        );
    }
}

pub(crate) fn plan(
    _manager: &ProjectManager,
    req: &MigrationPlanRequest,
) -> CoreResult<MigrationPlan> {
    let root = req.root.canonicalize().map_err(io)?;
    let modules: Vec<open_deveco_core::ModuleInfo> = req
        .modules
        .iter()
        .map(|module| {
            let path = if module.root.is_absolute() {
                module.root.clone()
            } else {
                root.join(&module.root)
            };
            open_deveco_core::ModuleInfo {
                root: path.canonicalize().unwrap_or(path),
                ..module.clone()
            }
        })
        .collect();
    let categories: BTreeSet<MigrationCategory> = if req.categories.is_empty() {
        MigrationCategory::ALL.into_iter().collect()
    } else {
        req.categories.iter().copied().collect()
    };
    let wanted = |category: MigrationCategory| categories.contains(&category);
    let mut builder = Builder {
        root: &root,
        changes: Vec::new(),
        notes: Vec::new(),
    };
    if wanted(MigrationCategory::Configuration) {
        plan_hvigor(&mut builder);
        plan_build_profile(&mut builder, req.to_api);
    }
    if wanted(MigrationCategory::Dependency) || wanted(MigrationCategory::Configuration) {
        let mut dirs: Vec<(PathBuf, String)> = vec![(root.clone(), ".".into())];
        for module in &modules {
            let dir = module.root.clone();
            if dir.starts_with(&root) && !dirs.iter().any(|(d, _)| *d == dir) {
                dirs.push((dir, module.name.clone()));
            }
        }
        let mut promoted = BTreeMap::new();
        for (dir, module) in &dirs {
            if let Ok(items) = migrate_oh_package(&mut builder, dir, module) {
                for (name, version) in items {
                    promoted.insert(name, version);
                }
            }
        }
        if !promoted.is_empty() {
            builder.changes.retain(|change| {
                change.id
                    != format!(
                        "configuration:{}",
                        rel_id(&root, &root.join("hvigor/hvigor-config.json5"))
                    )
            });
            plan_promoted_hvigor(&mut builder, promoted);
        }
    }
    if wanted(MigrationCategory::Permission) {
        plan_permissions(&mut builder, &modules);
    }
    if wanted(MigrationCategory::Model) {
        plan_model(&mut builder, &modules);
    }
    let mut seen = BTreeSet::new();
    builder
        .changes
        .retain(|change| seen.insert(change.id.clone()));
    builder.changes.sort_by(|a, b| {
        let rank = |c: MigrationCategory| {
            MigrationCategory::ALL
                .iter()
                .position(|v| *v == c)
                .unwrap_or(usize::MAX)
        };
        rank(a.category)
            .cmp(&rank(b.category))
            .then_with(|| a.module.cmp(&b.module))
            .then_with(|| a.file.cmp(&b.file))
            .then_with(|| a.id.cmp(&b.id))
    });
    let files = builder
        .changes
        .iter()
        .map(|c| c.file.clone())
        .collect::<BTreeSet<_>>()
        .len();
    Ok(MigrationPlan {
        files,
        changes: builder.changes,
        notes: builder.notes,
    })
}

fn plan_promoted_hvigor(b: &mut Builder<'_>, promoted: BTreeMap<String, String>) {
    let path = b.root.join("hvigor/hvigor-config.json5");
    let Ok(Some(raw)) = read_text(b.root, &path) else {
        return;
    };
    let Ok(old) = parse(&raw, &path) else {
        return;
    };
    if old.as_object().is_none() {
        return;
    }
    let mut next = old.clone();
    if let Some(target) = next.as_object_mut() {
        target.insert("modelVersion".into(), Value::String(MODEL_VERSION.into()));
        let deps = target.entry("dependencies").or_insert_with(|| json!({}));
        if let Some(deps) = deps.as_object_mut() {
            for (name, version) in promoted {
                deps.insert(name, Value::String(version));
            }
        }
    }
    if next == old {
        return;
    }
    let Ok(after) = patch(&raw, &old, &next) else {
        return;
    };
    if after == raw {
        return;
    }
    if let Some(existing) = b
        .changes
        .iter_mut()
        .find(|change| change.file == path && change.category == MigrationCategory::Configuration)
    {
        existing.after = after;
        existing.detail =
            "Move Hvigor tool dependencies from package.json and align modelVersion.".into();
        existing.code = Some("ohos-hvigor-deps".into());
        return;
    }
    b.push(
        format!("configuration:{}", rel_id(b.root, &path)),
        MigrationCategory::Configuration,
        DiagnosticSeverity::Warning,
        ".",
        "Move Hvigor tool dependencies",
        "Move Hvigor tool dependencies from package.json and align modelVersion.".into(),
        &path,
        1,
        1,
        raw,
        after,
        "dependencies",
        "ohos-hvigor-deps",
        false,
    );
}

pub(crate) fn apply(
    manager: &ProjectManager,
    root: &Path,
    changes: &[MigrationChange],
) -> CoreResult<MigrationApplyReport> {
    if changes.is_empty() {
        return Ok(MigrationApplyReport::default());
    }
    let root = root.canonicalize().map_err(io)?;
    let _lock = write::WRITER
        .lock()
        .map_err(|_| io("Previous write interrupted"))?;
    let mut edits = Vec::new();
    let mut applied = Vec::new();
    let mut files = Vec::new();
    let mut seen = BTreeSet::new();
    for change in changes {
        if !change.applicable() {
            return Err(invalid(format!(
                "Migration change requires manual review: {}",
                change.title
            )));
        }
        if change.after.is_empty() {
            return Err(invalid("Migration change has no output content"));
        }
        if !change.file.starts_with(&root) {
            return Err(invalid("Migration path outside project root"));
        }
        if !seen.insert(change.file.clone()) {
            return Err(invalid(format!(
                "Conflicting migration changes target {}",
                change.file.display()
            )));
        }
        let current = write::read(&root, &change.file)?;
        let expected_absent = change.before.is_empty();
        let matches = match &current {
            None => expected_absent,
            Some(bytes) if expected_absent => bytes.is_empty(),
            Some(bytes) => bytes == change.before.as_bytes(),
        };
        if !matches {
            return Err(invalid(format!(
                "File changed since preview: {}",
                change.file.display()
            )));
        }
        if let Some(bytes) = &current
            && let Ok(text) = std::str::from_utf8(bytes)
        {
            let relative = relative(&root, &change.file);
            if !relative.is_empty() {
                manager.save_local_history(&root, &relative, text, Some("Before migration"))?;
            }
        }
        edits.push(write::Edit {
            path: change.file.clone(),
            old: current,
            next: Some(change.after.as_bytes().to_vec()),
        });
        applied.push(change.id.clone());
        files.push(change.file.clone());
    }
    write::commit(&root, &edits, &[], &[], &AtomicBool::new(false))?;
    Ok(MigrationApplyReport { applied, files })
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_deveco_core::{ModuleInfo, ModuleKind};
    use std::fs;

    fn temp_project() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("entry/src/main/ets")).unwrap();
        fs::create_dir_all(root.join("hvigor")).unwrap();
        fs::write(
            root.join("build-profile.json5"),
            "{ // note\napp:{products:[{name:'default',compatibleSdkVersion:12,compileSdkVersion:12}]}}",
        )
        .unwrap();
        fs::write(
            root.join("hvigor/hvigor-config.json5"),
            "{ // keep\nmodelVersion:'4.0.0', dependencies:{} }",
        )
        .unwrap();
        fs::write(
            root.join("entry/oh-package.json5"),
            "{ // keep\nname:'entry', version:'1.0.0', dependencies:{} }",
        )
        .unwrap();
        fs::write(
            root.join("entry/package.json"),
            r#"{"name":"entry","version":"1.0.0","dependencies":{"@ohos/hvigor":"5.0.0","dayjs":"^1.11.0"}}"#,
        )
        .unwrap();
        fs::write(
            root.join("entry/src/main/config.json"),
            r#"{"module":{"name":"entry"}}"#,
        )
        .unwrap();
        dir
    }

    fn request(root: &Path) -> MigrationPlanRequest {
        MigrationPlanRequest {
            root: root.to_path_buf(),
            product_name: "default".into(),
            modules: vec![ModuleInfo {
                name: "entry".into(),
                root: root.join("entry"),
                kind: ModuleKind::Entry,
                targets: vec![],
                abilities: vec![],
                device_types: vec![],
            }],
            from_api: 12,
            to_api: 26,
            memory_mb: 4096,
            categories: vec![],
        }
    }

    #[test]
    fn plans_previews_and_applies_config_dependency_and_model_changes() {
        let dir = temp_project();
        let root = dir.path();
        let manager = ProjectManager::with_db_path(root.join("test.sqlite"));
        let plan = plan(&manager, &request(root)).unwrap();
        let dependency = plan
            .changes
            .iter()
            .find(|c| c.category == MigrationCategory::Dependency)
            .unwrap();
        assert!(dependency.after.contains("modelVersion"));
        assert!(dependency.after.contains("dayjs"));
        let model = plan
            .changes
            .iter()
            .find(|c| c.category == MigrationCategory::Model)
            .unwrap();
        assert!(model.manual);
        let build = plan
            .changes
            .iter()
            .find(|c| c.code.as_deref() == Some("ohos-compile-sdk"))
            .unwrap();
        assert!(build.after.contains("26"));
        assert!(plan.notes.is_empty() || plan.notes.iter().any(|n| n.contains("FA model")));

        let report = apply(&manager, root, std::slice::from_ref(dependency)).unwrap();
        assert_eq!(report.applied, vec![dependency.id.clone()]);
        let manifest = fs::read_to_string(root.join("entry/oh-package.json5")).unwrap();
        assert!(manifest.contains("modelVersion"));
        assert!(manifest.contains("dayjs"));
        assert!(manifest.contains("// keep"));
        let stale = apply(&manager, root, std::slice::from_ref(dependency));
        assert!(stale.is_err());
    }

    #[test]
    fn applies_unopened_manifest_creation_and_rejects_manual_changes() {
        let dir = temp_project();
        let root = dir.path();
        fs::remove_file(root.join("entry/oh-package.json5")).unwrap();
        let manager = ProjectManager::with_db_path(root.join("test.sqlite"));
        let plan = plan(&manager, &request(root)).unwrap();
        let create = plan
            .changes
            .iter()
            .find(|c| c.code.as_deref() == Some("ohos-ohpm-manifest"))
            .unwrap();
        assert!(create.before.is_empty());
        let applied = apply(&manager, root, std::slice::from_ref(create)).unwrap();
        assert_eq!(applied.applied.len(), 1);
        assert!(root.join("entry/oh-package.json5").is_file());
        let manual = plan.changes.iter().find(|c| c.manual).unwrap();
        assert!(apply(&manager, root, std::slice::from_ref(manual)).is_err());
    }
}
