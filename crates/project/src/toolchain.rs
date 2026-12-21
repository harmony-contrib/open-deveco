//! SDK 与 HarmonyOS / OpenHarmony 命令行工具链自动探测。

use std::env;
use std::path::{Path, PathBuf};

use open_deveco_core::{
    ToolchainSettings,
    path::{expand_user_input_path, resolve_executable},
};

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

    for key in ["OHPM_HOME", "HVIGOR_HOME", "NODE_HOME", "HDC_HOME"] {
        if let Some(home) = env_path(key) {
            extra_bins.extend([home.join("bin"), home]);
        }
    }
    // Prefer the launcher beside the selected SDK over unrelated Studio
    // installations and global shims, including for nested SDK versions.
    let sdk_studio = sdk_path.as_deref().and_then(|sdk| {
        Path::new(sdk)
            .ancestors()
            .find(|dir| dir.join("tools/hvigor/bin").is_dir())
            .map(Path::to_owned)
    });
    for studio in sdk_studio.into_iter().chain(studio_roots()) {
        for rel in [
            "tools/node/bin",
            "tools/node",
            "tools/hvigor/bin",
            "tools/ohpm/bin",
        ] {
            extra_bins.push(studio.join(rel));
        }
    }
    let tool = |key: &str, names: &[&str]| {
        env_path(key)
            .and_then(|p| resolve_executable(&p, &extra_bins))
            .or_else(|| {
                names
                    .iter()
                    .find_map(|n| resolve_executable(Path::new(n), &extra_bins))
            })
            .map(|p| p.display().to_string())
    };
    ToolchainSettings {
        arkui_x: crate::arkui_x::detect(&Default::default()),
        sdk_path,
        arkdown_path: tool("ARKDOWN_PATH", &["arkdown"]),
        ohpm_path: tool("OHPM_RS_PATH", &["ohpm-rs", "ohpmrs"]),
        hvigorw_path: tool("HVIGORW_PATH", &["hvigorw"]),
        hdc_path: tool("HDC_PATH", &["hdc"]),
        node_path: tool("NODE_BINARY", &["node"]),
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
            // A standalone OpenHarmony SDK may install into 12/ets just as
            // the SDK manager installs into API12/ets. Ignore unrelated
            // numeric directories that are not component roots.
            if name.starts_with("api")
                || (name.bytes().all(|c| c.is_ascii_digit())
                    && ["ets", "js", "native", "toolchains", "previewer"]
                        .iter()
                        .any(|part| path.join(part).is_dir()))
            {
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
        if let Some(name) = dir.file_name().and_then(|s| s.to_str())
            && (name.to_ascii_lowercase().starts_with("api")
                || name.bytes().all(|b| b.is_ascii_digit()))
            && (dir.join("ets").is_dir() || dir.join("js").is_dir())
        {
            versions.insert(api_level(&dir));
        }
        for manifest in [
            "ets/oh-uni-package.json",
            "ets/uni-package.json",
            "oh-uni-package.json",
            "uni-package.json",
            "js/oh-uni-package.json",
            "js/uni-package.json",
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
    let bundled = !releases.is_empty();
    for &api in &versions {
        if (4..=maximum).contains(&api) {
            releases.entry(api).or_insert_with(|| {
                if bundled && api == 12 {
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

fn env_path(name: &str) -> Option<PathBuf> {
    env::var(name)
        .ok()
        .map(|s| expand_user_input_path(&s))
        .filter(|p| !p.as_os_str().is_empty())
}

fn studio_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(studio) = env_path("DEVECO_STUDIO_HOME") {
        roots.extend([studio.join("Contents"), studio]);
    }
    if let Some(base) = env_path("ProgramFiles") {
        roots.push(base.join("Huawei/DevEco Studio"));
    }
    roots.extend(
        [
            "/Applications/DevEco-Studio.app/Contents",
            "/opt/devecostudio",
            "/opt/DevEco-Studio",
            "/opt/deveco-studio",
        ]
        .map(PathBuf::from),
    );
    roots
}

fn detect_sdk_path() -> Option<String> {
    let mut paths = [
        "DEVECO_SDK_HOME",
        "OHOS_SDK_HOME",
        "OHOS_BASE_SDK_HOME",
        "HOS_SDK_HOME",
    ]
    .into_iter()
    .filter_map(env_path)
    .collect::<Vec<_>>();
    if let Some(home) = dirs::home_dir() {
        paths.extend(
            [
                "OpenHarmony/Sdk",
                "Huawei/Sdk",
                "DevEcoStudio/sdk",
                "Library/OpenHarmony/Sdk",
                "Library/Huawei/Sdk",
            ]
            .map(|s| home.join(s)),
        );
    }
    if let Some(local) = dirs::data_local_dir() {
        paths.extend(["OpenHarmony/Sdk", "Huawei/Sdk"].map(|s| local.join(s)));
    }
    paths.extend(studio_roots().into_iter().map(|base| base.join("sdk")));
    paths
        .into_iter()
        .find(|p| p.is_dir())
        .map(|p| p.display().to_string())
}

fn detect_java_home() -> Option<String> {
    ["JAVA_HOME", "JDK_HOME"]
        .into_iter()
        .filter_map(env_path)
        .chain(
            studio_roots()
                .into_iter()
                .flat_map(|dir| [dir.join("jbr/Contents/Home"), dir.join("jbr")]),
        )
        .find(|dir| dir.is_dir())
        .map(|p| p.display().to_string())
}

pub(crate) fn apply_version_paths(
    toolchain: &mut ToolchainSettings,
    root: &std::path::Path,
    version: &open_deveco_core::SdkInstalledVersion,
) {
    toolchain.sdk_path = Some(root.display().to_string());
    let hdc_names: &[&str] = if cfg!(target_os = "windows") {
        &["hdc.exe", "hdc"]
    } else {
        &["hdc", "hdc.exe"]
    };
    let toolchains_dir = version.root.join("toolchains");
    for name in hdc_names {
        let candidate = toolchains_dir.join(name);
        if candidate.is_file() {
            toolchain.hdc_path = Some(candidate.display().to_string());
            break;
        }
    }
    for rel in ["previewer", "previewer/common/bin", "ide/tools/previewer"] {
        let candidate = version.root.join(rel);
        if candidate.is_dir() {
            toolchain.previewer_path = Some(candidate.display().to_string());
            break;
        }
    }
    for rel in ["native", "default/openharmony/native"] {
        let candidate = version.root.join(rel);
        if candidate.is_dir() {
            toolchain.ndk_path = Some(candidate.display().to_string());
            break;
        }
    }
}

pub(crate) fn normalize(mut tools: ToolchainSettings) -> ToolchainSettings {
    let paths = [
        &mut tools.arkui_x.sdk_path,
        &mut tools.arkui_x.ace_path,
        &mut tools.arkui_x.android_sdk_path,
        &mut tools.arkui_x.adb_path,
        &mut tools.arkui_x.xcode_path,
        &mut tools.arkui_x.xcrun_path,
        &mut tools.sdk_path,
        &mut tools.arkdown_path,
        &mut tools.ohpm_path,
        &mut tools.hvigorw_path,
        &mut tools.hdc_path,
        &mut tools.node_path,
        &mut tools.java_home,
        &mut tools.cargo_home,
        &mut tools.cangjie_home,
        &mut tools.cmake,
        &mut tools.clangd,
        &mut tools.ndk_path,
        &mut tools.previewer_path,
    ];
    for value in paths.into_iter().flatten() {
        *value = open_deveco_core::path::expand_user_input_path(value)
            .display()
            .to_string();
    }
    tools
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
            found.hvigorw_path.map(PathBuf::from),
            Some(tools.join("hvigor/bin/hvigorw"))
        );
        assert_eq!(
            found.node_path.map(PathBuf::from),
            Some(tools.join("node/bin/node"))
        );
    }

    #[test]
    fn project_versions_discover_numeric_roots_and_standalone_sdk_metadata() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        for path in [
            "12/ets",
            "openharmony/14/ets",
            "default/openharmony/ets",
            "19",
            "21/native",
            "API22/native",
        ] {
            std::fs::create_dir_all(root.join(path)).unwrap();
        }
        std::fs::write(
            root.join("default/openharmony/ets/uni-package.json"),
            r#"{"apiVersion":"16"}"#,
        )
        .unwrap();
        let versions = project_sdk_versions(root);
        assert_eq!(
            versions
                .iter()
                .filter(|v| v.installed)
                .map(|v| v.version.as_str())
                .collect::<Vec<_>>(),
            ["16", "14", "12"]
        );
        assert!(sdk_version_roots(root).contains(&root.join("21")));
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
