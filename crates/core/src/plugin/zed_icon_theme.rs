//! Zed Icon Theme v0.2.0 parser, safe relative path validator, and
//! precedence-ordered directory, chevron, stem, and multi-dot suffix lookup.
use super::super::ThemeAppearance;
use super::theme::parse_appearance;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

/// Collapsed and expanded icon paths for directory or chevron entries.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DirectoryIconSet {
    pub collapsed: Option<String>,
    pub expanded: Option<String>,
}

/// File icon descriptor inside Zed Icon Theme `file_icons`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FileIconEntry {
    pub path: String,
}

/// Normalized Zed Icon Theme variant with validated asset references and bytes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct IconTheme {
    pub id: String,
    pub plugin_id: String,
    pub family: String,
    pub name: String,
    pub appearance: Option<ThemeAppearance>,
    pub directory_icons: DirectoryIconSet,
    pub named_directory_icons: BTreeMap<String, DirectoryIconSet>,
    pub chevron_icons: DirectoryIconSet,
    pub file_stems: BTreeMap<String, String>,
    pub file_suffixes: BTreeMap<String, String>,
    pub file_icons: BTreeMap<String, FileIconEntry>,
    #[serde(skip)]
    pub assets: BTreeMap<String, Arc<[u8]>>,
}

impl IconTheme {
    /// Distinct package-relative asset paths referenced by this icon theme.
    pub fn referenced_paths(&self) -> Vec<String> {
        let mut refs = BTreeSet::new();
        for set in std::iter::once(&self.directory_icons)
            .chain(std::iter::once(&self.chevron_icons))
            .chain(self.named_directory_icons.values())
        {
            if let Some(path) = &set.collapsed {
                refs.insert(path.clone());
            }
            if let Some(path) = &set.expanded {
                refs.insert(path.clone());
            }
        }
        for entry in self.file_icons.values() {
            if !entry.path.is_empty() {
                refs.insert(entry.path.clone());
            }
        }
        refs.into_iter().collect()
    }

    /// Borrow bundled icon asset bytes for a normalized relative path.
    pub fn asset(&self, rel_path: &str) -> Option<&[u8]> {
        self.assets.get(rel_path).map(Arc::as_ref)
    }

    fn has_asset(&self, rel_path: &str) -> bool {
        !rel_path.is_empty() && self.assets.contains_key(rel_path)
    }

    fn pick_dir_path<'a>(&'a self, set: &'a DirectoryIconSet, open: bool) -> Option<&'a str> {
        let primary = if open {
            set.expanded.as_deref()
        } else {
            set.collapsed.as_deref()
        };
        primary.filter(|path| self.has_asset(path))
    }

    fn lookup_named_dir(&self, name: &str) -> Option<&DirectoryIconSet> {
        self.named_directory_icons.get(name).or_else(|| {
            self.named_directory_icons
                .iter()
                .find(|(key, _)| key.eq_ignore_ascii_case(name))
                .map(|(_, set)| set)
        })
    }

    /// Resolve a directory icon following Zed precedence:
    /// `named_directory_icons` (exact, then case-insensitive) > `directory_icons`.
    pub fn resolve_directory(&self, dir_name: &str, open: bool) -> Option<&str> {
        let name = dir_name.rsplit(['/', '\\']).next().unwrap_or(dir_name);
        if let Some(named) = self.lookup_named_dir(name) {
            if let Some(path) = self.pick_dir_path(named, open) {
                return Some(path);
            }
            if let Some(path) = self.pick_dir_path(&self.directory_icons, open) {
                return Some(path);
            }
            return self.pick_dir_path(named, !open);
        }
        self.pick_dir_path(&self.directory_icons, open)
            .or_else(|| self.pick_dir_path(&self.directory_icons, !open))
    }

    /// Resolve optional collapsed/expanded tree chevron icon path.
    pub fn resolve_chevron(&self, open: bool) -> Option<&str> {
        let candidate = if open {
            self.chevron_icons.expanded.as_deref()
        } else {
            self.chevron_icons.collapsed.as_deref()
        };
        candidate.filter(|path| self.has_asset(path))
    }

    fn lookup_icon_key(&self, key: &str) -> Option<&str> {
        self.file_icons
            .get(key)
            .map(|entry| entry.path.as_str())
            .filter(|path| self.has_asset(path))
    }

    fn lookup_stem_key(&self, candidate: &str) -> Option<&str> {
        if let Some(key) = self.file_stems.get(candidate)
            && let Some(path) = self.lookup_icon_key(key)
        {
            return Some(path);
        }
        for (stem, key) in &self.file_stems {
            if stem.eq_ignore_ascii_case(candidate)
                && let Some(path) = self.lookup_icon_key(key)
            {
                return Some(path);
            }
        }
        None
    }

    fn lookup_suffix_key(&self, suffix: &str) -> Option<&str> {
        if let Some(key) = self.file_suffixes.get(suffix)
            && let Some(path) = self.lookup_icon_key(key)
        {
            return Some(path);
        }
        for (candidate, key) in &self.file_suffixes {
            if candidate.eq_ignore_ascii_case(suffix)
                && let Some(path) = self.lookup_icon_key(key)
            {
                return Some(path);
            }
        }
        None
    }

    /// Resolve a file icon following Zed precedence:
    /// exact filename / stem in `file_stems` > longest multi-dot suffix in
    /// `file_suffixes` > `file_icons["default"]`.
    pub fn resolve_file(&self, path_or_name: &str) -> Option<&str> {
        let file_name = path_or_name
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(path_or_name);
        if file_name.is_empty() {
            return None;
        }
        if let Some(path) = self.lookup_stem_key(file_name) {
            return Some(path);
        }
        if !file_name.starts_with('.')
            && let Some(stem) = Path::new(file_name).file_stem().and_then(|s| s.to_str())
            && stem != file_name
            && let Some(path) = self.lookup_stem_key(stem)
        {
            return Some(path);
        }
        for (idx, _) in file_name.match_indices('.') {
            let suffix = &file_name[idx + 1..];
            if !suffix.is_empty()
                && let Some(path) = self.lookup_suffix_key(suffix)
            {
                return Some(path);
            }
        }
        self.lookup_icon_key("default")
    }
}

/// Normalize and validate a package-relative icon asset path.
/// Rejects traversal (`..`), drive prefixes, backslashes, and non-icon extensions.
pub fn normalize_icon_rel_path(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    let stripped = trimmed.strip_prefix("./").unwrap_or(trimmed);
    if stripped.is_empty()
        || stripped.contains(['\\', ':', '\0'])
        || stripped
            .split('/')
            .any(|seg| seg.is_empty() || seg == "." || seg == "..")
    {
        return Err(format!("Invalid package path {raw}"));
    }
    let ext = Path::new(stripped)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default();
    if !matches!(
        ext.to_ascii_lowercase().as_str(),
        "svg" | "png" | "webp" | "ico"
    ) {
        return Err(format!("Unsupported icon asset path {raw}"));
    }
    Ok(stripped.to_owned())
}

fn parse_optional_asset_field(
    map: &Map<String, Value>,
    key: &str,
    source: &str,
) -> Result<Option<String>, String> {
    match map.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(raw)) => {
            if raw.trim().is_empty() {
                Ok(None)
            } else {
                normalize_icon_rel_path(raw).map(Some)
            }
        }
        Some(_) => Err(format!("{source}: expected string path for `{key}`")),
    }
}

fn parse_dir_icon_set(
    value: Option<&Value>,
    section: &str,
    source: &str,
) -> Result<DirectoryIconSet, String> {
    let Some(value) = value else {
        return Ok(DirectoryIconSet::default());
    };
    if value.is_null() {
        return Ok(DirectoryIconSet::default());
    }
    let obj = value
        .as_object()
        .ok_or_else(|| format!("{source}: expected object for `{section}`"))?;
    Ok(DirectoryIconSet {
        collapsed: parse_optional_asset_field(obj, "collapsed", source)?,
        expanded: parse_optional_asset_field(obj, "expanded", source)?,
    })
}

fn parse_named_dir_icons(
    value: Option<&Value>,
    source: &str,
) -> Result<BTreeMap<String, DirectoryIconSet>, String> {
    let Some(value) = value else {
        return Ok(BTreeMap::new());
    };
    if value.is_null() {
        return Ok(BTreeMap::new());
    }
    let obj = value
        .as_object()
        .ok_or_else(|| format!("{source}: expected object for `named_directory_icons`"))?;
    let mut out = BTreeMap::new();
    for (dir_name, entry) in obj {
        if dir_name.trim().is_empty() {
            continue;
        }
        out.insert(
            dir_name.clone(),
            parse_dir_icon_set(Some(entry), dir_name, source)?,
        );
    }
    Ok(out)
}

fn parse_string_map(
    value: Option<&Value>,
    section: &str,
    source: &str,
) -> Result<BTreeMap<String, String>, String> {
    let Some(value) = value else {
        return Ok(BTreeMap::new());
    };
    if value.is_null() {
        return Ok(BTreeMap::new());
    }
    let obj = value
        .as_object()
        .ok_or_else(|| format!("{source}: expected object for `{section}`"))?;
    let mut out = BTreeMap::new();
    for (k, v) in obj {
        if let Some(target) = v.as_str() {
            if !k.trim().is_empty() && !target.trim().is_empty() {
                out.insert(k.clone(), target.trim().to_owned());
            }
        } else if !v.is_null() {
            return Err(format!(
                "{source}: expected string mapping in `{section}.{k}`"
            ));
        }
    }
    Ok(out)
}

fn parse_file_icons(
    value: Option<&Value>,
    source: &str,
) -> Result<BTreeMap<String, FileIconEntry>, String> {
    let Some(value) = value else {
        return Ok(BTreeMap::new());
    };
    if value.is_null() {
        return Ok(BTreeMap::new());
    }
    let obj = value
        .as_object()
        .ok_or_else(|| format!("{source}: expected object for `file_icons`"))?;
    let mut out = BTreeMap::new();
    for (key, entry) in obj {
        let Some(entry_obj) = entry.as_object() else {
            if entry.is_null() {
                continue;
            }
            return Err(format!("{source}: expected object for `file_icons.{key}`"));
        };
        if let Some(path) = parse_optional_asset_field(entry_obj, "path", source)? {
            out.insert(key.clone(), FileIconEntry { path });
        }
    }
    Ok(out)
}

fn parse_single_icon_theme(
    plugin_id: &str,
    family: &str,
    fallback_name: &str,
    obj: &Map<String, Value>,
    source: &str,
    make_id: &mut impl FnMut(&str) -> String,
) -> Result<IconTheme, String> {
    let name = obj
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback_name)
        .to_owned();
    let appearance = parse_appearance(obj.get("appearance").and_then(Value::as_str), source)?;
    Ok(IconTheme {
        id: make_id(&name),
        plugin_id: plugin_id.to_owned(),
        family: family.to_owned(),
        name,
        appearance,
        directory_icons: parse_dir_icon_set(obj.get("directory_icons"), "directory_icons", source)?,
        named_directory_icons: parse_named_dir_icons(obj.get("named_directory_icons"), source)?,
        chevron_icons: parse_dir_icon_set(obj.get("chevron_icons"), "chevron_icons", source)?,
        file_stems: parse_string_map(obj.get("file_stems"), "file_stems", source)?,
        file_suffixes: parse_string_map(obj.get("file_suffixes"), "file_suffixes", source)?,
        file_icons: parse_file_icons(obj.get("file_icons"), source)?,
        assets: BTreeMap::new(),
    })
}

/// Parse an unmodified Zed Icon Theme v0.2.0 JSON object (family or single entry)
/// into normalized `IconTheme` descriptors with validated relative asset paths.
pub fn parse_zed_icon_theme_family(
    plugin_id: &str,
    source: &str,
    root: &Map<String, Value>,
    mut make_id: impl FnMut(&str) -> String,
) -> Result<Vec<IconTheme>, String> {
    let stem = Path::new(source)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("icon-theme");
    let family = root
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(stem)
        .to_owned();

    if let Some(themes_val) = root.get("themes") {
        let items = themes_val
            .as_array()
            .ok_or_else(|| format!("{source}: expected `themes` array"))?;
        let mut out = Vec::with_capacity(items.len());
        for item in items {
            let obj = item
                .as_object()
                .ok_or_else(|| format!("{source}: expected object inside `themes`"))?;
            out.push(parse_single_icon_theme(
                plugin_id,
                &family,
                &family,
                obj,
                source,
                &mut make_id,
            )?);
        }
        return Ok(out);
    }

    Ok(vec![parse_single_icon_theme(
        plugin_id,
        &family,
        &family,
        root,
        source,
        &mut make_id,
    )?])
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn dummy_assets(paths: &[&str]) -> BTreeMap<String, Arc<[u8]>> {
        paths
            .iter()
            .map(|p| ((*p).to_owned(), Arc::<[u8]>::from(&b"<svg/>"[..])))
            .collect()
    }

    #[test]
    fn parses_zed_icon_theme_v0_2_and_resolves_precedence() {
        let doc = json!({
            "$schema": "https://zed.dev/schema/icon_themes/v0.2.0.json",
            "name": "Catppuccin Icons",
            "author": "Catppuccin",
            "themes": [
                {
                    "name": "Catppuccin Mocha",
                    "appearance": "dark",
                    "directory_icons": {
                        "collapsed": "./icons/folder.svg",
                        "expanded": "./icons/folder-open.svg"
                    },
                    "named_directory_icons": {
                        "src": {
                            "collapsed": "./icons/folder-src.svg",
                            "expanded": "./icons/folder-src-open.svg"
                        }
                    },
                    "chevron_icons": {
                        "collapsed": "./icons/chevron-right.svg",
                        "expanded": "./icons/chevron-down.svg"
                    },
                    "file_stems": {
                        "Cargo.toml": "cargo",
                        "Dockerfile": "docker",
                        ".gitignore": "git"
                    },
                    "file_suffixes": {
                        "d.ts": "ts_def",
                        "ts": "ts",
                        "test.ets": "arkts_test",
                        "ets": "arkts"
                    },
                    "file_icons": {
                        "default": { "path": "./icons/default.svg" },
                        "cargo": { "path": "./icons/cargo.svg" },
                        "docker": { "path": "./icons/docker.svg" },
                        "git": { "path": "./icons/git.svg" },
                        "ts_def": { "path": "./icons/dts.svg" },
                        "ts": { "path": "./icons/ts.svg" },
                        "arkts_test": { "path": "./icons/arkts-test.svg" },
                        "arkts": { "path": "./icons/arkts.svg" }
                    }
                }
            ]
        });

        let mut themes = parse_zed_icon_theme_family(
            "catppuccin",
            "icon_themes/catppuccin.json",
            doc.as_object().unwrap(),
            |name| format!("catppuccin.{}", name.to_ascii_lowercase().replace(' ', "-")),
        )
        .unwrap();
        assert_eq!(themes.len(), 1);
        let mut theme = themes.pop().unwrap();
        assert_eq!(theme.appearance, Some(ThemeAppearance::Dark));
        let refs = theme.referenced_paths();
        assert_eq!(refs.len(), 14);
        theme.assets = dummy_assets(&refs.iter().map(String::as_str).collect::<Vec<_>>());

        // Directories: named_directory_icons (case-insensitive) > directory_icons
        assert_eq!(
            theme.resolve_directory("src", false),
            Some("icons/folder-src.svg")
        );
        assert_eq!(
            theme.resolve_directory("SRC", true),
            Some("icons/folder-src-open.svg")
        );
        assert_eq!(
            theme.resolve_directory("utils", false),
            Some("icons/folder.svg")
        );
        assert_eq!(
            theme.resolve_directory("utils", true),
            Some("icons/folder-open.svg")
        );
        assert_eq!(
            theme.resolve_chevron(false),
            Some("icons/chevron-right.svg")
        );
        assert_eq!(theme.resolve_chevron(true), Some("icons/chevron-down.svg"));

        // Files: file_stems > longest multi-dot file_suffixes > default
        assert_eq!(theme.resolve_file("Cargo.toml"), Some("icons/cargo.svg"));
        assert_eq!(theme.resolve_file("Dockerfile"), Some("icons/docker.svg"));
        assert_eq!(theme.resolve_file(".gitignore"), Some("icons/git.svg"));
        assert_eq!(theme.resolve_file("types.d.ts"), Some("icons/dts.svg"));
        assert_eq!(theme.resolve_file("index.ts"), Some("icons/ts.svg"));
        assert_eq!(
            theme.resolve_file("feature.test.ets"),
            Some("icons/arkts-test.svg")
        );
        assert_eq!(theme.resolve_file("main.ets"), Some("icons/arkts.svg"));
        assert_eq!(theme.resolve_file("notes.xyz"), Some("icons/default.svg"));
    }

    #[test]
    fn rejects_traversal_and_unsafe_icon_paths() {
        for bad in [
            "../secret.svg",
            "icons/../../evil.svg",
            "/etc/passwd.svg",
            r"icons\win.svg",
            "icons/bad.html",
            "https://evil.example/icon.svg",
        ] {
            let doc = json!({
                "name": "Bad",
                "themes": [{
                    "name": "Bad",
                    "appearance": "dark",
                    "file_icons": { "default": { "path": bad } }
                }]
            });
            assert!(
                parse_zed_icon_theme_family(
                    "bad",
                    "icon_themes/bad.json",
                    doc.as_object().unwrap(),
                    |n| n.to_owned()
                )
                .is_err(),
                "expected rejection for `{bad}`"
            );
        }
    }
}
