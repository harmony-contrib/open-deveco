//! SDK resource maps contain a data assignment. Never evaluate the loader,
//! and only expose actual numeric entries with a source location.
use super::*;
use crate::{
    LspManager,
    json5_validator::locate::{Segment, scan_objects},
};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::SystemTime,
};

#[derive(Default)]
pub(crate) struct SystemResources(Mutex<BTreeMap<PathBuf, Table>>);
struct Table {
    stamp: (SystemTime, u64),
    entries: Arc<Vec<ResourceEntry>>,
}

fn parse(file: &Path, raw: &str) -> Vec<ResourceEntry> {
    let Some(data) = raw
        .trim_start()
        .strip_prefix("module.exports.sys")
        .and_then(|v| v.trim_start().strip_prefix('='))
        .map(str::trim_start)
        .filter(|v| v.starts_with('{'))
    else {
        return vec![];
    };
    let mut line = 1 + raw[..raw.len() - data.len()]
        .bytes()
        .filter(|&b| b == b'\n')
        .count() as u32;
    let mut offset = 0;
    let mut entries = Vec::new();
    for row in scan_objects(data) {
        let [Segment::Key(kind), Segment::Key(name)] = row.path.as_slice() else {
            continue;
        };
        let Some(key) = row.key else { continue };
        let Ok(id) = data[row.value].trim().parse::<u64>() else {
            continue;
        };
        if key.start < offset {
            continue;
        }
        line += data[offset..key.start]
            .bytes()
            .filter(|&b| b == b'\n')
            .count() as u32;
        offset = key.start;
        entries.push(ResourceEntry {
            module_name: "sys".into(),
            kind: kind.clone(),
            name: name.clone(),
            resource_expr: format!("$r('sys.{kind}.{name}')"),
            value: id.to_string(),
            qualifier: "base".into(),
            file_path: file.into(),
            line,
        });
    }
    entries
}
impl SystemResources {
    fn read(&self, path: &Path) -> Option<Arc<Vec<ResourceEntry>>> {
        let meta = path.symlink_metadata().ok()?;
        if !meta.is_file() || meta.len() > 8 * 1024 * 1024 {
            return None;
        }
        let stamp = (meta.modified().ok()?, meta.len());
        let mut cache = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(table) = cache.get(path).filter(|v| v.stamp == stamp) {
            return Some(table.entries.clone());
        }
        let entries = Arc::new(parse(path, &fs::read_to_string(path).ok()?));
        if cache.len() >= 8 {
            cache.clear();
        }
        cache.insert(
            path.into(),
            Table {
                stamp,
                entries: entries.clone(),
            },
        );
        Some(entries)
    }
}
impl LspManager {
    pub(crate) fn system_tables(&self) -> Vec<Arc<Vec<ResourceEntry>>> {
        let mut dirs = self
            .compatibility_context()
            .filter(|(_, _, sdk)| sdk.is_absolute())
            .map(|(root, product, sdk)| crate::oxc_engine::index::sdk_dirs(&root, &sdk, &product))
            .unwrap_or_default();
        if dirs.is_empty() {
            dirs = self.sdk_ets_dirs()
        }
        dirs.into_iter()
            .filter_map(|dir| {
                ["build-tools/ets-loader/sysResource.js", "sysResource.js"]
                    .into_iter()
                    .find_map(|rel| self.system_resources.read(&dir.join(rel)))
            })
            .collect()
    }

    pub(crate) fn resource_candidates(
        &self,
        path: &Path,
        content: &str,
        pos: TextPosition,
    ) -> Vec<ResourceEntry> {
        let mut entries = self.resources_snapshot();
        let Some(line) = content.lines().nth(pos.line as usize) else {
            return entries;
        };
        if line.contains("$r(") {
            entries.sort_by_key(|v| (!local_module(path, v), v.qualifier != "base"));
            if line.contains("sys.")
                || resource_completion_context(content, pos).is_some_and(|c| {
                    c.kind == ResourceKind::R
                        && c.typed_inner.starts_with('s')
                        && "sys.".starts_with(&c.typed_inner)
                })
            {
                for table in self.system_tables() {
                    entries.extend(table.iter().cloned())
                }
            }
        }
        entries
    }
}

pub(super) fn local_module(path: &Path, entry: &ResourceEntry) -> bool {
    entry
        .file_path
        .ancestors()
        .find(|p| p.file_name().is_some_and(|name| name == "src"))
        .and_then(Path::parent)
        .is_some_and(|module| path.starts_with(module))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn numeric_keys_in_the_sdk_data_map_retain_their_source_line() {
        let raw = "module.exports.sys = {\n color:{\n   panel: 100,\n },\n float:{\n   panel: 340\n }\n};";
        let rows = parse(Path::new("sysResource.js"), raw);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].line, 3);
        assert_eq!(rows[1].line, 6);
        assert_eq!(rows[1].value, "340");
        assert!(parse(Path::new("sysResource.js"), "module.exports.sys=load()").is_empty());
    }
}
