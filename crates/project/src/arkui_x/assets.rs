//! Validate the entire staged tree before publishing any generated file.
use super::*;
use crate::scaffold::plan;
use serde_json::Value;
use std::collections::BTreeMap;

pub(super) const BRIDGE: &str = ".arkui-x";
pub(super) const CONFIG: &str = ".arkui-x/arkui-x-config.json5";
pub(super) const INFO: &str = ".projectInfo";

pub(super) struct File {
    pub data: Vec<u8>,
    pub executable: bool,
}
pub(super) type Files = BTreeMap<PathBuf, File>;

pub(super) fn json(bytes: &[u8]) -> CoreResult<Value> {
    json5::from_str(std::str::from_utf8(bytes).map_err(invalid)?).map_err(invalid)
}

pub(super) fn validate(path: &Path, meta: &fs::Metadata) -> CoreResult<()> {
    if meta.is_symlink() || !meta.is_file() || meta.len() > 32 * 1024 * 1024 {
        return Err(invalid(format!("Unsafe ACE file: {}", path.display())));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.nlink() != 1 {
            return Err(invalid("Linked files cannot be converted"));
        }
    }
    Ok(())
}

pub(super) fn safe_read(root: &Path, relative: &Path) -> CoreResult<Vec<u8>> {
    let path = root.join(relative);
    plan::check(root, &path)?;
    validate(&path, &path.symlink_metadata().map_err(failed)?)?;
    fs::read(path).map_err(failed)
}

pub(super) fn collect(root: &Path, relative: &Path, cancel: &AtomicBool) -> CoreResult<Files> {
    let mut files = Files::new();
    let mut pending = vec![relative.to_owned()];
    let mut count = 0;
    let mut total = 0;
    while let Some(dir) = pending.pop() {
        let path = root.join(&dir);
        if !path.symlink_metadata().map_err(failed)?.is_dir() {
            return Err(invalid("Expected a local ArkUI-X directory"));
        }
        for entry in fs::read_dir(path).map_err(failed)? {
            check(cancel)?;
            count += 1;
            if count > 8000 || dir.components().count() > 64 {
                return Err(invalid("Too many ACE output files"));
            }
            let entry = entry.map_err(failed)?;
            let name = entry.file_name();
            let name = name
                .to_str()
                .filter(|s| !s.contains([':', '\\']) && !s.chars().any(char::is_control))
                .ok_or_else(|| invalid("Invalid ACE file name"))?;
            if matches!(
                name,
                ".git"
                    | ".gradle"
                    | ".idea"
                    | ".hvigor"
                    | "oh_modules"
                    | "node_modules"
                    | "DerivedData"
                    | "local.properties"
                    | "xcuserdata"
            ) {
                continue;
            }
            let meta = entry.path().symlink_metadata().map_err(failed)?;
            let rel = dir.join(name);
            if meta.is_dir() {
                if name != "build" {
                    pending.push(rel);
                }
                continue;
            }
            validate(&entry.path(), &meta)?;
            total += meta.len();
            if total > 128 * 1024 * 1024 {
                return Err(invalid("ACE output is too large"));
            }
            let executable = matches!(name, "gradlew" | "hvigorw") || name.ends_with(".sh");
            files.insert(
                rel,
                File {
                    data: fs::read(entry.path()).map_err(failed)?,
                    executable,
                },
            );
        }
    }
    Ok(files)
}

pub(super) fn bridge(files: &Files, required: Platforms, module: &str) -> CoreResult<()> {
    let config = files
        .get(Path::new(CONFIG))
        .ok_or_else(|| invalid("ACE did not create arkui-x-config.json5"))?;
    let config = json(&config.data)?;
    if config["crossplatform"] != true
        || !config["modules"]
            .as_array()
            .is_some_and(|names| names.iter().any(|v| v == module))
    {
        return Err(invalid(format!("ACE did not register module {module}")));
    }
    for (name, enabled) in [("android", required.android), ("ios", required.ios)] {
        let dir = Path::new(BRIDGE).join(name);
        let mut in_dir = files.iter().filter(|(path, _)| path.starts_with(&dir));
        let present = in_dir.clone().next().is_some();
        let valid = in_dir.any(|(path, file)| {
            !file.data.is_empty()
                && if name == "android" {
                    path.as_path() == dir.join("settings.gradle")
                        || path.as_path() == dir.join("settings.gradle.kts")
                } else {
                    path.ends_with("project.pbxproj")
                        && path
                            .parent()
                            .and_then(Path::extension)
                            .is_some_and(|ext| ext == "xcodeproj")
                }
        });
        if present != enabled
            || valid != enabled
            || config["platforms"]
                .as_array()
                .is_some_and(|list| list.iter().any(|p| p == name) != enabled)
        {
            return Err(invalid(format!(
                "Incomplete or unexpected {name} bridge from ACE"
            )));
        }
    }
    Ok(())
}

pub(super) fn write(root: &Path, rel: &Path, data: impl AsRef<[u8]>) -> CoreResult<()> {
    let target = root.join(rel);
    fs::create_dir_all(target.parent().unwrap()).map_err(failed)?;
    fs::write(target, data).map_err(failed)
}
