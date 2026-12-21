//! Audit and frozen installs require capabilities newer than the embedded crate.
//! Probe only the explicitly configured ohpmrs binary, after user confirmation.
use super::*;
use crate::runner::{CommandOutput, CommandSpec, run_streaming_command};
use serde_json::Value;
use std::time::Duration;

fn unsupported() -> CoreError {
    invalid("Configure an absolute path to ohpmrs with audit and --frozen-lockfile support")
}
fn config_hash(workspace: &Path, module: &Path) -> CoreResult<[u8; 32]> {
    let mut hash = Sha256::new();
    let mut lock = false;
    for dir in [workspace, module] {
        for file in [
            "build-profile.json5",
            "oh-package.json5",
            "oh-package-lock.json5",
            ".ohpmrc",
        ] {
            let path = dir.join(file);
            if path.try_exists().map_err(io_error)? {
                hash_file(&mut hash, &path)?;
                lock |= file == "oh-package-lock.json5";
            }
        }
    }
    if !lock {
        return Err(invalid("OHPM lockfile required"));
    }
    Ok(hash.finalize().into())
}
pub(super) fn review(
    req: &ToolRequest,
    workspace: &Path,
    module: &Path,
    temp: &Path,
    hash: &mut Sha256,
) -> CoreResult<(PathBuf, Vec<String>)> {
    let path = req.cli.as_deref().ok_or_else(unsupported)?;
    let executable = |file: &Path| {
        let name = file
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        if cfg!(windows) {
            name.eq_ignore_ascii_case("ohpm-rs.exe") || name.eq_ignore_ascii_case("ohpmrs.exe")
        } else {
            matches!(name, "ohpm-rs" | "ohpmrs")
        }
    };
    if !path.is_absolute() || !executable(path) {
        return Err(unsupported());
    }
    // A symlink inside a checkout must not grant execution of a program outside it.
    let parent =
        fs::canonicalize(path.parent().ok_or_else(unsupported)?).map_err(|_| unsupported())?;
    let bin = fs::canonicalize(path).map_err(|_| unsupported())?;
    if parent.starts_with(workspace)
        || bin.starts_with(workspace)
        || !bin.is_file()
        || !executable(&bin)
    {
        return Err(unsupported());
    }
    hash_file(hash, &bin)?;
    hash.update(config_hash(workspace, module)?);
    let mut details = vec![path_string(module)?.to_owned()];
    if req.tool == Tool::Audit {
        let source = canonical(
            req.file
                .as_deref()
                .ok_or_else(|| invalid("Select a local advisory file"))?,
        )?;
        let mut data = Vec::new();
        checked_file(&source, 16 << 20)?
            .take((16 << 20) + 1)
            .read_to_end(&mut data)
            .map_err(io_error)?;
        let bad = || invalid("Expected a non-empty version 1 advisory feed");
        let value: Value = serde_json::from_slice(&data).map_err(|_| bad())?;
        if value["version"] != 1 || value["advisories"].as_array().is_none_or(Vec::is_empty) {
            return Err(bad());
        }
        hash.update(&data);
        fs::write(temp.join("advisories.json"), data).map_err(io_error)?;
        details.push(format!("audit --advisories {}", source.display()));
    } else {
        details.push("install --frozen-lockfile".into());
    }
    Ok((bin, details))
}

fn args(tool: Tool, help: &str, module: &Path, temp: &Path) -> CoreResult<Vec<String>> {
    let (command, flag) = if tool == Tool::Audit {
        ("audit", "--advisories")
    } else {
        ("install", "--frozen-lockfile")
    };
    if !help.split_whitespace().any(|s| s == flag) {
        return Err(unsupported());
    }
    let mut args = vec![
        command.into(),
        "--prefix".into(),
        path_string(module)?.to_owned(),
        flag.into(),
    ];
    if tool == Tool::Audit {
        args.push(path_string(&temp.join("advisories.json"))?.to_owned());
    }
    Ok(args)
}
pub(super) fn execute(runner: &BuildRunner, plan: &Plan, temp: &Path) -> CoreResult<BuildReport> {
    let req = &plan.request;
    let module = canonical(&req.module)?;
    let workspace = canonical(&req.workspace)?;
    let audit = req.tool == Tool::Audit;
    let command = if audit { "audit" } else { "install" };
    let mut spec = CommandSpec {
        program: plan.target.clone(),
        cwd: temp.into(),
        args: vec![command.into(), "--help".into()],
        extra_env: vec![("OHPM_STRICT_SSL".into(), "true".into())],
        extra_path_dirs: Vec::new(),
        timeout: Duration::from_secs(8),
        initial_compile_only: false,
    };
    if let Some(proxy) = req.proxy.as_ref() {
        for key in ["OHPM_HTTPS_PROXY", "OHPM_HTTP_PROXY"] {
            spec.extra_env.push((key.into(), proxy.clone()));
        }
    }
    // Raw output is private: a failed CLI may echo proxy settings or rc contents.
    let invoke =
        |spec: &CommandSpec| run_streaming_command(spec, &Default::default(), &runner.cancel_flag);
    let help = invoke(&spec)?;
    if !help.success() {
        return Err(unsupported());
    }
    spec.args = args(req.tool, &help.lines.join("\n"), &module, temp)?;
    spec.cwd = module.clone();
    spec.timeout = Duration::from_secs(300);
    if inspect(req, temp)? != *plan {
        return Err(changed());
    }
    check(runner)?;
    let before = config_hash(&workspace, &module)?;
    push_stream_line(&runner.stream_output, format!("[OHPM] {command}"));
    let output = invoke(&spec)?;
    if config_hash(&workspace, &module)? != before {
        return Err(changed());
    }
    if output.cancelled || output.timed_out {
        return Err(CoreError::ProcessFailed(
            "OHPM cancelled or timed out".into(),
        ));
    }
    if audit {
        return audit_report(&output);
    }
    if !output.success() {
        return Err(CoreError::ProcessFailed(format!(
            "ohpmrs install --frozen-lockfile failed ({:?})",
            output.exit_code
        )));
    }
    Ok(BuildReport {
        success: true,
        logs: vec!["--frozen-lockfile".into()],
        ..Default::default()
    })
}

fn audit_report(output: &CommandOutput) -> CoreResult<BuildReport> {
    let invalid_report = || invalid("Incomplete OHPM audit report");
    let doc: Value =
        serde_json::from_str(&output.lines.join("\n")).map_err(|_| invalid_report())?;
    let mut logs = vec![];
    match doc["status"].as_str() {
        Some("no_match")
            if output.success() && doc["findings"].as_array().is_some_and(Vec::is_empty) =>
        {
            logs.push("no_match".into())
        }
        Some("findings") => {
            let rows = doc["findings"]
                .as_array()
                .filter(|s| !s.is_empty())
                .ok_or_else(invalid_report)?;
            for row in rows {
                let field = |name: &str| {
                    row[name]
                        .as_str()
                        .filter(|v| !v.is_empty() && !v.chars().any(char::is_control))
                        .ok_or_else(invalid_report)
                };
                let route = row["path"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(" → ");
                logs.push(format!(
                    "{} · {}@{} · {} · {}",
                    field("advisory_id")?,
                    field("package")?,
                    field("version")?,
                    row["module"].as_str().unwrap_or(""),
                    route
                ));
            }
            return Ok(BuildReport {
                success: false,
                logs,
                ..Default::default()
            });
        }
        Some(status @ ("not_configured" | "unavailable" | "no_data" | "invalid_graph")) => {
            return Err(invalid(&format!("OHPM audit: {status}")));
        }
        _ => return Err(invalid_report()),
    }
    Ok(BuildReport {
        success: true,
        logs,
        ..Default::default()
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn frozen_never_falls_back_and_cli_flags_are_separate_arguments() {
        let dir = Path::new("path with spaces");
        assert!(args(Tool::Frozen, "--lockfile-only", dir, dir).is_err());
        let actual = args(Tool::Frozen, "--frozen-lockfile  Fail on drift", dir, dir).unwrap();
        assert_eq!(
            actual,
            [
                "install",
                "--prefix",
                "path with spaces",
                "--frozen-lockfile"
            ]
        );
        assert!(args(Tool::Audit, "--prefix", dir, dir).is_err());
    }
    #[test]
    fn differentiates_valid_negative_findings_and_incomplete_ohpm_audits() {
        let output = |s: &str, code| CommandOutput {
            lines: vec![s.into()],
            exit_code: Some(code),
            outputs: vec![],
            cancelled: false,
            timed_out: false,
            elapsed_ms: 0,
        };
        for status in ["not_configured", "no_data", "invalid_graph", "unavailable"] {
            assert!(
                audit_report(&output(
                    &format!(r#"{{"status":"{status}","findings":[]}}"#),
                    0
                ))
                .is_err()
            )
        }
        let report=audit_report(&output(r#"{"status":"findings","findings":[{"advisory_id":"ADV","package":"demo","version":"1","module":"entry","path":["a","b"]}]}"#,1)).unwrap();
        assert!(!report.success);
        assert!(report.logs[0].contains("a → b"));
        let negative = r#"{"status":"no_match","findings":[]}"#;
        assert!(audit_report(&output(negative, 0)).unwrap().success);
        assert!(audit_report(&output(negative, 1)).is_err());
    }
}
