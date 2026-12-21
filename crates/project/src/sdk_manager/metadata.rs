//! Read component manifests from installed SDKs, without executing SDK tooling.
use super::*;

pub(super) fn api_number(value: &str) -> Option<u32> {
    let clean = value.trim().to_ascii_lowercase();
    let number = clean
        .strip_prefix("api")
        .map_or(clean.as_str(), |n| n.trim_start_matches(['-', '_', ' ']));
    if !number.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    number.parse::<u32>().ok().filter(|api| *api > 0)
}

fn metadata(dir: &Path) -> Option<Value> {
    ["oh-uni-package.json", "uni-package.json"]
        .iter()
        .find_map(|name| {
            let path = dir.join(name);
            let meta = fs::symlink_metadata(&path).ok()?;
            if !meta.is_file() || meta.len() > MAX_MANIFEST_BYTES as u64 {
                return None;
            }
            serde_json::from_slice(&fs::read(path).ok()?).ok()
        })
}

fn local_api(dir: &Path) -> Option<u32> {
    let value = metadata(dir)?;
    let api = &value["apiVersion"];
    api.as_str()
        .and_then(api_number)
        .or_else(|| u32::try_from(api.as_u64()?).ok().filter(|api| *api > 0))
}

fn revision(path: &Path) -> Option<String> {
    let value = metadata(path)?;
    value["version"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn children(dir: &Path) -> CoreResult<Vec<PathBuf>> {
    let entries = fs::read_dir(dir)
        .map_err(|err| CoreError::Internal(format!("{}: {err}", dir.display())))?;
    let mut paths = vec![];
    for entry in entries {
        let entry = entry.map_err(|err| CoreError::Internal(err.to_string()))?;
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            paths.push(entry.path());
        }
    }
    paths.sort();
    Ok(paths)
}

pub(super) fn scan(
    root: &Path,
    depth: usize,
    parent_api: Option<u32>,
    found: &mut Vec<SdkInstalledVersion>,
) -> CoreResult<()> {
    let name = root
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    let api = local_api(root).or_else(|| api_number(name)).or(parent_api);
    let mut components = Vec::new();
    let mut identified = None;
    for path in children(root)? {
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let key = name.to_ascii_lowercase();
        if matches!(
            key.as_str(),
            "sdk" | "contents" | "default" | "openharmony" | "hms"
        ) || api_number(&key).is_some()
        {
            if depth < 5 {
                scan(&path, depth + 1, api, found)?;
            }
            continue;
        }
        let component = match key.as_str() {
            "arm64-v8a" | "x86_64" => Some(SdkComponentKind::Native),
            "cj" => Some(SdkComponentKind::Cangjie),
            _ => SdkComponentKind::from_id(&key),
        };
        if let Some(kind) = component.filter(|c| *c != SdkComponentKind::Bundle) {
            if !components.contains(&kind) {
                components.push(kind);
            }
            identified = identified.or_else(|| local_api(&path));
        }
    }
    if let Some(level) = identified.or(api)
        && !components.is_empty()
    {
        found.push(SdkInstalledVersion {
            api_version: format!("API{level}"),
            root: root.into(),
            components,
            disk_size_bytes: dir_size(root),
        });
    }
    Ok(())
}

fn version_parts(version: &str) -> Option<Vec<u32>> {
    let mut parts = version
        .split('-')
        .next()?
        .split('.')
        .map(str::parse::<u32>)
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    while parts.last() == Some(&0) {
        parts.pop();
    }
    Some(parts)
}

pub(super) fn annotate(
    pkg: &mut SdkPackageInfo,
    sdk_root: &Path,
    installed: &[SdkInstalledVersion],
) {
    let target = sdk_install_target(sdk_root, &pkg.api_version, &pkg.component);
    let kind = pkg.component;
    let path = if target.is_dir() {
        Some(target)
    } else {
        installed
            .iter()
            .filter(|v| v.api_version == pkg.api_version)
            .filter(|v| {
                !v.root
                    .components()
                    .any(|c| c.as_os_str().eq_ignore_ascii_case("hms"))
            })
            .find_map(|v| match kind {
                SdkComponentKind::Bundle => Some(v.root.clone()),
                _ if v.components.contains(&kind) => Some(v.root.join(kind.id())),
                _ => None,
            })
    };
    let Some(path) = path else { return };
    let existing = installed.iter().find(|v| v.root == path);
    let version = revision(&path).or_else(|| {
        if kind != SdkComponentKind::Bundle {
            return None;
        }
        SdkComponentKind::ALL
            .iter()
            .find_map(|c| revision(&path.join(c.id())))
    });
    pkg.installed_version = version;
    pkg.update_available = pkg
        .installed_version
        .as_deref()
        .and_then(version_parts)
        .zip(version_parts(&pkg.version))
        .is_some_and(|(local, remote)| remote > local);
    pkg.installed = true;
    pkg.disk_size_bytes = existing.map_or_else(|| dir_size(&path), |v| v.disk_size_bytes);
    pkg.installed_path = Some(path);
}
