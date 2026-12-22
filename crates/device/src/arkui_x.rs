//! ArkUI-X device commands are independent of the HarmonyOS hdc selection.
//! Resolve the application identifier from the built artifact, not the source
//! bundle name (a variant can legitimately use another application identifier).
use open_deveco_core::{
    CoreError, CoreResult, DeviceInfo, DeviceState,
    arkui_x::{ArkUiXRun, ArkUiXTarget, ArkUiXToolchainSettings as Tools},
};
use std::{
    env,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

mod android;
mod ios;
mod runner;

fn failed(message: impl ToString) -> CoreError {
    CoreError::ProcessFailed(message.to_string())
}

fn invalid(message: impl ToString) -> CoreError {
    CoreError::InvalidInput(message.to_string())
}

fn path(item: &Option<String>) -> Option<PathBuf> {
    item.as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
}

fn executable(file: &Path) -> bool {
    if !file.is_absolute() || !file.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.metadata()
            .is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        file.extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
    }
}

fn from_path(name: &str) -> Option<PathBuf> {
    env::split_paths(&env::var_os("PATH")?)
        .map(|p| p.join(name))
        .find(|p| executable(p))
}

fn resolve(candidate: Option<PathBuf>, tool: &str) -> CoreResult<PathBuf> {
    candidate.filter(|p| executable(p)).ok_or_else(|| invalid(format!(
        "{tool} executable not found. Check Settings > ArkUI-X and configure an absolute executable path."
    )))
}

fn artifact(file: &Path, extension: &str) -> CoreResult<PathBuf> {
    let canonical = file
        .canonicalize()
        .map_err(|e| invalid(format!("{}: {e}", file.display())))?;
    if !canonical
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case(extension))
        || !(if extension == "apk" {
            canonical.is_file()
        } else {
            canonical.is_dir()
        })
    {
        return Err(invalid(format!(
            "Expected a .{extension} application artifact"
        )));
    }
    Ok(canonical)
}

pub(super) fn devices(
    target: ArkUiXTarget,
    tools: &Tools,
    cancel: &AtomicBool,
) -> CoreResult<Vec<DeviceInfo>> {
    runner::check(cancel)?;
    match target {
        ArkUiXTarget::AndroidApk => android::Android::resolve(tools)?.devices(cancel),
        ArkUiXTarget::IosSimulator => ios::Simulator::resolve(tools)?.devices(cancel),
        ArkUiXTarget::IosDevice => ios::Simulator::resolve(tools)?.physical_devices(cancel),
        _ => Ok(Vec::new()),
    }
}

pub(super) fn run(
    run: &ArkUiXRun,
    cancel: &AtomicBool,
    output: &mut dyn FnMut(String),
) -> CoreResult<()> {
    if cancel.load(Ordering::Acquire) {
        return Ok(());
    }
    let result = match run.target {
        ArkUiXTarget::AndroidApk => android::Android::resolve(&run.tools)?.run(run, cancel, output),
        ArkUiXTarget::IosSimulator | ArkUiXTarget::IosDevice => {
            ios::Simulator::resolve(&run.tools)?.run(run, cancel, output)
        }
        _ => Err(invalid("Only Android APKs and iOS apps can be deployed")),
    };
    match result {
        Err(CoreError::ProcessFailed(msg))
            if cancel.load(Ordering::Acquire) && msg == "ArkUI-X operation cancelled" =>
        {
            Ok(())
        }
        other => other,
    }
}

#[cfg(test)]
mod tests;
