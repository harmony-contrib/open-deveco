//! ACE compiles the shared ArkTS resources and invokes the bridge's Gradle
//! wrapper or Xcode. An explicit flavor selects a Gradle variant only after
//! ACE has prepared the shared resources.
mod android;
mod artifacts;
mod diagnostics;
#[cfg(test)]
mod tests;

use crate::{
    BuildRunner,
    runner::{self, CommandSpec},
};
use open_deveco_core::{
    BuildArtifact, BuildReport, BuildRequest, BuildTarget, BuildTask, BuildTaskTiming, CoreError,
    CoreResult, arkui_x::ArkUiXTarget as Target, path::expand_user_input_path,
};
use std::{
    env,
    path::{Path, PathBuf},
    sync::atomic::Ordering,
    time::Duration,
};

fn invalid(message: impl Into<String>) -> CoreError {
    CoreError::InvalidInput(message.into())
}

fn build_args(req: &BuildRequest, target: Target) -> CoreResult<Vec<String>> {
    if req.task == BuildTask::HotReload
        || req.sanitizer.is_some()
        || req.binxo
        || req.debug_line
        || req.black_coverage
    {
        return Err(invalid(
            "ArkUI-X builds do not support HarmonyOS hot reload or instrumentation",
        ));
    }
    let kind = match target {
        Target::IosSimulator | Target::IosDevice => "ios",
        _ => target.as_str(),
    };
    let mode = match req.build_mode.as_str() {
        "debug" => "--debug",
        "release" => "--release",
        "profile" => "--profile",
        _ => return Err(invalid("ACE requires debug, release or profile mode")),
    };
    let mut args = vec!["build".into(), kind.into(), mode.into()];
    if target == Target::IosSimulator {
        args.push("--simulator".into());
    }
    if !target.is_android() && (!req.sign || target == Target::IosSimulator) {
        args.push("--nosign".into());
    }
    // Never allow an argument to change the selected product or launch a device.
    let mut extra = req.extra_args.iter();
    let mut has_flavor = false;
    while let Some(arg) = extra.next() {
        match arg.as_str() {
            "--analyze" if matches!(kind, "apk" | "ios") => args.push(arg.clone()),
            "--flavor" if target.is_android() && !has_flavor => {
                android::flavor(req)?;
                extra.next();
                has_flavor = true;
            }
            "--shrink" if target.is_android() => args.push(arg.clone()),
            "--target-platform" if target.is_android() => {
                let abis = extra
                    .next()
                    .filter(|s| {
                        s.split(',')
                            .all(|abi| matches!(abi, "arm" | "arm64" | "x86_64"))
                    })
                    .ok_or_else(|| {
                        invalid("Expected arm,arm64 or x86_64 for ACE --target-platform")
                    })?;
                args.extend([arg.clone(), abis.clone()]);
            }
            _ => return Err(invalid(format!("Unsupported or reserved ACE option {arg}"))),
        }
    }
    Ok(args)
}

fn directory(value: &Option<String>, vars: &[&str], label: &str) -> CoreResult<PathBuf> {
    value
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(expand_user_input_path)
        .or_else(|| {
            vars.iter()
                .find_map(|name| env::var_os(name).map(PathBuf::from).filter(|p| p.is_dir()))
        })
        .filter(|p| p.is_absolute() && p.is_dir())
        .ok_or_else(|| {
            invalid(format!(
                "Configure {label} in Settings > SDK and Toolchains > ArkUI-X"
            ))
        })
}

fn bridge(root: &Path, target: Target) -> PathBuf {
    root.join(".arkui-x").join(if target.is_android() {
        "android"
    } else {
        "ios"
    })
}

fn command(req: &BuildRequest, target: Target) -> CoreResult<CommandSpec> {
    let platform = bridge(&req.workspace_root, target);
    if !platform.is_dir()
        || platform.is_symlink()
        || req.workspace_root.join(".arkui-x").is_symlink()
    {
        return Err(invalid(format!(
            "Missing or linked ArkUI-X bridge: {}. Create or convert the module for this platform.",
            platform.display()
        )));
    }
    let tools = &req.toolchain.arkui_x;
    let sdk = directory(
        &tools.sdk_path,
        &["ARKUIX_SDK_HOME", "ARKUI_X_SDK_HOME"],
        "the ArkUI-X SDK",
    )?;
    // The IDE supplies the resolved installation from ProjectService.
    // Standalone callers can configure ace_path explicitly or use PATH.
    let ace = tools
        .ace_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if let Some(path) = ace.map(expand_user_input_path)
        && !path.is_absolute()
        && path.components().count() != 1
    {
        return Err(invalid("Use an absolute path to the ACE executable"));
    }
    let program = runner::resolve_executable(ace, &["ace"], &[]).ok_or_else(|| {
        invalid("Configure the ACE executable in Settings > SDK and Toolchains > ArkUI-X")
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if !program
            .metadata()
            .is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
        {
            return Err(invalid(format!(
                "ACE is not executable: {}",
                program.display()
            )));
        }
    }
    let (mut extra_env, mut extra_path_dirs) = runner::toolchain_env_and_paths(&req.toolchain);
    runner::extend_environment(&mut extra_env, &req.environment)?;
    let mut set = |key: &str, p: &Path| extra_env.push((key.into(), p.display().to_string()));
    set("ARKUIX_SDK_HOME", &sdk);
    set("ARKUI_X_SDK_HOME", &sdk);
    if target.is_android() {
        let android = directory(
            &tools.android_sdk_path,
            &["ANDROID_HOME", "ANDROID_SDK_ROOT"],
            "the Android SDK",
        )?;
        if !android.join("platforms").is_dir() || !android.join("build-tools").is_dir() {
            return Err(invalid(
                "Install the Android SDK platforms and build-tools in the configured Android SDK",
            ));
        }
        set("ANDROID_HOME", &android);
        set("ANDROID_SDK_ROOT", &android);
        extra_path_dirs.push(android.join("platform-tools"));
    } else {
        if !cfg!(target_os = "macos") {
            return Err(invalid("Building for iOS requires Xcode on macOS"));
        }
        let mut dev = directory(&tools.xcode_path, &["DEVELOPER_DIR"], "Xcode")?;
        if dev.join("Contents/Developer").is_dir() {
            dev.push("Contents/Developer");
        }
        if !dev.join("usr/bin/xcodebuild").is_file() {
            return Err(invalid(
                "Select an Xcode installation with xcodebuild in SDK and Toolchains",
            ));
        }
        set("DEVELOPER_DIR", &dev);
        extra_path_dirs.push(dev.join("usr/bin"));
    }
    Ok(CommandSpec {
        cwd: req.workspace_root.clone(),
        program,
        args: Vec::new(),
        extra_env,
        extra_path_dirs,
        timeout: Duration::from_secs(600),
        initial_compile_only: false,
    })
}

pub(super) fn sync(
    runner: &BuildRunner,
    req: &BuildRequest,
    target: Target,
) -> CoreResult<BuildReport> {
    let mut spec = command(req, target)?;
    spec.cwd = bridge(&req.workspace_root, target);
    if target.is_android() {
        android::gradle(&mut spec, "dependencies".into())?;
    } else if spec.cwd.join("Podfile").is_file() {
        spec.program = runner::resolve_executable(None, &["pod"], &[])
            .ok_or_else(|| invalid("Install CocoaPods to synchronize the Podfile"))?;
        spec.args = vec!["install".into()];
    }
    let mut report = if req.workspace_root.join("oh-package.json5").is_file() {
        crate::ohpm_rs::run(
            runner,
            &req.workspace_root,
            &open_deveco_core::OhpmOperation::InstallAll,
            req.package_registry.as_deref(),
            req.package_proxy.as_deref(),
        )?
    } else {
        BuildReport {
            success: true,
            ..Default::default()
        }
    };
    if report.success && !spec.args.is_empty() {
        execute(runner, req, target, &spec, &mut report)?;
    }
    Ok(report)
}

fn execute(
    runner: &BuildRunner,
    req: &BuildRequest,
    target: Target,
    spec: &CommandSpec,
    report: &mut BuildReport,
) -> CoreResult<()> {
    if runner.cancel_flag.load(Ordering::SeqCst) {
        return Err(CoreError::ProcessFailed(
            "ArkUI-X operation cancelled".into(),
        ));
    }
    let result = runner::run_streaming_command(spec, &runner.stream_output, &runner.cancel_flag)?;
    let tool = spec
        .program
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy();
    report.success = result.success();
    report.diagnostics.extend(diagnostics::parse(
        &req.workspace_root,
        target,
        &result.lines,
    ));
    let log_base = report.logs.len();
    report.logs.extend(result.lines);
    if !report.success {
        let reason = if result.timed_out {
            format!("{tool} timed out after {} s", spec.timeout.as_secs())
        } else if result.cancelled {
            format!("{tool} cancelled")
        } else if let Some(code) = result.exit_code {
            format!("{tool} exited with status {code}")
        } else {
            format!("{tool} terminated without an exit status")
        };
        runner::push_stream_line(&runner.stream_output, reason.clone());
        report.logs.push(reason);
    }
    report.append_timings(
        vec![BuildTaskTiming {
            task: format!("{tool} {}", spec.args.first().map_or("", String::as_str)),
            module: req.module_name.clone(),
            elapsed_ms: result.elapsed_ms,
            start_ms: Some(0),
            thread: "Main Thread".into(),
            log_indices: (log_base..report.logs.len()).collect(),
            ..Default::default()
        }],
        result.elapsed_ms,
    );
    Ok(())
}

pub(super) fn run(
    runner: &BuildRunner,
    req: &BuildRequest,
    target: Target,
) -> CoreResult<BuildReport> {
    let mut spec = command(req, target)?;
    let mut report = BuildReport::default();
    let building = req.task != BuildTask::Clean;
    // Resolve and validate every requested tool before a clean step can run.
    let args = building.then(|| build_args(req, target)).transpose()?;
    let signer = (building && target.is_android() && req.sign)
        .then(|| android::Signer::resolve(target, &spec))
        .transpose()?;
    let mut variant = None;
    if building
        && target.is_android()
        && let Some(flavor) = android::flavor(req)?
    {
        let mut gradle = spec.clone();
        gradle.cwd = bridge(&req.workspace_root, target);
        let task = if target == Target::AndroidAab {
            "bundle"
        } else {
            "assemble"
        };
        android::gradle(
            &mut gradle,
            format!(
                "{task}{}{}",
                android::capitalized(flavor),
                android::capitalized(req.build_mode.as_str())
            ),
        )?;
        variant = Some(gradle);
    }
    if matches!(req.task, BuildTask::Clean | BuildTask::Rebuild) {
        spec.args = vec!["clean".into()];
        execute(runner, req, target, &spec, &mut report)?;
        if !report.success {
            return Ok(report);
        }
    }
    let Some(args) = args else { return Ok(report) };
    let previous = artifacts::outputs(req, target)?;
    let start = report.logs.len();
    spec.args = args;
    execute(runner, req, target, &spec, &mut report)?;
    if report.success
        && let Some(gradle) = variant
    {
        execute(runner, req, target, &gradle, &mut report)?;
    }
    if !report.success {
        return Ok(report);
    }
    match artifacts::select(req, target, &previous, &report.logs[start..]) {
        Ok(mut output_path) => {
            if let Some(signer) = signer {
                output_path = signer.sign(runner, req, target, &output_path, &mut report)?;
                if !report.success {
                    return Ok(report);
                }
            }
            report.artifact = Some(BuildArtifact {
                target: BuildTarget::ArkUiX(target),
                output_path,
                signed: target.is_android() && req.sign,
            });
        }
        Err(e) => {
            report.success = false;
            runner::push_stream_line(&runner.stream_output, e.to_string());
            report.logs.push(e.to_string());
        }
    }
    Ok(report)
}
