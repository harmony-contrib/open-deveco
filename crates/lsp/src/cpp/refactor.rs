//! Editor-level C/C++ refactorings. Transformations operate on the supplied
//! in-memory snapshots and produce a single validated `WorkspaceEdit`; the UI
//! applies it through the normal undoable edit path.
use super::*;
use open_deveco_core::cpp::RefactorKind;
use open_deveco_core::{FileEdit, TextEdit, TextRange};
use tree_sitter::Node;

pub(super) fn eol(text: &str) -> &'static str {
    if text.contains("\r\n") { "\r\n" } else { "\n" }
}

pub(super) fn normalize_eol(text: &str, eol: &str) -> String {
    let normalized = text.replace("\r\n", "\n");
    if eol == "\r\n" {
        normalized.replace('\n', "\r\n")
    } else {
        normalized
    }
}

pub(super) fn position_at(text: &str, byte: usize) -> TextPosition {
    let prefix = &text[..byte];
    TextPosition {
        line: prefix.bytes().filter(|&b| b == b'\n').count() as u32,
        column: prefix
            .rsplit('\n')
            .next()
            .unwrap_or_default()
            .encode_utf16()
            .count() as u32,
    }
}

pub(super) fn range_at(text: &str, start: usize, end: usize) -> TextRange {
    TextRange {
        start: position_at(text, start),
        end: position_at(text, end),
    }
}

pub(super) fn edit_range(doc: Document<'_>, start: usize, end: usize, new_text: &str) -> FileEdit {
    let eol = eol(doc.text);
    let new_text = normalize_eol(new_text, eol);
    FileEdit {
        file: doc.path.into(),
        edits: vec![TextEdit {
            range: range_at(doc.text, start, end),
            new_text,
        }],
    }
}

fn edit_insert(doc: Document<'_>, at: usize, new_text: &str) -> FileEdit {
    edit_range(doc, at, at, new_text)
}

fn range_bytes(text: &str, range: TextRange) -> CoreResult<(usize, usize)> {
    if range.end.line < range.start.line
        || (range.end.line == range.start.line && range.end.column < range.start.column)
    {
        return Err(invalid("invalid C++ selection"));
    }
    let bytes = TextRange::byte_ranges(text, [range])?;
    Ok((bytes[0].start, bytes[0].end))
}

fn parse_tree(text: &str) -> CoreResult<tree_sitter::Tree> {
    parser()?
        .parse(text, None)
        .ok_or_else(|| invalid("cannot parse C++ source"))
}

fn line_start(text: &str, byte: usize) -> usize {
    text[..byte].rfind('\n').map_or(0, |i| i + 1)
}

fn line_end(text: &str, byte: usize) -> usize {
    text[byte..].find('\n').map_or(text.len(), |i| byte + i + 1)
}

fn line_bounds(text: &str, start: usize, end: usize) -> CoreResult<(usize, usize)> {
    let start_line = line_start(text, start);
    let end_line = line_end(text, end.saturating_sub(1).max(start));
    if !text[start_line..start].trim().is_empty() {
        return Err(invalid("the C++ construct must start on its own line"));
    }
    let end_before_eol = text[end..end_line].trim_end_matches(['\r', '\n']);
    if !end_before_eol.trim().is_empty() {
        return Err(invalid("unexpected code after the C++ construct"));
    }
    Ok((start_line, end_line))
}

fn remove_lines(doc: Document<'_>, start: usize, end: usize) -> CoreResult<FileEdit> {
    let (a, b) = line_bounds(doc.text, start, end)?;
    Ok(edit_range(doc, a, b, ""))
}

fn line_indent(text: &str, byte: usize) -> String {
    let start = line_start(text, byte);
    text[start..byte]
        .chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .collect()
}

fn identifier_ok(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with(|c: char| c.is_ascii_digit())
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        && !matches!(
            name,
            "alignas"
                | "alignof"
                | "and"
                | "auto"
                | "bool"
                | "break"
                | "case"
                | "catch"
                | "char"
                | "class"
                | "const"
                | "constexpr"
                | "continue"
                | "default"
                | "delete"
                | "do"
                | "double"
                | "else"
                | "enum"
                | "explicit"
                | "export"
                | "extern"
                | "false"
                | "float"
                | "for"
                | "friend"
                | "if"
                | "inline"
                | "int"
                | "long"
                | "namespace"
                | "new"
                | "noexcept"
                | "nullptr"
                | "operator"
                | "private"
                | "protected"
                | "public"
                | "return"
                | "short"
                | "signed"
                | "sizeof"
                | "static"
                | "struct"
                | "switch"
                | "template"
                | "this"
                | "throw"
                | "true"
                | "try"
                | "typedef"
                | "typename"
                | "union"
                | "unsigned"
                | "using"
                | "virtual"
                | "void"
                | "volatile"
                | "while"
        )
}

fn nodes<'a>(root: Node<'a>) -> Vec<Node<'a>> {
    let mut out = Vec::new();
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        out.push(node);
        for child in node.named_children(&mut node.walk()) {
            stack.push(child);
        }
    }
    out
}

fn is_header(path: &Path) -> bool {
    header(path)
}

fn strip_leading_keywords(text: &str, keywords: &[&str]) -> String {
    let mut current = text.trim_start();
    loop {
        let mut changed = false;
        for word in keywords {
            if let Some(rest) = current.strip_prefix(word)
                && rest
                    .chars()
                    .next()
                    .is_none_or(|c| c.is_whitespace() || c == '(')
            {
                current = rest.trim_start();
                changed = true;
                break;
            }
        }
        if !changed {
            return current.to_owned();
        }
    }
}

fn splice(
    text: &str,
    base_start: usize,
    base_end: usize,
    replace: Option<(usize, usize)>,
    replacement: &str,
) -> String {
    match replace {
        Some((start, end)) if start >= base_start && end <= base_end => {
            let mut out = String::new();
            out.push_str(&text[base_start..start]);
            out.push_str(replacement);
            out.push_str(&text[end..base_end]);
            out
        }
        _ => text[base_start..base_end].to_owned(),
    }
}

struct Function<'a> {
    node: Node<'a>,
    body: Node<'a>,
    qualified: Option<Node<'a>>,
    name: String,
    name_range: (usize, usize),
    params: String,
    scope: Option<String>,
}

fn function_declarator<'a>(node: Node<'a>) -> Option<Node<'a>> {
    if node.kind() == "function_declarator" {
        return Some(node);
    }
    node.named_children(&mut node.walk())
        .find(|child| {
            matches!(
                child.kind(),
                "function_declarator"
                    | "pointer_declarator"
                    | "reference_declarator"
                    | "qualified_identifier"
                    | "template_function"
                    | "operator_name"
                    | "destructor_name"
                    | "identifier"
                    | "field_identifier"
                    | "function"
            )
        })
        .and_then(function_declarator)
}

fn inspect_function<'a>(text: &str, node: Node<'a>) -> CoreResult<Function<'a>> {
    let body = node
        .child_by_field_name("body")
        .ok_or_else(|| invalid("function has no body"))?;
    let declarator = node
        .child_by_field_name("declarator")
        .ok_or_else(|| invalid("function has no declarator"))?;
    let decl = function_declarator(declarator)
        .ok_or_else(|| invalid("function has no function declarator"))?;
    let name_node_full = decl
        .child_by_field_name("declarator")
        .ok_or_else(|| invalid("function has no name"))?;
    let (qualified, name_node, scope) = if name_node_full.kind() == "qualified_identifier" {
        let scope_node = name_node_full
            .child_by_field_name("scope")
            .ok_or_else(|| invalid("qualified function has no scope"))?;
        let name_node = name_node_full
            .child_by_field_name("name")
            .ok_or_else(|| invalid("qualified function has no name"))?;
        (
            Some(name_node_full),
            name_node,
            Some(text[scope_node.byte_range()].trim().to_owned()),
        )
    } else {
        let mut inner = name_node_full;
        while matches!(inner.kind(), "pointer_declarator" | "reference_declarator") {
            inner = inner
                .child_by_field_name("declarator")
                .or_else(|| inner.named_child(0))
                .ok_or_else(|| invalid("function has no name"))?;
        }
        let name_node = if inner.kind() == "qualified_identifier" {
            inner
                .child_by_field_name("name")
                .ok_or_else(|| invalid("qualified function has no name"))?
        } else {
            inner
        };
        let scope = if inner.kind() == "qualified_identifier" {
            inner
                .child_by_field_name("scope")
                .map(|s| text[s.byte_range()].trim().to_owned())
        } else {
            None
        };
        (
            if inner.kind() == "qualified_identifier" {
                Some(inner)
            } else {
                None
            },
            name_node,
            scope,
        )
    };
    let name = if matches!(name_node.kind(), "template_function" | "template_method") {
        name_node
            .child_by_field_name("name")
            .map(|n| text[n.byte_range()].to_owned())
            .unwrap_or_else(|| text[name_node.byte_range()].to_owned())
    } else {
        text[name_node.byte_range()].to_owned()
    };
    let params = decl
        .child_by_field_name("parameters")
        .map(|p| text[p.byte_range()].to_owned())
        .unwrap_or_default();
    Ok(Function {
        node,
        body,
        qualified,
        name,
        name_range: (name_node.start_byte(), name_node.end_byte()),
        params,
        scope,
    })
}

fn function_definitions<'a>(text: &str, root: Node<'a>) -> CoreResult<Vec<Function<'a>>> {
    let mut out = Vec::new();
    for node in nodes(root) {
        if node.kind() == "function_definition"
            && let Ok(function) = inspect_function(text, node)
        {
            out.push(function);
        }
    }
    Ok(out)
}

fn class_definitions<'a>(text: &str, root: Node<'a>) -> Vec<(Node<'a>, String)> {
    let mut out = Vec::new();
    for node in nodes(root) {
        if matches!(node.kind(), "class_specifier" | "struct_specifier")
            && node.child_by_field_name("body").is_some()
            && let Some(name_node) = node.child_by_field_name("name")
        {
            let name = text[name_node.byte_range()].to_owned();
            let mut parts = Vec::new();
            let mut ancestor = node.parent();
            while let Some(parent) = ancestor {
                if parent.kind() == "namespace_definition"
                    && let Some(ns) = parent.child_by_field_name("name")
                {
                    parts.push(text[ns.byte_range()].trim().to_owned());
                }
                ancestor = parent.parent();
            }
            parts.reverse();
            parts.push(name);
            out.push((node, parts.join("::")));
        }
    }
    out
}

fn normalize_params(value: &str) -> String {
    value
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
}

pub(super) fn prolog_insertion(text: &str) -> usize {
    let mut offset = 0usize;
    let mut inserted = 0usize;
    let mut in_block_comment = false;
    for raw in text.split_inclusive('\n') {
        let line = raw.trim_end_matches(['\r', '\n']);
        let trimmed = line.trim();
        let mut directive = false;
        if in_block_comment {
            if trimmed.contains("*/") {
                in_block_comment = false;
            }
            directive = true;
        } else if trimmed.is_empty() || trimmed.starts_with("//") {
            directive = true;
        } else if trimmed.starts_with("/*") {
            if !trimmed.contains("*/") {
                in_block_comment = true;
            }
            directive = true;
        } else if trimmed.starts_with("#pragma")
            || trimmed.starts_with("#include")
            || trimmed.starts_with("#ifndef")
            || trimmed.starts_with("#define")
        {
            directive = true;
        }
        offset += raw.len();
        if directive {
            inserted = offset;
        } else {
            break;
        }
    }
    inserted
}

fn insert_at_prolog(doc: Document<'_>, line: &str) -> FileEdit {
    let at = prolog_insertion(doc.text);
    let nl = eol(doc.text);
    let mut insertion = String::new();
    if at == 0 {
        insertion.push_str(line);
        insertion.push_str(nl);
        if !doc.text.is_empty() {
            insertion.push_str(nl);
        }
    } else if at >= doc.text.len() {
        if !doc.text.ends_with('\n') {
            insertion.push_str(nl);
        }
        insertion.push_str(line);
        insertion.push_str(nl);
    } else {
        let next_blank = doc.text[at..]
            .split_inclusive('\n')
            .next()
            .is_some_and(|l| l.trim().is_empty());
        insertion.push_str(line);
        insertion.push_str(nl);
        if !next_blank {
            insertion.push_str(nl);
        }
    }
    edit_insert(doc, at, &insertion)
}

fn class_for_method<'a>(
    header_doc: Document<'_>,
    root: Node<'a>,
    scope: Option<&str>,
    name: &str,
    offset: usize,
) -> CoreResult<(Node<'a>, String)> {
    let classes = class_definitions(header_doc.text, root);
    let wanted = scope
        .map(|s| s.rsplit("::").next().unwrap_or(s).to_owned())
        .or_else(|| {
            classes
                .iter()
                .find(|(class, _)| class.byte_range().contains(&offset))
                .map(|(_, q)| q.rsplit("::").next().unwrap_or(q).to_owned())
        });
    let class = match wanted {
        Some(name) => classes
            .iter()
            .find(|(_, q)| q.rsplit("::").next() == Some(name.as_str()))
            .or_else(|| {
                classes
                    .iter()
                    .find(|(class, _)| class.byte_range().contains(&offset))
            }),
        None => classes
            .iter()
            .find(|(class, _)| class.byte_range().contains(&offset)),
    }
    .or_else(|| {
        if classes.len() == 1 {
            classes.first()
        } else {
            None
        }
    })
    .ok_or_else(|| invalid(format!("class for `{name}` was not found in the header")))?;
    Ok((class.0, class.1.clone()))
}

fn define_outline(
    manager: &LspManager,
    root: &Path,
    path: &Path,
    files: &[PathBuf],
    buffers: &[Document<'_>],
    offset: usize,
) -> CoreResult<WorkspaceEdit> {
    if !is_header(path) {
        return Err(invalid("Define Outline requires the header file"));
    }
    let current = Buffers::new(files, buffers, path)?;
    let tree = parse_tree(&current.text)?;
    let function = nodes(tree.root_node())
        .into_iter()
        .filter(|n| {
            n.kind() == "function_definition" && n.start_byte() <= offset && offset <= n.end_byte()
        })
        .min_by_key(|n| n.end_byte() - n.start_byte())
        .ok_or_else(|| invalid("place the cursor on an inline member function"))?;
    let function = inspect_function(&current.text, function)?;
    let (class, qualified) = class_for_method(
        current.doc(),
        tree.root_node(),
        None,
        &function.name,
        function.node.start_byte(),
    )?;
    let body = class.child_by_field_name("body").unwrap();
    if !body.byte_range().contains(&function.node.start_byte()) {
        return Err(invalid(
            "place the cursor on an inline class member function",
        ));
    }
    if function
        .node
        .named_children(&mut function.node.walk())
        .any(|n| n.kind() == "field_initializer_list")
    {
        return Err(invalid(
            "constructor initializer lists cannot be outlined automatically",
        ));
    }
    let source_path = manager
        .counterpart(root, path, files, buffers)?
        .ok_or_else(|| invalid("no matching source file"))?;
    if is_header(&source_path) {
        return Err(invalid("the matching source file is another header"));
    }
    let source = Buffers::new(files, buffers, &source_path)?;
    let source_tree = parse_tree(&source.text)?;
    for other in function_definitions(&source.text, source_tree.root_node())? {
        if other.name == function.name
            && other
                .scope
                .as_deref()
                .is_some_and(|s| s.rsplit("::").next() == qualified.rsplit("::").next())
        {
            return Err(invalid(format!(
                "`{}` is already defined in {}",
                function.name,
                source_path.display()
            )));
        }
    }
    let header_decl = splice(
        &current.text,
        function.node.start_byte(),
        function.body.start_byte(),
        function.qualified.map(|q| (q.start_byte(), q.end_byte())),
        &function.name,
    );
    let decl = strip_leading_keywords(header_decl.trim_end(), &["inline"]);
    let decl = format!("{};", decl.trim_end());
    let replacement = if let Some(q) = function.qualified {
        let qualified_name = format!("{qualified}::{}", function.name);
        splice(
            &current.text,
            function.node.start_byte(),
            function.node.end_byte(),
            Some((q.start_byte(), q.end_byte())),
            &qualified_name,
        )
    } else {
        let (start, end) = function.name_range;
        splice(
            &current.text,
            function.node.start_byte(),
            function.node.end_byte(),
            Some((start, end)),
            &format!("{qualified}::{}", function.name),
        )
    };
    let definition =
        strip_leading_keywords(&replacement, &["virtual", "static", "inline", "explicit"]);
    let source_nl = eol(&source.text);
    let mut source_text = String::new();
    if source.text.trim().is_empty() {
        let include = include_path(path, &source_path)?;
        source_text.push_str(&format!("#include \"{include}\"{source_nl}{source_nl}"));
    } else {
        if !source.text.ends_with('\n') {
            source_text.push_str(source_nl);
        }
        if !source.text.ends_with("\n\n") && !source.text.ends_with("\r\n\r\n") {
            source_text.push_str(source_nl);
        }
    }
    source_text.push_str(definition.trim());
    source_text.push_str(source_nl);
    let mut plan = WorkspaceEdit::default();
    plan.file_edits.push(edit_range(
        current.doc(),
        function.node.start_byte(),
        function.node.end_byte(),
        &decl,
    ));
    plan.file_edits
        .push(edit_insert(source.doc(), source.text.len(), &source_text));
    Ok(plan)
}

struct Buffers {
    path: PathBuf,
    text: String,
}

impl Buffers {
    fn new(files: &[PathBuf], buffers: &[Document<'_>], path: &Path) -> CoreResult<Self> {
        if !files.iter().any(|file| file.as_path() == path)
            && !buffers.iter().any(|b| b.path == path)
        {
            return Err(invalid("file is outside the C/C++ workspace"));
        }
        let text = if let Some(buffer) = buffers.iter().find(|b| b.path == path) {
            buffer.text.to_owned()
        } else {
            std::fs::read_to_string(path).map_err(|e| invalid(e.to_string()))?
        };
        Ok(Self {
            path: path.to_path_buf(),
            text,
        })
    }
    fn doc(&self) -> Document<'_> {
        Document {
            path: &self.path,
            text: &self.text,
        }
    }
}

fn include_path(header: &Path, source: &Path) -> CoreResult<String> {
    super::members::include_path_for(header, source)
}

fn define_inline(
    manager: &LspManager,
    root: &Path,
    path: &Path,
    files: &[PathBuf],
    buffers: &[Document<'_>],
    offset: usize,
) -> CoreResult<WorkspaceEdit> {
    if is_header(path) {
        return Err(invalid("Define Inline requires the source file"));
    }
    let current = Buffers::new(files, buffers, path)?;
    let tree = parse_tree(&current.text)?;
    let node = nodes(tree.root_node())
        .into_iter()
        .filter(|n| {
            n.kind() == "function_definition" && n.start_byte() <= offset && offset <= n.end_byte()
        })
        .min_by_key(|n| n.end_byte() - n.start_byte())
        .ok_or_else(|| invalid("place the cursor on an out-of-line function definition"))?;
    let function = inspect_function(&current.text, node)?;
    let Some(scope) = function.scope.as_deref() else {
        return Err(invalid("select an out-of-line class member function"));
    };
    let header_path = manager
        .counterpart(root, path, files, buffers)?
        .filter(|p| is_header(p))
        .ok_or_else(|| invalid("no matching header file"))?;
    let header = Buffers::new(files, buffers, &header_path)?;
    let header_tree = parse_tree(&header.text)?;
    let (class, _qualified) = class_for_method(
        header.doc(),
        header_tree.root_node(),
        Some(scope),
        &function.name,
        offset,
    )?;
    let body = class.child_by_field_name("body").unwrap();
    let inline_name = if let Some(q) = function.qualified {
        splice(
            &current.text,
            function.node.start_byte(),
            function.node.end_byte(),
            Some((q.start_byte(), q.end_byte())),
            &function.name,
        )
    } else {
        current.text[function.node.byte_range()].to_owned()
    };
    let inline_text = strip_leading_keywords(&inline_name, &["inline"]);
    let mut replacement_node = None;
    for child in body.named_children(&mut body.walk()) {
        if child.kind() == "function_definition"
            && let Ok(existing) = inspect_function(&header.text, child)
            && existing.name == function.name
        {
            return Err(invalid(format!(
                "`{}` is already defined inline",
                function.name
            )));
        }
        if matches!(child.kind(), "declaration" | "field_declaration") {
            let mut found = false;
            for n in nodes(child) {
                if n.kind() == "function_declarator" {
                    let inner = n.child_by_field_name("declarator");
                    let name = inner
                        .and_then(|inner| {
                            if inner.kind() == "qualified_identifier" {
                                inner.child_by_field_name("name")
                            } else {
                                Some(inner)
                            }
                        })
                        .map(|n| header.text[n.byte_range()].trim().to_owned());
                    let params = n
                        .child_by_field_name("parameters")
                        .map(|p| header.text[p.byte_range()].to_owned())
                        .unwrap_or_default();
                    if name.as_deref() == Some(function.name.as_str()) {
                        found = normalize_params(&params) == normalize_params(&function.params);
                    }
                }
            }
            if found {
                replacement_node = Some(child);
                break;
            }
        }
    }
    let mut plan = WorkspaceEdit::default();
    let header_edit = if let Some(decl_node) = replacement_node {
        let mut text = inline_text.clone();
        let existing_specs = leading_specifiers(&header.text[decl_node.byte_range()]);
        for spec in existing_specs.split_whitespace() {
            if !text.split_whitespace().any(|word| word == spec)
                && matches!(spec, "virtual" | "static" | "explicit" | "constexpr")
            {
                text = format!("{spec} {text}");
            }
        }
        edit_range(
            header.doc(),
            decl_node.start_byte(),
            decl_node.end_byte(),
            &text,
        )
    } else {
        let close = body.end_byte() - 1;
        let close_line = line_start(&header.text, close);
        let closing = &header.text[close_line..close];
        let member_indent = format!(
            "{}    ",
            closing
                .chars()
                .take_while(|c| *c == ' ' || *c == '\t')
                .collect::<String>()
        );
        if closing.trim().is_empty() {
            let insertion = format!(
                "{}{}{}",
                member_indent,
                inline_text.trim(),
                eol(&header.text)
            );
            edit_insert(header.doc(), close_line, &insertion)
        } else {
            let insertion = format!(
                "{}{}{}{}",
                eol(&header.text),
                member_indent,
                inline_text.trim(),
                eol(&header.text)
            );
            edit_insert(header.doc(), close, &insertion)
        }
    };
    plan.file_edits.push(header_edit);
    plan.file_edits.push(remove_lines(
        current.doc(),
        function.node.start_byte(),
        function.node.end_byte(),
    )?);
    Ok(plan)
}

fn leading_specifiers(text: &str) -> String {
    let mut specs = Vec::new();
    let mut rest = text.trim_start();
    while let Some(word) = rest.split_whitespace().next() {
        if matches!(
            word,
            "virtual" | "static" | "explicit" | "inline" | "constexpr" | "friend"
        ) && rest[word.len()..]
            .chars()
            .next()
            .is_some_and(|c| c.is_whitespace())
        {
            specs.push(word.to_owned());
            rest = rest[word.len()..].trim_start();
        } else {
            break;
        }
    }
    specs.join(" ")
}

fn infer_rhs_type(text: &str, root: Node<'_>, rhs: &str) -> Option<String> {
    let rhs = rhs.trim();
    let expr = rhs.trim_end_matches(';').trim();
    if expr.is_empty() {
        return None;
    }
    if expr == "true" || expr == "false" {
        return Some("bool".into());
    }
    if expr == "nullptr" || expr == "NULL" {
        return Some("std::nullptr_t".into());
    }
    if let Some(new) = expr.strip_prefix("new ") {
        let ty = new
            .trim_start()
            .split(['[', '(', '{'])
            .next()
            .unwrap_or_default()
            .trim();
        if !ty.is_empty() {
            return Some(format!("{ty}*"));
        }
    }
    if let Some(inner) = template_call(expr, "make_unique") {
        return Some(format!("std::unique_ptr<{inner}>"));
    }
    if let Some(inner) = template_call(expr, "make_shared") {
        return Some(format!("std::shared_ptr<{inner}>"));
    }
    for cast in [
        "static_cast",
        "dynamic_cast",
        "const_cast",
        "reinterpret_cast",
    ] {
        if let Some(rest) = expr.strip_prefix(cast)
            && let Some(rest) = rest.trim_start().strip_prefix('<')
            && let Some(end) = matching_angle(rest)
        {
            return Some(rest[..end].trim().to_owned());
        }
    }
    if expr.starts_with('"')
        || expr.starts_with("u8\"")
        || expr.starts_with("R\"")
        || expr.starts_with("u8R\"")
    {
        return Some("const char*".into());
    }
    if expr.starts_with("L\"") {
        return Some("const wchar_t*".into());
    }
    if expr.starts_with('\'') {
        return Some("char".into());
    }
    let first = expr.chars().next()?;
    if first.is_ascii_digit() || first == '.' {
        let lower = expr.to_ascii_lowercase();
        if lower.ends_with('f') && !lower.starts_with("0x") {
            return Some("float".into());
        }
        if lower.contains('.') || (lower.contains('e') && !lower.starts_with("0x")) {
            return Some("double".into());
        }
        if lower.ends_with("ull") || lower.ends_with("llu") {
            return Some("unsigned long long".into());
        }
        if lower.ends_with("ll") {
            return Some("long long".into());
        }
        if lower.ends_with("ul") || lower.ends_with("lu") {
            return Some("unsigned long".into());
        }
        if lower.ends_with('l') {
            return Some("long".into());
        }
        if lower.ends_with('u') {
            return Some("unsigned int".into());
        }
        return Some("int".into());
    }
    if let Some(ty) = constructor_type(expr) {
        return Some(ty);
    }
    if let Some((left, op, right)) = top_level_binary(expr) {
        if matches!(op, "==" | "!=" | "<" | ">" | "<=" | ">=" | "&&" | "||") {
            return Some("bool".into());
        }
        let left = infer_rhs_type(text, root, left)?;
        let right = infer_rhs_type(text, root, right)?;
        if matches!(op, "+" | "-" | "*" | "/" | "%") {
            if left.contains("double") || right.contains("double") {
                return Some("double".into());
            }
            if left.contains("float") || right.contains("float") {
                return Some("float".into());
            }
            if left.replace("const", "").trim() == "char*"
                || right.replace("const", "").trim() == "char*"
            {
                return Some(if left.contains("std::string") {
                    "std::string".into()
                } else {
                    "const char*".into()
                });
            }
            if left.contains("std::string") || right.contains("std::string") {
                return Some("std::string".into());
            }
            if left.contains('*') {
                return Some(left);
            }
            return Some(if left == "unsigned int" || right == "unsigned int" {
                "unsigned int".into()
            } else if left == "long" || right == "long" {
                "long".into()
            } else {
                "int".into()
            });
        }
        return Some(left);
    }
    if identifier_ok(expr) {
        return symbol_type(text, root, expr).map(|ty| decay_type(&ty));
    }
    let name = expr
        .split('(')
        .next()
        .and_then(|head| head.rsplit("::").next())
        .and_then(|head| head.rsplit('.').next())
        .map(str::trim)
        .filter(|name| identifier_ok(name));
    if let Some(name) = name {
        if let Some(ty) = function_return_type(text, root, name) {
            return Some(ty);
        }
        if let Some(ty) = symbol_type(text, root, name) {
            return Some(decay_type(&ty));
        }
    }
    None
}

fn template_call(expr: &str, name: &str) -> Option<String> {
    let head = format!("{name}<");
    let start = expr.find(&head)?;
    let prefix = &expr[..start];
    if !prefix.is_empty() && !matches!(prefix, "std::" | "::std::") {
        return None;
    }
    let rest = &expr[start + head.len()..];
    let end = matching_angle(rest)?;
    Some(rest[..end].trim().to_owned())
}

fn matching_angle(text: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (index, ch) in text.char_indices() {
        match ch {
            '<' => depth += 1,
            '>' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
    }
    None
}

fn top_level_binary(expr: &str) -> Option<(&str, &str, &str)> {
    let bytes = expr.as_bytes();
    let mut depth = 0i32;
    let mut quote = None;
    let mut operators = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == b'\\' && q == b'"' {
                i += 2;
                continue;
            }
            if b == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        match b {
            b'"' | b'\'' => quote = Some(b),
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b'+' | b'-' | b'*' | b'/' | b'%' | b'<' | b'>' | b'=' | b'&' | b'|' if depth == 0 => {
                let rest = &expr[i..];
                let op = if rest.starts_with("==")
                    || rest.starts_with("!=")
                    || rest.starts_with("<=")
                    || rest.starts_with(">=")
                    || rest.starts_with("&&")
                    || rest.starts_with("||")
                {
                    &rest[..2]
                } else {
                    &rest[..1]
                };
                let left = expr[..i].trim();
                let right = expr[i + op.len()..].trim();
                if !left.is_empty() && !right.is_empty() && matches!(op.len(), 1 | 2) {
                    operators.push((i, op));
                }
                i += op.len();
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    let priority = |op: &str| match op {
        "+" | "-" => 0,
        "*" | "/" | "%" => 1,
        "==" | "!=" | "<" | ">" | "<=" | ">=" => 2,
        "&&" | "||" => 3,
        _ => 4,
    };
    let (index, op) = operators
        .into_iter()
        .min_by_key(|(index, op)| (priority(op), *index))?;
    Some((expr[..index].trim(), op, expr[index + op.len()..].trim()))
}

fn constructor_type(expr: &str) -> Option<String> {
    let cutoff = expr.find(['{', '(', '<']).unwrap_or(expr.len());
    if expr.as_bytes().get(cutoff) == Some(&b'<') {
        // `std::vector<int>{}` keeps the template arguments.
        let mut depth = 0usize;
        let mut end = None;
        for (index, ch) in expr.char_indices() {
            match ch {
                '<' => depth += 1,
                '>' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        end = Some(index + 1);
                        break;
                    }
                }
                _ => {}
            }
        }
        let ty = &expr[..end?];
        let name = ty.split(['<', ':']).next().unwrap_or_default().trim();
        if ty.contains("::") || name.chars().next().is_some_and(|c| c.is_ascii_uppercase()) {
            return Some(ty.trim().to_owned());
        }
        return None;
    }
    let ty = &expr[..cutoff];
    let ty = ty.trim();
    if ty.is_empty() {
        return None;
    }
    let valid = ty
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | ':' | '<' | '>' | ',' | ' ' | '*'))
        && (ty.contains("::")
            || ty.chars().next().is_some_and(|c| c.is_ascii_uppercase())
            || matches!(
                ty,
                "int" | "long" | "short" | "char" | "float" | "double" | "bool" | "size_t"
            ));
    if !valid {
        return None;
    }
    let rest = &expr[cutoff..];
    if rest.starts_with("{") || rest.starts_with("(") {
        // Reject a plain function call like `lowercase(...)`.
        if rest.starts_with("(")
            && !ty.contains("::")
            && !ty.chars().next().is_some_and(|c| c.is_ascii_uppercase())
        {
            return None;
        }
        return Some(ty.to_owned());
    }
    None
}

fn decay_type(ty: &str) -> String {
    let mut value = ty.trim().to_owned();
    while value.ends_with('&') {
        value.pop();
        value = value.trim_end().to_owned();
    }
    if value.ends_with(" const") {
        value.truncate(value.len() - " const".len());
    }
    if value.starts_with("const ") && !value.contains('*') {
        value = value["const ".len()..].trim_start().to_owned();
    }
    value
}

fn type_from_declaration(text: &str, node: Node<'_>, name: &str) -> Option<String> {
    let start = node.start_byte();
    let declarator = node.child_by_field_name("declarator")?;
    let mut decl_name = None;
    let mut target = declarator;
    while matches!(
        target.kind(),
        "pointer_declarator" | "reference_declarator" | "init_declarator"
    ) {
        target = target
            .child_by_field_name("declarator")
            .or_else(|| target.named_child(0))?;
    }
    if target.kind() == "identifier" || target.kind() == "field_identifier" {
        decl_name = Some(text[target.byte_range()].to_owned());
    }
    if decl_name.as_deref() != Some(name) {
        return None;
    }
    let raw = text[start..declarator.start_byte()].trim();
    let raw = strip_leading_keywords(raw, &["static", "inline", "extern", "constexpr", "mutable"]);
    let raw = raw.trim_end_matches(['*', '&']).trim();
    if raw.is_empty() {
        return None;
    }
    let marks = text[start..declarator.start_byte()]
        .trim_end()
        .chars()
        .rev()
        .take_while(|c| matches!(c, '*' | '&' | ' '))
        .collect::<String>()
        .chars()
        .rev()
        .collect::<String>();
    Some(format!("{raw}{}", marks.trim()))
}

fn symbol_type(text: &str, root: Node<'_>, name: &str) -> Option<String> {
    for node in nodes(root) {
        if matches!(
            node.kind(),
            "declaration" | "field_declaration" | "parameter_declaration"
        ) && let Some(ty) = type_from_declaration(text, node, name)
        {
            return Some(ty);
        }
    }
    None
}

fn function_return_type(text: &str, root: Node<'_>, name: &str) -> Option<String> {
    for node in nodes(root) {
        let candidate = match node.kind() {
            "function_definition" | "declaration" | "field_declaration" => node,
            _ => continue,
        };
        let mut declarator = candidate.child_by_field_name("declarator")?;
        if matches!(declarator.kind(), "init_declarator") {
            declarator = declarator.child_by_field_name("declarator")?;
        }
        let fn_decl = function_declarator(declarator)?;
        let inner = fn_decl.child_by_field_name("declarator")?;
        let found = if inner.kind() == "qualified_identifier" {
            inner.child_by_field_name("name")
        } else {
            Some(inner)
        }
        .map(|n| text[n.byte_range()].trim().to_owned());
        if found.as_deref() == Some(name) {
            let full = text[candidate.start_byte()..fn_decl.start_byte()].trim();
            let full = strip_leading_keywords(
                full,
                &[
                    "virtual", "static", "inline", "explicit", "friend", "extern",
                ],
            );
            let full = full.trim();
            if !full.is_empty() && !full.contains("auto") {
                return Some(full.to_owned());
            }
        }
    }
    None
}

fn expand_auto(
    path: &Path,
    files: &[PathBuf],
    buffers: &[Document<'_>],
    offset: usize,
) -> CoreResult<WorkspaceEdit> {
    let doc = Buffers::new(files, buffers, path)?;
    let tree = parse_tree(&doc.text)?;
    let root = tree.root_node();
    let auto_node = nodes(root)
        .into_iter()
        .find(|n| {
            n.kind() == "placeholder_type_specifier"
                && doc.text[n.byte_range()].trim() == "auto"
                && n.start_byte() <= offset
                && offset <= n.end_byte()
        })
        .or_else(|| {
            nodes(root)
                .into_iter()
                .find(|n| n.kind() == "auto" && n.start_byte() <= offset && offset <= n.end_byte())
        })
        .ok_or_else(|| invalid("place the cursor on an `auto` type"))?;
    let mut ancestor = auto_node.parent();
    let declaration = loop {
        match ancestor {
            Some(node) if matches!(node.kind(), "declaration" | "field_declaration") => break node,
            Some(node) => ancestor = node.parent(),
            None => {
                return Err(invalid(
                    "place the cursor on an `auto` variable declaration",
                ));
            }
        }
    };
    let init = nodes(declaration)
        .into_iter()
        .find(|n| n.kind() == "init_declarator")
        .ok_or_else(|| invalid("`auto` needs an initializer to expand"))?;
    let value = init
        .child_by_field_name("value")
        .or_else(|| init.child_by_field_name("initializer"))
        .ok_or_else(|| invalid("`auto` declaration has no initializer"))?;
    let rhs = &doc.text[value.byte_range()];
    let ty = infer_rhs_type(&doc.text, root, rhs).ok_or_else(|| {
        invalid("cannot infer the type of `auto` from this initializer; use an explicit type")
    })?;
    Ok(WorkspaceEdit {
        file_edits: vec![edit_range(
            doc.doc(),
            auto_node.start_byte(),
            auto_node.end_byte(),
            &ty,
        )],
        ..Default::default()
    })
}

fn expression_kind(kind: &str) -> bool {
    matches!(
        kind,
        "identifier"
            | "field_identifier"
            | "number_literal"
            | "string_literal"
            | "raw_string_literal"
            | "char_literal"
            | "true"
            | "false"
            | "null"
            | "nullptr"
            | "binary_expression"
            | "unary_expression"
            | "update_expression"
            | "call_expression"
            | "field_expression"
            | "subscript_expression"
            | "conditional_expression"
            | "parenthesized_expression"
            | "cast_expression"
            | "assignment_expression"
            | "comma_expression"
            | "new_expression"
            | "delete_expression"
            | "compound_literal_expression"
            | "keyword_argument"
            | "sizeof_expression"
    )
}

fn expression_for_selection<'a>(
    text: &str,
    root: Node<'a>,
    start: usize,
    end: usize,
) -> CoreResult<Node<'a>> {
    if start != end {
        let trimmed_start = start + text[start..end].len() - text[start..end].trim_start().len();
        let trimmed_end = end - (text[start..end].len() - text[start..end].trim_end().len());
        return nodes(root)
            .into_iter()
            .find(|n| {
                expression_kind(n.kind())
                    && n.start_byte() == trimmed_start
                    && n.end_byte() == trimmed_end
            })
            .ok_or_else(|| invalid("select a complete C++ expression"));
    }
    let mut node = nodes(root)
        .into_iter()
        .filter(|n| expression_kind(n.kind()) && n.start_byte() <= start && start <= n.end_byte())
        .min_by_key(|n| n.end_byte() - n.start_byte())
        .ok_or_else(|| invalid("place the cursor on a C++ expression"))?;
    loop {
        let next = node.named_children(&mut node.walk()).find(|child| {
            expression_kind(child.kind())
                && child.start_byte() <= start
                && start <= child.end_byte()
        });
        let Some(child) = next else { break };
        node = child;
    }
    Ok(node)
}

fn extract_variable(
    path: &Path,
    files: &[PathBuf],
    buffers: &[Document<'_>],
    start: usize,
    end: usize,
    name: &str,
) -> CoreResult<WorkspaceEdit> {
    if !identifier_ok(name) {
        return Err(invalid("enter a valid C++ variable name"));
    }
    let doc = Buffers::new(files, buffers, path)?;
    let tree = parse_tree(&doc.text)?;
    let root = tree.root_node();
    let expr = expression_for_selection(&doc.text, root, start, end)?;
    let mut ancestor = expr.parent();
    while let Some(parent) = ancestor {
        if matches!(
            parent.kind(),
            "init_declarator" | "pointer_declarator" | "reference_declarator"
        ) && parent
            .child_by_field_name("declarator")
            .is_some_and(|decl| {
                decl.byte_range().contains(&expr.start_byte()) && expr.end_byte() <= decl.end_byte()
            })
        {
            return Err(invalid("select an expression, not a declaration name"));
        }
        if parent.kind() == "parameter_declaration" {
            return Err(invalid("select an expression, not a declaration name"));
        }
        if parent.kind() == "compound_statement" {
            break;
        }
        ancestor = parent.parent();
    }
    let statement = {
        let mut current = expr;
        loop {
            let parent = current
                .parent()
                .ok_or_else(|| invalid("expression is outside a C++ statement"))?;
            if matches!(
                parent.kind(),
                "expression_statement" | "return_statement" | "declaration" | "field_declaration"
            ) {
                break parent;
            }
            if parent.kind() == "compound_statement" {
                return Err(invalid("select an expression inside a C++ statement"));
            }
            current = parent;
        }
    };
    let parent_kind = statement.parent().map(|p| p.kind()).unwrap_or_default();
    if !matches!(
        parent_kind,
        "compound_statement" | "translation_unit" | "declaration_list" | "field_declaration_list"
    ) {
        return Err(invalid("extract variable requires a brace-enclosed block"));
    }
    let expr_text = &doc.text[expr.byte_range()];
    let ty = infer_rhs_type(&doc.text, root, expr_text).unwrap_or_else(|| "auto".into());
    let indent = line_indent(&doc.text, statement.start_byte());
    let line = line_start(&doc.text, statement.start_byte());
    if !doc.text[line..statement.start_byte()].trim().is_empty() {
        return Err(invalid(
            "extract variable requires the statement on its own line",
        ));
    }
    let eol = eol(&doc.text);
    let declaration = format!("{ty} {name} = {expr_text};");
    let insert = format!("{indent}{declaration}{eol}");
    let mut edits = vec![
        TextEdit {
            range: range_at(&doc.text, line, line),
            new_text: normalize_eol(&insert, eol),
        },
        TextEdit {
            range: range_at(&doc.text, expr.start_byte(), expr.end_byte()),
            new_text: name.to_owned(),
        },
    ];
    edits.sort_by_key(|e| (e.range.start.line, e.range.start.column));
    Ok(WorkspaceEdit {
        file_edits: vec![FileEdit {
            file: doc.path.clone(),
            edits,
        }],
        ..Default::default()
    })
}

fn top_level_arguments(text: &str, node: Node<'_>) -> Vec<String> {
    let raw = &text[node.byte_range()];
    let inner = raw
        .strip_prefix('(')
        .and_then(|s| s.strip_suffix(')'))
        .unwrap_or(raw);
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut quote = None;
    let mut start = 0usize;
    for (index, ch) in inner.char_indices() {
        match (ch, quote) {
            (c, Some(q)) if c == q => quote = None,
            (c, Some(q)) if c == '\\' && q == '"' => {}
            ('"', None) | ('\'', None) => quote = Some(ch),
            ('(', None) | ('[' | '{' | '<', None) => depth += 1,
            (')' | ']' | '}' | '>', None) => depth = (depth - 1).max(0),
            (',', None) if depth == 0 => {
                parts.push(inner[start..index].trim().to_owned());
                start = index + 1;
            }
            _ => {}
        }
    }
    let tail = inner[start..].trim();
    if !tail.is_empty() {
        parts.push(tail.to_owned());
    }
    parts
}

fn replace_word(text: &str, name: &str, replacement: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut offset = 0usize;
    while let Some(index) = text[offset..].find(name) {
        let start = offset + index;
        let end = start + name.len();
        let before_ok = start == 0
            || !text[..start]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
        let after_ok = end == text.len()
            || !text[end..]
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
        out.push_str(&text[offset..start]);
        if before_ok && after_ok {
            out.push_str(replacement);
        } else {
            out.push_str(name);
        }
        offset = end;
    }
    out.push_str(&text[offset..]);
    out
}

fn inline_refactor(
    path: &Path,
    files: &[PathBuf],
    buffers: &[Document<'_>],
    offset: usize,
) -> CoreResult<WorkspaceEdit> {
    let doc = Buffers::new(files, buffers, path)?;
    let tree = parse_tree(&doc.text)?;
    let root = tree.root_node();
    let leaf = nodes(root)
        .into_iter()
        .filter(|n| {
            matches!(
                n.kind(),
                "identifier" | "field_identifier" | "function_declarator" | "function_definition"
            ) && n.start_byte() <= offset
                && offset <= n.end_byte()
        })
        .min_by_key(|n| n.end_byte() - n.start_byte())
        .ok_or_else(|| invalid("place the cursor on a C++ function or variable"))?;
    let name = if leaf.kind() == "function_definition" {
        inspect_function(&doc.text, leaf)?.name
    } else if leaf.kind() == "function_declarator" {
        leaf.child_by_field_name("declarator")
            .map(|n| doc.text[n.byte_range()].trim().to_owned())
            .unwrap_or_default()
    } else {
        doc.text[leaf.byte_range()].to_owned()
    };
    if !identifier_ok(&name) {
        return Err(invalid(
            "place the cursor on a C++ function or variable name",
        ));
    }
    // Local variable: one declarator with an initializer.
    let enclosing_function = |at: usize| -> Option<usize> {
        nodes(root)
            .into_iter()
            .filter(|n| {
                n.kind() == "function_definition" && n.start_byte() <= at && at <= n.end_byte()
            })
            .min_by_key(|n| n.end_byte() - n.start_byte())
            .map(|n| n.start_byte())
    };
    let current_function = enclosing_function(offset);
    let mut declaration = None;
    for node in nodes(root) {
        if node.kind() == "declaration"
            && let Some(declarator) = node.child_by_field_name("declarator")
            && declarator.kind() == "init_declarator"
            && let Some(inner) = declarator.child_by_field_name("declarator")
            && doc.text[inner.byte_range()].trim() == name
            && enclosing_function(node.start_byte()) == current_function
        {
            declaration = Some(node);
            break;
        }
    }
    if let Some(node) = declaration {
        let declarator = node.child_by_field_name("declarator").unwrap();
        if node
            .children_by_field_name("declarator", &mut node.walk())
            .count()
            > 1
        {
            return Err(invalid("cannot inline a multi-variable declaration"));
        }
        let header = &doc.text[node.start_byte()..declarator.start_byte()];
        if header.contains('&') || header.contains("static") || header.contains("volatile") {
            return Err(invalid("cannot inline a reference or static variable"));
        }
        let value = declarator
            .child_by_field_name("value")
            .or_else(|| declarator.child_by_field_name("initializer"))
            .ok_or_else(|| invalid("variable has no initializer to inline"))?;
        let expr = doc.text[value.byte_range()].trim().to_owned();
        let mut scope = node;
        while let Some(parent) = scope.parent() {
            if parent.kind() == "function_definition" {
                scope = parent;
                break;
            }
            scope = parent;
        }
        if scope.kind() != "function_definition" {
            return Err(invalid("only local variables can be inlined"));
        }
        let mut edits = Vec::new();
        for other in nodes(scope) {
            if other.kind() != "identifier" || doc.text[other.byte_range()] != name {
                continue;
            }
            if other.byte_range()
                == declarator
                    .child_by_field_name("declarator")
                    .map(|d| d.byte_range())
                    .unwrap_or_default()
            {
                continue;
            }
            // Check for assignment target or address-of/update.
            let mut bad = false;
            let mut ancestor = other.parent();
            while let Some(parent) = ancestor {
                if parent.kind() == "assignment_expression"
                    && parent
                        .child_by_field_name("left")
                        .is_some_and(|left| left.byte_range().contains(&other.start_byte()))
                {
                    bad = true;
                    break;
                }
                if parent.kind() == "update_expression" {
                    bad = true;
                    break;
                }
                if parent.kind() == "unary_expression"
                    && doc.text[parent.byte_range()].trim_start().starts_with('&')
                {
                    bad = true;
                    break;
                }
                if parent.kind() == "function_definition" {
                    break;
                }
                ancestor = parent.parent();
            }
            if bad {
                return Err(invalid(
                    "cannot inline a variable that is modified or has its address taken",
                ));
            }
            edits.push(TextEdit {
                range: range_at(&doc.text, other.start_byte(), other.end_byte()),
                new_text: format!("({expr})"),
            });
        }
        let mut lines = remove_lines(doc.doc(), node.start_byte(), node.end_byte())?;
        if lines.edits.is_empty() {
            return Err(invalid("cannot inline this variable declaration"));
        }
        let mut all = std::mem::take(&mut lines.edits);
        all.extend(edits);
        all.sort_by_key(|e| (e.range.start.line, e.range.start.column));
        return Ok(WorkspaceEdit {
            file_edits: vec![FileEdit {
                file: doc.path.clone(),
                edits: all,
            }],
            ..Default::default()
        });
    }
    // Function: inline a single-return function.
    let function = function_definitions(&doc.text, root)?
        .into_iter()
        .find(|f| f.name == name)
        .ok_or_else(|| invalid("no inlineable C++ function or variable at cursor"))?;
    let body = function.body;
    if body.kind() != "compound_statement" {
        return Err(invalid(
            "only functions with a single return statement can be inlined",
        ));
    }
    let statements = body.named_children(&mut body.walk()).collect::<Vec<_>>();
    if statements.len() != 1 || statements[0].kind() != "return_statement" {
        return Err(invalid(
            "only functions with a single return statement can be inlined",
        ));
    }
    let return_text = doc.text[statements[0].byte_range()].trim();
    let expr = return_text
        .strip_prefix("return")
        .unwrap_or(return_text)
        .trim()
        .trim_end_matches(';')
        .trim();
    if expr.contains(&format!("{name}(")) {
        return Err(invalid("recursive functions cannot be inlined"));
    }
    let declarator = function
        .node
        .child_by_field_name("declarator")
        .and_then(function_declarator)
        .ok_or_else(|| invalid("function has no declarator"))?;
    let params_node = declarator
        .child_by_field_name("parameters")
        .ok_or_else(|| invalid("function has no parameters"))?;
    let params = top_level_arguments(&doc.text, params_node);
    let mut param_names = Vec::new();
    for param in &params {
        let name = param
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .rfind(|part| !part.is_empty())
            .unwrap_or_default();
        if !identifier_ok(name) || param.trim() == "void" || param.trim().is_empty() {
            return Err(invalid("function parameters cannot be mapped for inlining"));
        }
        param_names.push(name.to_owned());
    }
    let cursor_in_call = nodes(root)
        .into_iter()
        .filter(|n| {
            n.kind() == "call_expression"
                && n.start_byte() <= offset
                && offset <= n.end_byte()
                && n.child_by_field_name("function")
                    .is_some_and(|f| doc.text[f.byte_range()].trim() == name)
        })
        .min_by_key(|n| n.end_byte() - n.start_byte());
    let mut calls = Vec::new();
    for node in nodes(root) {
        if node.kind() == "call_expression"
            && node
                .child_by_field_name("function")
                .is_some_and(|f| doc.text[f.byte_range()].trim() == name)
        {
            if let Some(target) = cursor_in_call
                && target.byte_range() != node.byte_range()
            {
                continue;
            }
            calls.push(node);
        }
    }
    if calls.is_empty() {
        return Err(invalid("no call sites to inline"));
    }
    let mut edits = Vec::new();
    for call in calls {
        let args_node = call
            .child_by_field_name("arguments")
            .ok_or_else(|| invalid("call has no arguments"))?;
        let args = if doc.text[args_node.byte_range()].trim() == "()" {
            Vec::new()
        } else {
            top_level_arguments(&doc.text, args_node)
        };
        if args.len() != param_names.len() {
            return Err(invalid("inlined call has a different argument count"));
        }
        let mut value = expr.to_owned();
        for (param, arg) in param_names.iter().zip(args.iter()) {
            value = replace_word(&value, param, &format!("({arg})"));
        }
        let replacement = if value.starts_with('(') && value.ends_with(')') {
            value
        } else {
            format!("({value})")
        };
        edits.push(TextEdit {
            range: range_at(&doc.text, call.start_byte(), call.end_byte()),
            new_text: replacement,
        });
    }
    if cursor_in_call.is_none() {
        let mut lines = remove_lines(
            doc.doc(),
            function.node.start_byte(),
            function.node.end_byte(),
        )?;
        edits.extend(std::mem::take(&mut lines.edits));
    }
    edits.sort_by_key(|e| (e.range.start.line, e.range.start.column));
    Ok(WorkspaceEdit {
        file_edits: vec![FileEdit {
            file: doc.path.clone(),
            edits,
        }],
        ..Default::default()
    })
}

fn extract_define(
    path: &Path,
    files: &[PathBuf],
    buffers: &[Document<'_>],
    start: usize,
    end: usize,
    name: &str,
) -> CoreResult<WorkspaceEdit> {
    if !identifier_ok(name) {
        return Err(invalid("enter a valid C++ macro name"));
    }
    let doc = Buffers::new(files, buffers, path)?;
    let text = &doc.text;
    if start >= end || text[start..end].trim().is_empty() {
        return Err(invalid("select code to extract into a #define macro"));
    }
    let raw = &text[start..end];
    let leading = raw.len() - raw.trim_start().len();
    let trailing = raw.len() - raw.trim_end().len();
    let start = start + leading;
    let end = end - trailing;
    let selected = &text[start..end];
    if selected.starts_with('#') {
        return Err(invalid(
            "cannot extract a preprocessor directive into a macro",
        ));
    }
    let existing = text.lines().any(|line| {
        line.trim_start().strip_prefix("#define").and_then(|rest| {
            rest.trim_start()
                .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .next()
        }) == Some(name)
    });
    if existing {
        return Err(invalid(format!("macro `{name}` is already defined")));
    }
    let nl = eol(text);
    let normalized = selected.replace("\r\n", "\n");
    let lines = normalized.lines().collect::<Vec<_>>();
    let mut macro_text = format!("#define {name} {}", lines[0].trim());
    for line in &lines[1..] {
        macro_text.push_str(" \\");
        macro_text.push_str(nl);
        macro_text.push_str("    ");
        macro_text.push_str(line.trim());
    }
    let mut file_edit = insert_at_prolog(doc.doc(), &macro_text);
    file_edit.edits.push(TextEdit {
        range: range_at(text, start, end),
        new_text: name.to_owned(),
    });
    file_edit
        .edits
        .sort_by_key(|e| (e.range.start.line, e.range.start.column));
    Ok(WorkspaceEdit {
        file_edits: vec![file_edit],
        ..Default::default()
    })
}

fn negate_condition(condition: &str) -> String {
    let condition = condition.trim();
    if let Some(rest) = condition.strip_prefix('!')
        && balanced(rest.trim())
        && !rest.trim().is_empty()
        && !rest.trim().contains(['&', '|', '?', ','])
    {
        return rest.trim().to_owned();
    }
    if let Some((left, op, right)) = top_level_comparison(condition) {
        let inverse = match op {
            "==" => "!=",
            "!=" => "==",
            "<=" => ">",
            ">=" => "<",
            "<" => ">=",
            ">" => "<=",
            _ => "",
        };
        if !inverse.is_empty() {
            return format!("{left} {inverse} {right}");
        }
    }
    if condition
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | ':' | '-' | '>'))
        && !condition.is_empty()
    {
        return format!("!{condition}");
    }
    format!("!({condition})")
}

fn balanced(text: &str) -> bool {
    let mut depth = 0i32;
    for ch in text.chars() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth -= 1;
                if depth < 0 {
                    return false;
                }
            }
            _ => {}
        }
    }
    depth == 0
}

fn top_level_comparison(condition: &str) -> Option<(&str, &str, &str)> {
    let mut depth = 0i32;
    let bytes = condition.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            _ if depth == 0 && condition.is_char_boundary(i) => {
                for op in ["==", "!=", "<=", ">=", "<", ">"] {
                    if condition[i..].starts_with(op)
                        && !(op == "<" && condition[i..].starts_with("<="))
                        && !(op == ">" && condition[i..].starts_with(">="))
                    {
                        let left = condition[..i].trim();
                        let right = condition[i + op.len()..].trim();
                        if !left.is_empty() && !right.is_empty() {
                            return Some((left, op, right));
                        }
                    }
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn swap_if_branches(
    path: &Path,
    files: &[PathBuf],
    buffers: &[Document<'_>],
    offset: usize,
) -> CoreResult<WorkspaceEdit> {
    let doc = Buffers::new(files, buffers, path)?;
    let text = &doc.text;
    let tree = parse_tree(text)?;
    let root = tree.root_node();
    let statement = nodes(root)
        .into_iter()
        .filter(|n| {
            n.kind() == "if_statement"
                && n.start_byte() <= offset
                && offset <= n.end_byte()
                && n.child_by_field_name("alternative").is_some()
        })
        .min_by_key(|n| n.end_byte() - n.start_byte())
        .ok_or_else(|| invalid("place the cursor on an `if` statement with an `else` branch"))?;
    let condition_clause = statement
        .child_by_field_name("condition")
        .ok_or_else(|| invalid("if statement has no condition"))?;
    let condition_value = condition_clause
        .child_by_field_name("value")
        .or_else(|| condition_clause.named_child(0))
        .ok_or_else(|| invalid("if statement condition is not an expression"))?;
    if condition_value.kind() == "declaration" {
        return Err(invalid(
            "if-with-initializer cannot be swapped automatically",
        ));
    }
    let consequence = statement
        .child_by_field_name("consequence")
        .ok_or_else(|| invalid("if statement has no body"))?;
    let alternative = statement
        .child_by_field_name("alternative")
        .ok_or_else(|| invalid("if statement has no else branch"))?;
    let else_body = alternative
        .named_children(&mut alternative.walk())
        .last()
        .ok_or_else(|| invalid("else branch has no body"))?;
    let condition = negate_condition(&text[condition_value.byte_range()]);
    let head = &text[statement.start_byte()..condition_clause.start_byte()];
    let after_cond = &text[condition_clause.end_byte()..consequence.start_byte()];
    let then_text = &text[consequence.byte_range()];
    let before_else = &text[consequence.end_byte()..alternative.start_byte()];
    let else_prefix = &text[alternative.start_byte()..else_body.start_byte()];
    let else_text = &text[else_body.byte_range()];
    let first = if else_body.kind() == "if_statement" && !else_text.starts_with('{') {
        format!("{{ {else_text} }}")
    } else {
        else_text.to_owned()
    };
    let replacement =
        format!("{head}({condition}){after_cond}{first}{before_else}{else_prefix}{then_text}");
    Ok(WorkspaceEdit {
        file_edits: vec![edit_range(
            doc.doc(),
            statement.start_byte(),
            statement.end_byte(),
            &replacement,
        )],
        ..Default::default()
    })
}

fn decode_string_literal(inner: &str) -> CoreResult<String> {
    let mut out = String::new();
    let mut chars = inner.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        let Some(next) = chars.next() else {
            return Err(invalid("unterminated escape sequence"));
        };
        match next {
            'n' => out.push('\n'),
            't' => out.push('\t'),
            'r' => out.push('\r'),
            '\\' => out.push('\\'),
            '"' => out.push('"'),
            '\'' => out.push('\''),
            '?' => out.push('?'),
            'a' => out.push('\u{7}'),
            'b' => out.push('\u{8}'),
            'f' => out.push('\u{c}'),
            'v' => out.push('\u{b}'),
            '0' => out.push('\0'),
            'x' | 'u' | 'U' | '1'..='7' => {
                return Err(invalid(
                    "numeric or universal escape sequences cannot be converted to a raw string",
                ));
            }
            other => {
                out.push('\\');
                out.push(other);
            }
        }
    }
    Ok(out)
}

fn encode_string_literal(inner: &str) -> String {
    let mut out = String::new();
    for ch in inner.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\x{:02x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

fn convert_raw_string(
    path: &Path,
    files: &[PathBuf],
    buffers: &[Document<'_>],
    start: usize,
    end: usize,
) -> CoreResult<WorkspaceEdit> {
    let doc = Buffers::new(files, buffers, path)?;
    let text = &doc.text;
    let tree = parse_tree(text)?;
    let node = nodes(tree.root_node())
        .into_iter()
        .filter(|n| {
            matches!(n.kind(), "string_literal" | "raw_string_literal")
                && n.start_byte() <= start
                && end <= n.end_byte()
        })
        .min_by_key(|n| n.end_byte() - n.start_byte())
        .ok_or_else(|| invalid("place the cursor on a C++ string literal"))?;
    let literal = &text[node.byte_range()];
    let replacement = if node.kind() == "string_literal" {
        let quote = literal
            .find('"')
            .ok_or_else(|| invalid("malformed string literal"))?;
        let prefix = &literal[..quote];
        if !matches!(prefix, "" | "L" | "u" | "U" | "u8") || !literal.ends_with('"') {
            return Err(invalid("unsupported string literal prefix"));
        }
        let inner = &literal[quote + 1..literal.len() - 1];
        let decoded = decode_string_literal(inner)?;
        let mut delimiter = String::from("cpp");
        let mut index = 0usize;
        while decoded.contains(&format!("){delimiter}\"")) {
            index += 1;
            delimiter = format!("cpp{index}");
        }
        format!("{prefix}R\"{delimiter}({decoded}){delimiter}\"")
    } else {
        let r = literal
            .find("R\"")
            .ok_or_else(|| invalid("malformed raw string literal"))?;
        let prefix = &literal[..r];
        if !matches!(prefix, "" | "L" | "u" | "U" | "u8") {
            return Err(invalid("unsupported raw string literal prefix"));
        }
        let after = &literal[r + 2..];
        let open = after
            .find('(')
            .ok_or_else(|| invalid("raw string literal has no opening parenthesis"))?;
        let delimiter = &after[..open];
        let closing = format!("){delimiter}\"");
        let content_start = r + 2 + open + 1;
        let content_end = literal
            .len()
            .checked_sub(closing.len())
            .filter(|end| *end >= content_start && literal.ends_with(&closing))
            .ok_or_else(|| invalid("raw string literal has no closing delimiter"))?;
        let content = &literal[content_start..content_end];
        format!("{prefix}\"{}\"", encode_string_literal(content))
    };
    Ok(WorkspaceEdit {
        file_edits: vec![edit_range(
            doc.doc(),
            node.start_byte(),
            node.end_byte(),
            &replacement,
        )],
        ..Default::default()
    })
}

fn qualified_at(text: &str, root: Node<'_>, offset: usize) -> Option<String> {
    for node in nodes(root) {
        if node.kind() == "qualified_identifier"
            && node.start_byte() <= offset
            && offset <= node.end_byte()
        {
            let raw = text[node.byte_range()].trim();
            if let Some((scope, _)) = raw.rsplit_once("::") {
                return Some(scope.trim().to_owned());
            }
        }
    }
    let bytes = text.as_bytes();
    let mut start = offset.min(bytes.len());
    while start > 0
        && (bytes[start - 1].is_ascii_alphanumeric() || matches!(bytes[start - 1], b'_' | b':'))
    {
        start -= 1;
    }
    let mut end = offset.min(bytes.len());
    while end < bytes.len()
        && (bytes[end].is_ascii_alphanumeric() || matches!(bytes[end], b'_' | b':'))
    {
        end += 1;
    }
    let token = text[start..end].trim_matches(':');
    token.rsplit_once("::").map(|(scope, _)| scope.to_owned())
}

fn valid_namespace(value: &str) -> bool {
    !value.is_empty()
        && value
            .split("::")
            .all(|part| identifier_ok(part) && !part.starts_with("::"))
}

fn add_using(
    path: &Path,
    files: &[PathBuf],
    buffers: &[Document<'_>],
    offset: usize,
    name: &str,
) -> CoreResult<WorkspaceEdit> {
    let doc = Buffers::new(files, buffers, path)?;
    let tree = parse_tree(&doc.text)?;
    let namespace = if name.trim().is_empty() {
        qualified_at(&doc.text, tree.root_node(), offset)
            .ok_or_else(|| invalid("enter a namespace or place the cursor on a qualified name"))?
    } else {
        name.trim().to_owned()
    };
    if !valid_namespace(&namespace) {
        return Err(invalid("enter a valid C++ namespace"));
    }
    let directive = format!("using namespace {namespace};");
    let exists = doc.text.lines().any(|line| {
        let compact = line.split_whitespace().collect::<Vec<_>>().join(" ");
        compact == directive
    });
    if exists {
        return Err(invalid(format!(
            "`using namespace {namespace};` is already present"
        )));
    }
    let plan = insert_at_prolog(doc.doc(), &directive);
    Ok(WorkspaceEdit {
        file_edits: vec![plan],
        ..Default::default()
    })
}

fn remove_using(
    path: &Path,
    files: &[PathBuf],
    buffers: &[Document<'_>],
    offset: usize,
    name: &str,
) -> CoreResult<WorkspaceEdit> {
    let doc = Buffers::new(files, buffers, path)?;
    let text = &doc.text;
    let tree = parse_tree(text)?;
    let mut candidate = None;
    for node in nodes(tree.root_node()) {
        if node.kind() != "using_declaration" {
            continue;
        }
        let raw = text[node.byte_range()].trim();
        let Some(rest) = raw.strip_prefix("using") else {
            continue;
        };
        let Some(ns) = rest.trim_start().strip_prefix("namespace") else {
            continue;
        };
        let ns = ns.trim().trim_end_matches(';').trim();
        if !name.trim().is_empty() && ns != name.trim() {
            continue;
        }
        if !name.trim().is_empty() || (node.start_byte() <= offset && offset <= node.end_byte()) {
            candidate = Some((node, ns.to_owned()));
            break;
        }
    }
    let Some((node, _)) = candidate else {
        return Err(invalid("place the cursor on a `using namespace` directive"));
    };
    let edit = remove_lines(doc.doc(), node.start_byte(), node.end_byte())?;
    Ok(WorkspaceEdit {
        file_edits: vec![edit],
        ..Default::default()
    })
}

#[allow(clippy::too_many_arguments)]
pub(super) fn apply(
    manager: &LspManager,
    root: &Path,
    path: &Path,
    files: &[PathBuf],
    buffers: &[Document<'_>],
    range: TextRange,
    kind: RefactorKind,
    name: &str,
) -> CoreResult<WorkspaceEdit> {
    let (start, end) = {
        let doc = Buffers::new(files, buffers, path)?;
        range_bytes(&doc.text, range)?
    };
    match kind {
        RefactorKind::DefineOutline => define_outline(manager, root, path, files, buffers, start),
        RefactorKind::DefineInline => define_inline(manager, root, path, files, buffers, start),
        RefactorKind::ExpandAuto => expand_auto(path, files, buffers, start),
        RefactorKind::ExtractVariable => extract_variable(path, files, buffers, start, end, name),
        RefactorKind::Inline => inline_refactor(path, files, buffers, start),
        RefactorKind::ExtractDefine => extract_define(path, files, buffers, start, end, name),
        RefactorKind::SwapIfBranches => swap_if_branches(path, files, buffers, start),
        RefactorKind::ConvertRawString => convert_raw_string(path, files, buffers, start, end),
        RefactorKind::AddUsing => add_using(path, files, buffers, start, name),
        RefactorKind::RemoveUsing => remove_using(path, files, buffers, start, name),
    }
}
