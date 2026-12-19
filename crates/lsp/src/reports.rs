//! Portable, inert inspection reports. Imported locations may navigate only to
//! existing files below the chosen root. No URI or external resource is fetched.
use crate::jsonrpc::{path_to_uri, uri_to_path};
use open_deveco_core::{
    CoreError, CoreResult, Diagnostic, DiagnosticSeverity as Level, LintFormat,
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
    path::{Component, Path, PathBuf},
};

fn invalid(reason: impl std::fmt::Display) -> CoreError {
    CoreError::InvalidInput(format!("SARIF: {reason}"))
}

fn level(d: &Diagnostic) -> &'static str {
    match d.severity {
        Level::Error => "error",
        Level::Warning => "warning",
        Level::Information | Level::Hint => "note",
    }
}

fn code(d: &Diagnostic) -> &str {
    d.code
        .as_deref()
        .filter(|c| !c.is_empty())
        .unwrap_or("diagnostic")
}

fn sarif(root: &Path, rows: &[Diagnostic]) -> CoreResult<String> {
    let rules = rows
        .iter()
        .map(code)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .map(|id| json!({"id":id}))
        .collect::<Vec<_>>();
    let mut base = path_to_uri(root);
    if !base.ends_with('/') {
        base.push('/');
    }
    let results = rows
        .iter()
        .map(|d| {
            let uri = path_to_uri(&d.file);
            let file = uri.strip_prefix(&base).unwrap_or(&uri);
            json!({
                "ruleId":code(d),
                "level":level(d),
                "message":{"text":d.message},
                "locations":[{"physicalLocation":{
                    "artifactLocation":{"uri":file},
                    "region":{"startLine":d.line.max(1),"startColumn":d.column.max(1)}
                }}]
            })
        })
        .collect::<Vec<_>>();
    serde_json::to_string_pretty(&json!({
        "$schema":"https://json.schemastore.org/sarif-2.1.0.json",
        "version":"2.1.0",
        "runs":[{"tool":{"driver":{"name":"Open-DevEco Code Linter","rules":rules}},
            "columnKind":"unicodeCodePoints","results":results}]
    }))
    .map_err(invalid)
}

fn escape(value: &str) -> String {
    let mut output = String::new();
    for c in value.chars() {
        match c {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            '"' => output.push_str("&quot;"),
            '\'' => output.push_str("&apos;"),
            '\n' => output.push_str("&#10;"),
            '\t' => output.push_str("&#9;"),
            '\r' => output.push_str("&#13;"),
            '\0'..='\u{1f}' | '\u{fffe}' | '\u{ffff}' => output.push('\u{fffd}'),
            _ => output.push(c),
        }
    }
    output
}

pub(super) fn export(root: &Path, rows: &[Diagnostic], format: LintFormat) -> CoreResult<String> {
    let mut files = BTreeMap::new();
    for row in rows {
        files.entry(&row.file).or_insert_with(Vec::new).push(row);
    }
    let mut out = match format {
        LintFormat::Sarif => return sarif(root, rows),
        LintFormat::Html => concat!(
            r#"<!doctype html><meta charset="utf-8"><title>Code Linter</title>"#,
            "<table><thead><tr><th>Location</th><th>Level</th><th>Rule</th>",
            "<th>Description</th></tr></thead><tbody>"
        )
        .to_owned(),
        LintFormat::Checkstyle => {
            r#"<?xml version="1.0" encoding="UTF-8"?><checkstyle version="10.0">"#.to_owned()
        }
        LintFormat::Junit => format!(
            r#"<?xml version="1.0" encoding="UTF-8"?><testsuite name="Code Linter" tests="{count}" failures="{count}">"#,
            count = rows.len()
        ),
    };
    for (path, items) in files {
        let name = escape(&path.strip_prefix(root).unwrap_or(path).to_string_lossy());
        if format == LintFormat::Checkstyle {
            writeln!(out, r#"<file name="{name}">"#).unwrap();
        }
        for item in items {
            let (line, col) = (item.line, item.column);
            let (rule, message, mut severity) =
                (escape(code(item)), escape(&item.message), level(item));
            match format {
                LintFormat::Checkstyle => {
                    if severity == "note" { severity = "info"; }
                    writeln!(
                        out,
                        r#"<error line="{line}" column="{col}" severity="{severity}" source="{rule}" message="{message}"/>"#
                    ).unwrap()
                }
                LintFormat::Html => writeln!(
                    out,
                    "<tr><td>{name}:{line}:{col}</td><td>{severity}</td><td>{rule}</td><td>{message}</td></tr>"
                ).unwrap(),
                LintFormat::Junit => writeln!(
                    out,
                    r#"<testcase classname="{name}" name="{rule} ({line}:{col})"><failure type="{severity}" message="{message}"/></testcase>"#
                ).unwrap(),
                LintFormat::Sarif => unreachable!(),
            }
        }
        if format == LintFormat::Checkstyle {
            out.push_str("</file>\n")
        }
    }
    out.push_str(match format {
        LintFormat::Checkstyle => "</checkstyle>",
        LintFormat::Html => "</tbody></table>",
        LintFormat::Junit => "</testsuite>",
        LintFormat::Sarif => unreachable!(),
    });
    Ok(out)
}

fn location(root: &Path, canonical: &Path, uri: &str) -> CoreResult<PathBuf> {
    if uri.is_empty()
        || uri.contains(['\\', '?', '#'])
        || uri.starts_with("//")
        || uri.starts_with("file:////")
    {
        return Err(invalid("expected a local project URI"));
    }
    // The shared URI decoder is deliberately tolerant for editor symbols.
    // Reports only accept well-formed percent escapes for file names.
    if uri.match_indices('%').any(|(offset, _)| {
        uri.as_bytes()
            .get(offset + 1..offset + 3)
            .is_none_or(|pair| !pair.iter().all(u8::is_ascii_hexdigit))
    }) {
        return Err(invalid("malformed artifact URI"));
    }
    let path = if uri.starts_with("file:///") {
        uri_to_path(uri)
    } else {
        if uri.contains(':') {
            return Err(invalid("unsupported URI scheme"));
        }
        uri_to_path(&format!("file://{uri}"))
    };
    if path.to_string_lossy().chars().any(char::is_control) {
        return Err(invalid("invalid artifact path"));
    }
    let relative = if path.is_absolute() {
        path.strip_prefix(root)
            .or_else(|_| path.strip_prefix(canonical))
            .map_err(|_| invalid("location outside project"))?
    } else {
        &path
    };
    if relative.to_string_lossy().contains(['\\', ':'])
        || !relative
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
    {
        return Err(invalid("expected project-relative source path"));
    }
    let file = root.join(relative);
    if !file.canonicalize().map_err(invalid)?.starts_with(canonical) || !file.is_file() {
        return Err(invalid("location is not a project file"));
    }
    Ok(file)
}

fn coordinate(value: &Value) -> CoreResult<u32> {
    if value.is_null() {
        return Ok(1);
    }
    value
        .as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .filter(|&n| n > 0)
        .ok_or_else(|| invalid("expected a one-based source position"))
}

pub(super) fn import(root: &Path, text: &str) -> CoreResult<Vec<Diagnostic>> {
    let doc: Value = serde_json::from_str(text).map_err(invalid)?;
    if doc["version"] != "2.1.0" {
        return Err(invalid("expected version 2.1.0"));
    }
    let canonical = root.canonicalize().map_err(invalid)?;
    let mut rows = Vec::new();
    let mut utf16 = BTreeMap::new();
    for run in doc["runs"]
        .as_array()
        .ok_or_else(|| invalid("missing runs"))?
    {
        if run.get("results").is_none() {
            continue;
        }
        for item in run["results"]
            .as_array()
            .ok_or_else(|| invalid("expected a results array"))?
        {
            let severity = match item["level"].as_str() {
                Some("error") => Level::Error,
                Some("note") => Level::Information,
                Some("none") => Level::Hint,
                _ => Level::Warning,
            };
            let rule = item["ruleIndex"]
                .as_u64()
                .and_then(|n| run["tool"]["driver"]["rules"][n as usize]["id"].as_str());
            let code = item["ruleId"].as_str().or(rule);
            let message = item["message"]["text"]
                .as_str()
                .or_else(|| item["message"]["markdown"].as_str())
                .ok_or_else(|| invalid("missing result message"))?;
            let Some(locations) = item["locations"].as_array() else {
                continue;
            };
            for loc in locations {
                let physical = &loc["physicalLocation"];
                let artifact = &physical["artifactLocation"];
                if artifact.is_null() {
                    continue;
                }
                let uri = artifact["uri"]
                    .as_str()
                    .or_else(|| {
                        let index = artifact["index"].as_u64()? as usize;
                        run["artifacts"][index]["location"]["uri"].as_str()
                    })
                    .ok_or_else(|| invalid("missing artifact URI"))?;
                // A named base maps to the local project root. Never let an
                // untrusted originalUriBaseIds entry redirect navigation.
                let file = location(root, &canonical, uri)?;
                let region = &physical["region"];
                let line = coordinate(&region["startLine"])?;
                let column = coordinate(&region["startColumn"])?;
                if column > 1 && run["columnKind"] != "unicodeCodePoints" {
                    utf16
                        .entry(file.clone())
                        .or_insert_with(Vec::new)
                        .push(rows.len());
                }
                rows.push(Diagnostic {
                    file,
                    line,
                    column,
                    severity,
                    code: code.map(str::to_owned),
                    message: message.into(),
                    range: None,
                });
            }
        }
    }
    // SARIF defaults to UTF-16, but Diagnostic.column uses code points.
    // Load each source once even when a scanner returned thousands of rows.
    for (path, indices) in utf16 {
        let source = std::fs::read_to_string(path).map_err(invalid)?;
        let lines = source.lines().collect::<Vec<_>>();
        for index in indices {
            let d = &mut rows[index];
            let Some(line) = lines.get(d.line as usize - 1) else {
                continue;
            };
            let mut units = 0;
            d.column = 1 + line
                .chars()
                .take_while(|c| {
                    units += c.len_utf16() as u32;
                    units < d.column
                })
                .count() as u32;
        }
    }
    Ok(rows)
}
