//! Keep shared ArkTS diagnostics in source order, normalizing the location
//! syntax used by Kotlin, javac, AAPT, Gradle scripts, Swift and Clang.
use super::*;
use open_deveco_core::{Diagnostic, path::file_uri_to_path};
use regex::Regex;
use std::{borrow::Cow, sync::LazyLock};

pub(super) fn plain(input: &str) -> Cow<'_, str> {
    static ANSI: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\x1b\[[0-9;?]*[a-zA-Z]").unwrap());
    ANSI.replace_all(input, "")
}

fn source(root: &Path, target: Target, path: &str) -> PathBuf {
    let path = file_uri_to_path(path).unwrap_or_else(|| PathBuf::from(path));
    if path.is_absolute() || path.starts_with(".arkui-x") || root.join(&path).is_file() {
        return path;
    }
    bridge(Path::new(""), target).join(path)
}

fn normalize(root: &Path, target: Target, raw: &str) -> Option<String> {
    static LOCATION: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"(?i)^(?:(e|w|error|warning):\s*)?",
            r"(.+?\.(?:kt|kts|java|swift|m|mm|c|cc|cpp|h|hpp|xml|gradle|storyboard|xib)):\s*",
            r"(?:\((\d+),\s*(\d+)\)|(\d+)(?::(\d+))?):?\s*(.+)$"
        ))
        .unwrap()
    });
    let trimmed = raw.trim().strip_prefix("[javac] ").unwrap_or(raw.trim());
    let fields = LOCATION.captures(trimmed)?;
    let get = |n| fields.get(n).map(|m| m.as_str());
    let line = get(3).or_else(|| get(5))?;
    let column = get(4).or_else(|| get(6)).unwrap_or("1");
    let detail = get(7)?.trim_start_matches("AAPT: ").trim();
    let severity = match get(1).unwrap_or_default().to_ascii_lowercase().as_str() {
        "e" | "error" => "error",
        "w" | "warning" => "warning",
        _ if detail.starts_with("warning:") => "warning",
        _ if detail.starts_with("error:") || detail.starts_with("fatal error:") => "error",
        _ => return None,
    };
    let text = detail
        .strip_prefix("error:")
        .or_else(|| detail.strip_prefix("warning:"))
        .unwrap_or(detail)
        .trim();
    let path = source(root, target, get(2)?);
    Some(format!(
        "{}:{line}:{column}: {severity}: {text}",
        path.display()
    ))
}

pub(super) fn parse(root: &Path, target: Target, lines: &[String]) -> Vec<Diagnostic> {
    static GRADLE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^(?:Build|Settings) file '(.+)' line: (\d+)$").unwrap());
    let lines = lines
        .iter()
        .enumerate()
        .map(|(i, line)| {
            let line = plain(line);
            if let Some(fields) = GRADLE.captures(line.trim()) {
                let path = source(root, target, &fields[1]);
                let reason = lines[i + 1..]
                    .iter()
                    .take(5)
                    .map(|s| s.trim())
                    .find(|s| !s.is_empty() && !s.starts_with('*'))
                    .unwrap_or("Gradle configuration failed");
                return format!("{}:{}:1: error: {reason}", path.display(), &fields[2]);
            }
            normalize(root, target, &line).unwrap_or_else(|| line.into_owned())
        })
        .collect::<Vec<_>>();
    crate::parser::parse_diagnostics(root, &lines)
}
