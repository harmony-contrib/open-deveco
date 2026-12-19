//! Build the graph from resolved lock entries. Requested ranges are labels,
//! never proof of a conflict.
use super::{BTreeMap, BTreeSet, CoreError, CoreResult, Path, PathBuf, Value, fs};
use open_deveco_core::{
    OhpmAnalysis, OhpmDependencyNode as Node, OhpmDependencyTree, OhpmVersionConflict,
};
use std::io::Write;

fn invalid(s: impl Into<String>) -> CoreError {
    CoreError::InvalidInput(s.into())
}
fn read(path: &Path) -> CoreResult<(String, Value)> {
    let raw = fs::read_to_string(path).map_err(|e| invalid(format!("{}: {e}", path.display())))?;
    let json = json5::from_str(&raw).map_err(|e| invalid(format!("{}: {e}", path.display())))?;
    Ok((raw, json))
}

fn paths(root: &Path) -> CoreResult<Vec<PathBuf>> {
    let mut dirs = vec![root.to_owned()];
    let profile = root.join("build-profile.json5");
    if profile.is_file()
        && let Some(modules) = read(&profile)?.1["modules"].as_array()
    {
        for module in modules {
            if let Some(rel) = module
                .get("srcPath")
                .or_else(|| module.get("name"))
                .and_then(Value::as_str)
            {
                dirs.push(root.join(rel));
            }
        }
    }
    if dirs.len() == 1 {
        dirs.extend(
            fs::read_dir(root)
                .map_err(|e| invalid(e.to_string()))?
                .flatten()
                .filter(|d| {
                    !matches!(
                        d.file_name().to_str(),
                        Some("oh_modules" | ".hvigor" | "build" | ".git")
                    )
                })
                .map(|d| d.path())
                .filter(|p| p.is_dir()),
        );
    }
    let mut files = BTreeSet::new();
    for dir in dirs {
        let path = dir.join("oh-package-lock.json5");
        if !path.is_file() {
            continue;
        }
        let path = path.canonicalize().map_err(|e| invalid(e.to_string()))?;
        if !path.starts_with(root) {
            return Err(invalid("Lockfile outside project"));
        }
        files.insert(path);
    }
    Ok(files.into_iter().collect())
}

fn edges(v: &Value) -> impl Iterator<Item = (&str, &str)> {
    [
        "dependencies",
        "devDependencies",
        "dynamicDependencies",
        "optionalDependencies",
    ]
    .into_iter()
    .filter_map(move |field| v[field].as_object())
    .flatten()
    .filter_map(|(name, version)| Some((name.as_str(), version.as_str()?)))
}

#[derive(Default)]
struct Versions {
    versions: BTreeSet<String>,
    modules: BTreeSet<String>,
    local: bool,
}

struct Graph<'a> {
    lock: &'a Value,
    packages: &'a serde_json::Map<String, Value>,
    by_name: BTreeMap<String, Vec<String>>,
    expanded: BTreeSet<String>,
    stack: BTreeSet<String>,
}
fn identity<'a>(key: &'a str, v: &'a Value) -> (&'a str, &'a str) {
    let (name, version) = key.rsplit_once('@').unwrap_or((key, ""));
    (
        v["name"].as_str().unwrap_or(name),
        v["version"].as_str().unwrap_or(version),
    )
}

impl Graph<'_> {
    fn resolve(&self, name: &str, req: &str) -> Option<String> {
        let normalized = req.strip_prefix("file:").unwrap_or(req);
        for key in [
            format!("{name}@{req}"),
            format!("{name}@{normalized}"),
            req.to_owned(),
        ] {
            if let Some(target) = self.lock["specifiers"][&key]
                .as_str()
                .filter(|k| self.packages.contains_key(*k))
            {
                return Some(target.to_owned());
            }
            if self.packages.contains_key(&key) {
                return Some(key);
            }
        }
        let keys = self.by_name.get(name)?;
        if keys.len() == 1 {
            Some(keys[0].clone())
        } else {
            None
        }
    }
    fn node(&mut self, name: &str, req: &str, key: Option<String>) -> CoreResult<Node> {
        let mut node = Node {
            name: name.into(),
            requested: req.into(),
            resolved: None,
            cycle: false,
            children: vec![],
        };
        let Some(key) = key else { return Ok(node) };
        let item = &self.packages[&key];
        node.resolved = Some(identity(&key, item).1.to_string());
        node.cycle = self.stack.contains(&key);
        if node.cycle || !self.expanded.insert(key.clone()) {
            return Ok(node);
        }
        if self.stack.len() >= 128 {
            return Err(invalid("OHPM dependency depth exceeds 128"));
        }
        self.stack.insert(key.clone());
        for (dep, version) in edges(item) {
            let target = self.resolve(dep, version);
            node.children.push(self.node(dep, version, target)?);
        }
        self.stack.remove(&key);
        Ok(node)
    }
}

pub(crate) fn analyze(root: &Path) -> CoreResult<OhpmAnalysis> {
    let root = root.canonicalize().map_err(|e| invalid(e.to_string()))?;
    let mut all = BTreeMap::<String, Versions>::new();
    let mut result = OhpmAnalysis::default();
    let manifest = root.join("oh-package.json5");
    let package = if manifest.is_file() {
        read(&manifest)?.1
    } else {
        Value::Null
    };
    for file in paths(&root)? {
        let dir = file
            .parent()
            .ok_or_else(|| invalid("Invalid module path"))?;
        let lock = read(&file)?.1;
        let packages = lock["packages"]
            .as_object()
            .ok_or_else(|| invalid(format!("Missing packages in {}", file.display())))?;
        let module_path = dir.join("oh-package.json5");
        let manifest = if module_path.is_file() {
            read(&module_path)?.1
        } else {
            Value::Null
        };
        let module = if dir == root {
            ".".to_owned()
        } else {
            dir.strip_prefix(&root)
                .unwrap_or(dir)
                .to_string_lossy()
                .into_owned()
        };
        let mut graph = Graph {
            lock: &lock,
            packages,
            by_name: BTreeMap::new(),
            expanded: BTreeSet::new(),
            stack: BTreeSet::new(),
        };
        for (key, item) in packages {
            let (name, version) = identity(key, item);
            if name.is_empty() || version.is_empty() {
                return Err(invalid(format!("Invalid OHPM entry {key}")));
            }
            graph
                .by_name
                .entry(name.to_owned())
                .or_default()
                .push(key.clone());
            let seen = all.entry(name.into()).or_default();
            seen.versions.insert(version.to_owned());
            seen.modules.insert(module.clone());
            seen.local |= matches!(
                item["registryType"].as_str(),
                Some("local" | "git" | "file")
            ) || !version.chars().next().is_some_and(|c| c.is_ascii_digit());
        }
        let mut dependencies = Vec::new();
        for (name, req) in edges(&manifest) {
            dependencies.push(graph.node(name, req, graph.resolve(name, req))?);
        }
        // Include unified lockfiles and lockfiles that lack a companion manifest.
        let children: BTreeSet<_> = packages
            .values()
            .flat_map(edges)
            .filter_map(|(n, v)| graph.resolve(n, v))
            .collect();
        for key in packages
            .keys()
            .filter(|k| !children.contains(*k))
            .chain(packages.keys())
        {
            if graph.expanded.contains(key) {
                continue;
            }
            let (name, version) = identity(key, &packages[key]);
            dependencies.push(graph.node(name, version, Some(key.clone()))?);
        }
        result.trees.push(OhpmDependencyTree {
            module,
            lockfile: file,
            dependencies,
        });
    }
    for (name, seen) in all {
        if seen.versions.len() < 2 {
            continue;
        }
        let current = &package["overrides"][&name];
        let can_override =
            package.is_object() && !seen.local && (current.is_null() || current.is_string());
        result.conflicts.push(OhpmVersionConflict {
            name,
            versions: seen.versions.into_iter().collect(),
            modules: seen.modules.into_iter().collect(),
            current_override: current.as_str().map(str::to_owned),
            can_override,
        });
    }
    Ok(result)
}

pub(crate) fn pin(root: &Path, conflict: &OhpmVersionConflict, version: &str) -> CoreResult<()> {
    if !conflict.can_override
        || !conflict.versions.iter().any(|v| v == version)
        || !version
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".+-".contains(&b))
        || !analyze(root)?.conflicts.contains(conflict)
    {
        return Err(invalid(
            "Refresh dependency conflicts before applying an override",
        ));
    }
    let path = root.join("oh-package.json5");
    let meta = fs::symlink_metadata(&path).map_err(|e| invalid(e.to_string()))?;
    if !meta.is_file() {
        return Err(invalid("A regular root manifest is required"));
    }
    let (raw, old) = read(&path)?;
    let mut edited = old.clone();
    let overrides = edited
        .as_object_mut()
        .ok_or_else(|| invalid("Invalid root manifest"))?
        .entry("overrides")
        .or_insert_with(|| serde_json::json!({}))
        .as_object_mut()
        .ok_or_else(|| invalid("Invalid overrides"))?;
    if overrides.get(&conflict.name).and_then(Value::as_str) != conflict.current_override.as_deref()
    {
        return Err(invalid("Override changed on disk"));
    }
    overrides.insert(conflict.name.clone(), Value::String(version.into()));
    let patched =
        open_deveco_json5_edit::patch(&raw, &old, &edited).map_err(|e| invalid(e.to_string()))?;
    let io = |e: std::io::Error| CoreError::Internal(e.to_string());
    let mut tmp = tempfile::NamedTempFile::new_in(root).map_err(io)?;
    tmp.write_all(patched.as_bytes()).map_err(io)?;
    tmp.as_file()
        .set_permissions(meta.permissions())
        .map_err(io)?;
    if fs::read_to_string(&path).map_err(io)? != raw {
        return Err(invalid("Root manifest changed on disk"));
    }
    tmp.persist(path).map_err(|e| io(e.error))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_aliases_and_cycles_without_reporting_ranges_as_versions() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(
            root.join("oh-package.json5"),
            "{name:'app',dependencies:{'@a/main':'^1'}}",
        )
        .unwrap();
        fs::write(
            root.join("oh-package-lock.json5"),
            r#"{
          specifiers:{'@a/main@^1':'@a/main@1.0.0','b@^2':'b@2.1.0','b@~2.1':'b@2.1.0'},
          packages:{
              '@a/main@1.0.0':{name:'@a/main',version:'1.0.0',dependencies:{b:'^2'}},
              'b@2.1.0':{name:'b',version:'2.1.0',dependencies:{'@a/main':'^1',missing:'~3'}}
          }
        }"#,
        )
        .unwrap();
        let analysis = analyze(root).unwrap();
        let node = &analysis.trees[0].dependencies[0].children[0];
        assert_eq!(node.resolved.as_deref(), Some("2.1.0"));
        assert!(node.children.iter().any(|n| n.cycle));
        assert!(node.children.iter().any(|n| n.resolved.is_none()));
        assert!(analysis.conflicts.is_empty());
    }

    #[test]
    fn override_requires_current_conflicts_and_preserves_lockfiles_and_comments() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let pkg = root.join("oh-package.json5");
        fs::write(&pkg, "{ // note\nname:'demo', overrides: {other:'1'} }").unwrap();
        fs::write(
            root.join("build-profile.json5"),
            "{ modules:[{name:'app',srcPath:'./modules/app'}] }",
        )
        .unwrap();
        let sub = root.join("modules/app");
        fs::create_dir_all(&sub).unwrap();
        let path = sub.join("oh-package-lock.json5");
        let lock = "{packages:{'a@1.0':{name:'a',version:'1.0'}}}";
        fs::write(&path, lock).unwrap();
        fs::write(
            root.join("oh-package-lock.json5"),
            lock.replace("1.0", "2.0"),
        )
        .unwrap();
        let analysis = analyze(root).unwrap();
        let c = &analysis.conflicts[0];
        assert_eq!(
            c.modules,
            [".", "modules/app"].map(|x| x.replace('/', std::path::MAIN_SEPARATOR_STR))
        );
        assert!(pin(root, c, "3.0").is_err());
        pin(root, c, "2.0").unwrap();
        assert!(pin(root, c, "1.0").is_err());
        let (raw, updated) = read(&pkg).unwrap();
        assert_eq!(updated["overrides"]["a"], "2.0");
        assert_eq!(updated["overrides"]["other"], "1");
        assert!(raw.contains("// note"));
        assert_eq!(fs::read_to_string(&path).unwrap(), lock);
    }
}
