//! Pure source-level links shared by native generators and language navigation.
//! All spans are byte offsets into the original UTF-8 buffer.
use regex::Regex;
use std::{ops::Range, sync::LazyLock};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Export {
    pub name: String,
    pub span: Range<usize>,
    pub implementation: String,
    pub definition: Option<Range<usize>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Param {
    pub name: String,
    pub optional: bool,
    pub nullable: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signature {
    pub name: String,
    pub span: Range<usize>,
    /// Byte range covering `(params): ReturnType` or `(params) => ReturnType` in `.d.ts`.
    pub decl_span: Range<usize>,
    pub params: Vec<Param>,
    pub returns_promise: bool,
    pub return_nullable: bool,
    pub min_args: usize,
    /// `None` indicates a rest/variadic parameter.
    pub max_args: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NativeSignature {
    pub name: String,
    pub implementation: String,
    pub span: Range<usize>,
    pub definition: Option<Range<usize>>,
    /// Declared/read parameter count when statically determinable.
    pub argc: Option<usize>,
    pub min_args: Option<usize>,
    pub params: Vec<Param>,
    pub returns_promise: Option<bool>,
    pub return_nullable: Option<bool>,
    /// Suggested TypeScript parameter list for syncing `.d.ts` (without outer parentheses).
    pub ts_params: Option<String>,
    /// Suggested TypeScript return type for syncing `.d.ts`.
    pub ts_return: Option<String>,
}

static TRIVIA: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?s)/\*.*?\*/|//[^\r\n]*|"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\\n])*'|\x60(?:\\.|[^\x60\\])*\x60"#).unwrap()
});

/// Preserve line breaks and byte positions while masking comments and optionally literals.
pub fn mask(src: &str, literals: bool) -> String {
    let mut bytes = src.as_bytes().to_vec();
    for m in TRIVIA.find_iter(src) {
        if literals || m.as_str().starts_with('/') {
            for b in &mut bytes[m.range()] {
                if *b != b'\n' && *b != b'\r' {
                    *b = b' ';
                }
            }
        }
    }
    String::from_utf8(bytes).expect("mask replaces whole UTF-8 tokens with ASCII")
}

fn entries(source: &str, re: &Regex, lang: &str) -> Vec<Export> {
    let trimmed = mask(source, false);
    let code = mask(source, true);
    let mut out = Vec::new();
    for caps in re.captures_iter(&trimmed) {
        let full = caps.get(0).unwrap();
        if code.as_bytes()[full.start()] == b' ' {
            continue;
        }
        let function = caps.name("function").unwrap();
        let exported = caps.name("name").unwrap_or(function);
        let name = exported.as_str();
        let name = if lang == "rs" && caps.name("name").is_none() {
            let mut parts = name.split('_');
            let mut public = parts.next().unwrap_or_default().to_string();
            for p in parts {
                let mut s = p.chars();
                if let Some(c) = s.next() {
                    public.push(c.to_ascii_uppercase());
                    public.push_str(s.as_str());
                }
            }
            public
        } else {
            name.to_owned()
        };
        if matches!(name.as_str(), "nullptr" | "NULL") {
            continue;
        }
        out.push(Export {
            name,
            span: exported.range(),
            implementation: function.as_str().to_owned(),
            definition: Some(function.range()),
        });
    }
    out
}

pub fn declarations(source: &str) -> Vec<Export> {
    static DECL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?m)\bexport\s+(?:declare\s+)?(?:function\s+|(?:const|let|var)\s+)(?P<function>[A-Za-z_$][\w$]*)\s*(?::\s*)?(?:<[^;()]*>)?\s*\(").unwrap()
    });
    entries(source, &DECL, "ts")
}

pub fn cpp(source: &str) -> Vec<Export> {
    static DESCRIPTOR: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?:\{\s*(?:\.utf8name\s*=\s*)?|DECLARE_NAPI_(?:FUNCTION|METHOD)\s*\(\s*)"(?P<name>[A-Za-z_$][\w$]*)"\s*,\s*(?:(?:\.name\s*=\s*)?(?:nullptr|NULL|0)\s*,\s*)?(?:\.method\s*=\s*)?&?\s*(?:\w+::)*(?P<function>\w+)\s*[,)]"#).unwrap()
    });
    static DEF: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\bnapi_value\s+(?:\w+::)*(\w+)\s*\([^;{}]*\)\s*(?:noexcept\s*)?\{").unwrap()
    });
    let text = mask(source, true);
    let mut defs = std::collections::HashMap::new();
    for c in DEF.captures_iter(&text) {
        let m = c.get(1).unwrap();
        defs.insert(m.as_str(), m.range());
    }
    let mut out = entries(source, &DESCRIPTOR, "cpp");
    for e in &mut out {
        e.definition = defs.get(e.implementation.as_str()).cloned();
    }
    out
}

pub fn rust(source: &str) -> Vec<Export> {
    static RUST: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"#\s*\[\s*(?:\w+::)*(?:napi|ohos_ability)\b(?:[^\]]*?\b(?:js_name|name)\s*=\s*"(?P<name>\w+)")?[^\]]*\]\s*(?:#\s*\[[^\]]*\]\s*)*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+|unsafe\s+|extern\s+"C"\s+)*fn\s+(?P<function>\w+)"#).unwrap()
    });
    entries(source, &RUST, "rs")
}

pub fn cangjie(source: &str) -> Vec<Export> {
    static CJ: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"@Interop\s*\[\s*ArkTS\s*\](?:\(\s*"(?P<name>\w+)"\s*\))?\s*(?:(?:public|static|foreign|unsafe)\s+)*func\s+(?P<function>\w+)"#).unwrap()
    });
    entries(source, &CJ, "cj")
}

fn split_top_level(raw: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut start = 0;
    for (i, ch) in raw.char_indices() {
        match ch {
            '(' | '<' | '[' | '{' => depth += 1,
            ')' | '>' | ']' | '}' => depth = (depth - 1).max(0),
            ',' if depth == 0 => {
                let slice = raw[start..i].trim();
                if !slice.is_empty() {
                    parts.push(slice);
                }
                start = i + 1;
            }
            _ => {}
        }
    }
    let tail = raw[start..].trim();
    if !tail.is_empty() {
        parts.push(tail);
    }
    parts
}

fn matching_close(src: &str, open_idx: usize, open: u8, close: u8) -> Option<usize> {
    let bytes = src.as_bytes();
    if *bytes.get(open_idx)? != open {
        return None;
    }
    let mut depth = 0i32;
    for (i, &b) in bytes.iter().enumerate().skip(open_idx) {
        if b == open {
            depth += 1;
        } else if b == close {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        }
    }
    None
}

fn type_is_nullable(ty: &str) -> bool {
    let trimmed = ty.trim();
    trimmed == "null"
        || trimmed == "undefined"
        || trimmed.starts_with('?')
        || trimmed.split('|').any(|p| {
            let p = p.trim();
            matches!(p, "null" | "undefined")
        })
}

fn type_is_promise(ty: &str) -> bool {
    let t = ty.trim();
    t == "Promise" || t.starts_with("Promise<")
}

/// Extract parameter counts, nullability, and Promise return shapes from `.d.ts` declarations.
pub fn declaration_signatures(source: &str) -> Vec<Signature> {
    let trimmed = mask(source, false);
    let code = mask(source, true);
    let mut out = Vec::new();
    for exp in declarations(source) {
        if exp.span.end >= trimmed.len() {
            continue;
        }
        let rest = &trimmed[exp.span.end..];
        let mut cursor = exp.span.end;
        // Skip optional `:`, whitespace, or generic `<...>` before `(`.
        let mut bytes_rest = rest;
        loop {
            let ws = bytes_rest.len() - bytes_rest.trim_start().len();
            cursor += ws;
            bytes_rest = &bytes_rest[ws..];
            if let Some(after_colon) = bytes_rest.strip_prefix(':') {
                cursor += 1;
                bytes_rest = after_colon;
                continue;
            }
            if bytes_rest.starts_with('<')
                && let Some(end_angle) = matching_close(&code, cursor, b'<', b'>')
            {
                let step = end_angle + 1 - cursor;
                cursor = end_angle + 1;
                bytes_rest = &bytes_rest[step..];
                continue;
            }
            break;
        }
        if !bytes_rest.starts_with('(') {
            continue;
        }
        let open_paren = cursor;
        let Some(close_paren) = matching_close(&code, open_paren, b'(', b')') else {
            continue;
        };
        let params_raw = &source[open_paren + 1..close_paren];
        let mut params = Vec::new();
        let mut min_args = 0;
        let mut has_rest = false;
        for part in split_top_level(params_raw) {
            if part.starts_with("...") {
                has_rest = true;
                params.push(Param {
                    name: part
                        .trim_start_matches("...")
                        .split(':')
                        .next()
                        .unwrap_or(part)
                        .trim()
                        .to_owned(),
                    optional: true,
                    nullable: false,
                });
                continue;
            }
            let (name_part, ty_part) = part.split_once(':').unwrap_or((part, ""));
            let name_trim = name_part.trim();
            let optional = name_trim.ends_with('?') || ty_part.contains('=');
            let name = name_trim.trim_end_matches('?').trim().to_owned();
            let ty_clean = ty_part.split('=').next().unwrap_or(ty_part).trim();
            let nullable = type_is_nullable(ty_clean);
            if !optional {
                min_args += 1;
            }
            params.push(Param {
                name,
                optional,
                nullable,
            });
        }
        let max_args = (!has_rest).then_some(params.len());
        let after_paren = &trimmed[close_paren + 1..];
        let ws = after_paren.len() - after_paren.trim_start().len();
        let after_ws = &after_paren[ws..];
        let (ret_start, arrow) = if let Some(s) = after_ws.strip_prefix("=>") {
            (close_paren + 1 + ws + 2, s)
        } else if let Some(s) = after_ws.strip_prefix(':') {
            (close_paren + 1 + ws + 1, s)
        } else {
            continue;
        };
        // Find end of return type: `;`, `{`, or line end when not inside brackets.
        let mut depth = 0i32;
        let mut ret_len = arrow.len();
        for (i, ch) in arrow.char_indices() {
            match ch {
                '(' | '<' | '[' | '{' if i > 0 || ch != '{' => depth += 1,
                ')' | '>' | ']' | '}' if depth > 0 => depth -= 1,
                ';' | '\n' | '\r' if depth == 0 => {
                    ret_len = i;
                    break;
                }
                '{' if depth == 0 => {
                    ret_len = i;
                    break;
                }
                _ => {}
            }
        }
        let ret_raw = source[ret_start..ret_start + ret_len].trim();
        let decl_end = ret_start + ret_len;
        out.push(Signature {
            name: exp.name,
            span: exp.span,
            decl_span: open_paren..decl_end,
            params,
            returns_promise: type_is_promise(ret_raw),
            return_nullable: type_is_nullable(ret_raw),
            min_args,
            max_args,
        });
    }
    out
}

/// Extract C/C++ NAPI signatures by inspecting callback bodies for `napi_get_cb_info` and `napi_create_promise`.
pub fn cpp_signatures(source: &str) -> Vec<NativeSignature> {
    static ARGC_INIT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\b(?:size_t|uint32_t|int)\s+(\w+)\s*=\s*(\d+)\s*;").unwrap());
    static CB_INFO: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\bnapi_get_cb_info\s*\([^,]+,[^,]+,\s*&\s*(\w+)\s*,").unwrap()
    });
    static ARGC_CHECK: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\bif\s*\(\s*(\w+)\s*<\s*(\d+)\s*\)").unwrap());

    let code = mask(source, true);
    let mut out = Vec::new();
    for exp in cpp(source) {
        let (mut argc, mut min_args, mut returns_promise) = (None, None, None);
        if let Some(def_span) = &exp.definition
            && let Some(brace_rel) = code[def_span.end..].find('{')
            && let Some(body_end) = matching_close(&code, def_span.end + brace_rel, b'{', b'}')
        {
            let body = &code[def_span.end + brace_rel + 1..body_end];
            if let Some(cb) = CB_INFO.captures(body) {
                let argc_var = &cb[1];
                for init in ARGC_INIT.captures_iter(body) {
                    if &init[1] == argc_var {
                        argc = init[2].parse::<usize>().ok();
                    }
                }
                if argc.is_none() && body.contains("nullptr, nullptr") {
                    argc = Some(0);
                }
                if let Some(n) = argc {
                    min_args = Some(n);
                    for chk in ARGC_CHECK.captures_iter(body) {
                        if &chk[1] == argc_var
                            && let Ok(m) = chk[2].parse::<usize>()
                        {
                            min_args = Some(m.min(n));
                        }
                    }
                }
            }
            if body.contains("napi_create_promise") {
                returns_promise = Some(true);
            } else if !body.contains("napi_async_work") && !body.contains("napi_queue_async_work") {
                returns_promise = Some(false);
            }
        }
        let ts_params = argc.map(|n| {
            let min = min_args.unwrap_or(n);
            (0..n)
                .map(|i| {
                    if i >= min {
                        format!("arg{i}?: Object")
                    } else {
                        format!("arg{i}: Object")
                    }
                })
                .collect::<Vec<_>>()
                .join(", ")
        });
        let ts_return = returns_promise.map(|p| {
            if p {
                "Promise<Object>".to_owned()
            } else {
                "Object".to_owned()
            }
        });
        let params = argc
            .map(|n| {
                let min = min_args.unwrap_or(n);
                (0..n)
                    .map(|i| Param {
                        name: format!("arg{i}"),
                        optional: i >= min,
                        nullable: false,
                    })
                    .collect()
            })
            .unwrap_or_default();
        out.push(NativeSignature {
            name: exp.name,
            implementation: exp.implementation,
            span: exp.span,
            definition: exp.definition,
            argc,
            min_args,
            params,
            returns_promise,
            return_nullable: None,
            ts_params,
            ts_return,
        });
    }
    out
}

fn map_rust_type(ty: &str) -> String {
    let t = ty.trim();
    if let Some(inner) = t.strip_prefix("Option<").and_then(|s| s.strip_suffix('>')) {
        return format!("{} | null", map_rust_type(inner));
    }
    if let Some(inner) = t.strip_prefix("Result<").and_then(|s| s.strip_suffix('>')) {
        let ok_ty = split_top_level(inner).first().copied().unwrap_or("Object");
        return map_rust_type(ok_ty);
    }
    if let Some(inner) = t.strip_prefix("Vec<").and_then(|s| s.strip_suffix('>')) {
        return format!("Array<{}>", map_rust_type(inner));
    }
    match t {
        "i8" | "i16" | "i32" | "i64" | "i128" | "isize" | "u8" | "u16" | "u32" | "u64" | "u128"
        | "usize" | "f32" | "f64" => "number".to_owned(),
        "String" | "&str" | "&'static str" => "string".to_owned(),
        "bool" => "boolean".to_owned(),
        "()" => "void".to_owned(),
        other => other.to_owned(),
    }
}

/// Extract Rust `#[napi]` function signatures (parameter count, `Option<T>` nullability, `async` Promise).
pub fn rust_signatures(source: &str) -> Vec<NativeSignature> {
    let code = mask(source, true);
    let mut out = Vec::new();
    for exp in rust(source) {
        let Some(def_span) = &exp.definition else {
            continue;
        };
        let header_before =
            &code[code[..def_span.start].rfind('\n').map_or(0, |i| i + 1)..def_span.start];
        let is_async = header_before.contains("async ");
        let Some(open_rel) = code[def_span.end..].find('(') else {
            continue;
        };
        let open_paren = def_span.end + open_rel;
        let Some(close_paren) = matching_close(&code, open_paren, b'(', b')') else {
            continue;
        };
        let params_raw = &source[open_paren + 1..close_paren];
        let mut params = Vec::new();
        let mut ts_parts = Vec::new();
        for part in split_top_level(params_raw) {
            if matches!(part, "self" | "&self" | "&mut self") {
                continue;
            }
            let Some((name_raw, ty_raw)) = part.split_once(':') else {
                continue;
            };
            let ty_trim = ty_raw.trim();
            if matches!(ty_trim, "Env" | "&Env" | "CallContext" | "&CallContext") {
                continue;
            }
            let name = name_raw.trim().trim_start_matches("mut ").to_owned();
            let nullable = ty_trim.starts_with("Option<");
            let mapped = map_rust_type(ty_trim);
            if nullable {
                ts_parts.push(format!("{name}?: {mapped}"));
            } else {
                ts_parts.push(format!("{name}: {mapped}"));
            }
            params.push(Param {
                name,
                optional: nullable,
                nullable,
            });
        }
        let after = code[close_paren + 1..].trim_start();
        let (returns_promise, return_nullable, ts_return) =
            if let Some(rest) = after.strip_prefix("->") {
                let ret_end = rest.find(['{', ';']).unwrap_or(rest.len());
                let raw_ret = rest[..ret_end].trim();
                let unwrapped = raw_ret
                    .strip_prefix("Result<")
                    .and_then(|s| s.strip_suffix('>'))
                    .and_then(|s| split_top_level(s).first().copied())
                    .unwrap_or(raw_ret);
                let nullable = unwrapped.starts_with("Option<");
                let mapped = map_rust_type(raw_ret);
                let ts_ret = if is_async {
                    format!("Promise<{mapped}>")
                } else {
                    mapped
                };
                (Some(is_async), Some(nullable), Some(ts_ret))
            } else if is_async {
                (Some(true), Some(false), Some("Promise<void>".to_owned()))
            } else {
                (Some(false), Some(false), Some("void".to_owned()))
            };
        let min_args = params.iter().filter(|p| !p.optional).count();
        let argc = params.len();
        out.push(NativeSignature {
            name: exp.name,
            implementation: exp.implementation,
            span: exp.span,
            definition: exp.definition,
            argc: Some(argc),
            min_args: Some(min_args),
            params,
            returns_promise,
            return_nullable,
            ts_params: Some(ts_parts.join(", ")),
            ts_return,
        });
    }
    out
}

fn map_cangjie_type(ty: &str) -> String {
    let t = ty.trim();
    if let Some(inner) = t.strip_prefix('?') {
        return format!("{} | null", map_cangjie_type(inner));
    }
    if let Some(inner) = t.strip_prefix("Option<").and_then(|s| s.strip_suffix('>')) {
        return format!("{} | null", map_cangjie_type(inner));
    }
    if let Some(inner) = t.strip_prefix("Array<").and_then(|s| s.strip_suffix('>')) {
        return format!("Array<{}>", map_cangjie_type(inner));
    }
    if let Some(inner) = t
        .strip_prefix("Promise<")
        .or_else(|| t.strip_prefix("Future<"))
        .and_then(|s| s.strip_suffix('>'))
    {
        return format!("Promise<{}>", map_cangjie_type(inner));
    }
    match t {
        "Int8" | "Int16" | "Int32" | "Int64" | "IntNative" | "UInt8" | "UInt16" | "UInt32"
        | "UInt64" | "UIntNative" | "Float16" | "Float32" | "Float64" => "number".to_owned(),
        "String" => "string".to_owned(),
        "Bool" => "boolean".to_owned(),
        "Unit" => "void".to_owned(),
        other => other.to_owned(),
    }
}

/// Extract Cangjie `@Interop[ArkTS]` function signatures.
pub fn cangjie_signatures(source: &str) -> Vec<NativeSignature> {
    let code = mask(source, true);
    let mut out = Vec::new();
    for exp in cangjie(source) {
        let Some(def_span) = &exp.definition else {
            continue;
        };
        let Some(open_rel) = code[def_span.end..].find('(') else {
            continue;
        };
        let open_paren = def_span.end + open_rel;
        let Some(close_paren) = matching_close(&code, open_paren, b'(', b')') else {
            continue;
        };
        let params_raw = &source[open_paren + 1..close_paren];
        let mut params = Vec::new();
        let mut ts_parts = Vec::new();
        for part in split_top_level(params_raw) {
            let Some((name_raw, ty_raw)) = part.split_once(':') else {
                continue;
            };
            let ty_trim = ty_raw.trim();
            if ty_trim == "JSContext" {
                continue;
            }
            let name = name_raw.trim().trim_end_matches('!').to_owned();
            let nullable = ty_trim.starts_with('?') || ty_trim.starts_with("Option<");
            let mapped = map_cangjie_type(ty_trim);
            if nullable {
                ts_parts.push(format!("{name}?: {mapped}"));
            } else {
                ts_parts.push(format!("{name}: {mapped}"));
            }
            params.push(Param {
                name,
                optional: nullable,
                nullable,
            });
        }
        let after = code[close_paren + 1..].trim_start();
        let (returns_promise, return_nullable, ts_return) =
            if let Some(rest) = after.strip_prefix(':') {
                let ret_end = rest.find(['{', '\n', '\r']).unwrap_or(rest.len());
                let raw_ret = rest[..ret_end].trim();
                let promise = raw_ret.starts_with("Promise<") || raw_ret.starts_with("Future<");
                let nullable = raw_ret.starts_with('?') || raw_ret.starts_with("Option<");
                (
                    Some(promise),
                    Some(nullable),
                    Some(map_cangjie_type(raw_ret)),
                )
            } else {
                (Some(false), Some(false), Some("void".to_owned()))
            };
        let min_args = params.iter().filter(|p| !p.optional).count();
        let argc = params.len();
        out.push(NativeSignature {
            name: exp.name,
            implementation: exp.implementation,
            span: exp.span,
            definition: exp.definition,
            argc: Some(argc),
            min_args: Some(min_args),
            params,
            returns_promise,
            return_nullable,
            ts_params: Some(ts_parts.join(", ")),
            ts_return,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn callbacks_map_to_bodies_and_ignore_examples() {
        let src = r#"// DECLARE_NAPI_FUNCTION("fake",Ignored)
napi_value Sum(napi_env env,napi_callback_info info){return nullptr;}
napi_property_descriptor d[]={{"add", nullptr, &Sum, nullptr, nullptr, nullptr, napi_default, nullptr},
DECLARE_NAPI_FUNCTION("sum", Sum)};"#;
        let out = cpp(src);
        assert_eq!(out.len(), 2);
        for e in out {
            assert_eq!(&src[e.span], e.name);
            assert_eq!(&src[e.definition.unwrap()], "Sum");
        }
        assert!(declarations("/* export function fake(): void; */").is_empty());
        assert_eq!(
            declarations(
                "export declare const sum: (n: number) => number; export function add():void;"
            )
            .len(),
            2
        );
    }
    #[test]
    fn attributes_preserve_aliases() {
        let names = rust(
            "#[napi] pub fn get_value() {} #[napi(js_name = \"sum\")] pub fn add() {} #[ohos_ability] fn init(){}",
        );
        assert_eq!(
            names.iter().map(|n| n.name.as_str()).collect::<Vec<_>>(),
            ["getValue", "sum", "init"]
        );
        assert_eq!(
            cangjie("@Interop[ArkTS]\npublic func next(){}")[0].name,
            "next"
        );
    }

    #[test]
    fn extracts_dts_cpp_rust_and_cangjie_signatures() {
        let dts = r#"
export const add: (a: number, b: number, c?: string | null) => number;
export function fetchUser(id: string): Promise<string | null>;
"#;
        let decls = declaration_signatures(dts);
        assert_eq!(decls.len(), 2);
        assert_eq!(decls[0].min_args, 2);
        assert_eq!(decls[0].max_args, Some(3));
        assert!(decls[0].params[2].optional);
        assert!(decls[0].params[2].nullable);
        assert!(!decls[0].returns_promise);
        assert!(decls[1].returns_promise);
        assert!(!decls[1].return_nullable);

        let cpp_src = r#"
static napi_value Add(napi_env env, napi_callback_info info) {
    size_t argc = 2;
    napi_value args[2] = {nullptr};
    napi_get_cb_info(env, info, &argc, args, nullptr, nullptr);
    return nullptr;
}
static napi_value Fetch(napi_env env, napi_callback_info info) {
    napi_deferred deferred;
    napi_value promise;
    napi_create_promise(env, &deferred, &promise);
    return promise;
}
napi_property_descriptor desc[] = {
    { "add", nullptr, Add, nullptr, nullptr, nullptr, napi_default, nullptr },
    DECLARE_NAPI_FUNCTION("fetchUser", Fetch)
};
"#;
        let cpp_sigs = cpp_signatures(cpp_src);
        assert_eq!(cpp_sigs.len(), 2);
        assert_eq!(cpp_sigs[0].argc, Some(2));
        assert_eq!(cpp_sigs[0].returns_promise, Some(false));
        assert_eq!(cpp_sigs[1].returns_promise, Some(true));

        let rs_src = r#"
#[napi]
pub async fn load_item(env: Env, id: i32, tag: Option<String>) -> Result<Option<String>, Error> {
    Ok(tag)
}
"#;
        let rs_sigs = rust_signatures(rs_src);
        assert_eq!(rs_sigs.len(), 1);
        assert_eq!(rs_sigs[0].name, "loadItem");
        assert_eq!(rs_sigs[0].argc, Some(2));
        assert_eq!(rs_sigs[0].min_args, Some(1));
        assert_eq!(rs_sigs[0].returns_promise, Some(true));
        assert_eq!(rs_sigs[0].return_nullable, Some(true));

        let cj_src = r#"
@Interop[ArkTS]
public func greet(name: String, suffix: ?String): Promise<String> {
    return name
}
"#;
        let cj_sigs = cangjie_signatures(cj_src);
        assert_eq!(cj_sigs.len(), 1);
        assert_eq!(cj_sigs[0].argc, Some(2));
        assert_eq!(cj_sigs[0].min_args, Some(1));
        assert_eq!(cj_sigs[0].returns_promise, Some(true));
        assert!(cj_sigs[0].params[1].nullable);
    }
}
