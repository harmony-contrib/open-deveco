//! Migrate only HarmonyOS npm workspaces. A reviewed ZIP precedes all writes.
use super::*;
use serde_json::json;

fn packages(project: &ProjectInfo) -> Vec<PathBuf> {
    std::iter::once(project.root.clone())
        .chain(project.modules.iter().map(|m| m.root.clone()))
        .collect()
}

fn harmony_package(root: &Path, dir: &Path, bytes: &[u8]) -> CoreResult<bool> {
    if dir != root {
        // Only modules registered in the HarmonyOS project are enumerated.
        return Ok(true);
    }
    let doc = parse(bytes)?;
    Ok(["dependencies", "devDependencies"].iter().any(|section| {
        ["@ohos/hvigor", "@ohos/hvigor-ohos-plugin"]
            .iter()
            .any(|name| doc[*section].get(*name).is_some())
    }) || dir.join("hvigorfile.ts").is_file()
        || dir.join("hvigorfile.js").is_file())
}

pub(crate) fn needs_migration(root: &Path) -> CoreResult<bool> {
    if !root.join("build-profile.json5").is_file() {
        return Ok(false);
    }
    let project = scanner::detect_project(root)?;
    for dir in packages(&project) {
        if dir.join("oh-package.json5").is_file() {
            continue;
        }
        if let Some(data) = write::read(&project.root, &dir.join("package.json"))?
            && harmony_package(&project.root, &dir, &data)?
        {
            return Ok(true);
        }
    }
    Ok(false)
}

fn relative(root: &Path, path: &Path) -> CoreResult<String> {
    let name = path
        .strip_prefix(root)
        .map_err(invalid)?
        .to_str()
        .ok_or_else(|| invalid("Expected UTF-8 package directory"))?
        .replace(std::path::MAIN_SEPARATOR, "/");
    archive::safe(&name)?;
    Ok(name)
}

fn settings(data: &[u8]) -> CoreResult<Vec<u8>> {
    let text = std::str::from_utf8(data).map_err(invalid)?;
    let mut out = String::new();
    for line in text.lines() {
        let key = line.trim();
        if !key.is_empty() && !key.starts_with(['#', ';']) {
            let (name, value) = key
                .split_once('=')
                .ok_or_else(|| invalid("Invalid .npmrc entry"))?;
            if !matches!(
                name.trim(),
                "registry" | "proxy" | "https-proxy" | "strict-ssl" | "cafile"
            ) && !name.trim().ends_with(":registry")
            {
                return Err(invalid(format!(
                    "Review unsupported .npmrc setting: {}",
                    name.trim()
                )));
            }
            if value.contains('@') || value.contains('\0') {
                return Err(invalid(
                    "Move registry credentials out of .npmrc before migration",
                ));
            }
        }
        out.push_str(line);
        out.push('\n');
    }
    Ok(out.into_bytes())
}

fn convert(data: &[u8], tools: &mut serde_json::Map<String, Value>) -> CoreResult<Value> {
    let mut source: Value = serde_json::from_slice(data).map_err(invalid)?;
    let fields = source
        .as_object_mut()
        .ok_or_else(|| invalid("Expected a package.json object"))?;
    for key in ["name", "version"] {
        if fields
            .get(key)
            .and_then(Value::as_str)
            .is_none_or(|s| s.trim().is_empty())
        {
            return Err(invalid(format!("Missing package {key}")));
        }
    }
    for key in ["dependencies", "devDependencies"] {
        if let Some(deps) = fields.get_mut(key) {
            let map = deps
                .as_object_mut()
                .ok_or_else(|| invalid(format!("Invalid {key}")))?;
            if map.values().any(|v| !v.is_string()) {
                return Err(invalid(format!("Expected {key} version strings")));
            }
            for name in ["@ohos/hvigor", "@ohos/hvigor-ohos-plugin"] {
                if let Some(version) = map.remove(name)
                    && let Some(existing) = tools.insert(name.into(), version.clone())
                    && existing != version
                {
                    return Err(invalid(format!("Conflicting {name} versions")));
                }
            }
        }
    }
    fields.entry("modelVersion").or_insert(json!("5.0.0"));
    Ok(source)
}

pub(super) fn plan(plan: &mut Plan) -> CoreResult<()> {
    if !needs_migration(&plan.root)? {
        return Err(invalid("No legacy HarmonyOS packages to migrate"));
    }
    let mut files = Files::new();
    let mut tools = serde_json::Map::new();
    let mut migrating = Vec::new();
    for dir in packages(&plan.project) {
        check_cancel(plan.cancel)?;
        let pkg = dir.join("package.json");
        let Some(data) = plan.target(&pkg)? else {
            continue;
        };
        if plan.target(&dir.join("oh-package.json5"))?.is_some()
            || !harmony_package(&plan.root, &dir, &data)?
        {
            continue;
        }
        let package = convert(&data, &mut tools)?;
        plan.create(dir.join("oh-package.json5"), pretty(&package)?)?;
        files.insert(relative(&plan.root, &pkg)?, data.clone());
        plan.change(pkg, Some(data), None)?;
        let legacy = dir.join(".npmrc");
        if let Some(rc) = plan.target(&legacy)? {
            plan.create(dir.join(".ohpmrc"), settings(&rc)?)?;
            files.insert(relative(&plan.root, &legacy)?, rc.clone());
            plan.change(legacy, Some(rc), None)?;
        }
        for file in ["package-lock.json", "npm-shrinkwrap.json"] {
            let lock = dir.join(file);
            if let Some(bytes) = plan.target(&lock)? {
                files.insert(relative(&plan.root, &lock)?, bytes.clone());
                plan.change(lock, Some(bytes), None)?;
            }
        }
        migrating.push(dir);
    }
    let config = plan.root.join("hvigor/hvigor-config.json5");
    let legacy = plan.root.join("hvigor-config.json5");
    let old = plan.target(&config)?;
    let top = plan.target(&legacy)?;
    if old.is_some() && top.is_some() {
        return Err(invalid(
            "Both legacy and current Hvigor configuration files exist",
        ));
    }
    let mut doc = old
        .as_ref()
        .or(top.as_ref())
        .map(|d| parse(d))
        .transpose()?
        .unwrap_or_else(|| json!({}));
    let map = doc
        .as_object_mut()
        .ok_or_else(|| invalid("Invalid Hvigor configuration"))?;
    map.entry("modelVersion").or_insert(json!("5.0.0"));
    let deps = map
        .entry("dependencies")
        .or_insert(json!({}))
        .as_object_mut()
        .ok_or_else(|| invalid("Invalid Hvigor dependencies"))?;
    for (name, version) in tools {
        if let Some(previous) = deps.insert(name.clone(), version.clone())
            && previous != version
        {
            return Err(invalid(format!(
                "Conflicting {name} in hvigor-config.json5"
            )));
        }
    }
    let next = if let Some(data) = old.as_ref().or(top.as_ref()) {
        patch(data, &doc)?
    } else {
        pretty(&doc)?
    };
    if let Some(data) = &old {
        files.insert(relative(&plan.root, &config)?, data.clone());
    }
    plan.change(config, old, Some(next))?;
    if let Some(bytes) = top {
        files.insert(relative(&plan.root, &legacy)?, bytes.clone());
        plan.change(legacy, Some(bytes), None)?;
    }
    let archive = archive::zip(&files, plan.cancel)?;
    let hash = format!("{:x}", Sha256::digest(&archive));
    let backup = plan
        .root
        .join(format!(".open-deveco/ohpm-backup-{}.zip", &hash[..16]));
    plan.create(backup.clone(), archive)?;
    plan.edits.rotate_right(1);
    plan.review.files.rotate_right(1);
    // Keep generated data recoverable even if the user had placed other
    // files in a build directory. Never follow a link or move a module.
    let output_backup = backup.with_extension("outputs");
    if output_backup.try_exists().map_err(io)? {
        return Err(invalid("Migration output backup already exists"));
    }
    for dir in migrating {
        for file in ["build", ".hvigor", ".cxx"] {
            let source = dir.join(file);
            match source.symlink_metadata() {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(io(e)),
                Ok(m)
                    if m.is_dir()
                        && !plan
                            .project
                            .modules
                            .iter()
                            .any(|m| m.root.starts_with(&source)) => {}
                _ => {
                    return Err(invalid(format!(
                        "Unexpected build directory: {}",
                        source.display()
                    )));
                }
            }
            let target = output_backup.join(relative(&plan.root, &source)?);
            plan.review.files.push(source.clone());
            plan.review.archived_outputs.push((source, target));
        }
    }
    plan.review.backup = Some(backup);
    plan.review.install_dependencies = true;
    Ok(())
}
