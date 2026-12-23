//! Shared project traversal helpers for CodeScanner and WhiteScan.
use crate::manager::LspManager;
use serde_json::Value;
use std::{
    fs,
    path::{Component, Path, PathBuf},
};

#[derive(Clone, Debug)]
pub(crate) struct Module {
    pub name: String,
    pub root: PathBuf,
    pub kind: Option<String>,
}

pub(crate) fn read_source(manager: &LspManager, path: &Path) -> Option<String> {
    {
        let docs = manager.docs.read().unwrap_or_else(|e| e.into_inner());
        if let Some(doc) = docs.get(path) {
            return Some(doc.content.clone());
        }
    }
    fs::read_to_string(path).ok()
}

pub(crate) fn read_json5(path: &Path) -> Option<Value> {
    let text = fs::read_to_string(path).ok()?;
    json5::from_str(&text).ok()
}

fn safe_relative(path: &Path) -> Option<PathBuf> {
    let mut clean = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::Normal(part) => clean.push(part),
            Component::RootDir | Component::Prefix(_) | Component::ParentDir => return None,
        }
    }
    (!clean.as_os_str().is_empty()).then_some(clean)
}

pub(crate) fn module_profile(module_root: &Path) -> Option<(PathBuf, String, Value)> {
    for relative in ["src/main/module.json5", "module.json5"] {
        let path = module_root.join(relative);
        if !path.is_file() {
            continue;
        }
        let Some(text) = fs::read_to_string(&path).ok() else {
            continue;
        };
        let Some(value) = json5::from_str(&text).ok() else {
            continue;
        };
        return Some((path, text, value));
    }
    None
}

pub(crate) fn discover_modules(root: &Path) -> Vec<Module> {
    let mut modules = Vec::new();
    if let Some(value) = read_json5(&root.join("build-profile.json5"))
        && let Some(items) = value["modules"].as_array()
    {
        for item in items {
            let fallback = item["name"].as_str().unwrap_or_default();
            let src = item["srcPath"].as_str().unwrap_or(fallback);
            let Some(relative) = safe_relative(Path::new(src.trim_start_matches("./"))) else {
                continue;
            };
            let module_root = root.join(&relative);
            if !module_root.is_dir() {
                continue;
            }
            let profile = module_profile(&module_root).map(|(_, _, value)| value);
            let name = item["name"]
                .as_str()
                .or_else(|| profile.as_ref().and_then(|v| v["module"]["name"].as_str()))
                .map(str::to_owned)
                .unwrap_or_else(|| {
                    relative
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned()
                });
            let kind = profile
                .as_ref()
                .and_then(|v| v["module"]["type"].as_str())
                .map(str::to_owned);
            if !modules.iter().any(|module: &Module| module.name == name) {
                modules.push(Module {
                    name,
                    root: module_root,
                    kind,
                });
            }
        }
    }
    if modules.is_empty() {
        let mut directories = Vec::new();
        if let Ok(entries) = fs::read_dir(root) {
            for entry in entries.flatten() {
                if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                    directories.push(entry.path());
                }
            }
        }
        directories.sort();
        for directory in directories {
            let Some(name) = directory.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            if default_ignored_dir(name) {
                continue;
            }
            let has_profile = module_profile(&directory).is_some();
            let has_oh_package = directory.join("oh-package.json5").is_file();
            if !has_profile && !(has_oh_package && directory.join("src/main").is_dir()) {
                continue;
            }
            let profile = module_profile(&directory).map(|(_, _, value)| value);
            let module_name = profile
                .as_ref()
                .and_then(|v| v["module"]["name"].as_str())
                .filter(|name| !name.is_empty())
                .unwrap_or(name)
                .to_owned();
            let kind = profile
                .as_ref()
                .and_then(|v| v["module"]["type"].as_str())
                .map(str::to_owned);
            modules.push(Module {
                name: module_name,
                root: directory.clone(),
                kind,
            });
        }
        if modules.is_empty() && module_profile(root).is_some() {
            let profile = module_profile(root).map(|(_, _, value)| value);
            let name = profile
                .as_ref()
                .and_then(|v| v["module"]["name"].as_str())
                .filter(|name| !name.is_empty())
                .map(str::to_owned)
                .or_else(|| {
                    root.file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                })
                .unwrap_or_else(|| "entry".into());
            let kind = profile
                .as_ref()
                .and_then(|v| v["module"]["type"].as_str())
                .map(str::to_owned);
            modules.push(Module {
                name,
                root: root.to_path_buf(),
                kind,
            });
        }
    }
    modules.sort_by(|a, b| a.name.cmp(&b.name));
    modules
}

pub(crate) fn default_ignored_dir(name: &str) -> bool {
    matches!(
        name,
        "build"
            | "oh_modules"
            | "node_modules"
            | ".git"
            | ".hvigor"
            | ".preview"
            | ".cxx"
            | ".idea"
            | "dist"
            | "target"
            | ".cache"
            | ".opendeveco"
    )
}

pub(crate) fn relative_text(relative: &Path) -> String {
    relative
        .components()
        .filter_map(|component| match component {
            Component::Normal(part) => Some(part.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("/")
}

pub(crate) struct Lines<'a> {
    source: &'a str,
    starts: Vec<usize>,
}

impl<'a> Lines<'a> {
    pub(crate) fn new(source: &'a str) -> Self {
        Self {
            source,
            starts: std::iter::once(0)
                .chain(source.match_indices('\n').map(|(index, _)| index + 1))
                .collect(),
        }
    }

    pub(crate) fn position(&self, byte_offset: usize) -> (usize, usize) {
        let offset = byte_offset.min(self.source.len());
        let line_index = match self.starts.binary_search(&offset) {
            Ok(index) => index,
            Err(index) => index.saturating_sub(1),
        };
        let line_start = self.starts.get(line_index).copied().unwrap_or(0);
        let column = self.source[line_start..offset].chars().count() + 1;
        (line_index + 1, column)
    }

    pub(crate) fn line_text(&self, line: usize) -> &str {
        let index = line.saturating_sub(1);
        let start = self.starts.get(index).copied().unwrap_or(self.source.len());
        let end = self
            .starts
            .get(index + 1)
            .map(|next| next.saturating_sub(1))
            .unwrap_or(self.source.len());
        self.source
            .get(start..end)
            .unwrap_or("")
            .trim_end_matches('\r')
    }

    pub(crate) fn snippet(&self, line: usize) -> String {
        let text = self.line_text(line).trim();
        if text.chars().count() > 200 {
            let mut short: String = text.chars().take(200).collect();
            short.push('…');
            short
        } else {
            text.to_owned()
        }
    }

    pub(crate) fn find_line(&self, needle: &str) -> usize {
        self.source
            .lines()
            .position(|line| line.contains(needle))
            .map_or(1, |index| index + 1)
    }
}

pub(crate) fn module_build_profile(module_root: &Path) -> Option<Value> {
    read_json5(&module_root.join("build-profile.json5"))
}

pub(crate) fn module_rule_files(module_root: &Path, mode: &str) -> Vec<String> {
    let mut files = Vec::new();
    if let Some(profile) = module_build_profile(module_root) {
        let variant = profile["buildOptionSet"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|item| item["name"].as_str() == Some(mode));
        for source in [
            variant.map(|item| &item["arkOptions"]["obfuscation"]["ruleOptions"]["files"]),
            Some(&profile["buildOption"]["arkOptions"]["obfuscation"]["ruleOptions"]["files"]),
        ]
        .into_iter()
        .flatten()
        {
            for item in source.as_array().into_iter().flatten() {
                if let Some(path) = item.as_str()
                    && !path.trim().is_empty()
                    && !files.iter().any(|existing| existing == path)
                {
                    files.push(path.to_owned());
                }
            }
        }
    }
    if files.is_empty() {
        files.push("./obfuscation-rules.txt".into());
    }
    files
}
