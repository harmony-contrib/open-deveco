//! Resolve and reverse-map the same import paths. A package manifest or a
//! path alias is only a lookup rule; it cannot grant access to other files.
use super::Snapshot;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Component, Path, PathBuf},
};

const EXTENSIONS: [&str; 4] = [".d.ets", ".d.ts", ".ets", ".ts"];

fn strip(name: &str) -> &str {
    EXTENSIONS
        .iter()
        .find_map(|ext| name.strip_suffix(ext))
        .unwrap_or(name)
}

fn normal(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir if out.file_name().is_some() => {
                out.pop();
            }
            _ => out.push(part),
        }
    }
    out
}

fn key(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn substitute(pattern: &str, matched: &str, target: &str) -> Option<String> {
    if let Some((start, end)) = pattern.split_once('*') {
        let infix = matched.strip_prefix(start)?.strip_suffix(end)?;
        return Some(target.replace('*', infix));
    }
    (pattern == matched).then(|| target.to_owned())
}

#[derive(Default)]
struct Rules {
    // Alias patterns are relative to their containing configuration, not
    // the module from which a completion happens to have been requested.
    aliases: Vec<(String, String)>,
    local: BTreeMap<String, PathBuf>,
    installed: BTreeMap<String, PathBuf>,
    entry: Vec<PathBuf>,
}

#[derive(Default)]
pub(super) struct Paths {
    sdk: BTreeMap<String, PathBuf>,
    declarations: BTreeSet<PathBuf>,
    scopes: BTreeMap<PathBuf, Rules>,
}

impl Paths {
    pub(super) fn sdk_module(&mut self, file: &Path) {
        self.declarations.insert(file.into());
        let name = strip(
            file.file_name()
                .unwrap_or_default()
                .to_str()
                .unwrap_or_default(),
        );
        if !name.is_empty() {
            self.sdk
                .entry(name.to_owned())
                .or_insert_with(|| file.into());
        }
    }
    pub(super) fn is_sdk(&self, file: &Path) -> bool {
        self.declarations.contains(file)
    }
    pub(super) fn config(&mut self, file: &Path, content: &str) {
        let Some(dir) = file.parent() else { return };
        let Ok(config) = json5::from_str::<Value>(content.trim_start_matches('\u{feff}')) else {
            return;
        };
        let scope = self.scopes.entry(dir.into()).or_default();
        if file.ends_with("oh-package.json5") || file.ends_with("oh-package.json") {
            for section in [
                "dependencies",
                "devDependencies",
                "dynamicDependencies",
                "peerDependencies",
                "overrides",
            ] {
                if let Some(deps) = config[section].as_object() {
                    for (name, value) in deps {
                        if let Some(rel) = value.as_str().and_then(|s| s.strip_prefix("file:")) {
                            scope
                                .local
                                .insert(name.to_owned(), normal(&dir.join(rel.trim())));
                        }
                    }
                }
            }
            for field in ["types", "typings", "main", "module"] {
                if let Some(rel) = config[field].as_str() {
                    let path = normal(&dir.join(rel));
                    if path.starts_with(dir) {
                        scope.entry.push(path);
                    }
                }
            }
        } else {
            // Build profiles allow arkOptions at project, buildOption or
            // buildOptionSet level. TypeScript anchors paths at baseUrl.
            for options in [
                &config["compilerOptions"],
                &config["arkOptions"],
                &config["buildOption"]["arkOptions"],
            ]
            .into_iter()
            .chain(
                config["buildOptionSet"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|item| &item["arkOptions"]),
            ) {
                let Some(paths) = options["paths"].as_object() else {
                    continue;
                };
                let base = dir.join(options["baseUrl"].as_str().unwrap_or(""));
                for (alias, values) in paths {
                    for target in values
                        .as_array()
                        .into_iter()
                        .flatten()
                        .chain(std::iter::once(values))
                        .filter_map(Value::as_str)
                    {
                        scope
                            .aliases
                            .push((alias.to_owned(), key(&normal(&base.join(target)))));
                    }
                }
            }
            scope
                .aliases
                .sort_by_key(|(name, _)| (name.contains('*'), std::cmp::Reverse(name.len())));
        }
    }

    /// A workspace may contain multiple versions in .ohpm. Use the direct
    /// package link to select one without traversing the link or reading
    /// outside the already discovered set of files.
    pub(super) fn installed_link(&mut self, root: &Path, file: &Path) {
        let Some(parent) = file.parent() else { return };
        let modules = if parent.ends_with("oh_modules") {
            parent
        } else if let Some(grandparent) = parent.parent()
            && grandparent.ends_with("oh_modules")
            && parent
                .file_name()
                .and_then(|v| v.to_str())
                .is_some_and(|v| v.starts_with('@'))
        {
            grandparent
        } else {
            return;
        };
        let Some(scope) = modules.parent() else {
            return;
        };
        let Ok(link) = std::fs::read_link(file) else {
            return;
        };
        let target = normal(&parent.join(link));
        if !target.starts_with(root) || target.components().any(|p| p == Component::ParentDir) {
            return;
        }
        let Ok(name) = file.strip_prefix(modules) else {
            return;
        };
        self.scopes
            .entry(scope.to_owned())
            .or_default()
            .installed
            .insert(key(name), target);
    }

    /// Recognise scoped packages and OHPM store layouts without following
    /// symlinks out of the workspace. Prefer installed direct entries.
    pub(super) fn dependency(&mut self, file: &Path) {
        let Some(modules) = file.ancestors().find(|p| p.ends_with("oh_modules")) else {
            return;
        };
        let Some(mut scope) = modules.parent() else {
            return;
        };
        let mut parts = file.strip_prefix(modules).unwrap().iter();
        let Some(first) = parts.next().and_then(|v| v.to_str()) else {
            return;
        };
        if first.starts_with('.') {
            return;
        }
        let name = if first.starts_with('@') {
            let Some(next) = parts.next().and_then(|v| v.to_str()) else {
                return;
            };
            format!("{first}/{next}")
        } else {
            first.into()
        };
        let indirect = scope.parent().is_some_and(|p| p.ends_with(".ohpm"));
        if indirect {
            let Some(parent) = modules.ancestors().nth(4) else {
                return;
            };
            scope = parent;
        }
        let installed = &mut self.scopes.entry(scope.into()).or_default().installed;
        let path = modules.join(&name);
        if indirect {
            installed.entry(name).or_insert(path);
        } else {
            installed.insert(name, path);
        }
    }
}

impl Snapshot {
    fn probe(&self, path: &Path) -> Option<PathBuf> {
        if self.file(path).is_some() {
            return Some(path.into());
        }
        for ext in [".ets", ".d.ets", ".ts", ".d.ts"] {
            let mut s = path.as_os_str().to_owned();
            s.push(ext);
            if self.file(s.as_ref()).is_some() {
                return Some(s.into());
            }
        }
        for entry in [
            "Index.ets",
            "index.ets",
            "Index.ts",
            "index.ts",
            "index.d.ets",
            "Index.d.ets",
            "index.d.ts",
            "Index.d.ts",
        ] {
            let file = path.join(entry);
            if self.file(&file).is_some() {
                return Some(file);
            }
        }
        None
    }

    fn entry(&self, path: &Path) -> Option<PathBuf> {
        self.disk
            .paths
            .scopes
            .get(path)
            .and_then(|rules| rules.entry.iter().find_map(|p| self.probe(p)))
            .or_else(|| self.probe(path))
    }

    fn scopes<'a>(&'a self, file: &'a Path) -> impl Iterator<Item = &'a Rules> {
        file.ancestors()
            .skip(1)
            .filter_map(|p| self.disk.paths.scopes.get(p))
    }

    pub(crate) fn resolve(&self, file: &Path, spec: &str) -> Option<PathBuf> {
        if spec.starts_with("./") || spec.starts_with("../") {
            return self.entry(&normal(&file.parent()?.join(spec)));
        }
        for scope in self.scopes(file) {
            for (alias, target) in &scope.aliases {
                if let Some(path) = substitute(alias, spec, target)
                    && let Some(found) = self.entry(&normal(Path::new(&path)))
                {
                    return Some(found);
                }
            }
            for (name, package) in scope.local.iter().chain(&scope.installed) {
                if name == spec {
                    if let Some(file) = self.entry(package) {
                        return Some(file);
                    }
                } else if let Some(sub) = spec.strip_prefix(name).and_then(|s| s.strip_prefix('/'))
                    && sub
                        .split('/')
                        .all(|s| !matches!(s, "." | ".." | "") && !s.contains(['\\', ':']))
                {
                    for root in [package.to_owned(), package.join("src/main/ets")] {
                        if let Some(file) = self.entry(&root.join(sub)) {
                            return Some(file);
                        }
                    }
                }
            }
        }
        self.disk.paths.sdk.get(spec).cloned()
    }

    /// Reverse rules are accepted only when resolution round-trips to the
    /// requested file (including shadowing by more local configurations).
    pub(crate) fn specifier(&self, file: &Path, target: &Path) -> Option<String> {
        if target == file {
            return None;
        }
        if self.disk.paths.is_sdk(target) {
            let symbol = strip(target.file_name()?.to_str()?);
            if !symbol.starts_with('@') {
                return None;
            }
            return (self.disk.paths.sdk.get(symbol).map(PathBuf::as_path) == Some(target))
                .then(|| symbol.to_owned());
        }
        let matches = |s: &str| self.resolve(file, s).as_deref() == Some(target);
        let raw = key(target);
        let mut subpath = None;
        for scope in self.scopes(file) {
            for (alias, path) in &scope.aliases {
                let spec =
                    substitute(path, &raw, alias).or_else(|| substitute(path, strip(&raw), alias));
                if let Some(spec) = spec {
                    let spec = strip(&spec);
                    if matches(spec) {
                        return Some(spec.to_owned());
                    }
                }
            }
            for (name, dir) in scope.local.iter().chain(&scope.installed) {
                let Ok(tail) = target.strip_prefix(dir) else {
                    continue;
                };
                if matches(name) {
                    return Some(name.clone());
                }
                let tail = tail.strip_prefix("src/main/ets").unwrap_or(tail);
                let nested = format!("{name}/{}", strip(&key(tail)));
                if subpath.is_none() && matches(&nested) {
                    subpath = Some(nested);
                }
            }
        }
        if subpath.is_some() {
            return subpath;
        }
        if self
            .disk
            .root
            .as_ref()
            .is_some_and(|root| !target.starts_with(root))
            || target.components().any(|p| p.as_os_str() == "oh_modules")
        {
            return None;
        }
        let spec = super::super::actions::relative_import_specifier(file, target);
        matches(&spec).then_some(spec)
    }
}
