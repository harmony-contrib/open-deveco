//! `.clang-tidy` discovery, configuration parsing and bounded execution.
//! Workspace inspection calls into this module; diagnostics keep the
//! `clang-tidy/<check>` code shape used by the editor and policy filters.
use super::*;
use open_deveco_core::{Diagnostic, DiagnosticSeverity, ToolchainSettings, cpp::ClangTidyConfig};
use std::{
    fs,
    io::Read,
    process::Stdio,
    time::{Duration, Instant},
};

fn strip_quotes(value: &str) -> &str {
    let value = value.trim();
    if value.len() >= 2
        && ((value.starts_with('\'') && value.ends_with('\''))
            || (value.starts_with('"') && value.ends_with('"')))
    {
        &value[1..value.len() - 1]
    } else {
        value
    }
}

fn inline_comment(line: &str) -> &str {
    let mut quoted = None;
    for (index, ch) in line.char_indices() {
        match (ch, quoted) {
            ('\'' | '"', None) => quoted = Some(ch),
            (c, Some(q)) if c == q => quoted = None,
            ('#', None) => return line[..index].trim_end(),
            _ => {}
        }
    }
    line
}

fn checks_list(raw: &str) -> Vec<String> {
    let raw = raw.trim();
    let raw = raw
        .strip_prefix('[')
        .and_then(|value| value.strip_suffix(']'))
        .unwrap_or(raw);
    let raw = strip_quotes(raw);
    raw.split(',')
        .map(strip_quotes)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

/// Parse the subset of `.clang-tidy` that controls checks, header filters and
/// inheritance. Unknown keys are ignored so newer LLVM options stay safe.
pub(super) fn parse(text: &str, file: &Path) -> ClangTidyConfig {
    let mut config = ClangTidyConfig {
        file: file.to_path_buf(),
        ..Default::default()
    };
    let mut pending_checks = false;
    for raw in text.lines() {
        let line = inline_comment(raw);
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(item) = trimmed.strip_prefix('-')
            && pending_checks
        {
            let value = strip_quotes(item.trim());
            if !value.is_empty() {
                config.checks.push(value.to_owned());
            }
            continue;
        }
        pending_checks = false;
        let Some((key, value)) = trimmed.split_once(':') else {
            continue;
        };
        let key = key.trim();
        let value = value.trim();
        match key {
            "Checks" => {
                if value.is_empty() {
                    pending_checks = true;
                } else {
                    config.checks = checks_list(value);
                }
            }
            "HeaderFilterRegex" => {
                let value = strip_quotes(value);
                if !value.is_empty() {
                    config.header_filter = Some(value.to_owned());
                }
            }
            "WarningsAsErrors" => {
                let value = strip_quotes(value);
                if !value.is_empty() {
                    config.warnings_as_errors = Some(value.to_owned());
                }
            }
            "InheritParentConfig" => {
                config.inherit_parent = matches!(value, "true" | "True" | "yes" | "1");
            }
            _ => {}
        }
    }
    config
}

fn read_config(file: &Path) -> CoreResult<ClangTidyConfig> {
    let text = fs::read_to_string(file).map_err(tools::failure)?;
    Ok(parse(&text, file))
}

/// Discover the nearest `.clang-tidy` from `file` upward inside `root`.
pub(super) fn config(root: &Path, file: &Path) -> CoreResult<Option<ClangTidyConfig>> {
    let start = if file.is_dir() {
        file.to_path_buf()
    } else {
        file.parent().unwrap_or(root).to_path_buf()
    };
    let mut merged: Option<ClangTidyConfig> = None;
    for dir in start
        .ancestors()
        .take_while(|dir| dir.starts_with(root) || *dir == root)
    {
        let candidate = dir.join(".clang-tidy");
        if !candidate.is_file() {
            continue;
        }
        let next = read_config(&candidate)?;
        let inherit = next.inherit_parent;
        match merged.take() {
            None => {
                merged = Some(next);
            }
            Some(mut current) => {
                if current.checks.is_empty() && !next.checks.is_empty() {
                    current.checks = next.checks;
                }
                if current.header_filter.is_none() {
                    current.header_filter = next.header_filter;
                }
                if current.warnings_as_errors.is_none() {
                    current.warnings_as_errors = next.warnings_as_errors;
                }
                merged = Some(current);
            }
        }
        if !inherit {
            break;
        }
    }
    Ok(merged)
}

pub(super) fn find_binary(settings: &ToolchainSettings) -> Option<PathBuf> {
    let names: &[&str] = if cfg!(target_os = "windows") {
        &["clang-tidy.exe", "clang-tidy"]
    } else {
        &["clang-tidy"]
    };
    let ndk = CppNdkManager::ndk_root(settings);
    CppNdkManager::resolve_ndk_tool(ndk.as_deref(), &["llvm/bin"], names)
}

/// Prefer a compilation database that mentions this source file.
fn compile_commands_dir(root: &Path, file: &Path) -> Option<PathBuf> {
    let target = open_deveco_core::path::canonicalize_clean(file).ok()?;
    let mut candidates = CppNdkManager::discover_cpp_files(root)
        .into_iter()
        .filter(|path| path.ends_with("compile_commands.json"))
        .collect::<Vec<_>>();
    candidates
        .sort_by_key(|path| std::cmp::Reverse(path.metadata().and_then(|m| m.modified()).ok()));
    for database in candidates.into_iter().take(12) {
        if database
            .metadata()
            .is_ok_and(|m| m.len() > 16 * 1024 * 1024)
        {
            continue;
        }
        let Ok(bytes) = fs::read(&database) else {
            continue;
        };
        let Ok(rows) = serde_json::from_slice::<Vec<serde_json::Value>>(&bytes) else {
            continue;
        };
        for row in rows {
            let Some(entry) = row["file"].as_str() else {
                continue;
            };
            let dir = PathBuf::from(row["directory"].as_str().unwrap_or(""));
            let resolved = open_deveco_core::path::canonicalize_clean(&dir.join(entry))
                .unwrap_or_else(|_| dir.join(entry));
            if resolved == target {
                return database.parent().map(Path::to_path_buf);
            }
        }
    }
    None
}

/// Parse clang-tidy's textual diagnostics. Notes and source context lines are
/// skipped; the check id moves from the message suffix into the code.
pub(super) fn parse_output(path: &Path, diagnostics: &str) -> Vec<Diagnostic> {
    let mut rows = Vec::new();
    for line in diagnostics.lines() {
        let trimmed = line.trim();
        let Some((location, severity, message)) =
            ["warning", "error"].into_iter().find_map(|name| {
                trimmed
                    .split_once(&format!(": {name}: "))
                    .map(|(location, message)| {
                        (
                            location,
                            if name == "warning" {
                                DiagnosticSeverity::Warning
                            } else {
                                DiagnosticSeverity::Error
                            },
                            message,
                        )
                    })
            })
        else {
            continue;
        };
        let mut parts = location.rsplitn(3, ':');
        let Some(column) = parts.next().and_then(|v| v.trim().parse::<u32>().ok()) else {
            continue;
        };
        let Some(line_no) = parts.next().and_then(|v| v.trim().parse::<u32>().ok()) else {
            continue;
        };
        let Some(file) = parts.next() else { continue };
        let message = message.trim();
        let (message, code) = match message.rsplit_once(" [") {
            Some((body, tail)) if tail.ends_with(']') => {
                let check = &tail[..tail.len() - 1];
                let code = if check.starts_with("clang-tidy/") {
                    check.to_owned()
                } else {
                    format!("clang-tidy/{check}")
                };
                (body.to_owned(), code)
            }
            _ => (message.to_owned(), "clang-tidy".to_owned()),
        };
        if !Path::new(file)
            .file_name()
            .is_some_and(|name| path.file_name().is_some_and(|target| target == name))
        {
            continue;
        }
        rows.push(Diagnostic {
            file: path.to_path_buf(),
            line: line_no,
            column,
            severity,
            code: Some(code),
            message,
            range: None,
        });
    }
    rows.sort_by(|a, b| (a.line, a.column, &a.code).cmp(&(b.line, b.column, &b.code)));
    rows.dedup_by(|a, b| a.line == b.line && a.column == b.column && a.code == b.code);
    rows
}

fn wait_child(child: &mut std::process::Child, timeout: Duration) -> Option<std::process::Output> {
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let mut stdout = Vec::new();
                let mut stderr = Vec::new();
                if let Some(mut stream) = child.stdout.take() {
                    let _ = stream.read_to_end(&mut stdout);
                }
                if let Some(mut stream) = child.stderr.take() {
                    let _ = stream.read_to_end(&mut stderr);
                }
                return Some(std::process::Output {
                    status,
                    stdout,
                    stderr,
                });
            }
            Ok(None) if started.elapsed() < timeout => {
                std::thread::sleep(Duration::from_millis(10));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

/// Run clang-tidy for a saved native source file. Unsaved buffers are handled
/// by clangd diagnostics in the language service instead.
pub(super) fn run(
    root: &Path,
    file: &Path,
    settings: &ToolchainSettings,
) -> CoreResult<Vec<Diagnostic>> {
    let Some(binary) = find_binary(settings) else {
        return Ok(Vec::new());
    };
    let Some(config) = config(root, file)? else {
        return Ok(Vec::new());
    };
    let mut cmd = Command::new(&binary);
    cmd.arg("--quiet");
    cmd.arg(format!("--config-file={}", config.file.display()));
    if let Some(dir) = compile_commands_dir(root, file) {
        cmd.arg("-p").arg(dir);
    }
    cmd.arg("--extra-arg=-std=c++17");
    cmd.arg(file);
    cmd.current_dir(file.parent().unwrap_or(root));
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(tools::failure)?;
    let Some(output) = wait_child(&mut child, Duration::from_secs(30)) else {
        return Err(CoreError::ProcessFailed(
            "clang-tidy timed out or could not run".into(),
        ));
    };
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    Ok(parse_output(file, &text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_clang_tidy_options_and_inherits_toward_the_root() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let child = root.join("entry/src/main/cpp");
        fs::create_dir_all(&child).unwrap();
        fs::write(
            root.join(".clang-tidy"),
            "Checks: '-*,readability-*'\nHeaderFilterRegex: 'src/.*'\n",
        )
        .unwrap();
        fs::write(
            child.join(".clang-tidy"),
            "InheritParentConfig: true\nChecks:\n  - bugprone-*\n  - -bugprone-unused-return-value # keep\nWarningsAsErrors: '*'\n",
        )
        .unwrap();
        let file = child.join("main.cpp");
        fs::write(&file, "int main() { return 0; }\n").unwrap();
        let found = config(root, &file).unwrap().unwrap();
        assert_eq!(found.file, child.join(".clang-tidy"));
        assert_eq!(
            found.checks.iter().map(String::as_str).collect::<Vec<_>>(),
            vec!["bugprone-*", "-bugprone-unused-return-value"]
        );
        assert_eq!(found.header_filter.as_deref(), Some("src/.*"));
        assert_eq!(found.warnings_as_errors.as_deref(), Some("*"));
        assert!(found.inherit_parent);

        fs::remove_file(child.join(".clang-tidy")).unwrap();
        let parent = config(root, &file).unwrap().unwrap();
        assert_eq!(
            parent.checks.iter().map(String::as_str).collect::<Vec<_>>(),
            vec!["-*", "readability-*"]
        );
        let other = tempfile::tempdir().unwrap();
        let other_file = other.path().join("main.cpp");
        fs::write(&other_file, "int main() {}\n").unwrap();
        assert_eq!(config(other.path(), &other_file).unwrap(), None);
    }

    #[test]
    fn parses_text_diagnostics_into_policy_codes() {
        let file = Path::new("/work/entry/main.cpp");
        let text = "\
/work/entry/main.cpp:7:12: warning: use nullptr [modernize-use-nullptr]
/work/entry/main.cpp:9:3: error: missing braces [clang-diagnostic-error]
/other/file.cpp:1:1: warning: ignored [bugprone-x]
/work/entry/main.cpp:7:12: note: fix-it note
";
        let rows = parse_output(file, text);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].file, file);
        assert_eq!((rows[0].line, rows[0].column), (7, 12));
        assert_eq!(rows[0].severity, DiagnosticSeverity::Warning);
        assert_eq!(
            rows[0].code.as_deref(),
            Some("clang-tidy/modernize-use-nullptr")
        );
        assert_eq!(rows[0].message, "use nullptr");
        assert_eq!(
            rows[1].code.as_deref(),
            Some("clang-tidy/clang-diagnostic-error")
        );
    }

    #[test]
    fn missing_binary_or_configuration_is_quiet() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("main.cpp");
        fs::write(&file, "int main() { return 0; }\n").unwrap();
        let settings = ToolchainSettings::default();
        assert!(config(tmp.path(), &file).unwrap().is_none());
        if find_binary(&settings).is_none() {
            assert!(run(tmp.path(), &file, &settings).unwrap().is_empty());
        }
        fs::write(tmp.path().join(".clang-tidy"), "Checks: 'bugprone-*'\n").unwrap();
        let parsed = config(tmp.path(), &file).unwrap().unwrap();
        assert_eq!(
            parsed.checks.iter().map(String::as_str).collect::<Vec<_>>(),
            vec!["bugprone-*"]
        );
    }
}
