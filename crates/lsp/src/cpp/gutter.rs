//! C/C++ gutter navigation: type hierarchy, overrides and header/source jumps.
//! Parsing always prefers the supplied in-memory buffer for the active file.
use super::*;
use open_deveco_core::{GutterNavigationKind, GutterNavigationMarker, GutterTarget, TextRange};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};
use tree_sitter::Node;

#[derive(Clone)]
struct TypeDecl {
    name: String,
    bases: Vec<String>,
    line: u32,
    column: u32,
    range: TextRange,
}

#[derive(Clone)]
struct FuncDecl {
    name: String,
    owner: Option<String>,
    arity: usize,
    definition: bool,
    line: u32,
    column: u32,
    range: TextRange,
}

struct FileData {
    path: PathBuf,
    types: Vec<TypeDecl>,
    funcs: Vec<FuncDecl>,
}

fn node_text<'a>(node: Node<'_>, text: &'a str) -> &'a str {
    text.get(node.byte_range()).unwrap_or_default()
}

fn base_name(raw: &str) -> String {
    let raw = raw.split(['<', '{', ' ']).next().unwrap_or(raw).trim();
    raw.rsplit("::").next().unwrap_or(raw).to_owned()
}

fn function_declarator(node: Node<'_>) -> Option<Node<'_>> {
    let mut current = node;
    for _ in 0..32 {
        match current.kind() {
            "function_declarator" => return Some(current),
            "pointer_declarator"
            | "reference_declarator"
            | "parenthesized_declarator"
            | "attributed_declarator"
            | "array_declarator" => {
                current = current
                    .child_by_field_name("declarator")
                    .or_else(|| current.named_child(0))?;
            }
            _ => return None,
        }
    }
    None
}

fn function_identity<'a>(
    fd: Node<'a>,
    text: &str,
    current_class: Option<&str>,
) -> Option<(Node<'a>, String, Option<String>, usize)> {
    let mut name_node = fd.child_by_field_name("declarator")?;
    // Unwrap pointer/reference declarators around the identifier.
    for _ in 0..16 {
        if matches!(
            name_node.kind(),
            "pointer_declarator"
                | "reference_declarator"
                | "parenthesized_declarator"
                | "attributed_declarator"
        ) {
            name_node = name_node
                .child_by_field_name("declarator")
                .or_else(|| name_node.named_child(0))?;
        } else {
            break;
        }
    }
    let (name_node, scope) = if name_node.kind() == "qualified_identifier" {
        let name = name_node.child_by_field_name("name")?;
        let scope = name_node
            .child_by_field_name("scope")
            .map(|s| base_name(node_text(s, text)))
            .filter(|s| !s.is_empty());
        (name, scope)
    } else {
        (name_node, None)
    };
    let name = node_text(name_node, text).trim().to_owned();
    if name.is_empty() {
        return None;
    }
    let owner = scope.or_else(|| current_class.map(str::to_owned));
    let arity = fd
        .child_by_field_name("parameters")
        .map(|params| {
            let mut cursor = params.walk();
            params
                .named_children(&mut cursor)
                .filter(|n| !n.kind().contains("comment"))
                .count()
        })
        .unwrap_or(0);
    Some((name_node, name, owner, arity))
}

fn span(text: &str, node: Node<'_>) -> (u32, u32, TextRange) {
    let pos = crate::text::position_at(text, node.start_byte());
    (
        pos.line,
        pos.column,
        crate::text::range_of(text, &node.byte_range()),
    )
}

fn walk(
    node: Node<'_>,
    text: &str,
    current_class: Option<&str>,
    types: &mut Vec<TypeDecl>,
    funcs: &mut Vec<FuncDecl>,
    depth: usize,
) {
    if depth > 256 || types.len() + funcs.len() > 8192 {
        return;
    }
    match node.kind() {
        "class_specifier" | "struct_specifier" => {
            let name_node = node
                .child_by_field_name("name")
                .filter(|n| !node_text(*n, text).contains('<'));
            let class_name = name_node.map(|n| base_name(node_text(n, text)));
            if let (Some(name_node), Some(name)) = (name_node, class_name.as_deref()) {
                let mut bases = Vec::new();
                let mut cursor = node.walk();
                for child in node.named_children(&mut cursor) {
                    if child.kind() == "base_class_clause" {
                        let mut base_cursor = child.walk();
                        for base in child.named_children(&mut base_cursor) {
                            if matches!(
                                base.kind(),
                                "qualified_identifier" | "type_identifier" | "template_type"
                            ) {
                                let name = base_name(node_text(base, text));
                                if !name.is_empty() {
                                    bases.push(name);
                                }
                            }
                        }
                    }
                }
                let (line, column, range) = span(text, name_node);
                types.push(TypeDecl {
                    name: name.to_owned(),
                    bases,
                    line,
                    column,
                    range,
                });
            }
            let mut cursor = node.walk();
            for child in node.named_children(&mut cursor) {
                walk(child, text, class_name.as_deref(), types, funcs, depth + 1);
            }
            return;
        }
        "function_definition" => {
            if let Some(declarator) = node.child_by_field_name("declarator")
                && let Some(fd) = function_declarator(declarator)
                && let Some((name_node, name, owner, arity)) =
                    function_identity(fd, text, current_class)
            {
                let (line, column, range) = span(text, name_node);
                funcs.push(FuncDecl {
                    name,
                    owner,
                    arity,
                    definition: true,
                    line,
                    column,
                    range,
                });
            }
            let mut cursor = node.walk();
            for child in node.named_children(&mut cursor) {
                walk(child, text, None, types, funcs, depth + 1);
            }
            return;
        }
        "field_declaration" | "declaration" => {
            let mut cursor = node.walk();
            let declarators: Vec<_> = node
                .children_by_field_name("declarator", &mut cursor)
                .collect();
            for declarator in declarators {
                if let Some(fd) = function_declarator(declarator)
                    && let Some((name_node, name, owner, arity)) =
                        function_identity(fd, text, current_class)
                {
                    let (line, column, range) = span(text, name_node);
                    funcs.push(FuncDecl {
                        name,
                        owner,
                        arity,
                        definition: false,
                        line,
                        column,
                        range,
                    });
                }
            }
        }
        _ => {}
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        walk(child, text, current_class, types, funcs, depth + 1);
    }
}

fn parse(path: PathBuf, text: &str) -> CoreResult<FileData> {
    let tree = parser()?
        .parse(text, None)
        .ok_or_else(|| invalid("cannot parse C/C++ gutter"))?;
    let mut types = Vec::new();
    let mut funcs = Vec::new();
    walk(tree.root_node(), text, None, &mut types, &mut funcs, 0);
    Ok(FileData { path, types, funcs })
}

fn is_header(path: &Path) -> bool {
    header(path)
}

fn cpp_file(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    matches!(
        lower.rsplit_once('.').map(|(_, ext)| ext),
        Some("c" | "cc" | "cpp" | "cxx" | "h" | "hh" | "hpp" | "hxx" | "inl")
    )
}

fn preferred<'a>(data: &'a FileData, owner: &str, name: &str, arity: usize) -> Vec<&'a FuncDecl> {
    let matching: Vec<_> = data
        .funcs
        .iter()
        .filter(|f| f.owner.as_deref() == Some(owner) && f.name == name && f.arity == arity)
        .collect();
    let declarations: Vec<_> = matching.iter().copied().filter(|f| !f.definition).collect();
    if declarations.is_empty() {
        matching
    } else {
        declarations
    }
}

fn target(file: &Path, label: String, range: TextRange) -> GutterTarget {
    GutterTarget {
        label,
        file: file.to_path_buf(),
        range,
    }
}

fn dedup(targets: &mut Vec<GutterTarget>) {
    targets.sort_by(|a, b| {
        (&a.file, a.range.start.line, a.range.start.column).cmp(&(
            &b.file,
            b.range.start.line,
            b.range.start.column,
        ))
    });
    targets.dedup_by(|a, b| a.file == b.file && a.range.start == b.range.start);
}

fn push_marker(
    out: &mut Vec<GutterNavigationMarker>,
    line: u32,
    column: u32,
    kind: GutterNavigationKind,
    label: String,
    mut targets: Vec<GutterTarget>,
) {
    dedup(&mut targets);
    if targets.is_empty() {
        return;
    }
    out.push(GutterNavigationMarker {
        line,
        column,
        kind,
        label,
        targets,
    });
}

pub(crate) fn navigation(
    manager: &LspManager,
    file: &Path,
    content: &str,
) -> CoreResult<Vec<GutterNavigationMarker>> {
    let mut sources: Vec<(PathBuf, String)> = vec![(file.to_path_buf(), content.to_owned())];
    if let Ok(root) = manager.root_for(file) {
        let mut files = open_deveco_toolchain::discover(&root, false, cpp_file);
        files.retain(|p| p != file);
        files.truncate(256);
        for path in files {
            if let Ok(text) = manager.source_text(&path) {
                sources.push((path, text));
            }
        }
    }
    let mut parsed = Vec::new();
    for (path, text) in sources {
        if let Ok(data) = parse(path, &text) {
            parsed.push(data);
        }
    }
    let Some((current, others)) = parsed.split_first() else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    let current_header = is_header(&current.path);

    // Declaration <-> definition switches across header/source counterparts.
    for func in &current.funcs {
        let mut targets = Vec::new();
        for other in others {
            if is_header(&other.path) == current_header {
                continue;
            }
            for candidate in &other.funcs {
                if candidate.definition != func.definition
                    && candidate.name == func.name
                    && candidate.arity == func.arity
                    && candidate.owner == func.owner
                {
                    let label = match &candidate.owner {
                        Some(owner) => format!("{owner}::{}", candidate.name),
                        None => candidate.name.clone(),
                    };
                    targets.push(target(&other.path, label, candidate.range));
                }
            }
        }
        if !targets.is_empty() {
            let kind = if func.definition {
                GutterNavigationKind::Declaration
            } else {
                GutterNavigationKind::Definition
            };
            push_marker(
                &mut out,
                func.line,
                func.column,
                kind,
                func.name.clone(),
                targets,
            );
        }
    }

    // Type hierarchy and overrides in the active file.
    let all_types: Vec<(&FileData, &TypeDecl)> = parsed
        .iter()
        .flat_map(|data| data.types.iter().map(move |ty| (data, ty)))
        .collect();
    let all_funcs: Vec<(&FileData, &FuncDecl)> = parsed
        .iter()
        .flat_map(|data| data.funcs.iter().map(move |func| (data, func)))
        .collect();
    for ty in &current.types {
        let mut parents = Vec::new();
        for (data, other) in &all_types {
            if std::ptr::eq(*data, current) && std::ptr::eq(*other, ty) {
                continue;
            }
            if ty.bases.iter().any(|base| base == &other.name) {
                parents.push(target(&data.path, other.name.clone(), other.range));
            }
        }
        if !parents.is_empty() {
            push_marker(
                &mut out,
                ty.line,
                ty.column,
                GutterNavigationKind::Supermethod,
                ty.name.clone(),
                parents,
            );
        }
        let mut derived = Vec::new();
        for (data, other) in &all_types {
            if std::ptr::eq(*data, current) && std::ptr::eq(*other, ty) {
                continue;
            }
            if other.bases.iter().any(|base| base == &ty.name) {
                derived.push(target(&data.path, other.name.clone(), other.range));
            }
        }
        if !derived.is_empty() {
            push_marker(
                &mut out,
                ty.line,
                ty.column,
                GutterNavigationKind::Subclass,
                ty.name.clone(),
                derived,
            );
        }
        // Methods declared or defined for this type.
        for (source_data, func) in &all_funcs {
            if !std::ptr::eq(*source_data, current) {
                continue;
            }
            if func.owner.as_deref() != Some(ty.name.as_str()) {
                continue;
            }
            // Overrides: methods of a base class with the same name and arity.
            let mut overrides = Vec::new();
            for (data, base_ty) in &all_types {
                if !ty.bases.iter().any(|base| base == &base_ty.name) {
                    continue;
                }
                for candidate in preferred(data, &base_ty.name, &func.name, func.arity) {
                    let label = format!("{}::{}", base_ty.name, candidate.name);
                    overrides.push(target(&data.path, label, candidate.range));
                }
            }
            if !overrides.is_empty() {
                push_marker(
                    &mut out,
                    func.line,
                    func.column,
                    GutterNavigationKind::Override,
                    func.name.clone(),
                    overrides,
                );
            }
            // Implementations in derived types.
            let mut implementations = Vec::new();
            for (data, child_ty) in &all_types {
                if !child_ty.bases.iter().any(|base| base == &ty.name) {
                    continue;
                }
                for candidate in preferred(data, &child_ty.name, &func.name, func.arity) {
                    let label = format!("{}::{}", child_ty.name, candidate.name);
                    implementations.push(target(&data.path, label, candidate.range));
                }
            }
            if !implementations.is_empty() {
                push_marker(
                    &mut out,
                    func.line,
                    func.column,
                    GutterNavigationKind::Implemented,
                    func.name.clone(),
                    implementations,
                );
            }
        }
    }

    let mut merged: BTreeMap<(u32, u32, u8), GutterNavigationMarker> = BTreeMap::new();
    for item in out {
        let key = (item.line, item.column, item.kind as u8);
        merged
            .entry(key)
            .and_modify(|existing| {
                existing.targets.extend(item.targets.clone());
                dedup(&mut existing.targets);
            })
            .or_insert(item);
    }
    let mut rows: Vec<_> = merged.into_values().collect();
    rows.sort_by_key(|m| (m.line, m.column, m.kind as u8));
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::LspManager;
    use open_deveco_core::LspService;
    use std::fs;

    #[test]
    fn cpp_headers_switch_to_definitions_and_mark_hierarchy() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let header_path = root.join("Point.h");
        let source_path = root.join("Point.cpp");
        let header_text = "class Point {\npublic:\n  int get() const;\n};\nclass Special : public Point {\npublic:\n  int get() const override;\n};\n";
        let source_text = "#include \"Point.h\"\nint Point::get() const { return 1; }\n";
        fs::write(&header_path, header_text).unwrap();
        fs::write(&source_path, source_text).unwrap();
        let lsp = LspManager::new();
        lsp.configure_workspace(root, &Default::default());
        let rows = navigation(&lsp, &header_path, header_text).unwrap();
        let find = |line: u32, kind: GutterNavigationKind| {
            rows.iter()
                .find(|m| m.line == line && m.kind == kind)
                .unwrap_or_else(|| panic!("missing {kind:?} on line {line}: {rows:?}"))
        };
        let definition = find(2, GutterNavigationKind::Definition);
        assert_eq!(definition.targets[0].file, source_path);
        assert_eq!(definition.targets[0].range.start.line, 1);
        let subclass = find(0, GutterNavigationKind::Subclass);
        assert_eq!(subclass.targets[0].range.start.line, 4);
        let override_marker = find(6, GutterNavigationKind::Override);
        assert_eq!(override_marker.targets[0].range.start.line, 2);
        let implemented = find(2, GutterNavigationKind::Implemented);
        assert_eq!(implemented.targets[0].range.start.line, 6);

        let source_rows = navigation(&lsp, &source_path, source_text).unwrap();
        let declaration = source_rows
            .iter()
            .find(|m| m.line == 1 && m.kind == GutterNavigationKind::Declaration)
            .expect("declaration switch");
        assert_eq!(declaration.targets[0].file, header_path);
        assert_eq!(declaration.targets[0].range.start.line, 2);
    }
}
