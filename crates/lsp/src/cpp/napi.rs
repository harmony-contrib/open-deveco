//! Node-API scaffold generation for a C++ function at the cursor. The wrapper
//! is additive and the TypeScript declaration is written to the existing
//! module `types/lib<name>/index.d.ts` file.
use super::refactor::{eol, normalize_eol, position_at, prolog_insertion};
use super::*;
use open_deveco_core::{FileEdit, TextEdit, TextRange};
use regex::Regex;
use std::{fs, sync::LazyLock};
use tree_sitter::Node;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Int32,
    Uint32,
    Double,
    Float,
    Bool,
    String,
    NapiValue,
}

#[derive(Clone)]
struct Param {
    name: String,
    kind: Kind,
}

struct Signature {
    name: String,
    params: Vec<Param>,
    returns: Option<Kind>,
}

fn norm_type(raw: &str) -> String {
    let value = raw
        .replace("const", " ")
        .replace("volatile", " ")
        .replace('&', " ");
    let value = value.split_whitespace().collect::<Vec<_>>().join(" ");
    value
        .strip_prefix("std::")
        .map(str::to_owned)
        .unwrap_or(value)
}

fn kind_of(raw: &str) -> Option<Kind> {
    match norm_type(raw).as_str() {
        "int" | "int32_t" | "int32" | "long" | "long int" | "long long" | "int64_t" => {
            Some(Kind::Int32)
        }
        "unsigned" | "unsigned int" | "uint32_t" | "uint32" => Some(Kind::Uint32),
        "double" => Some(Kind::Double),
        "float" => Some(Kind::Float),
        "bool" => Some(Kind::Bool),
        "string" => Some(Kind::String),
        "napi_value" => Some(Kind::NapiValue),
        _ => None,
    }
}

fn parse_param(text: &str) -> Option<(String, String)> {
    let text = text.split('=').next().unwrap_or(text).trim();
    if text.is_empty() {
        return None;
    }
    let bytes = text.as_bytes();
    let mut end = bytes.len();
    while end > 0 && bytes[end - 1].is_ascii_whitespace() {
        end -= 1;
    }
    let mut start = end;
    while start > 0 && (bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_') {
        start -= 1;
    }
    if start == end {
        return None;
    }
    let name = &text[start..end];
    if !name
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
    {
        return None;
    }
    let ty = text[..start].trim();
    if ty.is_empty() {
        return None;
    }
    Some((ty.to_owned(), name.to_owned()))
}

fn find_function_declarator<'a>(node: Node<'a>) -> Option<Node<'a>> {
    let mut current = node.child_by_field_name("declarator")?;
    loop {
        if current.kind() == "function_declarator" {
            return Some(current);
        }
        let next = current
            .child_by_field_name("declarator")
            .or_else(|| {
                current.named_children(&mut current.walk()).find(|child| {
                    matches!(
                        child.kind(),
                        "function_declarator" | "pointer_declarator" | "reference_declarator"
                    )
                })
            })
            .or_else(|| {
                current
                    .named_children(&mut current.walk())
                    .find(|child| child.kind() == "function_declarator")
            })?;
        current = next;
    }
}

fn signature(text: &str, node: Node<'_>) -> CoreResult<Signature> {
    let declarator =
        find_function_declarator(node).ok_or_else(|| invalid("expected a C++ function"))?;
    let inner = declarator
        .child_by_field_name("declarator")
        .ok_or_else(|| invalid("expected a C++ function name"))?;
    if inner.kind() == "qualified_identifier" {
        return Err(invalid(
            "select a free or static C++ function, not an out-of-line member",
        ));
    }
    if !matches!(inner.kind(), "identifier" | "field_identifier") {
        return Err(invalid("select a free C++ function"));
    }
    let name = text[inner.byte_range()].trim().to_owned();
    if !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') || name.is_empty() {
        return Err(invalid("invalid C++ function name for Node-API"));
    }
    let prefix = text[node.start_byte()..declarator.start_byte()].trim();
    let prefix = strip_cpp_specifiers(prefix);
    if prefix.is_empty() || prefix.ends_with("::") {
        return Err(invalid("constructors cannot be bound directly"));
    }
    let returns = kind_of(&prefix);
    if returns.is_none() && norm_type(&prefix) != "void" {
        return Err(invalid(format!(
            "unsupported Node-API return type `{}`",
            prefix.trim()
        )));
    }
    let mut params = Vec::new();
    let parameters = declarator
        .child_by_field_name("parameters")
        .ok_or_else(|| invalid("function has no parameter list"))?;
    for child in parameters.named_children(&mut parameters.walk()) {
        let raw = text[child.byte_range()].trim();
        if raw == "void" {
            continue;
        }
        if child.kind() != "parameter_declaration" {
            return Err(invalid(
                "variadic or default Node-API parameters are unsupported",
            ));
        }
        let (ty, param_name) =
            parse_param(raw).ok_or_else(|| invalid("cannot parse a C++ function parameter"))?;
        let kind = kind_of(&ty).ok_or_else(|| {
            invalid(format!(
                "unsupported Node-API parameter type `{}`",
                ty.trim()
            ))
        })?;
        if !param_name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
        {
            return Err(invalid("invalid C++ parameter name"));
        }
        params.push(Param {
            name: param_name,
            kind,
        });
    }
    Ok(Signature {
        name,
        params,
        returns,
    })
}

fn strip_cpp_specifiers(text: &str) -> String {
    let mut rest = text.trim_start();
    loop {
        let mut changed = false;
        for spec in [
            "static",
            "inline",
            "constexpr",
            "extern",
            "virtual",
            "explicit",
            "friend",
        ] {
            if let Some(next) = rest.strip_prefix(spec)
                && next.chars().next().is_none_or(|c| c.is_whitespace())
            {
                rest = next.trim_start();
                changed = true;
                break;
            }
        }
        if !changed {
            return rest.to_owned();
        }
    }
}

fn callback_name(name: &str) -> String {
    format!("NAPI_Global_{name}")
}

fn wrapper_code(sig: &Signature, callback: &str) -> String {
    let mut body = String::new();
    body.push_str(&format!(
        "static napi_value {callback}(napi_env env, napi_callback_info info) {{\n"
    ));
    if sig.params.is_empty() {
        body.push_str("    (void)env;\n    (void)info;\n");
    } else {
        let list = vec!["nullptr"; sig.params.len()].join(", ");
        body.push_str(&format!("    size_t argc = {};\n", sig.params.len()));
        body.push_str(&format!(
            "    napi_value args[{}] = {{{list}}};\n",
            sig.params.len()
        ));
        body.push_str("    napi_get_cb_info(env, info, &argc, args, nullptr, nullptr);\n");
        body.push_str(&format!(
            "    if (argc < {}) {{\n        return nullptr;\n    }}\n",
            sig.params.len()
        ));
        for (index, param) in sig.params.iter().enumerate() {
            let name = &param.name;
            match param.kind {
                Kind::Int32 => body.push_str(&format!(
                    "    int32_t {name} = 0;\n    napi_get_value_int32(env, args[{index}], &{name});\n"
                )),
                Kind::Uint32 => body.push_str(&format!(
                    "    uint32_t {name} = 0;\n    napi_get_value_uint32(env, args[{index}], &{name});\n"
                )),
                Kind::Double => body.push_str(&format!(
                    "    double {name} = 0;\n    napi_get_value_double(env, args[{index}], &{name});\n"
                )),
                Kind::Float => body.push_str(&format!(
                    "    double {name}_value = 0;\n    napi_get_value_double(env, args[{index}], &{name}_value);\n    float {name} = static_cast<float>({name}_value);\n"
                )),
                Kind::Bool => body.push_str(&format!(
                    "    bool {name} = false;\n    napi_get_value_bool(env, args[{index}], &{name});\n"
                )),
                Kind::String => body.push_str(&format!(
                    "    size_t {name}_length = 0;\n    napi_get_value_string_utf8(env, args[{index}], nullptr, 0, &{name}_length);\n    std::string {name}({name}_length, '\\0');\n    napi_get_value_string_utf8(env, args[{index}], {name}.data(), {name}_length + 1, &{name}_length);\n"
                )),
                Kind::NapiValue => {
                    body.push_str(&format!("    napi_value {name} = args[{index}];\n"))
                }
            }
        }
    }
    let args = sig
        .params
        .iter()
        .map(|p| p.name.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    body.push_str("    napi_value ret = nullptr;\n");
    match sig.returns {
        None => {
            body.push_str(&format!("    {}({args});\n", sig.name));
            body.push_str("    napi_get_undefined(env, &ret);\n");
        }
        Some(Kind::Int32) => body.push_str(&format!(
            "    int32_t result = {}({args});\n    napi_create_int32(env, result, &ret);\n",
            sig.name
        )),
        Some(Kind::Uint32) => body.push_str(&format!(
            "    uint32_t result = {}({args});\n    napi_create_uint32(env, result, &ret);\n",
            sig.name
        )),
        Some(Kind::Double) => body.push_str(&format!(
            "    double result = {}({args});\n    napi_create_double(env, result, &ret);\n",
            sig.name
        )),
        Some(Kind::Float) => body.push_str(&format!(
            "    float result = {}({args});\n    napi_create_double(env, result, &ret);\n",
            sig.name
        )),
        Some(Kind::Bool) => body.push_str(&format!(
            "    bool result = {}({args});\n    napi_get_boolean(env, result, &ret);\n",
            sig.name
        )),
        Some(Kind::String) => body.push_str(&format!(
            "    std::string result = {}({args});\n    napi_create_string_utf8(env, result.c_str(), result.size(), &ret);\n",
            sig.name
        )),
        Some(Kind::NapiValue) => body.push_str(&format!("    ret = {}({args});\n", sig.name)),
    }
    body.push_str("    return ret;\n}\n");
    body
}

fn ts_type(kind: Option<Kind>) -> &'static str {
    match kind {
        None => "void",
        Some(Kind::Int32 | Kind::Uint32 | Kind::Double | Kind::Float) => "number",
        Some(Kind::Bool) => "boolean",
        Some(Kind::String) => "string",
        Some(Kind::NapiValue) => "any",
    }
}

static ADD_LIBRARY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"add_library\s*\(\s*([A-Za-z0-9_.-]+)").unwrap());
static ARRAY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?s)napi_property_descriptor\s+(\w+)\s*\[\s*\]\s*=\s*\{(.*?)\};").unwrap()
});
static DEFINE_PROPERTIES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"napi_define_properties\s*\(\s*[^,]+,\s*[^,]+,\s*([^,]+),\s*(\w+)\s*\)").unwrap()
});

fn module_name(root: &Path, path: &Path) -> String {
    for dir in path
        .parent()
        .unwrap_or(root)
        .ancestors()
        .take_while(|dir| dir.starts_with(root) || *dir == root)
    {
        if let Ok(text) = fs::read_to_string(dir.join("CMakeLists.txt"))
            && let Some(capture) = ADD_LIBRARY.captures(&text)
            && let Some(name) = capture.get(1)
        {
            return name.as_str().to_owned();
        }
    }
    path.file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("native")
        .to_owned()
}

fn declaration_file(root: &Path, module: &str) -> Option<PathBuf> {
    let mut found = Vec::new();
    for entry in walkdir::WalkDir::new(root)
        .max_depth(7)
        .into_iter()
        .filter_entry(|entry| {
            entry.depth() == 0
                || !entry.file_type().is_dir()
                || !matches!(
                    entry.file_name().to_str(),
                    Some("build" | ".git" | "oh_modules" | "node_modules" | ".cxx")
                )
        })
        .flatten()
    {
        if entry.file_type().is_file()
            && entry.file_name().to_str() == Some("index.d.ts")
            && entry
                .path()
                .components()
                .any(|c| c.as_os_str().to_str() == Some("types"))
        {
            found.push(entry.path().to_path_buf());
        }
    }
    let preferred = format!("lib{module}");
    found
        .iter()
        .find(|path| {
            path.parent()
                .and_then(Path::file_name)
                .is_some_and(|name| name.to_str() == Some(preferred.as_str()))
        })
        .or_else(|| {
            found.iter().find(|path| {
                path.parent()
                    .and_then(Path::file_name)
                    .and_then(|n| n.to_str())
                    .is_some_and(|name| name.trim_end_matches(".so") == preferred)
            })
        })
        .or_else(|| (found.len() == 1).then(|| &found[0]))
        .cloned()
}

fn existing_ts_declaration(text: &str, name: &str) -> bool {
    let declaration = format!("export const {name}");
    let function = format!("export function {name}");
    text.lines().any(|line| {
        let line = line.trim();
        line.starts_with(&declaration) || line.starts_with(&function)
    })
}

fn extend_registration(
    text: &str,
    descriptor: &str,
) -> CoreResult<Option<Vec<(usize, usize, String)>>> {
    let Some(properties) = DEFINE_PROPERTIES.captures(text) else {
        return Ok(None);
    };
    let count_capture = properties.get(1).unwrap();
    let count_range = count_capture.range();
    let count = count_capture.as_str().trim();
    let array_name = properties.get(2).unwrap().as_str();
    let arrays = ARRAY
        .captures_iter(text)
        .map(|capture| {
            (
                capture.get(1).unwrap().as_str().to_owned(),
                capture.get(2).unwrap().range(),
                capture.get(2).unwrap().as_str(),
            )
        })
        .filter(|(name, ..)| name.as_str() == array_name)
        .collect::<Vec<_>>();
    let Some((_, body_range, body)) = arrays.first() else {
        return Err(invalid(
            "unable to extend the existing Node-API property registration safely",
        ));
    };
    let nl = eol(text);
    let trimmed = body.trim_end();
    let separator = if trimmed.is_empty() || trimmed.ends_with(',') {
        ""
    } else {
        ","
    };
    let insert_at = body_range.start + trimmed.len();
    let mut edits = vec![(
        insert_at,
        insert_at,
        format!("{separator}{nl}        {descriptor}"),
    )];
    if let Ok(number) = count.parse::<usize>() {
        edits.push((count_range.start, count_range.end, (number + 1).to_string()));
    } else if !(count.contains(array_name) && (count.contains("sizeof") || count.contains("size(")))
    {
        return Err(invalid(
            "unable to adjust the existing Node-API property count safely",
        ));
    }
    Ok(Some(edits))
}

pub(super) fn generate(
    manager: &LspManager,
    root: &Path,
    path: &Path,
    files: &[PathBuf],
    buffers: &[Document<'_>],
    at: TextPosition,
) -> CoreResult<WorkspaceEdit> {
    let current_text = if let Some(buffer) = buffers.iter().find(|b| b.path == path) {
        buffer.text.to_owned()
    } else {
        fs::read_to_string(path).map_err(|e| invalid(e.to_string()))?
    };
    let (call_file, call_text, include_header) = if header(path) {
        let source = manager
            .counterpart(root, path, files, buffers)?
            .filter(|p| !header(p))
            .ok_or_else(|| invalid("no matching source file for the Node-API wrapper"))?;
        let text = if let Some(buffer) = buffers.iter().find(|b| b.path == source.as_path()) {
            buffer.text.to_owned()
        } else if files.iter().any(|f| f == &source) {
            fs::read_to_string(&source).map_err(|e| invalid(e.to_string()))?
        } else {
            return Err(invalid("the matching source file is outside the workspace"));
        };
        (source, text, Some(path.to_path_buf()))
    } else {
        (path.to_path_buf(), current_text.clone(), None)
    };
    let offset =
        TextRange::byte_ranges(&current_text, [TextRange { start: at, end: at }])?[0].start;
    let tree = parser()?
        .parse(&current_text, None)
        .ok_or_else(|| invalid("cannot parse C++ source"))?;
    let mut candidates = Vec::new();
    let mut stack = vec![tree.root_node()];
    while let Some(node) = stack.pop() {
        if matches!(node.kind(), "function_definition" | "declaration")
            && node.start_byte() <= offset
            && offset <= node.end_byte()
            && find_function_declarator(node).is_some()
        {
            candidates.push(node);
        }
        for child in node.named_children(&mut node.walk()) {
            stack.push(child);
        }
    }
    let node = candidates
        .into_iter()
        .min_by_key(|n| n.end_byte() - n.start_byte())
        .ok_or_else(|| invalid("place the cursor on a C++ function"))?;
    let sig = signature(&current_text, node)?;
    let callback = callback_name(&sig.name);
    if call_text.contains(&callback) {
        return Err(invalid(format!(
            "`{callback}` already exists in {}",
            call_file.display()
        )));
    }
    let needs_string =
        sig.params.iter().any(|p| p.kind == Kind::String) || sig.returns == Some(Kind::String);
    let wrapper = wrapper_code(&sig, &callback);
    let descriptor = format!(
        "{{\"{}\", nullptr, {callback}, nullptr, nullptr, nullptr, napi_default, nullptr}}",
        sig.name
    );
    let nl = eol(&call_text);
    let module = module_name(root, &call_file);
    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    let mut additions = String::new();
    let mut needs_api_include = false;
    let mut needs_header_include = false;
    if let Some(registration) = extend_registration(&call_text, &descriptor)? {
        edits.extend(registration);
        additions.push_str(&format!("{nl}{wrapper}"));
    } else {
        if call_text.contains("napi_module_register")
            || call_text.contains("napi_define_properties")
        {
            return Err(invalid(
                "unable to extend the existing Node-API registration safely",
            ));
        }
        needs_api_include = !call_text.contains("napi/native_api.h");
        if let Some(header) = &include_header {
            let name = header
                .file_name()
                .and_then(|name| name.to_str())
                .ok_or_else(|| invalid("invalid header file name"))?;
            if !call_text.contains(name) {
                needs_header_include = true;
            }
        }
        let ident = module
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect::<String>();
        additions.push_str(&format!(
            "{nl}{wrapper}\nstatic napi_value Init(napi_env env, napi_value exports) {{\n    napi_property_descriptor napi_global_descriptors[] = {{\n        {descriptor}\n    }};\n    if (napi_define_properties(env, exports, sizeof(napi_global_descriptors) / sizeof(napi_global_descriptors[0]), napi_global_descriptors) != napi_ok) {{\n        return nullptr;\n    }}\n    return exports;\n}}\n\nstatic napi_module {ident}Module = {{1, 0, nullptr, Init, \"{module}\", nullptr, {{0}}}};\nextern \"C\" __attribute__((constructor)) void RegisterModule() {{\n    napi_module_register(&{ident}Module);\n}}\n"
        ));
    }
    let mut include_lines = String::new();
    if needs_header_include
        && let Some(header) = &include_header
        && let Ok(include) = super::members::include_path_for(header, &call_file)
    {
        include_lines.push_str(&format!("#include \"{include}\"\n"));
    }
    if needs_api_include {
        include_lines.push_str("#include \"napi/native_api.h\"\n");
    }
    if needs_string && !call_text.contains("#include <string>") {
        include_lines.push_str("#include <string>\n");
    }
    if !include_lines.is_empty() {
        let prolog = prolog_insertion(&call_text);
        let mut insertion = include_lines;
        if prolog > 0 {
            insertion.push('\n');
        }
        edits.push((prolog, prolog, insertion));
    }
    edits.push((call_text.len(), call_text.len(), additions));
    edits.sort_by_key(|(start, end, _)| (*start, *end));
    let mut text_edits = Vec::new();
    for (start, end, replacement) in edits {
        text_edits.push(TextEdit {
            range: TextRange {
                start: position_at(&call_text, start),
                end: position_at(&call_text, end),
            },
            new_text: normalize_eol(&replacement, eol(&call_text)),
        });
    }
    let mut file_edits = vec![FileEdit {
        file: call_file,
        edits: text_edits,
    }];
    let types = declaration_file(root, &module)
        .ok_or_else(|| invalid("no types/lib<name>/index.d.ts declaration file was found"))?;
    let ts_text = if let Some(buffer) = buffers.iter().find(|b| b.path == types.as_path()) {
        buffer.text.to_owned()
    } else {
        fs::read_to_string(&types).map_err(|e| invalid(e.to_string()))?
    };
    if existing_ts_declaration(&ts_text, &sig.name) {
        return Err(invalid(format!(
            "`{}` is already declared in {}",
            sig.name,
            types.display()
        )));
    }
    let params = sig
        .params
        .iter()
        .map(|p| format!("{}: {}", p.name, ts_type(Some(p.kind))))
        .collect::<Vec<_>>()
        .join(", ");
    let declaration = format!(
        "export const {}: ({params}) => {};{}",
        sig.name,
        ts_type(sig.returns),
        nl
    );
    let ts_nl = eol(&ts_text);
    let prefix = if !ts_text.is_empty() && !ts_text.ends_with('\n') {
        ts_nl
    } else {
        ""
    };
    file_edits.push(FileEdit {
        file: types,
        edits: vec![TextEdit {
            range: TextRange {
                start: position_at(&ts_text, ts_text.len()),
                end: position_at(&ts_text, ts_text.len()),
            },
            new_text: format!("{prefix}{}", normalize_eol(&declaration, ts_nl)),
        }],
    });
    Ok(WorkspaceEdit {
        file_edits,
        ..Default::default()
    })
}
