use super::*;
use std::{io::Read, path::Component};

#[derive(Default)]
pub(super) struct Graph {
    pub docs: BTreeMap<PathBuf, String>,
    pub sites: Vec<Site>,
    pub modules: BTreeMap<PathBuf, String>,
    pub signals: Vec<(String, PathBuf, symbols::NativeSignature)>,
    aliases: BTreeMap<String, BTreeSet<String>>,
    redirects: BTreeMap<Symbol, Symbol>,
    /// Incomplete inventories must not silently produce partial rename edits.
    pub incomplete: bool,
}
fn input_path(root: &Path, path: &Path) -> bool {
    let Ok(parts) = path.strip_prefix(root) else {
        return false;
    };
    let mut here = root.to_owned();
    for part in parts.components() {
        let Component::Normal(seg) = part else {
            return false;
        };
        if matches!(
            seg.to_str(),
            Some("oh_modules" | "node_modules" | ".git" | "target" | "build" | ".cxx" | ".hvigor")
        ) {
            return false;
        }
        here.push(seg);
        if here.is_symlink() {
            return false;
        }
    }
    true
}

fn local_path(parent: &Path, value: &str) -> Option<PathBuf> {
    let mut file = parent.to_owned();
    for part in Path::new(value).components() {
        match part {
            Component::Normal(p) => file.push(p),
            Component::ParentDir => {
                if !file.pop() {
                    return None;
                }
            }
            Component::CurDir => {}
            _ => return None,
        }
    }
    Some(file)
}
fn types_module(path: &Path) -> Option<String> {
    let folder = path
        .ancestors()
        .find(|p| p.parent().is_some_and(|d| d.ends_with("types")))?;
    let name = folder.file_name()?.to_str()?.trim_end_matches(".so");
    Some(name.strip_prefix("lib").unwrap_or(name).to_owned())
}
fn unique(values: impl Iterator<Item = String>) -> Option<String> {
    let mut all = values.collect::<BTreeSet<_>>();
    (all.len() == 1).then(|| all.pop_first()).flatten()
}

impl Graph {
    fn fetch(&mut self, manager: &LspManager, root: &Path, file: &Path) -> bool {
        if self.docs.contains_key(file) {
            return true;
        }
        if !input_path(root, file) {
            return false;
        }
        let text = manager
            .docs
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(file)
            .map(|d| d.content.clone());
        let text = text.or_else(|| {
            const LIMIT: u64 = 4 * 1024 * 1024;
            let mut buf = String::new();
            let src = fs::File::open(file).ok()?;
            let meta = src.metadata().ok()?;
            if !meta.is_file() || meta.len() > LIMIT {
                return None;
            }
            src.take(LIMIT + 1).read_to_string(&mut buf).ok()?;
            (buf.len() <= LIMIT as usize).then_some(buf)
        });
        if let Some(text) = text {
            self.docs.insert(file.into(), text);
            true
        } else {
            self.incomplete = true;
            false
        }
    }

    fn module_for(
        &self,
        root: &Path,
        path: &Path,
        code: &str,
        lang: LanguageId,
        registrations: &BTreeMap<PathBuf, BTreeSet<String>>,
    ) -> Option<String> {
        if lang == LanguageId::Cpp
            && let Some(name) = symbols::cpp_module(code)
        {
            return Some(name);
        }
        for dir in path.ancestors().skip(1).take_while(|p| p.starts_with(root)) {
            if lang == LanguageId::Cpp {
                if let Some(cmake) = self.docs.get(&dir.join("CMakeLists.txt")) {
                    let rel = path.strip_prefix(dir).ok()?.to_str()?;
                    if let Some(name) = symbols::cpp_target(cmake, rel) {
                        return Some(name);
                    }
                    if cmake.to_ascii_lowercase().contains("add_library") {
                        return None;
                    }
                }
                // A split implementation may have no local manifest. It may
                // share the single registration in its source directory.
                if let Some(names) = registrations.get(dir) {
                    return names.first().filter(|_| names.len() == 1).cloned();
                }
                if dir.ends_with("cpp")
                    && let Some(folder) = dir
                        .ancestors()
                        .nth(3)
                        .filter(|p| p.starts_with(root))
                        .and_then(Path::file_name)
                {
                    return folder.to_str().map(str::to_owned);
                }
            } else {
                let manifest = if lang == LanguageId::Rust {
                    "Cargo.toml"
                } else {
                    "cjpm.toml"
                };
                if let Some(data) = self.docs.get(&dir.join(manifest))
                    && let Ok(value) = toml::from_str::<toml::Table>(data)
                {
                    for section in ["lib", "package"] {
                        if let Some(name) = value
                            .get(section)
                            .and_then(|s| s.get("name"))
                            .and_then(|s| s.as_str())
                        {
                            return Some(if lang == LanguageId::Rust {
                                name.replace('-', "_")
                            } else {
                                name.into()
                            });
                        }
                    }
                }
            }
        }
        None
    }

    pub fn load(manager: &LspManager, root: &Path, path: &Path, text: &str) -> Option<Self> {
        if !input_path(root, path) {
            return None;
        }
        let wanted = |p: &Path| {
            native(p)
                || declaration(p)
                || p.file_name().and_then(|s| s.to_str()).is_some_and(|s| {
                    matches!(
                        s,
                        "oh-package.json5"
                            | "CMakeLists.txt"
                            | "Cargo.toml"
                            | "cjpm.toml"
                            | "Index.ets"
                            | "index.ets"
                            | "Index.ts"
                            | "index.ts"
                    )
                })
        };
        let mut graph = Self::default();
        graph.docs.insert(path.into(), text.into());
        let mut paths = open_deveco_toolchain::discover(root, false, |n| wanted(Path::new(n)))
            .into_iter()
            .collect::<BTreeSet<_>>();
        paths.extend(
            manager
                .docs
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .keys()
                .filter(|p| p.starts_with(root) && wanted(p))
                .cloned(),
        );
        for p in paths {
            graph.fetch(manager, root, &p);
        }
        let mut registrations = BTreeMap::<PathBuf, BTreeSet<String>>::new();
        for (p, src) in &graph.docs {
            if LanguageId::builtin(p) == Some(LanguageId::Cpp)
                && let Some(name) = symbols::cpp_module(src)
                && let Some(dir) = p.parent()
            {
                registrations.entry(dir.into()).or_default().insert(name);
            }
        }
        let mut units: BTreeMap<(PathBuf, String), Vec<PathBuf>> = BTreeMap::new();
        for (p, src) in &graph.docs {
            if declaration(p) {
                if let Some(name) = types_module(p) {
                    graph.modules.insert(p.clone(), name);
                }
                continue;
            }
            let Some(lang) = LanguageId::builtin(p).filter(|_| native(p)) else {
                continue;
            };
            let Some(name) = graph.module_for(root, p, src, lang, &registrations) else {
                continue;
            };
            graph.modules.insert(p.clone(), name.clone());
            if !relevant(p, src) {
                continue;
            }
            if lang == LanguageId::Cpp {
                let group = p
                    .ancestors()
                    .skip(1)
                    .take_while(|a| a.starts_with(root))
                    .find(|a| {
                        graph.docs.contains_key(&a.join("CMakeLists.txt")) || a.ends_with("cpp")
                    })
                    .unwrap_or(root);
                units
                    .entry((group.into(), name))
                    .or_default()
                    .push(p.clone());
                continue;
            }
            let (items, signatures) = if lang == LanguageId::Rust {
                (symbols::rust_items(src), symbols::rust_signatures(src))
            } else {
                (
                    symbols::cangjie_items(src),
                    symbols::cangjie_signatures(src),
                )
            };
            for item in items {
                let exp = item.export;
                let key = Symbol::new(&name, &exp.name);
                if exp.definition.as_ref() != Some(&exp.span) {
                    graph
                        .sites
                        .push(Site::new(p, key.clone(), exp.span, Kind::Registration));
                }
                if let Some(def) = exp.definition {
                    graph.sites.push(Site::new(p, key, def, Kind::Body));
                }
            }
            graph
                .signals
                .extend(signatures.into_iter().map(|s| (name.clone(), p.clone(), s)));
        }
        for ((_, name), files) in units {
            let sources = files
                .iter()
                .map(|p| graph.docs[p].as_str())
                .collect::<Vec<_>>();
            for binding in symbols::cpp_bindings(&sources) {
                let reg = &files[binding.registration];
                let exp = binding.item.export;
                let key = Symbol::new(&name, &exp.name);
                if let Some(class_name) = binding.class_name {
                    graph
                        .sites
                        .push(Site::new(reg, key.clone(), class_name, Kind::Registration));
                }
                graph
                    .sites
                    .push(Site::new(reg, key.clone(), exp.span, Kind::Registration));
                graph.sites.push(Site::new(
                    reg,
                    key.clone(),
                    binding.reference,
                    Kind::Callback,
                ));
                let mut sig = binding.signature;
                if let (Some(index), Some(def)) = (binding.implementation, exp.definition) {
                    let target = &files[index];
                    graph
                        .sites
                        .push(Site::new(target, key, def.clone(), Kind::Body));
                    // The native diagnostic range belongs to the callback's
                    // buffer, not to an unrelated offset in its descriptor.
                    sig.span = def;
                    graph.signals.push((name.clone(), target.clone(), sig));
                } else {
                    graph.signals.push((name.clone(), reg.clone(), sig));
                }
            }
        }
        graph.packages(manager, root);
        for (file, name) in &graph.modules {
            if !declaration(file) {
                continue;
            }
            let src = &graph.docs[file];
            for i in symbols::declaration_items(src) {
                let key = Symbol::new(name, &i.export.name);
                graph
                    .sites
                    .push(Site::new(file, key, i.export.span, Kind::Declaration));
            }
        }
        Some(graph)
    }

    fn packages(&mut self, manager: &LspManager, root: &Path) {
        let packages = self
            .docs
            .iter()
            .filter(|(path, _)| path.ends_with("oh-package.json5"))
            .filter_map(|(file, text)| {
                let parent = file.parent()?;
                Some((
                    parent.to_owned(),
                    json5::from_str::<serde_json::Value>(text).ok()?,
                ))
            })
            .collect::<BTreeMap<_, _>>();
        let mut names = BTreeMap::new();
        for (dir, pkg) in &packages {
            let Some(name) = pkg.get("name").and_then(|v| v.as_str()) else {
                continue;
            };
            let types = pkg
                .get("types")
                .or_else(|| pkg.get("typings"))
                .and_then(|p| p.as_str())
                .and_then(|p| local_path(dir, p));
            let main = pkg
                .get("main")
                .and_then(|p| p.as_str())
                .and_then(|p| local_path(dir, p))
                .unwrap_or_else(|| dir.join("Index.ets"));
            let exports = if input_path(root, &main)
                && main.is_file()
                && !declaration(&main)
                && matches!(
                    LanguageId::builtin(&main),
                    Some(LanguageId::ArkTs | LanguageId::TypeScript)
                )
                && self.fetch(manager, root, &main)
            {
                crate::oxc_engine::index::FileSummary::parse(&main, &self.docs[&main])
            } else {
                Default::default()
            };
            let inferred = module(name)
                .map(str::to_owned)
                .or_else(|| types.as_ref().and_then(|p| self.modules.get(p)).cloned())
                .or_else(|| {
                    unique(
                        exports
                            .reexports
                            .iter()
                            .filter_map(|r| module(&r.specifier).map(str::to_owned))
                            .chain(
                                exports
                                    .star_reexports
                                    .iter()
                                    .filter_map(|s| module(s).map(str::to_owned)),
                            ),
                    )
                })
                .or_else(|| {
                    unique(
                        self.modules
                            .iter()
                            .filter(|(p, _)| p.starts_with(dir))
                            .map(|(_, m)| m.clone()),
                    )
                });
            let Some(id) = inferred else { continue };
            self.aliases
                .entry(name.into())
                .or_default()
                .insert(id.clone());
            names.insert(dir.clone(), id.clone());
            if let Some(types) = types.filter(|f| declaration(f) && self.docs.contains_key(f)) {
                self.modules.insert(types, id.clone());
            }
            for export in exports.reexports {
                let Some(target) = module(&export.specifier) else {
                    continue;
                };
                let key = Symbol::new(target, &export.local);
                self.redirects
                    .insert(Symbol::new(name, &export.exported), key.clone());
                if let Ok(b) = TextRange::byte_ranges(&self.docs[&main], [export.original]) {
                    self.sites
                        .push(Site::new(&main, key, b[0].clone(), Kind::Import));
                }
            }
        }
        for (dir, pkg) in &packages {
            for section in ["dependencies", "devDependencies", "dynamicDependencies"] {
                let Some(deps) = pkg.get(section).and_then(|s| s.as_object()) else {
                    continue;
                };
                for (alias, spec) in deps {
                    if let Some(target) = spec
                        .as_str()
                        .and_then(|v| v.strip_prefix("file:"))
                        .and_then(|v| local_path(dir, v))
                        && let Some(id) = names.get(&target).cloned().or_else(|| {
                            unique(
                                self.modules
                                    .iter()
                                    .filter(|(p, _)| p.starts_with(&target))
                                    .map(|(_, m)| m.clone()),
                            )
                        })
                    {
                        self.aliases.entry(alias.to_owned()).or_default().insert(id);
                    }
                }
            }
        }
    }

    pub fn add_script(&mut self, items: Vec<Site>) {
        for mut site in items {
            let spec = &site.key.module;
            let (name, tail) = site
                .key
                .public
                .split_once('.')
                .map_or((site.key.public.as_str(), None), |(a, b)| (a, Some(b)));
            if let Some(mapped) = self.redirects.get(&Symbol::new(spec, name)) {
                if tail.is_none() && mapped.public != name {
                    site.kind = Kind::Alias;
                }
                site.key = tail.map_or_else(|| mapped.clone(), |m| mapped.member(m));
            } else if let Some(id) = module(spec) {
                site.key.module = id.into();
            } else if let Some(id) = self
                .aliases
                .get(spec)
                .filter(|set| set.len() == 1)
                .and_then(BTreeSet::first)
            {
                site.key.module = id.clone();
            } else {
                continue;
            }
            self.sites.push(site);
        }
    }

    pub fn consumers(&mut self, manager: &LspManager, root: &Path, current: &Path) {
        let mut files = open_deveco_toolchain::discover(root, false, |n| {
            matches!(
                LanguageId::builtin(Path::new(n)),
                Some(LanguageId::ArkTs | LanguageId::TypeScript)
            )
        })
        .into_iter()
        .collect::<BTreeSet<_>>();
        files.extend(manager.open_docs_snapshot().into_iter().map(|(p, _)| p));
        for path in files {
            if path == current || declaration(&path) || !self.fetch(manager, root, &path) {
                continue;
            }
            let content = &self.docs[&path];
            if content.contains("import") {
                self.add_script(script::sites(&path, content));
            }
        }
    }
}
