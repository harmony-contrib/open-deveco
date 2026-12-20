//! Build an argv vector for a single, finite Arkdown invocation.
use open_deveco_core::{BuildRequest, BuildTarget, CoreError, CoreResult};

fn name(value: &str) -> CoreResult<()> {
    if value.is_empty()
        || value == "."
        || value == ".."
        || value.starts_with('-')
        || value.contains(['/', '\\', ':'])
        || value.chars().any(char::is_control)
    {
        return Err(CoreError::InvalidInput(format!(
            "invalid build profile name {value:?}"
        )));
    }
    Ok(())
}

pub(super) fn check_args(req: &BuildRequest) -> CoreResult<Vec<String>> {
    let mut args = vec!["check".into(), "--project".into(), ".".into()];
    if req.target != Some(BuildTarget::App) && !req.module_name.is_empty() {
        name(&req.module_name)?;
        args.extend([
            "--module".into(),
            req.module_name.clone(),
            "--target".into(),
            req.target.unwrap_or_default().as_str().into(),
        ]);
    }
    Ok(args)
}

pub(super) fn build_args(req: &BuildRequest) -> CoreResult<Vec<String>> {
    if req.debug_line {
        return Err(CoreError::InvalidInput(
            "DebugLine requires the Hvigor backend".into(),
        ));
    }
    let target = req.target.unwrap_or_default();
    name(&req.product_name)?;
    name(&req.target_name)?;
    name(req.build_mode.as_str())?;
    let mut args = vec![
        "build".into(),
        "--project".into(),
        ".".into(),
        "--target".into(),
        target.as_str().into(),
        "--product".into(),
        req.product_name.clone(),
        "--build-target-name".into(),
        req.target_name.clone(),
        "--mode".into(),
        req.build_mode.as_str().into(),
    ];
    if target != BuildTarget::App {
        name(&req.module_name)?;
        args.extend(["--module".to_owned(), req.module_name.clone()]);
    }
    if req.toolchain.disable_build_cache {
        args.push("--no-cache".into());
    }
    if let Some(sanitizer) = req.sanitizer {
        use open_deveco_core::Sanitizer::*;
        args.push(
            match sanitizer {
                Address => "--ohos-debug-asan",
                Thread => "--ohos-enable-tsan",
                HardwareAddress => "--ohos-enable-hwasan",
                Undefined => "--ohos-enable-ubsan",
            }
            .into(),
        );
    }
    if req.black_coverage {
        args.extend([
            "--coverage".into(),
            "--coverage-mode".into(),
            "black".into(),
        ]);
    }
    if req.binxo {
        args.push("--ohos-enable-binxo".into());
    }
    // Keep project, selected profile, output kind and lifecycle under IDE control.
    // In particular --watch never terminates and --silent hides the artifact summary.
    let mut extra = req.extra_args.iter();
    while let Some(arg) = extra.next() {
        match arg.as_str() {
            "--coverage"
            | "--ohos-debug-asan"
            | "--ohos-enable-hwasan"
            | "--enable-zig"
            | "--disable-abc-cache"
            | "--crossplatform"
            | "--ignore-crossplatform-check"
            | "--skip-checker"
            | "--check-entry"
            | "--ohos-enable-tsan"
            | "--ohos-enable-ubsan"
            | "--ohos-enable-binxo" => args.push(arg.clone()),
            "--analyze"
            | "--build-version"
            | "--arkts-version"
            | "--cache-file"
            | "--compile-plugin-path"
            | "--coverage-path-filter"
            | "--coverage-mode"
            | "--log-level"
            | "--logLevel"
            | "-l" => {
                let value = extra
                    .next()
                    .filter(|s| !s.is_empty() && !s.starts_with('-') && !s.contains('\0'))
                    .ok_or_else(|| CoreError::InvalidInput(format!("missing value for {arg}")))?;
                if matches!(arg.as_str(), "--log-level" | "--logLevel" | "-l")
                    && !matches!(value.as_str(), "info" | "debug")
                {
                    return Err(CoreError::InvalidInput(
                        "Arkdown needs info or debug logging to report outputs".into(),
                    ));
                }
                args.extend([arg.clone(), value.clone()]);
            }
            _ => {
                return Err(CoreError::InvalidInput(format!(
                    "unsupported or reserved Arkdown option {arg}"
                )));
            }
        }
    }
    Ok(args)
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_deveco_core::BuildMode;

    #[test]
    fn keeps_profile_separate_from_artifact_and_reserved_flags() {
        let mut req = BuildRequest {
            module_name: "common".into(),
            product_name: "pro".into(),
            target_name: "lite".into(),
            build_mode: BuildMode::Custom("test".into()),
            extra_args: vec![
                "--coverage".into(),
                "--build-version".into(),
                "beta 3".into(),
            ],
            ..Default::default()
        };
        for kind in BuildTarget::ALL {
            req.target = Some(kind);
            let args = build_args(&req).unwrap();
            for pair in [
                ["--product", "pro"],
                ["--target", kind.as_str()],
                ["--build-target-name", "lite"],
                ["--mode", "test"],
                ["--build-version", "beta 3"],
            ] {
                assert!(args.windows(2).any(|w| w == pair));
            }
            assert_eq!(
                args.windows(2).any(|w| w == ["--module", "common"]),
                kind != BuildTarget::App
            );
            assert!(
                !args
                    .iter()
                    .any(|s| s.contains("daemon") || s == "--no-cache")
            );
        }
        for option in [
            "--project",
            "--target",
            "--mode",
            "--module",
            "-m",
            "--watch",
            "--silent",
            "--help",
            "--product",
            "--action",
        ] {
            req.extra_args = vec![option.into(), "another".into()];
            assert!(build_args(&req).is_err());
        }
        req.extra_args.clear();
        req.target_name = "../default".into();
        assert!(build_args(&req).is_err());
    }
}
