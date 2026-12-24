use crate::{failure, invalid};
use open_deveco_core::{
    CoreError, CoreResult, FileCoverage, ProjectInfo,
    plugin::{CoverageBranch, CoverageFunction, CoverageImport, CoverageImportError, CoverageLine},
};
use serde_json::Value;
use std::{collections::BTreeMap, path::Path};

const MAX_REPORT_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Default)]
struct Counts(
    BTreeMap<u32, u64>,
    BTreeMap<u32, (u32, u32)>,
    BTreeMap<(u32, String), u64>,
);
impl Counts {
    fn line(&mut self, row: u32, hits: u64) {
        if row > 0 {
            let old = self.0.entry(row).or_default();
            *old = (*old).max(hits);
        }
    }
    fn function(&mut self, line: u32, name: &str, hits: u64) {
        if line > 0 {
            let entry = self.2.entry((line, name.to_owned())).or_default();
            *entry = (*entry).max(hits);
        }
    }
    fn sdk_function(&mut self, item: &Value) {
        let first = &item["regions"][0];
        let line = row(&item["startLoc"]["line"]).max(row(&item["line"]));
        let line = if line == 0 {
            row(&first["startLoc"]["line"])
        } else {
            line
        };
        let hits = item["count"]
            .as_u64()
            .or(item["executionCount"].as_u64())
            .or(first["count"].as_u64());
        if let Some(hits) = hits {
            self.function(
                line,
                item["name"]
                    .as_str()
                    .or(item["functionName"].as_str())
                    .unwrap_or("(anonymous)"),
                hits,
            );
        }
    }
    fn branch(&mut self, row: u32, hit: bool) {
        if row > 0 {
            let entry = self.1.entry(row).or_default();
            entry.0 += u32::from(hit);
            entry.1 += 1;
        }
    }
    fn branch_totals(&mut self, row: u32, covered: u32, total: u32) {
        if row > 0 && covered <= total {
            let entry = self.1.entry(row).or_default();
            entry.0 = entry.0.max(covered);
            entry.1 = entry.1.max(total);
        }
    }
    fn is_empty(&self) -> bool {
        self.0.is_empty() && self.1.is_empty() && self.2.is_empty()
    }
    fn finish(self, root: &Path, module: &Path, name: &str) -> Option<FileCoverage> {
        let file = [root, module]
            .into_iter()
            .map(|dir| dir.join(name))
            .find(|p| p.is_file())?
            .canonicalize()
            .ok()?;
        let path = file
            .strip_prefix(root)
            .ok()?
            .to_string_lossy()
            .replace('\\', "/");
        Some(self.into_file(path))
    }
    fn into_file(self, path: String) -> FileCoverage {
        FileCoverage {
            path,
            lines: self
                .0
                .into_iter()
                .map(|(line, hits)| CoverageLine { line, hits })
                .collect(),
            branches: self
                .1
                .into_iter()
                .map(|(line, (covered, total))| CoverageBranch {
                    line,
                    covered,
                    total,
                })
                .collect(),
            functions: self
                .2
                .into_iter()
                .map(|((line, name), hits)| CoverageFunction { line, name, hits })
                .collect(),
        }
    }
}

fn fn_name(rest: &str) -> &str {
    // LCOV 2.x optionally adds the end line between the start line and name.
    rest.split_once(',')
        .filter(|(end, _)| end.parse::<u32>().is_ok())
        .map_or(rest, |(_, name)| name)
}

fn function_hits(source: &str) -> CoreResult<BTreeMap<&str, u64>> {
    let mut hits = BTreeMap::new();
    for record in source.lines().filter_map(|line| line.strip_prefix("FNDA:")) {
        let (count, name) = record
            .split_once(',')
            .ok_or_else(|| invalid("Invalid FNDA record"))?;
        hits.insert(name, count.parse().map_err(failure)?);
    }
    Ok(hits)
}

fn lcov_rows(source: &str) -> CoreResult<Vec<(String, Counts)>> {
    let mut rows = BTreeMap::<String, Counts>::new();
    for record in source.split("end_of_record") {
        let mut file = None;
        let hits = function_hits(record)?;
        for line in record.lines() {
            if let Some(name) = line.strip_prefix("SF:") {
                file = Some(name);
                continue;
            }
            let Some(name) = file else {
                continue;
            };
            if let Some(data) = line.strip_prefix("FN:") {
                let (line, rest) = data
                    .split_once(',')
                    .ok_or_else(|| invalid("Invalid FN record"))?;
                let function = fn_name(rest);
                rows.entry(name.to_owned()).or_default().function(
                    line.parse().map_err(failure)?,
                    function,
                    hits.get(function).copied().unwrap_or_default(),
                );
            } else if let Some(data) = line.strip_prefix("DA:") {
                let (row, hits) = data
                    .split_once(',')
                    .ok_or_else(|| invalid("Invalid DA record"))?;
                rows.entry(name.to_owned()).or_default().line(
                    row.parse().map_err(failure)?,
                    hits.split(',').next().unwrap().parse().map_err(failure)?,
                );
            } else if let Some(data) = line.strip_prefix("BRDA:") {
                let parts: Vec<_> = data.split(',').collect();
                let [row, _, _, hits] = parts[..] else {
                    return Err(invalid("Invalid BRDA record"));
                };
                rows.entry(name.to_owned()).or_default().branch(
                    row.parse().map_err(failure)?,
                    hits != "-" && hits.parse::<u64>().map_err(failure)? > 0,
                );
            }
        }
    }
    Ok(rows.into_iter().collect())
}

pub(super) fn lcov(root: &Path, module: &Path, source: &str) -> CoreResult<Vec<FileCoverage>> {
    Ok(lcov_rows(source)?
        .into_iter()
        .filter_map(|(name, c)| c.finish(root, module, &name))
        .collect())
}

fn row(n: &Value) -> u32 {
    n.as_u64().and_then(|v| v.try_into().ok()).unwrap_or(0)
}

fn json_rows(source: &str) -> CoreResult<Vec<(String, Counts)>> {
    let doc: Value = serde_json::from_str(source).map_err(failure)?;
    let mut files = Vec::new();
    if let Some(entries) = doc["files"].as_array() {
        // Hvigor coverageReport.json uses a one-based array. Negative counts are non-executable.
        for f in entries {
            let mut counts = Counts::default();
            if let Some(lines) = f["summary"]["lines"]["executedLineCount"].as_array() {
                for (i, val) in lines.iter().enumerate() {
                    if let Some(hits) = val.as_u64() {
                        counts.line(i as u32, hits);
                    }
                }
            }
            for function in f["functions"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|i| i["ignored"] != 1)
            {
                counts.sdk_function(function);
                for b in function["branches"].as_array().into_iter().flatten() {
                    if b["ignored"] == 1 {
                        continue;
                    }
                    for key in ["trueCount", "falseCount"] {
                        if let Some(n) = b[key].as_u64() {
                            counts.branch(row(&b["startLoc"]["line"]), n > 0);
                        }
                    }
                }
            }
            if let Some(name) = f["path"].as_str() {
                files.push((name.to_owned(), counts));
            }
        }
    } else {
        // Istanbul coverage-final.json
        for (name, f) in doc
            .as_object()
            .ok_or_else(|| invalid("Invalid coverage report"))?
        {
            let mut counts = Counts::default();
            // SDK BJC records use original ArkTS positions, indexed from one.
            for function in f["functions"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|item| item["ignored"] != 1)
            {
                counts.sdk_function(function);
                for region in function["regions"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|item| item["ignored"] != 1)
                {
                    let first = row(&region["startLoc"]["line"]);
                    let last = row(&region["endLoc"]["line"]).max(first);
                    if last > 1_000_000 {
                        return Err(invalid("Invalid coverage region"));
                    }
                    let hits = region["count"].as_u64().unwrap_or_default();
                    // Inner regions override the less specific function counter.
                    for line in first.max(1)..=last {
                        counts.0.insert(line, hits);
                    }
                }
                for b in function["branches"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|item| item["ignored"] != 1)
                {
                    for key in ["trueCount", "falseCount"] {
                        if let Some(n) = b[key].as_u64() {
                            counts.branch(row(&b["startLoc"]["line"]), n > 0);
                        }
                    }
                }
            }
            for (id, func) in f["fnMap"].as_object().into_iter().flatten() {
                let start = row(&func["decl"]["start"]["line"]);
                counts.function(
                    if start > 0 {
                        start
                    } else {
                        row(&func["loc"]["start"]["line"])
                    },
                    func["name"].as_str().unwrap_or("(anonymous)"),
                    f["f"][id].as_u64().unwrap_or(0),
                );
            }
            for (id, loc) in f["statementMap"].as_object().into_iter().flatten() {
                if let Some(hits) = f["s"][id].as_u64() {
                    counts.line(row(&loc["start"]["line"]), hits);
                }
            }
            for (id, b) in f["branchMap"].as_object().into_iter().flatten() {
                let line = row(&b["line"]).max(row(&b["loc"]["start"]["line"]));
                for hit in f["b"][id].as_array().into_iter().flatten() {
                    counts.branch(line, hit.as_u64().is_some_and(|h| h > 0));
                }
            }
            files.push((f["path"].as_str().unwrap_or(name).to_owned(), counts));
        }
    }
    Ok(files)
}

pub(super) fn json(root: &Path, module: &Path, source: &str) -> CoreResult<Vec<FileCoverage>> {
    Ok(json_rows(source)?
        .into_iter()
        .filter_map(|(name, c)| c.finish(root, module, &name))
        .collect())
}

/// Resolve instrumented LCOV positions before filtering on original project paths.
pub(super) fn map_lcov(text: &str, maps: &str) -> CoreResult<String> {
    let doc: Value = serde_json::from_str(maps).map_err(failure)?;
    let mut out = String::new();
    for record in text.split("end_of_record") {
        let Some(name) = record.lines().find_map(|s| s.strip_prefix("SF:")) else {
            continue;
        };
        let entry = if doc["version"] == 3 && doc["file"] == name {
            Some(&doc)
        } else {
            let mut options = doc
                .as_object()
                .into_iter()
                .flatten()
                .filter(|(k, _)| k.as_str() == name || k.rsplit('|').next() == Some(name));
            options
                .next()
                .filter(|_| options.next().is_none())
                .map(|(_, v)| v)
        };
        let Some(map) = entry else {
            out.push_str(record);
            out.push_str("\nend_of_record\n");
            continue;
        };
        let mut obj = map.clone();
        obj.as_object_mut()
            .ok_or_else(|| invalid("Invalid coverage source map"))?
            .entry("names")
            .or_insert_with(|| Value::Array(vec![]));
        let raw = obj.to_string();
        let map = oxc_sourcemap::SourceMap::from_json_string(&raw).map_err(invalid)?;
        let lookup = map.generate_lookup_table();
        let hits = function_hits(record)?;
        for line in record.lines() {
            let Some((kind, nums)) = line
                .split_once(':')
                .filter(|(k, _)| matches!(*k, "DA" | "BRDA" | "FN"))
            else {
                continue;
            };
            let (row, counts) = nums
                .split_once(',')
                .ok_or_else(|| invalid("Invalid LCOV counters"))?;
            let row = row
                .parse::<u32>()
                .map_err(invalid)?
                .checked_sub(1)
                .ok_or_else(|| invalid("Invalid coverage line"))?;
            let Some(token) = map.lookup_source_view_token(&lookup, row, u32::MAX) else {
                continue;
            };
            if token.get_dst_line() != row {
                continue;
            }
            if let (Some(source), original, ..) = token.to_tuple() {
                if source.contains(['\r', '\n']) {
                    return Err(invalid("Invalid coverage source"));
                }
                let original = original.saturating_add(1);
                if kind == "FN" {
                    let func = fn_name(counts);
                    let n = hits.get(func).copied().unwrap_or_default();
                    out.push_str(&format!(
                        "SF:{source}\nFN:{original},{func}\nFNDA:{n},{func}\nend_of_record\n"
                    ));
                } else {
                    out.push_str(&format!(
                        "SF:{source}\n{kind}:{original},{counts}\nend_of_record\n"
                    ));
                }
            }
        }
    }
    Ok(out)
}

/// Repeated runs may cover different branches or files in the same module.
pub(super) fn merge(files: &mut Vec<FileCoverage>) {
    let mut grouped = BTreeMap::<String, Counts>::new();
    for file in std::mem::take(files) {
        let counts = grouped.entry(file.path).or_default();
        for line in file.lines {
            counts.line(line.line, line.hits);
        }
        for f in file.functions {
            counts.function(f.line, &f.name, f.hits);
        }
        for b in file.branches {
            let branch = counts.1.entry(b.line).or_default();
            branch.0 = branch.0.max(b.covered);
            branch.1 = branch.1.max(b.total);
        }
    }
    files.extend(grouped.into_iter().map(|(path, c)| c.into_file(path)));
}

fn condition_counts(value: &str) -> Option<(u32, u32)> {
    let inside = value.split_once('(')?.1.split_once(')')?.0;
    let (covered, total) = inside.split_once('/')?;
    let covered = covered.trim().parse::<u32>().ok()?;
    let total = total.trim().parse::<u32>().ok()?;
    (covered <= total).then_some((covered, total))
}

fn cobertura_rows(source: &str) -> CoreResult<Vec<(String, Counts)>> {
    let doc = roxmltree::Document::parse(source).map_err(failure)?;
    let root = doc.root_element();
    if root.tag_name().name() != "coverage" {
        return Err(invalid("Invalid Cobertura report"));
    }
    let mut rows = BTreeMap::<String, Counts>::new();
    for class in root
        .descendants()
        .filter(|node| node.is_element() && node.tag_name().name() == "class")
    {
        let Some(name) = class.attribute("filename") else {
            continue;
        };
        let counts = rows.entry(name.to_owned()).or_default();
        for node in class.descendants().filter(|node| node.is_element()) {
            match node.tag_name().name() {
                "line" => {
                    let number = node
                        .attribute("number")
                        .and_then(|value| value.trim().parse::<u32>().ok())
                        .ok_or_else(|| invalid("Invalid Cobertura line"))?;
                    let hits = node
                        .attribute("hits")
                        .and_then(|value| value.trim().parse::<u64>().ok())
                        .ok_or_else(|| invalid("Invalid Cobertura line hits"))?;
                    counts.line(number, hits);
                    if let Some((covered, total)) = node
                        .attribute("condition-coverage")
                        .and_then(condition_counts)
                    {
                        counts.branch_totals(number, covered, total);
                    }
                }
                "method" => {
                    let first = node
                        .descendants()
                        .find(|child| child.is_element() && child.tag_name().name() == "line");
                    let line = first
                        .and_then(|line| line.attribute("number"))
                        .and_then(|value| value.trim().parse::<u32>().ok())
                        .unwrap_or(0);
                    let hits = first
                        .and_then(|line| line.attribute("hits"))
                        .and_then(|value| value.trim().parse::<u64>().ok())
                        .or_else(|| {
                            node.attribute("line-rate")
                                .and_then(|value| value.trim().parse::<f64>().ok())
                                .map(|rate| u64::from(rate > 0.0))
                        })
                        .unwrap_or(0);
                    counts.function(line, node.attribute("name").unwrap_or("(anonymous)"), hits);
                }
                _ => {}
            }
        }
    }
    Ok(rows.into_iter().collect())
}

fn check_source(root: &Path, candidate: &Path) -> Option<String> {
    if !candidate.is_file() {
        return None;
    }
    let canonical = candidate.canonicalize().ok()?;
    let relative = canonical.strip_prefix(root).ok()?;
    Some(relative.to_string_lossy().replace('\\', "/"))
}

/// Map CI-absolute, module-relative or workspace-relative report paths to
/// existing workspace files. Nothing outside the workspace can be selected.
fn resolve_source(root: &Path, project: &ProjectInfo, name: &str) -> Option<String> {
    let raw = name.trim();
    if raw.is_empty() || raw.contains(['\0', '\r', '\n']) {
        return None;
    }
    let normalized = raw.replace('\\', "/");
    let normalized = normalized.strip_prefix("file://").unwrap_or(&normalized);
    let parts: Vec<_> = normalized
        .split('/')
        .filter(|part| !part.is_empty() && *part != ".")
        .collect();
    if parts.is_empty() || parts.contains(&"..") {
        return None;
    }
    for start in 0..parts.len() {
        let suffix = parts[start..].join("/");
        if let Some(path) = check_source(root, &root.join(suffix.as_str())) {
            return Some(path);
        }
        for module in &project.modules {
            if let Some(path) = check_source(root, &module.root.join(suffix.as_str())) {
                return Some(path);
            }
        }
    }
    None
}

fn invalid_report(error: CoreError) -> CoverageImportError {
    match error {
        CoreError::InvalidInput(message) => CoverageImportError::InvalidReport(message),
        other => CoverageImportError::InvalidReport(other.to_string()),
    }
}

/// Read a coverage report collected elsewhere. Never runs a test runner,
/// build or device command.
pub(super) fn import(
    project: &ProjectInfo,
    path: &Path,
) -> Result<CoverageImport, CoverageImportError> {
    let metadata = std::fs::metadata(path)
        .map_err(|error| CoverageImportError::Unreadable(error.to_string()))?;
    if !metadata.is_file() {
        return Err(CoverageImportError::Unreadable("not a regular file".into()));
    }
    if metadata.len() > MAX_REPORT_BYTES {
        return Err(CoverageImportError::InvalidReport(
            "report is too large".into(),
        ));
    }
    let source = std::fs::read_to_string(path)
        .map_err(|error| CoverageImportError::Unreadable(error.to_string()))?;
    let source = source.strip_prefix('\u{feff}').unwrap_or(&source);
    let trimmed = source.trim_start();
    let rows = if trimmed.is_empty() {
        return Err(CoverageImportError::EmptyReport);
    } else if trimmed.starts_with('{') {
        json_rows(source).map_err(invalid_report)?
    } else if trimmed.starts_with('<') {
        cobertura_rows(source).map_err(invalid_report)?
    } else if source
        .lines()
        .any(|line| line.trim_start().starts_with("SF:"))
    {
        lcov_rows(source).map_err(invalid_report)?
    } else {
        return Err(CoverageImportError::UnsupportedFormat);
    };
    let root = project
        .root
        .canonicalize()
        .map_err(|error| CoverageImportError::Unreadable(error.to_string()))?;
    let mut files = Vec::new();
    let mut unmapped = Vec::new();
    for (name, counts) in rows {
        if counts.is_empty() {
            continue;
        }
        if let Some(relative) = resolve_source(&root, project, &name) {
            files.push(counts.into_file(relative));
        } else {
            unmapped.push(name);
        }
    }
    if files.is_empty() {
        return Err(if unmapped.is_empty() {
            CoverageImportError::EmptyReport
        } else {
            CoverageImportError::NoMatchingSources
        });
    }
    merge(&mut files);
    Ok(CoverageImport { files, unmapped })
}
