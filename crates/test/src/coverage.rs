use crate::{failure, invalid};
use open_deveco_core::{
    CoreResult, FileCoverage,
    plugin::{CoverageBranch, CoverageLine},
};
use serde_json::Value;
use std::{collections::BTreeMap, path::Path};

#[derive(Default)]
struct Counts(BTreeMap<u32, u64>, BTreeMap<u32, (u32, u32)>);
impl Counts {
    fn line(&mut self, row: u32, hits: u64) {
        if row > 0 {
            let old = self.0.entry(row).or_default();
            *old = (*old).max(hits);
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
        Some(FileCoverage {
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
            functions: vec![],
        })
    }
}

pub(super) fn lcov(root: &Path, module: &Path, source: &str) -> CoreResult<Vec<FileCoverage>> {
    let mut rows = BTreeMap::<&str, Counts>::new();
    let mut file = None;
    for line in source.lines() {
        if let Some(name) = line.strip_prefix("SF:") {
            file = Some(name);
            continue;
        }
        if line == "end_of_record" {
            file = None;
            continue;
        }
        let Some(name) = file else {
            continue;
        };
        if let Some(data) = line.strip_prefix("DA:") {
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
            for function in f["functions"].as_array().into_iter().flatten() {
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
