//! Normalize both guest JSON and LCOV into one trusted representation. No
//! source file in an untrusted report is ever opened by the parser.
use super::report::path_ok;
use crate::api::{CoverageBranch, CoverageFile, CoverageFunction, CoverageLine, ToolReport};
use std::{collections::BTreeMap, path::Path};

const MAX_FILES: usize = 4096;
const MAX_ROWS: usize = 100_000;

pub(super) fn normalize(files: &mut [CoverageFile]) -> Result<(), String> {
    if files.is_empty() || files.len() > MAX_FILES {
        return Err("Invalid coverage file count".into());
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    if files.windows(2).any(|pair| pair[0].path == pair[1].path) {
        return Err("Duplicate coverage file".into());
    }
    let mut remaining = MAX_ROWS;
    for file in files {
        let rows = file.lines.len() + file.branches.len() + file.functions.len();
        if rows == 0 || rows > remaining || !path_ok(&file.path) {
            return Err("Invalid or oversized coverage file".into());
        }
        remaining -= rows;
        file.lines.sort_unstable_by_key(|v| v.line);
        file.branches.sort_unstable_by_key(|v| v.line);
        file.functions
            .sort_unstable_by(|a, b| (a.line, &a.name).cmp(&(b.line, &b.name)));
        if file.lines.iter().any(|v| v.line == 0)
            || file.lines.windows(2).any(|w| w[0].line == w[1].line)
            || file
                .branches
                .iter()
                .any(|v| v.line == 0 || v.total == 0 || v.covered > v.total)
            || file.branches.windows(2).any(|w| w[0].line == w[1].line)
            || file.functions.iter().any(|v| {
                v.line == 0
                    || v.name.trim().is_empty()
                    || v.name.len() > 1024
                    || v.name.chars().any(char::is_control)
            })
            || file
                .functions
                .windows(2)
                .any(|w| w[0].line == w[1].line && w[0].name == w[1].name)
        {
            return Err("Invalid or duplicate coverage counters".into());
        }
    }
    Ok(())
}

// canonicalize() returns a verbatim drive path on Windows while LCOV tools
// often report the ordinary spelling of the same directory. Compare the
// prefixes lexically. Never canonicalize a source supplied by the report.
#[cfg(windows)]
fn drive_path(path: &Path) -> &Path {
    use std::path::{Component, Prefix};
    if let Some(Component::Prefix(prefix)) = path.components().next()
        && matches!(prefix.kind(), Prefix::VerbatimDisk(_))
        && let Some(ordinary) = path.to_str().and_then(|s| s.strip_prefix(r"\\?\"))
    {
        return Path::new(ordinary);
    }
    path
}

fn relative(source: &str, root: &Path) -> Result<String, String> {
    let path = Path::new(source);
    #[cfg(windows)]
    let (path, root) = (drive_path(path), drive_path(root));
    let stripped = if path.is_absolute() {
        path.strip_prefix(root)
            .map_err(|_| "Coverage source outside workspace")?
    } else {
        path
    };
    let mut name = stripped
        .to_str()
        .ok_or("Invalid LCOV path")?
        .trim_start_matches("./")
        .to_owned();
    if cfg!(windows) {
        name = name.replace('\\', "/");
    }
    if !path_ok(&name) {
        return Err("Invalid LCOV source".into());
    }
    Ok(name)
}

fn number<T: std::str::FromStr>(s: &str) -> Result<T, String> {
    if !s.bytes().all(|b| b.is_ascii_digit()) {
        return Err("Invalid LCOV counter".into());
    }
    s.parse().map_err(|_| "Invalid LCOV counter".into())
}

fn pair(input: &str) -> Result<(&str, &str), String> {
    input
        .split_once(',')
        .ok_or_else(|| "Incomplete LCOV entry".into())
}

// Multiple test records can refer to one file. Merge by identity before
// counting totals. Adding hits must never turn an overflow into a miss.
#[derive(Default)]
struct Source<'a> {
    lines: BTreeMap<u32, u64>,
    branches: BTreeMap<(u32, &'a str, &'a str), bool>,
    functions: BTreeMap<(u32, &'a str), u64>,
}

impl Source<'_> {
    fn into_file(self, path: String) -> CoverageFile {
        let mut branches: BTreeMap<u32, CoverageBranch> = BTreeMap::new();
        for ((line, _, _), covered) in self.branches {
            let row = branches.entry(line).or_insert(CoverageBranch {
                line,
                covered: 0,
                total: 0,
            });
            row.total += 1;
            row.covered += u32::from(covered);
        }
        CoverageFile {
            path,
            lines: self
                .lines
                .into_iter()
                .map(|(line, hits)| CoverageLine { line, hits })
                .collect(),
            branches: branches.into_values().collect(),
            functions: self
                .functions
                .into_iter()
                .map(|((line, name), hits)| CoverageFunction {
                    line,
                    name: name.to_owned(),
                    hits,
                })
                .collect(),
        }
    }
}

struct FunctionGroup<'a> {
    line: u32,
    name: Option<&'a str>,
    hits: u64,
}

#[derive(Default)]
struct Record<'a> {
    path: String,
    functions: BTreeMap<&'a str, u32>,
    modern: BTreeMap<u32, FunctionGroup<'a>>,
}

pub(super) fn parse(text: &str, root: &Path) -> Result<ToolReport, String> {
    let mut files: BTreeMap<String, Source> = BTreeMap::new();
    let mut record: Option<Record> = None;
    for row in text.lines().filter(|s| !s.is_empty()) {
        if row == "end_of_record" {
            let record = record.take().ok_or("Unexpected LCOV record terminator")?;
            let src = files.get_mut(&record.path).ok_or("Missing source")?;
            // FNA records may name several aliases of the same FNL definition.
            // Count one function, choosing a stable name across test records.
            for group in record.modern.into_values() {
                let key = (group.line, group.name.ok_or("Missing LCOV function name")?);
                let hits = src.functions.entry(key).or_default();
                *hits = hits
                    .checked_add(group.hits)
                    .ok_or("LCOV hit count overflow")?;
            }
            continue;
        }
        let (key, value) = row.split_once(':').ok_or("Malformed LCOV entry")?;
        if key == "TN" {
            continue;
        }
        if key == "SF" {
            if record.is_some() {
                return Err("Unterminated LCOV record".into());
            }
            let path = relative(value, root)?;
            files.entry(path.clone()).or_default();
            if files.len() > MAX_FILES {
                return Err("Too many LCOV files".into());
            }
            record = Some(Record {
                path,
                ..Default::default()
            });
            continue;
        }
        let record = record.as_mut().ok_or("LCOV entry without source")?;
        let src = files.get_mut(&record.path).ok_or("Missing source")?;
        match key {
            "DA" => {
                let (line, rest) = pair(value)?;
                let hits = rest.split(',').next().unwrap_or_default();
                let count = src.lines.entry(number(line)?).or_default();
                *count = count
                    .checked_add(number(hits)?)
                    .ok_or("LCOV hit count overflow")?;
            }
            "BRDA" => {
                let (line, rest) = pair(value)?;
                let (block, rest) = pair(rest)?;
                let (branch, taken) = rest.rsplit_once(',').ok_or("Incomplete LCOV branch")?;
                if branch.is_empty() || block.is_empty() {
                    return Err("Missing LCOV branch ID".into());
                }
                let hit = taken != "-" && number::<u64>(taken)? > 0;
                *src.branches
                    .entry((number(line)?, block, branch))
                    .or_default() |= hit;
            }
            "FN" => {
                let (start, tail) = pair(value)?;
                let start = number::<u32>(start)?;
                let name = if let Some((end, name)) = tail.split_once(',')
                    && end.parse::<u32>().is_ok()
                {
                    name
                } else {
                    tail
                };
                if record
                    .functions
                    .insert(name, start)
                    .is_some_and(|old| old != start)
                {
                    return Err("Ambiguous LCOV function".into());
                }
                src.functions.entry((start, name)).or_default();
            }
            "FNDA" => {
                let (hits, name) = pair(value)?;
                let line = *record.functions.get(name).ok_or("Unknown LCOV function")?;
                let count = src.functions.entry((line, name)).or_default();
                *count = count
                    .checked_add(number(hits)?)
                    .ok_or("LCOV hit count overflow")?;
            }
            "FNL" => {
                let (index, tail) = pair(value)?;
                let line = number::<u32>(tail.split(',').next().unwrap_or_default())?;
                let group = FunctionGroup {
                    line,
                    name: None,
                    hits: 0,
                };
                if line == 0 || record.modern.insert(number(index)?, group).is_some() {
                    return Err("Invalid LCOV function index".into());
                }
            }
            "FNA" => {
                let (index, tail) = pair(value)?;
                let (hits, name) = pair(tail)?;
                let group = record
                    .modern
                    .get_mut(&number::<u32>(index)?)
                    .ok_or("Unknown LCOV function index")?;
                if name.trim().is_empty() || name.chars().any(char::is_control) || name.len() > 1024
                {
                    return Err("Invalid LCOV function name".into());
                }
                group.name = Some(group.name.map_or(name, |current| current.min(name)));
                group.hits = group
                    .hits
                    .checked_add(number(hits)?)
                    .ok_or("LCOV hit count overflow")?;
            }
            // A trace may have been concatenated from several runs. Recompute
            // summaries from the actual locations instead of trusting totals.
            "LF" | "LH" | "FNF" | "FNH" | "BRF" | "BRH" => {
                number::<u64>(value)?;
            }
            "VER" => (),
            _ => return Err(format!("Unsupported LCOV tag {:.24}", key)),
        }
    }
    if record.is_some() {
        return Err("Unterminated LCOV record".into());
    }
    Ok(ToolReport::Coverage {
        files: files
            .into_iter()
            .map(|(name, file)| file.into_file(name))
            .collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{api::CoverageSummary, tools::validate_report};
    use serde_json::json;

    #[test]
    fn combines_records_before_counting_and_uses_weighted_totals() {
        let source = "TN:a\nSF:./src/a.ts\nFN:2,3,add\nFNDA:0,add\nDA:2,0\nBRDA:2,0,0,-\nBRDA:2,0,1,0\nend_of_record\nTN:b\nSF:src/a.ts\nFN:2,add\nFNDA:1,add\nDA:2,2\nBRDA:2,0,0,1\nend_of_record\nSF:b.ts\nDA:2,1\nDA:3,0\nDA:4,0\nFNL:0,3,4\nFNA:0,0,missing\nFNA:0,0,alias\nend_of_record\n";
        let ToolReport::Coverage { files } =
            validate_report("test.runner", parse(source, Path::new(".")).unwrap()).unwrap()
        else {
            panic!()
        };
        let totals = CoverageSummary::of(&files);
        assert_eq!((totals.lines.covered, totals.lines.total), (2, 4));
        assert_eq!((totals.functions.covered, totals.functions.total), (1, 2));
        assert_eq!((totals.branches.covered, totals.branches.total), (1, 2));
        assert_eq!(files[0].target_line(), Some(3));
        assert_eq!(files[1].target_line(), Some(2));
    }

    #[test]
    fn rejects_stale_fragments_forged_totals_and_duplicate_paths() {
        for fragment in [
            "SF:../outside\nDA:2,1\nend_of_record",
            "SF:src/a\nDA:1,0",
            "SF:src/a\nFNDA:1,unknown\nend_of_record",
            "DA:1,0",
            "SF:src/a\nDA:1,18446744073709551615\nDA:1,1\nend_of_record",
        ] {
            assert!(parse(fragment, Path::new(".")).is_err());
        }
        let file = json!({"path":"a","lines":[{"line":1,"hits":0}]});
        for files in [
            json!([]),
            json!([file, file]),
            json!([{"path":"a","branches":[{"line":1,"covered":2,"total":1}]}]),
            json!([{"path":"a","lines":[{"line":0,"hits":0}]}]),
            json!([{"path":"a","functions":[{"line":1,"name":"bad\nname","hits":0}]}]),
        ] {
            let report = serde_json::from_value(json!({"kind":"coverage","files":files})).unwrap();
            assert!(validate_report("test.runner", report).is_err());
        }
    }
    #[cfg(windows)]
    #[test]
    fn lcov_accepts_drive_aliases_but_preserves_workspace_boundaries() {
        let root = Path::new(r"\\?\C:\demo");
        assert_eq!(
            relative(r"C:\demo\src\sample.rs", root).unwrap(),
            "src/sample.rs"
        );
        for path in [
            r"C:\demo2\test.rs",
            r"C:\demo\..\test.rs",
            r"D:\demo\test.rs",
        ] {
            assert!(relative(path, root).is_err());
        }
    }
}
