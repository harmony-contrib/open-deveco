//! Record selection, field declarations and paired header/source edits.
//! Parse the supplied snapshots, including unsaved changes, without waiting
//! for the native server's asynchronous index.
use super::*;
use open_deveco_core::{FileEdit, TextEdit, TextRange, cpp::Field};
use regex::Regex;
use std::collections::BTreeSet;
use tree_sitter::Node;

pub(super) struct Class {
    pub record: Record,
    qualified: String,
    methods: BTreeSet<String>,
    insertion: usize,
    public: bool,
    body: String,
}

fn position(text: &str) -> TextPosition {
    TextPosition {
        line: text.bytes().filter(|&b| b == b'\n').count() as u32,
        column: text
            .rsplit('\n')
            .next()
            .unwrap_or_default()
            .encode_utf16()
            .count() as u32,
    }
}

fn field(text: &str, ty: &str, mut d: Node<'_>) -> Option<Field> {
    let start = d.start_byte();
    while matches!(d.kind(), "pointer_declarator" | "reference_declarator") {
        d = d
            .child_by_field_name("declarator")
            .or_else(|| d.named_child(0))?;
    }
    if d.kind() != "field_identifier" {
        return None;
    }
    let suffix = text[start..d.start_byte()].trim();
    if suffix.contains("&&") {
        return None;
    }
    let ty = format!("{ty} {suffix}").trim_end().to_owned();
    let writable = !suffix.contains('&')
        && !ty
            .rsplit('*')
            .next()?
            .split_ascii_whitespace()
            .any(|part| part == "const");
    Some(Field {
        name: text[d.byte_range()].into(),
        ty,
        writable,
    })
}

pub(super) fn record(text: &str, at: TextPosition) -> CoreResult<Class> {
    let offset = TextRange::byte_ranges(text, [TextRange { start: at, end: at }])?[0].start;
    let tree = parser()?
        .parse(text, None)
        .ok_or_else(|| invalid("cannot parse C++ record"))?;
    let mut stack = vec![tree.root_node()];
    let mut classes = Vec::new();
    while let Some(node) = stack.pop() {
        if matches!(node.kind(), "class_specifier" | "struct_specifier")
            && node.child_by_field_name("body").is_some()
            && node.child_by_field_name("name").is_some()
        {
            classes.push(node);
        } else if matches!(
            node.kind(),
            "translation_unit" | "namespace_definition" | "declaration_list"
        ) || node.kind().starts_with("preproc_")
        {
            stack.extend(node.named_children(&mut node.walk()));
        }
    }
    let class = classes
        .iter()
        .find(|n| n.byte_range().contains(&offset))
        .or_else(|| (classes.len() == 1).then(|| &classes[0]))
        .ok_or_else(|| invalid("select a non-template class or struct"))?;
    let name = &text[class.child_by_field_name("name").unwrap().byte_range()];
    let body = class.child_by_field_name("body").unwrap();
    if body.has_error() || name.contains("::") {
        return Err(invalid("incomplete or qualified C++ class"));
    }
    let mut namespaces = Vec::new();
    let mut ancestor = class.parent();
    while let Some(node) = ancestor {
        if node.kind() == "namespace_definition" {
            let ns = node
                .child_by_field_name("name")
                .ok_or_else(|| invalid("anonymous namespace"))?;
            namespaces.push(&text[ns.byte_range()]);
        }
        ancestor = node.parent();
    }
    namespaces.reverse();
    namespaces.push(name);
    let mut item = Class {
        record: Record {
            name: name.into(),
            fields: Vec::new(),
        },
        qualified: namespaces.join("::"),
        methods: BTreeSet::new(),
        insertion: body.end_byte() - 1,
        public: class.kind() == "struct_specifier",
        body: text[body.byte_range()].to_owned(),
    };
    for node in body.named_children(&mut body.walk()) {
        if node.kind() == "access_specifier" {
            item.public = &text[node.byte_range()] == "public";
            continue;
        }
        if !matches!(
            node.kind(),
            "field_declaration" | "function_definition" | "declaration"
        ) {
            continue;
        }
        let declarators: Vec<_> = node
            .children_by_field_name("declarator", &mut node.walk())
            .collect();
        for d in &declarators {
            if d.kind() == "function_declarator"
                && let Some(method) = d.child_by_field_name("declarator")
            {
                item.methods.insert(text[method.byte_range()].to_owned());
            }
        }
        if node.kind() != "field_declaration"
            || declarators.is_empty()
            || node.named_children(&mut node.walk()).any(|n| {
                matches!(
                    n.kind(),
                    "storage_class_specifier"
                        | "bitfield_clause"
                        | "attribute_declaration"
                        | "attribute_specifier"
                )
            })
        {
            continue;
        }
        let ty = text[node.start_byte()..declarators[0].start_byte()].trim();
        if ty.contains(['{', '}', '#', '\n']) {
            continue;
        }
        item.record
            .fields
            .extend(declarators.into_iter().filter_map(|d| field(text, ty, d)));
    }
    Ok(item)
}

fn edit(doc: Document<'_>, offset: usize, body: String) -> FileEdit {
    let at = position(&doc.text[..offset]);
    let new_text = if doc.text.contains("\r\n") {
        body.replace('\n', "\r\n")
    } else {
        body
    };
    FileEdit {
        file: doc.path.into(),
        edits: vec![TextEdit {
            range: TextRange { start: at, end: at },
            new_text,
        }],
    }
}

struct Method {
    declaration: String,
    definition: String,
    body: String,
}

fn has_pattern(body: &str, pattern: String) -> bool {
    Regex::new(&pattern)
        .ok()
        .is_some_and(|regex| regex.is_match(body))
}

fn copy_move_methods(class: &Class) -> CoreResult<Vec<Method>> {
    let name = &class.record.name;
    let scope = &class.qualified;
    let escaped = regex::escape(name);
    let qualified_name = format!(r"(?:[A-Za-z_][A-Za-z0-9_]*::)*{escaped}");
    let copy_ctor = has_pattern(
        &class.body,
        format!(r"\b{escaped}\s*\(\s*const\s+{qualified_name}\s*&"),
    );
    let move_ctor = has_pattern(
        &class.body,
        format!(r"\b{escaped}\s*\(\s*{qualified_name}\s*&&"),
    );
    let copy_assign = has_pattern(
        &class.body,
        format!(r"operator\s*=\s*\(\s*const\s+{qualified_name}\s*&"),
    );
    let move_assign = has_pattern(
        &class.body,
        format!(r"operator\s*=\s*\(\s*{qualified_name}\s*&&"),
    );
    let mut out = Vec::new();
    if !copy_ctor {
        out.push(Method {
            declaration: format!("{name}(const {name}&)"),
            definition: format!("{scope}::{name}(const {name}&)"),
            body: "= default;".into(),
        });
    }
    if !move_ctor {
        out.push(Method {
            declaration: format!("{name}({name}&&) noexcept"),
            definition: format!("{scope}::{name}({name}&&) noexcept"),
            body: "= default;".into(),
        });
    }
    if !copy_assign {
        out.push(Method {
            declaration: format!("{name}& operator=(const {name}&)"),
            definition: format!("{scope}& {scope}::operator=(const {name}&)"),
            body: "= default;".into(),
        });
    }
    if !move_assign {
        out.push(Method {
            declaration: format!("{name}& operator=({name}&&) noexcept"),
            definition: format!("{scope}& {scope}::operator=({name}&&) noexcept"),
            body: "= default;".into(),
        });
    }
    if out.is_empty() {
        return Err(invalid("copy/move members are already declared"));
    }
    Ok(out)
}

fn methods(class: &Class, kind: Generate, fields: &[String]) -> CoreResult<Vec<Method>> {
    let name = &class.record.name;
    let scope = &class.qualified;
    if kind == Generate::CopyMove {
        return copy_move_methods(class);
    }
    if kind == Generate::NapiBinding {
        return Err(invalid(
            "NAPI bindings are generated from the function under the cursor",
        ));
    }
    let selected: Vec<_> = class
        .record
        .fields
        .iter()
        .filter(|f| fields.contains(&f.name))
        .collect();
    if fields.is_empty() || selected.len() != fields.len() {
        return Err(invalid("select current C++ fields"));
    }
    let mut existing = class.methods.clone();
    let mut out = Vec::new();
    if kind == Generate::Constructor {
        if existing.contains(name) {
            return Err(invalid("constructor already declared"));
        }
        let args = selected
            .iter()
            .map(|f| format!("{} {}", f.ty, f.name))
            .collect::<Vec<_>>()
            .join(", ");
        let initializers = selected
            .iter()
            .map(|f| format!("{0}({0})", f.name))
            .collect::<Vec<_>>()
            .join(", ");
        out.push(Method {
            declaration: format!("{name}({args})"),
            definition: format!("{scope}::{name}({args})"),
            body: format!(": {initializers} {{}}"),
        });
    } else {
        for f in selected {
            let member = &f.name;
            let base = member
                .strip_prefix("m_")
                .unwrap_or(member)
                .trim_matches('_');
            let mut chars = base.chars();
            let Some(first) = chars.next() else { continue };
            let stem = format!("{}{}", first.to_uppercase(), chars.as_str());
            let ty = &f.ty;
            if matches!(kind, Generate::Getter | Generate::GetterSetter)
                && existing.insert(format!("get{stem}"))
            {
                out.push(Method {
                    declaration: format!("{ty} get{stem}() const"),
                    definition: format!("auto {scope}::get{stem}() const -> {ty}"),
                    body: format!("{{ return {member}; }}"),
                });
            }
            if f.writable
                && matches!(kind, Generate::Setter | Generate::GetterSetter)
                && existing.insert(format!("set{stem}"))
            {
                out.push(Method {
                    declaration: format!("void set{stem}({ty} value)"),
                    definition: format!("void {scope}::set{stem}({ty} value)"),
                    body: format!("{{ this->{member} = value; }}"),
                });
            }
        }
    }
    if out.is_empty() {
        return Err(invalid("no new methods for the selected fields"));
    }
    Ok(out)
}

pub(super) fn include_path_for(header: &Path, source: &Path) -> CoreResult<String> {
    let dir = source
        .parent()
        .ok_or_else(|| invalid("missing source directory"))?;
    let shared = dir
        .ancestors()
        .find(|p| header.starts_with(p))
        .ok_or_else(|| invalid("unrelated header and source files"))?;
    let levels = dir.strip_prefix(shared).unwrap().components().count();
    let relative = header
        .strip_prefix(shared)
        .unwrap()
        .to_str()
        .ok_or_else(|| invalid("header path encoding"))?
        .replace(std::path::MAIN_SEPARATOR, "/");
    if relative.is_empty() || relative.contains(['"', '\r', '\n', '\\']) {
        return Err(invalid("invalid C++ header path"));
    }
    Ok(format!("{}{relative}", "../".repeat(levels)))
}

pub(super) fn generate(
    header: Document<'_>,
    source: Option<Document<'_>>,
    at: TextPosition,
    kind: Generate,
    fields: &[String],
) -> CoreResult<WorkspaceEdit> {
    let class = record(header.text, at)?;
    let methods = methods(&class, kind, fields)?;
    let prefix = &header.text[..class.insertion];
    let line = prefix.rsplit('\n').next().unwrap_or_default();
    let indent = if line.trim().is_empty() { line } else { "" };
    let mut decl = if line.trim().is_empty() {
        String::new()
    } else {
        "\n".into()
    };
    if !class.public {
        decl.push_str(&format!("{indent}public:\n"));
    }
    let mut defs = String::new();
    for method in methods {
        decl.push_str(&format!("{indent}    {}", method.declaration));
        if source.is_some() {
            decl.push_str(";\n");
            defs.push_str(&format!("\n{} {}\n", method.definition, method.body));
        } else {
            decl.push_str(&format!(" {}\n", method.body));
        }
    }
    let mut plan = WorkspaceEdit::default();
    plan.file_edits
        .push(edit(header, class.insertion - indent.len(), decl));
    if let Some(src) = source {
        if src.path == header.path || src.path.extension().is_some_and(|ext| ext == "c") {
            return Err(invalid("expected a separate C++ source file"));
        }
        if src.text.trim().is_empty() {
            let name = include_path_for(header.path, src.path)?;
            defs.insert_str(0, &format!("#include \"{name}\"\n"));
        }
        plan.file_edits.push(edit(src, src.text.len(), defs));
    }
    Ok(plan)
}
