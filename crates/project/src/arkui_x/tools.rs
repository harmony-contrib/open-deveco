use super::*;
use open_deveco_core::path::{expand_user_input_path, resolve_executable};
use std::{env, time::Duration};

fn option(value: &Option<String>) -> Option<PathBuf> {
    value
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(expand_user_input_path)
}

fn string(value: Option<PathBuf>) -> Option<String> {
    value.map(|p| p.to_string_lossy().into_owned())
}

fn variable(keys: &[&str]) -> Option<PathBuf> {
    keys.iter()
        .filter_map(|key| env::var_os(key).map(PathBuf::from))
        .find(|p| p.is_absolute() && p.exists())
}

fn executable(explicit: &Option<String>, name: &str, extra: &[PathBuf]) -> Option<PathBuf> {
    if let Some(path) = option(explicit) {
        // Do not replace an invalid configured executable with an unrelated PATH command.
        if !path.is_absolute() && path.components().count() != 1 {
            return Some(path);
        }
        return Some(resolve_executable(&path, extra).unwrap_or(path));
    }
    resolve_executable(Path::new(name), extra)
}

fn sdk_component(root: &Path) -> bool {
    root.join("engine").is_dir()
        && (root.join("toolchains").is_dir()
            || root.join("arkui-x.json").is_file()
            || root.join("sdkConfig.json").is_file())
}

fn sdk_roots(path: &Path) -> Vec<PathBuf> {
    if !path.is_absolute() {
        return Vec::new();
    }
    let mut roots = vec![path.to_path_buf(), path.join("arkui-x")];
    if let Ok(entries) = fs::read_dir(path) {
        let mut versions: Vec<_> = entries
            .flatten()
            .filter_map(|entry| {
                let n = entry.file_name().to_str()?.parse::<u32>().ok()?;
                Some((n, entry.path().join("arkui-x")))
            })
            .collect();
        versions.sort_by_key(|(n, _)| std::cmp::Reverse(*n));
        roots.extend(versions.into_iter().map(|(_, p)| p));
    }
    roots
}

pub(super) fn valid_sdk(path: &Path) -> bool {
    path.is_absolute() && sdk_roots(path).iter().any(|p| sdk_component(p))
}

pub(super) fn developer(path: &Path) -> PathBuf {
    let nested = path.join("Contents/Developer");
    if nested.is_dir() {
        nested
    } else {
        path.to_owned()
    }
}

pub(super) fn program(path: &str) -> CoreResult<PathBuf> {
    let path = expand_user_input_path(path);
    if !path.is_absolute() || !path.is_file() {
        return Err(invalid(format!(
            "Invalid executable path: {}",
            path.display()
        )));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if path.metadata().map_err(failed)?.permissions().mode() & 0o111 == 0 {
            return Err(invalid(format!(
                "File is not executable: {}",
                path.display()
            )));
        }
    }
    Ok(path)
}

pub(crate) fn detect(input: &Tools) -> Tools {
    let home = dirs::home_dir();
    let sdk = option(&input.sdk_path)
        .or_else(|| {
            variable(&[
                "ARKUI_X_SDK_HOME",
                "ARKUIX_SDK_HOME",
                "ARKUI_X_SDK",
                "ARKUIX_SDK",
            ])
        })
        .or_else(|| {
            [
                "ArkUI-X",
                "Library/ArkUI-X/Sdk",
                "Library/ArkUI-X",
                "Library/Huawei/ArkUI-X",
                "AppData/Local/ArkUI-X",
            ]
            .into_iter()
            .filter_map(|name| home.as_ref().map(|v| v.join(name)))
            .find(|p| valid_sdk(p))
        });
    let bins: Vec<_> = sdk
        .as_deref()
        .into_iter()
        .flat_map(sdk_roots)
        .flat_map(|dir| {
            [
                dir.join("toolchains/bin"),
                dir.join("toolchains/ace_tools/bin"),
                dir.join("bin"),
            ]
        })
        .collect();
    let ace = executable(&input.ace_path, "ace", &bins);
    let sdk = sdk.or_else(|| {
        ace.as_ref()?
            .ancestors()
            .find(|p| sdk_component(p))
            .map(Path::to_owned)
    });
    let android = option(&input.android_sdk_path)
        .or_else(|| variable(&["ANDROID_HOME", "ANDROID_SDK_ROOT"]))
        .or_else(|| {
            [
                "Library/Android/sdk",
                "Android/Sdk",
                "AppData/Local/Android/Sdk",
            ]
            .into_iter()
            .filter_map(|name| home.as_ref().map(|v| v.join(name)))
            .find(|p| p.is_dir())
        });
    let adb = executable(
        &input.adb_path,
        "adb",
        &android
            .iter()
            .filter(|d| d.is_absolute())
            .map(|d| d.join("platform-tools"))
            .collect::<Vec<_>>(),
    );
    let xcode = option(&input.xcode_path)
        .or_else(|| variable(&["DEVELOPER_DIR"]))
        .or_else(|| {
            Path::new("/Applications/Xcode.app")
                .is_dir()
                .then(|| PathBuf::from("/Applications/Xcode.app"))
        });
    let xcrun = if cfg!(target_os = "macos") || input.xcrun_path.is_some() {
        executable(&input.xcrun_path, "xcrun", &[PathBuf::from("/usr/bin")])
    } else {
        None
    };
    Tools {
        sdk_path: string(sdk),
        ace_path: string(ace),
        android_sdk_path: string(android),
        adb_path: string(adb),
        xcode_path: string(xcode),
        xcrun_path: string(xcrun),
    }
}

fn version(path: PathBuf) -> Option<open_deveco_core::arkui_x::ArkUiXVersion> {
    let info = path.join("arkui-x.json");
    let meta = info.symlink_metadata().ok()?;
    if !meta.is_file() || meta.len() > 64 * 1024 {
        return None;
    }
    let value: serde_json::Value = serde_json::from_slice(&fs::read(info).ok()?).ok()?;
    let version = value.get("version")?.as_str()?.trim();
    if version.is_empty() {
        return None;
    }
    let mut name = value["displayName"]
        .as_str()
        .unwrap_or("ArkUI-X")
        .to_owned();
    if let Some(api) = value["apiVersion"]
        .as_str()
        .map(str::to_owned)
        .or_else(|| value["apiVersion"].as_u64().map(|n| n.to_string()))
    {
        name.push_str(&format!(" (API {api})"));
    }
    Some(open_deveco_core::arkui_x::ArkUiXVersion {
        name,
        version: version.into(),
        stage: value["releaseType"].as_str().unwrap_or_default().to_owned(),
    })
}

pub(crate) fn health(input: &Tools, cancel: &AtomicBool) -> CoreResult<ArkUiXHealth> {
    check(cancel)?;
    let tools = detect(input);
    let temp = tempfile::tempdir().map_err(failed)?;
    let mut details = Vec::new();
    let mut probe = |label: &str, path: &Option<String>, args: &[&str]| -> CoreResult<String> {
        check(cancel)?;
        let Some(exe) = path.as_deref() else {
            return Ok(String::new());
        };
        let result = program(exe).and_then(|exe| {
            runner::run(
                &exe,
                args,
                temp.path(),
                &tools,
                None,
                cancel,
                Duration::from_secs(5),
            )
        });
        check(cancel)?;
        match result {
            Ok(text) => Ok(text),
            Err(e) => {
                details.push(format!("{label} · {e}"));
                Ok(String::new())
            }
        }
    };
    let ace = probe("ace", &tools.ace_path, &["--version"])?.contains(|c: char| c.is_ascii_digit());
    let adb = probe("adb", &tools.adb_path, &["version"])?.contains("Android Debug Bridge");
    let sdk = option(&tools.sdk_path).is_some_and(|p| valid_sdk(&p));
    let android_sdk = option(&tools.android_sdk_path).is_some_and(|p| {
        p.is_absolute() && p.join("platforms").is_dir() && p.join("build-tools").is_dir()
    });
    let xcode = cfg!(target_os = "macos")
        && option(&tools.xcode_path)
            .is_some_and(|p| p.is_absolute() && developer(&p).join("usr/bin/xcodebuild").is_file());
    let simctl = xcode
        && Path::new(probe("simctl", &tools.xcrun_path, &["--find", "simctl"])?.trim()).is_file();
    let versions = option(&tools.sdk_path)
        .as_deref()
        .into_iter()
        .flat_map(sdk_roots)
        .filter_map(version)
        .collect();
    Ok(ArkUiXHealth {
        versions,
        tools,
        sdk,
        ace,
        android_sdk,
        adb,
        xcode,
        simctl,
        details,
    })
}
