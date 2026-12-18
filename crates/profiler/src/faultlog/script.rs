//! Resolve generated positions against flat v3 maps or Hvigor's keyed maps.
use super::*;
use oxc_sourcemap::SourceMap;
use serde_json::Value;
use std::fs;

#[derive(PartialEq)]
struct Location {
    source: PathBuf,
    line: u32,
    column: u32,
    name: Option<String>,
}

fn script_name(url: &str) -> String {
    let normalized = url.replace('\\', "/");
    let tail = normalized
        .rsplit('|')
        .next()
        .unwrap_or_default()
        .trim_start_matches("./");
    for suffix in [".ets", ".ts", ".js", ".mjs", ".abc"] {
        if let Some(base) = tail.strip_suffix(suffix) {
            return base.to_owned();
        }
    }
    tail.to_owned()
}

fn score(url: &str, target: &str) -> usize {
    if url == target {
        return usize::MAX;
    }
    let (a, b) = (script_name(url), script_name(target));
    a.split('/')
        .rev()
        .zip(b.split('/').rev())
        .take_while(|(x, y)| x == y)
        .count()
}

fn load(path: &Path) -> CoreResult<Value> {
    let raw = fs::read(path).map_err(invalid)?;
    serde_json::from_slice(&raw).map_err(|e| invalid(format!("{}: {e}", path.display())))
}

// IdentifierCache arrays and nested module maps can reuse a short name.
// Keep ambiguous names obfuscated unless the source-map segment names them.
fn collect_names(value: &Value, names: &mut BTreeMap<String, Option<String>>) {
    if let Value::Object(obj) = value {
        for (key, value) in obj {
            if let Some(obfuscated) = value.as_str() {
                let name = key
                    .split(':')
                    .next()
                    .unwrap_or(key)
                    .rsplit(['#', '/'])
                    .next()
                    .unwrap_or(key);
                if !name.is_empty() && !obfuscated.is_empty() {
                    names
                        .entry(obfuscated.into())
                        .and_modify(|entry| {
                            if entry.as_deref() != Some(name) {
                                *entry = None;
                            }
                        })
                        .or_insert_with(|| Some(name.into()));
                }
            } else {
                collect_names(value, names)
            }
        }
    }
}

fn decode(
    key: &str,
    mut value: Value,
    slots: &mut [(usize, Option<Location>)],
    frames: &[CrashStackFrame],
    indices: &[usize],
) -> CoreResult<()> {
    let file = value["file"].as_str().unwrap_or_default();
    let priorities = indices
        .iter()
        .map(|&idx| {
            let module = &frames[idx].module;
            if key.is_empty() && file.is_empty() {
                1
            } else {
                score(module, key).max(score(module, file))
            }
        })
        .collect::<Vec<_>>();
    if priorities.iter().all(|v| *v == 0) {
        return Ok(());
    }
    let obj = value
        .as_object_mut()
        .ok_or_else(|| invalid("Invalid Source Map"))?;
    obj.entry("names")
        .or_insert_with(|| Value::Array(Vec::new()));
    obj.remove("sourcesContent");
    let json = value.to_string();
    let map = SourceMap::from_json_string(&json).map_err(invalid)?;
    let table = map.generate_lookup_table();
    for ((&index, priority), (best, candidate)) in indices.iter().zip(priorities).zip(slots) {
        if priority == 0 || priority < *best {
            continue;
        }
        let frame = &frames[index];
        let line = frame.line.unwrap_or(1).saturating_sub(1);
        let col = frame.column.unwrap_or(1).saturating_sub(1);
        let Some(token) = map.lookup_source_view_token(&table, line, col) else {
            continue;
        };
        let (Some(source), row, col, symbol) = token.to_tuple() else {
            continue;
        };
        let Some(line) = row.checked_add(1) else {
            continue;
        };
        let Some(column) = col.checked_add(1) else {
            continue;
        };
        let source = Path::new(map.get_source_root().unwrap_or(""))
            .join(source.trim_start_matches("file://").replace('\\', "/"));
        let loc = Location {
            source,
            line,
            column,
            name: symbol.filter(|s| !s.is_empty()).map(String::from),
        };
        if priority > *best {
            *best = priority;
            *candidate = Some(loc);
        } else if candidate.as_ref() != Some(&loc) {
            *candidate = None
        }
    }
    Ok(())
}

pub(super) fn resolve(
    files: &Files,
    opts: &FaultLogOptions,
    indices: &[usize],
    report: &mut SymbolicatedFaultLog,
) -> CoreResult<()> {
    let mut names = BTreeMap::new();
    for path in &files.names {
        check(opts)?;
        match load(path) {
            Ok(value) => collect_names(&value, &mut names),
            Err(e) => report.warnings.push(e.to_string()),
        }
    }
    let mut slots: Vec<_> = indices.iter().map(|_| (0, None)).collect();
    for path in &files.maps {
        check(opts)?;
        let result = load(path).and_then(|value| {
            if value.get("mappings").is_some() {
                return decode("", value, &mut slots, &report.frames, indices);
            }
            let Value::Object(group) = value else {
                return Err(invalid("Expected a Source Map object"));
            };
            let mut found = false;
            for (key, map) in group {
                if map.get("mappings").is_none() {
                    continue;
                }
                found = true;
                check(opts)?;
                decode(&key, map, &mut slots, &report.frames, indices)?;
            }
            if !found {
                return Err(invalid("Missing Source Map mappings"));
            }
            Ok(())
        });
        if let Err(e) = result {
            if opts.source_map.is_some() {
                return Err(e);
            }
            report.warnings.push(format!("{}: {e}", path.display()));
        }
    }
    for (&idx, (_, loc)) in indices.iter().zip(slots) {
        let frame = &mut report.frames[idx];
        let name = frame
            .symbol
            .as_ref()
            .and_then(|s| names.get(s))
            .cloned()
            .flatten();
        if let Some(loc) = loc {
            frame.file = Some(loc.source);
            frame.line = Some(loc.line);
            frame.column = Some(loc.column);
            frame.symbol = loc.name.or(name).or(frame.symbol.take());
        } else if name.is_some() {
            frame.symbol = name
        }
    }
    Ok(())
}
