//! SDK 与 HarmonyOS / OpenHarmony 命令行工具链自动探测。

use std::env;
use std::path::{Path, PathBuf};

use open_deveco_core::ToolchainSettings;

/// 自动探测本机环境变量、常用安装目录及 `PATH` 中的 SDK 与工具链可执行文件。
pub fn detect_toolchain_settings() -> ToolchainSettings {
    let sdk_path = detect_sdk_path();
    let java_home = detect_java_home();
    detect_toolchain_with_sdk(sdk_path, java_home)
}

fn detect_toolchain_with_sdk(
    sdk_path: Option<String>,
    java_home: Option<String>,
) -> ToolchainSettings {
    let mut extra_bins = Vec::new();
    let mut ndk_path = None;
    let mut previewer_path = None;
    let mut hdc_path = None;
    if let Some(sdk) = sdk_path.as_deref() {
        let sdk_root = Path::new(sdk);
        let roots = sdk_version_roots(sdk_root);
        for root in &roots {
            for dir in [
                root.join("toolchains"),
                root.join("default").join("openharmony").join("toolchains"),
                root.join("default").join("hms").join("toolchains"),
            ] {
                extra_bins.push(dir);
            }
        }
        if extra_bins.is_empty() {
            extra_bins.push(sdk_root.join("toolchains"));
            extra_bins.push(
                sdk_root
                    .join("default")
                    .join("openharmony")
                    .join("toolchains"),
            );
            extra_bins.push(sdk_root.join("default").join("hms").join("toolchains"));
        }
        hdc_path = roots
            .iter()
            .find_map(|root| find_executable(&["hdc", "hdc.exe"], &[root.join("toolchains")]));
        ndk_path = roots.iter().find_map(|root| {
            [root.join("native"), root.join("default/openharmony/native")]
                .into_iter()
                .find(|dir| dir.is_dir())
                .map(|dir| dir.display().to_string())
        });
        previewer_path = roots.iter().find_map(|root| {
            [
                root.join("previewer"),
                root.join("previewer/common/bin"),
                root.join("ide/tools/previewer"),
            ]
            .into_iter()
            .find(|dir| dir.is_dir())
            .map(|dir| dir.display().to_string())
        });
    }
    if let Some(java) = java_home.as_deref() {
        extra_bins.push(Path::new(java).join("bin"));
    }
    if let Some(cargo_home) = env::var_os("CARGO_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
    {
        extra_bins.push(cargo_home.join("bin"));
    } else if let Some(home) = dirs::home_dir() {
        extra_bins.push(home.join(".cargo/bin"));
    }

    // Resolve the SDK's own preview toolchain before global launchers.
    // PATH may contain a package-manager shim with no installed hvigorw.
    let studio_tools = sdk_path
        .as_deref()
        .and_then(|sdk| {
            Path::new(sdk)
                .ancestors()
                .find(|dir| dir.join("tools/hvigor/bin").is_dir())
        })
        .map(|p| p.join("tools"));
    let bundled = |path: &str, executables: &[&str]| {
        studio_tools
            .as_ref()
            .and_then(|tools| check_dir(&tools.join(path), executables))
            .or_else(|| find_executable(executables, &extra_bins))
    };
    ToolchainSettings {
        sdk_path,
        arkdown_path: find_executable(
            &["arkdown", "arkdown.exe", "arkdown.cmd", "arkdown.bat"],
            &extra_bins,
        ),
        ohpm_path: find_executable(
            &["ohpm-rs", "ohpm-rs.exe", "ohpmrs", "ohpmrs.exe"],
            &extra_bins,
        ),
        hvigorw_path: bundled("hvigor/bin", &["hvigorw", "hvigorw.bat"]),
        hdc_path: hdc_path.or_else(|| find_executable(&["hdc", "hdc.exe"], &extra_bins)),
        node_path: bundled("node/bin", &["node", "node.exe"]),
        java_home,
        ndk_path,
        previewer_path,
        ..Default::default()
    }
}

/// 收集 SDK 根目录下所有可能的版本根，按 API 版本从高到低排序（首选最新版本）。
pub(crate) fn sdk_version_roots(sdk_root: &Path) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    let has_direct_components = ["toolchains", "native", "previewer", "ets"]
        .iter()
        .any(|rel| sdk_root.join(rel).exists());
    if has_direct_components {
        roots.push(sdk_root.to_path_buf());
    }
    for base in [
        sdk_root.to_path_buf(),
        sdk_root.join("default").join("openharmony"),
        sdk_root.join("default").join("hms"),
        sdk_root.join("openharmony"),
        sdk_root.join("default"),
    ] {
        let Ok(entries) = std::fs::read_dir(&base) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if name.starts_with("api") {
                roots.push(path);
            }
        }
    }
    roots.sort_by(|a, b| api_level(b).cmp(&api_level(a)).then_with(|| b.cmp(a)));
    roots.dedup();
    if !roots.contains(&sdk_root.to_path_buf()) && !roots.is_empty() {
        roots.push(sdk_root.to_path_buf());
    }
    roots
}

pub(crate) fn project_sdk_versions(root: &Path) -> Vec<open_deveco_core::ProjectSdkVersion> {
    let mut versions = std::collections::BTreeSet::new();
    for dir in sdk_version_roots(root).into_iter().chain([
        root.to_owned(),
        root.join("default/openharmony"),
        root.join("openharmony"),
    ]) {
        if dir
            .file_name()
            .is_some_and(|v| v.to_string_lossy().to_ascii_lowercase().starts_with("api"))
        {
            versions.insert(api_level(&dir));
        }
        for manifest in [
            "ets/oh-uni-package.json",
            "oh-uni-package.json",
            "js/oh-uni-package.json",
        ] {
            if let Ok(bytes) = std::fs::read(dir.join(manifest))
                && let Ok(meta) = serde_json::from_slice::<serde_json::Value>(&bytes)
                && let Some(level) = meta.get("apiVersion")
                && let Ok(n) = level.as_str().unwrap_or(&level.to_string()).parse::<u32>()
            {
                versions.insert(n);
            }
        }
    }
    let maximum = versions
        .iter()
        .copied()
        .filter(|n| (4..1000).contains(n))
        .max()
        .unwrap_or(0);
    // A bundled SDK can target earlier releases even when those SDKs are not installed.
    let mut releases = std::collections::BTreeMap::new();
    for base in [
        root.join("default"),
        root.to_owned(),
        root.parent().unwrap_or(root).to_owned(),
    ] {
        let path = base.join("hms/ets/build-tools/ts-checker-hooks/sdkApiVersionMap.json");
        if let Ok(bytes) = std::fs::read(path)
            && let Ok(map) =
                serde_json::from_slice::<std::collections::BTreeMap<String, Vec<String>>>(&bytes)
        {
            for (key, values) in map {
                if let Some(value) = values.first()
                    && let Some(api) = crate::scanner::parse_sdk_api(value)
                    && api <= maximum
                    && (key == api.to_string() || key == *value)
                {
                    releases.insert(api, value.clone());
                }
            }
            break;
        }
    }
    for &api in &versions {
        if (4..=maximum).contains(&api) {
            releases.entry(api).or_insert_with(|| {
                if api == 12 {
                    "5.0.0(12)".into()
                } else {
                    api.to_string()
                }
            });
        }
    }
    releases
        .into_iter()
        .rev()
        .map(|(api, version)| open_deveco_core::ProjectSdkVersion {
            api,
            version,
            installed: versions.contains(&api),
        })
        .collect()
}

fn api_level(path: &Path) -> u32 {
    path.file_name()
        .and_then(|n| n.to_str())
        .map(|name| {
            let digits: String = name
                .trim_start_matches(|c: char| !c.is_ascii_digit())
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect();
            digits.parse().unwrap_or(0)
        })
        .unwrap_or(0)
}

fn detect_sdk_path() -> Option<String> {
    for var in [
        "DEVECO_SDK_HOME",
        "OHOS_SDK_HOME",
        "OHOS_BASE_SDK_HOME",
        "HOS_SDK_HOME",
    ] {
        if let Some(val) = env::var_os(var) {
            let path = PathBuf::from(val);
            if path.exists() {
                return Some(path.to_string_lossy().to_string());
            }
        }
    }

    if let Some(home) = dirs::home_dir() {
        for rel in [
            "OpenHarmony/Sdk",
            "Huawei/Sdk",
            "DevEcoStudio/sdk",
            "Library/OpenHarmony/Sdk",
            "Library/Huawei/Sdk",
        ] {
            let candidate = home.join(rel);
            if candidate.exists() {
                return Some(candidate.to_string_lossy().to_string());
            }
        }
    }

    if let Some(local) = dirs::data_local_dir() {
        for rel in ["OpenHarmony/Sdk", "Huawei/Sdk"] {
            let candidate = local.join(rel);
            if candidate.exists() {
                return Some(candidate.to_string_lossy().to_string());
            }
        }
    }

    for candidate in [
        "/Applications/DevEco-Studio.app/Contents/sdk",
        "/opt/devecostudio/sdk",
        "/opt/DevEco-Studio/sdk",
        "/opt/deveco-studio/sdk",
    ] {
        let path = PathBuf::from(candidate);
        if path.is_dir() {
            return Some(path.to_string_lossy().to_string());
        }
    }

    None
}

fn detect_java_home() -> Option<String> {
    if let Some(val) = env::var_os("JAVA_HOME") {
        let p = PathBuf::from(val);
        if p.exists() {
            return Some(p.to_string_lossy().to_string());
        }
    }
    None
}

fn find_executable(names: &[&str], extra_dirs: &[PathBuf]) -> Option<String> {
    for dir in extra_dirs {
        if let Some(found) = check_dir(dir, names) {
            return Some(found);
        }
    }

    let path_var = env::var_os("PATH")?;
    for dir in env::split_paths(&path_var) {
        if let Some(found) = check_dir(&dir, names) {
            return Some(found);
        }
    }
    None
}

fn check_dir(dir: &Path, names: &[&str]) -> Option<String> {
    for name in names {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate.to_string_lossy().to_string());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widget_preview_uses_the_studio_wrapper_and_node_for_its_sdk() {
        let temp = tempfile::tempdir().unwrap();
        let sdk = temp.path().join("sdk/default/openharmony");
        std::fs::create_dir_all(&sdk).unwrap();
        let wrapper = temp.path().join("tools/hvigor/bin/hvigorw");
        let node = temp.path().join("tools/node/bin/node");
        for executable in [&wrapper, &node] {
            std::fs::create_dir_all(executable.parent().unwrap()).unwrap();
            std::fs::write(executable, "").unwrap();
        }
        let settings = detect_toolchain_with_sdk(Some(sdk.to_string_lossy().into_owned()), None);
        assert_eq!(settings.hvigorw_path.map(PathBuf::from), Some(wrapper));
        assert_eq!(settings.node_path.map(PathBuf::from), Some(node));
    }

    #[test]
    fn selects_hvigor_and_node_from_the_sdk_installation_before_path() {
        let base = tempfile::tempdir().unwrap();
        let sdk = base.path().join("sdk");
        std::fs::create_dir(&sdk).unwrap();
        let tools = base.path().join("tools");
        for file in ["hvigor/bin/hvigorw", "node/bin/node"] {
            let path = tools.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, []).unwrap();
        }
        let found = detect_toolchain_with_sdk(Some(sdk.display().to_string()), None);
        assert_eq!(
            found.hvigorw_path,
            Some(tools.join("hvigor/bin/hvigorw").display().to_string())
        );
        assert_eq!(
            found.node_path,
            Some(tools.join("node/bin/node").display().to_string())
        );
    }

    #[test]
    fn detects_versioned_sdk_hdc_ndk_and_previewer_paths() {
        let root =
            std::env::temp_dir().join(format!("open_deveco_toolchain_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for api in ["API12", "API14"] {
            std::fs::create_dir_all(root.join(api).join("toolchains")).unwrap();
            std::fs::write(root.join(api).join("toolchains").join("hdc"), b"hdc").unwrap();
            std::fs::create_dir_all(root.join(api).join("native")).unwrap();
            std::fs::create_dir_all(root.join(api).join("previewer")).unwrap();
        }
        let settings = detect_toolchain_with_sdk(Some(root.display().to_string()), None);
        let latest = root.join("API14");
        for (actual, relative) in [
            (settings.hdc_path, "toolchains/hdc"),
            (settings.ndk_path, "native"),
            (settings.previewer_path, "previewer"),
        ] {
            assert_eq!(
                actual.map(std::path::PathBuf::from),
                Some(latest.join(relative))
            );
        }
        let _ = std::fs::remove_dir_all(&root);
    }
}
