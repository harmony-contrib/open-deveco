use crate::{failure, invalid};
use open_deveco_core::{
    CoreResult, FileCoverage,
    plugin::{CoverageBranch, CoverageFunction, CoverageLine},
};
use serde_json::Value;
use std::{collections::BTreeMap, path::Path};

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

pub(super) fn lcov(root: &Path, module: &Path, source: &str) -> CoreResult<Vec<FileCoverage>> {
    let mut rows = BTreeMap::<&str, Counts>::new();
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
                rows.entry(name).or_default().function(
                    line.parse().map_err(failure)?,
                    function,
                    hits.get(function).copied().unwrap_or_default(),
                );
            } else if let Some(data) = line.strip_prefix("DA:") {
                let (row, hits) = data
                    .split_once(',')
                    .ok_or_else(|| invalid("Invalid DA record"))?;
                rows.entry(name).or_default().line(
                    row.parse().map_err(failure)?,
                    hits.split(',').next().unwrap().parse().map_err(failure)?,
                );
            } else if let Some(data) = line.strip_prefix("BRDA:") {
                let parts: Vec<_> = data.split(',').collect();
                let [row, _, _, hits] = parts[..] else {
                    return Err(invalid("Invalid BRDA record"));
                };
                rows.entry(name).or_default().branch(
                    row.parse().map_err(failure)?,
                    hits != "-" && hits.parse::<u64>().map_err(failure)? > 0,
                );
            }
        }
    }
    Ok(rows
        .into_iter()
        .filter_map(|(name, c)| c.finish(root, module, name))
        .collect())
}

fn row(n: &Value) -> u32 {
    n.as_u64().and_then(|v| v.try_into().ok()).unwrap_or(0)
}

pub(super) fn json(root: &Path, module: &Path, source: &str) -> CoreResult<Vec<FileCoverage>> {
    let doc: Value = serde_json::from_str(source).map_err(failure)?;
    let mut files = vec![];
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
            if let Some(item) = f["path"]
                .as_str()
                .and_then(|name| counts.finish(root, module, name))
            {
                files.push(item);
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
            if let Some(item) = counts.finish(root, module, f["path"].as_str().unwrap_or(name)) {
                files.push(item);
            }
        }
    }
    Ok(files)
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
