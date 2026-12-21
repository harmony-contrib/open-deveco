//! A per-target source inventory, independent of output mtimes. V1 paths
//! are relative to the module's default ets directory. V2 paths are absolute.
use super::*;
use sha2::{Digest, Sha256};
use std::{collections::BTreeSet, io::Read, path::Component, sync::atomic::AtomicBool};

pub(super) fn digest(path: &Path, cancel: &AtomicBool) -> CoreResult<String> {
    if !path.symlink_metadata().map_err(failure)?.is_file() {
        return Err(failure(format!("Expected regular file {}", path.display())));
    }
    let mut file = fs::File::open(path).map_err(failure)?;
    let mut hash = Sha256::new();
    let mut block = [0u8; 65536];
    loop {
        if cancel.load(Ordering::Acquire) {
            return Err(failure("build cancelled"));
        }
        let n = file.read(&mut block).map_err(failure)?;
        if n == 0 {
            break;
        }
        hash.update(&block[..n]);
    }
    Ok(format!("{:x}", hash.finalize()))
}

fn checked_relative(path: &Path) -> CoreResult<()> {
    if path.as_os_str().is_empty()
        || path
            .components()
            .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
    {
        return Err(failure(format!("Invalid reload path {}", path.display())));
    }
    Ok(())
}

fn profiles(layout: &Layout, req: &BuildRequest) -> CoreResult<BTreeSet<PathBuf>> {
    let mut roots = BTreeSet::new();
    for name in ["main", &layout.target] {
        roots.insert(layout.module.join("src").join(name));
    }
    for dir in [&layout.workspace, &layout.module] {
        let file = dir.join("build-profile.json5");
        let text = match fs::read_to_string(file) {
            Ok(data) => data,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(failure(e)),
        };
        let profile: Value = json5::from_str(&text).map_err(failure)?;
        let profile = if dir == &layout.workspace && profile["modules"].is_array() {
            let Some(module) = profile["modules"]
                .as_array()
                .unwrap()
                .iter()
                .find(|v| v["name"] == req.module_name)
            else {
                continue;
            };
            module
        } else {
            &profile
        };
        let targets = profile["targets"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|v| v["name"] == layout.target);
        for entry in std::iter::once(profile).chain(targets) {
            for config in [&entry["source"], entry] {
                for item in config["sourceRoots"].as_array().into_iter().flatten() {
                    let path = Path::new(
                        item.as_str()
                            .ok_or_else(|| failure("Invalid sourceRoots entry"))?,
                    );
                    let path = layout.module.join(path);
                    if !path.try_exists().map_err(failure)? {
                        continue;
                    }
                    let path = path.canonicalize().map_err(failure)?;
                    if !path.starts_with(&layout.workspace) || !path.is_dir() {
                        return Err(failure(format!(
                            "Source root outside workspace: {}",
                            path.display()
                        )));
                    }
                    roots.insert(path);
                }
            }
        }
    }
    Ok(roots)
}

fn visit(
    layout: &Layout,
    dir: &Path,
    resources: Option<&Path>,
    cancel: &AtomicBool,
    files: &mut Value,
) -> CoreResult<()> {
    let resources =
        resources.or_else(|| (dir.file_name().is_some_and(|s| s == "resources")).then_some(dir));
    if dir
        .ancestors()
        .take_while(|path| *path != layout.workspace)
        .any(|p| p.is_symlink())
    {
        return Err(failure(format!("Linked source root: {}", dir.display())));
    }
    let children = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(failure(e)),
    };
    for item in children {
        let entry = item.map_err(failure)?;
        let path = entry.path();
        let ty = entry.file_type().map_err(failure)?;
        if ty.is_dir() {
            if !matches!(
                path.file_name().and_then(|s| s.to_str()),
                Some("build" | ".git" | ".hvigor" | "node_modules" | "oh_modules")
            ) {
                visit(layout, &path, resources, cancel, files)?;
            }
        } else if ty.is_file()
            && entry.file_name() != ".DS_Store"
            && (resources.is_some()
                || matches!(
                    path.extension().and_then(|s| s.to_str()),
                    Some("ets" | "ts" | "js" | "mjs" | "cjs")
                ))
        {
            let key = path
                .strip_prefix(&layout.workspace)
                .map_err(failure)?
                .to_str()
                .ok_or_else(|| failure("Invalid UTF-8 in reload source path"))?;
            let root = resources
                .map(|p| p.strip_prefix(&layout.workspace))
                .transpose()
                .map_err(failure)?;
            if files.get(key).is_none() {
                files[key] = json!({"digest":digest(&path,cancel)?,"resources":root});
            }
        }
    }
    Ok(())
}

pub(super) fn scan(layout: &Layout, req: &BuildRequest, cancel: &AtomicBool) -> CoreResult<Value> {
    let mut files = json!({});
    for root in profiles(layout, req)? {
        visit(layout, &root, None, cancel, &mut files)?;
    }
    Ok(files)
}

pub(super) struct Changes {
    pub list: Value,
    pub scripts: bool,
    pub resources: bool,
    pub deleted_scripts: bool,
    pub hot: bool,
}

pub(super) fn compare(
    layout: &Layout,
    previous: &Value,
    current: &Value,
) -> CoreResult<Option<Changes>> {
    let previous = previous
        .as_object()
        .ok_or_else(|| failure("Missing original source inventory"))?;
    let current = current
        .as_object()
        .ok_or_else(|| failure("Missing current source inventory"))?;
    let mut modified = Vec::new();
    let mut absolute = Vec::new();
    let mut removed = Vec::new();
    let mut raw = Vec::new();
    let mut res = Vec::new();
    let mut added = false;
    let mut deleted_scripts = false;
    let mut deleted_resources = false;
    for key in previous
        .keys()
        .chain(current.keys())
        .collect::<BTreeSet<_>>()
    {
        if previous.get(key) == current.get(key) {
            continue;
        }
        let relative = Path::new(key);
        checked_relative(relative)?;
        let path = layout.workspace.join(relative);
        let base = layout
            .source
            .ancestors()
            .find(|root| path.starts_with(root))
            .ok_or_else(|| failure("Source outside workspace"))?;
        let mut name = PathBuf::new();
        for _ in layout
            .source
            .strip_prefix(base)
            .map_err(failure)?
            .components()
        {
            name.push("..");
        }
        name.push(path.strip_prefix(base).map_err(failure)?);
        let name = name.to_string_lossy().replace('\\', "/");
        let Some(file) = current.get(key) else {
            if previous[key]["resources"].is_string() {
                deleted_resources = true;
            } else {
                deleted_scripts = true;
            }
            removed.push(name);
            continue;
        };
        if let Some(dir) = file["resources"].as_str() {
            let root = layout.workspace.join(dir);
            let resource = json!({"filePath":path,"resourcePath":root});
            if path.starts_with(root.join("rawfile")) {
                raw.push(resource);
            } else {
                res.push(resource);
            }
        } else {
            added |= !previous.contains_key(key);
            modified.push(name);
            absolute.push(json!({"filePath":path}));
        }
    }
    let scripts = !modified.is_empty() || deleted_scripts;
    let resources = !raw.is_empty() || !res.is_empty() || deleted_resources;
    if !scripts && !resources {
        return Ok(None);
    }
    let hot = scripts && !added && !deleted_scripts && !resources;
    Ok(Some(Changes {
        scripts,
        resources,
        deleted_scripts,
        hot,
        list: json!({
            "modifiedFiles":modified,"modifiedFilesV2":absolute,"removedFiles":removed,
            "resources":{"resFile":res,"rawFile":raw}
        }),
    }))
}
