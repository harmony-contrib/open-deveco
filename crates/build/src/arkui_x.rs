//! ACE compiles the shared ArkTS resources and invokes the bridge's Gradle
//! wrapper or Xcode. Running those tools a second time could package a different
//! variant or miss resources prepared by ACE.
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
    while let Some(arg) = extra.next() {
        match arg.as_str() {
            "--analyze" if matches!(kind, "apk" | "ios") => args.push(arg.clone()),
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

pub(super) fn sync(req: &BuildRequest, target: Target) -> CoreResult<BuildReport> {
    // ACE resolves native dependencies during build. Its interactive 'check'
    // command can update the user's global tool configuration.
    command(req, target)?;
    Ok(BuildReport {
        success: true,
        logs: vec![
            "[ACE] Bridge and tool paths checked. ACE resolves platform dependencies during build."
                .into(),
        ],
        ..Default::default()
    })
}

pub(super) fn run(
    runner: &BuildRunner,
    req: &BuildRequest,
    target: Target,
) -> CoreResult<BuildReport> {
    let mut spec = command(req, target)?;
    let mut steps = Vec::new();
    if matches!(req.task, BuildTask::Clean | BuildTask::Rebuild) {
        steps.push(vec!["clean".into()]);
    }
    if req.task != BuildTask::Clean {
        // Validate before clean can touch existing build products.
        steps.push(build_args(req, target)?);
    }
    let mut report = BuildReport::default();
    for args in steps {
        if runner.cancel_flag.load(Ordering::SeqCst) {
            return Err(CoreError::ProcessFailed("ACE build cancelled".into()));
        }
        let building = args[0] == "build";
        let previous = building
            .then(|| artifacts::outputs(req, target))
            .transpose()?;
        let task = format!("ace {}", args.join(" "));
        spec.args = args;
        let result =
            runner::run_streaming_command(&spec, &runner.stream_output, &runner.cancel_flag)?;
        report.success = result.success();
        report.append_timings(
            vec![BuildTaskTiming {
                task,
                module: req.module_name.clone(),
                elapsed_ms: result.elapsed_ms,
                start_ms: Some(0),
                thread: "Main Thread".into(),
                ..Default::default()
            }],
            result.elapsed_ms,
        );
        report.diagnostics.extend(diagnostics::parse(
            &req.workspace_root,
            target,
            &result.lines,
        ));
        let issue = if result.timed_out {
            Some(format!("ACE timed out after {} s", spec.timeout.as_secs()))
        } else if result.cancelled || runner.cancel_flag.load(Ordering::SeqCst) {
            Some("ACE build cancelled".into())
        } else if !report.success {
            Some(match result.exit_code {
                Some(code) => format!("ACE exited with status {code}"),
                None => "ACE terminated without an exit status".into(),
            })
        } else if let Some(previous) = previous {
            match artifacts::select(req, target, &previous, &result.lines) {
                Ok(output_path) => {
                    // The HarmonyOS signature checker cannot attest APK or iOS signatures.
                    report.artifact = Some(BuildArtifact {
                        target: BuildTarget::ArkUiX(target),
                        output_path,
                        signed: false,
                    });
                    None
                }
                Err(e) => Some(e.to_string()),
            }
        } else {
            None
        };
        report.logs.extend(result.lines);
        if let Some(reason) = issue {
            report.success = false;
            runner::push_stream_line(&runner.stream_output, reason.clone());
            report.logs.push(reason);
            break;
        }
    }
    Ok(report)
}
