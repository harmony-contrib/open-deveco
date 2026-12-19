//! Source Map v3. All coordinates here are zero-based. A segment maps a
//! generated range to a single original position, not a linear column offset.
use open_deveco_core::path::{
    file_uri_to_path, from_posix_rel_path, path_to_file_uri, to_posix_rel_path,
};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    path::{Component, Path, PathBuf},
};

type Position = (u32, u32);
#[derive(Default)]
pub(crate) struct Maps {
    pub root: PathBuf,
    scripts: BTreeMap<String, Script>,
}
#[derive(Default)]
struct Script {
    sources: Vec<PathBuf>,
    forward: BTreeMap<Position, Option<(usize, Position)>>,
    reverse: BTreeMap<(usize, Position), Position>,
}

fn vlq(input: &mut std::str::Bytes<'_>) -> Option<i64> {
    let mut n = 0i64;
    for shift in (0..35).step_by(5) {
        let digit = match input.next()? {
            c @ b'A'..=b'Z' => c - b'A',
            c @ b'a'..=b'z' => c - b'a' + 26,
            c @ b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        n |= i64::from(digit & 31) << shift;
        if digit < 32 {
            return Some(if n & 1 == 1 { -(n >> 1) } else { n >> 1 });
        }
    }
    None
}

fn windows_absolute(name: &str) -> bool {
    name.starts_with(r"\\")
        || matches!(
            name.as_bytes(),
            [b'A'..=b'Z' | b'a'..=b'z', b':', b'/' | b'\\', ..]
        )
}

fn source_path(name: &str) -> Option<PathBuf> {
    if name
        .get(..5)
        .is_some_and(|s| s.eq_ignore_ascii_case("file:"))
    {
        file_uri_to_path(name)
    } else if windows_absolute(name) {
        // In a native path even the '?' in a verbatim prefix is literal.
        Some(name.into())
    } else {
        Some(PathBuf::from(name.split(['?', '#']).next()?))
    }
}

fn workspace_source(root: &Path, base: &Path, path: &Path) -> Option<PathBuf> {
    // Node emits file:///C:/... for a verbatim workspace. Compare native
    // aliases at a path boundary, then restore the editor's exact root.
    if !root.as_os_str().is_empty() && path.to_str().is_some_and(windows_absolute) {
        return from_posix_rel_path(root, &to_posix_rel_path(root, path)?);
    }
    if path.components().any(|c| c == Component::ParentDir) {
        return None;
    }
    let path = base.join(path);
    path.starts_with(root).then_some(path)
}

pub(super) fn frame_path(root: Option<&Path>, name: &str) -> Option<PathBuf> {
    let path = source_path(name).filter(|p| !p.as_os_str().is_empty())?;
    match root {
        Some(root) => workspace_source(root, root, &path),
        None => Some(path),
    }
}

impl Script {
    fn parse(root: &Path, base: &Path, map: &Value) -> Option<Self> {
        if map["version"] != 3 {
            return None;
        }
        let source_root = source_path(map["sourceRoot"].as_str().unwrap_or(""))?;
        let base = workspace_source(root, base, &source_root)?;
        let mut script = Self::default();
        for name in map["sources"].as_array()? {
            let source = source_path(name.as_str()?)?;
            script.sources.push(workspace_source(root, &base, &source)?);
        }
        let (mut source, mut row, mut col) = (0i64, 0i64, 0i64);
        for (line, segments) in map["mappings"].as_str()?.split(';').enumerate() {
            let mut column = 0i64;
            for token in segments.split(',').filter(|s| !s.is_empty()) {
                let mut bytes = token.bytes();
                column += vlq(&mut bytes)?;
                let generated = (line as u32, u32::try_from(column).ok()?);
                if bytes.len() == 0 {
                    script.forward.insert(generated, None);
                    continue;
                }
                source += vlq(&mut bytes)?;
                row += vlq(&mut bytes)?;
                col += vlq(&mut bytes)?;
                if bytes.len() != 0 {
                    vlq(&mut bytes)?;
                }
                if bytes.len() != 0 || source < 0 || source as usize >= script.sources.len() {
                    return None;
                }
                let original = (
                    source as usize,
                    (u32::try_from(row).ok()?, u32::try_from(col).ok()?),
                );
                script.forward.insert(generated, Some(original));
                script.reverse.entry(original).or_insert(generated);
            }
        }
        Some(script)
    }
}

impl Maps {
    pub fn load(root: Option<&Path>, product: Option<&str>) -> Self {
        Self::load_from(root, product, "build", false)
    }

    pub(super) fn load_from(
        root: Option<&Path>,
        product: Option<&str>,
        output: &str,
        node: bool,
    ) -> Self {
        let Some(root) = root else {
            return Self::default();
        };
        let mut maps = Self {
            root: root.into(),
            ..Default::default()
        };
        // Search build outputs only. Never descend into dependency caches or links.
        let Ok(canonical_root) = root.canonicalize() else {
            return maps;
        };
        let mut dirs = vec![(root.to_owned(), 0)];
        let mut files = Vec::new();
        while let Some((dir, depth)) = dirs.pop() {
            let Ok(entries) = fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let Ok(kind) = entry.file_type() else {
                    continue;
                };
                let name = entry.file_name();
                let name = name.to_string_lossy();
                let path = entry.path();
                if kind.is_dir() && name == output {
                    for variant in fs::read_dir(path).into_iter().flatten().flatten() {
                        if !variant.file_type().is_ok_and(|t| t.is_dir())
                            || product.is_some_and(|p| variant.file_name() != p)
                        {
                            continue;
                        }
                        let base = variant.path();
                        for output in [
                            "outputs",
                            "intermediates/source_map",
                            "intermediates/loader_out",
                            "intermediates/assets",
                        ] {
                            for target in fs::read_dir(base.join(output))
                                .into_iter()
                                .flatten()
                                .flatten()
                            {
                                for suffix in [
                                    "mapping/sourceMaps.map",
                                    "sourceMaps.map",
                                    "ets/sourceMaps.map",
                                    "sourcemap.json",
                                    "sourceMaps.json",
                                ] {
                                    let file = target.path().join(suffix);
                                    if file.is_file() {
                                        files.push(file)
                                    }
                                }
                            }
                        }
                    }
                } else if kind.is_dir()
                    && depth < 3
                    && !name.starts_with('.')
                    && !matches!(
                        &*name,
                        "node_modules" | "oh_modules" | "target" | "src" | "dist"
                    )
                {
                    dirs.push((path, depth + 1));
                } else if kind.is_file()
                    && matches!(
                        &*name,
                        "sourcemap.json" | "sourceMaps.json" | "sourceMaps.map"
                    )
                {
                    files.push(path);
                }
            }
        }
        files.sort_by_key(|p| {
            (
                !p.components().any(|c| c.as_os_str() == "outputs"),
                p.clone(),
            )
        });
        for file in files {
            if !file
                .canonicalize()
                .is_ok_and(|p| p.starts_with(&canonical_root))
            {
                continue;
            }
            match fs::read(&file)
                .map_err(|e| e.to_string())
                .and_then(|s| serde_json::from_slice(&s).map_err(|e| e.to_string()))
            {
                Ok(map) if node => maps.add_at(&map, file.parent()),
                Ok(map) => maps.add(&map),
                Err(e) => log::warn!("Cannot read {}: {e}", file.display()),
            }
        }
        maps
    }

    pub(super) fn overlay(&mut self, data: &[u8]) -> open_deveco_core::CoreResult<()> {
        let value = serde_json::from_slice(data)
            .map_err(|e| open_deveco_core::CoreError::InvalidInput(e.to_string()))?;
        let mut patch = Self {
            root: self.root.clone(),
            ..Default::default()
        };
        patch.add(&value);
        if patch.scripts.is_empty() {
            return Err(open_deveco_core::CoreError::InvalidInput(
                "No valid mappings in patch".into(),
            ));
        }
        self.scripts.append(&mut patch.scripts);
        Ok(())
    }
    fn add(&mut self, map: &Value) {
        self.add_at(map, None);
    }

    fn add_at(&mut self, map: &Value, node_dir: Option<&Path>) {
        let mut insert = |url: &str, value: &Value| {
            let base = node_dir.unwrap_or(&self.root);
            let key = if node_dir.is_some() {
                // Node identifies scripts by their full file URI. A relative
                // generated file is relative to the source map, not cwd.
                let Some(path) =
                    source_path(url).and_then(|path| workspace_source(&self.root, base, &path))
                else {
                    return;
                };
                path_to_file_uri(&path)
            } else {
                url.to_owned()
            };
            if let std::collections::btree_map::Entry::Vacant(slot) = self.scripts.entry(key)
                && let Some(script) = Script::parse(&self.root, base, value)
            {
                slot.insert(script);
            }
        };
        if let Some(url) = map["file"].as_str() {
            insert(url, map);
        } else if let Some(entries) = map.as_object() {
            for (url, entry) in entries {
                insert(url, entry)
            }
        }
    }

    pub(super) fn node_breakpoint(&self, file: &Path, at: Position) -> Option<(String, Position)> {
        let file = workspace_source(&self.root, &self.root, file)?;
        match self.generated(&file, at) {
            Some((url, pos)) => Some((url.to_owned(), pos)),
            None => Some((path_to_file_uri(&file), at)),
        }
    }

    pub fn original(&self, url: &str, at: Position) -> Option<(PathBuf, Position)> {
        let file = source_path(url)?;
        let canonical = if self.root.to_str().is_some_and(windows_absolute)
            && file.to_str().is_some_and(windows_absolute)
        {
            Some(path_to_file_uri(&workspace_source(
                &self.root, &self.root, &file,
            )?))
        } else {
            None
        };
        let name = file.to_str()?.replace('\\', "/");
        let script = self
            .scripts
            .get(url)
            .or_else(|| canonical.as_ref().and_then(|key| self.scripts.get(key)))
            .or_else(|| self.scripts.get(&name))
            .or_else(|| {
                let url = name.as_str();
                let mut candidates = self.scripts.iter().filter(|(name, _)| {
                    let suffix = name.rsplit('|').next().unwrap_or(name);
                    url == suffix || url.strip_suffix(suffix).is_some_and(|p| p.ends_with('/'))
                });
                let first = candidates.next()?.1;
                candidates.next().is_none().then_some(first)
            })?;
        let (source, pos) = script
            .forward
            .range((at.0, 0)..=at)
            .next_back()?
            .1
            .as_ref()?;
        Some((script.sources[*source].clone(), *pos))
    }

    pub fn generated(&self, file: &Path, at: Position) -> Option<(&str, Position)> {
        let alias = if !self.scripts.is_empty() && file.to_str().is_some_and(windows_absolute) {
            workspace_source(&self.root, &self.root, file)
        } else {
            None
        };
        let file = alias.as_deref().unwrap_or(file);
        self.scripts.iter().find_map(|(url, script)| {
            let index = script.sources.iter().position(|s| s == file)?;
            let range = (index, (at.0, 0))..=(index, at);
            let entry = script.reverse.range(range).next_back().or_else(|| {
                script
                    .reverse
                    .range((index, at)..=(index, (at.0, u32::MAX)))
                    .next()
            })?;
            Some((url.as_str(), *entry.1))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn node_frames_preserve_the_windows_workspace_and_reject_escapes() {
        let root = Path::new(r"\\?\C:\Cloud App #1");
        let file = root.join("CloudProgram/cloudfunctions/hello/index.js");
        for source in [
            "file:///c:/Cloud%20App%20%231/CloudProgram/cloudfunctions/hello/index.js",
            r"C:\Cloud App #1\CloudProgram\cloudfunctions\hello\index.js",
            r"\\?\C:\Cloud App #1\CloudProgram\cloudfunctions\hello\index.js",
            "CloudProgram/cloudfunctions/hello/index.js",
        ] {
            assert_eq!(
                frame_path(Some(root), source).as_deref(),
                Some(file.as_path())
            );
        }
        for bad in [
            "file:///D:/Cloud%20App%20%231/index.js",
            "file:///C:/Cloud%20App%20%2310/index.js",
            "file:///C:/Cloud%20App%20%231/%2e%2e/index.js",
            "file:///C:/Cloud%20App%20%231/hello%2Findex.js",
            "../index.js",
        ] {
            assert_eq!(frame_path(Some(root), bad), None, "{bad}");
        }
        let share = Path::new(r"\\?\UNC\server\share\cloud");
        assert_eq!(
            frame_path(Some(share), "file://server/share/cloud/index.js"),
            Some(share.join("index.js"))
        );
    }

    #[test]
    fn node_source_maps_resolve_windows_file_uris_against_the_editor_root() {
        let mut maps = Maps {
            root: r"\\?\C:\Cloud App".into(),
            ..Default::default()
        };
        maps.add(&json!({"version":3, "file":"out.js", "sourceRoot":"file:///C:/Cloud%20App/src", "sources":["index.ts"], "mappings":"AAAA"}));
        let source = maps.root.join("src/index.ts");
        assert_eq!(
            maps.original("file:///C:/Cloud%20App/out.js", (0, 0)),
            Some((source.clone(), (0, 0)))
        );
        assert_eq!(maps.generated(&source, (0, 0)), Some(("out.js", (0, 0))));
        assert_eq!(maps.original("file:///D:/outside/out.js", (0, 0)), None);
        let editor = Path::new(r"c:\Cloud App\src\index.ts");
        assert_eq!(maps.generated(editor, (0, 0)), Some(("out.js", (0, 0))));
    }

    #[test]
    fn node_breakpoints_use_encoded_uris_and_resolve_relative_maps_per_directory() {
        let root = Path::new(r"\\?\C:\Cloud App #1");
        let dir = root.join("functions/hello");
        let mut maps = Maps {
            root: root.into(),
            ..Default::default()
        };
        assert_eq!(
            maps.node_breakpoint(&dir.join("helper #1.js"), (1, 0)),
            Some((
                "file:///C:/Cloud%20App%20%231/functions/hello/helper%20%231.js".into(),
                (1, 0)
            ))
        );
        assert!(
            maps.node_breakpoint(Path::new(r"D:\other\index.js"), (0, 0))
                .is_none()
        );
        let uri = "file:///C:/Cloud%20App%20%231/functions/hello/out.js";
        let source = dir.join("src/index.ts");
        for key in ["out.js", uri] {
            maps.scripts.clear();
            maps.add_at(&json!({"version":3, "file":key, "sourceRoot":"src", "sources":["index.ts"], "mappings":";AAAA"}), Some(&dir));
            assert_eq!(
                maps.node_breakpoint(&source, (0, 0)),
                Some((uri.into(), (1, 0)))
            );
            assert_eq!(maps.original(uri, (1, 0)), Some((source.clone(), (0, 0))));
            assert_eq!(maps.original("file:///D:/other/out.js", (1, 0)), None);
        }
    }

    #[test]
    fn hvigor_reverse_columns_unmapped_and_negative_deltas() {
        let mut maps = Maps {
            root: "/app".into(),
            ..Default::default()
        };
        let url = "entry|entry|1.0|src/pages/Index.ts";
        maps.add(&json!({(url):{"version":3,"sources":["entry/src/pages/Index.ets"],"mappings":";IAEG,IAAF,E;AACD"}}));
        let file = PathBuf::from("/app/entry/src/pages/Index.ets");
        assert_eq!(maps.original(url, (1, 6)), Some((file.clone(), (2, 3))));
        assert_eq!(maps.generated(&file, (2, 3)), Some((url, (1, 4))));
        assert_eq!(
            maps.original("/js/src/pages/Index.ts", (1, 9)),
            Some((file.clone(), (2, 1)))
        );
        assert_eq!(maps.original(url, (1, 11)), None);
        assert_eq!(maps.original(url, (2, 0)), Some((file, (3, 0))));
        assert_eq!(maps.original("Index.ts", (1, 6)), None);
    }

    #[test]
    fn flat_abc_and_malformed_mappings() {
        let mut maps = Maps::default();
        for bad in ["!", "g", "AAAAAA", "ACAA", "D", "ggggggggggg"] {
            maps.add(&json!({"version":3,"file":"bad.js","sources":["demo.ets"],"mappings":bad}));
            assert!(maps.scripts.is_empty());
        }
        maps.add(&json!({"version":3,"file":"app.abc","sources":["demo.ets"],"mappings":"AAAC"}));
        assert_eq!(
            maps.original("app.abc", (0, 0)),
            Some(("demo.ets".into(), (0, 1)))
        );
    }
}
