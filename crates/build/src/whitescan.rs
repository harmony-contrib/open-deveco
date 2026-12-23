//! WhiteScan trusted-list rule writing for release preparation.
use open_deveco_core::{CoreError, CoreResult, WhiteScanEntry};
use serde_json::Value;
use std::{
    fs,
    path::{Component, Path, PathBuf},
};

fn invalid(message: impl ToString) -> CoreError {
    CoreError::InvalidInput(message.to_string())
}

fn io(error: impl ToString) -> CoreError {
    CoreError::ProcessFailed(error.to_string())
}

fn safe_relative(path: &Path) -> CoreResult<PathBuf> {
    let mut clean = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::Normal(part) => clean.push(part),
            Component::RootDir | Component::Prefix(_) | Component::ParentDir => {
                return Err(invalid("Expected a relative path inside the project"));
            }
        }
    }
    if clean.as_os_str().is_empty() {
        return Err(invalid("Expected a non-empty relative path"));
    }
    Ok(clean)
}

fn read_json5(path: &Path) -> CoreResult<Value> {
    match fs::read_to_string(path) {
        Ok(text) => json5::from_str(&text).map_err(invalid),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            Err(invalid(format!("Missing {}", path.display())))
        }
        Err(error) => Err(io(error)),
    }
}

fn module_root(root: &Path, module: &str) -> CoreResult<PathBuf> {
    let profile = read_json5(&root.join("build-profile.json5"))?;
    let entry = profile["modules"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|item| item["name"].as_str() == Some(module))
        .ok_or_else(|| invalid(format!("Unknown module: {module}")))?;
    let src = entry["srcPath"]
        .as_str()
        .filter(|path| !path.trim().is_empty())
        .unwrap_or(module);
    let relative = safe_relative(Path::new(src.trim_start_matches("./")))?;
    let directory = root.join(relative);
    let canonical_root = root.canonicalize().map_err(io)?;
    let canonical = directory.canonicalize().map_err(io)?;
    if !canonical.starts_with(&canonical_root) || canonical == canonical_root {
        return Err(invalid("Module directory escapes the project"));
    }
    Ok(canonical)
}

fn rule_file_name(module_root: &Path, mode: &str) -> CoreResult<PathBuf> {
    let profile = read_json5(&module_root.join("build-profile.json5")).unwrap_or(Value::Null);
    let variant = profile["buildOptionSet"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|item| item["name"].as_str() == Some(mode));
    for source in [
        variant.map(|item| &item["arkOptions"]["obfuscation"]["ruleOptions"]["files"]),
        Some(&profile["buildOption"]["arkOptions"]["obfuscation"]["ruleOptions"]["files"]),
    ]
    .into_iter()
    .flatten()
    {
        if let Some(path) = source
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .find(|path| !path.trim().is_empty())
        {
            let relative = safe_relative(Path::new(path.trim_start_matches("./")))?;
            if relative.extension().and_then(|ext| ext.to_str()) != Some("txt") {
                return Err(invalid("Expected a relative .txt ArkGuard rule file"));
            }
            return Ok(relative);
        }
    }
    Ok(PathBuf::from("obfuscation-rules.txt"))
}

pub(crate) fn apply_entries(
    root: &Path,
    module: &str,
    mode: &str,
    entries: &[WhiteScanEntry],
) -> CoreResult<PathBuf> {
    let mode = if mode.trim().is_empty() {
        "release"
    } else {
        mode.trim()
    };
    let directory = module_root(root, module)?;
    let relative = rule_file_name(&directory, mode)?;
    let path = directory.join(&relative);
    let parent = path
        .parent()
        .ok_or_else(|| invalid("Invalid ArkGuard rule path"))?
        .canonicalize()
        .map_err(io)?;
    if !parent.starts_with(&directory) {
        return Err(invalid("ArkGuard rule file escapes the module"));
    }
    let existing = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(io(error)),
    };
    if existing.len() > 4 * 1024 * 1024 {
        return Err(invalid("ArkGuard rule file is too large"));
    }
    let merged = open_deveco_core::whitescan::merge_whitescan_rules(&existing, entries);
    if merged != existing {
        fs::write(&path, merged).map_err(io)?;
    }
    Ok(path.canonicalize().unwrap_or(path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_deveco_core::WhiteScanCategory;
    use open_deveco_core::whitescan::WhiteScanDirective;

    fn entry(value: &str) -> WhiteScanEntry {
        WhiteScanEntry {
            category: WhiteScanCategory::StringAccess,
            directive: WhiteScanDirective::KeepPropertyName,
            value: value.into(),
            module: "entry".into(),
            file: None,
            line: 1,
            reason: "test".into(),
            sample: String::new(),
        }
    }

    fn project() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        fs::write(
            root.join("build-profile.json5"),
            "{ modules: [{ name: 'entry', srcPath: './entry' }] }",
        )
        .unwrap();
        fs::create_dir_all(root.join("entry")).unwrap();
        fs::write(
            root.join("entry/build-profile.json5"),
            "{ buildOptionSet: [{ name: 'release', arkOptions: { obfuscation: { ruleOptions: { files: ['./release-rules.txt'] } } } }] }",
        )
        .unwrap();
        fs::write(
            root.join("entry/release-rules.txt"),
            "# keep this comment\n-enable-property-obfuscation\n",
        )
        .unwrap();
        (dir, root)
    }

    #[test]
    fn writes_selected_variant_rule_file_and_preserves_comments() -> CoreResult<()> {
        let (_dir, root) = project();
        let path = apply_entries(
            &root,
            "entry",
            "release",
            &[entry("nickName"), entry("tenantId")],
        )?;
        assert_eq!(
            path,
            root.join("entry/release-rules.txt").canonicalize().unwrap()
        );
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("# keep this comment"));
        assert!(text.contains("-enable-property-obfuscation"));
        assert!(text.contains("-keep-property-name\nnickName\ntenantId"));
        // Reapplying new selection updates the managed block.
        let updated = apply_entries(&root, "entry", "release", &[entry("tenantId")])?;
        let text = fs::read_to_string(updated).unwrap();
        assert!(text.contains("tenantId"));
        assert!(!text.contains("nickName"));
        assert!(text.contains("# keep this comment"));
        Ok(())
    }

    #[test]
    fn falls_back_to_default_rule_file_and_creates_it() -> CoreResult<()> {
        let (_dir, root) = project();
        fs::write(root.join("entry/build-profile.json5"), "{}").unwrap();
        let path = apply_entries(&root, "entry", "release", &[entry("userId")])?;
        assert_eq!(
            path,
            root.join("entry/obfuscation-rules.txt")
                .canonicalize()
                .unwrap()
        );
        assert!(fs::read_to_string(path).unwrap().contains("userId"));
        Ok(())
    }

    #[test]
    fn rejects_unknown_modules_and_escaping_paths() {
        let (_dir, root) = project();
        assert!(apply_entries(&root, "missing", "release", &[entry("x")]).is_err());
        fs::write(
            root.join("entry/build-profile.json5"),
            "{ buildOption: { arkOptions: { obfuscation: { ruleOptions: { files: ['../outside.txt'] } } } } }",
        )
        .unwrap();
        assert!(apply_entries(&root, "entry", "release", &[entry("x")]).is_err());
    }
}
