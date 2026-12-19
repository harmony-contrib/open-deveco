use super::*;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs,
    path::Component,
};

type Edges = BTreeMap<PathBuf, Vec<(PathBuf, u32)>>;

pub(super) fn inventory(
    root: &Path,
    files: &[PathBuf],
    path: &Path,
) -> CoreResult<BTreeSet<PathBuf>> {
    let canonical = root.canonicalize().map_err(|e| invalid(&e.to_string()))?;
    let set: BTreeSet<_> = files
        .iter()
        .filter(|file| {
            file.starts_with(root)
                && LanguageId::builtin(file) == Some(LanguageId::Cpp)
                && file.canonicalize().is_ok_and(|p| p.starts_with(&canonical))
                && file.is_file()
        })
        .cloned()
        .collect();
    if !set.contains(path) {
        return Err(invalid("file is outside the C/C++ workspace"));
    }
    Ok(set)
}

// Resolve only project paths. A compilation database and include directives
// are untrusted text, so never stat an arbitrary absolute or escaped path.
fn project_path(root: &Path, base: &Path, value: &str) -> Option<PathBuf> {
    let path = base.join(value);
    let Ok(relative) = path.strip_prefix(root) else {
        // Compiler databases generally use drive paths, whereas the index
        // uses native canonical paths. Check the alias without touching disk.
        let relative = open_deveco_core::path::to_posix_rel_path(root, &path)?;
        return open_deveco_core::path::from_posix_rel_path(root, &relative);
    };
    let mut result = root.to_owned();
    for component in relative.components() {
        match component {
            Component::Normal(part) => result.push(part),
            Component::CurDir => {}
            Component::ParentDir if result != root => {
                result.pop();
            }
            _ => return None,
        }
    }
    Some(result)
}

#[derive(Default)]
struct Directories {
    by_file: HashMap<PathBuf, Vec<PathBuf>>,
    all: Vec<PathBuf>,
}

impl Directories {
    fn read(&mut self, path: &Path, root: &Path) {
        if !path.metadata().is_ok_and(|m| m.len() <= 16 * 1024 * 1024)
            || !path.canonicalize().is_ok_and(|p| p.starts_with(root))
        {
            return;
        }
        let Ok(bytes) = fs::read(path) else { return };
        let Ok(rows) = serde_json::from_slice::<Vec<Value>>(&bytes) else {
            return;
        };
        for item in rows {
            let Some(file) = item["file"].as_str() else {
                continue;
            };
            let dir = root.join(item["directory"].as_str().unwrap_or(""));
            let Some(source) = project_path(root, &dir, file) else {
                continue;
            };
            let argv = match item["arguments"].as_array() {
                Some(a) => a
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect(),
                None => match item["command"]
                    .as_str()
                    .and_then(|s| shell_words::split(s).ok())
                {
                    Some(args) => args,
                    None => continue,
                },
            };
            let mut args = argv.iter().map(String::as_str);
            let dirs = self.by_file.entry(source).or_default();
            while let Some(word) = args.next() {
                let Some(tail) = ["-I", "-isystem", "-iquote", "/I"]
                    .iter()
                    .find_map(|flag| word.strip_prefix(flag))
                else {
                    continue;
                };
                let Some(value) = (if tail.is_empty() {
                    args.next()
                } else {
                    Some(tail)
                }) else {
                    break;
                };
                let Some(path) = project_path(root, &dir, value) else {
                    continue;
                };
                if !dirs.contains(&path) {
                    if !self.all.contains(&path) && self.all.len() < 256 {
                        self.all.push(path.clone());
                    }
                    dirs.push(path);
                }
            }
        }
    }
}

fn directives(
    text: &str,
    parser: &mut tree_sitter::Parser,
) -> CoreResult<Vec<(String, bool, u32)>> {
    let syntax = parser
        .parse(text, None)
        .ok_or_else(|| invalid("cannot parse includes"))?;
    let mut nodes = vec![syntax.root_node()];
    let mut out = Vec::new();
    while let Some(node) = nodes.pop() {
        if node.kind() == "preproc_include" {
            if let Some(name) = node.child_by_field_name("path") {
                let arg = &text[name.byte_range()];
                let (start, end) = match name.kind() {
                    "string_literal" => ('"', '"'),
                    "system_lib_string" => ('<', '>'),
                    _ => continue,
                };
                if let Some(path) = arg.strip_prefix(start).and_then(|s| s.strip_suffix(end))
                    && !path.is_empty()
                {
                    out.push((
                        path.to_owned(),
                        start == '"',
                        node.start_position().row as u32,
                    ));
                }
            }
        } else if matches!(
            node.kind(),
            "translation_unit" | "declaration_list" | "namespace_definition"
        ) || node.kind().starts_with("preproc_")
        {
            nodes.extend(node.named_children(&mut node.walk()));
        }
    }
    out.sort_by_key(|d| d.2);
    Ok(out)
}

pub(super) fn index(
    manager: &LspManager,
    root: &Path,
    files: &BTreeSet<PathBuf>,
    buffers: &[Document<'_>],
    active: &Path,
    incoming: bool,
) -> CoreResult<Edges> {
    let home = root.canonicalize().map_err(|e| invalid(&e.to_string()))?;
    let mut dirs = Directories::default();
    let mut databases = vec![root.join("compile_commands.json")];
    if let Some(tool) = manager.toolchains.get(&LanguageId::Cpp) {
        let settings = manager
            .sidecars
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .settings
            .clone();
        databases.extend(
            tool.detect_toolchain(Some(root), &settings)
                .project_files
                .into_iter()
                .filter(|p| p.ends_with("compile_commands.json")),
        );
    }
    databases.sort_by_key(|p| std::cmp::Reverse(p.metadata().and_then(|m| m.modified()).ok()));
    databases.dedup();
    for database in databases.iter().take(12) {
        dirs.read(database, &home);
    }

    let safe: HashMap<_, _> = files
        .iter()
        .filter_map(|p| Some((p.canonicalize().ok()?, p)))
        .collect();
    let mut graph = Edges::new();
    let mut parser = parser()?;
    let mut bytes = 0;
    for path in files {
        let disk;
        let text = if let Some(buffer) = buffers.iter().find(|b| b.path == path) {
            buffer.text
        } else {
            if path.metadata().is_ok_and(|m| m.len() > 2_097_152) {
                continue;
            }
            let Ok(data) = fs::read_to_string(path) else {
                continue;
            };
            disk = data;
            &disk
        };
        bytes += text.len();
        if bytes > 64 * 1024 * 1024 {
            return Err(invalid("C++ include inventory exceeds 64 MiB"));
        }
        let mut links = HashMap::new();
        if path == active
            && let Some(client) = manager.client(Adapter::Clangd, Some((active, LanguageId::Cpp)))
            && let Ok(Value::Array(items)) = client.request(
                "textDocument/documentLink",
                json!({"textDocument":{"uri":path_to_uri(active)}}),
                Duration::from_secs(2),
            )
        {
            for item in items {
                if let (Some(line), Some(uri)) = (
                    item["range"]["start"]["line"].as_u64(),
                    item["target"].as_str(),
                ) && let Some(target) = files.get(&uri_to_path(uri))
                {
                    links.insert(line as u32, target);
                }
            }
        }
        let canonical = path.canonicalize().map_err(|e| invalid(&e.to_string()))?;
        let search = dirs.by_file.get(&canonical).unwrap_or(&dirs.all);
        for (include, quoted, line) in directives(text, &mut parser)? {
            let selected = links.get(&line).copied().or_else(|| {
                let parent = canonical.parent().filter(|_| quoted);
                parent
                    .into_iter()
                    .chain(search.iter().map(PathBuf::as_path))
                    .chain([home.as_path()])
                    .filter_map(|base| project_path(&home, base, &include))
                    .find_map(|file| safe.get(&file).copied())
            });
            if let Some(target) = selected {
                let (from, to) = if incoming {
                    (target, path)
                } else {
                    (path, target)
                };
                let list = graph.entry(from.clone()).or_default();
                if !list.iter().any(|(p, _)| p == to) {
                    list.push((to.clone(), line));
                }
            }
        }
    }
    Ok(graph)
}

pub(super) fn tree(path: &Path, edges: &Edges) -> CoreResult<IncludeHierarchyNode> {
    fn walk(
        path: &Path,
        line: u32,
        edges: &Edges,
        parents: &mut BTreeSet<PathBuf>,
        count: &mut usize,
    ) -> CoreResult<IncludeHierarchyNode> {
        *count += 1;
        if parents.len() >= 96 || *count > 8192 {
            return Err(invalid("include hierarchy too large"));
        }
        let cycle = !parents.insert(path.to_owned());
        let mut children = Vec::new();
        if !cycle {
            for (next, n) in edges.get(path).into_iter().flatten() {
                children.push(walk(next, *n, edges, parents, count)?);
            }
            parents.remove(path);
        }
        Ok(IncludeHierarchyNode {
            path: path.into(),
            line,
            cycle,
            children,
        })
    }
    walk(path, 0, edges, &mut BTreeSet::new(), &mut 0)
}
