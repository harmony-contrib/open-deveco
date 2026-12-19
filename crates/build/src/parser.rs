//! Arkdown / ArkTS / OHPM 构建输出结构化诊断解析与产物发现模块。

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use open_deveco_core::{BuildRequest, BuildTarget, Diagnostic, DiagnosticSeverity};

/// 从 Arkdown / ArkTS / TypeScript 构建日志行中解析行列号与错误/警告诊断。
pub fn parse_diagnostics(workspace_root: &Path, lines: &[String]) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();

    for (idx, raw) in lines.iter().enumerate() {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }

        if let Some(diag) = parse_arkdown_line(workspace_root, trimmed)
            .or_else(|| parse_arkts_file_line(workspace_root, trimmed, lines.get(idx + 1)))
            .or_else(|| parse_tsc_paren_line(workspace_root, trimmed))
            .or_else(|| parse_colon_diagnostic_line(workspace_root, trimmed))
        {
            let key = (
                diag.file.clone(),
                diag.line,
                diag.column,
                diag.message.clone(),
            );
            if seen.insert(key) {
                out.push(diag);
            }
        }
    }

    out
}

// Arkdown emits bare error locations and embeds warning locations after diagnostic=.
fn parse_arkdown_line(root: &Path, line: &str) -> Option<Diagnostic> {
    let (severity, location) = if line.starts_with("[arkdown:warn]") {
        (
            DiagnosticSeverity::Warning,
            line.split_once("diagnostic=")?.1,
        )
    } else {
        (DiagnosticSeverity::Error, line)
    };
    let (path, line, column, rest) = split_path_line_col_msg(location)?;
    let (code, message) = rest.split_once(' ')?;
    let digits = code.strip_prefix("TS")?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(Diagnostic {
        file: resolve_diag_path(root, &path),
        line,
        column,
        severity,
        code: Some(code.into()),
        message: message.into(),
        range: None,
    })
}

/// 解析形式：`ERROR: ArkTS:ERROR File: /path/Index.ets:12:5` 或 `WARN: ... File: ...:12:5`
fn parse_arkts_file_line(
    workspace_root: &Path,
    line: &str,
    next_line: Option<&String>,
) -> Option<Diagnostic> {
    let file_marker = "File:";
    let pos = line.find(file_marker)?;
    let severity = if line.contains("WARN") || line.contains("warning") {
        DiagnosticSeverity::Warning
    } else {
        DiagnosticSeverity::Error
    };

    let after_file = line[pos + file_marker.len()..].trim();
    let (path_str, line_num, col_num, inline_msg) = split_path_line_col_msg(after_file)?;
    let message = if !inline_msg.is_empty() {
        inline_msg
    } else {
        next_line
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty() && !s.starts_with("File:") && !s.starts_with("[arkdown"))
            .unwrap_or_else(|| line.to_owned())
    };

    Some(Diagnostic {
        file: resolve_diag_path(workspace_root, &path_str),
        line: line_num,
        column: col_num,
        severity,
        code: extract_arkts_code(line),
        message,
        range: None,
    })
}

/// 解析形式：`/path/Index.ets(12,5): error TS2304: Cannot find name 'foo'`
fn parse_tsc_paren_line(workspace_root: &Path, line: &str) -> Option<Diagnostic> {
    let paren_open = line.find('(')?;
    let paren_close = line[paren_open..].find("):")? + paren_open;
    let coords = &line[paren_open + 1..paren_close];
    let mut parts = coords.split(',');
    let line_num: u32 = parts.next()?.trim().parse().ok()?;
    let col_num: u32 = parts.next()?.trim().parse().ok()?;

    let path_str = line[..paren_open].trim();
    if path_str.is_empty() {
        return None;
    }

    let rest = line[paren_close + 2..].trim();
    let (severity, code, message) = parse_severity_and_message(rest);
    Some(Diagnostic {
        file: resolve_diag_path(workspace_root, path_str),
        line: line_num,
        column: col_num,
        severity,
        code,
        message,
        range: None,
    })
}

/// 解析形式：`/path/Index.ets:12:5 - error TS1005: ';' expected`
fn parse_colon_diagnostic_line(workspace_root: &Path, line: &str) -> Option<Diagnostic> {
    if !line.contains("error")
        && !line.contains("ERROR")
        && !line.contains("warning")
        && !line.contains("WARN")
    {
        return None;
    }
    let (path_str, line_num, col_num, rest) = split_path_line_col_msg(line)?;
    if rest.is_empty() {
        return None;
    }
    let lower = rest.to_ascii_lowercase();
    if !lower.contains("error") && !lower.contains("warn") {
        return None;
    }
    let (severity, code, message) = parse_severity_and_message(&rest);
    Some(Diagnostic {
        file: resolve_diag_path(workspace_root, &path_str),
        line: line_num,
        column: col_num,
        severity,
        code,
        message,
        range: None,
    })
}

fn split_path_line_col_msg(input: &str) -> Option<(String, u32, u32, String)> {
    // Handle Windows drive letter prefix like `C:\foo\Bar.ets:12:5 ...`
    let search_start = if input.len() >= 2 && input.as_bytes()[1] == b':' {
        2
    } else {
        0
    };
    let colon1 = input[search_start..].find(':')? + search_start;
    let path_str = input[..colon1].trim();
    if path_str.is_empty() {
        return None;
    }
    let after1 = &input[colon1 + 1..];
    let colon2 = after1.find(':')?;
    let line_num: u32 = after1[..colon2].trim().parse().ok()?;

    let after2 = &after1[colon2 + 1..];
    let col_digits_len = after2.bytes().take_while(|b| b.is_ascii_digit()).count();
    if col_digits_len == 0 {
        return None;
    }
    let col_num: u32 = after2[..col_digits_len].parse().ok()?;
    let msg = after2[col_digits_len..]
        .trim_start_matches([' ', '-', ':'])
        .trim()
        .to_owned();

    Some((path_str.to_owned(), line_num, col_num, msg))
}

fn parse_severity_and_message(rest: &str) -> (DiagnosticSeverity, Option<String>, String) {
    let lower = rest.to_ascii_lowercase();
    let severity = if lower.starts_with("warning") || lower.starts_with("warn") {
        DiagnosticSeverity::Warning
    } else {
        DiagnosticSeverity::Error
    };

    let mut code = None;
    let mut msg = rest.trim().to_owned();
    if let Some(colon) = rest.find(':') {
        let prefix = rest[..colon].trim();
        let after = rest[colon + 1..].trim();
        let tokens: Vec<&str> = prefix.split_whitespace().collect();
        if let Some(last) = tokens.last()
            && (last.starts_with("TS") || last.chars().all(|c| c.is_ascii_digit()))
        {
            code = Some((*last).to_owned());
        }
        if !after.is_empty() {
            msg = after.to_owned();
        }
    }
    (severity, code, msg)
}

fn extract_arkts_code(line: &str) -> Option<String> {
    if let Some(pos) = line.find("ArkTS:") {
        let tail = &line[pos..];
        return tail.split_whitespace().next().map(ToOwned::to_owned);
    }
    None
}

fn resolve_diag_path(workspace_root: &Path, raw: &str) -> PathBuf {
    let p = PathBuf::from(raw);
    if p.is_absolute() {
        p
    } else {
        workspace_root.join(p)
    }
}

pub(crate) fn signed(path: &Path) -> bool {
    path.file_stem()
        .and_then(|n| n.to_str())
        .is_some_and(|s| s.ends_with("-signed"))
}

pub(crate) fn output_dir(req: &BuildRequest) -> PathBuf {
    if req.target == Some(BuildTarget::App) {
        return req
            .workspace_root
            .join("build/outputs")
            .join(&req.product_name);
    }
    req.module_root
        .clone()
        .unwrap_or_else(|| req.workspace_root.join(&req.module_name))
        .join("build")
        .join(&req.product_name)
        .join("outputs")
        .join(&req.target_name)
}

fn candidates(req: &BuildRequest) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(output_dir(req)) else {
        return Vec::new();
    };
    let ext = req.target.unwrap_or_default().as_str();
    let mut files = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == ext) && p.is_file() && !p.is_symlink())
        .collect::<Vec<_>>();
    files.sort_by_key(|p| {
        (
            signed(p) != req.sign,
            std::cmp::Reverse(p.metadata().and_then(|m| m.modified()).ok()),
            p.clone(),
        )
    });
    files
}

pub(crate) fn output_header(line: &str) -> bool {
    line.trim().starts_with("Build outputs (")
}

/// Arkdown reports outputs for dependencies too. Restrict the summary to the selected
/// module, product, target and extension. Quiet builds can only return a new/modified file.
pub fn discover_artifact(
    req: &BuildRequest,
    lines: &[String],
    started: std::time::SystemTime,
) -> Option<PathBuf> {
    let summary = lines.iter().rposition(|s| output_header(s));
    let reported = summary.map(|i| {
        lines[i + 1..]
            .iter()
            .take_while(|line| line.starts_with("  "))
            .filter_map(|line| req.workspace_root.join(line.trim()).canonicalize().ok())
            .collect::<HashSet<_>>()
    });
    candidates(req).into_iter().find(|path| match &reported {
        Some(files) => path.canonicalize().is_ok_and(|p| files.contains(&p)),
        None => path
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|date| date >= started),
    })
}

mod timings;
pub(crate) use timings::{history, task_timings, trace};
