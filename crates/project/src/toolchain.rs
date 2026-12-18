//! SDK 与 HarmonyOS / OpenHarmony 命令行工具链自动探测。

use std::env;
use std::path::{Path, PathBuf};

use open_deveco_core::ToolchainSettings;

/// 自动探测本机环境变量、常用安装目录及 `PATH` 中的 SDK 与工具链可执行文件。
pub fn detect_toolchain_settings() -> ToolchainSettings {
    let sdk_path = detect_sdk_path();
    let java_home = detect_java_home();

    let mut extra_bins = Vec::new();
    if let Some(sdk) = sdk_path.as_deref() {
        let sdk_dir = Path::new(sdk);
        extra_bins.push(sdk_dir.join("toolchains"));
        extra_bins.push(
            sdk_dir
                .join("default")
                .join("openharmony")
                .join("toolchains"),
        );
        extra_bins.push(sdk_dir.join("default").join("hms").join("toolchains"));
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
        hvigorw_path: find_executable(&["hvigorw", "hvigorw.bat"], &extra_bins),
        hdc_path: find_executable(&["hdc", "hdc.exe"], &extra_bins),
        node_path: find_executable(&["node", "node.exe"], &extra_bins),
        java_home,
        ..Default::default()
    }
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
