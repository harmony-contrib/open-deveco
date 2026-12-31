//! Parse the supported wrapper flags before starting a clean or build step.
use super::*;
use open_deveco_core::Sanitizer;

fn instrumentation(sanitizer: Sanitizer) -> &'static str {
    match sanitizer {
        Sanitizer::Address => "ohos-debug-asan",
        Sanitizer::HardwareAddress => "ohos-enable-hwasan",
        Sanitizer::Thread => "ohos-enable-tsan",
        Sanitizer::Undefined => "ohos-enable-ubsan",
    }
}
pub(super) fn append(req: &BuildRequest, args: &mut Vec<String>) -> CoreResult<()> {
    let mut extra = req.extra_args.iter();
    let mut daemon = !req.toolchain.disable_hvigor_daemon;
    let mut properties = std::collections::BTreeSet::new();
    let mut options = Vec::new();
    while let Some(option) = extra.next() {
        match option.as_str() {
            "--no-daemon" => daemon = false,
            "--daemon" => daemon = true,
            "--parallel" | "--no-parallel" | "--offline" | "--stacktrace" | "--info"
            | "--debug" | "--warn" | "--error" | "--type-check" | "--analyze" => {
                options.push(option.clone())
            }
            "-p" => {
                let property = extra
                    .next()
                    .ok_or_else(|| invalid("Expected -p key=value"))?;
                let (key, value) = property
                    .split_once('=')
                    .ok_or_else(|| invalid("Expected -p key=value"))?;
                if !valid(key)
                    || value.is_empty()
                    || value
                        .chars()
                        .any(|c| c.is_control() || "&|<>^%`$;!\"".contains(c))
                    || matches!(
                        key,
                        "product"
                            | "module"
                            | "buildMode"
                            | "debugLine"
                            | "ohos-debug-asan"
                            | "ohos-enable-hwasan"
                            | "ohos-enable-tsan"
                            | "ohos-enable-ubsan"
                            | "ohos-enable-binxo"
                            | "ohos-test-coverage"
                    )
                    || !properties.insert(key)
                {
                    return Err(invalid("Invalid, repeated or reserved Hvigor property"));
                }
                options.extend(["-p".to_owned(), property.clone()]);
            }
            _ => return Err(invalid("Unsupported or reserved Hvigor option")),
        }
    }
    args.push(if daemon { "--daemon" } else { "--no-daemon" }.into());
    if req.debug_line {
        args.extend(["-p".into(), "debugLine=true".into()]);
    }
    if req.toolchain.disable_build_cache {
        args.push("--no-incremental".into());
    }
    if let Some(kind) = req.sanitizer {
        args.extend(["-p".into(), format!("{}=true", instrumentation(kind))]);
    }
    if req.binxo {
        if req.sanitizer != Some(Sanitizer::HardwareAddress) {
            return Err(invalid("BinXO requires HWASan"));
        }
        args.extend(["-p".into(), "ohos-enable-binxo=true".into()]);
    }
    if req.black_coverage {
        args.extend(["-p".into(), "ohos-test-coverage=true".into()]);
    }
    args.extend(options);
    super::memory_args(&req.memory, daemon, args)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hvigor_properties_are_separate_and_cannot_replace_generated_settings() {
        let mut req = BuildRequest {
            product_name: "default".into(),
            module_name: "entry".into(),
            target_name: "default".into(),
            sanitizer: Some(Sanitizer::HardwareAddress),
            binxo: true,
            black_coverage: true,
            extra_args: ["--no-daemon", "--offline", "--debug", "-p", "channel=local"]
                .map(String::from)
                .to_vec(),
            ..Default::default()
        };
        let argv = assembly(&req).unwrap();
        assert!(!argv.contains(&"--daemon".to_string()));
        for flag in [
            "--no-daemon",
            "--offline",
            "--debug",
            "ohos-enable-hwasan=true",
            "ohos-enable-binxo=true",
            "ohos-test-coverage=true",
            "channel=local",
        ] {
            assert!(argv.iter().any(|arg| arg == flag));
        }
        req.sanitizer = Some(Sanitizer::Address);
        assert!(assembly(&req).is_err());
        req.binxo = false;
        for bad in [
            "product=x",
            "module=y",
            "x=ok;exit",
            "x=",
            "x",
            "--stop-daemon",
        ] {
            req.extra_args = vec!["-p".into(), bad.into()];
            assert!(assembly(&req).is_err());
        }
    }
}
