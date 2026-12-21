//! Resolve the module before proposing any edit; collecting all sources
//! lets a split callback inform .d.ts without inventing an implementation.
use super::*;

pub(super) struct Module {
    name: String,
    types: PathBuf,
    ts: String,
    sources: Vec<(PathBuf, String)>,
    bindings: Vec<CppBinding>,
}

fn source(file: &Path) -> bool {
    matches!(
        file.extension().and_then(|v| v.to_str()),
        Some("cpp" | "cc" | "cxx" | "c" | "h" | "hpp" | "hh" | "hxx")
    )
}

fn library(file: &Path) -> Option<&str> {
    file.parent()?
        .file_name()?
        .to_str()?
        .trim_end_matches(".so")
        .strip_prefix("lib")
}

fn hit(src: &str, span: &std::ops::Range<usize>, at: TextPosition) -> bool {
    let start = cursor(src, span.start);
    let end = cursor(src, span.end);
    start.line == at.line && (start.column..=end.column).contains(&at.column)
}

impl Module {
    pub fn load(
        root: &Path,
        file: Option<&Path>,
        buffers: &BTreeMap<PathBuf, String>,
    ) -> CoreResult<Option<Self>> {
        if root.is_symlink() {
            return Err(invalid("refusing a linked module"));
        }
        let cmake = root.join("CMakeLists.txt");
        safe(root, &cmake)?;
        let cmake = read(&cmake, buffers)?;
        let mut inputs = tools::discover(root, false, |n| source(Path::new(n)))
            .into_iter()
            .collect::<BTreeSet<_>>();
        inputs.extend(
            buffers
                .keys()
                .filter(|p| p.starts_with(root) && source(p))
                .cloned(),
        );
        let mut names = BTreeSet::new();
        let mut selected = file
            .filter(|p| p.ends_with("index.d.ts"))
            .and_then(library)
            .map(str::to_owned);
        let mut all = Vec::new();
        for p in inputs {
            safe(root, &p)?;
            if p.ancestors()
                .skip(1)
                .take_while(|a| *a != root)
                .any(|a| a.join("CMakeLists.txt").is_file())
            {
                continue;
            }
            let data = read(&p, buffers)?;
            if !data.contains("napi_")
                && !data.contains("DECLARE_NAPI")
                && !p.ends_with("napi_init.cpp")
            {
                continue;
            }
            let owner = symbols::cpp_module(&data)
                .or_else(|| symbols::cpp_target(&cmake, p.strip_prefix(root).ok()?.to_str()?));
            if let Some(owner) = &owner {
                names.insert(owner.clone());
                if Some(p.as_path()) == file {
                    selected = Some(owner.clone())
                }
            }
            all.push((p, data, owner));
        }
        if let Some(name) = symbols::cpp_target(&cmake, "napi_init.cpp") {
            names.insert(name);
        }
        if names.is_empty() {
            for path in tools::discover(&root.join("types"), false, |name| name == "index.d.ts") {
                if let Some(name) = library(&path) {
                    names.insert(name.into());
                }
            }
        }
        let only = names.len() == 1;
        let name = if let Some(name) = selected {
            if !names.is_empty() && !names.contains(&name) {
                return Ok(None);
            }
            name
        } else if only {
            names.pop_first().unwrap()
        } else {
            return Ok(None);
        };
        if name.is_empty()
            || !name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_'))
        {
            return Err(invalid("invalid library name"));
        }
        let mut sources = all
            .into_iter()
            .filter(|(_, _, owner)| owner.as_ref().map_or(only, |s| s == &name))
            .map(|(p, data, _)| (p, data))
            .collect::<Vec<_>>();
        let types = if let Some(path) = file.filter(|p| p.ends_with("index.d.ts")) {
            path.to_owned()
        } else {
            let folder = root.join("types").join(format!("lib{name}"));
            let alternate = folder.with_extension("so").join("index.d.ts");
            if alternate.is_file() && !folder.join("index.d.ts").is_file() {
                alternate
            } else {
                folder.join("index.d.ts")
            }
        };
        safe(root, &types)?;
        let ts = read(&types, buffers)?;
        if sources.is_empty() {
            let path = root.join("napi_init.cpp");
            safe(root, &path)?;
            if path.exists() || !only {
                return Err(invalid("choose a registration file"));
            }
            sources.push((path, String::new()));
        }
        let bindings =
            symbols::cpp_bindings(&sources.iter().map(|(_, s)| s.as_str()).collect::<Vec<_>>());
        Ok(Some(Self {
            name,
            types,
            ts,
            sources,
            bindings,
        }))
    }

    fn registration(&self, owner: Option<&str>) -> CoreResult<usize> {
        if let Some(owner) = owner {
            let matches = self
                .bindings
                .iter()
                .filter(|b| b.item.kind == ItemKind::Class && b.item.export.name == owner)
                .collect::<Vec<_>>();
            match matches.as_slice() {
                [binding] => return Ok(binding.registration),
                [] => {}
                _ => return Err(invalid("ambiguous class registration")),
            }
        }
        let mut matches = self
            .sources
            .iter()
            .enumerate()
            .filter(|(_, (_, s))| symbols::cpp_module(s).as_deref() == Some(self.name.as_str()))
            .map(|(i, _)| i);
        if let Some(first) = matches.next() {
            if matches.next().is_none() {
                return Ok(first);
            }
            return Err(invalid("multiple native initializers"));
        }
        let mut matches = self
            .sources
            .iter()
            .enumerate()
            .filter(|(_, (_, s))| {
                s.contains("napi_define_properties") || s.contains("napi_define_class")
            })
            .map(|(i, _)| i);
        if let Some(first) = matches.next() {
            if matches.next().is_none() {
                return Ok(first);
            }
            return Err(invalid("choose one module initializer"));
        }
        self.sources
            .iter()
            .position(|(p, _)| p.ends_with("napi_init.cpp"))
            .ok_or_else(|| invalid("missing registration file"))
    }

    pub fn native(&self, at: Option<TextPosition>) -> CoreResult<Vec<BindingEdit>> {
        let mut known = self
            .bindings
            .iter()
            .map(|b| b.item.export.name.clone())
            .collect::<BTreeSet<_>>();
        let items = symbols::declaration_items(&self.ts);
        let selected = at.and_then(|pos| items.iter().find(|i| hit(&self.ts, &i.export.span, pos)));
        let mut edits = BTreeMap::<usize, Vec<&symbols::Item>>::new();
        for item in &items {
            let name = &item.export.name;
            let owner = name.split_once('.').map(|v| v.0);
            if at.is_some()
                && !selected.is_some_and(|i| {
                    i.export.name == *name
                        || owner == Some(i.export.name.as_str())
                        || i.export
                            .name
                            .split_once('.')
                            .is_some_and(|v| v.0 == name && item.kind == ItemKind::Class)
                })
            {
                continue;
            }
            if !matches!(
                item.kind,
                ItemKind::Function | ItemKind::Method | ItemKind::Class
            ) {
                continue;
            }
            if let Some(owner) = owner
                && !items
                    .iter()
                    .any(|i| i.export.name == owner && i.kind == ItemKind::Class)
            {
                continue;
            }
            if known.insert(name.clone()) {
                edits
                    .entry(self.registration(owner)?)
                    .or_default()
                    .push(item);
            }
        }
        let mut out = vec![];
        for (i, missing) in edits {
            let (path, src) = &self.sources[i];
            let stub;
            let initial = if src.is_empty() {
                stub = empty_module(&self.name);
                &stub
            } else {
                src
            };
            let (after, cursor) = emit::native(initial, &self.ts, &missing)?;
            out.push(BindingEdit {
                file: path.clone(),
                before: src.clone(),
                after,
                cursor,
            });
        }
        Ok(out)
    }

    pub fn types(&self, at: Option<(&Path, TextPosition)>) -> CoreResult<Option<BindingEdit>> {
        let mut known = symbols::declarations(&self.ts)
            .into_iter()
            .map(|e| e.name)
            .collect::<BTreeSet<_>>();
        let matches = |index: usize, span: &std::ops::Range<usize>| {
            at.is_none_or(|(path, pos)| {
                let (origin, source) = &self.sources[index];
                path == origin && hit(source, span, pos)
            })
        };
        let selected = |b: &&CppBinding| {
            matches(b.registration, &b.item.export.span)
                || matches(b.registration, &b.reference)
                || b.implementation
                    .zip(b.item.export.definition.as_ref())
                    .is_some_and(|(index, r)| matches(index, r))
        };
        let classes = self
            .bindings
            .iter()
            .filter(selected)
            .filter(|b| b.item.kind == ItemKind::Class)
            .map(|b| b.item.export.name.clone())
            .collect::<BTreeSet<_>>();
        let missing = self
            .bindings
            .iter()
            .filter(|b| {
                selected(b)
                    || b.item
                        .export
                        .name
                        .split_once('.')
                        .is_some_and(|(owner, _)| classes.contains(owner))
            })
            .filter(|b| known.insert(b.item.export.name.clone()))
            .collect::<Vec<_>>();
        if missing.is_empty() {
            return Ok(None);
        }
        let (after, cursor) = emit::declaration(&self.ts, &missing)?;
        Ok(Some(BindingEdit {
            file: self.types.clone(),
            before: self.ts.clone(),
            after,
            cursor,
        }))
    }
}
